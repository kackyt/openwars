//! 調査用（ignored）: 対局ログ（`sweep_rec.py` の出力）のラウンド `from - 1` の終わりの盤面から、
//! P1（V200）の手番だけを進め、手番後の盤面を出す。V200 が手番をまたいで持ち越す状態（部隊ごとの
//! 目標座標・部隊の記録順・生産戦略など）が、敵の手番の結果をどれだけ変えるかを測るためのもの。
//!
//! `PROBE_JOBS` に JSON 配列 `[{"log": パス, "from": 手番, "warmup": 温める手番数, "seed": 乱数}, ...]`
//! を渡すと、1 プロセスで順に実行する（盤面は毎回作り直す）。
//! - 温め: 直前 `warmup` ラウンドのログの盤面で P1 の手番を再現してから本番の盤面を置く
//!   （`v200_production_probe.rs` と同じ。温めた手番の結果は盤面ごと上書きして捨てる）。
//! - 盤面の置き方は `branch_sim.rs` と同じ（弾薬・燃料は満タン）。
//!
//! 出力: 1 件ごとに標準出力へ `PROBE {"job":..., "p1":[[ログのid|null, x, y, hp, 兵種]...],
//! "p2":[[ログのid, x, y, hp]...], "commands":[...]}`。
use crate::branch_fixture;

use bevy_ecs::prelude::*;
use engine::ai::ai_version::{AiVersion, PlayerAiSettings};
use engine::ai::execute_ai_turn;
use engine::components::*;
use engine::resources::master_data::MasterDataRegistry;
use engine::resources::*;
use std::collections::HashMap;

/// ラウンド `round` の終わりから P1 の手番を始め、手番が終わるまで V200 に指させる。指した命令を返す。
fn play_p1_turn(world: &mut World, schedule: &mut Schedule, round: u32) -> Vec<String> {
    {
        let last = world.resource::<Players>().0.len() - 1;
        let mut state = world.resource_mut::<MatchState>();
        state.current_turn_number = TurnNumber(round);
        state.active_player_index = PlayerIndex(last);
        state.current_phase = Phase::EndTurn;
        state.game_over = None;
    }
    engine::systems::turn_management::advance_next_phase(world);
    schedule.run(world);
    let mut commands = Vec::new();
    for _ in 0..400 {
        let action = execute_ai_turn(world, PlayerId(1));
        schedule.run(world);
        let Some(action) = action else { break };
        commands.push(action);
        if world.resource::<MatchState>().active_player_index.0 != 0 {
            break;
        }
    }
    commands
}

fn run_job(md: &MasterDataRegistry, job: &serde_json::Value) -> serde_json::Value {
    let path = job["log"].as_str().unwrap();
    let from = job["from"].as_u64().unwrap() as u32;
    let warmup = job["warmup"].as_u64().unwrap_or(0) as u32;
    let seed = job["seed"].as_u64().unwrap_or(1);
    let log: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let result = &log["results"][0];
    let history = result["strategic_history"].as_array().unwrap();
    let metrics = result["metrics"].as_array().unwrap().clone();
    let snapshot = |round: u32| {
        history
            .iter()
            .find(|s| s["turn"].as_u64() == Some(u64::from(round)))
    };

    let (mut world, mut schedule) = engine::setup::initialize_world_from_master_data_with_topology(
        md,
        "map_42",
        GridTopology::Hex,
    )
    .unwrap();
    world.insert_resource(GameRng::new(seed));
    let mut settings = PlayerAiSettings::default();
    settings.set_version(PlayerId(1), AiVersion::V200);
    settings.set_version(PlayerId(2), AiVersion::V4);
    world.insert_resource(settings);

    // ログの部隊 id → Entity（温めと本番で同じ部隊は同じ Entity のまま）
    let mut entities = HashMap::<u64, Entity>::new();
    // 温め: ラウンド round の終わりの盤面から P1 の手番 round+1 を指させる（from-1 まで）
    for round in from.saturating_sub(warmup + 1)..from.saturating_sub(1) {
        let Some(board) = snapshot(round) else {
            continue;
        };
        branch_fixture::place_snapshot(&mut world, md, board, &mut entities);
        branch_fixture::place_funds(&mut world, &metrics, round);
        play_p1_turn(&mut world, &mut schedule, round);
    }
    branch_fixture::place_snapshot(&mut world, md, snapshot(from - 1).unwrap(), &mut entities);
    branch_fixture::place_funds(&mut world, &metrics, from - 1);
    let commands = play_p1_turn(&mut world, &mut schedule, from - 1);

    // 手番後の盤面（ログの id に戻す。手番中に生産した部隊は id なし）
    let log_id = entities
        .iter()
        .map(|(id, entity)| (*entity, *id))
        .collect::<HashMap<_, _>>();
    let mut p1 = Vec::new();
    let mut p2 = Vec::new();
    for (entity, position, faction, stats, health) in world
        .query::<(Entity, &GridPosition, &Faction, &UnitStats, &Health)>()
        .iter(&world)
    {
        let id = log_id.get(&entity).copied();
        if faction.0 == PlayerId(1) {
            p1.push(serde_json::json!([
                id,
                position.x,
                position.y,
                health.current,
                stats.unit_type.as_str()
            ]));
        } else {
            p2.push(serde_json::json!([
                id,
                position.x,
                position.y,
                health.current
            ]));
        }
    }
    serde_json::json!({"job": job, "p1": p1, "p2": p2, "commands": commands})
}

#[test]
#[ignore]
fn v200_turn_probe() {
    let jobs: Vec<serde_json::Value> = serde_json::from_str(
        &std::fs::read_to_string(std::env::var("PROBE_JOBS").expect("PROBE_JOBS")).unwrap(),
    )
    .unwrap();
    let md = MasterDataRegistry::load().unwrap();
    for job in &jobs {
        println!("PROBE {}", run_job(&md, job));
    }
}
