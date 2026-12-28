//! 首都への陸路が分かれるとき、進路全体の増援需要と要所の現況を分けて伝える。

use super::Plan;
use crate::advisor::moves::Cell;
use crate::ai::v4::capital_route::{
    force_demand::{RoutePostureMemory, same_land_route_force_demands},
    topology::same_land_route_fronts,
};
use crate::components::{Faction, GridPosition, Health, Transporting, UnitStats};
use crate::resources::{Map, MovementType, Terrain};
use serde::Serialize;

/// 要所の周囲を説明する範囲。移動力や攻撃の射程ではない。
const LOCAL_RADIUS: u32 = 3;

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct RouteView {
    pub at: Cell,
    pub landmark: &'static str,
    pub radius: u32,
    pub own_units: usize,
    pub enemy_units: usize,
    /// 要所周辺に限った、費用を残り HP で補正した戦力の比較。
    pub local_balance: &'static str,
    /// 以下は首都への進路全体についての比較。内部点は出さない。
    pub short_of_force: bool,
    pub best_capture_opportunity: bool,
    pub highest_demand: bool,
    pub main_effort: bool,
    /// 今増援するなら何のためか。V4 の主攻や生産先自体は変えない。
    pub reinforce_for: Option<&'static str>,
}

/// 全進路が同じ値なら、優先順位があるように見せない。
fn leads(value: u64, values: impl Iterator<Item = u64>) -> bool {
    let mut ahead = false;
    for other in values {
        if other > value {
            return false;
        }
        ahead |= value > other;
    }
    ahead
}

pub(super) fn views(plan: &Plan<'_>) -> Vec<RouteView> {
    let world = plan.world;
    let player = plan.player;
    let Some(island) = plan.properties.iter().find_map(|(&(y, x), p)| {
        (p.terrain == Terrain::Capital && p.owner_id == Some(player))
            .then(|| plan.island_of(GridPosition { x, y }))
            .flatten()
    }) else {
        return Vec::new();
    };
    let fronts = same_land_route_fronts(world, player, island);
    if fronts.len() < 2 {
        return Vec::new();
    }
    let demands = same_land_route_force_demands(world, player, island);
    let main = world
        .get_resource::<RoutePostureMemory>()
        .and_then(|m| m.by_player.get(&player))
        .and_then(|decision| decision.main_route_key);
    let map = world.resource::<Map>();
    let mut routes: Vec<_> = fronts
        .into_iter()
        .zip(&demands)
        .map(|(front, demand)| {
            let mut count = [0; 2];
            let mut power = [0u64; 2];
            for entity in world.iter_entities() {
                let (Some(pos), Some(side), Some(stats), Some(hp)) = (
                    entity.get::<GridPosition>(),
                    entity.get::<Faction>(),
                    entity.get::<UnitStats>(),
                    entity.get::<Health>(),
                ) else {
                    continue;
                };
                if entity.contains::<Transporting>()
                    || matches!(stats.movement_type, MovementType::Air | MovementType::Ship)
                    || map.distance(front.x, front.y, pos.x, pos.y) > LOCAL_RADIUS
                {
                    continue;
                }
                let i = usize::from(side.0 != player);
                count[i] += 1;
                power[i] +=
                    u64::from(stats.cost) * u64::from(hp.current) / u64::from(hp.max.max(1));
            }
            RouteView {
                at: front.into(),
                landmark: if map.get_terrain(front.x, front.y) == Some(Terrain::Bridge) {
                    "橋"
                } else {
                    "進路の要所"
                },
                radius: LOCAL_RADIUS,
                own_units: count[0],
                enemy_units: count[1],
                local_balance: match power[0].cmp(&power[1]) {
                    std::cmp::Ordering::Greater => "自軍優勢",
                    std::cmp::Ordering::Less => "敵軍優勢",
                    std::cmp::Ordering::Equal if count == [0, 0] => "両軍とも不在",
                    std::cmp::Ordering::Equal => "互角",
                },
                short_of_force: demand.force_deficit_value > 0,
                best_capture_opportunity: leads(
                    demand.opportunity_value,
                    demands.iter().map(|d| d.opportunity_value),
                ),
                highest_demand: leads(demand.demand_value, demands.iter().map(|d| d.demand_value)),
                main_effort: main == Some(front),
                reinforce_for: None,
            }
        })
        .collect();
    // 局地でも進路全体でも劣勢なら、長期的な配分より先に守りを立て直す。
    // 同じ条件の進路が複数あれば、座標順だけで一方に決めない。
    let defense = |r: &RouteView| r.short_of_force && r.local_balance == "敵軍優勢";
    let opportunity = |r: &RouteView| r.short_of_force && r.best_capture_opportunity;
    let urgent = routes.iter().any(defense);
    let open = routes.iter().any(opportunity);
    let concentrated = routes.iter().any(|r| r.main_effort);
    for r in &mut routes {
        r.reinforce_for = if urgent {
            defense(r).then_some("自軍側で敵の進出を止める")
        } else if open {
            opportunity(r).then_some("手薄な進路に増援し、拠点攻略に備える")
        } else if concentrated {
            r.main_effort.then_some("主攻を支える")
        } else {
            r.highest_demand.then_some("進路全体の増援需要を満たす")
        };
    }
    routes
}
