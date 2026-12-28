use crate::collections::HashMap;
use crate::components::*;
use crate::events::*;
use crate::resources::*;
use bevy_ecs::prelude::*;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
#[derive(Clone)]
pub struct OccupantInfo {
    pub player_id: PlayerId,
    pub is_transport: bool,
    pub unit_type: UnitType,
    pub loadable_types: Vec<UnitType>,
    pub free_slots: u32,
}

pub fn is_enemy_zoc(
    map: &Map,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    player_id: PlayerId,
    x: usize,
    y: usize,
) -> bool {
    let adj = map.get_adjacent(x, y);
    for &(nx, ny) in &adj {
        if unit_positions
            .get(&(nx, ny))
            .is_some_and(|occ| occ.player_id != player_id)
        {
            return true;
        }
    }
    false
}

/// ユニットの移動タイプと地形から有効な移動コスト（99未満）を返します。
pub fn get_valid_movement_cost(
    master_data: &crate::resources::master_data::MasterDataRegistry,
    movement_type: MovementType,
    terrain: Terrain,
) -> Option<u32> {
    master_data
        .get_movement_cost(movement_type, terrain.as_str())
        .filter(|&c| c < 99)
}

/// 移動タイプごとの有効な移動コストテーブルを事前に構築します。
pub fn terrain_valid_movement_cost_table(
    master_data: &crate::resources::master_data::MasterDataRegistry,
    movement_type: MovementType,
) -> [Option<u32>; Terrain::COUNT] {
    let mut table = [None; Terrain::COUNT];
    for &(terrain, _) in crate::resources::TERRAIN_MAP {
        table[terrain.as_index()] = get_valid_movement_cost(master_data, movement_type, terrain);
    }
    table
}

/// 指定マスの自軍輸送船へ、陸上ユニットが浅瀬から搭載目的で進入できるかを判定します。
fn is_boardable_shoal_transport(
    map: &Map,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    tile: (usize, usize),
    movement_type: MovementType,
    player_id: PlayerId,
    moving_unit_type: UnitType,
) -> bool {
    if matches!(movement_type, MovementType::Air | MovementType::Ship)
        || map.get_terrain(tile.0, tile.1) != Some(Terrain::Shoal)
    {
        return false;
    }

    unit_positions.get(&tile).is_some_and(|occupant| {
        occupant.player_id == player_id
            && occupant.is_transport
            && occupant.free_slots > 0
            && occupant.loadable_types.contains(&moving_unit_type)
    })
}

/// 指定された地点から到達可能なすべてのタイルについて `(最小移動コスト, 消費燃料)` を計算します。
///
/// ZOC・燃料・地形・占有の制約を一箇所で適用する。消費燃料は歩数ではなく、
/// 経路で使った移動力（地形コストの合計）に等しい。そのため消費燃料は常に最小移動コストと一致する。
#[allow(clippy::too_many_arguments)]
pub fn calculate_reachable_tile_costs_and_fuel(
    map: &Map,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    start: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    max_fuel: u32,
    player_id: PlayerId,
    moving_unit_type: UnitType,
    master_data: &crate::resources::master_data::MasterDataRegistry,
) -> BTreeMap<(usize, usize), (u32, u32)> {
    #[derive(Copy, Clone, Eq, PartialEq)]
    struct State {
        cost: u32,
        fuel_used: u32,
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

    // 到達候補は AI が同点候補のうち最初に見つかったものを選ぶため、座標順で
    // 安定する BTreeMap を用いる。値は移動経路の最小コストである。
    let mut reachable = BTreeMap::new();
    let mut heap = BinaryHeap::new();
    let mut min_cost: HashMap<(usize, usize), u32> = HashMap::default();

    heap.push(State {
        cost: 0,
        fuel_used: 0,
        position: start,
    });
    min_cost.insert(start, 0);

    while let Some(State {
        cost,
        fuel_used,
        position,
    }) = heap.pop()
    {
        if min_cost.get(&position).is_some_and(|&c| cost > c) {
            continue;
        }

        reachable.insert(position, (cost, fuel_used));

        if fuel_used >= max_fuel {
            continue;
        }

        // 敵ユニットによるZOC（隣接マスに敵がいる）に進入した場合は、そのマスで停止しなければならない
        if position != start && is_enemy_zoc(map, unit_positions, player_id, position.0, position.1)
        {
            continue;
        }

        // 敵ユニットが占有しているマスは通過不可
        if position != start
            && unit_positions
                .get(&position)
                .is_some_and(|occ| occ.player_id != player_id)
        {
            continue; // Enemy unit: Cannot expand through (block)
        }

        // 浅瀬の自軍輸送船マスに到達した場合は搭載停止となるため、そこからの移動拡張は行わない
        if position != start
            && is_boardable_shoal_transport(
                map,
                unit_positions,
                position,
                movement_type,
                player_id,
                moving_unit_type,
            )
        {
            continue;
        }

        for (nx, ny) in map.get_adjacent(position.0, position.1) {
            if unit_positions
                .get(&(nx, ny))
                .is_some_and(|occ| occ.player_id != player_id)
            {
                continue; // Enemy: Can't enter/pass
            }

            let normal_terrain_cost = map
                .get_terrain(nx, ny)
                .and_then(|t| get_valid_movement_cost(master_data, movement_type, t));

            let is_shoal_transport = is_boardable_shoal_transport(
                map,
                unit_positions,
                (nx, ny),
                movement_type,
                player_id,
                moving_unit_type,
            );

            let terrain_cost = if is_shoal_transport {
                Some(1)
            } else {
                normal_terrain_cost
            };

            if let Some(terrain_cost) = terrain_cost {
                let next_cost = cost + terrain_cost;
                // 燃料は歩数ではなく、使った移動力（進入コスト）分だけ減る
                let next_fuel = fuel_used + terrain_cost;

                if next_cost <= max_mp && next_fuel <= max_fuel {
                    let is_better = min_cost.get(&(nx, ny)).is_none_or(|&c| next_cost < c);
                    if is_better {
                        min_cost.insert((nx, ny), next_cost);
                        heap.push(State {
                            cost: next_cost,
                            fuel_used: next_fuel,
                            position: (nx, ny),
                        });
                    }
                }
            }
        }
    }

    reachable.retain(|&pos, _| {
        if pos == start {
            true
        } else if let Some(occ) = unit_positions.get(&pos) {
            occ.player_id == player_id
                && ((occ.is_transport
                    && occ.free_slots > 0
                    && occ.loadable_types.contains(&moving_unit_type))
                    || occ.unit_type == moving_unit_type)
        } else {
            true
        }
    });
    reachable
}

/// 指定された地点から到達可能なすべてのタイルの移動コストを計算します。
///
/// ZOC・燃料・地形・占有の制約を一箇所で適用する。GB版AI移植では、この
/// コスト付きの候補フィールドを使って後段の行動候補を絞り込む。
#[allow(clippy::too_many_arguments)]
pub fn calculate_reachable_tile_costs(
    map: &Map,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    start: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    max_fuel: u32,
    player_id: PlayerId,
    moving_unit_type: UnitType,
    master_data: &crate::resources::master_data::MasterDataRegistry,
) -> BTreeMap<(usize, usize), u32> {
    calculate_reachable_tile_costs_and_fuel(
        map,
        unit_positions,
        start,
        movement_type,
        max_mp,
        max_fuel,
        player_id,
        moving_unit_type,
        master_data,
    )
    .into_iter()
    .map(|(pos, (cost, _))| (pos, cost))
    .collect()
}

/// 指定された地点から到達可能なすべてのタイルの座標を計算します。
///
/// 既存のAI・UI向けの互換API。コスト付き候補が必要なAIは
/// [`calculate_reachable_tile_costs`] を利用する。
#[allow(clippy::too_many_arguments)]
pub fn calculate_reachable_tiles(
    map: &Map,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    start: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    max_fuel: u32,
    player_id: PlayerId,
    moving_unit_type: UnitType,
    master_data: &crate::resources::master_data::MasterDataRegistry,
) -> BTreeSet<(usize, usize)> {
    calculate_reachable_tile_costs(
        map,
        unit_positions,
        start,
        movement_type,
        max_mp,
        max_fuel,
        player_id,
        moving_unit_type,
        master_data,
    )
    .into_keys()
    .collect()
}

/// 盤面上の部隊が今の手番で移動先にできるマスを返します。移動済みなら現在地だけです。
///
/// 部隊に位置や能力値がない場合は空を返します。
pub fn reachable_tiles_for(world: &mut World, unit: Entity) -> BTreeSet<(usize, usize)> {
    let Some(start) = world.get::<GridPosition>(unit).map(|p| (p.x, p.y)) else {
        return BTreeSet::new();
    };
    if world.get::<HasMoved>(unit).is_some_and(|h| h.0) {
        return BTreeSet::from([start]);
    }
    let Some((movement_type, max_movement, unit_type)) = world
        .get::<UnitStats>(unit)
        .map(|s| (s.movement_type, s.max_movement, s.unit_type))
    else {
        return BTreeSet::new();
    };
    let fuel = world.get::<Fuel>(unit).map_or(0, |f| f.current);
    let player_id = world.get::<Faction>(unit).map_or(PlayerId(1), |f| f.0);

    // 自分と搭載中の部隊を除いた、盤上の占有状況
    let mut unit_positions = HashMap::default();
    let mut query = world.query::<(
        Entity,
        &GridPosition,
        &Faction,
        &UnitStats,
        Option<&CargoCapacity>,
        Option<&Transporting>,
    )>();
    for (entity, pos, faction, stats, cargo, transporting) in query.iter(world) {
        if entity == unit || transporting.is_some() {
            continue;
        }
        let free_slots = cargo
            .map(|c| c.max.saturating_sub(c.loaded.len() as u32))
            .unwrap_or(0);
        unit_positions.insert(
            (pos.x, pos.y),
            OccupantInfo {
                player_id: faction.0,
                is_transport: stats.max_cargo > 0,
                unit_type: stats.unit_type,
                loadable_types: stats.loadable_unit_types.clone(),
                free_slots,
            },
        );
    }

    let (Some(map), Some(master_data)) = (
        world.get_resource::<Map>(),
        world.get_resource::<crate::resources::master_data::MasterDataRegistry>(),
    ) else {
        return BTreeSet::new();
    };
    calculate_reachable_tiles(
        map,
        &unit_positions,
        start,
        movement_type,
        max_movement,
        fuel,
        player_id,
        unit_type,
        master_data,
    )
}

/// A*アルゴリズムを用いて、目的地までの最短経路を探索し、(経路, 消費コスト, 消費燃料) を返します。
#[allow(clippy::too_many_arguments)]
#[allow(clippy::type_complexity)]
pub fn find_path_a_star(
    map: &Map,
    unit_positions: &HashMap<(usize, usize), OccupantInfo>,
    start: (usize, usize),
    goal: (usize, usize),
    movement_type: MovementType,
    max_mp: u32,
    max_fuel: u32,
    player_id: PlayerId,
    moving_unit_type: UnitType,
    master_data: &crate::resources::master_data::MasterDataRegistry,
) -> Option<(Vec<(usize, usize)>, u32, u32)> {
    let reachable = calculate_reachable_tiles(
        map,
        unit_positions,
        start,
        movement_type,
        max_mp,
        max_fuel,
        player_id,
        moving_unit_type,
        master_data,
    );
    if !reachable.contains(&goal) {
        return None;
    }

    #[derive(Copy, Clone, Eq, PartialEq)]
    struct AStarState {
        cost: u32,
        fuel_used: u32,
        position: (usize, usize),
        f_score: u32,
    }

    impl Ord for AStarState {
        fn cmp(&self, other: &Self) -> std::cmp::Ordering {
            other
                .f_score
                .cmp(&self.f_score)
                .then_with(|| self.position.cmp(&other.position))
        }
    }
    impl PartialOrd for AStarState {
        fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(other))
        }
    }

    // トポロジー（スクエア/ヘックス）に応じたグリッド距離を許容ヒューリスティックとして使う
    let heuristic =
        |a: (usize, usize), b: (usize, usize)| -> u32 { map.distance(a.0, a.1, b.0, b.1) };

    let mut heap = BinaryHeap::new();
    let mut came_from: HashMap<(usize, usize), (usize, usize)> = HashMap::default();
    let mut g_score: HashMap<(usize, usize), u32> = HashMap::default();
    let mut fuel_score: HashMap<(usize, usize), u32> = HashMap::default();

    g_score.insert(start, 0);
    fuel_score.insert(start, 0);
    heap.push(AStarState {
        cost: 0,
        fuel_used: 0,
        position: start,
        f_score: heuristic(start, goal),
    });

    while let Some(AStarState {
        cost,
        fuel_used,
        position,
        ..
    }) = heap.pop()
    {
        if position == goal {
            let mut curr = goal;
            let mut path = vec![curr];
            while let Some(&prev) = came_from.get(&curr) {
                curr = prev;
                path.push(curr);
            }
            path.reverse();
            return Some((path, cost, fuel_used));
        }

        if g_score.get(&position).is_some_and(|&g| cost > g) {
            continue;
        }

        if fuel_used >= max_fuel {
            continue;
        }
        // 敵ZOC進入による強制停止
        if position != start && is_enemy_zoc(map, unit_positions, player_id, position.0, position.1)
        {
            continue;
        }

        // 敵ユニットがいるマスは通過不可
        if position != start
            && unit_positions
                .get(&position)
                .is_some_and(|occ| occ.player_id != player_id)
        {
            continue; // Enemy unit: Cannot expand through
        }

        for (nx, ny) in map.get_adjacent(position.0, position.1) {
            let occ_opt = unit_positions.get(&(nx, ny));
            if let Some(occ) = occ_opt {
                if occ.player_id != player_id {
                    if (nx, ny) != goal {
                        continue; // Enemy: Can't enter/pass unless it's the goal itself
                    }
                } else if (nx, ny) == goal {
                    let can_load = occ.is_transport
                        && occ.free_slots > 0
                        && occ.loadable_types.contains(&moving_unit_type);
                    let can_merge = occ.unit_type == moving_unit_type;
                    if !can_load && !can_merge {
                        continue; // Destination occupied by ally, not a valid transport or merge target
                    }
                }
            }

            let normal_terrain_cost = map
                .get_terrain(nx, ny)
                .and_then(|t| get_valid_movement_cost(master_data, movement_type, t));

            let is_shoal_transport = is_boardable_shoal_transport(
                map,
                unit_positions,
                (nx, ny),
                movement_type,
                player_id,
                moving_unit_type,
            );

            let terrain_cost = if is_shoal_transport {
                Some(1)
            } else {
                normal_terrain_cost
            };

            if is_shoal_transport && (nx, ny) != goal {
                continue;
            }

            if let Some(terrain_cost) = terrain_cost {
                let next_cost = cost + terrain_cost;
                // 燃料は歩数ではなく、使った移動力（進入コスト）分だけ減る
                let next_fuel = fuel_used + terrain_cost;

                if next_cost <= max_mp && next_fuel <= max_fuel {
                    let is_better = g_score.get(&(nx, ny)).is_none_or(|&g| next_cost < g);
                    if is_better {
                        g_score.insert((nx, ny), next_cost);
                        fuel_score.insert((nx, ny), next_fuel);
                        came_from.insert((nx, ny), position);
                        heap.push(AStarState {
                            cost: next_cost,
                            fuel_used: next_fuel,
                            position: (nx, ny),
                            f_score: next_cost + heuristic((nx, ny), goal),
                        });
                    }
                }
            }
        }
    }

    None
}

/// ユニットの移動コマンド(`MoveUnitCommand`)を処理するシステム。
///
/// 【処理の流れ】
/// 1. ユニットの現在位置(`GridPosition`)、燃料(`Fuel`)、移動力(`UnitStats`)を取得します。
/// 2. A*アルゴリズムを用いて、目的地までの到達可能性と消費燃料・コストを計算します。
/// 3. 移動可能であれば、位置情報を更新し、燃料を消費します。
/// 4. ユニットの `HasMoved` フラグを true に設定します。
/// 5. 移動結果を `UnitMovedEvent` として発行します。
#[allow(clippy::type_complexity)]
#[allow(clippy::too_many_arguments)]
pub fn move_unit_system(
    mut event_reader: MessageReader<MoveUnitCommand>,
    mut moved_events: MessageWriter<UnitMovedEvent>,
    mut q_units: Query<(
        Entity,
        &mut GridPosition,
        &mut Fuel,
        &mut HasMoved,
        &Faction,
        &UnitStats,
        &ActionCompleted,
        Option<&Transporting>,
        Option<&CargoCapacity>,
    )>,
    map: Res<Map>,
    players: Res<Players>,
    match_state: Res<MatchState>,
    master_data: Res<crate::resources::master_data::MasterDataRegistry>,
    mut commands: Commands,
    mut diagnostic: Option<ResMut<ProductionDiagnostic>>,
) {
    if match_state.game_over.is_some() || match_state.current_phase != Phase::Main {
        return;
    }
    let active_player = players.0[match_state.active_player_index.0].id;

    for event in event_reader.read() {
        if let Some(ref mut diag) = diagnostic {
            diag.last_event = Some(format!("{:?}", event));
        }
        let mut unit_positions = HashMap::default();
        for (e, pos, _, _, faction, stats, _, trans, cargo_opt) in q_units.iter() {
            if e != event.unit_entity && trans.is_none() {
                let free_slots = cargo_opt
                    .map(|c| c.max.saturating_sub(c.loaded.len() as u32))
                    .unwrap_or(0);
                unit_positions.insert(
                    (pos.x, pos.y),
                    OccupantInfo {
                        player_id: faction.0,
                        is_transport: stats.max_cargo > 0,
                        unit_type: stats.unit_type,
                        loadable_types: stats.loadable_unit_types.clone(),
                        free_slots,
                    },
                );
            }
        }

        if let Ok((
            entity,
            mut pos,
            mut fuel,
            mut has_moved,
            faction,
            stats,
            action_completed,
            _,
            _,
        )) = q_units.get_mut(event.unit_entity)
        {
            if faction.0 != active_player {
                continue;
            }
            if action_completed.0 {
                continue;
            }
            if has_moved.0 {
                continue;
            }
            if let Some((_path, _cost, fuel_used)) = find_path_a_star(
                &map,
                &unit_positions,
                (pos.x, pos.y),
                (event.target_x, event.target_y),
                stats.movement_type,
                stats.max_movement,
                fuel.current,
                faction.0,
                stats.unit_type,
                &master_data,
            ) {
                let from = *pos;
                pos.x = event.target_x;
                pos.y = event.target_y;
                let old_fuel = fuel.current;
                fuel.current = fuel.current.saturating_sub(fuel_used);

                // 実際に座標が変化した場合だけ移動済みとし、移動履歴を記録する
                if from.x != event.target_x || from.y != event.target_y {
                    has_moved.0 = true;
                    // Record for undo
                    commands.insert_resource(PendingMove {
                        unit_entity: entity,
                        original_pos: from,
                        original_fuel: Fuel {
                            current: old_fuel,
                            max: fuel.max,
                        },
                    });
                }

                // Fire event
                moved_events.write(UnitMovedEvent {
                    entity,
                    from,
                    to: *pos,
                    fuel_used,
                });
            }
        }
    }
}

/// 移動の取り消し（Undo）コマンドを処理します。
pub fn undo_move_system(
    mut commands: Commands,
    mut undo_events: MessageReader<UndoMoveCommand>,
    pending_move: Option<Res<PendingMove>>,
    mut q_units: Query<(&mut GridPosition, &mut Fuel, &mut HasMoved)>,
) {
    for _ in undo_events.read() {
        if let Some(pending) = &pending_move {
            if let Ok((mut pos, mut fuel, mut has_moved)) = q_units.get_mut(pending.unit_entity) {
                // 位置、燃料、移動済みフラグを復元
                *pos = pending.original_pos;
                *fuel = pending.original_fuel;
                has_moved.0 = false;
            }
            // 移動履歴を削除
            commands.remove_resource::<PendingMove>();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_infantry_stats() -> UnitStats {
        UnitStats {
            ammo1_cost: 0,
            ammo2_cost: 0,
            unit_type: UnitType::Infantry,
            cost: 1000,
            max_movement: 3,
            movement_type: MovementType::Infantry,
            max_fuel: 99,
            max_ammo1: 0,
            max_ammo2: 0,
            min_range: 1,
            max_range: 1,
            daily_fuel_consumption: 0,
            can_capture: true,
            can_supply: false,
            max_cargo: 0,
            loadable_unit_types: vec![],
        }
    }

    fn create_bcopter_stats() -> UnitStats {
        UnitStats {
            ammo1_cost: 0,
            ammo2_cost: 0,
            unit_type: UnitType::Bcopters,
            cost: 9000,
            max_movement: 6,
            movement_type: MovementType::Air,
            max_fuel: 3,
            max_ammo1: 6,
            max_ammo2: 0,
            min_range: 1,
            max_range: 1,
            daily_fuel_consumption: 2,
            can_capture: false,
            can_supply: false,
            max_cargo: 0,
            loadable_unit_types: vec![],
        }
    }

    fn create_transport_heli_stats() -> UnitStats {
        UnitStats {
            ammo1_cost: 0,
            ammo2_cost: 0,
            unit_type: UnitType::TransportHelicopter,
            cost: 5000,
            max_movement: 6,
            movement_type: MovementType::Air,
            max_fuel: 99,
            max_ammo1: 0,
            max_ammo2: 0,
            min_range: 1,
            max_range: 1,
            daily_fuel_consumption: 2,
            can_capture: false,
            can_supply: false,
            max_cargo: 2,
            loadable_unit_types: vec![UnitType::Infantry],
        }
    }

    #[test]
    fn test_move_unit_system() {
        let mut world = World::new();
        world.insert_resource(MatchState {
            current_phase: Phase::Main,
            ..Default::default()
        });
        world.insert_resource(Players(vec![
            Player::new(1, "P1".to_string()),
            Player::new(2, "P2".to_string()),
        ]));
        let mut map = Map::new(5, 5, Terrain::Plains, GridTopology::Square);
        map.set_terrain(0, 0, Terrain::Road).unwrap();
        world.insert_resource(map);
        world.insert_resource(crate::resources::master_data::MasterDataRegistry::load().unwrap());
        world.insert_resource(Messages::<MoveUnitCommand>::default());
        world.insert_resource(Messages::<UnitMovedEvent>::default());
        world.insert_resource(Messages::<LoadUnitCommand>::default());
        world.insert_resource(Messages::<UnitLoadedEvent>::default());
        world.insert_resource(Messages::<MergeUnitCommand>::default());

        let entity = world
            .spawn((
                GridPosition { x: 0, y: 0 },
                Fuel {
                    current: 10,
                    max: 10,
                },
                HasMoved(false),
                Faction(PlayerId(1)),
                UnitStats {
                    max_fuel: 10,
                    ..create_infantry_stats()
                },
                ActionCompleted(false),
            ))
            .id();

        world.write_message(MoveUnitCommand {
            unit_entity: entity,
            target_x: 2,
            target_y: 0,
        });

        let mut schedule = Schedule::default();
        schedule.add_systems(move_unit_system);
        schedule.run(&mut world);

        let pos = world.get::<GridPosition>(entity).unwrap();
        assert_eq!(pos.x, 2);
        assert_eq!(pos.y, 0);

        let fuel = world.get::<Fuel>(entity).unwrap();
        assert_eq!(fuel.current, 8); // Moved 2 tiles plains cost 1 each
    }

    /// 地形コスト2のマス（歩兵の山）を含む移動では、歩数ではなく使った移動力分だけ燃料が減る。
    #[test]
    fn test_move_unit_system_consumes_fuel_by_movement_cost() {
        let mut world = World::new();
        world.insert_resource(MatchState {
            current_phase: Phase::Main,
            ..Default::default()
        });
        world.insert_resource(Players(vec![
            Player::new(1, "P1".to_string()),
            Player::new(2, "P2".to_string()),
        ]));
        let mut map = Map::new(5, 5, Terrain::Plains, GridTopology::Square);
        // (1,0) は歩兵の移動コストが2の山。(2,0) は平地。
        map.set_terrain(1, 0, Terrain::Mountain).unwrap();
        world.insert_resource(map);
        world.insert_resource(crate::resources::master_data::MasterDataRegistry::load().unwrap());
        world.insert_resource(Messages::<MoveUnitCommand>::default());
        world.insert_resource(Messages::<UnitMovedEvent>::default());

        let entity = world
            .spawn((
                GridPosition { x: 0, y: 0 },
                Fuel {
                    current: 10,
                    max: 10,
                },
                HasMoved(false),
                Faction(PlayerId(1)),
                UnitStats {
                    max_fuel: 10,
                    ..create_infantry_stats()
                },
                ActionCompleted(false),
            ))
            .id();

        // 山(2) + 平地(1) = 移動力3。歩数は2だが燃料は3減る。
        world.write_message(MoveUnitCommand {
            unit_entity: entity,
            target_x: 2,
            target_y: 0,
        });

        let mut schedule = Schedule::default();
        schedule.add_systems(move_unit_system);
        schedule.run(&mut world);

        assert_eq!(world.get::<GridPosition>(entity).unwrap().x, 2);
        assert_eq!(world.get::<Fuel>(entity).unwrap().current, 7);
        let events = world.resource::<Messages<UnitMovedEvent>>();
        let mut cursor = events.get_cursor();
        let moved: Vec<_> = cursor.read(events).collect();
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].fuel_used, 3);
    }

    /// 歩数では足りても、地形コスト分の燃料が足りなければ到達できない。
    #[test]
    fn test_reachable_tiles_limited_by_fuel_in_movement_cost() {
        let mut map = Map::new(5, 1, Terrain::Plains, GridTopology::Square);
        map.set_terrain(1, 0, Terrain::Mountain).unwrap();
        let master_data = crate::resources::master_data::MasterDataRegistry::load().unwrap();
        let positions = HashMap::default();

        // 残り燃料2: 山(2)に入れるが、その先の平地(+1)へは燃料が足りない
        let reachable = calculate_reachable_tile_costs_and_fuel(
            &map,
            &positions,
            (0, 0),
            MovementType::Infantry,
            3,
            2,
            PlayerId(1),
            UnitType::Infantry,
            &master_data,
        );
        assert_eq!(reachable.get(&(1, 0)), Some(&(2, 2)));
        assert!(!reachable.contains_key(&(2, 0)));
    }

    #[test]
    fn test_move_unit_system_same_position_does_not_mark_as_moved() {
        let mut world = World::new();
        world.insert_resource(MatchState {
            current_phase: Phase::Main,
            ..Default::default()
        });
        world.insert_resource(Players(vec![
            Player::new(1, "P1".to_string()),
            Player::new(2, "P2".to_string()),
        ]));
        world.insert_resource(Map::new(5, 5, Terrain::Plains, GridTopology::Square));
        world.insert_resource(crate::resources::master_data::MasterDataRegistry::load().unwrap());
        world.insert_resource(Messages::<MoveUnitCommand>::default());
        world.insert_resource(Messages::<UnitMovedEvent>::default());
        world.insert_resource(Messages::<LoadUnitCommand>::default());
        world.insert_resource(Messages::<UnitLoadedEvent>::default());
        world.insert_resource(Messages::<MergeUnitCommand>::default());

        let entity = world
            .spawn((
                GridPosition { x: 2, y: 2 },
                Fuel {
                    current: 10,
                    max: 10,
                },
                HasMoved(false),
                Faction(PlayerId(1)),
                UnitStats {
                    max_fuel: 10,
                    ..create_infantry_stats()
                },
                ActionCompleted(false),
            ))
            .id();

        world.write_message(MoveUnitCommand {
            unit_entity: entity,
            target_x: 2,
            target_y: 2,
        });

        let mut schedule = Schedule::default();
        schedule.add_systems(move_unit_system);
        schedule.run(&mut world);

        // その場に留まる操作は実移動ではないため、間接攻撃を妨げる移動済み状態にしない
        assert!(!world.get::<HasMoved>(entity).unwrap().0);
        assert!(world.get_resource::<PendingMove>().is_none());
        assert_eq!(world.get::<Fuel>(entity).unwrap().current, 10);
    }

    #[test]
    fn test_air_unit_fuel_and_crash() {
        let mut world = World::new();
        world.insert_resource(MatchState::default());
        world.insert_resource(Players(vec![
            Player::new(1, "P1".to_string()),
            Player::new(2, "P2".to_string()),
        ]));
        let mut map = Map::new(5, 5, Terrain::Plains, GridTopology::Square);
        map.set_terrain(0, 0, Terrain::Airport).unwrap();
        world.insert_resource(map);
        world.insert_resource(crate::resources::master_data::MasterDataRegistry::load().unwrap());
        world.insert_resource(Messages::<crate::events::NextPhaseCommand>::default());
        world.insert_resource(Messages::<crate::events::GamePhaseChangedEvent>::default());

        world.spawn((
            GridPosition { x: 0, y: 0 },
            crate::components::Property::new(Terrain::Airport, Some(PlayerId(1)), 200),
        ));

        let heli_stats = create_bcopter_stats();

        // Heli at airport (will resupply/not crash)
        let heli1 = world
            .spawn((
                GridPosition { x: 0, y: 0 },
                Faction(PlayerId(1)),
                Health {
                    current: 100,
                    max: 100,
                },
                Fuel { current: 3, max: 3 },
                Ammo {
                    ammo1: 6,
                    max_ammo1: 6,
                    ammo2: 0,
                    max_ammo2: 0,
                },
                heli_stats.clone(),
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id();

        // Heli away from airport (will consume fuel and crash)
        let heli2 = world
            .spawn((
                GridPosition { x: 1, y: 1 },
                Faction(PlayerId(1)),
                Health {
                    current: 100,
                    max: 100,
                },
                Fuel { current: 3, max: 3 },
                Ammo {
                    ammo1: 6,
                    max_ammo1: 6,
                    ammo2: 0,
                    max_ammo2: 0,
                },
                heli_stats.clone(),
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id();

        let mut schedule = Schedule::default();
        schedule.add_systems(crate::systems::turn_management::next_phase_system);

        let advance_day = |w: &mut World, s: &mut Schedule| {
            for _ in 0..2 {
                w.write_message(crate::events::NextPhaseCommand);
                s.run(w);
            }
        };

        advance_day(&mut world, &mut schedule);
        let f2 = world.get::<Fuel>(heli2).unwrap();
        assert_eq!(f2.current, 1); // 3 - 2

        advance_day(&mut world, &mut schedule);
        let f2 = world.get::<Fuel>(heli2).unwrap();
        assert_eq!(f2.current, 0);

        advance_day(&mut world, &mut schedule);
        let h2 = world.get::<Health>(heli2).unwrap();
        assert!(h2.is_destroyed());

        let h1 = world.get::<Health>(heli1).unwrap();
        assert!(!h1.is_destroyed());
    }

    #[test]
    fn test_auto_load_on_move() {
        let mut world = World::new();
        world.insert_resource(MatchState::default());
        world.insert_resource(Players(vec![
            Player::new(1, "P1".to_string()),
            Player::new(2, "P2".to_string()),
        ]));
        let map = Map::new(10, 10, Terrain::Plains, GridTopology::Square);
        world.insert_resource(map);
        world.insert_resource(crate::resources::master_data::MasterDataRegistry::load().unwrap());
        world.insert_resource(Messages::<MoveUnitCommand>::default());
        world.insert_resource(Messages::<UnitMovedEvent>::default());
        world.insert_resource(Messages::<LoadUnitCommand>::default());
        world.insert_resource(Messages::<UnitLoadedEvent>::default());
        world.insert_resource(Messages::<MergeUnitCommand>::default());

        let transport_id = world
            .spawn((
                GridPosition { x: 5, y: 5 },
                Faction(PlayerId(1)),
                Health {
                    current: 100,
                    max: 100,
                },
                Fuel {
                    current: 99,
                    max: 99,
                },
                create_transport_heli_stats(),
                HasMoved(false),
                ActionCompleted(false),
                CargoCapacity {
                    max: 2,
                    loaded: vec![],
                },
            ))
            .id();

        let inf_entity = world
            .spawn((
                GridPosition { x: 3, y: 5 },
                Faction(PlayerId(1)),
                Health {
                    current: 100,
                    max: 100,
                },
                Fuel {
                    current: 99,
                    max: 99,
                },
                create_infantry_stats(),
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id();

        world.insert_resource(MatchState {
            current_phase: Phase::Main,
            ..Default::default()
        });

        world.write_message(MoveUnitCommand {
            unit_entity: inf_entity,
            target_x: 5,
            target_y: 5,
        });

        let mut schedule = Schedule::default();
        schedule.add_systems(super::move_unit_system);
        schedule.run(&mut world);

        // 手動で搭載コマンドを送信
        world.write_message(LoadUnitCommand {
            transport_entity: transport_id,
            unit_entity: inf_entity,
        });

        let mut load_schedule = Schedule::default();
        load_schedule.add_systems(crate::systems::transport::load_unit_system);
        load_schedule.run(&mut world);

        // 搭載されているか確認
        let cargo = world.get::<CargoCapacity>(transport_id).unwrap();
        assert_eq!(cargo.loaded.len(), 1);
        assert_eq!(cargo.loaded[0], inf_entity);
    }

    #[test]
    fn test_pass_through_allied_unit() {
        let mut world = World::new();
        world.insert_resource(MatchState {
            current_phase: Phase::Main,
            ..Default::default()
        });
        world.insert_resource(Players(vec![
            Player::new(1, "P1".to_string()),
            Player::new(2, "P2".to_string()),
        ]));
        let map = Map::new(5, 5, Terrain::Plains, GridTopology::Square);
        world.insert_resource(map);
        world.insert_resource(crate::resources::master_data::MasterDataRegistry::load().unwrap());
        world.insert_resource(Messages::<MoveUnitCommand>::default());
        world.insert_resource(Messages::<UnitMovedEvent>::default());
        world.insert_resource(Messages::<LoadUnitCommand>::default());
        world.insert_resource(Messages::<UnitLoadedEvent>::default());
        world.insert_resource(Messages::<MergeUnitCommand>::default());

        let inf_stats = create_infantry_stats();

        // Subject unit (Player 1)
        let subject = world
            .spawn((
                GridPosition { x: 0, y: 0 },
                Faction(PlayerId(1)),
                Fuel {
                    current: 99,
                    max: 99,
                },
                inf_stats.clone(),
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id();

        // Allied unit at (1, 0)
        world.spawn((
            GridPosition { x: 1, y: 0 },
            Faction(PlayerId(1)),
            inf_stats.clone(),
            Fuel {
                current: 10,
                max: 10,
            },
            HasMoved(false),
            ActionCompleted(false),
        ));

        // Move to (2, 0) through (1, 0)
        world.write_message(MoveUnitCommand {
            unit_entity: subject,
            target_x: 2,
            target_y: 0,
        });

        let mut schedule = Schedule::default();
        schedule.add_systems(move_unit_system);
        schedule.run(&mut world);

        let pos = world.get::<GridPosition>(subject).unwrap();
        assert_eq!(pos.x, 2, "Should be able to pass through allied unit");
        assert_eq!(pos.y, 0);
    }

    #[test]
    fn test_cannot_stop_on_allied_unit() {
        let mut world = World::new();
        world.insert_resource(MatchState {
            current_phase: Phase::Main,
            ..Default::default()
        });
        world.insert_resource(Players(vec![Player {
            id: PlayerId(1),
            name: "P1".to_string(),
            funds: 1000,
        }]));
        let map = Map::new(10, 10, Terrain::Plains, GridTopology::Square);
        world.insert_resource(map);
        world.insert_resource(Messages::<MoveUnitCommand>::default());
        world.insert_resource(Messages::<UnitMovedEvent>::default());
        world.insert_resource(Messages::<LoadUnitCommand>::default());
        world.insert_resource(Messages::<UnitLoadedEvent>::default());
        world.insert_resource(Messages::<MergeUnitCommand>::default());
        world.insert_resource(crate::resources::master_data::MasterDataRegistry::load().unwrap());

        let inf_stats = create_infantry_stats();

        // Subject unit (Infantry)
        let subject = world
            .spawn((
                GridPosition { x: 0, y: 0 },
                Faction(PlayerId(1)),
                Fuel {
                    current: 99,
                    max: 99,
                },
                inf_stats.clone(),
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id();

        // Allied unit at (1, 0) - Different type (Tank) to test blocking (cannot merge)
        let mut tank_stats = inf_stats.clone();
        tank_stats.unit_type = UnitType::Tank;
        world.spawn((
            GridPosition { x: 1, y: 0 },
            Faction(PlayerId(1)),
            tank_stats,
            Fuel {
                current: 10,
                max: 10,
            },
            HasMoved(false),
            ActionCompleted(false),
        ));

        // Try to move to (1, 0)
        world.write_message(MoveUnitCommand {
            unit_entity: subject,
            target_x: 1,
            target_y: 0,
        });

        let mut schedule = Schedule::default();
        schedule.add_systems(move_unit_system);
        schedule.run(&mut world);

        let pos = world.get::<GridPosition>(subject).unwrap();
        assert_eq!(
            pos.x, 0,
            "Should NOT be able to stop on different type allied unit"
        );
        assert_eq!(pos.y, 0);
    }

    #[test]
    fn test_merge_reachability() {
        let mut world = World::new();
        world.insert_resource(MatchState {
            current_phase: Phase::Main,
            ..Default::default()
        });
        world.insert_resource(Players(vec![Player {
            id: PlayerId(1),
            name: "P1".to_string(),
            funds: 1000,
        }]));
        let map = Map::new(10, 10, Terrain::Plains, GridTopology::Square);
        world.insert_resource(map);
        world.insert_resource(Messages::<MoveUnitCommand>::default());
        world.insert_resource(Messages::<UnitMovedEvent>::default());
        world.insert_resource(Messages::<LoadUnitCommand>::default());
        world.insert_resource(Messages::<UnitLoadedEvent>::default());
        world.insert_resource(Messages::<MergeUnitCommand>::default());
        world.insert_resource(crate::resources::master_data::MasterDataRegistry::load().unwrap());

        let inf_stats = create_infantry_stats();

        let subject = world
            .spawn((
                GridPosition { x: 0, y: 0 },
                Faction(PlayerId(1)),
                Fuel {
                    current: 50,
                    max: 99,
                },
                inf_stats.clone(),
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id();

        // Same type allied unit at (1, 0) - Should allow merge movement
        world.spawn((
            GridPosition { x: 1, y: 0 },
            Faction(PlayerId(1)),
            inf_stats.clone(),
            Fuel {
                current: 10,
                max: 10,
            },
            HasMoved(false),
            ActionCompleted(false),
        ));

        let mut schedule = Schedule::default();
        schedule.add_systems(move_unit_system);

        // Try to move to (1, 0) for merge
        world.write_message(MoveUnitCommand {
            unit_entity: subject,
            target_x: 1,
            target_y: 0,
        });

        schedule.run(&mut world);

        let pos = world.get::<GridPosition>(subject).unwrap();
        assert_eq!(
            pos.x, 1,
            "Should be able to move onto allied unit for merging"
        );
        assert_eq!(pos.y, 0);
    }

    #[test]
    fn test_zoc_stoppage_with_ally() {
        let mut world = World::new();
        world.insert_resource(MatchState {
            current_phase: Phase::Main,
            ..Default::default()
        });
        world.insert_resource(Players(vec![
            Player::new(1, "P1".to_string()),
            Player::new(2, "P2".to_string()),
        ]));
        let map = Map::new(5, 5, Terrain::Plains, GridTopology::Square);
        world.insert_resource(map);
        world.insert_resource(crate::resources::master_data::MasterDataRegistry::load().unwrap());
        world.insert_resource(Messages::<MoveUnitCommand>::default());
        world.insert_resource(Messages::<UnitMovedEvent>::default());
        world.insert_resource(Messages::<LoadUnitCommand>::default());
        world.insert_resource(Messages::<UnitLoadedEvent>::default());
        world.insert_resource(Messages::<MergeUnitCommand>::default());

        let inf_stats = create_infantry_stats();

        // Subject unit
        let subject = world
            .spawn((
                GridPosition { x: 0, y: 0 },
                Faction(PlayerId(1)),
                Fuel {
                    current: 99,
                    max: 99,
                },
                inf_stats.clone(),
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id();

        // Enemy at (1, 1). This makes (1, 0) a ZOC tile.
        world.spawn((
            GridPosition { x: 1, y: 1 },
            Faction(PlayerId(2)),
            inf_stats.clone(),
            Fuel {
                current: 10,
                max: 10,
            },
            HasMoved(false),
            ActionCompleted(false),
        ));

        // Allied unit at (1, 0)
        world.spawn((
            GridPosition { x: 1, y: 0 },
            Faction(PlayerId(1)),
            inf_stats.clone(),
            Fuel {
                current: 10,
                max: 10,
            },
            HasMoved(false),
            ActionCompleted(false),
        ));

        // Try to move to (2, 0) through (1, 0)
        world.write_message(MoveUnitCommand {
            unit_entity: subject,
            target_x: 2,
            target_y: 0,
        });

        let mut schedule = Schedule::default();
        schedule.add_systems(move_unit_system);
        schedule.run(&mut world);

        let pos = world.get::<GridPosition>(subject).unwrap();
        assert_eq!(
            pos.x, 0,
            "Should be stopped by ZOC and unable to stop on ally at (1,0)"
        );
    }

    #[test]
    fn test_load_into_produced_transport_bug_reproduction() {
        let mut world = World::new();
        world.insert_resource(MatchState {
            current_phase: Phase::Main,
            ..Default::default()
        });
        world.insert_resource(Players(vec![Player {
            id: PlayerId(1),
            name: "P1".to_string(),
            funds: 10000,
        }]));
        let mut map = Map::new(5, 5, Terrain::Plains, GridTopology::Square);
        map.set_terrain(0, 0, Terrain::Capital).unwrap();
        map.set_terrain(1, 1, Terrain::Airport).unwrap();
        world.insert_resource(map);
        world.insert_resource(crate::resources::master_data::MasterDataRegistry::load().unwrap());

        // Spawn properties for production
        world.spawn((
            GridPosition { x: 0, y: 0 },
            Property::new(Terrain::Capital, Some(PlayerId(1)), 200),
        ));
        world.spawn((
            GridPosition { x: 1, y: 1 },
            Property::new(Terrain::Airport, Some(PlayerId(1)), 200),
        ));

        // Registry for production
        let mut registry = UnitRegistry(crate::collections::HashMap::default());
        registry
            .0
            .insert(UnitType::Infantry, create_infantry_stats());
        registry
            .0
            .insert(UnitType::TransportHelicopter, create_transport_heli_stats());
        world.insert_resource(registry);

        world.insert_resource(Messages::<ProduceUnitCommand>::default());
        world.insert_resource(Messages::<UnitProducedEvent>::default());
        world.insert_resource(Messages::<MoveUnitCommand>::default());
        world.insert_resource(Messages::<UnitMovedEvent>::default());
        world.insert_resource(Messages::<LoadUnitCommand>::default());
        world.insert_resource(Messages::<UnitLoadedEvent>::default());
        world.insert_resource(Messages::<MergeUnitCommand>::default());

        // 1. Produce a transport heli at (1, 1)
        world.write_message(ProduceUnitCommand {
            player_id: PlayerId(1),
            target_x: 1,
            target_y: 1,
            unit_type: UnitType::TransportHelicopter,
        });

        let mut schedule = Schedule::default();
        schedule.add_systems(crate::systems::production::produce_unit_system);
        schedule.run(&mut world);

        // Verify it was produced and HAS CargoCapacity (the fix)
        let mut transport_query =
            world.query_filtered::<Entity, (With<GridPosition>, With<Faction>)>();
        let transport_entity = transport_query.single(&world).unwrap();
        assert!(
            world.get::<CargoCapacity>(transport_entity).is_some(),
            "CargoCapacity should be present on produced transport"
        );

        // 2. Spawn an infantry at (2, 1)
        let infantry_entity = world
            .spawn((
                GridPosition { x: 2, y: 1 },
                Faction(PlayerId(1)),
                Fuel {
                    current: 99,
                    max: 99,
                },
                create_infantry_stats(),
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id();

        // 3. Try to move infantry into transport at (1, 1)
        world.get_mut::<HasMoved>(transport_entity).unwrap().0 = false;
        world
            .get_mut::<ActionCompleted>(transport_entity)
            .unwrap()
            .0 = false;

        world.write_message(MoveUnitCommand {
            unit_entity: infantry_entity,
            target_x: 1,
            target_y: 1,
        });

        let mut move_schedule = Schedule::default();
        move_schedule.add_systems(move_unit_system);
        move_schedule.run(&mut world);

        // Verify movement SUCCEEDED
        let infantry_pos = world.get::<GridPosition>(infantry_entity).unwrap();
        assert_eq!(infantry_pos.x, 1, "Movement should succeed after fix");
        assert_eq!(infantry_pos.y, 1);

        world.write_message(LoadUnitCommand {
            transport_entity,
            unit_entity: infantry_entity,
        });

        let mut load_schedule = Schedule::default();
        load_schedule.add_systems(crate::systems::transport::load_unit_system);
        load_schedule.run(&mut world);

        // Verify loaded
        let heli_cargo = world.get::<CargoCapacity>(transport_entity).unwrap();
        assert_eq!(heli_cargo.loaded.len(), 1);
        assert_eq!(heli_cargo.loaded[0], infantry_entity);
    }

    #[test]
    fn test_undo_move() {
        let mut world = World::new();
        // マップ、コマンド、イベントのセットアップ
        world.insert_resource(MatchState {
            current_phase: Phase::Main,
            ..Default::default()
        });
        world.insert_resource(Players(vec![Player {
            id: PlayerId(1),
            name: "P1".to_string(),
            funds: 1000,
        }]));
        let map = Map::new(10, 10, Terrain::Plains, GridTopology::Square);
        world.insert_resource(map);
        world.insert_resource(Messages::<MoveUnitCommand>::default());
        world.insert_resource(Messages::<UndoMoveCommand>::default());
        world.insert_resource(Messages::<UnitMovedEvent>::default());
        world.insert_resource(Messages::<LoadUnitCommand>::default());
        world.insert_resource(Messages::<UnitLoadedEvent>::default());
        world.insert_resource(Messages::<MergeUnitCommand>::default());
        world.insert_resource(crate::resources::master_data::MasterDataRegistry::load().unwrap());

        // ユニットのスポーン (位置: 1,1  燃料: 50)
        let unit_entity = world
            .spawn((
                GridPosition { x: 1, y: 1 },
                Faction(PlayerId(1)),
                Fuel {
                    current: 50,
                    max: 99,
                },
                UnitStats {
                    movement_type: MovementType::Infantry,
                    max_movement: 3,
                    ..UnitStats::mock()
                },
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id();

        let mut schedule = Schedule::default();
        schedule.add_systems((move_unit_system, undo_move_system));

        // 1. 移動を実行 (1,1 -> 1,2)
        world.write_message(MoveUnitCommand {
            unit_entity,
            target_x: 1,
            target_y: 2,
        });
        schedule.run(&mut world);

        // 移動後の状態確認
        let pos = world.get::<GridPosition>(unit_entity).unwrap();
        assert_eq!(pos.x, 1);
        assert_eq!(pos.y, 2);
        let fuel = world.get::<Fuel>(unit_entity).unwrap();
        assert!(fuel.current < 50); // 燃料が減っている
        assert!(world.get::<HasMoved>(unit_entity).unwrap().0); // 移動済みフラグ
        assert!(world.contains_resource::<PendingMove>()); // 履歴が記録されている

        // 2. 移動を取り消し
        world.write_message(UndoMoveCommand);
        schedule.run(&mut world);

        // 取り消し後の状態確認 (元の位置 1,1  燃料 50 に戻っている)
        let pos = world.get::<GridPosition>(unit_entity).unwrap();
        assert_eq!(pos.x, 1);
        assert_eq!(pos.y, 1);
        let fuel = world.get::<Fuel>(unit_entity).unwrap();
        assert_eq!(fuel.current, 50);
        assert!(!world.get::<HasMoved>(unit_entity).unwrap().0); // 移動済みフラグ解除
        assert!(!world.contains_resource::<PendingMove>()); // 履歴が削除されている
    }

    #[test]
    fn test_transport_reachability_highlight() {
        let map = Map::new(5, 5, Terrain::Plains, GridTopology::Square);
        let master_data = crate::resources::master_data::MasterDataRegistry::load().unwrap();

        // (1, 0) に輸送ユニットを配置
        let mut unit_positions = HashMap::default();
        let inf_type = UnitType::Infantry;
        let transport_type = UnitType::TransportHelicopter;

        unit_positions.insert(
            (1, 0),
            OccupantInfo {
                player_id: PlayerId(1),
                is_transport: true,
                unit_type: transport_type,
                loadable_types: vec![inf_type],
                free_slots: 1,
            },
        );

        let reachable = calculate_reachable_tiles(
            &map,
            &unit_positions,
            (0, 0),
            MovementType::Infantry,
            3,
            99,
            PlayerId(1),
            inf_type,
            &master_data,
        );

        assert!(
            reachable.contains(&(1, 0)),
            "輸送ユニットがいるマスは、搭載可能な場合ハイライト（移動可能）されるべきです"
        );
    }

    #[test]
    fn reachable_tile_costs_preserve_minimum_movement_cost() {
        let map = Map::new(3, 3, Terrain::Plains, GridTopology::Square);
        let master_data = crate::resources::master_data::MasterDataRegistry::load().unwrap();

        let costs = calculate_reachable_tile_costs(
            &map,
            &HashMap::default(),
            (1, 1),
            MovementType::Infantry,
            2,
            99,
            PlayerId(1),
            UnitType::Infantry,
            &master_data,
        );

        // 出発地点と平地に一歩進む候補のコストを、AIの候補フィールドへ渡せる。
        assert_eq!(costs.get(&(1, 1)), Some(&0));
        assert_eq!(costs.get(&(1, 0)), Some(&1));
    }
}
