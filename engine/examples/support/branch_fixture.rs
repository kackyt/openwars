//! 対局ログから盤面と資金を復元する共通処理。
use bevy_ecs::prelude::*;
use engine::components::*;
use engine::resources::master_data::MasterDataRegistry;
use engine::resources::*;
use std::collections::{HashMap, HashSet};

/// 盤面の部隊の並びを `order` から決まる順に並べ替えた盤面（Fisher–Yates、乱数は xorshift）。
#[allow(dead_code)] // 一部の調査ツールだけが使う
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
#[allow(dead_code)] // 資金を復元しない調査もある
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
