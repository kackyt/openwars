#![allow(clippy::too_many_arguments)]
#![allow(clippy::manual_div_ceil)]
#![allow(clippy::collapsible_if)]
#![allow(clippy::manual_checked_ops)]

use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, PlayerId};
use crate::resources::{Map, MovementType, master_data::MasterDataRegistry};
use crate::systems::movement::{
    OccupantInfo, get_valid_movement_cost, is_enemy_zoc, terrain_valid_movement_cost_table,
};
use bevy_ecs::prelude::*;
use std::collections::{BinaryHeap, VecDeque};
use std::sync::Arc;

/// 目的地までのターン数と消費移動力（MP）を保持する構造体。
/// ターン数が同じ場合、消費移動力が小さい経路を優先するために使用します。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnDistance {
    /// 到達にかかるターン数
    pub turns: u32,
    /// 累計で消費した移動力（MP）
    pub used_mp: u32,
}

impl PartialOrd for TurnDistance {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for TurnDistance {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.turns
            .cmp(&other.turns)
            .then_with(|| self.used_mp.cmp(&other.used_mp))
    }
}

pub type TurnCacheKey = (
    usize,
    usize,
    usize,
    usize,
    MovementType,
    u32,
    u32,
    u32,
    PlayerId,
);

/// 移動タイプごとの地形連結成分を計算し、同一分析中の到達判定で再利用します。
#[derive(Default)]
pub struct TerrainConnectivity {
    components: HashMap<MovementType, Vec<Option<usize>>>,
}

impl TerrainConnectivity {
    pub fn is_reachable(
        &mut self,
        map: &Map,
        registry: &MasterDataRegistry,
        start: (usize, usize),
        target: (usize, usize),
        movement_type: MovementType,
    ) -> bool {
        if start.0 >= map.width
            || start.1 >= map.height
            || target.0 >= map.width
            || target.1 >= map.height
        {
            return false;
        }
        let components = self.components.entry(movement_type).or_insert_with(|| {
            let terrain_costs = terrain_valid_movement_cost_table(registry, movement_type);
            let mut result = vec![None; map.width * map.height];
            let mut next_component = 0;
            for y in 0..map.height {
                for x in 0..map.width {
                    let index = y * map.width + x;
                    if result[index].is_some()
                        || terrain_costs[map.tiles[index].as_index()].is_none()
                    {
                        continue;
                    }
                    let mut queue = VecDeque::from([(x, y)]);
                    result[index] = Some(next_component);
                    while let Some(position) = queue.pop_front() {
                        for adjacent in map.adjacent_tiles(position.0, position.1) {
                            let adjacent_index = adjacent.1 * map.width + adjacent.0;
                            if result[adjacent_index].is_some()
                                || terrain_costs[map.tiles[adjacent_index].as_index()].is_none()
                            {
                                continue;
                            }
                            result[adjacent_index] = Some(next_component);
                            queue.push_back(adjacent);
                        }
                    }
                    next_component += 1;
                }
            }
            result
        });
        let start_component = components[start.1 * map.width + start.0];
        let target_component = components[target.1 * map.width + target.0];
        start_component.is_some() && start_component == target_component
    }
}

/// ユニット配置や ZOC を無視し、地形だけを使って2地点が接続されているか判定します。
pub fn is_terrain_reachable(
    map: &Map,
    registry: &MasterDataRegistry,
    start: (usize, usize),
    target: (usize, usize),
    movement_type: MovementType,
) -> bool {
    TerrainConnectivity::default().is_reachable(map, registry, start, target, movement_type)
}

/// ターン数ベースの距離計算をキャッシュするためのリソース
#[derive(Resource, Default, Clone)]
pub struct TurnDistanceCache {
    /// キー: (出発地x, 出発地y, 目標地x, 目標地y, 移動タイプ, 移動力, 最小射程, 最大射程, 勢力ID)
    /// 値: 到達ターン数と消費移動力を保持する TurnDistance 構造体
    pub cache: HashMap<TurnCacheKey, TurnDistance>,
    /// 同じ目標・射程帯へ全ての始点から到達する距離。候補マスごとのDijkstraを避ける。
    #[allow(clippy::type_complexity)]
    to_target_cache: HashMap<
        (usize, usize, MovementType, u32, u32, u32, PlayerId),
        Arc<HashMap<GridPosition, TurnDistance>>,
    >,
}

/// 同一盤面スナップショット内で、1つの始点から全到達地点への距離を共有するcache。
///
/// 島評価のように「同じユニットから多数の島・拠点まで」を調べる処理で、目的地ごとに
/// Dijkstraをやり直さないために使う。占有状態はkeyへ含めないため、盤面が変化する前に
/// 呼び出し側がcacheを破棄する必要がある。
#[derive(Default)]
pub struct SourceTurnDistanceCache {
    #[allow(clippy::type_complexity)]
    cache: HashMap<
        (usize, usize, MovementType, u32, PlayerId),
        Arc<HashMap<GridPosition, TurnDistance>>,
    >,
}

impl TurnDistanceCache {
    pub fn clear(&mut self) {
        self.cache.clear();
        self.to_target_cache.clear();
    }
}

/// 実際の移動ルールに従って射程帯へ入り、攻撃可能になるまでの距離。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionTurnDistance {
    /// 攻撃可能になる自軍行動ターン。現在位置から即射撃可能なら0。
    pub turns: u32,
    /// 経路上で消費する地形移動コストの合計。
    pub used_mp: u32,
    /// 経路上で消費する燃料。実移動と同じく通過タイル数で数える。
    pub used_fuel: u32,
    /// 射撃位置へ移動する必要があるか。
    pub requires_movement: bool,
    /// 最短経路で選択された射撃位置。
    pub firing_position: GridPosition,
}

/// `ActionRangeCacheKey` / `ActionSourceCacheKey` 用に事前計算された正規化済み盤面占有情報。
///
/// 同じ占有マップで多数回探索する際、毎回の全件ソート・全要素ハッシュ計算・全要素比較
/// （`Arc::ptr_eq` ヒット時はポインタ比較のみ）を省く。
#[derive(Debug, Clone)]
pub(crate) struct NormalizedOccupancy {
    hash: u64,
    entries: Arc<[(usize, usize, PlayerId)]>,
}

impl NormalizedOccupancy {
    /// 空の盤面占有を表すプロセス内共有インスタンスを返す。
    pub(crate) fn empty() -> Self {
        static EMPTY: std::sync::OnceLock<NormalizedOccupancy> = std::sync::OnceLock::new();
        EMPTY
            .get_or_init(|| {
                let entries: Arc<[(usize, usize, PlayerId)]> = Vec::new().into();
                Self::from_entries(entries)
            })
            .clone()
    }

    /// `unit_positions` からソート・ハッシュ計算済みの `NormalizedOccupancy` を構築する。
    pub(crate) fn from_positions(unit_positions: &HashMap<(usize, usize), OccupantInfo>) -> Self {
        if unit_positions.is_empty() {
            return Self::empty();
        }
        Self::from_entries(normalize_occupancy(unit_positions))
    }

    fn from_entries(entries: Arc<[(usize, usize, PlayerId)]>) -> Self {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        entries.hash(&mut hasher);
        Self {
            hash: hasher.finish(),
            entries,
        }
    }
}

impl PartialEq for NormalizedOccupancy {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.entries, &other.entries)
            || (self.hash == other.hash && *self.entries == *other.entries)
    }
}

impl Eq for NormalizedOccupancy {}

impl std::hash::Hash for NormalizedOccupancy {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.hash.hash(state);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ActionRangeCacheKey {
    occupancy: NormalizedOccupancy,
    start: (usize, usize),
    target: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    max_fuel: u32,
    min_range: u32,
    max_range: u32,
    player_id: PlayerId,
    /// 生産枠を空けるため、始点を射撃地点として使えないか。
    must_leave_start: bool,
    respect_enemy_zoc: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ActionSourceCacheKey {
    occupancy: NormalizedOccupancy,
    start: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    max_fuel: u32,
    player_id: PlayerId,
    respect_enemy_zoc: bool,
}

type ActionPathCost = (u32, u32, u32, u32);
type ActionSourceDistances = Arc<Vec<Option<ActionPathCost>>>;

/// 射程帯への正確な行動ターン距離を同一分析中に再利用するキャッシュ。
#[derive(Default)]
pub struct ActionTurnDistanceCache {
    cache: HashMap<ActionRangeCacheKey, Option<ActionTurnDistance>>,
    /// 同じ攻撃者から多数の防衛対象へ到達判定するとき、盤面Dijkstraを1回にする。
    source_cache: HashMap<ActionSourceCacheKey, ActionSourceDistances>,
}

/// 実ターン境界を考慮する Dijkstra の状態。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ActionState {
    turns: u32,
    mp_in_turn: u32,
    total_mp: u32,
    used_fuel: u32,
    position: (usize, usize),
}

impl Ord for ActionState {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .turns
            .cmp(&self.turns)
            .then_with(|| other.mp_in_turn.cmp(&self.mp_in_turn))
            .then_with(|| other.total_mp.cmp(&self.total_mp))
            .then_with(|| other.used_fuel.cmp(&self.used_fuel))
            .then_with(|| self.position.cmp(&other.position))
    }
}

impl PartialOrd for ActionState {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// A* / Dijkstra の状態
#[derive(Copy, Clone, Eq, PartialEq)]
struct State {
    cost: u32,
    position: (usize, usize),
}

impl Ord for State {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other
            .cost
            .cmp(&self.cost)
            .then_with(|| self.position.cmp(&other.position))
    }
}

impl PartialOrd for State {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// 指定した2地点間のターン数距離を計算します。
/// ターゲットが移動タイプ的に進入不可の場合（船→陸地など）、
/// ターゲットに隣接する進入可能なマスまでの最短ターン数を返します。
/// 到達不可能な場合は u32::MAX を返します。
pub fn calculate_turn_distance(
    map: &Map,
    registry: &MasterDataRegistry,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    start: (usize, usize),
    target: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    interaction_max_range: u32,
    player_id: PlayerId,
    cache: &mut TurnDistanceCache,
) -> TurnDistance {
    calculate_turn_distance_to_range(
        map,
        registry,
        unit_positions,
        start,
        target,
        movement_type,
        max_mp,
        0,
        interaction_max_range,
        player_id,
        cache,
    )
}

/// 始点から全ての到達可能マスへの距離を1回のDijkstraで計算して共有する。
///
/// 敵占有マスは目的地としては到達可能だが、その先へは通過できない。これは
/// `calculate_turn_distance(..., interaction_max_range = 0)` を各目的地へ個別実行した
/// 場合と同じ占有ルールである。
#[allow(clippy::too_many_arguments)]
pub fn calculate_source_turn_distances_cached(
    map: &Map,
    registry: &MasterDataRegistry,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    start: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    player_id: PlayerId,
    cache: &mut SourceTurnDistanceCache,
) -> Arc<HashMap<GridPosition, TurnDistance>> {
    let key = (start.0, start.1, movement_type, max_mp, player_id);
    if let Some(cached) = cache.cache.get(&key) {
        return Arc::clone(cached);
    }

    let mut costs = HashMap::default();
    let mut heap = BinaryHeap::new();
    if max_mp > 0 && start.0 < map.width && start.1 < map.height {
        costs.insert(start, 0_u32);
        heap.push(State {
            cost: 0,
            position: start,
        });
    }

    let terrain_costs = terrain_valid_movement_cost_table(registry, movement_type);
    while let Some(State { cost, position }) = heap.pop() {
        if cost > *costs.get(&position).unwrap_or(&u32::MAX) {
            continue;
        }
        // 敵占有マスへは攻撃・接触目的で入れるが、そこを経由した経路は作らない。
        if position != start
            && unit_positions
                .get(&position)
                .is_some_and(|occupant| occupant.player_id != player_id)
        {
            continue;
        }
        for next_position in map.adjacent_tiles(position.0, position.1) {
            let Some(terrain) = map.get_terrain(next_position.0, next_position.1) else {
                continue;
            };
            let Some(move_cost) = terrain_costs[terrain.as_index()] else {
                continue;
            };
            let next_cost = cost.saturating_add(move_cost);
            if next_cost < *costs.get(&next_position).unwrap_or(&u32::MAX) {
                costs.insert(next_position, next_cost);
                heap.push(State {
                    cost: next_cost,
                    position: next_position,
                });
            }
        }
    }

    let distances = costs
        .into_iter()
        .map(|((x, y), used_mp)| {
            (
                GridPosition { x, y },
                TurnDistance {
                    turns: used_mp.div_ceil(max_mp),
                    used_mp,
                },
            )
        })
        .collect();
    let shared = Arc::new(distances);
    cache.cache.insert(key, Arc::clone(&shared));
    shared
}

/// ターゲットから最小〜最大射程内にある合法な行動位置までのターン数を計算します。
/// 間接攻撃の死角を含めて評価する必要がある対空カバレッジ計算で使用します。
#[allow(clippy::too_many_arguments)]
pub fn calculate_turn_distance_to_range(
    map: &Map,
    registry: &MasterDataRegistry,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    start: (usize, usize),
    target: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    interaction_min_range: u32,
    interaction_max_range: u32,
    player_id: PlayerId,
    cache: &mut TurnDistanceCache,
) -> TurnDistance {
    turn_distance_to_range(
        map,
        registry,
        unit_positions,
        start,
        target,
        movement_type,
        max_mp,
        interaction_min_range,
        interaction_max_range,
        player_id,
        None,
        cache,
    )
}

/// 敵占有マスを「撃破して押し通る」1ターン分（`max_mp`）の追加costで通過可能とみなした
/// ターン距離。敵が入口を塞いで通常の距離が到達不能になったときの代替に使う。
/// 地形的に到達不能なら通常と同じ近似値を返す。
///
/// 占有状態はcache keyへ含めないため、通常の距離とは別のcacheを使い、敵配置が変わったら
/// 呼び出し側が破棄すること。
#[allow(clippy::too_many_arguments)]
pub fn calculate_turn_distance_through_enemies(
    map: &Map,
    registry: &MasterDataRegistry,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    start: (usize, usize),
    target: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    interaction_max_range: u32,
    player_id: PlayerId,
    cache: &mut TurnDistanceCache,
) -> TurnDistance {
    turn_distance_to_range(
        map,
        registry,
        unit_positions,
        start,
        target,
        movement_type,
        max_mp,
        0,
        interaction_max_range,
        player_id,
        Some(max_mp),
        cache,
    )
}

/// `enemy_pass_cost` がNoneなら敵占有マスは通過不可、Someならそのcostを加えて通過可。
#[allow(clippy::too_many_arguments)]
fn turn_distance_to_range(
    map: &Map,
    registry: &MasterDataRegistry,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    start: (usize, usize),
    target: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    interaction_min_range: u32,
    interaction_max_range: u32,
    player_id: PlayerId,
    enemy_pass_cost: Option<u32>,
    cache: &mut TurnDistanceCache,
) -> TurnDistance {
    if start == target && interaction_min_range == 0 {
        return TurnDistance {
            turns: 0,
            used_mp: 0,
        };
    }

    let cache_key = (
        start.0,
        start.1,
        target.0,
        target.1,
        movement_type,
        max_mp,
        interaction_min_range,
        interaction_max_range,
        player_id,
    );
    if let Some(&dist) = cache.cache.get(&cache_key) {
        return dist;
    }

    let target_cache_key = (
        target.0,
        target.1,
        movement_type,
        max_mp,
        interaction_min_range,
        interaction_max_range,
        player_id,
    );
    let all_distances = if let Some(cached) = cache.to_target_cache.get(&target_cache_key) {
        Arc::clone(cached)
    } else {
        let calculated = Arc::new(calculate_all_turn_distances_to_range(
            map,
            registry,
            unit_positions,
            target,
            movement_type,
            max_mp,
            interaction_min_range,
            interaction_max_range,
            player_id,
            enemy_pass_cost,
        ));
        cache
            .to_target_cache
            .insert(target_cache_key, Arc::clone(&calculated));
        calculated
    };
    if let Some(distance) = all_distances.get(&GridPosition {
        x: start.0,
        y: start.1,
    }) {
        cache.cache.insert(cache_key, *distance);
        return *distance;
    }

    // 完全に到達不可な場合でも従来と同じ近似値を返し、評価値の飽和を避ける。
    let dx = (start.0 as i32 - target.0 as i32).abs();
    let dy = (start.1 as i32 - target.1 as i32).abs();
    let approx = 50 + ((dx + dy) as u32 / 4);
    let approx_encoded = TurnDistance {
        turns: approx,
        used_mp: 0xFFFFFFFF,
    };

    cache.cache.insert(cache_key, approx_encoded);
    approx_encoded
}

/// 占有情報を座標とプレイヤーIDで正規化してArcスライスへ変換する。
pub(super) fn normalize_occupancy(
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
) -> Arc<[(usize, usize, PlayerId)]> {
    let mut occupancy: Vec<_> = unit_positions
        .iter()
        .map(|(&(x, y), occupant)| (x, y, occupant.player_id))
        .collect();
    occupancy.sort_unstable_by_key(|&(x, y, player)| (x, y, player.0));
    occupancy.into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ActionDistancePolicy {
    pub(super) respect_enemy_zoc: bool,
    pub(super) coordinate_tiebreaker: bool,
    pub(super) must_leave_start: bool,
}

/// 占有マップをキャッシュキー用に一度だけ正規化・ハッシュ化する。
pub(crate) fn prepare_action_occupancy(
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
) -> NormalizedOccupancy {
    NormalizedOccupancy::from_positions(unit_positions)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn calculate_action_distance_with_policy(
    map: &Map,
    registry: &MasterDataRegistry,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    start: (usize, usize),
    target: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    max_fuel: u32,
    interaction_min_range: u32,
    interaction_max_range: u32,
    player_id: PlayerId,
    occupancy: NormalizedOccupancy,
    policy: ActionDistancePolicy,
    cache: &mut ActionTurnDistanceCache,
) -> Option<ActionTurnDistance> {
    let cache_key = ActionRangeCacheKey {
        occupancy: occupancy.clone(),
        start,
        target,
        movement_type,
        max_mp,
        max_fuel,
        min_range: interaction_min_range,
        max_range: interaction_max_range,
        player_id,
        must_leave_start: policy.must_leave_start,
        respect_enemy_zoc: policy.respect_enemy_zoc,
    };
    if let Some(cached) = cache.cache.get(&cache_key) {
        return *cached;
    }

    if start.0 >= map.width
        || start.1 >= map.height
        || target.0 >= map.width
        || target.1 >= map.height
        || interaction_min_range > interaction_max_range
    {
        cache.cache.insert(cache_key, None);
        return None;
    }

    // 地形コスト表は探索ループの外で1回だけ構築する。
    let terrain_costs = terrain_valid_movement_cost_table(registry, movement_type);
    // 射程0-0（到達判定専用）では HashSet を確保せず対象セルだけ直接検証する。
    let single_target_valid = if interaction_min_range == 0 && interaction_max_range == 0 {
        let valid = map
            .get_terrain(target.0, target.1)
            .and_then(|terrain| terrain_costs[terrain.as_index()])
            .is_some_and(|cost| cost <= max_mp || target == start)
            && (target == start || !unit_positions.contains_key(&target));
        if valid && start == target && !policy.must_leave_start {
            let result = Some(ActionTurnDistance {
                turns: 0,
                used_mp: 0,
                used_fuel: 0,
                requires_movement: false,
                firing_position: GridPosition {
                    x: start.0,
                    y: start.1,
                },
            });
            cache.cache.insert(cache_key, result);
            return result;
        }
        if !valid || max_mp == 0 {
            cache.cache.insert(cache_key, None);
            return None;
        }
        true
    } else {
        false
    };

    let mut firing_positions = HashSet::default();
    if !single_target_valid {
        for dx in -(interaction_max_range as i32)..=(interaction_max_range as i32) {
            for dy in -(interaction_max_range as i32)..=(interaction_max_range as i32) {
                let nx = target.0 as i32 + dx;
                let ny = target.1 as i32 + dy;
                if nx < 0 || nx >= map.width as i32 || ny < 0 || ny >= map.height as i32 {
                    continue;
                }
                let position = (nx as usize, ny as usize);
                let range = map.distance(position.0, position.1, target.0, target.1);
                if range < interaction_min_range || range > interaction_max_range {
                    continue;
                }
                let Some(terrain_cost) = map
                    .get_terrain(position.0, position.1)
                    .and_then(|terrain| terrain_costs[terrain.as_index()])
                else {
                    continue;
                };
                if terrain_cost > max_mp && position != start {
                    continue;
                }
                // 射撃位置では合流・搭載を行わないため、自分の開始位置以外の占有マスは除外する。
                if position != start && unit_positions.contains_key(&position) {
                    continue;
                }
                firing_positions.insert(position);
            }
        }

        if firing_positions.contains(&start) && !policy.must_leave_start {
            let result = Some(ActionTurnDistance {
                turns: 0,
                used_mp: 0,
                used_fuel: 0,
                requires_movement: false,
                firing_position: GridPosition {
                    x: start.0,
                    y: start.1,
                },
            });
            cache.cache.insert(cache_key, result);
            return result;
        }
        if firing_positions.is_empty() || max_mp == 0 {
            cache.cache.insert(cache_key, None);
            return None;
        }
    }

    let source_key = ActionSourceCacheKey {
        occupancy,
        start,
        movement_type,
        max_mp,
        max_fuel,
        player_id,
        respect_enemy_zoc: policy.respect_enemy_zoc,
    };
    let width = map.width;
    let best_by_position = if let Some(cached) = cache.source_cache.get(&source_key) {
        Arc::clone(cached)
    } else {
        let mut heap = BinaryHeap::new();
        let mut best_by_position = vec![None; width * map.height];
        let start_state = ActionState {
            turns: 0,
            mp_in_turn: 0,
            total_mp: 0,
            used_fuel: 0,
            position: start,
        };
        heap.push(start_state);
        best_by_position[start.1 * width + start.0] = Some((0, 0, 0, 0));

        while let Some(state) = heap.pop() {
            let state_cost = (
                state.turns,
                state.mp_in_turn,
                state.total_mp,
                state.used_fuel,
            );
            if best_by_position[state.position.1 * width + state.position.0]
                .is_some_and(|best| state_cost > best)
            {
                continue;
            }

            // 実移動と同様、敵ZOCへ進入した手番はそのマスで移動を終了する。
            // 次の隣接マスへは次手番の移動力を使って進めるため、到達不能にはしない。
            let must_start_next_turn = policy.respect_enemy_zoc
                && state.position != start
                && is_enemy_zoc(
                    map,
                    unit_positions,
                    player_id,
                    state.position.0,
                    state.position.1,
                );

            for next_position in map.adjacent_tiles(state.position.0, state.position.1) {
                if unit_positions
                    .get(&next_position)
                    .is_some_and(|occupant| occupant.player_id != player_id)
                {
                    continue;
                }
                let Some(move_cost) = map
                    .get_terrain(next_position.0, next_position.1)
                    .and_then(|terrain| terrain_costs[terrain.as_index()])
                else {
                    continue;
                };
                let next_fuel = state.used_fuel.saturating_add(move_cost);
                if move_cost > max_mp || next_fuel > max_fuel {
                    continue;
                }

                let (next_turns, next_mp_in_turn) = if state.turns == 0 {
                    (1, move_cost)
                } else if must_start_next_turn {
                    (state.turns.saturating_add(1), move_cost)
                } else if state.mp_in_turn.saturating_add(move_cost) <= max_mp {
                    (state.turns, state.mp_in_turn + move_cost)
                } else {
                    (state.turns.saturating_add(1), move_cost)
                };
                let next_state = ActionState {
                    turns: next_turns,
                    mp_in_turn: next_mp_in_turn,
                    total_mp: state.total_mp.saturating_add(move_cost),
                    used_fuel: next_fuel,
                    position: next_position,
                };
                let next_cost = (
                    next_state.turns,
                    next_state.mp_in_turn,
                    next_state.total_mp,
                    next_state.used_fuel,
                );
                let next_idx = next_position.1 * width + next_position.0;
                if best_by_position[next_idx].is_none_or(|current| next_cost < current) {
                    best_by_position[next_idx] = Some(next_cost);
                    heap.push(next_state);
                }
            }
        }
        let calculated = Arc::new(best_by_position);
        cache
            .source_cache
            .insert(source_key, Arc::clone(&calculated));
        calculated
    };
    let mut best_result: Option<ActionTurnDistance> = None;
    let mut consider_firing_position = |firing_position: (usize, usize)| {
        if policy.must_leave_start && firing_position == start {
            return;
        }
        if let Some((turns, _, total_mp, used_fuel)) = best_by_position
            .get(firing_position.1 * width + firing_position.0)
            .copied()
            .flatten()
        {
            let firing_distance =
                map.distance(firing_position.0, firing_position.1, target.0, target.1);
            let indirect_setup = u32::from(turns > 0 && firing_distance > 1);
            let candidate = ActionTurnDistance {
                turns: turns.saturating_add(indirect_setup),
                used_mp: total_mp,
                used_fuel,
                requires_movement: true,
                firing_position: GridPosition {
                    x: firing_position.0,
                    y: firing_position.1,
                },
            };
            let replace = best_result.is_none_or(|current| {
                if policy.coordinate_tiebreaker {
                    (
                        candidate.turns,
                        candidate.used_fuel,
                        candidate.used_mp,
                        candidate.firing_position.x,
                        candidate.firing_position.y,
                    ) < (
                        current.turns,
                        current.used_fuel,
                        current.used_mp,
                        current.firing_position.x,
                        current.firing_position.y,
                    )
                } else {
                    (candidate.turns, candidate.used_fuel, candidate.used_mp)
                        < (current.turns, current.used_fuel, current.used_mp)
                }
            });
            if replace {
                best_result = Some(candidate);
            }
        }
    };
    if single_target_valid {
        consider_firing_position(target);
    } else {
        for firing_position in firing_positions {
            consider_firing_position(firing_position);
        }
    }

    cache.cache.insert(cache_key, best_result);
    best_result
}

/// 実ゲームの移動力繰越禁止・燃料消費・移動後間接攻撃禁止を考慮し、
/// 指定射程帯から攻撃可能になるまでの最短行動ターンを返します。
#[allow(clippy::too_many_arguments)]
pub fn calculate_action_distance_to_range(
    map: &Map,
    registry: &MasterDataRegistry,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    start: (usize, usize),
    target: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    max_fuel: u32,
    interaction_min_range: u32,
    interaction_max_range: u32,
    player_id: PlayerId,
    cache: &mut ActionTurnDistanceCache,
) -> Option<ActionTurnDistance> {
    // 小規模マップのV4は extended 側の実装を使う。
    if crate::ai::code_path::is_extended() {
        return action_distance::calculate_action_distance_to_range(
            map,
            registry,
            unit_positions,
            start,
            target,
            movement_type,
            max_mp,
            max_fuel,
            interaction_min_range,
            interaction_max_range,
            player_id,
            cache,
        );
    }
    calculate_action_distance_with_policy(
        map,
        registry,
        unit_positions,
        start,
        target,
        movement_type,
        max_mp,
        max_fuel,
        interaction_min_range,
        interaction_max_range,
        player_id,
        prepare_action_occupancy(unit_positions),
        ActionDistancePolicy {
            respect_enemy_zoc: false,
            coordinate_tiebreaker: false,
            must_leave_start: false,
        },
        cache,
    )
}

/// 事前に正規化した `NormalizedOccupancy` を使って射程帯への行動ターン距離を計算する。
/// 同じ占有状態で大量のクエリを投げる箇所から `normalize_occupancy` の再ソートを防ぐ。
#[allow(clippy::too_many_arguments)]
pub(crate) fn calculate_action_distance_to_range_prepared(
    map: &Map,
    registry: &MasterDataRegistry,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    occupancy: &NormalizedOccupancy,
    start: (usize, usize),
    target: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    max_fuel: u32,
    interaction_min_range: u32,
    interaction_max_range: u32,
    player_id: PlayerId,
    cache: &mut ActionTurnDistanceCache,
) -> Option<ActionTurnDistance> {
    let policy = if crate::ai::code_path::is_extended() {
        ActionDistancePolicy {
            respect_enemy_zoc: true,
            coordinate_tiebreaker: true,
            must_leave_start: false,
        }
    } else {
        ActionDistancePolicy {
            respect_enemy_zoc: false,
            coordinate_tiebreaker: false,
            must_leave_start: false,
        }
    };
    calculate_action_distance_with_policy(
        map,
        registry,
        unit_positions,
        start,
        target,
        movement_type,
        max_mp,
        max_fuel,
        interaction_min_range,
        interaction_max_range,
        player_id,
        occupancy.clone(),
        policy,
        cache,
    )
}

/// 始点（start）からマップ上のすべての到達可能な座標への最短到達ターン数をダイクストラ法で一括計算し、
/// HashMap として返します。
pub fn calculate_all_turn_distances(
    map: &Map,
    registry: &MasterDataRegistry,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    target: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    interaction_max_range: u32,
    player_id: PlayerId,
) -> HashMap<GridPosition, TurnDistance> {
    calculate_all_turn_distances_to_range(
        map,
        registry,
        unit_positions,
        target,
        movement_type,
        max_mp,
        0,
        interaction_max_range,
        player_id,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn calculate_all_turn_distances_to_range(
    map: &Map,
    registry: &MasterDataRegistry,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    target: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    interaction_min_range: u32,
    interaction_max_range: u32,
    player_id: PlayerId,
    enemy_pass_cost: Option<u32>,
) -> HashMap<GridPosition, TurnDistance> {
    let is_enemy = |pos: &(usize, usize)| {
        unit_positions
            .get(pos)
            .is_some_and(|occupant| occupant.player_id != player_id)
    };
    let mut dist = HashMap::default();
    let mut heap = BinaryHeap::new();
    let mut turns_map = HashMap::default();

    if max_mp == 0 {
        return turns_map;
    }

    // ターゲットからインタラクション可能な（射程内の）全ての進入可能タイルを始点として登録
    for dx in -(interaction_max_range as i32)..=(interaction_max_range as i32) {
        for dy in -(interaction_max_range as i32)..=(interaction_max_range as i32) {
            let nx = target.0 as i32 + dx;
            let ny = target.1 as i32 + dy;
            if nx >= 0 && nx < map.width as i32 && ny >= 0 && ny < map.height as i32 {
                let pos = (nx as usize, ny as usize);
                let range = map.distance(pos.0, pos.1, target.0, target.1);
                if range < interaction_min_range || range > interaction_max_range {
                    continue;
                }
                if let Some(terrain) = map.get_terrain(pos.0, pos.1) {
                    if get_valid_movement_cost(registry, movement_type, terrain).is_some() {
                        // 目標地点そのもの以外で、敵がいる場合は始点にできない
                        // （押し通る距離では、そのマスの通過costを払って始点にできる）。
                        let can_enter =
                            pos == target || enemy_pass_cost.is_some() || !is_enemy(&pos);
                        if can_enter {
                            dist.insert(pos, 0);
                            heap.push(State {
                                cost: 0,
                                position: pos,
                            });
                        }
                    }
                }
            }
        }
    }

    let terrain_costs = terrain_valid_movement_cost_table(registry, movement_type);
    while let Some(State { cost, position }) = heap.pop() {
        if cost > *dist.get(&position).unwrap_or(&u32::MAX) {
            continue;
        }

        // 逆方向探索: 順方向では next_pos から position へ移動するため、position の進入コストを加算する
        let Some(pos_terrain) = map.get_terrain(position.0, position.1) else {
            continue;
        };
        let Some(mut move_cost) = terrain_costs[pos_terrain.as_index()] else {
            continue;
        };
        // 1マスの進入costが移動力を超える地形（例: 移動力4の戦車にとっての川=6）には、
        // 実移動では入れない。ここを通る経路を最短として数えると、実際に動けるどのマスより
        // 「目標に近い」見積もりになり、接近の評価が行き止まりへ吸い寄せられる
        // （実移動・行動距離の `move_cost > max_mp` と同じ規則に合わせる）。
        // 敵を押し通る加算分は地形の進入可否と無関係なので、加算前に判定する。
        if move_cost > max_mp {
            continue;
        }
        // 押し通る距離では、敵占有マスへ入るときに撃破分のcostを加える。
        if let Some(pass_cost) = enemy_pass_cost
            && position != target
            && is_enemy(&position)
        {
            move_cost += pass_cost;
        }

        for next_pos in map.adjacent_tiles(position.0, position.1) {
            let Some(next_terrain) = map.get_terrain(next_pos.0, next_pos.1) else {
                continue;
            };

            // 順方向の移動元(next_pos)自体が進入可能かどうかのチェック
            if terrain_costs[next_terrain.as_index()].is_none() {
                continue;
            }

            // 敵ユニットによるゾック（通行不可）判定
            // 逆方向探索では、next_pos が味方にとって通行可能かを見る（実際には next_pos から出発するため）
            // 押し通る距離では通過可能とし、costは next_pos から先へ展開するときに加える。
            if enemy_pass_cost.is_none() && is_enemy(&next_pos) {
                continue; // 敵がいるマスは通過不可
            }

            let next_cost = cost + move_cost;
            let current_best = *dist.get(&next_pos).unwrap_or(&u32::MAX);

            if next_cost < current_best {
                dist.insert(next_pos, next_cost);
                heap.push(State {
                    cost: next_cost,
                    position: next_pos,
                });
            }
        }
    }

    // コスト (move_cost の合計) を TurnDistance 構造体に変換
    for (pos, cost) in dist {
        let base_turns = (cost + max_mp - 1) / max_mp;
        let encoded_turns = TurnDistance {
            turns: base_turns,
            used_mp: cost,
        };
        turns_map.insert(GridPosition { x: pos.0, y: pos.1 }, encoded_turns);
    }

    turns_map
}

/// AIの意思決定・ビーム探索プロセスにおいて、個別に確保して使い回すためのキャッシュ領域。
/// メモリー肥大化を防ぎ、かつ同一ターン内の探索全体でキャッシュを安全に共有します。
pub struct AiTurnCache {
    /// キー: (始点x, 始点y, 移動タイプ, 移動力, 射程, 勢力ID)
    /// 値: その始点からマップ上の全到達座標への最短到達ターン数テーブル (Arc)
    #[allow(clippy::type_complexity)]
    pub sssp_cache: HashMap<
        (usize, usize, MovementType, u32, u32, PlayerId),
        Arc<HashMap<crate::components::GridPosition, TurnDistance>>,
    >,
}

impl AiTurnCache {
    pub fn new() -> Self {
        Self {
            sssp_cache: HashMap::default(),
        }
    }

    pub fn clear(&mut self) {
        self.sssp_cache.clear();
    }
}

impl Default for AiTurnCache {
    fn default() -> Self {
        Self::new()
    }
}

/// キャッシュを利用して、始点から全座標への最短ターン数テーブルを一括取得します。
pub fn calculate_all_turn_distances_cached(
    map: &Map,
    registry: &MasterDataRegistry,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    target: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    interaction_max_range: u32,
    player_id: PlayerId,
    cache: &mut AiTurnCache,
) -> Arc<HashMap<crate::components::GridPosition, TurnDistance>> {
    let key = (
        target.0,
        target.1,
        movement_type,
        max_mp,
        interaction_max_range,
        player_id,
    );
    if let Some(cached_map) = cache.sssp_cache.get(&key) {
        return cached_map.clone(); // Arc の clone なので極めて高速
    }

    let result = calculate_all_turn_distances(
        map,
        registry,
        unit_positions,
        target,
        movement_type,
        max_mp,
        interaction_max_range,
        player_id,
    );
    let shared_result = Arc::new(result);
    cache.sssp_cache.insert(key, shared_result.clone());
    shared_result
}

/// エンコードされたターン数（上位16bit: 実ターン数、下位16bit: 消費コスト）から
/// 実ターン数を取り出します。
pub fn decode_turn_distance(encoded: u32) -> u32 {
    if encoded == u32::MAX {
        u32::MAX
    } else {
        encoded >> 16
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::Terrain;

    #[test]
    fn test_turn_distance() {
        let map = Map::new(
            5,
            1,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let registry = MasterDataRegistry::load().unwrap_or_default();
        let mut cache = TurnDistanceCache::default();
        let unit_positions = HashMap::default();

        // 平地はコスト1。歩兵（移動力3）。
        // 距離4のマスへは、コスト4。ターン数は ceil(4/3) = 2
        let dist = calculate_turn_distance(
            &map,
            &registry,
            &unit_positions,
            (0, 0),
            (4, 0),
            MovementType::Infantry,
            3,
            0,
            PlayerId(1),
            &mut cache,
        );
        assert_eq!(dist.turns, 2);

        // キャッシュヒットの確認
        let dist2 = calculate_turn_distance(
            &map,
            &registry,
            &unit_positions,
            (0, 0),
            (4, 0),
            MovementType::Infantry,
            3,
            0,
            PlayerId(1),
            &mut cache,
        );
        assert_eq!(dist2.turns, 2);
    }

    #[test]
    fn turn_distance_reuses_one_reverse_search_for_multiple_starts() {
        let map = Map::new(
            6,
            1,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let registry = MasterDataRegistry::load().unwrap_or_default();
        let mut cache = TurnDistanceCache::default();
        for start_x in [0, 2] {
            let distance = calculate_turn_distance(
                &map,
                &registry,
                &HashMap::default(),
                (start_x, 0),
                (5, 0),
                MovementType::Infantry,
                3,
                0,
                PlayerId(1),
                &mut cache,
            );
            assert_eq!(distance.used_mp, 5 - start_x as u32);
        }
        assert_eq!(cache.to_target_cache.len(), 1);
    }

    #[test]
    fn source_distance_allows_enemy_destination_but_not_enemy_transit() {
        let map = Map::new(
            4,
            1,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let registry = MasterDataRegistry::load().unwrap_or_default();
        let enemy = OccupantInfo {
            player_id: PlayerId(2),
            unit_type: crate::resources::UnitType::Infantry,
            is_transport: false,
            free_slots: 0,
            loadable_types: Vec::new(),
        };
        let positions = HashMap::from_iter([((2, 0), enemy)]);
        let mut cache = SourceTurnDistanceCache::default();
        let distances = calculate_source_turn_distances_cached(
            &map,
            &registry,
            &positions,
            (0, 0),
            MovementType::Infantry,
            3,
            PlayerId(1),
            &mut cache,
        );

        assert_eq!(
            distances.get(&GridPosition { x: 2, y: 0 }).unwrap().turns,
            1
        );
        assert!(!distances.contains_key(&GridPosition { x: 3, y: 0 }));
    }

    #[test]
    fn through_enemy_distance_passes_a_blocked_corridor_at_one_turn_cost() {
        // 1列の通路 (0,0)→(5,0) の (2,0) を敵が塞ぐ。
        let map = Map::new(
            6,
            1,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let registry = MasterDataRegistry::load().unwrap_or_default();
        let enemy = OccupantInfo {
            player_id: PlayerId(2),
            unit_type: crate::resources::UnitType::Infantry,
            is_transport: false,
            free_slots: 0,
            loadable_types: Vec::new(),
        };
        let positions = HashMap::from_iter([((2, 0), enemy)]);
        let blocked = calculate_turn_distance(
            &map,
            &registry,
            &positions,
            (0, 0),
            (5, 0),
            MovementType::Infantry,
            3,
            0,
            PlayerId(1),
            &mut TurnDistanceCache::default(),
        );
        assert_eq!(blocked.used_mp, u32::MAX, "通常の距離では到達不能");

        let mut cache = TurnDistanceCache::default();
        let through = calculate_turn_distance_through_enemies(
            &map,
            &registry,
            &positions,
            (0, 0),
            (5, 0),
            MovementType::Infantry,
            3,
            0,
            PlayerId(1),
            &mut cache,
        );
        // 地形cost 5 ＋ 敵マス通過の1ターン分（移動力3）。
        assert_eq!(through.used_mp, 8);
        assert_eq!(through.turns, 3);

        // 敵を避けられる経路があれば、押し通る距離もそちらを選ぶ（通常の距離と一致）。
        let open_map = Map::new(
            6,
            2,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let detour = calculate_turn_distance_through_enemies(
            &open_map,
            &registry,
            &positions,
            (0, 0),
            (5, 0),
            MovementType::Infantry,
            3,
            0,
            PlayerId(1),
            &mut TurnDistanceCache::default(),
        );
        assert_eq!(
            detour.used_mp, 7,
            "敵を迂回する2マス増しの経路が押し通る経路より短い"
        );
    }

    #[test]
    fn turn_distance_to_range_excludes_minimum_range_dead_zone() {
        let map = Map::new(
            5,
            1,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let registry = MasterDataRegistry::load().unwrap_or_default();
        let mut cache = TurnDistanceCache::default();

        let distance = calculate_turn_distance_to_range(
            &map,
            &registry,
            &HashMap::default(),
            (3, 0),
            (4, 0),
            MovementType::Infantry,
            3,
            2,
            3,
            PlayerId(1),
            &mut cache,
        );

        assert_eq!(distance.turns, 1);
        assert_eq!(distance.used_mp, 1);
    }

    #[test]
    fn turn_distance_to_range_accepts_existing_firing_position() {
        let map = Map::new(
            5,
            1,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let registry = MasterDataRegistry::load().unwrap_or_default();
        let mut cache = TurnDistanceCache::default();

        let distance = calculate_turn_distance_to_range(
            &map,
            &registry,
            &HashMap::default(),
            (2, 0),
            (4, 0),
            MovementType::Infantry,
            3,
            2,
            3,
            PlayerId(1),
            &mut cache,
        );

        assert_eq!(distance.turns, 0);
        assert_eq!(distance.used_mp, 0);
    }

    #[test]
    fn action_distance_respects_turn_movement_boundaries() {
        let map = Map::new(
            6,
            1,
            Terrain::Forest,
            crate::resources::GridTopology::Square,
        );
        let registry = MasterDataRegistry::load().unwrap_or_default();
        let mut cache = ActionTurnDistanceCache::default();

        let distance = calculate_action_distance_to_range(
            &map,
            &registry,
            &HashMap::default(),
            (0, 0),
            (5, 0),
            MovementType::Tank,
            5,
            99,
            0,
            0,
            PlayerId(1),
            &mut cache,
        )
        .unwrap();

        assert_eq!(distance.turns, 3);
        assert_eq!(distance.used_mp, 10);
        // 消費燃料は歩数ではなく使った移動力（進入コストの合計）と一致する
        assert_eq!(distance.used_fuel, 10);
    }

    #[test]
    fn action_distance_counts_fuel_by_movement_cost() {
        let map = Map::new(
            3,
            1,
            Terrain::Forest,
            crate::resources::GridTopology::Square,
        );
        let registry = MasterDataRegistry::load().unwrap_or_default();
        let mut cache = ActionTurnDistanceCache::default();

        // 森2マス（進入コスト2×2=4）は燃料2では到達不可
        assert!(
            calculate_action_distance_to_range(
                &map,
                &registry,
                &HashMap::default(),
                (0, 0),
                (2, 0),
                MovementType::Tank,
                5,
                2,
                0,
                0,
                PlayerId(1),
                &mut cache,
            )
            .is_none()
        );

        let distance = calculate_action_distance_to_range(
            &map,
            &registry,
            &HashMap::default(),
            (0, 0),
            (2, 0),
            MovementType::Tank,
            5,
            4,
            0,
            0,
            PlayerId(1),
            &mut cache,
        )
        .unwrap();

        assert_eq!(distance.used_mp, 4);
        assert_eq!(distance.used_fuel, 4);
    }

    #[test]
    fn action_distance_adds_setup_turn_for_moved_indirect_attack() {
        let map = Map::new(
            5,
            1,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let registry = MasterDataRegistry::load().unwrap_or_default();
        let mut cache = ActionTurnDistanceCache::default();

        let distance = calculate_action_distance_to_range(
            &map,
            &registry,
            &HashMap::default(),
            (0, 0),
            (4, 0),
            MovementType::Tank,
            1,
            99,
            1,
            3,
            PlayerId(1),
            &mut cache,
        )
        .unwrap();

        assert_eq!(distance.turns, 2);
        assert_eq!(distance.used_fuel, 1);
    }

    #[test]
    fn action_distance_reuses_one_source_search_for_multiple_targets() {
        let map = Map::new(
            7,
            1,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let registry = MasterDataRegistry::load().unwrap_or_default();
        let mut cache = ActionTurnDistanceCache::default();

        let first = calculate_action_distance_to_range(
            &map,
            &registry,
            &HashMap::default(),
            (0, 0),
            (4, 0),
            MovementType::Tank,
            3,
            99,
            1,
            1,
            PlayerId(1),
            &mut cache,
        )
        .unwrap();
        let second = calculate_action_distance_to_range(
            &map,
            &registry,
            &HashMap::default(),
            (0, 0),
            (6, 0),
            MovementType::Tank,
            3,
            99,
            1,
            1,
            PlayerId(1),
            &mut cache,
        )
        .unwrap();

        assert_eq!(first.turns, 1);
        assert_eq!(second.turns, 2);
        assert_eq!(cache.source_cache.len(), 1);
    }

    #[test]
    fn action_distance_rejects_allied_occupied_firing_position() {
        let map = Map::new(
            3,
            1,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let registry = MasterDataRegistry::load().unwrap_or_default();
        let mut cache = ActionTurnDistanceCache::default();
        let unit_positions = HashMap::from_iter([(
            (1, 0),
            OccupantInfo {
                player_id: PlayerId(1),
                unit_type: crate::resources::UnitType::Infantry,
                is_transport: false,
                free_slots: 0,
                loadable_types: Vec::new(),
            },
        )]);

        assert!(
            calculate_action_distance_to_range(
                &map,
                &registry,
                &unit_positions,
                (0, 0),
                (2, 0),
                MovementType::Tank,
                5,
                99,
                1,
                1,
                PlayerId(1),
                &mut cache,
            )
            .is_none()
        );
    }

    #[test]
    fn test_turn_distance_unreachable() {
        let mut map = Map::new(
            5,
            1,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let _ = map.set_terrain(2, 0, Terrain::Sea); // 海は歩兵進入不可
        let registry = MasterDataRegistry::load().unwrap_or_default();
        let mut cache = TurnDistanceCache::default();
        let unit_positions = HashMap::default();

        let dist = calculate_turn_distance(
            &map,
            &registry,
            &unit_positions,
            (0, 0),
            (4, 0),
            MovementType::Infantry,
            3,
            0,
            PlayerId(1),
            &mut cache,
        );
        assert_eq!(dist.turns, 51);
    }

    /// 移動力4の戦車は、進入cost6の川には入れない。川だけの壁なら到達不能（近似値）、
    /// 橋があれば橋を通る経路の消費移動力で測る。
    #[test]
    fn turn_distance_does_not_cross_terrain_costlier_than_max_mp() {
        let mut map = Map::new(
            5,
            3,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        for y in 0..3 {
            map.set_terrain(2, y, Terrain::River).unwrap();
        }
        let registry = MasterDataRegistry::load().unwrap_or_default();
        let river_cost = get_valid_movement_cost(&registry, MovementType::Tank, Terrain::River)
            .expect("戦車の川costは有限値");
        assert!(river_cost > 4, "前提: 川costは移動力4を超える");

        let mut cache = TurnDistanceCache::default();
        let blocked = calculate_turn_distance(
            &map,
            &registry,
            &HashMap::default(),
            (0, 1),
            (4, 1),
            MovementType::Tank,
            4,
            0,
            PlayerId(1),
            &mut cache,
        );
        assert_eq!(
            blocked.used_mp,
            u32::MAX,
            "川だけの壁は移動力4の戦車に到達不能として扱う"
        );

        // 橋を1か所かけると、橋を通る経路で測れる。
        map.set_terrain(2, 2, Terrain::Bridge).unwrap();
        let mut cache = TurnDistanceCache::default();
        let bridged = calculate_turn_distance(
            &map,
            &registry,
            &HashMap::default(),
            (0, 1),
            (4, 1),
            MovementType::Tank,
            4,
            0,
            PlayerId(1),
            &mut cache,
        );
        assert_ne!(bridged.used_mp, u32::MAX);
        assert!(bridged.used_mp < river_cost + 4, "川を渡る経路を使わない");
    }

    #[test]
    fn terrain_reachability_does_not_use_unreachable_approximation() {
        let mut map = Map::new(
            3,
            1,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        map.set_terrain(1, 0, Terrain::Sea).unwrap();
        let registry = MasterDataRegistry::load().unwrap_or_default();

        assert!(!is_terrain_reachable(
            &map,
            &registry,
            (0, 0),
            (2, 0),
            MovementType::Infantry,
        ));
        assert!(is_terrain_reachable(
            &map,
            &registry,
            (0, 0),
            (2, 0),
            MovementType::Air,
        ));
    }

    #[test]
    fn standard_action_distance_cache_distinguishes_occupancy() {
        let map = Map::new(
            5,
            1,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let registry = MasterDataRegistry::load().unwrap_or_default();
        let empty = HashMap::default();
        let blocked = HashMap::from_iter([(
            (2, 0),
            OccupantInfo {
                player_id: PlayerId(2),
                unit_type: crate::resources::UnitType::Infantry,
                is_transport: false,
                free_slots: 0,
                loadable_types: Vec::new(),
            },
        )]);

        // 同一目標のキャッシュと、異なる目標へ共有する始点キャッシュの両方を検証する。
        // 1つのキャッシュに対し、(目標x, 遮断の有無) の組を順に問い合わせる。
        for targets in [[4, 4], [3, 4]] {
            for blocked_first in [false, true] {
                let mut cache = ActionTurnDistanceCache::default();
                let queries = [(targets[0], blocked_first), (targets[1], !blocked_first)];
                for (target_x, is_blocked) in queries {
                    let result = calculate_action_distance_to_range(
                        &map,
                        &registry,
                        if is_blocked { &blocked } else { &empty },
                        (0, 0),
                        (target_x, 0),
                        MovementType::Infantry,
                        3,
                        99,
                        1,
                        1,
                        PlayerId(1),
                        &mut cache,
                    );
                    assert_eq!(
                        result.is_none(),
                        is_blocked,
                        "targets: {targets:?}, blocked_first: {blocked_first}, target_x: {target_x}"
                    );
                }
            }
        }
    }
}

// 小規模マップ戦略など拡張経路の実装。main互換経路と本文が異なる関数と拡張専用の項目を置く。
mod action_distance;
pub(crate) use action_distance::calculate_action_distance_to_range_after_leaving_start;
