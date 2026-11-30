//! 調査用（ignored）: 人間戦の P2 手番開始盤面に、人間がその手番に出した命令を同じ順で与え、
//! 乱数（seed）だけを替えたときに人間の手の成果がどれだけ再現するかを測る。
//!
//! 入力: `PROBE_LOG`（`human_p2start.py` の出力）、`HUMAN_LOG`（人間戦の生ログ JSONL）、
//! `PROBE_TURN`、`PROBE_SEED`。
//! 出力: `HUMAN_REPLAY {...}`。各攻撃について、乱数の上乗せなしの基礎ダメージ（`base`）と
//! 攻撃直前の敵HP（`hp_before`）を記録する。上乗せは 0〜10 なので、`base >= hp_before` なら
//! どの seed でも撃破、`base + 10 < hp_before` なら撃破しない。
//! 標的がこの seed では既に撃破済み、または移動先が塞がって命令が通らない場合は、
//! それぞれ `skipped`／`failed` として記録する（代わりの手は指さない）。

use super::{
    MasterDataRegistry, enemies, place_p2_start, properties_after, unit_states, units_after,
};
use bevy_ecs::prelude::*;
use engine::ai::{AiCommand, AiVersion, PlayerAiSettings, execute_ai_command};
use engine::components::*;
use engine::resources::*;
use engine::systems::combat::get_expected_damage;
use std::collections::HashMap;

/// 人間ログの1命令（ログ上の ID で保持する）。
enum HumanOrder {
    Attack {
        actor: u64,
        to: (usize, usize),
        defender: u64,
    },
    Wait {
        actor: u64,
        to: (usize, usize),
    },
    Capture {
        actor: u64,
        to: (usize, usize),
    },
    Merge {
        actor: u64,
        to: (usize, usize),
        target: u64,
    },
}

fn pos(value: &serde_json::Value) -> (usize, usize) {
    (
        value[0].as_u64().unwrap() as usize,
        value[1].as_u64().unwrap() as usize,
    )
}

/// 指定手番の P2 の命令列を、UnitMoved とその直後の結果イベントの組から復元する。生産は含めない
/// （生産の後の命令も読む）。
fn human_orders(path: &str, turn: u64) -> Vec<HumanOrder> {
    let mut orders = Vec::new();
    let mut pending: Option<(u64, (usize, usize))> = None;
    for line in std::fs::read_to_string(path).unwrap().lines() {
        let event: serde_json::Value = serde_json::from_str(line).unwrap();
        if event["turn"].as_u64() != Some(turn) || event["player"].as_u64() != Some(2) {
            continue;
        }
        match event["event"].as_str().unwrap() {
            "UnitMoved" => {
                pending = Some((event["entity"].as_u64().unwrap(), pos(&event["to"])));
            }
            "UnitAttacked" => {
                if let Some((actor, to)) = pending.take() {
                    orders.push(HumanOrder::Attack {
                        actor,
                        to,
                        defender: event["defender"].as_u64().unwrap(),
                    });
                }
            }
            "UnitWaited" => {
                if let Some((actor, to)) = pending.take() {
                    orders.push(HumanOrder::Wait { actor, to });
                }
            }
            "PropertyCaptureProgressed" | "PropertyCaptured" => {
                if let Some((actor, to)) = pending.take() {
                    orders.push(HumanOrder::Capture { actor, to });
                }
            }
            "UnitMerged" => {
                if let Some((actor, to)) = pending.take() {
                    orders.push(HumanOrder::Merge {
                        actor,
                        to,
                        target: event["target"].as_u64().unwrap(),
                    });
                }
            }
            // 人間は手番の途中でも生産する（T9 は移動 26 件のうち 13 件が最初の生産の後）。
            // 生産した部隊はその手番に動けないので、生産は再生せずに読み進める
            _ => {}
        }
    }
    orders
}

fn alive(world: &World, entity: Entity) -> bool {
    world.get::<Health>(entity).is_some_and(|hp| hp.current > 0)
}

/// 乱数の上乗せなしの基礎ダメージ（移動先 `from` から撃つ場合）。
fn base_damage(world: &World, actor: Entity, from: (usize, usize), target: Entity) -> u32 {
    let map = world.resource::<Map>();
    let registry = world.resource::<MasterDataRegistry>();
    let chart = world.resource::<DamageChart>();
    let (Some(a), Some(d)) = (
        world.get::<UnitStats>(actor),
        world.get::<UnitStats>(target),
    ) else {
        return 0;
    };
    let target_pos = world.get::<GridPosition>(target).unwrap();
    let defense = map
        .get_terrain(target_pos.x, target_pos.y)
        .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain));
    let ammo = world
        .get::<Ammo>(actor)
        .map_or((0, 0), |ammo| (ammo.ammo1, ammo.ammo2));
    get_expected_damage(
        a,
        world.get::<Health>(actor).unwrap().current,
        ammo,
        d,
        defense,
        map.distance(from.0, from.1, target_pos.x, target_pos.y),
        registry,
        chart,
        false,
    )
}

#[test]
#[ignore = "PROBE_LOG と HUMAN_LOG を指定"]
fn human_turn_replay() {
    let path = std::env::var("PROBE_LOG").expect("PROBE_LOG");
    let human = std::env::var("HUMAN_LOG").expect("HUMAN_LOG");
    let turn = super::env_u32("PROBE_TURN", 12);
    let seed = super::env_u32("PROBE_SEED", 1);
    let log: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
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
    world.insert_resource(GameRng::new(u64::from(seed)));
    let mut entities = HashMap::<u64, Entity>::new();
    assert!(place_p2_start(
        &mut world,
        &md,
        log["results"][0]["strategic_history"].as_array().unwrap(),
        log["results"][0]["metrics"].as_array().unwrap(),
        turn,
        &mut entities,
    ));
    let before = enemies(&mut world);
    let mut actions = Vec::new();
    for order in human_orders(&human, u64::from(turn)) {
        let (actor_id, to) = match order {
            HumanOrder::Attack { actor, to, .. }
            | HumanOrder::Wait { actor, to }
            | HumanOrder::Capture { actor, to }
            | HumanOrder::Merge { actor, to, .. } => (actor, to),
        };
        let Some(&actor) = entities.get(&actor_id).filter(|e| alive(&world, **e)) else {
            actions.push(serde_json::json!({"status": "actor_missing", "to": to}));
            continue;
        };
        let target_pos = GridPosition { x: to.0, y: to.1 };
        let mut detail = serde_json::json!({});
        let (command, status) = match order {
            HumanOrder::Attack { defender, .. } => match entities.get(&defender) {
                Some(&target) if alive(&world, target) => {
                    detail = serde_json::json!({
                        "base": base_damage(&world, actor, to, target),
                        "hp_before": world.get::<Health>(target).unwrap().current,
                    });
                    (
                        AiCommand::Attack {
                            target_pos,
                            target_entity: target,
                        },
                        "ok",
                    )
                }
                // この seed では標的が既に倒れている: 人間の移動先で待機させる
                _ => (AiCommand::Wait { target_pos }, "skipped"),
            },
            HumanOrder::Wait { .. } => (AiCommand::Wait { target_pos }, "ok"),
            HumanOrder::Capture { .. } => (AiCommand::Capture { target_pos }, "ok"),
            HumanOrder::Merge { target, .. } => (
                AiCommand::Merge {
                    target_pos,
                    target_entity: entities[&target],
                },
                "ok",
            ),
        };
        let states = unit_states(&mut world);
        execute_ai_command(&mut world, actor, command);
        schedule.run(&mut world);
        let after = unit_states(&mut world);
        let acted = after.get(&actor).is_none_or(|a| a.4 && !states[&actor].4);
        let hit = states
            .iter()
            .filter(|(_, b)| b.0 == 1)
            .filter_map(|(e, b)| {
                let hp_after = after.get(e).map_or(0, |a| a.3);
                (hp_after != b.3)
                    .then(|| serde_json::json!({"type": b.1, "pos": b.2, "hp": [b.3, hp_after]}))
            })
            .collect::<Vec<_>>();
        actions.push(serde_json::json!({
            "status": if acted { status } else { "failed" },
            "type": states[&actor].1,
            "from": states[&actor].2,
            "to": to,
            "detail": detail,
            "hit": hit,
        }));
    }
    println!(
        "HUMAN_REPLAY {}",
        serde_json::json!({
            "turn": turn,
            "seed": seed,
            "enemies_before": before,
            "enemies_after": enemies(&mut world),
            "actions": actions,
            "units_after": units_after(&mut world),
            "properties_after": properties_after(&mut world),
        })
    );
}
