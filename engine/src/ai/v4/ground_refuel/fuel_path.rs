//! 地形ベースの最少燃料経路探索（Dijkstra）。
//!
//! ゲームルール（コミット `f86a510` 以降）では、移動時の消費燃料は歩数ではなく
//! **使った移動力（地形進入コストの合計）** と等しい。
//! また、進入コストが最大移動力を超える地形（例: 軽戦車 mv=4 にとっての川 cost=6）は
//! 通行不可として除外する。

use super::{Cell, FuelCost, TurnCount};
use crate::ai::context::board::{BoardUnit, PlayerBoard};
use crate::collections::{HashMap, HashSet};
use crate::components::PlayerId;
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{Map, MovementType};
use crate::systems::movement::get_valid_movement_cost;
use crate::systems::turn_management::can_resupply_on_terrain;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// 経路探索の結果。経路自体が無い場合を燃料不足と明確に区別する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FuelPathResult {
    /// 目的セル群に到達可能（最少消費燃料＝最小移動コスト合計、概算手番数）。
    Reachable {
        fuel: FuelCost,
        est_turns: TurnCount,
        goal: Cell,
    },
    /// 地形上は通行可能な経路が存在しない（または敵ユニット等で完全遮断）。
    Unreachable,
}

/// 距離場キャッシュのキー。同じ移動タイプでも最大移動力によって通行可能な地形が異なるため
/// （例: 軽戦車 mv=4 は川 cost=6 不可、中戦車 mv=6 は川 cost=6 可）、必ず両方を含める。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct MovementProfile {
    pub movement_type: MovementType,
    pub max_movement: u32,
}

impl MovementProfile {
    pub(crate) fn from_unit(unit: &BoardUnit) -> Self {
        Self {
            movement_type: unit.stats.movement_type,
            max_movement: unit.stats.max_movement,
        }
    }
}

/// ユニットがこの地形へ1手番で進入できるか（進入コストが最大移動力を超える地形は不可）。
#[inline]
pub(crate) fn passable_step_cost(
    registry: &MasterDataRegistry,
    movement_type: MovementType,
    max_movement: u32,
    terrain: crate::resources::Terrain,
) -> Option<u32> {
    let cost = get_valid_movement_cost(registry, movement_type, terrain)?;
    (cost <= max_movement).then_some(cost)
}

/// 現在地に隣接する地形のうち、進入可能な最小移動コスト（正の燃料での自走不能判定用）。
pub(crate) fn min_adjacent_passable_cost(
    map: &Map,
    registry: &MasterDataRegistry,
    movement_type: MovementType,
    max_movement: u32,
    pos: Cell,
) -> Option<u32> {
    map.get_adjacent(pos.0, pos.1)
        .into_iter()
        .filter_map(|(nx, ny)| {
            let terrain = map.get_terrain(nx, ny)?;
            passable_step_cost(registry, movement_type, max_movement, terrain)
        })
        .min()
}

/// 手番ごとの移動力の使い残しを考慮した1歩遷移。
#[inline]
fn advance_turn_mp(turns: u32, mp_in_turn: u32, step_cost: u32, max_movement: u32) -> (u32, u32) {
    if turns == 0 {
        (1, step_cost)
    } else if mp_in_turn.saturating_add(step_cost) <= max_movement {
        (turns, mp_in_turn + step_cost)
    } else {
        (turns.saturating_add(1), step_cost)
    }
}

/// 開始セルから残燃料 `fuel_budget` 以内で到達可能な全セルについて、
/// **手番ごとの移動力の使い残し**を考慮した最早到着手番と、その同一経路の消費燃料を返す。
///
/// 状態優先順: `(turns, mp_in_turn, used_fuel)`（最小）。
/// 展開済み最小燃料 `best_expanded_fuel` による Pareto 支配判定を行い、
/// 早いが燃料を多く使う経路が、同じまたは遅いが省燃料で続行可能な経路を消さないようにする。
/// 敵占有セルは終点としても通過点としても除外する。
pub(crate) fn forward_turn_aware_within_budget(
    map: &Map,
    registry: &MasterDataRegistry,
    movement_type: MovementType,
    max_movement: u32,
    start: Cell,
    fuel_budget: u32,
    enemy_cells: &HashSet<Cell>,
) -> HashMap<Cell, (FuelCost, TurnCount)> {
    // すでに展開された状態の中で最小の消費燃料（pop 順が `(turns, mp_in_turn, used_fuel)` 昇順なので
    // 以降の到達は必ず `(turns, mp_in_turn)` が劣るか同等。したがって `used_fuel >= min_f` なら完全支配）。
    // 盤面を直接添字にし、展開のたびに座標をハッシュしない。
    let mut best_expanded_fuel = vec![None; map.tiles.len()];
    let mut first_arrival: HashMap<Cell, (FuelCost, TurnCount)> = HashMap::default();
    if map.get_terrain(start.0, start.1).is_none() {
        return first_arrival;
    }
    let mut heap: BinaryHeap<Reverse<(u32, u32, u32, Cell)>> = BinaryHeap::new();
    heap.push(Reverse((0u32, 0u32, 0u32, start)));

    while let Some(Reverse((turns, mp_in_turn, used_fuel, pos))) = heap.pop() {
        if best_expanded_fuel[pos.1 * map.width + pos.0].is_some_and(|min_f| used_fuel >= min_f) {
            continue;
        }
        best_expanded_fuel[pos.1 * map.width + pos.0] = Some(used_fuel);
        first_arrival
            .entry(pos)
            .or_insert((FuelCost(used_fuel), TurnCount(turns)));

        for (nx, ny) in map.get_adjacent(pos.0, pos.1) {
            let next = (nx, ny);
            if enemy_cells.contains(&next) {
                continue;
            }
            let Some(terrain) = map.get_terrain(nx, ny) else {
                continue;
            };
            let Some(step_cost) =
                passable_step_cost(registry, movement_type, max_movement, terrain)
            else {
                continue;
            };
            let next_fuel = used_fuel.saturating_add(step_cost);
            if next_fuel > fuel_budget {
                continue;
            }
            if best_expanded_fuel[ny * map.width + nx].is_some_and(|min_f| next_fuel >= min_f) {
                continue;
            }
            let (next_turns, next_mp) = advance_turn_mp(turns, mp_in_turn, step_cost, max_movement);
            heap.push(Reverse((next_turns, next_mp, next_fuel, next)));
        }
    }

    first_arrival
}

/// 開始セルから目的地集合 `goals` へ、燃料予算 `fuel_budget` 以内かつ
/// 手番ごとの移動力の使い残しを考慮した最早到着手番と同一経路の消費燃料を返す。
///
/// 展開済み最小燃料による Pareto 支配判定を行い、省燃料の成立経路を落とさない。
#[allow(clippy::too_many_arguments)]
pub(crate) fn min_turns_and_fuel_to_any(
    map: &Map,
    registry: &MasterDataRegistry,
    movement_type: MovementType,
    max_movement: u32,
    start: Cell,
    goals: &[Cell],
    fuel_budget: u32,
    blocked_cells: Option<&HashSet<Cell>>,
) -> Option<(FuelCost, TurnCount)> {
    if goals.is_empty() {
        return None;
    }
    if goals.contains(&start) {
        return Some((FuelCost(0), TurnCount(0)));
    }
    map.get_terrain(start.0, start.1)?;
    // 盤面を直接添字にし、展開のたびに座標をハッシュしない。
    let mut best_expanded_fuel = vec![None; map.tiles.len()];
    let mut heap: BinaryHeap<Reverse<(u32, u32, u32, Cell)>> = BinaryHeap::new();
    heap.push(Reverse((0u32, 0u32, 0u32, start)));

    while let Some(Reverse((turns, mp_in_turn, used_fuel, pos))) = heap.pop() {
        if best_expanded_fuel[pos.1 * map.width + pos.0].is_some_and(|min_f| used_fuel >= min_f) {
            continue;
        }
        best_expanded_fuel[pos.1 * map.width + pos.0] = Some(used_fuel);
        if goals.contains(&pos) {
            return Some((FuelCost(used_fuel), TurnCount(turns)));
        }
        for (nx, ny) in map.get_adjacent(pos.0, pos.1) {
            let next = (nx, ny);
            if blocked_cells.is_some_and(|blocked| blocked.contains(&next))
                && !goals.contains(&next)
            {
                continue;
            }
            let Some(terrain) = map.get_terrain(nx, ny) else {
                continue;
            };
            let Some(step_cost) =
                passable_step_cost(registry, movement_type, max_movement, terrain)
            else {
                continue;
            };
            let next_fuel = used_fuel.saturating_add(step_cost);
            if next_fuel > fuel_budget {
                continue;
            }
            if best_expanded_fuel[ny * map.width + nx].is_some_and(|min_f| next_fuel >= min_f) {
                continue;
            }
            let (next_turns, next_mp) = advance_turn_mp(turns, mp_in_turn, step_cost, max_movement);
            heap.push(Reverse((next_turns, next_mp, next_fuel, next)));
        }
    }
    None
}

/// 逆方向探索は盤面の大半を訪れる。到達不能だけを None として保持する。
#[derive(Clone)]
pub(crate) struct FuelField {
    width: usize,
    costs: Vec<Option<(FuelCost, u32)>>,
}

impl FuelField {
    pub(crate) fn get(&self, &(x, y): &Cell) -> Option<&(FuelCost, u32)> {
        if x >= self.width {
            return None;
        }
        self.costs
            .get(y.checked_mul(self.width)?.checked_add(x)?)?
            .as_ref()
    }
}

/// 目的地集合 `goals` から全セルへの多始点逆方向最少燃料距離場（Dijkstra）。
///
/// 値: `(最少消費燃料, 最少移動コスト合計)`（消費燃料＝移動コスト合計のため両者は一致）。
/// 占有を無視した静的距離場として、または敵占有セル集合を `blocked_cells` に渡した
/// 動的距離場として使える。
pub(crate) fn reverse_min_fuel_field(
    map: &Map,
    registry: &MasterDataRegistry,
    movement_type: MovementType,
    max_movement: u32,
    goals: &[Cell],
    blocked_cells: Option<&HashSet<Cell>>,
) -> FuelField {
    let mut costs = vec![None; map.tiles.len()];
    let mut blocked = vec![false; map.tiles.len()];
    for &(x, y) in blocked_cells.into_iter().flatten() {
        if x < map.width && y < map.height {
            blocked[y * map.width + x] = true;
        }
    }
    let mut heap: BinaryHeap<Reverse<(u32, Cell)>> = BinaryHeap::new();
    for &goal in goals {
        if map.get_terrain(goal.0, goal.1).is_none() || costs[goal.1 * map.width + goal.0].is_some()
        {
            continue;
        }
        costs[goal.1 * map.width + goal.0] = Some((FuelCost(0), 0));
        heap.push(Reverse((0u32, goal)));
    }

    while let Some(Reverse((cost, pos))) = heap.pop() {
        if costs[pos.1 * map.width + pos.0].is_some_and(|(_, best)| cost > best) {
            continue;
        }
        // 逆方向探索: `next -> pos` の移動消費燃料（進入コスト）は `pos` 側の地形コスト。
        let Some(pos_terrain) = map.get_terrain(pos.0, pos.1) else {
            continue;
        };
        let Some(enter_pos_cost) =
            passable_step_cost(registry, movement_type, max_movement, pos_terrain)
        else {
            continue;
        };
        for (nx, ny) in map.get_adjacent(pos.0, pos.1) {
            let next = (nx, ny);
            let index = ny * map.width + nx;
            if blocked[index] {
                continue;
            }
            let next_cost = cost.saturating_add(enter_pos_cost);
            if costs[index].is_none_or(|(_, best)| next_cost < best) {
                costs[index] = Some((FuelCost(next_cost), next_cost));
                heap.push(Reverse((next_cost, next)));
            }
        }
    }
    FuelField {
        width: map.width,
        costs,
    }
}

/// 1つの開始セルから目的地集合までの地形上最少燃料（＝移動コスト合計）・概算手番数を返す。
/// 進入コストが `max_movement` を超える地形は通行不可として扱う。
pub(crate) fn min_fuel_to_any(
    map: &Map,
    registry: &MasterDataRegistry,
    movement_type: MovementType,
    max_movement: u32,
    start: Cell,
    goals: &[Cell],
    blocked_cells: Option<&HashSet<Cell>>,
) -> FuelPathResult {
    if goals.is_empty() {
        return FuelPathResult::Unreachable;
    }
    if goals.contains(&start) {
        return FuelPathResult::Reachable {
            fuel: FuelCost(0),
            est_turns: TurnCount(0),
            goal: start,
        };
    }
    let goal_set: HashSet<Cell> = goals.iter().copied().collect();
    let mut dist: HashMap<Cell, u32> = HashMap::default();
    let mut heap: BinaryHeap<Reverse<(u32, Cell)>> = BinaryHeap::new();
    dist.insert(start, 0);
    heap.push(Reverse((0u32, start)));

    while let Some(Reverse((cost, pos))) = heap.pop() {
        if dist.get(&pos).is_some_and(|&best| cost > best) {
            continue;
        }
        if goal_set.contains(&pos) {
            let turns = cost.div_ceil(max_movement.max(1));
            return FuelPathResult::Reachable {
                fuel: FuelCost(cost),
                est_turns: TurnCount(turns),
                goal: pos,
            };
        }
        for (nx, ny) in map.get_adjacent(pos.0, pos.1) {
            let next = (nx, ny);
            if blocked_cells.is_some_and(|blocked| blocked.contains(&next))
                && !goal_set.contains(&next)
            {
                continue;
            }
            let Some(terrain) = map.get_terrain(nx, ny) else {
                continue;
            };
            let Some(step_cost) =
                passable_step_cost(registry, movement_type, max_movement, terrain)
            else {
                continue;
            };
            let next_cost = cost.saturating_add(step_cost);
            if dist.get(&next).is_none_or(|&best| next_cost < best) {
                dist.insert(next, next_cost);
                heap.push(Reverse((next_cost, next)));
            }
        }
    }

    FuelPathResult::Unreachable
}

/// 開始セルから残燃料 `fuel_budget`（移動コスト合計）以内で到達可能な全セルの
/// `(最少消費燃料, 最少移動コスト合計)` を **単始点 1 回の Dijkstra** で返す。
///
/// 敵占有セルは終点としても通過点としても除外する（敵が乗っている自軍都市への割当防止）。
/// 進入コストが `max_movement` を超える地形も除外する。
#[cfg(test)]
pub(crate) fn forward_min_fuel_within_budget(
    map: &Map,
    registry: &MasterDataRegistry,
    movement_type: MovementType,
    max_movement: u32,
    start: Cell,
    fuel_budget: u32,
    enemy_cells: &HashSet<Cell>,
) -> HashMap<Cell, (FuelCost, u32)> {
    let mut dist: HashMap<Cell, u32> = HashMap::default();
    let mut heap: BinaryHeap<Reverse<(u32, Cell)>> = BinaryHeap::new();
    dist.insert(start, 0);
    heap.push(Reverse((0u32, start)));

    while let Some(Reverse((cost, pos))) = heap.pop() {
        if dist.get(&pos).is_some_and(|&best| cost > best) {
            continue;
        }
        for (nx, ny) in map.get_adjacent(pos.0, pos.1) {
            let next = (nx, ny);
            if enemy_cells.contains(&next) {
                continue;
            }
            let Some(terrain) = map.get_terrain(nx, ny) else {
                continue;
            };
            let Some(step_cost) =
                passable_step_cost(registry, movement_type, max_movement, terrain)
            else {
                continue;
            };
            let next_cost = cost.saturating_add(step_cost);
            if next_cost <= fuel_budget && dist.get(&next).is_none_or(|&best| next_cost < best) {
                dist.insert(next, next_cost);
                heap.push(Reverse((next_cost, next)));
            }
        }
    }
    dist.into_iter()
        .map(|(cell, cost)| (cell, (FuelCost(cost), cost)))
        .collect()
}

/// 開始セルから目的地集合への最少燃料経路上で、累積消費燃料（進入コスト合計）が
/// `fuel_budget` を超える直前に最後に到達できる予想停止セルを返す。
/// （燃料切れ前の閉塞予防評価で使用。進入コスト > max_movement の地形は通行不可。）
#[allow(clippy::too_many_arguments)]
pub(crate) fn predicted_cell_after_fuel(
    map: &Map,
    registry: &MasterDataRegistry,
    movement_type: MovementType,
    max_movement: u32,
    start: Cell,
    goals: &[Cell],
    fuel_budget: u32,
    blocked_cells: Option<&HashSet<Cell>>,
) -> Option<Cell> {
    if fuel_budget == 0 || goals.is_empty() || goals.contains(&start) {
        return None;
    }
    let goal_set: HashSet<Cell> = goals.iter().copied().collect();
    let mut dist: HashMap<Cell, u32> = HashMap::default();
    let mut parent: HashMap<Cell, Cell> = HashMap::default();
    let mut heap: BinaryHeap<Reverse<(u32, Cell)>> = BinaryHeap::new();
    dist.insert(start, 0);
    heap.push(Reverse((0u32, start)));

    let mut reached_goal = None;
    while let Some(Reverse((cost, pos))) = heap.pop() {
        if dist.get(&pos).is_some_and(|&best| cost > best) {
            continue;
        }
        if goal_set.contains(&pos) {
            reached_goal = Some(pos);
            break;
        }
        for (nx, ny) in map.get_adjacent(pos.0, pos.1) {
            let next = (nx, ny);
            if blocked_cells.is_some_and(|blocked| blocked.contains(&next))
                && !goal_set.contains(&next)
            {
                continue;
            }
            let Some(terrain) = map.get_terrain(nx, ny) else {
                continue;
            };
            let Some(step_cost) =
                passable_step_cost(registry, movement_type, max_movement, terrain)
            else {
                continue;
            };
            let next_cost = cost.saturating_add(step_cost);
            if dist.get(&next).is_none_or(|&best| next_cost < best) {
                dist.insert(next, next_cost);
                parent.insert(next, pos);
                heap.push(Reverse((next_cost, next)));
            }
        }
    }

    let mut cur = reached_goal?;
    let mut path = vec![cur];
    while let Some(&prev) = parent.get(&cur) {
        path.push(prev);
        cur = prev;
    }
    path.reverse();

    // 累積消費燃料が fuel_budget 以下で到達できる最後のセルを返す。
    // すでに燃料内でゴールに届く場合は None。1歩も進めない（正の燃料で自走不能）場合は start。
    let mut last_reachable = start;
    for &cell in path.iter().skip(1) {
        let cell_cost = *dist.get(&cell)?;
        if cell_cost <= fuel_budget {
            last_reachable = cell;
        } else {
            return Some(last_reachable);
        }
    }
    None
}

/// 対象ユニットが手番開始時に補給を受けられる自軍所有拠点の一覧を返す。
pub(crate) fn compatible_own_resupply_bases(board: &PlayerBoard, unit: &BoardUnit) -> Vec<Cell> {
    let mut bases: Vec<Cell> = board
        .properties
        .iter()
        .filter(|prop| {
            prop.owner == Some(board.player)
                && can_resupply_on_terrain(&board.registry, unit.stats.unit_type, prop.terrain)
        })
        .map(|prop| (prop.position.x, prop.position.y))
        .collect();
    bases.sort_unstable();
    bases.dedup();
    bases
}

/// 敵ユニットが占有しているセル集合（地形探索で完全遮断と燃料不足を切り分けるために使用）。
pub(crate) fn enemy_occupied_cells(board: &PlayerBoard, player: PlayerId) -> HashSet<Cell> {
    board
        .units
        .iter()
        .filter(|u| u.owner != player && u.is_deployed())
        .map(|u| (u.position.x, u.position.y))
        .collect()
}
