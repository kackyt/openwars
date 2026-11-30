//! 調査用（ignored）: 人間戦の P2 手番開始の盤面から、P2 の1手番（V4 または人間の命令の再生）と、
//! 続く敵（V200）の1手番を指させる。1手番比較では測れない「次の敵手番での損耗・入り込み」を比べる。
//!
//! V200 は手番をまたいで部隊ごとの目標座標・行動順・生産戦略を持ち越し、温めないと入り込みを少なく
//! 見積もる（HANDOFF「続き13」）。そこで本番の前に、直前 `warmup` 手番の P1 手番開始の盤面で V200 に
//! 指させて温める（盤面は毎回ログで上書きする）。V4 は従来の1手番比較と同じく温めない。
//!
//! 入力: `PROBE_BOARDS`（`human_boards.py` の出力。部隊 ID は人間ログの番号の再利用を除いた一意な ID）、
//! `PROBE_JOBS`（JSON 配列 `[{"turn": t, "seed": s, "warmup": w, "mode": "v4"|"human"}, ...]`）。
//! - `v4`: P2 は V4 が指す（試験スイッチと購入列 `OPENWARS_FORCED_PURCHASES` は環境変数で与える）。
//! - `human`: 人間の命令を同じ順で与え（標的が既に倒れていれば移動先で待機）、最後に人間の購入をする。
//!
//! 出力: 1 件ごとに `PROBE {"job":..., "after_p2": [[ID|null, 陣営, 兵種, x, y, HP]...],
//! "after_p1": [...], "properties_after_p1": [[x, y, 所有者]...], "p1_commands": [...]}`。
#[path = "branch_sim.rs"]
mod branch_sim;

use bevy_ecs::prelude::*;
use engine::ai::ai_version::{AiVersion, PlayerAiSettings};
use engine::ai::{AiCommand, execute_ai_command, execute_ai_turn};
use engine::components::*;
use engine::events::ProduceUnitCommand;
use engine::resources::master_data::MasterDataRegistry;
use engine::resources::*;
use std::collections::HashMap;

/// 盤面ログの手番 `turn` の盤面と資金を置き、`player` の手番の途中（Main）にする。
fn place_board(
    world: &mut World,
    md: &MasterDataRegistry,
    log: &serde_json::Value,
    turn: u32,
    player: PlayerId,
    entities: &mut HashMap<u64, Entity>,
) -> bool {
    let result = &log["results"][0];
    let Some(snapshot) = result["strategic_history"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["turn"].as_u64() == Some(u64::from(turn)))
    else {
        return false;
    };
    branch_sim::place_snapshot(world, md, snapshot, entities);
    branch_sim::place_funds(world, result["metrics"].as_array().unwrap(), turn);
    let index = world
        .resource::<Players>()
        .0
        .iter()
        .position(|p| p.id == player)
        .unwrap();
    let mut state = world.resource_mut::<MatchState>();
    state.current_turn_number = TurnNumber(turn);
    state.active_player_index = PlayerIndex(index);
    state.current_phase = Phase::Main;
    state.game_over = None;
    true
}

fn active(world: &World) -> PlayerId {
    let state = world.resource::<MatchState>();
    world.resource::<Players>().0[state.active_player_index.0].id
}

/// `player` の手番を AI に最後まで指させ、出した命令を返す。
fn play(world: &mut World, schedule: &mut Schedule, player: PlayerId) -> Vec<String> {
    let mut commands = Vec::new();
    for _ in 0..400 {
        let action = execute_ai_turn(world, player);
        schedule.run(world);
        let Some(action) = action else { break };
        commands.push(action);
        if active(world) != player {
            break;
        }
    }
    commands
}

/// まだ `player` の手番なら終え、次の陣営の手番開始の処理（収入・修理）まで進める。
fn end_turn(world: &mut World, schedule: &mut Schedule, player: PlayerId) {
    if active(world) != player {
        return;
    }
    world.resource_mut::<MatchState>().current_phase = Phase::EndTurn;
    engine::systems::turn_management::advance_next_phase(world);
    schedule.run(world);
}

fn alive(world: &World, entity: Entity) -> bool {
    world.get::<Health>(entity).is_some_and(|hp| hp.current > 0)
}

/// 人間の P2 の命令を同じ順で与え、最後に人間の購入をする。
fn replay_human(
    world: &mut World,
    schedule: &mut Schedule,
    md: &MasterDataRegistry,
    boards: &serde_json::Value,
    turn: u32,
    entities: &HashMap<u64, Entity>,
) {
    let key = turn.to_string();
    for order in boards["orders"][&key].as_array().into_iter().flatten() {
        let Some(&actor) = entities
            .get(&order["actor"].as_u64().unwrap())
            .filter(|e| alive(world, **e))
        else {
            continue;
        };
        let to = &order["to"];
        let target_pos = GridPosition {
            x: to[0].as_u64().unwrap() as usize,
            y: to[1].as_u64().unwrap() as usize,
        };
        let target = order["target"]
            .as_u64()
            .and_then(|id| entities.get(&id).copied())
            .filter(|e| alive(world, *e));
        let command = match (order["kind"].as_str().unwrap(), target) {
            ("attack", Some(target_entity)) => AiCommand::Attack {
                target_pos,
                target_entity,
            },
            ("capture", _) => AiCommand::Capture { target_pos },
            ("merge", Some(target_entity)) => AiCommand::Merge {
                target_pos,
                target_entity,
            },
            // 標的がこの乱数では既に倒れている: 移動先で待機する
            _ => AiCommand::Wait { target_pos },
        };
        execute_ai_command(world, actor, command);
        schedule.run(world);
    }
    for purchase in boards["purchases"][&key].as_array().into_iter().flatten() {
        let unit_type = md
            .unit_type_for_name(purchase[2].as_str().unwrap())
            .unwrap();
        world
            .resource_mut::<Events<ProduceUnitCommand>>()
            .send(ProduceUnitCommand {
                player_id: PlayerId(2),
                target_x: purchase[0].as_u64().unwrap() as usize,
                target_y: purchase[1].as_u64().unwrap() as usize,
                unit_type,
            });
        schedule.run(world);
    }
}

/// 全部隊（盤面ログの ID（手番中の生産は null）・陣営・兵種・位置・HP）。
fn units(world: &mut World, entities: &HashMap<u64, Entity>) -> Vec<serde_json::Value> {
    let id_of = entities
        .iter()
        .map(|(id, entity)| (*entity, *id))
        .collect::<HashMap<_, _>>();
    world
        .query::<(Entity, &Faction, &Health, &GridPosition, &UnitStats)>()
        .iter(world)
        .filter(|(_, _, health, ..)| health.current > 0)
        .map(|(entity, faction, health, pos, stats)| {
            serde_json::json!([
                id_of.get(&entity),
                faction.0.0,
                stats.unit_type.as_str(),
                pos.x,
                pos.y,
                health.current
            ])
        })
        .collect()
}

fn run_job(
    md: &MasterDataRegistry,
    boards: &serde_json::Value,
    job: &serde_json::Value,
) -> serde_json::Value {
    let turn = job["turn"].as_u64().unwrap() as u32;
    let seed = job["seed"].as_u64().unwrap_or(1);
    let warmup = job["warmup"].as_u64().unwrap_or(0) as u32;
    let (mut world, mut schedule) = engine::setup::initialize_world_from_master_data_with_topology(
        md,
        "map_42",
        GridTopology::Hex,
    )
    .unwrap();
    let mut settings = PlayerAiSettings::default();
    settings.set_version(PlayerId(1), AiVersion::V200);
    settings.set_version(PlayerId(2), AiVersion::V4);
    world.insert_resource(settings);
    let mut entities = HashMap::<u64, Entity>::new();

    // V200 を温める: 直前 `warmup` 手番（T turn まで）の P1 手番開始の盤面で指させる
    world.insert_resource(GameRng::new(seed));
    for t in (turn + 1).saturating_sub(warmup)..=turn {
        if warmup > 0
            && place_board(
                &mut world,
                md,
                &boards["p1start"],
                t,
                PlayerId(1),
                &mut entities,
            )
        {
            play(&mut world, &mut schedule, PlayerId(1));
        }
    }
    world.insert_resource(GameRng::new(seed));
    assert!(
        place_board(
            &mut world,
            md,
            &boards["p2start"],
            turn,
            PlayerId(2),
            &mut entities
        ),
        "盤面がログにない"
    );
    match job["mode"].as_str().unwrap() {
        "human" => replay_human(&mut world, &mut schedule, md, boards, turn, &entities),
        _ => {
            play(&mut world, &mut schedule, PlayerId(2));
        }
    }
    end_turn(&mut world, &mut schedule, PlayerId(2));
    let after_p2 = units(&mut world, &entities);
    let p1_commands = play(&mut world, &mut schedule, PlayerId(1));
    let after_p1 = units(&mut world, &entities);
    let properties = world
        .query::<(&GridPosition, &Property)>()
        .iter(&world)
        .map(|(pos, property)| {
            serde_json::json!([pos.x, pos.y, property.owner_id.map_or(0, |owner| owner.0)])
        })
        .collect::<Vec<_>>();
    serde_json::json!({
        "job": job,
        "after_p2": after_p2,
        "after_p1": after_p1,
        "properties_after_p1": properties,
        "p1_commands": p1_commands,
    })
}

#[test]
#[ignore]
fn enemy_turn_probe() {
    let read = |name: &str| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(std::env::var(name).expect(name)).unwrap())
            .unwrap()
    };
    let boards = read("PROBE_BOARDS");
    let jobs = read("PROBE_JOBS");
    let md = MasterDataRegistry::load().unwrap();
    for job in jobs.as_array().unwrap() {
        println!("PROBE {}", run_job(&md, &boards, job));
    }
}
