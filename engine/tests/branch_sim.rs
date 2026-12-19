//! 調査用（ignored）: 対局ログの途中の盤面から、両軍のAIで数手番だけ対局を進める分岐シミュレーション。
//!
//! 修正の効果を、60手番の対局を回す前に、問題の起きている局面だけで確かめるための道具。
//! 1. ログの `BRANCH_FROM - BRANCH_WARMUP` から `BRANCH_FROM - 1` までの各ラウンドの盤面で、
//!    対象のAIの手番の判断だけを再現し、作戦の割り当てなどの記憶を温める（盤面は毎回ログで上書き）。
//! 2. ラウンド `BRANCH_FROM - 1` の終わりの盤面と資金を置き、エンジンの手番開始処理（収入・補給・
//!    行動済みの解除）から、両軍のAIで `BRANCH_TURNS` ラウンドだけ対局を進める。
//! 3. 各ラウンドの終わりの盤面を、対局ログの `strategic_history` と同じ形で `BRANCH_OUT` に書く。
//!
//! `BRANCH_FROM=1` なら、ログの盤面は使わず、マップの初期盤面から対局の初めを進める
//! （生産の固定と組み合わせ、生産を人間の購入に揃えて動かし方だけを比べる通し対局になる）。
//!
//! 弾薬・燃料はログに無いので満タンで置く。輸送中の部隊は輸送車に積んだ状態で置く。
//!
//! 生産の固定（任意）: `BRANCH_FORCED_PURCHASES` に購入の一覧（JSON の配列。各要素は
//! `{"turn", "player", "unit_type"（英語名）, "x", "y"}`）、`BRANCH_FORCED_PLAYERS` に固定する側
//! （例 `1,2`。既定は両方）を渡すと、その側は AI 自身の生産判断の代わりに、一覧の購入だけを
//! 手番の終わりに出す（`engine::ai::production::forced`）。指定の施設が埋まっていれば、
//! 同じ側の施設のうち近い所で作る。
//!
//! 使い方:
//! BRANCH_LOG=.../seed1.json BRANCH_FROM=10 BRANCH_TURNS=8 BRANCH_OUT=/tmp/x.json \
//! OPENWARS_CONCENTRATE=1 ... cargo test --release -p engine --test branch_sim -- --ignored --nocapture
use bevy_ecs::prelude::*;
use engine::ai::ai_version::{AiVersion, PlayerAiSettings};
use engine::ai::execute_ai_turn;
use engine::ai::production::forced::{ForcedProduction, ForcedPurchase};
use engine::components::*;
use engine::resources::master_data::MasterDataRegistry;
use engine::resources::*;
use std::collections::{HashMap, HashSet};

fn env_u32(name: &str, default: u32) -> u32 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

/// 盤面の部隊の並びを `order` から決まる順に並べ替えた盤面（Fisher–Yates、乱数は xorshift）。
#[allow(dead_code)] // branch_sim.rs を取り込む一部のテストだけが使う
pub(crate) fn shuffled_units(snapshot: &serde_json::Value, order: u64) -> serde_json::Value {
    let mut snapshot = snapshot.clone();
    let mut state = order.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    if let Some(units) = snapshot["units"].as_array_mut() {
        for i in (1..units.len()).rev() {
            let j = (next() % (i as u64 + 1)) as usize;
            units.swap(i, j);
        }
    }
    snapshot
}

/// ログの1ラウンドの盤面を置く。同じ部隊（ログのunit_id）は同じEntityのまま更新する。
pub(crate) fn place_snapshot(
    world: &mut World,
    md: &MasterDataRegistry,
    snapshot: &serde_json::Value,
    entities: &mut HashMap<u64, Entity>,
) {
    let seen = snapshot["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|unit| unit["unit_id"].as_u64().unwrap())
        .collect::<HashSet<_>>();
    entities.retain(|id, _| seen.contains(id));
    let strays = world
        .query_filtered::<Entity, With<Faction>>()
        .iter(world)
        .filter(|entity| !entities.values().any(|known| known == entity))
        .collect::<Vec<_>>();
    for entity in strays {
        world.despawn(entity);
    }
    let owners = snapshot["properties"]
        .as_array()
        .unwrap()
        .iter()
        .map(|property| {
            (
                (
                    property["x"].as_u64().unwrap() as usize,
                    property["y"].as_u64().unwrap() as usize,
                ),
                (
                    property["owner"]
                        .as_u64()
                        .map(|owner| PlayerId(owner as u32)),
                    property["capture_points"].as_u64().unwrap_or(0) as u32,
                ),
            )
        })
        .collect::<HashMap<_, _>>();
    for (position, mut property) in world
        .query::<(&GridPosition, &mut Property)>()
        .iter_mut(world)
    {
        if let Some((owner, points)) = owners.get(&(position.x, position.y)) {
            property.owner_id = *owner;
            property.capture_points = *points;
        }
    }
    for unit in snapshot["units"].as_array().unwrap() {
        let unit_type = md
            .unit_type_for_name(unit["unit_type"].as_str().unwrap())
            .unwrap();
        let stats = world
            .resource::<UnitRegistry>()
            .get_stats(unit_type)
            .unwrap()
            .clone();
        let owner = PlayerId(unit["player_id"].as_u64().unwrap() as u32);
        let id = unit["unit_id"].as_u64().unwrap();
        let fresh = (
            GridPosition {
                x: unit["x"].as_u64().unwrap() as usize,
                y: unit["y"].as_u64().unwrap() as usize,
            },
            Health {
                current: unit["hp"].as_u64().unwrap() as u32,
                max: 100,
            },
            Fuel {
                current: stats.max_fuel,
                max: stats.max_fuel,
            },
            Ammo {
                ammo1: stats.max_ammo1,
                max_ammo1: stats.max_ammo1,
                ammo2: stats.max_ammo2,
                max_ammo2: stats.max_ammo2,
            },
            HasMoved(false),
            ActionCompleted(false),
        );
        // ログの部隊番号は撃破の後に別の部隊へ使い回される。所有者か兵種が違えば別の部隊として置き直す
        if let Some(&entity) = entities.get(&id)
            && world.get_entity(entity).is_ok()
            && (world.get::<Faction>(entity).map(|faction| faction.0) != Some(owner)
                || world.get::<UnitStats>(entity).map(|stats| stats.unit_type) != Some(unit_type))
        {
            world.despawn(entity);
            entities.remove(&id);
        }
        let entity = match entities.get(&id) {
            Some(&entity) if world.get_entity(entity).is_ok() => {
                world.entity_mut(entity).insert(fresh);
                entity
            }
            _ => {
                let entity = world
                    .spawn((UnitId(uuid::Uuid::new_v4()), Faction(owner), stats.clone()))
                    .insert(fresh)
                    .id();
                entities.insert(id, entity);
                entity
            }
        };
        // 積荷は下で積み直すので、輸送の関係はいったん外す
        world.entity_mut(entity).remove::<Transporting>();
        if stats.max_cargo > 0 {
            world.entity_mut(entity).insert(CargoCapacity {
                max: stats.max_cargo,
                loaded: vec![],
            });
        }
    }
    // 輸送中の部隊を、エンジンの搭載処理と同じ形（盤外の座標・Transporting・輸送車の積荷リスト）で積む
    for unit in snapshot["units"].as_array().unwrap() {
        let Some(carrier_id) = unit["transporting_by"].as_u64() else {
            continue;
        };
        let cargo_id = unit["unit_id"].as_u64().unwrap();
        let cargo = entities[&cargo_id];
        let Some(&carrier) = entities.get(&carrier_id) else {
            // 輸送車がログに無い（通常は起きない）ときは積荷も置かない
            world.despawn(cargo);
            entities.remove(&cargo_id);
            continue;
        };
        // 盤面は手番の開始時点として置く。エンジンは手番の開始時に積荷の行動済みも解除するので、
        // 積荷も未行動で置く（行動済みにすると、ウォームアップで降ろす判断が再現されない）。
        world.entity_mut(cargo).insert((
            GridPosition { x: 9999, y: 9999 },
            Transporting(carrier),
            ActionCompleted(false),
        ));
        if let Some(mut capacity) = world.get_mut::<CargoCapacity>(carrier) {
            capacity.loaded.push(cargo);
        }
    }
}

/// ラウンドの終わりの資金（`metrics` の `pN_funds`）を置く。
pub(crate) fn place_funds(world: &mut World, metrics: &[serde_json::Value], round: u32) {
    let Some(metric) = metrics
        .iter()
        .find(|metric| metric["turn"].as_u64() == Some(u64::from(round)))
    else {
        return;
    };
    let mut players = world.resource_mut::<Players>();
    for player in players.0.iter_mut() {
        let key = format!("p{}_funds", player.id.0);
        if let Some(funds) = metric[key.as_str()].as_u64() {
            player.funds = funds as u32;
        }
    }
}

/// 盤面を対局ログの `strategic_history` と同じ形で書き出す（兵種名はマスターデータの名前）。
fn snapshot_json(world: &mut World, md: &MasterDataRegistry, round: u32) -> serde_json::Value {
    let name_of = |unit_type: UnitType| {
        md.units
            .keys()
            .find(|name| md.unit_type_for_name(&name.0).ok() == Some(unit_type))
            .map(|name| name.0.clone())
            .unwrap_or_default()
    };
    let transporting = world
        .query::<(Entity, &Transporting)>()
        .iter(world)
        // 積荷のEntity → 積んでいる輸送車のEntity
        .map(|(entity, transporting)| (entity, transporting.0))
        .collect::<HashMap<_, _>>();
    let units = world
        .query::<(Entity, &GridPosition, &Faction, &UnitStats, &Health)>()
        .iter(world)
        .map(|(entity, position, faction, stats, health)| {
            serde_json::json!({
                "unit_id": entity.to_bits(),
                "player_id": faction.0.0,
                "unit_type": name_of(stats.unit_type),
                "x": position.x,
                "y": position.y,
                "hp": health.current,
                "cost": stats.cost,
                "transporting_by": transporting.get(&entity).map(|carrier| carrier.to_bits()),
            })
        })
        .collect::<Vec<_>>();
    let properties = world
        .query::<(&GridPosition, &Property)>()
        .iter(world)
        .map(|(position, property)| {
            serde_json::json!({
                "x": position.x,
                "y": position.y,
                "owner": property.owner_id.map(|owner| owner.0),
                "capture_points": property.capture_points,
                "terrain": format!("{:?}", property.terrain),
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!({"turn": round, "units": units, "properties": properties})
}

/// `BRANCH_FORCED_PURCHASES` の購入の一覧と、`BRANCH_FORCED_PLAYERS` の固定する側。
fn forced_production() -> Option<ForcedProduction> {
    let path = std::env::var("BRANCH_FORCED_PURCHASES").ok()?;
    let list: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let purchases = list
        .as_array()
        .unwrap()
        .iter()
        .map(|item| ForcedPurchase {
            turn: item["turn"].as_u64().unwrap() as u32,
            player: PlayerId(item["player"].as_u64().unwrap() as u32),
            unit_type: serde_json::from_value(item["unit_type"].clone()).unwrap(),
            site: (
                item["x"].as_u64().unwrap() as usize,
                item["y"].as_u64().unwrap() as usize,
            ),
        })
        .collect();
    let players = std::env::var("BRANCH_FORCED_PLAYERS")
        .unwrap_or_else(|_| "1,2".into())
        .split(',')
        .filter_map(|id| id.trim().parse().ok().map(PlayerId))
        .collect();
    Some(ForcedProduction { players, purchases })
}

#[test]
#[ignore]
fn branch_sim() {
    let path = std::env::var("BRANCH_LOG").expect("BRANCH_LOG");
    let from = env_u32("BRANCH_FROM", 10);
    let turns = env_u32("BRANCH_TURNS", 8);
    let warmup = env_u32("BRANCH_WARMUP", 3);
    let map_name = std::env::var("BRANCH_MAP").unwrap_or_else(|_| "map_20".into());
    let subject = PlayerId(env_u32("BRANCH_PLAYER", 2));
    let out = std::env::var("BRANCH_OUT").expect("BRANCH_OUT");
    let log: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let result = &log["results"][0];
    let history = result["strategic_history"].as_array().unwrap();
    let metrics = result["metrics"].as_array().unwrap().clone();
    let snapshot_at = |round: u32| {
        history
            .iter()
            .find(|snapshot| snapshot["turn"].as_u64() == Some(u64::from(round)))
    };

    let md = MasterDataRegistry::load().unwrap();
    let (mut world, mut schedule) = engine::setup::initialize_world_from_master_data_with_topology(
        &md,
        &map_name,
        GridTopology::Hex,
    )
    .unwrap();
    world.insert_resource(GameRng::new(u64::from(env_u32("BRANCH_SEED", 1))));
    let mut settings = PlayerAiSettings::default();
    for id in [PlayerId(1), PlayerId(2)] {
        settings.set_version(
            id,
            if id == subject {
                AiVersion::V4
            } else {
                AiVersion::V200
            },
        );
    }
    world.insert_resource(settings);
    let subject_index = world
        .resource::<Players>()
        .0
        .iter()
        .position(|player| player.id == subject)
        .unwrap();
    let mut entities = HashMap::<u64, Entity>::new();

    // 1. 記憶を温める: 対象のAIの手番の判断だけを、ログの盤面で再現する。
    for round in from.saturating_sub(warmup + 1)..from.saturating_sub(1) {
        let Some(snapshot) = snapshot_at(round) else {
            continue;
        };
        place_snapshot(&mut world, &md, snapshot, &mut entities);
        place_funds(&mut world, &metrics, round);
        {
            let mut state = world.resource_mut::<MatchState>();
            state.current_turn_number = TurnNumber(round + 1);
            state.active_player_index = PlayerIndex(subject_index);
            state.current_phase = Phase::Main;
            state.game_over = None;
        }
        for _ in 0..400 {
            let action = execute_ai_turn(&mut world, subject);
            schedule.run(&mut world);
            if action.is_none() {
                break;
            }
        }
    }

    // 2. ラウンド from-1 の終わりの盤面から、両軍で対局を進める。
    //    BRANCH_FROM=1 は対局の初めから: ログの盤面は置かず、マップの初期盤面
    //    （初期化で手番 1 の開始処理まで済んでいる）のまま進める。
    if from > 1 {
        let start = snapshot_at(from - 1).expect("出発点の盤面がログにない");
        place_snapshot(&mut world, &md, start, &mut entities);
        place_funds(&mut world, &metrics, from - 1);
        {
            let last = world.resource::<Players>().0.len() - 1;
            let mut state = world.resource_mut::<MatchState>();
            state.current_turn_number = TurnNumber(from - 1);
            state.active_player_index = PlayerIndex(last);
            state.current_phase = Phase::EndTurn;
            state.game_over = None;
        }
        engine::systems::turn_management::advance_next_phase(&mut world);
    }
    schedule.run(&mut world);

    let mut rounds = vec![snapshot_json(&mut world, &md, from - 1)];
    // 分岐本番の攻撃を記録する（砲台の戦力の貢献を人間ログと比べるため）。
    let mut attack_cursor = world
        .resource::<Events<engine::events::UnitAttackedEvent>>()
        .get_cursor();
    let mut attacks = Vec::new();
    // 生産を固定する（分岐本番だけ。記憶を温めた手番の生産は盤面ごと上書きされるので関係しない）
    if let Some(forced) = forced_production() {
        world.insert_resource(forced);
    }
    // ここから先が分岐本番（標準エラーの診断行を、記憶を温めた手番の分と分けて読めるように）
    eprintln!("BRANCH start round {from}");
    loop {
        let (turn, active, over) = {
            let state = world.resource::<MatchState>();
            let players = world.resource::<Players>();
            (
                state.current_turn_number.0,
                players.0[state.active_player_index.0].id,
                state.game_over.is_some(),
            )
        };
        if over || turn >= from + turns {
            break;
        }
        for _ in 0..400 {
            // 撃破されたunitは消えるので、兵種と位置は命令の前に控えておく
            let types = world
                .query::<(Entity, &UnitStats)>()
                .iter(&world)
                .map(|(entity, stats)| (entity, stats.unit_type))
                .collect::<HashMap<_, _>>();
            let positions_before = world
                .query::<(Entity, &GridPosition)>()
                .iter(&world)
                .map(|(entity, position)| (entity, (position.x, position.y)))
                .collect::<HashMap<_, _>>();
            let action = execute_ai_turn(&mut world, active);
            schedule.run(&mut world);
            // 攻撃した場所（命令の後の位置。撃破されていれば命令の前の位置）と、その地形
            let positions_after = world
                .query::<(Entity, &GridPosition)>()
                .iter(&world)
                .map(|(entity, position)| (entity, (position.x, position.y)))
                .collect::<HashMap<_, _>>();
            let place = |entity: Entity| {
                let (x, y) = positions_after
                    .get(&entity)
                    .or_else(|| positions_before.get(&entity))
                    .copied()?;
                let terrain = world.resource::<Map>().get_terrain(x, y)?;
                Some(serde_json::json!([x, y, format!("{terrain:?}")]))
            };
            let events = world.resource::<Events<engine::events::UnitAttackedEvent>>();
            for event in attack_cursor.read(events) {
                let type_of = |entity: Entity| {
                    types
                        .get(&entity)
                        .map(|unit_type| format!("{unit_type:?}"))
                        .unwrap_or_default()
                };
                attacks.push(serde_json::json!({
                    "round": turn,
                    "player": active.0,
                    "attacker": event.attacker.to_bits(),
                    "attacker_type": type_of(event.attacker),
                    "defender": event.defender.to_bits(),
                    "defender_type": type_of(event.defender),
                    "damage_dealt": event.damage_dealt,
                    "defender_hp_before": event.defender_hp_before,
                    "defender_hp_after": event.defender_hp_after,
                    "counter_damage_dealt": event.counter_damage_dealt,
                    "attacker_hp_before": event.attacker_hp_before,
                    "attacker_hp_after": event.attacker_hp_after,
                    "attacker_at": place(event.attacker),
                    "defender_at": place(event.defender),
                }));
            }
            if action.is_none() {
                break;
            }
        }
        let last = world.resource::<Players>().0.last().unwrap().id;
        if active == last {
            rounds.push(snapshot_json(&mut world, &md, turn));
            eprintln!("BRANCH round {turn} done");
        }
    }
    let output = serde_json::json!({"results": [{"strategic_history": rounds, "attacks": attacks, "from": from, "turns": turns}]});
    std::fs::write(&out, serde_json::to_string(&output).unwrap()).unwrap();
}
