//! 兵種の性能と相性。LLM が助言の根拠にする。盤面は読むだけで、変えない。

use bevy_ecs::prelude::World;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;

use super::moves::UnitTypeKey;
use crate::resources::{DamageChart, UnitRegistry};
use crate::systems::combat::is_indirect_attack;

/// 搭載できる部隊。
#[derive(Serialize)]
struct Cargo {
    capacity: u32,
    types: Vec<UnitTypeKey>,
}

/// 1 兵種の性能。
#[derive(Serialize)]
struct UnitInfo {
    #[serde(rename = "type")]
    unit_type: UnitTypeKey,
    name: &'static str,
    cost: u32,
    movement: u32,
    fuel: u32,
    /// 航空機と艦船が、毎手番減る燃料
    daily_fuel: u32,
    /// 攻撃できる距離の最小と最大
    range: [u32; 2],
    /// 間接攻撃になる距離。反撃を受けず、移動した手番には撃てない。
    /// 直接攻撃もできる兵種があるので、兵種ごとの可否ではなく距離で示す
    indirect_distances: Vec<u32>,
    can_capture: bool,
    can_supply: bool,
    cargo: Option<Cargo>,
    /// 指定した相手への基礎ダメージ（満タンの HP 100 に対する値）。撃てない相手は含めない
    damage: BTreeMap<String, u32>,
}

#[derive(Deserialize)]
struct Request {
    types: Vec<UnitTypeKey>,
    /// 相性を知りたい相手
    #[serde(default)]
    against: Vec<UnitTypeKey>,
}

fn describe(world: &World, key: UnitTypeKey, against: &[UnitTypeKey]) -> Option<UnitInfo> {
    let stats = world.get_resource::<UnitRegistry>()?.get_stats(key.0)?;
    let chart = world.get_resource::<DamageChart>()?;
    let damage = against
        .iter()
        .filter_map(|target| {
            let base = chart
                .get_base_damage(key.0, target.0)
                .or_else(|| chart.get_base_damage_secondary(key.0, target.0))
                .filter(|base| *base > 0)?;
            Some((format!("{:?}", target.0).to_lowercase(), base))
        })
        .collect();
    Some(UnitInfo {
        unit_type: key,
        name: key.0.as_str(),
        cost: stats.cost,
        movement: stats.max_movement,
        fuel: stats.max_fuel,
        daily_fuel: stats.daily_fuel_consumption,
        range: [stats.min_range, stats.max_range],
        indirect_distances: (stats.min_range..=stats.max_range)
            .filter(|distance| is_indirect_attack(*distance))
            .collect(),
        can_capture: stats.can_capture,
        can_supply: stats.can_supply,
        cargo: (stats.max_cargo > 0).then(|| Cargo {
            capacity: stats.max_cargo,
            types: stats
                .loadable_unit_types
                .iter()
                .copied()
                .map(UnitTypeKey)
                .collect(),
        }),
        damage,
    })
}

/// `{"types": [...], "against": [...]}` に `{"units": [...]}` を返す。読めなければ `error`。
pub fn unit_catalog_json(world: &World, request: &str) -> String {
    let units = serde_json::from_str::<Request>(request)
        .ok()
        .filter(|request| !request.types.is_empty())
        .and_then(|request| {
            request
                .types
                .iter()
                .map(|key| describe(world, *key, &request.against))
                .collect::<Option<Vec<_>>>()
        });
    match units {
        Some(units) => json!({ "units": units }),
        None => json!({ "error": {
            "code": "invalid_request",
            "message": "types に、調べる兵種を書いてください",
        } }),
    }
    .to_string()
}
