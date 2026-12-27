//! 調査用: 人間戦の「P2 手番開始時の盤面」をそのまま置き、V4 の 1 手番だけを指させる。
//!
//! 分岐シミュレーション（branch_sim）は前の手番の終わりから始めるため、V4 が指す前に敵の手番が入り、
//! 盤面が人間戦とずれる。この診断は、人間が見たのと同じ盤面で V4 が何をするかを比べるためのもの。
//!
//! 入力: `PROBE_LOG`（`human_p2start.py` が作る JSON。turn=t の盤面が T t の P2 手番開始時）、
//! `PROBE_TURN`（指させる手番）、`PROBE_SEED`（乱数）、`PROBE_WARMUP`（記憶を温める手番数、既定 3）。
//! 対照試験: `PROBE_FORCE`（例 `3,5>3,5@6,8;5,5>5,7@6,8`）を与えると、V4 の手番の前に、
//! 「元の位置>移動先@攻撃する敵の位置」の命令を順に出す（`@` なしは待機）。敵が既にいなければ移動先で待機する。
//! 座標は再現データの識別にだけ使う。
//! 生産だけを比べる: `PROBE_EXHAUST=1` で P2 の部隊をすべて行動済みにする（`human_p2end.py` の盤面と組み合わせる）。
//! 出力: 標準出力に `PROBE {"turn":..,"seed":..,"enemies_before":..,"enemies_after":..,"actions":[..]}`
#[path = "support/branch_fixture.rs"]
mod branch_fixture;
#[cfg(test)]
#[path = "support/v4_dependency_probe.rs"]
mod dependency_probe;
#[path = "support/human_turn_replay.rs"]
mod human_turn_replay;

use bevy_ecs::prelude::*;
use engine::ai::ai_version::{AiVersion, PlayerAiSettings};
use engine::ai::{AiCommand, execute_ai_command, execute_ai_turn};
use engine::components::*;
use engine::resources::master_data::MasterDataRegistry;
use engine::resources::*;
use std::collections::HashMap;
use std::time::{Duration, Instant};

fn env_u32(name: &str, default: u32) -> u32 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// ログの盤面 `turn` を置き、P2（V4）の手番の途中（Main）にする。資金はその手番開始時の値。
fn place_p2_start(
    world: &mut World,
    md: &MasterDataRegistry,
    history: &[serde_json::Value],
    metrics: &[serde_json::Value],
    turn: u32,
    entities: &mut HashMap<u64, Entity>,
) -> bool {
    let Some(snapshot) = history
        .iter()
        .find(|s| s["turn"].as_u64() == Some(u64::from(turn)))
    else {
        return false;
    };
    // `PROBE_ORDER` があれば、部隊を置く順（＝ Entity の番号）をその値で並べ替える。V4 の判断は
    // 部隊の番号に依存するので（HANDOFF「続き15」）、seed ごとに番号も替えて揺れを平均に含める
    let snapshot = match std::env::var("PROBE_ORDER")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
    {
        Some(order) => branch_fixture::shuffled_units(snapshot, order),
        None => snapshot.clone(),
    };
    branch_fixture::place_snapshot(world, md, &snapshot, entities);
    branch_fixture::place_funds(world, metrics, turn);
    let index = world
        .resource::<Players>()
        .0
        .iter()
        .position(|player| player.id == PlayerId(2))
        .unwrap();
    let mut state = world.resource_mut::<MatchState>();
    state.current_turn_number = TurnNumber(turn);
    state.active_player_index = PlayerIndex(index);
    state.current_phase = Phase::Main;
    state.game_over = None;
    true
}

/// 部隊 1 体の (陣営, 兵種, 位置, HP, 行動済み)。
type UnitState = (u32, String, (usize, usize), u32, bool);

/// 全部隊の状態をとる。
fn unit_states(world: &mut World) -> HashMap<Entity, UnitState> {
    world
        .query::<(
            Entity,
            &Faction,
            &Health,
            &GridPosition,
            &UnitStats,
            Option<&ActionCompleted>,
        )>()
        .iter(world)
        .map(|(entity, faction, health, pos, stats, done)| {
            (
                entity,
                (
                    faction.0.0,
                    stats.unit_type.as_str().to_string(),
                    (pos.x, pos.y),
                    health.current,
                    done.is_some_and(|d| d.0),
                ),
            )
        })
        .collect()
}

/// P2 の手番を最後まで進め、1 手ごとに「動いた自軍・HP が変わった敵」を記録する。
fn run_p2_turn(world: &mut World, schedule: &mut Schedule) -> (Vec<serde_json::Value>, Duration) {
    let mut actions = Vec::new();
    let mut thinking = Duration::ZERO;
    for _ in 0..400 {
        let before = unit_states(world);
        let started = Instant::now();
        let action = execute_ai_turn(world, PlayerId(2));
        thinking += started.elapsed();
        schedule.run(world);
        let Some(action) = action else {
            break;
        };
        let after = unit_states(world);
        let actor = after
            .iter()
            .filter(|(e, a)| a.0 == 2 && a.4 && before.get(*e).is_some_and(|b| !b.4))
            .map(|(e, a)| serde_json::json!({"type": a.1, "from": before[e].2, "to": a.2, "hp": a.3}))
            .collect::<Vec<_>>();
        let hit = before
            .iter()
            .filter(|(_, b)| b.0 == 1)
            .filter_map(|(e, b)| {
                let hp_after = after.get(e).map_or(0, |a| a.3);
                (hp_after != b.3)
                    .then(|| serde_json::json!({"type": b.1, "pos": b.2, "hp": [b.3, hp_after]}))
            })
            .collect::<Vec<_>>();
        actions.push(serde_json::json!({"command": action, "actor": actor, "hit": hit}));
        let state = world.resource::<MatchState>();
        let players = world.resource::<Players>();
        if players.0[state.active_player_index.0].id != PlayerId(2) {
            break;
        }
    }
    (actions, thinking)
}

fn enemies(world: &mut World) -> usize {
    world
        .query::<(&Faction, &Health)>()
        .iter(world)
        .filter(|(faction, health)| faction.0 == PlayerId(1) && health.current > 0)
        .count()
}

/// 対照試験の命令（`PROBE_FORCE`）を順に実行し、結果（命令・相手の HP 変化）を返す。
fn run_forced(world: &mut World, schedule: &mut Schedule, spec: &str) -> Vec<serde_json::Value> {
    let cell = |text: &str| -> (usize, usize) {
        let (x, y) = text.split_once(',').expect("x,y");
        (x.trim().parse().unwrap(), y.trim().parse().unwrap())
    };
    let at = |world: &mut World, (x, y): (usize, usize), player: u32| {
        world
            .query::<(Entity, &GridPosition, &Faction, &Health)>()
            .iter(world)
            .find(|(_, pos, faction, health)| {
                pos.x == x && pos.y == y && faction.0 == PlayerId(player) && health.current > 0
            })
            .map(|(entity, ..)| entity)
    };
    let mut out = Vec::new();
    for order in spec.split(';').filter(|order| !order.trim().is_empty()) {
        let (from, rest) = order.split_once('>').expect("元の位置>移動先");
        let (to, target) = match rest.split_once('@') {
            Some((to, target)) => (cell(to), Some(cell(target))),
            None => (cell(rest), None),
        };
        let Some(actor) = at(world, cell(from), 2) else {
            out.push(serde_json::json!({"order": order, "status": "actor_missing"}));
            continue;
        };
        let target_pos = GridPosition { x: to.0, y: to.1 };
        let foe = target.and_then(|pos| at(world, pos, 1));
        let command = match foe {
            Some(target_entity) => AiCommand::Attack {
                target_pos,
                target_entity,
            },
            None => AiCommand::Wait { target_pos },
        };
        let before = unit_states(world);
        execute_ai_command(world, actor, command);
        schedule.run(world);
        let after = unit_states(world);
        let moved = after.get(&actor).is_none_or(|a| a.2 == to);
        let hit = before
            .iter()
            .filter(|(_, b)| b.0 == 1)
            .filter_map(|(e, b)| {
                let hp_after = after.get(e).map_or(0, |a| a.3);
                (hp_after != b.3).then(|| serde_json::json!({"pos": b.2, "hp": [b.3, hp_after]}))
            })
            .collect::<Vec<_>>();
        let status = match (moved, target.is_some(), foe.is_some()) {
            (false, ..) => "failed",
            (true, true, false) => "target_missing",
            _ => "ok",
        };
        out.push(serde_json::json!({"order": order, "status": status, "hit": hit}));
    }
    out
}

/// 手番後の拠点（位置・所有者（なしは 0）・占領の残り・最大）。占領と拠点の確保の比較に使う。
fn properties_after(world: &mut World) -> Vec<serde_json::Value> {
    world
        .query::<(&GridPosition, &Property)>()
        .iter(world)
        .map(|(pos, property)| {
            serde_json::json!([
                pos.x,
                pos.y,
                property.owner_id.map_or(0, |owner| owner.0),
                property.capture_points,
                property.max_capture_points
            ])
        })
        .collect()
}

/// 手番後に残った部隊（所有者・兵種・位置・HP）。敵の残り方と自軍の状態の比較に使う。
fn units_after(world: &mut World) -> Vec<serde_json::Value> {
    world
        .query::<(&Faction, &Health, &GridPosition, &UnitStats)>()
        .iter(world)
        .filter(|(_, health, _, _)| health.current > 0)
        .map(|(faction, health, pos, stats)| {
            serde_json::json!([
                faction.0.0,
                stats.unit_type.as_str(),
                pos.x,
                pos.y,
                health.current
            ])
        })
        .collect()
}

fn main() {
    // 同じ盤面で人間の命令を再生する場合だけ、専用の処理へ切り替える。
    if std::env::args().nth(1).as_deref() == Some("human_turn_replay") {
        return human_turn_replay::run();
    }
    let path = std::env::var("PROBE_LOG").expect("PROBE_LOG");
    let turn = env_u32("PROBE_TURN", 14);
    let seed = env_u32("PROBE_SEED", 1);
    let warmup = env_u32("PROBE_WARMUP", 3);
    let log: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let history = log["results"][0]["strategic_history"]
        .as_array()
        .unwrap()
        .clone();
    let metrics = log["results"][0]["metrics"].as_array().unwrap().clone();

    let md = MasterDataRegistry::load().unwrap();
    let (mut world, mut schedule) = engine::setup::initialize_world_from_master_data_with_topology(
        &md,
        "map_42",
        GridTopology::Hex,
    )
    .unwrap();
    let mut settings = PlayerAiSettings::default();
    settings.set_version(PlayerId(1), AiVersion::V200);
    settings.set_version(PlayerId(2), AiVersion::V4);
    world.insert_resource(settings);
    let mut entities = HashMap::<u64, Entity>::new();
    // 診断: `PROBE_SHIFT=K` なら空の Entity を K 個先に作り、部隊を置く順は変えずに番号だけをずらす
    for _ in 0..env_u32("PROBE_SHIFT", 0) {
        world.spawn_empty();
    }

    // 記憶を温める: 直前の手番の盤面で V4 の手番を再現する（盤面は毎回ログで上書き）
    for t in turn.saturating_sub(warmup)..turn {
        world.insert_resource(GameRng::new(u64::from(seed)));
        if place_p2_start(&mut world, &md, &history, &metrics, t, &mut entities) {
            let _ = run_p2_turn(&mut world, &mut schedule);
        }
    }
    world.insert_resource(GameRng::new(u64::from(seed)));
    assert!(
        place_p2_start(&mut world, &md, &history, &metrics, turn, &mut entities),
        "盤面がログにない"
    );
    // `PROBE_EXHAUST=1`: P2 の部隊をすべて行動済みにして、生産だけを指させる
    // （`human_p2end.py` の「移動・攻撃を終えて生産する直前の盤面」と組み合わせ、人間と同じ時点の生産判断を比べる）
    if std::env::var("PROBE_EXHAUST").as_deref() == Ok("1") {
        let own = world
            .query::<(Entity, &Faction)>()
            .iter(&world)
            .filter(|(_, faction)| faction.0 == PlayerId(2))
            .map(|(entity, _)| entity)
            .collect::<Vec<_>>();
        for entity in own {
            world
                .entity_mut(entity)
                .insert((HasMoved(true), ActionCompleted(true)));
        }
    }
    let before = enemies(&mut world);
    let forced = std::env::var("PROBE_FORCE")
        .map(|spec| run_forced(&mut world, &mut schedule, &spec))
        .unwrap_or_default();
    let (actions, thinking) = run_p2_turn(&mut world, &mut schedule);
    let after = enemies(&mut world);
    let remaining = units_after(&mut world);
    println!(
        "PROBE {}",
        serde_json::json!({
            "turn": turn,
            "seed": seed,
            "enemies_before": before,
            "enemies_after": after,
            "thinking_ms": thinking.as_secs_f64() * 1_000.0,
            "actions": actions,
            "units_after": remaining,
            "properties_after": properties_after(&mut world),
            "forced": forced,
        })
    );
}
