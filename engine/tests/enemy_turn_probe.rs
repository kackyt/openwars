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
//! - `order`（任意）: 部隊を置く順（Entity の番号）を並べ替える値（V4 の判断は番号に依存する。「続き15」）。
//! - `force`（任意）: 対照試験。手番の最初に出す命令 `[[元の x, y], [移動先 x, y], [攻撃する敵の x, y] か null]` の列。
//! - `human`: 人間の命令を同じ順で与え（標的が既に倒れていれば移動先で待機）、最後に人間の購入をする。
//! - `extra_rounds`（任意）: 敵手番の後も、P2（V4）と P1（V200）の手番をこの回数だけ続けて指させる
//!   （1手番の比較では見えない、数手番先の盤面への影響を測る）。
//!
//! 出力: 1 件ごとに `PROBE {"job":..., "after_p2": [[ID|null, 陣営, 兵種, x, y, HP]...],
//! "after_p1": [...], "properties_after_p1": [[x, y, 所有者]...], "p1_commands": [...],
//! "p1_trace": [{"command", "changed": [HP か位置が変わった部隊]}...],
//! "rounds": [{"after_p2": [...], "after_p1": [...]}...]}`（`rounds` は `extra_rounds` の各回の盤面）。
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
    order: Option<u64>,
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
    // 部隊を置く順（＝ Entity の番号）を `order` で並べ替える（V4 の判断は番号に依存する。「続き15」）
    let snapshot = match order {
        Some(order) => branch_sim::shuffled_units(snapshot, order),
        None => snapshot.clone(),
    };
    branch_sim::place_snapshot(world, md, &snapshot, entities);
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

/// 部隊の HP（陣営・兵種・位置・HP）。
fn hp_states(world: &mut World) -> HashMap<Entity, (u32, String, (usize, usize), u32)> {
    world
        .query::<(Entity, &Faction, &Health, &GridPosition, &UnitStats)>()
        .iter(world)
        .map(|(entity, faction, health, pos, stats)| {
            (
                entity,
                (
                    faction.0.0,
                    stats.unit_type.as_str().to_string(),
                    (pos.x, pos.y),
                    health.current,
                ),
            )
        })
        .collect()
}

/// `player` の手番を AI に最後まで指させ、命令ごとに HP が変わった部隊（攻撃した側を含む）を記録する。
fn play_traced(
    world: &mut World,
    schedule: &mut Schedule,
    player: PlayerId,
) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for _ in 0..400 {
        let before = hp_states(world);
        let action = execute_ai_turn(world, player);
        schedule.run(world);
        let Some(action) = action else { break };
        let after = hp_states(world);
        let changed = before
            .iter()
            .filter_map(|(entity, b)| {
                let hp = after.get(entity).map_or(0, |a| a.3);
                let moved = after.get(entity).map(|a| a.2);
                (hp != b.3 || moved.is_some_and(|m| m != b.2)).then(|| {
                    serde_json::json!({"side": b.0, "type": b.1, "from": b.2, "to": moved, "hp": [b.3, hp]})
                })
            })
            .collect::<Vec<_>>();
        out.push(serde_json::json!({"command": action, "changed": changed}));
        if active(world) != player {
            break;
        }
    }
    out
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
                job["order"].as_u64(),
            )
            // 診断: `"warm_play": false` なら盤面だけを置き、V200 には指させない
            && job["warm_play"].as_bool() != Some(false)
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
            &mut entities,
            job["order"].as_u64(),
        ),
        "盤面がログにない"
    );
    // 対照試験: `force` の命令（[[元の x, y], [移動先 x, y], [攻撃する敵の x, y] か null]）を手番の最初に出す
    for order in job["force"].as_array().into_iter().flatten() {
        let cell = |v: &serde_json::Value| {
            (
                v[0].as_u64().unwrap() as usize,
                v[1].as_u64().unwrap() as usize,
            )
        };
        let at = |world: &mut World, (x, y): (usize, usize), player: u32| {
            world
                .query::<(Entity, &GridPosition, &Faction, &Health)>()
                .iter(world)
                .find(|(_, pos, faction, health)| {
                    (pos.x, pos.y) == (x, y) && faction.0 == PlayerId(player) && health.current > 0
                })
                .map(|(entity, ..)| entity)
        };
        let (to_x, to_y) = cell(&order[1]);
        let target_pos = GridPosition { x: to_x, y: to_y };
        let Some(actor) = at(&mut world, cell(&order[0]), 2) else {
            continue;
        };
        let foe = (!order[2].is_null())
            .then(|| at(&mut world, cell(&order[2]), 1))
            .flatten();
        let command = match foe {
            Some(target_entity) => AiCommand::Attack {
                target_pos,
                target_entity,
            },
            None => AiCommand::Wait { target_pos },
        };
        execute_ai_command(&mut world, actor, command);
        schedule.run(&mut world);
    }
    let properties_of = |world: &mut World| -> Vec<serde_json::Value> {
        world
            .query::<(&GridPosition, &Property)>()
            .iter(world)
            .map(|(pos, property)| {
                serde_json::json!([pos.x, pos.y, property.owner_id.map_or(0, |owner| owner.0)])
            })
            .collect()
    };
    let horizon = job["horizon"].as_u64().unwrap_or(1).max(1) as u32;
    let is_human = job["mode"].as_str() == Some("human");
    if is_human {
        replay_human(&mut world, &mut schedule, md, boards, turn, &entities);
    } else {
        play(&mut world, &mut schedule, PlayerId(2));
    }
    end_turn(&mut world, &mut schedule, PlayerId(2));
    let after_p2 = units(&mut world, &entities);
    let props_after_p2 = properties_of(&mut world);
    let p1_trace = play_traced(&mut world, &mut schedule, PlayerId(1));
    let p1_commands = p1_trace
        .iter()
        .map(|step| step["command"].clone())
        .collect::<Vec<_>>();
    let after_p1 = units(&mut world, &entities);
    let properties = properties_of(&mut world);
    let extra_rounds = job["extra_rounds"].as_u64().unwrap_or(0);
    assert!(
        horizon == 1 || extra_rounds == 0,
        "horizon と extra_rounds は併用できない"
    );
    let mut result = serde_json::json!({
        "job": job,
        "after_p2": after_p2,
        "after_p1": after_p1,
        "properties_after_p1": properties,
        "p1_commands": p1_commands,
        "p1_trace": p1_trace,
        "rounds": [],
    });
    if horizon > 1 {
        let mut snapshots = vec![serde_json::json!({
            "step": 1,
            "turn": turn,
            "after_p2": after_p2,
            "properties_after_p2": props_after_p2,
            "after_p1": after_p1,
            "properties_after_p1": properties,
        })];
        end_turn(&mut world, &mut schedule, PlayerId(1));
        for step in 2..=horizon {
            if world.resource::<MatchState>().game_over.is_some() {
                break;
            }
            let cur_turn = turn + step - 1;
            if is_human {
                replay_human(&mut world, &mut schedule, md, boards, cur_turn, &entities);
            } else {
                play(&mut world, &mut schedule, PlayerId(2));
            }
            end_turn(&mut world, &mut schedule, PlayerId(2));
            let s_after_p2 = units(&mut world, &entities);
            let s_props_p2 = properties_of(&mut world);
            let (s_after_p1, s_props_p1) = if world.resource::<MatchState>().game_over.is_some() {
                (s_after_p2.clone(), s_props_p2.clone())
            } else {
                play(&mut world, &mut schedule, PlayerId(1));
                end_turn(&mut world, &mut schedule, PlayerId(1));
                (units(&mut world, &entities), properties_of(&mut world))
            };
            snapshots.push(serde_json::json!({
                "step": step,
                "turn": cur_turn,
                "after_p2": s_after_p2,
                "properties_after_p2": s_props_p2,
                "after_p1": s_after_p1,
                "properties_after_p1": s_props_p1,
            }));
        }
        result["snapshots"] = serde_json::Value::Array(snapshots);
    }
    // extra_rounds は初手だけ人間を再生した場合も、その後を必ず両軍AIに任せる既存の診断契約。
    if extra_rounds > 0 {
        let mut rounds = Vec::new();
        for _ in 0..extra_rounds {
            end_turn(&mut world, &mut schedule, PlayerId(1));
            play(&mut world, &mut schedule, PlayerId(2));
            end_turn(&mut world, &mut schedule, PlayerId(2));
            let p2 = units(&mut world, &entities);
            play(&mut world, &mut schedule, PlayerId(1));
            let p1 = units(&mut world, &entities);
            rounds.push(serde_json::json!({"after_p2": p2, "after_p1": p1}));
        }
        result["rounds"] = serde_json::Value::Array(rounds);
    }
    result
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
