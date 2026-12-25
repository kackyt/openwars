//! 単一橋ボトルネック（小規模マップ限定。1マス幅の関節点コリドーで両首都の陸塊が結ばれ、
//! 海空の迂回施設がない盤面）の地形解析と公開エントリ。
//!
//! マップ名・座標・兵種名のハードコードは行わず、地形グラフの関節点と
//! マスターデータ属性（移動可否・射程・コスト・基礎ダメージ・占領可否・不動性）だけで判定する。

mod production;
mod tactics;

#[cfg(test)]
mod tests;

pub(crate) use tactics::decide_action;

use std::collections::VecDeque;

use bevy_ecs::prelude::*;

use crate::ai::strategy_profile::SMALL_MAP_MAX_CELLS;
use crate::ai::v4::BoardScan;
use crate::ai::v4::operation::SlotKind;
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, PlayerId, Property};
use crate::resources::master_data::{MasterDataRegistry, supply_types};
use crate::resources::{Map, MovementType, Terrain, UnitType};
use crate::systems::movement::get_valid_movement_cost;

/// 単一橋とみなす最小の関節点（1マス除去で首都間が分断される地上マス）数。
const MIN_BRIDGE_CORRIDOR_LEN: usize = 2;

/// 盤面の地形だけで決まる単一橋ボトルネック構造。
#[derive(Debug, Clone)]
pub(crate) struct SingleBridgeFront {
    /// 自軍首都から敵首都へ近い順に並んだ1マス幅の関節点列（橋の通路）。
    pub(crate) corridor: Vec<GridPosition>,
    /// `corridor` の高速判定用集合。
    pub(crate) corridor_set: HashSet<GridPosition>,
    /// `corridor` を除いて自軍首都から到達できる地上マス。
    pub(crate) near_side: HashSet<GridPosition>,
    /// `corridor` を除いて敵首都から到達できる地上マス。
    pub(crate) far_side: HashSet<GridPosition>,
    /// 自陣側で橋入口に隣接し、生産施設ではない脇砲座候補マス（座標順）。
    pub(crate) flank_batteries: Vec<GridPosition>,
    /// 自陣側で橋入口に隣接する地上補給可能な生産拠点。
    pub(crate) front_city: Option<GridPosition>,
    /// 敵陣側で敵側橋入口に隣接する地上マス（敵橋頭堡、座標順）。
    pub(crate) enemy_bridgehead: Vec<GridPosition>,
    /// `enemy_bridgehead` の高速判定用集合。
    pub(crate) enemy_bridgehead_set: HashSet<GridPosition>,
    /// 敵首都座標。
    pub(crate) enemy_capital: GridPosition,
}

/// 単一橋生産計画が返す1件の購入指示。
#[derive(Debug, Clone, Copy)]
pub(in crate::ai::v4) struct BridgePurchase {
    pub(in crate::ai::v4) fac: GridPosition,
    pub(in crate::ai::v4) unit_type: UnitType,
    pub(in crate::ai::v4) role: SlotKind,
    pub(in crate::ai::v4) anchor: GridPosition,
}

impl SingleBridgeFront {
    /// 自軍首都側の橋入口（`corridor` 先頭）。
    pub(crate) fn near_entry(&self) -> GridPosition {
        self.corridor[0]
    }

    /// 小規模マップで、`ours` と `theirs` の両地上拠点群の間に
    /// 1マス除去で分断される関節点が2つ以上あるか。
    /// 陣地線選定（`hold_line::terrain::select_terrain_line`）からも参照する。
    pub(crate) fn is_single_bridge_cut(
        map: &Map,
        registry: &MasterDataRegistry,
        ours: &[GridPosition],
        theirs: &[GridPosition],
    ) -> bool {
        if map.width * map.height > SMALL_MAP_MAX_CELLS {
            return false;
        }
        let ground = ground_passable_set(map, registry, MovementType::Infantry);
        let from_ours = bfs_reachable(map, &ground, ours, None);
        if !theirs.iter().any(|p| from_ours.contains(p)) {
            return false;
        }
        let excluded: HashSet<GridPosition> = ours.iter().chain(theirs.iter()).copied().collect();
        let mut cuts = 0usize;
        for &pos in &from_ours {
            if excluded.contains(&pos) {
                continue;
            }
            let reached = bfs_reachable(map, &ground, ours, Some(pos));
            if !theirs.iter().any(|p| reached.contains(p)) {
                cuts += 1;
                if cuts >= MIN_BRIDGE_CORRIDOR_LEN {
                    return true;
                }
            }
        }
        false
    }

    /// 地形と両首都から小規模単一橋構造を検出する。
    /// 海空迂回施設（空港・港）がある盤面や大規模マップは対象外。
    pub(crate) fn observe(
        map: &Map,
        registry: &MasterDataRegistry,
        own_capital: GridPosition,
        enemy_capital: GridPosition,
        has_bypass_facility: bool,
    ) -> Option<Self> {
        if has_bypass_facility || map.width * map.height > SMALL_MAP_MAX_CELLS {
            return None;
        }
        // 歩兵・戦車の両方で首都間が陸路接続している必要がある（山岳隘路・離島は対象外）。
        let inf_ground = ground_passable_set(map, registry, MovementType::Infantry);
        let tank_ground = ground_passable_set(map, registry, MovementType::Tank);
        let from_own_inf = bfs_reachable(map, &inf_ground, &[own_capital], None);
        if !from_own_inf.contains(&enemy_capital) {
            return None;
        }
        let from_own_tank = bfs_reachable(map, &tank_ground, &[own_capital], None);
        if !from_own_tank.contains(&enemy_capital) {
            return None;
        }

        // 両首都から到達可能なマスの中から、1マス除去で歩兵連結が切れる関節点を列挙する。
        let mut corridor: Vec<GridPosition> = from_own_inf
            .iter()
            .copied()
            .filter(|&pos| pos != own_capital && pos != enemy_capital)
            .filter(|&pos| {
                !bfs_reachable(map, &inf_ground, &[own_capital], Some(pos)).contains(&enemy_capital)
            })
            .collect();
        if corridor.len() < MIN_BRIDGE_CORRIDOR_LEN {
            return None;
        }

        let own_dists = bfs_distances(map, &inf_ground, own_capital);
        corridor
            .sort_unstable_by_key(|p| (own_dists.get(p).copied().unwrap_or(usize::MAX), p.y, p.x));
        let corridor_set: HashSet<GridPosition> = corridor.iter().copied().collect();
        let near_side = bfs_reachable_excluding(map, &inf_ground, own_capital, &corridor_set);
        let far_side = bfs_reachable_excluding(map, &inf_ground, enemy_capital, &corridor_set);
        if near_side.is_empty() || far_side.is_empty() {
            return None;
        }

        let near_entry = corridor[0];
        let far_entry = *corridor.last().expect("corridor is non-empty");

        let mut flank_batteries = Vec::new();
        let mut front_city = None;
        for (ax, ay) in map.get_adjacent(near_entry.x, near_entry.y) {
            let pos = GridPosition { x: ax, y: ay };
            if !near_side.contains(&pos) {
                continue;
            }
            let Some(terrain) = map.get_terrain(ax, ay) else {
                continue;
            };
            if is_ground_production_terrain(registry, terrain) {
                if front_city.is_none_or(|prev: GridPosition| (pos.y, pos.x) < (prev.y, prev.x)) {
                    front_city = Some(pos);
                }
            } else {
                flank_batteries.push(pos);
            }
        }
        flank_batteries.sort_unstable_by_key(|p| (p.y, p.x));

        let mut enemy_bridgehead: Vec<GridPosition> = map
            .get_adjacent(far_entry.x, far_entry.y)
            .into_iter()
            .map(|(x, y)| GridPosition { x, y })
            .filter(|pos| far_side.contains(pos))
            .collect();
        enemy_bridgehead.sort_unstable_by_key(|p| (p.y, p.x));
        let enemy_bridgehead_set: HashSet<GridPosition> =
            enemy_bridgehead.iter().copied().collect();

        Some(Self {
            corridor,
            corridor_set,
            near_side,
            far_side,
            flank_batteries,
            front_city,
            enemy_bridgehead,
            enemy_bridgehead_set,
            enemy_capital,
        })
    }

    /// `World` から指定プレイヤー視点の単一橋構造を検出する。
    pub(crate) fn observe_world(world: &World, player_id: PlayerId) -> Option<Self> {
        let map = world.get_resource::<Map>()?;
        let registry = world.get_resource::<MasterDataRegistry>()?;
        let mut own_capital = None;
        let mut enemy_capital = None;
        let mut has_bypass = false;
        for entity in world.iter_entities() {
            let (Some(pos), Some(prop)) = (entity.get::<GridPosition>(), entity.get::<Property>())
            else {
                continue;
            };
            if matches!(prop.terrain, Terrain::Airport | Terrain::Port) {
                has_bypass = true;
            }
            if prop.terrain == Terrain::Capital {
                if prop.owner_id == Some(player_id) {
                    own_capital = Some(*pos);
                } else if prop.owner_id.is_some() {
                    enemy_capital = Some(*pos);
                }
            }
        }
        Self::observe(map, registry, own_capital?, enemy_capital?, has_bypass)
    }

    /// `BoardScan` から単一橋構造を検出する。
    pub(in crate::ai::v4) fn observe_scan(scan: &BoardScan) -> Option<Self> {
        let own_capital = scan.capital_position?;
        let map = &scan.map;
        let registry = &scan.master_data;
        let mut has_bypass = false;
        let mut enemy_capital = None;
        for y in 0..map.height {
            for x in 0..map.width {
                let Some(terrain) = map.get_terrain(x, y) else {
                    continue;
                };
                if matches!(terrain, Terrain::Airport | Terrain::Port) {
                    has_bypass = true;
                }
                if terrain == Terrain::Capital {
                    let pos = GridPosition { x, y };
                    if pos != own_capital && enemy_capital.is_none() {
                        enemy_capital = Some(pos);
                    }
                }
            }
        }
        Self::observe(map, registry, own_capital, enemy_capital?, has_bypass)
    }
}

/// 地上部隊を生産・補給できる施設地形か（マスターデータの `supply_type` と生産可否から判定）。
pub(super) fn is_ground_production_terrain(
    registry: &MasterDataRegistry,
    terrain: Terrain,
) -> bool {
    let name = terrain.as_str();
    registry.is_production_facility(name)
        && registry
            .get_landscape_by_name(name)
            .and_then(|rec| rec.supply_type.as_deref())
            == Some(supply_types::GROUND)
}

/// 指定移動種別で通行可能な地上マス集合を返す。
fn ground_passable_set(
    map: &Map,
    registry: &MasterDataRegistry,
    movement_type: MovementType,
) -> HashSet<GridPosition> {
    let mut set = HashSet::default();
    for y in 0..map.height {
        for x in 0..map.width {
            if let Some(terrain) = map.get_terrain(x, y)
                && get_valid_movement_cost(registry, movement_type, terrain).is_some()
            {
                set.insert(GridPosition { x, y });
            }
        }
    }
    set
}

/// `blocked` を1マス除いたグラフ上で `starts` から到達可能なマス集合を返す。
fn bfs_reachable(
    map: &Map,
    passable: &HashSet<GridPosition>,
    starts: &[GridPosition],
    blocked: Option<GridPosition>,
) -> HashSet<GridPosition> {
    let mut visited = HashSet::default();
    let mut queue = VecDeque::new();
    for &start in starts {
        if passable.contains(&start) && blocked != Some(start) && visited.insert(start) {
            queue.push_back(start);
        }
    }
    while let Some(pos) = queue.pop_front() {
        for (ax, ay) in map.get_adjacent(pos.x, pos.y) {
            let next = GridPosition { x: ax, y: ay };
            if passable.contains(&next) && blocked != Some(next) && visited.insert(next) {
                queue.push_back(next);
            }
        }
    }
    visited
}

/// `excluded` 集合を除いたグラフ上で `start` から到達可能なマス集合を返す。
fn bfs_reachable_excluding(
    map: &Map,
    passable: &HashSet<GridPosition>,
    start: GridPosition,
    excluded: &HashSet<GridPosition>,
) -> HashSet<GridPosition> {
    let mut visited = HashSet::default();
    let mut queue = VecDeque::new();
    if passable.contains(&start) && !excluded.contains(&start) && visited.insert(start) {
        queue.push_back(start);
    }
    while let Some(pos) = queue.pop_front() {
        for (ax, ay) in map.get_adjacent(pos.x, pos.y) {
            let next = GridPosition { x: ax, y: ay };
            if passable.contains(&next) && !excluded.contains(&next) && visited.insert(next) {
                queue.push_back(next);
            }
        }
    }
    visited
}

/// `start` からのグラフ最短距離マップを返す。
fn bfs_distances(
    map: &Map,
    passable: &HashSet<GridPosition>,
    start: GridPosition,
) -> HashMap<GridPosition, usize> {
    let mut dists = HashMap::default();
    let mut queue = VecDeque::new();
    if passable.contains(&start) {
        dists.insert(start, 0);
        queue.push_back(start);
    }
    while let Some(pos) = queue.pop_front() {
        let next_dist = dists[&pos] + 1;
        for (ax, ay) in map.get_adjacent(pos.x, pos.y) {
            let next = GridPosition { x: ax, y: ay };
            if passable.contains(&next) && !dists.contains_key(&next) {
                dists.insert(next, next_dist);
                queue.push_back(next);
            }
        }
    }
    dists
}
