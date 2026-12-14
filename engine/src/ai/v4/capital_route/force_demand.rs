//! 陸続きルートの兵力需要と突破実績。

use crate::ai::v4::capital_route::model::{
    RouteBreakthroughKey, RouteBreakthroughRegistry, RouteForceDemand,
};
use crate::ai::v4::capital_route::node_operation::capital_route_dag_all_properties;
use crate::ai::v4::capital_route::topology::{
    armored_entry_bridge_gates, armored_step_distances, capital_route_topology_for,
    movement_step_distances, same_land_armored_route_gates, same_land_route_fronts,
    terrain_component_membership,
};
use crate::ai::v4::{
    CampaignPlanningObjective, Entity, Faction, GridPosition, HashMap, HashSet, Health, Map,
    MasterDataRegistry, MovementType, OperationKind, PlayerId, Property, Terrain, UnitRegistry,
    UnitSnapshot, UnitStats, UnitType, World, assignment, get_valid_movement_cost,
    property_control,
};

/// 地形・経済・現有戦力から、首都攻略の各進軍軸の需要を一括で作る。
///
/// 計算量は盤面走査と `route数 × unit数` だけで、route数は分岐数に抑えられる。
/// したがって、増援候補を一体ずつ仮配属して価値を再計算する方式にはならない。
pub(crate) fn same_land_route_force_demands(
    world: &World,
    player_id: PlayerId,
    island_id: crate::ai::islands::IslandId,
) -> Vec<RouteForceDemand> {
    let fronts = same_land_route_fronts(world, player_id, island_id);
    if fronts.len() < 2 {
        return vec![
            RouteForceDemand {
                opportunity_value: 0,
                force_deficit_value: 0,
                demand_value: 0,
            };
            fronts.len()
        ];
    }
    let Some(map) = world.get_resource::<Map>() else {
        return Vec::new();
    };
    let Some(master_data) = world.get_resource::<MasterDataRegistry>() else {
        return Vec::new();
    };
    let Some(unit_registry) = world.get_resource::<UnitRegistry>() else {
        return Vec::new();
    };
    let island_map = world
        .get_resource::<crate::ai::islands::IslandMap>()
        .cloned()
        .unwrap_or_else(|| crate::ai::islands::IslandMap::analyze(map));
    let own_capital = world.iter_entities().find_map(|entity| {
        let position = entity.get::<GridPosition>()?;
        let property = entity.get::<Property>()?;
        (property.terrain == Terrain::Capital
            && property.owner_id == Some(player_id)
            && island_map
                .get_island_at(position)
                .is_some_and(|island| island.id == island_id))
        .then_some(*position)
    });
    let enemy_capital = world.iter_entities().find_map(|entity| {
        let position = entity.get::<GridPosition>()?;
        let property = entity.get::<Property>()?;
        (property.terrain == Terrain::Capital
            && property.owner_id.is_some_and(|owner| owner != player_id)
            && island_map
                .get_island_at(position)
                .is_some_and(|island| island.id == island_id))
        .then_some(*position)
    });
    let (Some(own_capital), Some(enemy_capital)) = (own_capital, enemy_capital) else {
        return Vec::new();
    };
    let from_home = armored_step_distances(map, master_data, own_capital);
    let from_capital = armored_step_distances(map, master_data, enemy_capital);
    let capital_steps = fronts
        .iter()
        .map(|front| from_capital.get(front).copied().unwrap_or(u32::MAX / 4))
        .collect::<Vec<_>>();
    // 首都までの最長軸を戦役の残り時間幅とみなす。早く取れる施設ほど、その後の
    // 手番で収益・生産を活かせるため、地形到達性を機会価値へ自然に反映できる。
    let campaign_horizon = capital_steps
        .iter()
        .copied()
        .filter(|distance| *distance < u32::MAX / 4)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    let nearest_front = |position: GridPosition| {
        fronts
            .iter()
            .enumerate()
            .min_by_key(|(index, front)| {
                (
                    map.distance(position.x, position.y, front.x, front.y),
                    *index,
                )
            })
            .map_or(0, |(index, _)| index)
    };
    let mut opportunity_values = vec![0_u64; fronts.len()];
    let mut defended_asset_values = vec![0_u64; fronts.len()];
    let mut friendly_values = vec![0_u64; fronts.len()];
    let mut enemy_values = vec![0_u64; fronts.len()];
    let mut capital_threat_values = vec![0_u64; fronts.len()];

    let topology = capital_route_topology_for(world, player_id, island_id);
    for entity in world.iter_entities() {
        let (Some(position), Some(property)) =
            (entity.get::<GridPosition>(), entity.get::<Property>())
        else {
            continue;
        };
        if property.terrain == Terrain::Capital
            || island_map
                .get_island_at(position)
                .is_none_or(|island| island.id != island_id)
        {
            continue;
        }
        let route = topology
            .and_then(|t| t.property_routes.get(position))
            .map(|r| r.0)
            .filter(|r| *r < fronts.len())
            .unwrap_or_else(|| nearest_front(*position));
        let arrival = from_home.get(position).copied().unwrap_or(u32::MAX / 4);
        if arrival >= u32::MAX / 4 {
            continue;
        }
        let income = master_data.landscape_income(property.terrain.as_str()) as u64;
        // 施設は占領後、毎手番に地上戦力を供給しうる。実際に生産可能な地上unitの
        // 最安コストを用いることで、地形名ごとの固定ボーナスを置かない。
        let production_value = unit_registry
            .0
            .iter()
            .filter(|(unit_type, stats)| {
                !matches!(stats.movement_type, MovementType::Air | MovementType::Ship)
                    && master_data.can_produce_unit(property.terrain.as_str(), **unit_type)
            })
            .map(|(_, stats)| stats.cost as u64)
            .min()
            .unwrap_or(0);
        let remaining_turns = campaign_horizon.saturating_sub(arrival).saturating_add(1) as u64;
        let property_value = income
            .saturating_add(production_value)
            .saturating_mul(remaining_turns);

        if property.owner_id == Some(player_id) {
            // 自軍所有物件の防衛資産価値: その進軍路が守るべき前線・回廊の自陣物件（都市・工場等）。
            // 自首都直近（arrival <= 2）の本拠地施設は特定の進軍路に偏らせないため除外する。
            if arrival > 2 {
                defended_asset_values[route] =
                    defended_asset_values[route].saturating_add(property_value);
            }
        } else {
            // 未所有・敵物件の攻略機会価値
            opportunity_values[route] = opportunity_values[route].saturating_add(property_value);
        }
    }

    for entity in world.iter_entities() {
        let (Some(faction), Some(position), Some(stats)) = (
            entity.get::<Faction>(),
            entity.get::<GridPosition>(),
            entity.get::<UnitStats>(),
        ) else {
            continue;
        };
        if matches!(stats.movement_type, MovementType::Air | MovementType::Ship)
            || island_map
                .get_island_at(position)
                .is_none_or(|island| island.id != island_id)
        {
            continue;
        }
        let route = nearest_front(*position);
        let health = entity.get::<Health>().map_or(100, |health| health.current);
        let max_health = entity
            .get::<Health>()
            .map_or(100, |health| health.max.max(1));
        let current_value = (stats.cost as u64)
            .saturating_mul(health as u64)
            .saturating_div(max_health as u64);
        if faction.0 == player_id {
            friendly_values[route] = friendly_values[route].saturating_add(current_value);
        } else {
            enemy_values[route] = enemy_values[route].saturating_add(current_value);
            // 自首都への距離に応じた首都防衛需要（Capital Threat）
            let dist_to_capital = from_home.get(position).copied().unwrap_or(u32::MAX / 4);
            if dist_to_capital < campaign_horizon {
                let urgency = campaign_horizon
                    .saturating_sub(dist_to_capital)
                    .saturating_add(1) as u64;
                capital_threat_values[route] = capital_threat_values[route]
                    .saturating_add(current_value.saturating_mul(urgency));
            }
        }
    }
    opportunity_values
        .into_iter()
        .enumerate()
        .map(|(route, opportunity_value)| {
            let defended_value = defended_asset_values[route];
            let force_deficit_value = enemy_values[route].saturating_sub(friendly_values[route]);
            let capital_threat = capital_threat_values[route];
            RouteForceDemand {
                opportunity_value,
                force_deficit_value,
                demand_value: opportunity_value
                    .saturating_add(defended_value)
                    .saturating_add(force_deficit_value)
                    .saturating_add(capital_threat),
            }
        })
        .collect()
}

/// 各routeの占領vanguardが橋頭堡へ到達する予定と、新規tankの到達予定を比較する。
///
/// まだvanguardが遠い段階でtankを先買いすると、初期資金を占領・収入へ回せない。
/// 逆にvanguardが先着する見込みなら、橋手前で待たせないようtankを構造要求にする。
/// unitごとの反実仮想は行わず、移動種別ごとにgateから盤面を一度走査するだけである。
#[cfg(test)]
pub(in crate::ai::v4) fn same_land_route_entry_ready(
    world: &World,
    player_id: PlayerId,
    island_id: crate::ai::islands::IslandId,
    gates: &[GridPosition],
) -> Vec<bool> {
    let Some(map) = world.get_resource::<Map>() else {
        return vec![false; gates.len()];
    };
    let Some(master_data) = world.get_resource::<MasterDataRegistry>() else {
        return vec![false; gates.len()];
    };
    let Some(unit_registry) = world.get_resource::<UnitRegistry>() else {
        return vec![false; gates.len()];
    };
    let Some(tank_stats) = unit_registry.0.get(&UnitType::Tank) else {
        return vec![false; gates.len()];
    };
    let island_map = world
        .get_resource::<crate::ai::islands::IslandMap>()
        .cloned()
        .unwrap_or_else(|| crate::ai::islands::IslandMap::analyze(map));
    let mut armor_arrival = vec![u32::MAX; gates.len()];
    // 工場ごとに探索を繰り返さず、Gate 起点の Tank 到達表を route 数ぶんだけ作る。
    let tank_paths: Vec<_> = gates
        .iter()
        .map(|gate| armored_step_distances(map, master_data, *gate))
        .collect();
    for entity in world.iter_entities() {
        let (Some(position), Some(property)) =
            (entity.get::<GridPosition>(), entity.get::<Property>())
        else {
            continue;
        };
        if property.owner_id != Some(player_id)
            || !master_data.can_produce_unit(property.terrain.as_str(), UnitType::Tank)
            || island_map
                .get_island_at(position)
                .is_none_or(|island| island.id != island_id)
        {
            continue;
        }
        for (route, distances) in tank_paths.iter().enumerate() {
            let turns = distances
                .get(position)
                .map(|steps| {
                    steps.saturating_add(tank_stats.max_movement.max(1) - 1)
                        / tank_stats.max_movement.max(1)
                })
                // 距離1は次手番の移動で到着する。生産待機と最初の移動を二重計上しない。
                .map(|turns| property_control::produced_action_offset(0, turns));
            armor_arrival[route] = armor_arrival[route].min(turns.unwrap_or(u32::MAX));
        }
    }

    let mut vanguard_arrival = vec![u32::MAX; gates.len()];
    let mut paths_by_movement: Vec<(MovementType, Vec<HashMap<GridPosition, u32>>)> = Vec::new();
    for entity in world.iter_entities() {
        let (Some(faction), Some(position), Some(stats)) = (
            entity.get::<Faction>(),
            entity.get::<GridPosition>(),
            entity.get::<UnitStats>(),
        ) else {
            continue;
        };
        if faction.0 != player_id
            || !stats.can_capture
            || matches!(stats.movement_type, MovementType::Air | MovementType::Ship)
            || island_map
                .get_island_at(position)
                .is_none_or(|island| island.id != island_id)
        {
            continue;
        }
        let movement = stats.movement_type;
        let paths_index = if let Some(index) = paths_by_movement
            .iter()
            .position(|(cached_movement, _)| *cached_movement == movement)
        {
            index
        } else {
            paths_by_movement.push((
                movement,
                gates
                    .iter()
                    .map(|gate| movement_step_distances(map, master_data, *gate, movement))
                    .collect(),
            ));
            paths_by_movement.len().saturating_sub(1)
        };
        // 一体の占領要員を全 route の先遣として二重計上しない。最も早く着く
        // Gate だけへ帰属させることで、編成の実際の進行方向を phase 判定へ反映する。
        let arrival = paths_by_movement[paths_index]
            .1
            .iter()
            .enumerate()
            .filter_map(|(route, distances)| {
                distances.get(position).map(|steps| {
                    (
                        steps.saturating_add(stats.max_movement.max(1) - 1)
                            / stats.max_movement.max(1),
                        route,
                    )
                })
            })
            .min_by_key(|(turns, route)| (*turns, *route));
        if let Some((turns, route)) = arrival {
            vanguard_arrival[route] = vanguard_arrival[route].min(turns);
        }
    }

    vanguard_arrival
        .into_iter()
        .zip(armor_arrival)
        .map(|(vanguard, armor)| vanguard < u32::MAX && vanguard <= armor)
        .collect()
}

/// 未突破の橋を越える装甲戦力について、盤面から導く不足数を返す。
///
/// これは「各routeへ常に一体」の規則ではない。橋でのみ装甲移動が分断され、かつ
/// その向こうに需要があり、占領vanguard と新造Tankの到達予定が交差し、当該routeへ
/// 既存の装甲戦力が観測できない場合だけ不足とする。
/// 橋頭堡を確保したrouteは直ちに対象外になるため、固定した二正面編成にはならない。
#[cfg(test)]
pub(crate) fn same_land_armored_entry_shortfall(
    world: &World,
    player_id: PlayerId,
    island_id: crate::ai::islands::IslandId,
) -> u32 {
    let gates = same_land_armored_route_gates(world, player_id, island_id);
    if gates.len() < 2 {
        return 0;
    }
    let pending_bridgeheads = same_land_pending_bridgeheads(world, player_id, island_id);
    let demands = same_land_route_force_demands(world, player_id, island_id);
    let entry_ready = same_land_route_entry_ready(world, player_id, island_id, &gates);
    let Some(map) = world.get_resource::<Map>() else {
        return 0;
    };
    let Some(island_map) = world.get_resource::<crate::ai::islands::IslandMap>() else {
        return 0;
    };
    let mut armored_by_route = vec![0_u32; gates.len()];
    for entity in world.iter_entities() {
        let (Some(faction), Some(position), Some(stats)) = (
            entity.get::<Faction>(),
            entity.get::<GridPosition>(),
            entity.get::<UnitStats>(),
        ) else {
            continue;
        };
        if faction.0 != player_id
            || stats.movement_type != MovementType::Tank
            || island_map
                .get_island_at(position)
                .is_none_or(|island| island.id != island_id)
        {
            continue;
        }
        let route = gates
            .iter()
            .enumerate()
            .min_by_key(|(route, gate)| {
                (map.distance(position.x, position.y, gate.x, gate.y), *route)
            })
            .map_or(0, |(route, _)| route);
        armored_by_route[route] = armored_by_route[route].saturating_add(1);
    }
    pending_bridgeheads
        .iter()
        .enumerate()
        .filter(|(route, pending)| {
            pending.is_some()
                && demands
                    .get(*route)
                    .is_some_and(|demand| demand.demand_value > 0)
                && entry_ready.get(*route).copied().unwrap_or(false)
                && armored_by_route.get(*route).copied().unwrap_or(0) == 0
        })
        .count()
        .try_into()
        .unwrap_or(u32::MAX)
}

/// 戦役全体の需要ベクトルを、有限の戦力枠へ最大剰余方式で一括配分する。
///
/// 各unitの反実仮想評価は行わず、route数分の除算だけで済む。需要がゼロの軸へ
/// 最低1枠を強制しないため、兵力比率は盤面の状態からだけ決まる。
pub(crate) fn apportion_route_force_slots(
    slot_count: usize,
    demands: &[RouteForceDemand],
) -> Vec<usize> {
    let total_demand = demands
        .iter()
        .map(|demand| demand.demand_value)
        .sum::<u64>();
    let mut slots = vec![0_usize; demands.len()];
    if slot_count == 0 || total_demand == 0 {
        return slots;
    }
    let mut remainders = Vec::with_capacity(demands.len());
    let mut allocated = 0_usize;
    for (route, demand) in demands.iter().enumerate() {
        let numerator = (slot_count as u64).saturating_mul(demand.demand_value);
        let base = numerator / total_demand;
        slots[route] = usize::try_from(base).unwrap_or(slot_count);
        allocated = allocated.saturating_add(slots[route]);
        remainders.push((numerator % total_demand, route));
    }
    remainders.sort_unstable_by_key(|(remainder, route)| (std::cmp::Reverse(*remainder), *route));
    for (_, route) in remainders
        .into_iter()
        .take(slot_count.saturating_sub(allocated))
    {
        slots[route] = slots[route].saturating_add(1);
    }
    slots
}

/// 各橋について、橋を通過した直後に立てる敵側の非橋マスを返す。
/// Gate到着は突破ではないため、ここへ到達して初めて「渡河済み」と判断できる。
/// 各橋について、まだ味方地上部隊が橋向こうの地形連結成分へ入っていない時だけ
/// 突破地点を返す。橋への到着、または橋手前の施設の占領では完了にしない。
pub(crate) fn same_land_pending_bridgeheads(
    world: &World,
    player_id: PlayerId,
    island_id: crate::ai::islands::IslandId,
) -> Vec<Option<GridPosition>> {
    let Some(map) = world.get_resource::<Map>() else {
        return Vec::new();
    };
    let Some(master_data) = world.get_resource::<MasterDataRegistry>() else {
        return Vec::new();
    };
    let island_map = world
        .get_resource::<crate::ai::islands::IslandMap>()
        .cloned()
        .unwrap_or_else(|| crate::ai::islands::IslandMap::analyze(map));
    let mut own_capitals = Vec::new();
    let mut enemy_capitals = Vec::new();
    for entity in world.iter_entities() {
        let (Some(position), Some(property)) =
            (entity.get::<GridPosition>(), entity.get::<Property>())
        else {
            continue;
        };
        if property.terrain != Terrain::Capital
            || island_map
                .get_island_at(position)
                .is_none_or(|island| island.id != island_id)
        {
            continue;
        }
        if property.owner_id == Some(player_id) {
            own_capitals.push(*position);
        } else if property.owner_id.is_some() {
            enemy_capitals.push(*position);
        }
    }
    own_capitals.sort_unstable_by_key(|position| (position.y, position.x));
    enemy_capitals.sort_unstable_by_key(|position| (position.y, position.x));
    let (Some(home), Some(enemy_capital)) = (own_capitals.first(), enemy_capitals.first()) else {
        return Vec::new();
    };
    let gates = armored_entry_bridge_gates(map, master_data, *home, *enemy_capital);
    if gates.len() < 2 {
        return Vec::new();
    }

    let maneuver_cells = (0..map.height)
        .flat_map(|y| (0..map.width).map(move |x| GridPosition { x, y }))
        .filter(|position| {
            map.get_terrain(position.x, position.y)
                .is_some_and(|terrain| {
                    terrain != Terrain::Bridge
                        && super::topology::is_armored_corridor_terrain(master_data, terrain)
                })
        })
        .collect::<HashSet<_>>();
    let membership = terrain_component_membership(map, &maneuver_cells);
    let Some(source_component) = membership.get(home).copied() else {
        return Vec::new();
    };
    let from_home = armored_step_distances(map, master_data, *home);
    let from_enemy = armored_step_distances(map, master_data, *enemy_capital);

    gates
        .into_iter()
        .map(|gate| {
            let gate_distance = from_home.get(&gate).copied()?;
            let bridgehead = map
                .get_adjacent(gate.x, gate.y)
                .into_iter()
                .map(|(x, y)| GridPosition { x, y })
                .filter(|position| map.get_terrain(position.x, position.y) != Some(Terrain::Bridge))
                .filter_map(|position| {
                    let component = membership.get(&position).copied()?;
                    (component != source_component
                        && from_home
                            .get(&position)
                            .is_some_and(|distance| *distance > gate_distance))
                    .then_some(position)
                })
                .min_by_key(|position| {
                    (
                        from_enemy.get(position).copied().unwrap_or(u32::MAX),
                        position.y,
                        position.x,
                    )
                })?;
            let crossed_this_turn = world.iter_entities().any(|entity| {
                let (Some(faction), Some(position), Some(stats)) = (
                    entity.get::<Faction>(),
                    entity.get::<GridPosition>(),
                    entity.get::<UnitStats>(),
                ) else {
                    return false;
                };
                faction.0 == player_id
                    && !matches!(stats.movement_type, MovementType::Air | MovementType::Ship)
                    && *position == bridgehead
            });
            let crossed_previously = world
                .get_resource::<RouteBreakthroughRegistry>()
                .and_then(|registry| registry.crossed.get(&player_id))
                .is_some_and(|crossed| crossed.contains(&RouteBreakthroughKey { island_id, gate }));
            (!(crossed_this_turn || crossed_previously)).then_some(bridgehead)
        })
        .collect()
}

/// 手番開始時に橋頭堡上の地上部隊を観測し、通過MilestoneをGate単位で確定する。
/// 突破後に部隊が前進しても再び橋手前へ引き戻さないための永続観測である。
pub(crate) fn observe_same_land_route_bridgeheads(
    world: &mut World,
    player_id: PlayerId,
    assignments: &[crate::ai::island_campaign::IslandCampaignAssignment],
) {
    let islands = assignments
        .iter()
        .filter(|assignment| {
            assignment.decision != crate::ai::island_campaign::IslandCampaignDecision::Defend
        })
        .map(|assignment| assignment.island_id)
        .collect::<HashSet<_>>();
    let mut observed = HashSet::default();
    for island_id in islands {
        let gates = same_land_armored_route_gates(world, player_id, island_id);
        let bridgeheads = same_land_route_breakthrough_positions(world, player_id, island_id);
        for (gate, bridgehead) in gates.into_iter().zip(bridgeheads) {
            let occupied = world.iter_entities().any(|entity| {
                let (Some(faction), Some(position), Some(stats)) = (
                    entity.get::<Faction>(),
                    entity.get::<GridPosition>(),
                    entity.get::<UnitStats>(),
                ) else {
                    return false;
                };
                faction.0 == player_id
                    && !matches!(stats.movement_type, MovementType::Air | MovementType::Ship)
                    && *position == bridgehead
            });
            if occupied {
                observed.insert(RouteBreakthroughKey { island_id, gate });
            }
        }
    }
    if observed.is_empty() {
        return;
    }
    if let Some(mut registry) = world.get_resource_mut::<RouteBreakthroughRegistry>() {
        registry
            .crossed
            .entry(player_id)
            .or_default()
            .extend(observed);
    } else {
        world.insert_resource(RouteBreakthroughRegistry {
            crossed: HashMap::from_iter([(player_id, observed)]),
        });
    }
}

pub(crate) fn same_land_route_breakthrough_positions(
    world: &World,
    player_id: PlayerId,
    island_id: crate::ai::islands::IslandId,
) -> Vec<GridPosition> {
    let Some(map) = world.get_resource::<Map>() else {
        return Vec::new();
    };
    let Some(master_data) = world.get_resource::<MasterDataRegistry>() else {
        return Vec::new();
    };
    let island_map = world
        .get_resource::<crate::ai::islands::IslandMap>()
        .cloned()
        .unwrap_or_else(|| crate::ai::islands::IslandMap::analyze(map));
    let mut own_capitals = Vec::new();
    let mut enemy_capitals = Vec::new();
    for entity in world.iter_entities() {
        let (Some(position), Some(property)) =
            (entity.get::<GridPosition>(), entity.get::<Property>())
        else {
            continue;
        };
        if property.terrain != Terrain::Capital
            || island_map
                .get_island_at(position)
                .is_none_or(|island| island.id != island_id)
        {
            continue;
        }
        if property.owner_id == Some(player_id) {
            own_capitals.push(*position);
        } else if property.owner_id.is_some() {
            enemy_capitals.push(*position);
        }
    }
    own_capitals.sort_unstable_by_key(|position| (position.y, position.x));
    enemy_capitals.sort_unstable_by_key(|position| (position.y, position.x));
    let (Some(home), Some(enemy_capital)) = (own_capitals.first(), enemy_capitals.first()) else {
        return Vec::new();
    };
    let gates = armored_entry_bridge_gates(map, master_data, *home, *enemy_capital);
    if gates.len() < 2 {
        return Vec::new();
    }
    let from_home = armored_step_distances(map, master_data, *home);
    let from_enemy = armored_step_distances(map, master_data, *enemy_capital);
    gates
        .into_iter()
        .filter_map(|gate| {
            let gate_distance = from_home.get(&gate).copied()?;
            map.get_adjacent(gate.x, gate.y)
                .into_iter()
                .map(|(x, y)| GridPosition { x, y })
                .filter(|position| map.get_terrain(position.x, position.y) != Some(Terrain::Bridge))
                .filter(|position| {
                    from_home
                        .get(position)
                        .is_some_and(|distance| *distance > gate_distance)
                })
                .min_by_key(|position| {
                    (
                        from_enemy.get(position).copied().unwrap_or(u32::MAX),
                        position.y,
                        position.x,
                    )
                })
        })
        .collect()
}

/// 同一陸塊で分かれた各進軍軸について、現在位置から次に占領すべき施設を選ぶ。
/// 山回廊も橋Gateと同じCampaign軸として扱い、全軸へ最低一件を残したうえで
/// 主攻軸へ余剰の占領兵を寄せる。施設を得た次の手番には次の施設へ進むため、
/// 局地Milestoneは成功時に自然消滅して更新される。
pub(crate) fn refine_same_land_route_milestones(
    world: &World,
    player_id: PlayerId,
    portfolio: &mut crate::ai::island_campaign::IslandCampaignPortfolio,
) {
    let Some(map) = world.get_resource::<Map>() else {
        return;
    };
    let Some(master_data) = world.get_resource::<MasterDataRegistry>() else {
        return;
    };
    let island_map = world
        .get_resource::<crate::ai::islands::IslandMap>()
        .cloned()
        .unwrap_or_else(|| crate::ai::islands::IslandMap::analyze(map));
    let own_capital = world.iter_entities().find_map(|entity| {
        let position = entity.get::<GridPosition>()?;
        let property = entity.get::<Property>()?;
        (property.terrain == Terrain::Capital && property.owner_id == Some(player_id))
            .then_some(*position)
    });
    let Some(own_capital) = own_capital else {
        return;
    };

    for assignment in portfolio.active_offensives.iter_mut().filter(|assignment| {
        assignment.decision != crate::ai::island_campaign::IslandCampaignDecision::Defend
    }) {
        let route_fronts = same_land_route_fronts(world, player_id, assignment.island_id);
        if route_fronts.len() < 2 {
            continue;
        }
        let route_demands = same_land_route_force_demands(world, player_id, assignment.island_id);
        let from_home = armored_step_distances(map, master_data, own_capital);
        let mut route_properties =
            capital_route_dag_all_properties(world, player_id, assignment.island_id)
                .unwrap_or_else(|| {
                    // Resource未初期化の単体テストなどでは、従来の地形解析へフォールバックする。
                    let nearest_front = |position: GridPosition| {
                        route_fronts
                            .iter()
                            .enumerate()
                            .min_by_key(|(index, front)| {
                                (
                                    map.distance(position.x, position.y, front.x, front.y),
                                    *index,
                                )
                            })
                            .map_or(0, |(index, _)| index)
                    };
                    let mut properties = vec![Vec::new(); route_fronts.len()];
                    for entity in world.iter_entities() {
                        let (Some(position), Some(property)) =
                            (entity.get::<GridPosition>(), entity.get::<Property>())
                        else {
                            continue;
                        };
                        if property.owner_id == Some(player_id)
                            || island_map
                                .get_island_at(position)
                                .is_none_or(|island| island.id != assignment.island_id)
                        {
                            continue;
                        }
                        properties[nearest_front(*position)].push(*position);
                    }
                    properties
                });
        let gates = same_land_armored_route_gates(world, player_id, assignment.island_id);
        let crossed_gates = world
            .get_resource::<RouteBreakthroughRegistry>()
            .and_then(|registry| registry.crossed.get(&player_id))
            .cloned()
            .unwrap_or_default();

        let has_any_before_gate = route_properties.iter().enumerate().any(|(route, props)| {
            if let Some(gate) = gates.get(route) {
                let gate_key = RouteBreakthroughKey {
                    island_id: assignment.island_id,
                    gate: *gate,
                };
                if !crossed_gates.contains(&gate_key)
                    && let Some(gate_dist) = from_home.get(gate).copied()
                {
                    return props
                        .iter()
                        .any(|pos| from_home.get(pos).copied().unwrap_or(u32::MAX) <= gate_dist);
                }
            }
            false
        });

        // 橋Gateを未突破のルートでは、橋手前に未所有物件がある間は橋向こうの
        // 遠隔物件を先取りしない。スロット計算の前に各ルートの有効な候補物件を
        // 確定させることで、空のルートへの無駄なスロット割り当てを防ぐ。
        for (route, properties) in route_properties.iter_mut().enumerate() {
            if properties.is_empty() {
                continue;
            }
            properties.sort_unstable_by_key(|position| {
                (
                    from_home.get(position).copied().unwrap_or(u32::MAX),
                    position.y,
                    position.x,
                )
            });

            if let Some(gate) = gates.get(route) {
                let gate_key = RouteBreakthroughKey {
                    island_id: assignment.island_id,
                    gate: *gate,
                };
                if !crossed_gates.contains(&gate_key)
                    && let Some(gate_dist) = from_home.get(gate).copied()
                {
                    let has_before_gate = properties
                        .iter()
                        .any(|pos| from_home.get(pos).copied().unwrap_or(u32::MAX) <= gate_dist);
                    if has_before_gate {
                        properties.retain(|pos| {
                            from_home.get(pos).copied().unwrap_or(u32::MAX) <= gate_dist
                        });
                    } else if has_any_before_gate {
                        // 自陣側に未確保物件が残っている間は、Gate未突破のルートで
                        // Gate向こうの遠隔物件を先取りしない。
                        properties.clear();
                    }
                }
            }
        }

        let active_route_count = route_properties
            .iter()
            .filter(|properties| !properties.is_empty())
            .count();
        // Routeは戦力枠ではなく、首都戦役のロードマップである。従って有効な各routeに
        // 現在Milestoneを一つ残し、余る占領目標の先読みだけを全体需要比で並べる。
        // 兵力ゼロのrouteを作戦上閉じたり、逆に最低戦力を強制したりはしない。
        let additional_milestone_slots = usize::try_from(assignment.requirement.capture_units)
            .unwrap_or(usize::MAX)
            .saturating_sub(active_route_count);
        let effective_demands = route_properties
            .iter()
            .enumerate()
            .map(|(route, properties)| {
                if properties.is_empty() {
                    RouteForceDemand {
                        opportunity_value: 0,
                        force_deficit_value: 0,
                        demand_value: 0,
                    }
                } else {
                    route_demands
                        .get(route)
                        .cloned()
                        .unwrap_or(RouteForceDemand {
                            opportunity_value: 1,
                            force_deficit_value: 0,
                            demand_value: 1,
                        })
                }
            })
            .collect::<Vec<_>>();
        let additional_route_slots =
            apportion_route_force_slots(additional_milestone_slots, &effective_demands);
        let mut route_slots = route_properties
            .iter()
            .enumerate()
            .map(|(route, properties)| {
                usize::from(!properties.is_empty())
                    .saturating_add(additional_route_slots.get(route).copied().unwrap_or(0))
            })
            .collect::<Vec<_>>();

        // あるルートで割り当てられたスロットが物件数を超えて余った場合、物件が残っている他のルートへ回す
        let mut leftover_slots = 0_usize;
        for (route, properties) in route_properties.iter().enumerate() {
            if route_slots[route] > properties.len() {
                leftover_slots += route_slots[route] - properties.len();
                route_slots[route] = properties.len();
            }
        }
        if leftover_slots > 0 {
            for (route, properties) in route_properties.iter().enumerate() {
                if leftover_slots == 0 {
                    break;
                }
                if route_slots[route] < properties.len() {
                    let take = (properties.len() - route_slots[route]).min(leftover_slots);
                    route_slots[route] += take;
                    leftover_slots -= take;
                }
            }
        }

        let mut milestones = Vec::new();
        let mut route_milestones = Vec::new();
        for (route, properties) in route_properties.into_iter().enumerate() {
            if properties.is_empty() {
                continue;
            }

            route_milestones.push((
                route,
                properties
                    .into_iter()
                    .take(route_slots[route])
                    .collect::<Vec<_>>(),
            ));
        }
        // この順序は戦役全体の需要が高いrouteを先に観測するためのもの。座標順ではなく
        // 収益・生産基盤・戦力差を合成した需要で決めるが、各routeのMilestone自体は残す。
        route_milestones.sort_by_key(|(route, _)| {
            (
                std::cmp::Reverse(
                    route_demands
                        .get(*route)
                        .map_or(0, |demand| demand.demand_value),
                ),
                *route,
            )
        });
        for (_, targets) in route_milestones {
            milestones.extend(targets);
        }
        if let Some(target) = milestones.first().copied() {
            assignment.target_position = target;
            assignment.capture_target_positions = milestones.clone();
            let new_capture_units = u32::try_from(milestones.len()).unwrap_or(u32::MAX);
            assignment.requirement.capture_units = new_capture_units;
            assignment.purchase_shortfall.capture_units = assignment
                .purchase_shortfall
                .capture_units
                .min(new_capture_units);
        }
    }
}

pub(in crate::ai::v4) fn split_bridge_route_objectives(
    map: &Map,
    objectives: Vec<CampaignPlanningObjective>,
    gates: &[GridPosition],
    my_units: &[UnitSnapshot],
    unit_targets: &HashMap<Entity, GridPosition>,
) -> Vec<CampaignPlanningObjective> {
    if gates.len() < 2 {
        return objectives;
    }
    let unit_positions = my_units
        .iter()
        .filter_map(|unit| unit.entity.map(|entity| (entity, unit.pos)))
        .collect::<HashMap<_, _>>();
    let nearest_gate = |position: GridPosition| {
        gates
            .iter()
            .enumerate()
            .min_by_key(|(index, gate)| {
                (map.distance(position.x, position.y, gate.x, gate.y), *index)
            })
            .map_or(0, |(index, _)| index)
    };
    let mut split = Vec::new();
    for objective in objectives {
        if objective.kind != OperationKind::Capture || objective.objective_properties.len() < 2 {
            split.push(objective);
            continue;
        }
        let mut property_groups = vec![Vec::new(); gates.len()];
        for property in &objective.objective_properties {
            property_groups[nearest_gate(*property)].push(*property);
        }
        let active_groups = property_groups
            .iter()
            .enumerate()
            .filter_map(|(index, properties)| (!properties.is_empty()).then_some(index))
            .collect::<Vec<_>>();
        if active_groups.len() < 2 {
            split.push(objective);
            continue;
        }
        let total_properties = objective.objective_properties.len();
        let mut allocated_required = 0;
        for (active_order, group_index) in active_groups.iter().copied().enumerate() {
            let properties = &property_groups[group_index];
            let required_capture_survivors = if active_order + 1 == active_groups.len() {
                objective
                    .required_capture_survivors
                    .saturating_sub(allocated_required)
            } else {
                objective
                    .required_capture_survivors
                    .saturating_mul(properties.len())
                    / total_properties.max(1)
            };
            allocated_required = allocated_required.saturating_add(required_capture_survivors);
            let anchor = properties
                .iter()
                .min_by_key(|position| {
                    (
                        map.distance(
                            position.x,
                            position.y,
                            gates[group_index].x,
                            gates[group_index].y,
                        ),
                        position.y,
                        position.x,
                    )
                })
                .copied()
                .expect("空でないルート目標群");
            let protected_capture_entities = objective
                .protected_capture_entities
                .iter()
                .filter(|entity| {
                    if let Some(target) = unit_targets.get(entity) {
                        if properties.contains(target) {
                            return true;
                        }
                        return nearest_gate(*target) == group_index;
                    }
                    unit_positions
                        .get(entity)
                        .is_some_and(|position| nearest_gate(*position) == group_index)
                })
                .copied()
                .collect();
            split.push(CampaignPlanningObjective {
                island_id: objective.island_id,
                kind: objective.kind,
                anchor,
                objective_properties: properties.clone(),
                capture_eta: objective.capture_eta,
                required_capture_survivors,
                logistics_rank: objective.logistics_rank,
                forced_target_enemies: HashSet::default(),
                protected_capture_entities,
                capture_replacement_pending: objective.capture_replacement_pending,
                staging_anchor: anchor,
                execution_authorized: objective.execution_authorized,
            });
        }
    }
    split
}

/// 標準経路の同一陸塊Capture目標を、首都ルートDAGの進軍路ごとの作戦へ分ける。
///
/// 島campaignは島ごとに一つの判断しか出さないため、単一大陸では局地Capture作戦が
/// 一つだけになり、同じ陸塊の到達可能な敵が全員その一作戦へ帰属する。すると生産計画は
/// 全敵を相手に毎手番実行不能となり、配置側が進軍路ごとに配っている前線と生産が
/// 噛み合わない。進軍路ごとの前線拠点（DAGの未確保フロンティア）を各作戦の目標にし、
/// 敵も最寄りの進軍路作戦へ分かれて帰属するようにする。
///
/// `route_properties` は進軍路ごとの前線拠点（最も前進した順、末尾が最も手前）。敵首都は首都作戦が
/// 担うので含めない。進軍路に属さない元の目標物件は、最寄りの進軍路へ寄せる。
pub(in crate::ai::v4) fn split_route_front_objectives(
    map: &Map,
    objectives: Vec<CampaignPlanningObjective>,
    route_properties: &[Vec<GridPosition>],
    my_units: &[UnitSnapshot],
    unit_targets: &HashMap<Entity, GridPosition>,
) -> Vec<CampaignPlanningObjective> {
    // 複数の進軍路が同じ拠点を共有する場合は、先に現れた進軍路だけへ属させる。
    let mut claimed = HashSet::default();
    let routes = route_properties
        .iter()
        .map(|properties| {
            properties
                .iter()
                .copied()
                .filter(|property| claimed.insert(*property))
                .collect::<Vec<_>>()
        })
        .filter(|properties| !properties.is_empty())
        .collect::<Vec<_>>();
    if routes.len() < 2 {
        return objectives;
    }
    let unit_positions = my_units
        .iter()
        .filter_map(|unit| unit.entity.map(|entity| (entity, unit.pos)))
        .collect::<HashMap<_, _>>();
    // 各進軍路で次に取るべき拠点は、前線拠点のうち最も手前（自首都に近い）のもの。
    // 最も前進した拠点を作戦地点にすると、敵首都の目前を目標にして手前の敵を数え損ねる。
    let nearest_fronts = routes
        .iter()
        .map(|properties| properties[properties.len() - 1])
        .collect::<Vec<_>>();
    let nearest_route = |position: GridPosition| {
        routes
            .iter()
            .position(|properties| properties.contains(&position))
            .unwrap_or_else(|| {
                nearest_fronts
                    .iter()
                    .enumerate()
                    .min_by_key(|(index, anchor)| {
                        (
                            map.distance(position.x, position.y, anchor.x, anchor.y),
                            *index,
                        )
                    })
                    .map_or(0, |(index, _)| index)
            })
    };
    let mut split = Vec::new();
    for objective in objectives {
        if objective.kind != OperationKind::Capture {
            split.push(objective);
            continue;
        }
        let mut groups = routes.clone();
        for property in &objective.objective_properties {
            let route = nearest_route(*property);
            if !groups[route].contains(property) {
                groups[route].push(*property);
            }
        }
        let total_properties = groups.iter().map(Vec::len).sum::<usize>().max(1);
        let mut allocated_required = 0;
        for (index, properties) in groups.iter().enumerate() {
            // 島campaignが選んだ目標がこの進軍路にあればそれを作戦地点にし、
            // なければこの進軍路で最も手前の前線拠点にする。
            let anchor = if std::env::var("OPENWARS_ROUTE_ANCHOR").is_ok()
                && properties.contains(&objective.anchor)
            {
                objective.anchor
            } else {
                nearest_fronts[index]
            };
            // 占領役の必要数は物件数に比例して配り、端数は最後の進軍路へ寄せる。
            let required_capture_survivors = if index + 1 == groups.len() {
                objective
                    .required_capture_survivors
                    .saturating_sub(allocated_required)
            } else {
                objective
                    .required_capture_survivors
                    .saturating_mul(properties.len())
                    / total_properties
            };
            allocated_required = allocated_required.saturating_add(required_capture_survivors);
            // 既に向かっている占領役は、目標地点（なければ現在位置）が属する進軍路へ残す。
            let protected_capture_entities = objective
                .protected_capture_entities
                .iter()
                .filter(|entity| {
                    unit_targets
                        .get(entity)
                        .or_else(|| unit_positions.get(entity))
                        .is_some_and(|position| nearest_route(*position) == index)
                })
                .copied()
                .collect();
            split.push(CampaignPlanningObjective {
                island_id: objective.island_id,
                kind: objective.kind,
                anchor,
                objective_properties: properties.clone(),
                capture_eta: objective.capture_eta,
                required_capture_survivors,
                logistics_rank: objective.logistics_rank,
                forced_target_enemies: HashSet::default(),
                protected_capture_entities,
                capture_replacement_pending: objective.capture_replacement_pending,
                staging_anchor: anchor,
                execution_authorized: objective.execution_authorized,
            });
        }
    }
    split
}

/// 進軍路の攻守を見積もる手番数。占領役の展開と占領（2手番）に、奪回を防ぐ2手番を足した程度。
pub(in crate::ai::v4) const ROUTE_CONTEST_WINDOW: u32 = 4;

/// 目標へ見積もり期間内に届く部隊の戦力価値（価格×HP）。
fn route_contest_value(map: &Map, units: &[UnitSnapshot], target: GridPosition) -> u32 {
    units
        .iter()
        .filter(|unit| {
            map.distance(unit.pos.x, unit.pos.y, target.x, target.y)
                .div_ceil(unit.stats.max_movement.max(1))
                <= ROUTE_CONTEST_WINDOW
        })
        .map(|unit| unit.stats.cost.saturating_mul(unit.hp) / 100)
        .fold(0_u32, u32::saturating_add)
}

/// 各部隊を最も早く着ける進軍路（`anchors`の地点の集合。空なら進軍路でない）一つにだけ
/// 割り当て、見積もり期間内に着ける部隊の戦力価値を進軍路ごとに合計する。首都周りの部隊を
/// 複数の進軍路へ重ねて数えないためである。進軍路に地点が複数あれば、最も早く着ける地点で測る。
fn partitioned_route_values(
    map: &Map,
    units: &[UnitSnapshot],
    anchors: &[Vec<GridPosition>],
) -> Vec<u32> {
    let mut values = vec![0_u32; anchors.len()];
    for unit in units {
        if let Some(index) = route_of_unit(map, unit, anchors) {
            values[index] =
                values[index].saturating_add(unit.stats.cost.saturating_mul(unit.hp) / 100);
        }
    }
    values
}

/// 各部隊を「前進展開済みの進軍路戦力」と「首都周辺の中央予備戦力」に分ける。
///
/// 自首都（敵首都）より進軍路の目標に近い部隊だけを進軍路へ固定計上し、
/// まだ首都周辺に留まっている部隊はどちらの進軍路へも振り向けられる予備戦力として分離する。
/// これにより、敵首都が片側の進軍路に物理的に近いだけの理由で、敵の初期生産全量が
/// 片側ルートへ偏って見える誤判定を防ぐ。
fn partition_route_and_reserve(
    map: &Map,
    units: &[UnitSnapshot],
    anchors: &[Vec<GridPosition>],
    capital: Option<GridPosition>,
) -> (Vec<u32>, u32) {
    let mut values = vec![0_u32; anchors.len()];
    let mut reserve = 0_u32;
    for unit in units {
        let Some(index) = route_of_unit(map, unit, anchors) else {
            continue;
        };
        let value = unit.stats.cost.saturating_mul(unit.hp) / 100;
        let to_route = anchors[index]
            .iter()
            .map(|anchor| map.distance(unit.pos.x, unit.pos.y, anchor.x, anchor.y))
            .min();
        let in_capital_reserve = capital.zip(to_route).is_some_and(|(cap, to_route)| {
            map.distance(unit.pos.x, unit.pos.y, cap.x, cap.y) <= to_route
        });
        if in_capital_reserve {
            reserve = reserve.saturating_add(value);
        } else {
            values[index] = values[index].saturating_add(value);
        }
    }
    (values, reserve)
}

/// [`partitioned_route_values`] と同じ割り当てで、進軍路ごとの部隊数を数える。
fn partitioned_route_counts(
    map: &Map,
    units: &[UnitSnapshot],
    anchors: &[Vec<GridPosition>],
) -> Vec<u32> {
    let mut counts = vec![0_u32; anchors.len()];
    for unit in units {
        if let Some(index) = route_of_unit(map, unit, anchors) {
            counts[index] = counts[index].saturating_add(1);
        }
    }
    counts
}

/// 部隊が最も早く着ける進軍路（見積もり期間内に着けなければNone）。
fn route_of_unit(map: &Map, unit: &UnitSnapshot, anchors: &[Vec<GridPosition>]) -> Option<usize> {
    let (eta, index) = anchors
        .iter()
        .enumerate()
        .flat_map(|(index, points)| points.iter().map(move |anchor| (index, *anchor)))
        .map(|(index, anchor)| {
            let eta = map
                .distance(unit.pos.x, unit.pos.y, anchor.x, anchor.y)
                .div_ceil(unit.stats.max_movement.max(1));
            (eta, index)
        })
        .min()?;
    (eta <= ROUTE_CONTEST_WINDOW).then_some(index)
}

/// 守りの地点の前面で、敵が同時に戦闘へ加われる部隊数（通路の幅）。前面は守りの地点の
/// 地域のうち敵に最も近いマスで、その隣のマスのうち守りの地点から見て前面と同じか
/// 外側にあり、占領役が1手番で入れるマスの数を数える。狭い通路では少なくなる。
fn frontage_width(
    map: &Map,
    guard: GridPosition,
    enemy_units: &[UnitSnapshot],
    turns: &mut dyn FnMut(GridPosition, GridPosition) -> Option<u32>,
) -> u32 {
    let radius = crate::ai::v4::capital_route::model::CAPITAL_ROUTE_REGION_RADIUS;
    let nearest_enemy = |cell: GridPosition| {
        enemy_units
            .iter()
            .map(|unit| map.distance(unit.pos.x, unit.pos.y, cell.x, cell.y))
            .min()
            .unwrap_or(u32::MAX)
    };
    let mut region = Vec::new();
    for y in guard.y.saturating_sub(radius as usize)..=guard.y + radius as usize {
        for x in guard.x.saturating_sub(radius as usize)..=guard.x + radius as usize {
            if x < map.width && y < map.height && map.distance(x, y, guard.x, guard.y) <= radius {
                region.push(GridPosition { x, y });
            }
        }
    }
    let Some(front) = region
        .iter()
        .copied()
        .filter(|cell| *cell == guard || turns(guard, *cell).is_some())
        .min_by_key(|cell| (nearest_enemy(*cell), cell.y, cell.x))
    else {
        return 1;
    };
    let front_depth = map.distance(front.x, front.y, guard.x, guard.y);
    let mut width = 0_u32;
    for y in front.y.saturating_sub(1)..=front.y + 1 {
        for x in front.x.saturating_sub(1)..=front.x + 1 {
            let cell = GridPosition { x, y };
            if x >= map.width
                || y >= map.height
                || cell == front
                || map.distance(x, y, front.x, front.y) != 1
                || map.distance(x, y, guard.x, guard.y) < front_depth
            {
                continue;
            }
            if turns(front, cell).is_some_and(|eta| eta <= 1) {
                width += 1;
            }
        }
    }
    width.max(1)
}

/// 目標に最も近い自軍拠点。
fn nearest_own_property(
    map: &Map,
    own_properties: &[GridPosition],
    target: GridPosition,
) -> Option<GridPosition> {
    own_properties
        .iter()
        .min_by_key(|property| {
            (
                map.distance(property.x, property.y, target.x, target.y),
                property.y,
                property.x,
            )
        })
        .copied()
}

/// 進軍路のCapture目標を、目標に最も近い自軍拠点を守るDefense作戦へ置き換える。
/// 自軍拠点が無ければ置き換えない。
fn guard_route(
    map: &Map,
    objective: CampaignPlanningObjective,
    own_properties: &[GridPosition],
) -> CampaignPlanningObjective {
    let Some(guard) = nearest_own_property(map, own_properties, objective.anchor) else {
        return objective;
    };
    defense_objective(objective, guard)
}

/// 進軍路のCapture目標を、`anchor` を守るDefense作戦へ置き換える。
fn defense_objective(
    objective: CampaignPlanningObjective,
    anchor: GridPosition,
) -> CampaignPlanningObjective {
    CampaignPlanningObjective {
        island_id: objective.island_id,
        kind: OperationKind::Defense,
        anchor,
        objective_properties: vec![anchor],
        capture_eta: None,
        required_capture_survivors: 0,
        logistics_rank: objective.logistics_rank,
        forced_target_enemies: HashSet::default(),
        protected_capture_entities: HashSet::default(),
        capture_replacement_pending: false,
        staging_anchor: anchor,
        execution_authorized: true,
    }
}

/// 進軍路で敵より先に押さえられる最も前の地点（守りの要衝・攻めの集結点）。候補は、この進軍路の目標に最も
/// 近い進軍路の目標を持つ自軍拠点・DAG地域の代表点と、目標そのもの。自軍の到着（部隊から、
/// または首都で生産して1手番後に出る）が敵のどの部隊より早い候補のうち、目標に最も近い
/// ものを返す。どの候補も先に押さえられなければNone。
#[allow(clippy::too_many_arguments)]
fn seizable_key_point(
    map: &Map,
    route: usize,
    route_anchors: &[GridPosition],
    candidates: &[GridPosition],
    my_units: &[UnitSnapshot],
    enemy_units: &[UnitSnapshot],
    own_capital: Option<GridPosition>,
    turns: &mut dyn FnMut(GridPosition, GridPosition) -> Option<u32>,
) -> Option<GridPosition> {
    let anchor = route_anchors[route];
    let nearest_route = |position: GridPosition| {
        route_anchors
            .iter()
            .enumerate()
            .min_by_key(|(index, other)| {
                (
                    map.distance(position.x, position.y, other.x, other.y),
                    *index,
                )
            })
            .map(|(index, _)| index)
    };
    let mut seized = Vec::new();
    for &candidate in candidates
        .iter()
        .chain(std::iter::once(&anchor))
        .filter(|candidate| nearest_route(**candidate) == Some(route))
    {
        let from_units = my_units
            .iter()
            .filter_map(|unit| turns(unit.pos, candidate))
            .min();
        let from_capital = own_capital
            .and_then(|capital| turns(capital, candidate))
            .map(|eta| eta.saturating_add(1));
        let ours = match (from_units, from_capital) {
            (Some(units), Some(capital)) => Some(units.min(capital)),
            (units, capital) => units.or(capital),
        };
        let theirs = enemy_units
            .iter()
            .filter_map(|unit| turns(unit.pos, candidate))
            .min();
        let first = match (ours, theirs) {
            (Some(ours), Some(theirs)) => ours < theirs,
            (Some(_), None) => true,
            _ => false,
        };
        if first {
            seized.push(candidate);
        }
    }
    seized.into_iter().min_by_key(|position| {
        (
            map.distance(position.x, position.y, anchor.x, anchor.y),
            position.y,
            position.x,
        )
    })
}

/// 掃討に入る戦力の比。人間の対局（map_20）では T24 前後にこの比へ達し、北東の部隊を
/// 北上させて敵を駆逐し始めた。V4 の 8 局でもこの比に達するのは T19〜T25。
const SWEEP_RATIO: u64 = 3;

/// 掃討で主戦場以外の進軍路へ充てる戦力（そこの敵の何倍か）。互角では押し切れないので、
/// 二乗則で敵の戦力を大きく上回って勝つ分を充てる。
const SWEEP_MARGIN: u64 = 2;

/// 掃討（全ての進軍路を攻める）を使うか。`OPENWARS_SWEEP_ROUTES=0` で使わない。
fn sweep_routes_enabled() -> bool {
    std::env::var("OPENWARS_SWEEP_ROUTES").map_or(true, |value| value != "0")
}

/// 掃討する進軍路で攻める地域。この進軍路の目標に最も近い（他の進軍路の目標より近い）
/// 自軍が押さえていない地域のうち、周り（地域の半径）にいる敵の戦力価値が最も大きいもの。
/// 前の手番の要衝にまだ最大の半分以上の敵がいれば、それを保つ（敵が動くたびに行き先を
/// 変えない）。敵のいる地域が無ければNone。
fn sweep_target(
    map: &Map,
    route: usize,
    route_anchors: &[GridPosition],
    regions: &[RouteRegion],
    enemy_units: &[UnitSnapshot],
    previous: Option<GridPosition>,
) -> Option<GridPosition> {
    let radius = crate::ai::v4::capital_route::model::CAPITAL_ROUTE_REGION_RADIUS;
    let nearest_route = |position: GridPosition| {
        route_anchors
            .iter()
            .enumerate()
            .min_by_key(|(index, anchor)| {
                (
                    map.distance(position.x, position.y, anchor.x, anchor.y),
                    *index,
                )
            })
            .map(|(index, _)| index)
    };
    let enemy_near = |point: GridPosition| {
        enemy_units
            .iter()
            .filter(|unit| map.distance(unit.pos.x, unit.pos.y, point.x, point.y) <= radius)
            .map(|unit| u64::from(unit.stats.cost.saturating_mul(unit.hp) / 100))
            .sum::<u64>()
    };
    let (best, best_value) = regions
        .iter()
        .filter(|region| region.holder != RegionHolder::Own)
        .filter(|region| nearest_route(region.anchor) == Some(route))
        .map(|region| (region.anchor, enemy_near(region.anchor)))
        .filter(|(_, value)| *value > 0)
        .max_by_key(|(anchor, value)| (*value, std::cmp::Reverse((anchor.y, anchor.x))))?;
    let kept = previous.filter(|previous| {
        regions.iter().any(|region| {
            region.anchor == *previous
                && region.holder != RegionHolder::Own
                && nearest_route(region.anchor) == Some(route)
        }) && enemy_near(*previous).saturating_mul(2) >= best_value
    });
    Some(kept.unwrap_or(best))
}

/// 掃討の局面で、攻めの任務の部隊が敵の砲の射程へ踏み込むか。
/// `OPENWARS_SWEEP_EXPOSURE=0` で踏み込まない。
fn sweep_exposure_enabled() -> bool {
    std::env::var("OPENWARS_SWEEP_EXPOSURE").map_or(true, |value| value != "0")
}

/// 掃討の局面で、敵の工場に部隊を立たせて補充を止めるか（実験中。`OPENWARS_SWEEP_FACTORIES=1`
/// で立たせる）。map_20 の 8 局では工場の上の部隊も敵の生産も変わらなかった。工場の周りに
/// 着く部隊が少なく（4 マス以内に平均 8 体）、塞ぐ部隊を出せていない。
pub(crate) fn sweep_factories_enabled() -> bool {
    std::env::var("OPENWARS_SWEEP_FACTORIES").is_ok_and(|value| value == "1")
}

/// 主戦場がある間も掃討に入るか（従来の動作）。`OPENWARS_SWEEP_WITH_MAIN=1` で入る。
///
/// 人間の対局（map_20）は、全軍で敵を大きく上回った後も、西の拠点を取り切るまで生産を
/// 西へ送り続け、北東は守りのままにした。全軍の戦力比だけで掃討に入ると、主戦場が西の
/// まま北東を攻め、生産が北東へ流れていた（16局で 68 手番）。
fn sweep_with_main_enabled() -> bool {
    std::env::var("OPENWARS_SWEEP_WITH_MAIN").is_ok_and(|value| value == "1")
}

/// 自軍全体の戦力価値（価格×HP）が敵全体の [`SWEEP_RATIO`] 倍以上か。
fn overwhelms(my_units: &[UnitSnapshot], enemy_units: &[UnitSnapshot]) -> bool {
    let value = |units: &[UnitSnapshot]| {
        units
            .iter()
            .map(|unit| u64::from(unit.stats.cost.saturating_mul(unit.hp) / 100))
            .sum::<u64>()
    };
    overwhelming(value(my_units), value(enemy_units))
}

/// 戦力価値の比が掃討に入る比に達しているか。
fn overwhelming(own: u64, enemy: u64) -> bool {
    enemy > 0 && own >= enemy.saturating_mul(SWEEP_RATIO)
}

/// 盤面の全部隊で見て、`player` が掃討の局面にいるか（[`overwhelms`] と同じ基準）。
/// 行動の選択（攻めの任務の部隊が敵の間接攻撃の射程へ踏み込むか）で使う。
pub(crate) fn sweeping(world: &World, player: PlayerId) -> bool {
    if !sweep_exposure_enabled() {
        return false;
    }
    let (mut own, mut enemy) = (0_u64, 0_u64);
    for entity in world.iter_entities() {
        let (Some(faction), Some(stats)) = (
            entity.get::<crate::components::Faction>(),
            entity.get::<UnitStats>(),
        ) else {
            continue;
        };
        let hp = entity
            .get::<crate::components::Health>()
            .map_or(100, |health| {
                health.current.saturating_mul(100) / health.max.max(1)
            });
        let value = u64::from(stats.cost.saturating_mul(hp) / 100);
        if faction.0 == player {
            own += value;
        } else {
            enemy += value;
        }
    }
    overwhelming(own, enemy)
}

/// 進軍路の攻略進捗（今見えている拠点の数）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ai::v4) struct RouteProgress {
    /// 進軍路を識別する固定座標（`topology.routes[r].front`。無ければ目標座標）。
    pub(in crate::ai::v4) key: GridPosition,
    /// この進軍路の中間目標拠点（自首都圏・敵首都圏を除く）の総数。
    pub(in crate::ai::v4) total_targets: u32,
    /// そのうち自軍がまだ所有していない拠点数。
    pub(in crate::ai::v4) remaining_targets: u32,
}

/// 一つの進軍路の見通し。戦力は価格×HPの価値、ターン数は移動コストを加味した実ターン。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::ai::v4) struct RouteProspect {
    /// 見積もり期間内に目標へ届く自軍の戦力価値。
    pub(in crate::ai::v4) own: u32,
    /// 見積もり期間内に目標へ届く敵の戦力価値。
    pub(in crate::ai::v4) enemy: u32,
    /// この進軍路で勝てば見積もり期間内に押さえに行ける地域の拠点数の合計。
    pub(in crate::ai::v4) gains: u32,
    /// この進軍路で負ければ見積もり期間内に敵に届かれる、自軍が押さえる地域の拠点数の合計。
    pub(in crate::ai::v4) losses: u32,
    /// 目標から敵首都までの実ターン。届かなければNone。
    pub(in crate::ai::v4) capital_turns: Option<u32>,
    /// この進軍路で負けたとき、敵が守りの地点から自軍首都へ届く実ターン。
    pub(in crate::ai::v4) exposed_capital_turns: Option<u32>,
    /// 守りの地点の前面で敵が同時に戦闘へ加われる戦力の上限（敵の平均戦力価値×通路の幅）。
    /// 戦力節約で守る進軍路は、敵の全戦力ではなくこの上限と互角になればよい。
    pub(in crate::ai::v4) contact_cap: u32,
}

/// 決めた進軍路の配分案（主戦場）。主戦場を決めたら攻略・防衛の作戦を遂行し、
/// 首都ルートDAGの地域の保持者が変わるまで比べ直さない。生産とSquadの両方が読む。
#[derive(bevy_ecs::prelude::Resource, Debug, Default)]
pub(crate) struct RoutePostureMemory {
    pub(crate) by_player: HashMap<PlayerId, RoutePostureDecision>,
}

/// 配分案と、それを決めたときの地域の状況、各進軍路で押さえる要衝。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RoutePostureDecision {
    /// Noneは分散案、Some(目標)はその進軍路への集中案。
    pub(crate) main: Option<GridPosition>,
    /// 主戦場の進軍路を識別する固定座標。目標拠点が前進しても同じ進軍路を識別するために使う。
    pub(crate) main_route_key: Option<GridPosition>,
    /// 各進軍路（固定キー）の初回観測時の未所有中間目標拠点数。
    pub(crate) initial_route_targets: HashMap<GridPosition, u32>,
    /// 決めたときの首都ルートDAGの各地域の保持者（地域の代表点順）。
    pub(crate) regions: Vec<(GridPosition, RegionHolder)>,
    /// 各進軍路で押さえる要衝と、そこへ充てる戦力。
    pub(crate) orders: Vec<RouteOrder>,
}

/// 一つの進軍路で押さえる要衝。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RouteOrder {
    /// 押さえに行く地点。攻めるなら進軍路の目標、守るなら目標に最も近い自軍拠点。
    pub(crate) key_point: GridPosition,
    /// 守る（true）か攻める（false）か。
    pub(crate) defend: bool,
    /// 攻めの作戦が進出の条件を満たすまで集まる地点。敵より先に押さえられる最も前の地点
    /// （無ければ目標に最も近い自軍拠点）。守りの作戦では要衝と同じ。
    pub(crate) staging: GridPosition,
    /// この進軍路へ充てる戦力価値（手持ちと配分案で割り振った生産の合計）。
    pub(crate) force: u32,
}

/// 首都ルートDAGのノード作戦が受け持つ地域を、どちらが押さえているか。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum RegionHolder {
    Own,
    Enemy,
    Contested,
}

/// 首都ルートDAGのノード作戦が受け持つ地域（拠点群）。進軍路の配分案では、拠点を都市
/// 一つずつではなく、この地域を単位に得失を数える。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ai::v4) struct RouteRegion {
    /// ノード作戦の代表点。
    pub(in crate::ai::v4) anchor: GridPosition,
    /// 地域に含まれる拠点の数。地域の価値の重みにする。
    pub(in crate::ai::v4) properties: u32,
    pub(in crate::ai::v4) holder: RegionHolder,
}

/// 地域の拠点のうち3分の2以上を押さえた側を、その地域の保持者とする。DAGの地域優勢
/// （Dominant）と同じ基準で、都市一つの取り合いでは保持者が変わらない。
pub(in crate::ai::v4) fn region_holder(
    owned: usize,
    enemy_owned: usize,
    total: usize,
) -> RegionHolder {
    if total > 0 && owned.saturating_mul(3) >= total.saturating_mul(2) {
        RegionHolder::Own
    } else if total > 0 && enemy_owned.saturating_mul(3) >= total.saturating_mul(2) {
        RegionHolder::Enemy
    } else {
        RegionHolder::Contested
    }
}

/// 拠点と首都を戦力価値と同じ尺度へ換算する値。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ai::v4) struct PostureValues {
    /// 拠点1つの価値（拠点あたりの収入を数ターン分）。
    pub(in crate::ai::v4) property: u32,
    /// 敵首都の価値（敵の総収入を数ターン分）。早く攻め込めるほど割り引かずに数える。
    pub(in crate::ai::v4) capital: u32,
    /// 自軍首都の価値（自軍の総収入を数ターン分）。早く攻め込まれるほど大きく失う。
    pub(in crate::ai::v4) own_capital: u32,
    /// 占領役1体の戦力価値。勝った側が押さえられる拠点数を残存戦力から見積もる単位。
    pub(in crate::ai::v4) capturer: u32,
}

/// 進軍路の配分案の結果。
#[derive(Debug, Default)]
pub(in crate::ai::v4) struct RouteEffortPlan {
    pub(in crate::ai::v4) objectives: Vec<CampaignPlanningObjective>,
    /// 戦力節約で守る進軍路のDefense作戦地点と、そこへ使ってよい生産額。
    pub(in crate::ai::v4) economy_anchors: Vec<(GridPosition, u32)>,
    /// 遂行する配分案。Some(None)は分散、Some(Some(目標))はその進軍路へ集中。
    /// 比べる対象が無ければNone。
    pub(in crate::ai::v4) posture: Option<Option<GridPosition>>,
    /// 選択された主戦場の進軍路固定識別座標。
    pub(in crate::ai::v4) main_route_key: Option<GridPosition>,
    /// 各進軍路で押さえる要衝。
    pub(in crate::ai::v4) orders: Vec<RouteOrder>,
}

/// 戦力の配分案。`None`は敵のいる進軍路へ生産を等分する分散案、`Some(i)`は進軍路iへ
/// 生産を集中し、他の進軍路は手持ちの部隊だけで受け止める集中案。
type RoutePosture = Option<usize>;

/// 見積もり期間内に両軍が生産で足せる戦力の額。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ai::v4) struct PostureBudgets {
    /// 自軍の所持金と期間中の収入。
    pub(in crate::ai::v4) own: u32,
    /// 敵の期間中の収入（敵の所持金は見えない）。
    pub(in crate::ai::v4) enemy: u32,
    /// 自軍の1手番あたりの収入（残敵が十分に小さいかを判定する尺度）。
    pub(in crate::ai::v4) income: u32,
}

/// 進軍路の前線（見通しを測る地点の集合）。目標（最も手前の未確保拠点）に加え、その進軍路の
/// 未確保拠点（`members`）のうち、守りの地点から見積もり期間内に届くものも含める。敵首都は
/// 首都作戦が担うので含めない。
///
/// 目標だけで測ると、目標が進軍路の脇の袋地の拠点になったとき、進軍路全体の価値をその
/// 一拠点で測ってしまう。map_20 では南西の角の拠点が西の目標になり、西で取れる拠点が
/// 15→6、敵首都まで3→6手番に見えて北東への集中を選び、西の部隊が敵の3倍の戦力のまま
/// 約20手番守りについていた。
fn route_front_points(
    anchor: GridPosition,
    guard: Option<GridPosition>,
    members: &[GridPosition],
    enemy_capital: Option<GridPosition>,
    turns: &mut dyn FnMut(GridPosition, GridPosition) -> Option<u32>,
) -> Vec<GridPosition> {
    let mut points = vec![anchor];
    let Some(guard) = guard else {
        return points;
    };
    for &member in members {
        if !points.contains(&member)
            && Some(member) != enemy_capital
            && turns(guard, member).is_some_and(|turns| turns <= ROUTE_CONTEST_WINDOW)
        {
            points.push(member);
        }
    }
    points
}

/// 主戦場以外の進軍路の攻守を、決めた案のまま保たず、毎手番そこにいる部隊の戦力で決めるか。
/// `OPENWARS_ROUTE_LOCAL_STANCE=0` で決めた案のまま守る。
///
/// 決めた案のまま守ると、map_20 では北東を主戦場に選んだ後、西の部隊が敵の約3倍の戦力の
/// まま十数手番、防衛任務で留まっていた。主戦場の選択は生産の送り先として保ち、すでに
/// 前線にいる部隊の攻守はその場の戦力で決める。
fn local_stance_enabled() -> bool {
    std::env::var("OPENWARS_ROUTE_LOCAL_STANCE").map_or(true, |value| value != "0")
}

/// 前線の地点のいずれかから `to` へ着く実ターン（最も早いもの）。
fn front_turns(
    fronts: &[GridPosition],
    to: GridPosition,
    turns: &mut dyn FnMut(GridPosition, GridPosition) -> Option<u32>,
) -> Option<u32> {
    fronts.iter().filter_map(|&point| turns(point, to)).min()
}

/// 進軍路を目標の一拠点ではなく前線の拠点の集合で測るか。`OPENWARS_ROUTE_FRONTS=0` で目標だけ。
fn route_fronts_enabled() -> bool {
    std::env::var("OPENWARS_ROUTE_FRONTS").map_or(true, |value| value != "0")
}

/// 進軍路の残敵が「十分に小さい」とみなすときの自軍戦力との倍率。
const ROUTE_CLEAR_FORCE_RATIO: u64 = 4;

/// 進軍路が「取り切った（次の進軍路へ生産を向けてよい）」状態かを、今見えている数だけで判定する。
///
/// 条件:
/// 1. その進軍路の中間目標拠点（自首都圏・敵首都圏を除く）の80%以上（例: 6拠点中5拠点）を自軍が所有している。
/// 2. 敵首都圏外の残敵戦力がゼロ、または自軍1手番収入以下かつ自軍の1/4以下である。
fn is_route_cleared(
    progress: RouteProgress,
    own_force: u32,
    field_enemy: u32,
    own_income: u32,
) -> bool {
    let targets_cleared = progress.total_targets == 0
        || progress.remaining_targets.saturating_mul(5) <= progress.total_targets;
    let enemy_small = if field_enemy == 0 {
        true
    } else if own_income == 0 {
        u64::from(own_force) >= u64::from(field_enemy).saturating_mul(ROUTE_CLEAR_FORCE_RATIO)
    } else {
        field_enemy.saturating_mul(2) <= own_income
            && u64::from(own_force)
                >= u64::from(field_enemy).saturating_mul(ROUTE_CLEAR_FORCE_RATIO)
    };
    targets_cleared && enemy_small
}

/// 配分案での各進軍路への生産の割り振り。分散案は等分する。集中案は、主戦場以外の
/// 進軍路へまず、守りの地点の前面で同時に戦える敵と互角になる額（保持できる最小限の守り）
/// を割り振り、残りを主戦場へ回す。
fn posture_allocation(
    posture: RoutePosture,
    prospects: &[RouteProspect],
    contested: &[usize],
    enemy: &[u32],
    budget: u32,
) -> Vec<u64> {
    let mut added = vec![0_u64; prospects.len()];
    match posture {
        None => {
            let share = u64::from(budget) / contested.len().max(1) as u64;
            for &route in contested {
                added[route] = share;
            }
        }
        Some(main) => {
            let mut remaining = u64::from(budget);
            for &route in contested.iter().filter(|route| **route != main) {
                let parity = u64::from(enemy[route])
                    .min(u64::from(prospects[route].contact_cap))
                    .saturating_sub(u64::from(prospects[route].own));
                added[route] = parity.min(remaining);
                remaining -= added[route];
            }
            added[main] = remaining;
        }
    }
    added
}

/// 今見えている盤面の数だけから、主戦場に選ぶ進軍路の優先度を計算する。
/// 削り合いの将来予測は使わず、取れる拠点の価値・敵首都への近さ・展開戦力の規模を合算する。
fn route_priority_score(prospect: &RouteProspect, values: PostureValues) -> u64 {
    let gains_value = u64::from(prospect.gains).saturating_mul(u64::from(values.property));
    let capital_value = prospect.capital_turns.map_or(0, |turns| {
        u64::from(values.capital) / u64::from(turns.saturating_add(1))
    });
    let force_value = u64::from(prospect.own).saturating_add(u64::from(prospect.enemy));
    gains_value
        .saturating_add(capital_value)
        .saturating_add(force_value)
}

/// 今見えている進捗と残敵から主戦場を決める。
///
/// 既存の主戦場が未クリアならそのまま維持し、取り切った（拠点80%以上＋残敵微小）ときだけ
/// 残りの未クリア進軍路のうち最も優先度の高いものへ切り替える。全進軍路がクリア済みなら分散案（`None`）。
fn choose_route_posture(
    prospects: &[RouteProspect],
    contested: &[usize],
    cleared: &[bool],
    decided_main: Option<usize>,
    values: PostureValues,
) -> RoutePosture {
    if let Some(main) = decided_main
        && !cleared[main]
    {
        return Some(main);
    }
    contested
        .iter()
        .copied()
        .filter(|&route| !cleared[route])
        .max_by_key(|&route| {
            (
                route_priority_score(&prospects[route], values),
                std::cmp::Reverse(route),
            )
        })
}

/// 戦力を一つの進軍路へ集中する案と分散する案を比べ、集中する方が良ければ、主戦場以外の
/// 敵のいる進軍路を最小限の戦力で守る。
///
/// 敵が見積もり期間内に戦力を寄せている進軍路が二つ以上あるとき、各進軍路の見通し
/// （戦力、得る地域、失う地域、首都までの実ターン）を作り、[`choose_route_posture`]
/// で配分案を選ぶ。集中案なら、主戦場以外の敵のいる進軍路を、目標に最も近い自軍拠点を
/// 守るDefense作戦（戦力節約の守り）へ切り替え、その地点を返す。守りの作戦は保持できる
/// 最も安い編成だけを買うので、資金は主戦場へ回る。敵のいない進軍路の占領は安く取れる
/// ので、どの案でもそのまま残す。`decided` は地域の状況が変わっていないときの決定済みの案で、
/// あれば比べ直さず、主戦場・要衝・攻守もそのままに遂行する。`turns` は占領役の足で測る実ターン（届かなければNone）。
/// 本番の呼出しは [`concentrate_route_efforts_with_theater`] を使うので、戦域計画の無い形はテストだけで使う。
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(in crate::ai::v4) fn concentrate_route_efforts(
    map: &Map,
    objectives: Vec<CampaignPlanningObjective>,
    my_units: &[UnitSnapshot],
    enemy_units: &[UnitSnapshot],
    own_properties: &[GridPosition],
    regions: &[RouteRegion],
    capitals: (Option<GridPosition>, Option<GridPosition>),
    budgets: PostureBudgets,
    values: PostureValues,
    decided: Option<&RoutePostureDecision>,
    route_members: &[Vec<GridPosition>],
    route_progress: &[RouteProgress],
    turns: &mut dyn FnMut(GridPosition, GridPosition) -> Option<u32>,
) -> RouteEffortPlan {
    concentrate_route_efforts_with_theater(
        map,
        objectives,
        my_units,
        enemy_units,
        own_properties,
        regions,
        capitals,
        budgets,
        values,
        decided,
        route_members,
        route_progress,
        None,
        &mut |_, _| None,
        turns,
    )
}

/// 戦域計画: どの進軍路を攻め（主戦場）、どの進軍路を守るかを対局の初めに決めたもの。
///
/// 計画があると、敵が見える前（T1）から配分案を立て、主戦場を計画の進軍路に固定する。
/// 主戦場以外の進軍路は守りとし、要衝は目標に最も近い自軍拠点（翼の都市）に置く。
/// 守りの進軍路への生産は、そこへ寄せてくる敵の戦力と互角になる額だけなので、敵が
/// まだ寄せてこない手番（T1）には守りの部隊を買わない。計画を変えるのは、主戦場を
/// 取り切った（[`is_route_cleared`]）ときだけ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ai::v4) struct TheaterPlan {
    /// 主戦場にする進軍路を選ぶ地点。目標がこの地点に最も近い進軍路を主戦場にする。
    pub(in crate::ai::v4) main_near: GridPosition,
    /// 守りの要衝にする自軍拠点。無ければ目標に最も近い自軍拠点（翼の都市）。翼を捨てて
    /// 手前の都市で待ち受けるときに与える。この地点に最も近い進軍路の守りに使う。
    pub(in crate::ai::v4) hold_point: Option<GridPosition>,
    /// 主戦場そのものを守り（`hold_point` で待ち受ける）にするか。このとき主戦場以外の
    /// 進軍路は、生産を足さず、いる部隊だけで占領に行く。
    pub(in crate::ai::v4) main_defends: bool,
    /// 主戦場以外の進軍路を守りにせず、生産を足さずにいる部隊だけで占領に行かせるか。
    pub(in crate::ai::v4) secondary_capture: bool,
}

/// `x,y` の座標を読む。
fn parse_point(raw: &str) -> Option<GridPosition> {
    let (x, y) = raw.split_once(',')?;
    Some(GridPosition {
        x: x.trim().parse().ok()?,
        y: y.trim().parse().ok()?,
    })
}

impl TheaterPlan {
    /// 実験用: `OPENWARS_THEATER_MAIN=x,y` と `OPENWARS_THEATER_PLAYER=<id>` で、
    /// 指定プレイヤーの戦域計画を与える。
    pub(in crate::ai::v4) fn from_env(player: crate::components::PlayerId) -> Option<Self> {
        let target_player = std::env::var("OPENWARS_THEATER_PLAYER")
            .ok()?
            .parse::<u32>()
            .ok()?;
        if player.0 != target_player {
            return None;
        }
        let main_near = parse_point(&std::env::var("OPENWARS_THEATER_MAIN").ok()?)?;
        let hold_point = std::env::var("OPENWARS_THEATER_HOLD")
            .ok()
            .and_then(|raw| parse_point(&raw));
        let main_defends = hold_point.is_some()
            && std::env::var("OPENWARS_THEATER_MAIN_DEFEND").is_ok_and(|value| value == "1");
        let secondary_capture =
            std::env::var("OPENWARS_THEATER_SECONDARY_CAPTURE").is_ok_and(|value| value == "1");
        Some(Self {
            main_near,
            hold_point,
            main_defends,
            secondary_capture,
        })
    }
}

/// 守りの要衝 `guard` へ、自軍の備えが間に合う手番のうちに届く敵の戦力価値（価格×HP）。
///
/// 自軍の備えは首都で生産して要衝へ向かうので、着くまでの手番は「首都から要衝への手番＋1」
/// （生産した手番は動けない。`turns` は占領役の足）。その手番に1手番の余裕を足した期間内に
/// 要衝へ届く敵だけを数える。敵の到着は各部隊の足（`enemy_turns`）で測り、装甲車や
/// 自走砲のように速い部隊を遠いと見誤らない。これより遠い敵には、次の手番以降に生産しても
/// 間に合う。首都が分からなければ見積もり期間（[`ROUTE_CONTEST_WINDOW`]）で測る。
fn hold_route_threat(
    enemy_units: &[UnitSnapshot],
    own_capital: Option<GridPosition>,
    guard: GridPosition,
    enemy_turns: &mut dyn FnMut(&UnitSnapshot, GridPosition) -> Option<u32>,
    turns: &mut dyn FnMut(GridPosition, GridPosition) -> Option<u32>,
) -> u32 {
    let lead = own_capital
        .and_then(|capital| turns(capital, guard))
        .map_or(ROUTE_CONTEST_WINDOW, |eta| eta.saturating_add(1));
    let horizon = lead.saturating_add(1);
    enemy_units
        .iter()
        .filter(|unit| enemy_turns(unit, guard).is_some_and(|eta| eta <= horizon))
        .map(|unit| unit.stats.cost.saturating_mul(unit.hp) / 100)
        .fold(0_u32, u32::saturating_add)
}

/// 戦域計画で、主戦場以外の進軍路の占領に充てる占領役の上限（実験用:
/// `OPENWARS_THEATER_SECONDARY_CAPTURERS=N`）。上限を超えた占領役は主戦場の作戦へ回す。
pub(crate) fn theater_secondary_capturers(player: crate::components::PlayerId) -> Option<usize> {
    TheaterPlan::from_env(player)?;
    std::env::var("OPENWARS_THEATER_SECONDARY_CAPTURERS")
        .ok()?
        .parse()
        .ok()
}

/// このプレイヤーに戦域計画（[`TheaterPlan`]）が与えられているか。
pub(crate) fn theater_plan_active(player: crate::components::PlayerId) -> bool {
    TheaterPlan::from_env(player).is_some()
}

/// [`concentrate_route_efforts`] に戦域計画（[`TheaterPlan`]）を与えたもの。
#[allow(clippy::too_many_arguments)]
pub(in crate::ai::v4) fn concentrate_route_efforts_with_theater(
    map: &Map,
    objectives: Vec<CampaignPlanningObjective>,
    my_units: &[UnitSnapshot],
    enemy_units: &[UnitSnapshot],
    own_properties: &[GridPosition],
    regions: &[RouteRegion],
    capitals: (Option<GridPosition>, Option<GridPosition>),
    budgets: PostureBudgets,
    values: PostureValues,
    decided: Option<&RoutePostureDecision>,
    route_members: &[Vec<GridPosition>],
    route_progress: &[RouteProgress],
    theater: Option<TheaterPlan>,
    enemy_turns: &mut dyn FnMut(&UnitSnapshot, GridPosition) -> Option<u32>,
    turns: &mut dyn FnMut(GridPosition, GridPosition) -> Option<u32>,
) -> RouteEffortPlan {
    let (own_capital, enemy_capital) = capitals;
    let route_anchors = objectives
        .iter()
        .map(|objective| (objective.kind == OperationKind::Capture).then_some(objective.anchor))
        .collect::<Vec<_>>();
    let anchor_sets = route_anchors
        .iter()
        .map(|anchor| anchor.iter().copied().collect::<Vec<_>>())
        .collect::<Vec<_>>();
    let raw_enemy_values = partitioned_route_values(map, enemy_units, &anchor_sets);
    // 戦域計画があれば、敵が見えていなくても全ての進軍路を配分案の対象にする。
    let contested = (0..objectives.len())
        .filter(|index| {
            if theater.is_some() {
                route_anchors[*index].is_some()
            } else {
                raw_enemy_values[*index] > 0
            }
        })
        .collect::<Vec<_>>();
    if std::env::var_os("OPENWARS_CONCENTRATE_DEBUG").is_some() {
        eprintln!(
            "ROUTE_POSTURE_INPUT anchors={route_anchors:?} enemy={raw_enemy_values:?} decided={decided:?}"
        );
    }
    if contested.len() < 2 {
        return RouteEffortPlan {
            objectives,
            ..RouteEffortPlan::default()
        };
    }
    let within_window =
        |turns: Option<u32>| turns.is_some_and(|turns| turns <= ROUTE_CONTEST_WINDOW);
    // 進軍路の守りの地点（目標に最も近い自軍拠点）。
    let guards = objectives
        .iter()
        .map(|objective| nearest_own_property(map, own_properties, objective.anchor))
        .collect::<Vec<_>>();
    // 進軍路の前線（見通しを測る地点の集合）。
    let route_fronts = objectives
        .iter()
        .enumerate()
        .map(|(index, objective)| {
            if !contested.contains(&index) {
                return Vec::new();
            }
            if !route_fronts_enabled() {
                return vec![objective.anchor];
            }
            route_front_points(
                objective.anchor,
                guards[index],
                route_members.get(index).map_or(&[], Vec::as_slice),
                enemy_capital,
                turns,
            )
        })
        .collect::<Vec<_>>();
    // 首都から進軍路の前線へ届く実ターン。生産と首都周りの予備は首都から向かう。
    // 外側の None は首都が分からない（届く額を制限しない）、内側の None は届かない。
    if std::env::var_os("OPENWARS_CONCENTRATE_DEBUG").is_some() {
        eprintln!("ROUTE_POSTURE_FRONTS fronts={route_fronts:?} guards={guards:?}");
    }
    let (mut enemy_values, enemy_reserve) =
        partition_route_and_reserve(map, enemy_units, &route_fronts, enemy_capital);
    // 敵首都予備を除いた、この進軍路に展開中の敵戦力（進軍路の制圧判定用）。
    let deployed_enemy = enemy_values.clone();
    let enemy_reserve_share = enemy_reserve / contested.len() as u32;
    for &route in &contested {
        enemy_values[route] = enemy_values[route].saturating_add(enemy_reserve_share);
    }
    let (own_values, own_reserve) =
        partition_route_and_reserve(map, my_units, &route_fronts, own_capital);
    let budgets = PostureBudgets {
        own: budgets.own.saturating_add(own_reserve),
        enemy: budgets.enemy,
        income: budgets.income,
    };
    let enemy_counts = partitioned_route_counts(map, enemy_units, &anchor_sets);
    let progress = objectives
        .iter()
        .enumerate()
        .map(|(index, objective)| {
            route_progress.get(index).copied().unwrap_or(RouteProgress {
                key: objective.anchor,
                total_targets: 1,
                remaining_targets: 1,
            })
        })
        .collect::<Vec<_>>();
    let cleared = (0..objectives.len())
        .map(|index| {
            contested.contains(&index)
                && is_route_cleared(
                    progress[index],
                    own_values[index],
                    deployed_enemy[index],
                    budgets.income,
                )
        })
        .collect::<Vec<_>>();
    // 地域ごとの得失。自軍が押さえていない地域は、実ターンで最も近い進軍路の目標から
    // 見積もり期間内に届けば、その進軍路で勝ったときに押さえに行ける。自軍が押さえる地域は、
    // 進軍路の守りの地点（目標に最も近い自軍拠点）から見積もり期間内に届けば、その進軍路で
    // 負けたときに敵に届かれる。
    let mut gains = vec![0_u32; objectives.len()];
    let mut losses = vec![0_u32; objectives.len()];
    for region in regions {
        let own = region.holder == RegionHolder::Own;
        let nearest = contested
            .iter()
            .filter_map(|&route| {
                let distance = if own {
                    turns(guards[route]?, region.anchor)
                } else {
                    front_turns(&route_fronts[route], region.anchor, turns)
                };
                distance.map(|distance| (distance, route))
            })
            .min();
        let Some((distance, route)) = nearest else {
            continue;
        };
        if !within_window(Some(distance)) {
            continue;
        }
        let tally = if own { &mut losses } else { &mut gains };
        tally[route] = tally[route].saturating_add(region.properties);
    }
    let mut prospects = (0..objectives.len())
        .map(|index| {
            if !contested.contains(&index) {
                return RouteProspect::default();
            }
            RouteProspect {
                own: own_values[index],
                enemy: enemy_values[index],
                gains: gains[index],
                losses: losses[index],
                capital_turns: enemy_capital
                    .and_then(|capital| front_turns(&route_fronts[index], capital, turns)),
                contact_cap: guards[index].map_or(u32::MAX, |guard| {
                    let mean = raw_enemy_values[index] / enemy_counts[index].max(1);
                    mean.saturating_mul(frontage_width(map, guard, enemy_units, turns))
                }),
                exposed_capital_turns: guards[index]
                    .zip(own_capital)
                    .and_then(|(guard, capital)| turns(guard, capital)),
            }
        })
        .collect::<Vec<_>>();
    // 前手番の主戦場を識別する（固定キー優先、無ければ目標座標で照合）。
    let decided_main = decided.and_then(|decision| {
        decision
            .main_route_key
            .and_then(|key| {
                contested
                    .iter()
                    .find(|&&route| progress[route].key == key)
                    .copied()
            })
            .or_else(|| {
                decision.main.and_then(|anchor| {
                    contested
                        .iter()
                        .find(|&&route| objectives[route].anchor == anchor)
                        .copied()
                })
            })
    });
    let posture = choose_route_posture(&prospects, &contested, &cleared, decided_main, values);
    // 実験用: 主戦場を指定地点に最も近い進軍路へ固定する（OPENWARS_FORCE_MAIN_NEAR=x,y）。
    let posture = match theater
        .map(|plan| (plan.main_near.x, plan.main_near.y))
        .or_else(|| {
            std::env::var("OPENWARS_FORCE_MAIN_NEAR")
                .ok()
                .and_then(|v| {
                    let (x, y) = v.split_once(',')?;
                    Some((x.parse::<usize>().ok()?, y.parse::<usize>().ok()?))
                })
        }) {
        Some((x, y)) => contested
            .iter()
            .copied()
            .filter(|&route| !cleared[route])
            .min_by_key(|&route| {
                let anchor = objectives[route].anchor;
                map.distance(anchor.x, anchor.y, x, y)
            })
            .or(posture),
        None => posture,
    };
    // 戦域計画で `hold_point` に待ち受ける進軍路。
    let hold_route = theater.and_then(|plan| {
        let hold = plan.hold_point?;
        if plan.main_defends {
            return posture;
        }
        contested
            .iter()
            .copied()
            .filter(|route| Some(*route) != posture)
            .min_by_key(|route| {
                let anchor = objectives[*route].anchor;
                (map.distance(anchor.x, anchor.y, hold.x, hold.y), *route)
            })
    });
    // 戦域計画の守りの進軍路は、敵が守りの要衝へ着くまでに自軍の生産が間に合う分だけを
    // 備える。敵の戦力は「生産から要衝へ着くまでの手番＋1」以内に要衝へ届く部隊だけを数え、
    // 前面の幅（contact_cap）では削らない。敵がまだ遠い手番（T1を含む）には何も買わない。
    if theater.is_some()
        && let Some(main) = posture
    {
        for &route in contested.iter().filter(|route| **route != main) {
            // 待ち受ける地点（hold_point）があれば、その地点への敵の到着で測る。
            let guard = if hold_route == Some(route) {
                theater.and_then(|plan| plan.hold_point).or(guards[route])
            } else {
                guards[route]
            };
            let Some(guard) = guard else {
                continue;
            };
            let threat = hold_route_threat(enemy_units, own_capital, guard, enemy_turns, turns);
            enemy_values[route] = threat;
            prospects[route].enemy = threat;
            prospects[route].contact_cap = u32::MAX;
        }
    }
    if std::env::var_os("OPENWARS_CONCENTRATE_DEBUG").is_some() {
        eprintln!(
            "ROUTE_POSTURE cleared={cleared:?} progress={progress:?} deployed_enemy={deployed_enemy:?} income={} chosen={posture:?} enemy_values={enemy_values:?}",
            budgets.income
        );
    }
    // 決めた案を遂行する間は、各進軍路の要衝も維持できる範囲で保つ。
    let decided_orders = decided_main
        .filter(|&route| posture == Some(route))
        .and(decided)
        .map(|decision| decision.orders.as_slice())
        .filter(|orders| orders.len() == contested.len());
    // 掃討の局面（全軍の戦力が敵全軍の SWEEP_RATIO 倍以上）では、全ての進軍路を守りに回さず
    // 攻める。ただし主戦場がある（集中案）間は掃討に入らない（[`sweep_with_main_enabled`]）。
    let sweep = sweep_routes_enabled()
        && (posture.is_none() || sweep_with_main_enabled())
        && overwhelms(my_units, enemy_units);
    let main_defends = theater.is_some_and(|plan| plan.main_defends) && hold_route.is_some();
    // 配分案の戦力で各進軍路の要衝を決める。主戦場が守るときは、待ち受ける地点を主戦場の地点にする
    // （生産・砲台の送り先が翼の向こうへ出ない）。
    let main_anchor = posture.map(|main| {
        if main_defends {
            theater
                .and_then(|plan| plan.hold_point)
                .unwrap_or(objectives[main].anchor)
        } else {
            objectives[main].anchor
        }
    });
    let main_route_key = posture.map(|main| progress[main].key);
    let allocation =
        posture_allocation(posture, &prospects, &contested, &enemy_values, budgets.own);
    let mut economy_anchors = Vec::new();
    let mut orders = Vec::new();
    // 各進軍路が攻め（true）か守り（false）かを先に確定する。
    let local_stance_active = local_stance_enabled();
    let route_attacks = (0..objectives.len())
        .map(|index| {
            if !contested.contains(&index) {
                return false;
            }
            match posture {
                None => true,
                // 主戦場が守る戦域計画では、主戦場は待ち受け、他の進軍路はいる部隊で占領に行く。
                Some(main) if main == index => !main_defends,
                Some(_) if main_defends || theater.is_some_and(|plan| plan.secondary_capture) => {
                    true
                }
                Some(_) => {
                    cleared[index]
                        || sweep
                        || (theater.is_none()
                            && local_stance_active
                            && own_values[index] > enemy_values[index])
                }
            }
        })
        .collect::<Vec<_>>();
    // 各進軍路へ充てたい戦力。今いる位置ではなく、配分案の意図で決める。
    let committed = contested
        .iter()
        .map(|&index| u64::from(own_values[index]).saturating_add(allocation[index]))
        .collect::<Vec<_>>();
    let total = committed.iter().sum::<u64>();
    // 主戦場以外の進軍路へ充てる戦力。
    // - 攻勢を維持する進軍路（クリア済み等）は、既に展開している自軍戦力を引き揚げずにそのまま残す。
    // - 掃討では、今そこにいる敵を押し切る分（または現有戦力）を充てる。
    // - 守りに回る進軍路は、前面で同時に戦える敵と互角の分だけ充て、余剰を主戦場へ回す。
    let secondary = |route: usize| -> u64 {
        if sweep {
            u64::from(enemy_values[route])
                .saturating_mul(SWEEP_MARGIN)
                .max(u64::from(own_values[route]))
                .min(total)
        } else if route_attacks[route] {
            u64::from(own_values[route]).min(total)
        } else {
            u64::from(enemy_values[route])
                .min(u64::from(prospects[route].contact_cap))
                .min(total)
        }
    };
    let intended = |index: usize| -> u64 {
        match posture {
            None => {
                committed[contested
                    .iter()
                    .position(|&route| route == index)
                    .unwrap_or(0)]
            }
            Some(main) if main == index => total.saturating_sub(
                contested
                    .iter()
                    .filter(|&&route| route != main)
                    .map(|&route| secondary(route))
                    .sum::<u64>(),
            ),
            Some(_) => secondary(index),
        }
    };
    // 要衝の候補（自軍拠点とDAG地域の代表点）と、敵味方の到着を比べる進軍路の目標。
    let candidates = own_properties
        .iter()
        .copied()
        .chain(regions.iter().map(|region| region.anchor))
        .collect::<Vec<_>>();
    let contested_anchors = contested
        .iter()
        .map(|&index| objectives[index].anchor)
        .collect::<Vec<_>>();
    let objectives = objectives
        .into_iter()
        .enumerate()
        .map(|(index, objective)| {
            let Some(route) = contested.iter().position(|&candidate| candidate == index) else {
                return objective;
            };
            let force = u32::try_from(intended(index)).unwrap_or(u32::MAX);
            // 決めた案を遂行中なら、要衝と攻守を決めたときのまま保つ。
            // 守りの進軍路に割り当てた戦力節約予算（economy_anchors）も継続して引き継ぐ。
            // 掃討では、主戦場以外の進軍路は毎手番、敵の集まる地域を要衝に決め直す。
            // （主戦場も同じにすると、map_20 の 8 局で T33 の敵の残りが 2.9→4.2 体に増えた。）
            let sweeping_route = sweep && posture.is_some_and(|main| main != index);
            let previous_key = decided_orders.map(|orders| orders[route].key_point);
            let attacks = route_attacks[index];
            if let Some(order) = decided_orders
                .map(|orders| orders[route])
                .filter(|_| !sweeping_route && !attacks)
                .filter(|order| order.defend)
            {
                orders.push(RouteOrder { force, ..order });
                let guarded = defense_objective(objective, order.key_point);
                if posture.is_some_and(|main| main != index) {
                    economy_anchors.push((
                        guarded.anchor,
                        u32::try_from(allocation[index]).unwrap_or(u32::MAX),
                    ));
                }
                return guarded;
            }
            // 敵より先に押さえられる最も前の地点は、守りの要衝、または攻めの集結点にする。
            let key_point = seizable_key_point(
                map,
                route,
                &contested_anchors,
                &candidates,
                my_units,
                enemy_units,
                own_capital,
                turns,
            );
            if attacks {
                let staging = key_point
                    .or_else(|| nearest_own_property(map, own_properties, objective.anchor))
                    .unwrap_or(objective.anchor);
                // 掃討する進軍路の要衝は、進軍路の目標ではなく敵の部隊が集まる地域にする。
                let target = if sweeping_route {
                    sweep_target(
                        map,
                        route,
                        &contested_anchors,
                        regions,
                        enemy_units,
                        previous_key,
                    )
                    .unwrap_or(objective.anchor)
                } else {
                    objective.anchor
                };
                orders.push(RouteOrder {
                    key_point: target,
                    defend: false,
                    staging,
                    force,
                });
                return objective;
            }
            // 守りの要衝は敵より先に押さえられる地点から選ぶ。戦域計画の守りは、
            // 目標に最も近い自軍拠点（翼の都市）で待ち構える。
            let key_point = if theater.is_some() {
                if hold_route == Some(index) {
                    theater.and_then(|plan| plan.hold_point).or(guards[index])
                } else {
                    guards[index]
                }
                .or(key_point)
            } else {
                key_point
            };
            let guarded = match key_point {
                Some(key_point) => defense_objective(objective, key_point),
                None => guard_route(map, objective, own_properties),
            };
            orders.push(RouteOrder {
                key_point: guarded.anchor,
                defend: true,
                staging: guarded.anchor,
                force,
            });
            // 集中案の主戦場以外は戦力節約の守りとし、割り振った互角分だけを使わせる。
            if guarded.kind == OperationKind::Defense && posture.is_some_and(|main| main != index) {
                economy_anchors.push((
                    guarded.anchor,
                    u32::try_from(allocation[index]).unwrap_or(u32::MAX),
                ));
            }
            guarded
        })
        .collect::<Vec<_>>();
    RouteEffortPlan {
        posture: Some(main_anchor),
        main_route_key,
        objectives,
        economy_anchors,
        orders,
    }
}

/// 進軍路ごとに、攻めるか守るかを戦力の見積もりで選ぶ。
///
/// 各進軍路のCapture目標について、目標へ見積もり期間内に届く敵の戦力価値（価格×HP）と、
/// 届く自軍の戦力価値に生産で足せる額（所持金と期間中の収入を進軍路で等分）を加えたものを
/// 比べる。自軍が及ばない進軍路では、取りに行っても保持できないので、その進軍路で目標に
/// 最も近い自軍拠点を守るDefense作戦へ切り替える。守る作戦も保持できるかで生産を決める
/// ため、橋や山の手前で守りに強い兵種（運搬する砲台など）が選ばれる。戦力で上回れば
/// 次の手番から再びCaptureへ戻る。
pub(in crate::ai::v4) fn defend_outmatched_routes(
    map: &Map,
    objectives: Vec<CampaignPlanningObjective>,
    my_units: &[UnitSnapshot],
    enemy_units: &[UnitSnapshot],
    own_properties: &[GridPosition],
    production_budget: u32,
    enemy_production_budget: u32,
) -> Vec<CampaignPlanningObjective> {
    let capture_count = objectives
        .iter()
        .filter(|objective| objective.kind == OperationKind::Capture)
        .count();
    if capture_count == 0 {
        return objectives;
    }
    let budget_share = production_budget / u32::try_from(capture_count).unwrap_or(u32::MAX);
    // 敵も同じ期間に収入で増援を作れるので、見込みの生産額を経路数で割って敵側にも足す。
    let enemy_budget_share =
        enemy_production_budget / u32::try_from(capture_count).unwrap_or(u32::MAX);
    objectives
        .into_iter()
        .map(|objective| {
            if objective.kind != OperationKind::Capture {
                return objective;
            }
            let target = objective.anchor;
            let enemy =
                route_contest_value(map, enemy_units, target).saturating_add(enemy_budget_share);
            let own = route_contest_value(map, my_units, target).saturating_add(budget_share);
            if own >= enemy {
                return objective;
            }
            guard_route(map, objective, own_properties)
        })
        .collect()
}

#[cfg(test)]
mod posture_tests {
    use super::*;

    const VALUES: PostureValues = PostureValues {
        property: 10_000,
        capital: 200_000,
        own_capital: 200_000,
        capturer: 1_000,
    };

    fn budgets(own: u32, enemy: u32) -> PostureBudgets {
        PostureBudgets {
            own,
            enemy,
            income: 0,
        }
    }

    fn route(own: u32, enemy: u32, gains: u32, losses: u32, capital: u32) -> RouteProspect {
        RouteProspect {
            own,
            enemy,
            gains,
            losses,
            capital_turns: Some(capital),
            exposed_capital_turns: None,
            contact_cap: u32::MAX,
        }
    }

    /// 戦域計画の地点指定 `x,y` を読み、形の崩れた指定は捨てる。
    #[test]
    fn theater_point_parses_x_comma_y() {
        assert_eq!(parse_point("24,13"), Some(GridPosition { x: 24, y: 13 }));
        assert_eq!(parse_point(" 2 , 18 "), Some(GridPosition { x: 2, y: 18 }));
        assert_eq!(parse_point("24"), None);
        assert_eq!(parse_point("a,1"), None);
    }

    #[test]
    fn existing_posture_keeps_defense_target_even_with_artillery_on_another_route() {
        let map = Map::new(
            12,
            12,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let point = |x, y| GridPosition { x, y };
        let objective = |anchor| CampaignPlanningObjective {
            island_id: crate::ai::islands::IslandId(0),
            kind: OperationKind::Capture,
            anchor,
            objective_properties: vec![anchor],
            capture_eta: None,
            required_capture_survivors: 1,
            logistics_rank: None,
            forced_target_enemies: HashSet::default(),
            protected_capture_entities: HashSet::default(),
            capture_replacement_pending: false,
            staging_anchor: anchor,
            execution_authorized: true,
        };
        let snapshot = |pos, unit_type| UnitSnapshot {
            entity: None,
            pos,
            stats: UnitStats {
                unit_type,
                cost: 1_000,
                ..UnitStats::mock()
            },
            hp: 100,
            free_cargo: 0,
        };
        let targets = [point(2, 2), point(9, 9)];
        let orders = vec![
            RouteOrder {
                key_point: targets[0],
                staging: targets[0],
                defend: false,
                force: 0,
            },
            RouteOrder {
                key_point: point(8, 8),
                staging: point(8, 8),
                defend: true,
                force: 0,
            },
        ];
        let decided = RoutePostureDecision {
            main: Some(targets[0]),
            main_route_key: None,
            initial_route_targets: HashMap::default(),
            regions: vec![],
            orders: orders.clone(),
        };
        let plan = concentrate_route_efforts(
            &map,
            targets.into_iter().map(objective).collect(),
            &[snapshot(targets[1], UnitType::Artillery)],
            &[
                snapshot(targets[0], UnitType::Infantry),
                snapshot(targets[1], UnitType::Infantry),
            ],
            &[point(7, 7)],
            &[],
            (None, None),
            budgets(0, 0),
            VALUES,
            Some(&decided),
            &[],
            &[],
            &mut |a, b| Some(map.distance(a.x, a.y, b.x, b.y)),
        );
        assert_eq!(plan.posture, Some(Some(targets[0])));
        assert_eq!(plan.orders[1].key_point, orders[1].key_point);
        assert!(plan.orders[1].defend);
    }

    #[test]
    fn a_secondary_route_attacks_when_the_units_already_there_outnumber_the_enemy() {
        // 主戦場は左上の進軍路で、右下の進軍路は守りに回すと決めてある。右下には自軍が
        // 3 両、敵が 1 両いる。主戦場の選択（生産の送り先）は保つが、右下の部隊は守りに
        // 留まらず、その場の戦力で勝てる目標を攻める。
        let map = Map::new(
            12,
            12,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let point = |x, y| GridPosition { x, y };
        let objective = |anchor| CampaignPlanningObjective {
            island_id: crate::ai::islands::IslandId(0),
            kind: OperationKind::Capture,
            anchor,
            objective_properties: vec![anchor],
            capture_eta: None,
            required_capture_survivors: 1,
            logistics_rank: None,
            forced_target_enemies: HashSet::default(),
            protected_capture_entities: HashSet::default(),
            capture_replacement_pending: false,
            staging_anchor: anchor,
            execution_authorized: true,
        };
        let snapshot = |pos| UnitSnapshot {
            entity: None,
            pos,
            stats: UnitStats {
                unit_type: UnitType::MdTank,
                cost: 1_000,
                ..UnitStats::mock()
            },
            hp: 100,
            free_cargo: 0,
        };
        let targets = [point(2, 2), point(9, 9)];
        let decided = RoutePostureDecision {
            main: Some(targets[0]),
            main_route_key: None,
            initial_route_targets: HashMap::default(),
            regions: vec![],
            orders: vec![
                RouteOrder {
                    key_point: targets[0],
                    staging: targets[0],
                    defend: false,
                    force: 0,
                },
                RouteOrder {
                    key_point: point(8, 8),
                    staging: point(8, 8),
                    defend: true,
                    force: 0,
                },
            ],
        };
        let own = [point(8, 9), point(9, 8), point(8, 8)].map(snapshot);
        let plan = concentrate_route_efforts(
            &map,
            targets.into_iter().map(objective).collect(),
            &own,
            &[snapshot(targets[0]), snapshot(targets[1])],
            &[point(7, 7)],
            &[],
            (None, None),
            budgets(0, 0),
            VALUES,
            Some(&decided),
            &[],
            &[],
            &mut |a, b| Some(map.distance(a.x, a.y, b.x, b.y)),
        );
        assert_eq!(plan.posture, Some(Some(targets[0])), "主戦場は保つ");
        assert!(
            !plan.orders[1].defend,
            "その場で勝てる進軍路は守りに留まらない"
        );
        assert_eq!(plan.orders[1].key_point, targets[1]);
    }

    #[test]
    fn initial_route_selection_prefers_higher_visible_value() {
        // 削り合いの将来予測を使わず、取れる拠点・敵首都への近さ・展開戦力が高い方を主戦場に選ぶ。
        let prospects = [route(0, 25_500, 3, 4, 8), route(0, 17_500, 1, 1, 8)];
        assert_eq!(
            choose_route_posture(&prospects, &[0, 1], &[false, false], None, VALUES),
            Some(0)
        );
    }

    #[test]
    fn a_faster_road_to_the_capital_makes_the_better_main_effort() {
        // 戦力と地域が同じなら、敵首都へ早く攻め込める進軍路を主戦場に選ぶ。
        let prospects = [route(0, 30_000, 2, 2, 12), route(0, 30_000, 2, 2, 4)];
        assert_eq!(
            choose_route_posture(&prospects, &[0, 1], &[false, false], None, VALUES),
            Some(1)
        );
    }

    #[test]
    fn spreads_only_when_all_contested_routes_are_cleared() {
        let prospects = [
            route(20_000, 18_000, 1, 1, 8),
            route(20_000, 18_000, 1, 1, 8),
        ];
        assert_eq!(
            choose_route_posture(&prospects, &[0, 1], &[true, false], Some(0), VALUES),
            Some(1)
        );
        assert_eq!(
            choose_route_posture(&prospects, &[0, 1], &[true, true], Some(0), VALUES),
            None
        );
    }

    #[test]
    fn route_cleared_requires_both_properties_and_small_enemy_force() {
        let p_5_of_6 = RouteProgress {
            key: GridPosition { x: 1, y: 1 },
            total_targets: 6,
            remaining_targets: 1,
        };
        let p_4_of_6 = RouteProgress {
            key: GridPosition { x: 1, y: 1 },
            total_targets: 6,
            remaining_targets: 2,
        };
        // 拠点 5/6 かつ残敵 15k (<= 収入30kの半分) かつ自軍 80k >= 4*15k → クリア。
        assert!(is_route_cleared(p_5_of_6, 80_000, 15_000, 30_000));
        // 拠点 5/6 でも残敵が収入の半分を超えればクリアしない。
        assert!(!is_route_cleared(p_5_of_6, 80_000, 20_000, 30_000));
        assert!(!is_route_cleared(p_5_of_6, 40_000, 15_000, 30_000));
        // 残敵が小さくても拠点 4/6 ならクリアしない。
        assert!(!is_route_cleared(p_4_of_6, 80_000, 0, 30_000));
    }

    #[test]
    fn main_route_stays_locked_across_anchor_advances_and_keeps_attacking_after_switch() {
        let map = Map::new(
            20,
            20,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let point = |x, y| GridPosition { x, y };
        let objective = |anchor| CampaignPlanningObjective {
            island_id: crate::ai::islands::IslandId(0),
            kind: OperationKind::Capture,
            anchor,
            objective_properties: vec![anchor],
            capture_eta: None,
            required_capture_survivors: 1,
            logistics_rank: None,
            forced_target_enemies: HashSet::default(),
            protected_capture_entities: HashSet::default(),
            capture_replacement_pending: false,
            staging_anchor: anchor,
            execution_authorized: true,
        };
        let snapshot = |pos, cost| UnitSnapshot {
            entity: None,
            pos,
            stats: UnitStats {
                unit_type: UnitType::MdTank,
                cost,
                max_movement: 6,
                ..UnitStats::mock()
            },
            hp: 100,
            free_cargo: 0,
        };
        let west_key = point(4, 10);
        let north_key = point(16, 4);
        let west_new_anchor = point(5, 8);
        let north_anchor = point(16, 4);
        let enemy_capital = point(10, 2);

        // 1) 西の拠点がまだ 4/6 しか取れていないなら、目標座標が前進しても西を主戦場に保つ。
        let prev = RoutePostureDecision {
            main: Some(point(4, 12)),
            main_route_key: Some(west_key),
            initial_route_targets: HashMap::default(),
            regions: vec![],
            orders: vec![
                RouteOrder {
                    key_point: point(4, 12),
                    staging: point(4, 12),
                    defend: false,
                    force: 0,
                },
                RouteOrder {
                    key_point: point(16, 8),
                    staging: point(16, 8),
                    defend: true,
                    force: 0,
                },
            ],
        };
        let progress_hold = vec![
            RouteProgress {
                key: west_key,
                total_targets: 6,
                remaining_targets: 2,
            },
            RouteProgress {
                key: north_key,
                total_targets: 6,
                remaining_targets: 6,
            },
        ];
        let own = vec![snapshot(point(5, 9), 100_000)];
        let enemies_hold = vec![snapshot(point(16, 4), 30_000), snapshot(point(5, 7), 5_000)];
        let plan_hold = concentrate_route_efforts(
            &map,
            vec![objective(west_new_anchor), objective(north_anchor)],
            &own,
            &enemies_hold,
            &[point(6, 14), point(16, 12)],
            &[],
            (Some(point(10, 18)), Some(enemy_capital)),
            PostureBudgets {
                own: 50_000,
                enemy: 0,
                income: 20_000,
            },
            VALUES,
            Some(&prev),
            &[],
            &progress_hold,
            &mut |a, b| Some(map.distance(a.x, a.y, b.x, b.y) / 3),
        );
        assert_eq!(plan_hold.main_route_key, Some(west_key));
        assert_eq!(plan_hold.posture, Some(Some(west_new_anchor)));
        assert_eq!(plan_hold.orders[0].key_point, west_new_anchor);

        // 2) 西が 5/6 になり、敵首都圏外(距離>3)の西の敵が 10k 以下、敵首都圏内の敵(距離<=3)は大きくても、
        //    西を取り切ったと判定して主戦場を北へ切り替え、かつ西の攻勢は緩めない（defend=false）。
        let progress_clear = vec![
            RouteProgress {
                key: west_key,
                total_targets: 6,
                remaining_targets: 1,
            },
            RouteProgress {
                key: north_key,
                total_targets: 6,
                remaining_targets: 6,
            },
        ];
        let enemies_clear = vec![
            snapshot(point(16, 4), 30_000),
            snapshot(point(5, 7), 10_000),
            snapshot(point(8, 2), 60_000), // 敵首都 (10,2) から距離 2 (<= 3) の敵
        ];
        let plan_switch = concentrate_route_efforts(
            &map,
            vec![objective(west_new_anchor), objective(north_anchor)],
            &own,
            &enemies_clear,
            &[point(6, 14), point(16, 12)],
            &[],
            (Some(point(10, 18)), Some(enemy_capital)),
            PostureBudgets {
                own: 50_000,
                enemy: 0,
                income: 20_000,
            },
            VALUES,
            Some(&prev),
            &[],
            &progress_clear,
            &mut |a, b| Some(map.distance(a.x, a.y, b.x, b.y) / 3),
        );
        assert_eq!(plan_switch.main_route_key, Some(north_key));
        assert_eq!(plan_switch.posture, Some(Some(north_anchor)));
        assert!(
            !plan_switch.orders[0].defend,
            "取り切った西の進軍路も攻めのまま保つ: {:?}",
            plan_switch.orders
        );
        assert!(
            plan_switch.orders[0].force >= 100_000,
            "取り切った西の進軍路は現有戦力を引き揚げない: {:?}",
            plan_switch.orders
        );
    }

    #[test]
    fn a_region_changes_hands_only_when_two_thirds_of_it_is_held() {
        assert_eq!(region_holder(2, 1, 3), RegionHolder::Own);
        assert_eq!(region_holder(1, 1, 3), RegionHolder::Contested);
        assert_eq!(region_holder(0, 2, 3), RegionHolder::Enemy);
        assert_eq!(region_holder(0, 0, 0), RegionHolder::Contested);
    }

    #[test]
    fn decided_posture_preserves_economy_anchors_for_defending_route() {
        let map = Map::new(
            12,
            12,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let point = |x, y| GridPosition { x, y };
        let objective = |anchor| CampaignPlanningObjective {
            island_id: crate::ai::islands::IslandId(0),
            kind: OperationKind::Capture,
            anchor,
            objective_properties: vec![anchor],
            capture_eta: None,
            required_capture_survivors: 1,
            logistics_rank: None,
            forced_target_enemies: HashSet::default(),
            protected_capture_entities: HashSet::default(),
            capture_replacement_pending: false,
            staging_anchor: anchor,
            execution_authorized: true,
        };
        let snapshot = |pos, unit_type| UnitSnapshot {
            entity: None,
            pos,
            stats: UnitStats {
                unit_type,
                cost: 1_000,
                ..UnitStats::mock()
            },
            hp: 100,
            free_cargo: 0,
        };
        let targets = [point(2, 2), point(9, 9)];
        let defense_key = point(8, 8);
        let orders = vec![
            RouteOrder {
                key_point: targets[0],
                staging: targets[0],
                defend: false,
                force: 0,
            },
            RouteOrder {
                key_point: defense_key,
                staging: defense_key,
                defend: true,
                force: 0,
            },
        ];
        let decided = RoutePostureDecision {
            main: Some(targets[0]),
            main_route_key: None,
            initial_route_targets: HashMap::default(),
            regions: vec![],
            orders,
        };
        let plan = concentrate_route_efforts(
            &map,
            targets.into_iter().map(objective).collect(),
            &[],
            &[
                snapshot(targets[0], UnitType::Infantry),
                snapshot(targets[1], UnitType::Infantry),
            ],
            &[point(7, 7)],
            &[],
            (None, None),
            budgets(50_000, 0),
            VALUES,
            Some(&decided),
            &[],
            &[],
            &mut |a, b| Some(map.distance(a.x, a.y, b.x, b.y)),
        );
        assert!(
            plan.economy_anchors
                .iter()
                .any(|(anchor, _)| *anchor == defense_key),
            "継続した決定済み姿勢でも守り側進軍路の economy_anchors を保持する: {:?}",
            plan.economy_anchors
        );
    }

    /// 掃討の試験用: 進軍路の目標 (2,2) と (9,9)、守りと決めた (9,9) 側の要衝 (8,8)。
    fn sweep_case(
        own_count: usize,
        regions: &[RouteRegion],
        enemies: &[GridPosition],
    ) -> RouteEffortPlan {
        let map = Map::new(
            12,
            12,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let point = |x, y| GridPosition { x, y };
        let objective = |anchor| CampaignPlanningObjective {
            island_id: crate::ai::islands::IslandId(0),
            kind: OperationKind::Capture,
            anchor,
            objective_properties: vec![anchor],
            capture_eta: None,
            required_capture_survivors: 1,
            logistics_rank: None,
            forced_target_enemies: HashSet::default(),
            protected_capture_entities: HashSet::default(),
            capture_replacement_pending: false,
            staging_anchor: anchor,
            execution_authorized: true,
        };
        let snapshot = |pos| UnitSnapshot {
            entity: None,
            pos,
            stats: UnitStats {
                unit_type: UnitType::Infantry,
                cost: 1_000,
                ..UnitStats::mock()
            },
            hp: 100,
            free_cargo: 0,
        };
        let targets = [point(2, 2), point(9, 9)];
        let decided = RoutePostureDecision {
            main: Some(targets[0]),
            main_route_key: None,
            initial_route_targets: HashMap::default(),
            regions: vec![],
            orders: vec![
                RouteOrder {
                    key_point: targets[0],
                    staging: targets[0],
                    defend: false,
                    force: 0,
                },
                RouteOrder {
                    key_point: point(8, 8),
                    staging: point(8, 8),
                    defend: true,
                    force: 0,
                },
            ],
        };
        let own = vec![snapshot(point(5, 5)); own_count];
        let enemy_units = enemies.iter().map(|pos| snapshot(*pos)).collect::<Vec<_>>();
        concentrate_route_efforts(
            &map,
            targets.into_iter().map(objective).collect(),
            &own,
            &enemy_units,
            &[point(7, 7)],
            regions,
            (None, None),
            budgets(0, 0),
            VALUES,
            Some(&decided),
            &[],
            &[],
            &mut |a, b| Some(map.distance(a.x, a.y, b.x, b.y)),
        )
    }

    fn enemy_region(x: usize, y: usize) -> RouteRegion {
        RouteRegion {
            anchor: GridPosition { x, y },
            properties: 1,
            holder: RegionHolder::Enemy,
        }
    }

    /// 3倍に届かなければ、決めた守りのまま。
    #[test]
    fn without_overwhelming_force_the_defended_route_stays_defended() {
        let point = |x, y| GridPosition { x, y };
        let enemies = [point(2, 2), point(9, 9), point(10, 11), point(11, 10)];
        let regions = [enemy_region(10, 10), enemy_region(7, 10)];
        let plan = sweep_case(11, &regions, &enemies);
        assert!(plan.orders[1].defend, "{:?}", plan.orders);
        assert_eq!(plan.orders[1].key_point, point(8, 8));
    }

    /// 全軍で敵の3倍以上でも、主戦場がある間は、守りと決めた進軍路は守りのまま
    /// （人間の対局は西の拠点を取り切るまで北東を守りのままにした）。
    #[test]
    fn overwhelming_force_keeps_the_defended_route_while_a_main_effort_is_set() {
        let point = |x, y| GridPosition { x, y };
        let enemies = [point(2, 2), point(9, 9), point(10, 11), point(11, 10)];
        let regions = [enemy_region(10, 10), enemy_region(7, 10)];
        let plan = sweep_case(12, &regions, &enemies);
        assert!(plan.orders[1].defend, "{:?}", plan.orders);
        assert_eq!(plan.orders[1].key_point, point(8, 8));
        assert!(!plan.orders[0].defend, "{:?}", plan.orders);
    }

    /// 掃討する地域は、前の要衝に最大の半分以上の敵が残る間は変えない。
    #[test]
    fn sweep_target_keeps_the_previous_region_while_enough_enemies_remain() {
        let map = Map::new(
            12,
            12,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let point = |x, y| GridPosition { x, y };
        let snapshot = |pos| UnitSnapshot {
            entity: None,
            pos,
            stats: UnitStats {
                cost: 1_000,
                ..UnitStats::mock()
            },
            hp: 100,
            free_cargo: 0,
        };
        let anchors = [point(1, 1), point(10, 10)];
        let regions = [enemy_region(10, 6), enemy_region(6, 10)];
        // (10,6) の周りに2体、(6,10) の周りに1体。
        let enemies = [point(10, 5), point(11, 6), point(6, 11)].map(snapshot);
        let target = |previous| sweep_target(&map, 1, &anchors, &regions, &enemies, previous);
        assert_eq!(target(None), Some(point(10, 6)));
        assert_eq!(target(Some(point(6, 10))), Some(point(6, 10)));
        // 自軍の地域は攻めない。
        let own = [
            enemy_region(10, 6),
            RouteRegion {
                holder: RegionHolder::Own,
                ..enemy_region(6, 10)
            },
        ];
        assert_eq!(
            sweep_target(&map, 1, &anchors, &own, &enemies, Some(point(6, 10))),
            Some(point(10, 6))
        );
    }

    #[test]
    fn enemy_capital_reserve_does_not_bias_posture_away_from_closer_route() {
        // 敵首都が Route 1 側に寄っていて、敵の初期生産ユニットが敵首都周辺に密集していても、
        // それらを Route 1 専用の既展開戦力と誤認して遠回りな Route 0 を選ばないこと。
        let map = Map::new(
            20,
            20,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let point = |x, y| GridPosition { x, y };
        let objective = |anchor| CampaignPlanningObjective {
            island_id: crate::ai::islands::IslandId(0),
            kind: OperationKind::Capture,
            anchor,
            objective_properties: vec![anchor],
            capture_eta: None,
            required_capture_survivors: 1,
            logistics_rank: None,
            forced_target_enemies: HashSet::default(),
            protected_capture_entities: HashSet::default(),
            capture_replacement_pending: false,
            staging_anchor: anchor,
            execution_authorized: true,
        };
        let snapshot = |pos, cost| UnitSnapshot {
            entity: None,
            pos,
            stats: UnitStats {
                unit_type: UnitType::MdTank,
                cost,
                max_movement: 6,
                ..UnitStats::mock()
            },
            hp: 100,
            free_cargo: 0,
        };
        let own_capital = point(18, 18);
        let enemy_capital = point(3, 3);
        let route0_north = point(18, 3);
        let route1_west = point(3, 11);
        let mut enemy_units = vec![snapshot(route0_north, 2_000)];
        for _ in 0..4 {
            enemy_units.push(snapshot(enemy_capital, 18_000));
        }
        let regions = vec![
            RouteRegion {
                anchor: point(17, 6),
                holder: RegionHolder::Own,
                properties: 3,
            },
            RouteRegion {
                anchor: point(4, 14),
                holder: RegionHolder::Enemy,
                properties: 10,
            },
        ];
        let plan = concentrate_route_efforts(
            &map,
            vec![objective(route0_north), objective(route1_west)],
            &[],
            &enemy_units,
            &[point(17, 15), point(13, 17)],
            &regions,
            (Some(own_capital), Some(enemy_capital)),
            budgets(100_000, 70_000),
            VALUES,
            None,
            &[],
            &[],
            &mut |a, b| Some(map.distance(a.x, a.y, b.x, b.y) / 3),
        );
        assert_eq!(
            plan.posture,
            Some(Some(route1_west)),
            "敵首都付近の予備戦力を分離し、敵首都に近く獲得価値の高い Route 1 を主戦場に選ぶ"
        );
    }
    #[test]
    fn route_front_includes_route_properties_the_guard_can_reach() {
        let point = |x, y| GridPosition { x, y };
        let mut turns = |a: GridPosition, b: GridPosition| {
            Some((a.x.abs_diff(b.x) + a.y.abs_diff(b.y)) as u32 / 3)
        };
        let anchor = point(0, 19);
        let guard = point(6, 14);
        let near = point(5, 9); // 守りの地点から 2 手番
        let far = point(5, 0); // 守りの地点から 5 手番（見積もり期間の外）
        let enemy_capital = point(3, 8);
        let front = route_front_points(
            anchor,
            Some(guard),
            &[anchor, near, far, enemy_capital],
            Some(enemy_capital),
            &mut turns,
        );
        assert_eq!(front, vec![anchor, near]);
        // 守りの地点が無ければ目標だけで測る。
        assert_eq!(
            route_front_points(anchor, None, &[near], None, &mut turns),
            vec![anchor]
        );
    }

    #[test]
    fn a_pocket_target_does_not_hide_the_rest_of_the_route() {
        // 西の進軍路の目標（最も手前の未確保拠点）が南西の角の袋地 (0,19) になった盤面。
        // 西には守りの地点 (6,14) から 2 手番の所に拠点の多い地域 (5,9) があり、敵首都にも近い。
        let map = Map::new(
            20,
            20,
            Terrain::Plains,
            crate::resources::GridTopology::Square,
        );
        let point = |x, y| GridPosition { x, y };
        let objective = |anchor| CampaignPlanningObjective {
            island_id: crate::ai::islands::IslandId(0),
            kind: OperationKind::Capture,
            anchor,
            objective_properties: vec![anchor],
            capture_eta: None,
            required_capture_survivors: 1,
            logistics_rank: None,
            forced_target_enemies: HashSet::default(),
            protected_capture_entities: HashSet::default(),
            capture_replacement_pending: false,
            staging_anchor: anchor,
            execution_authorized: true,
        };
        let snapshot = |pos, cost| UnitSnapshot {
            entity: None,
            pos,
            stats: UnitStats {
                unit_type: UnitType::MdTank,
                cost,
                max_movement: 6,
                ..UnitStats::mock()
            },
            hp: 100,
            free_cargo: 0,
        };
        let north = point(17, 4);
        let pocket = point(0, 19);
        let west_city = point(5, 9);
        let enemy_units = vec![
            snapshot(point(16, 4), 60_000),
            snapshot(point(1, 18), 40_000),
        ];
        let own_units = vec![snapshot(point(6, 14), 40_000)];
        let regions = vec![
            RouteRegion {
                anchor: point(17, 3),
                holder: RegionHolder::Enemy,
                properties: 3,
            },
            RouteRegion {
                anchor: pocket,
                holder: RegionHolder::Enemy,
                properties: 1,
            },
            RouteRegion {
                anchor: west_city,
                holder: RegionHolder::Enemy,
                properties: 8,
            },
        ];
        let plan_with = |members: &[Vec<GridPosition>]| {
            concentrate_route_efforts(
                &map,
                vec![objective(north), objective(pocket)],
                &own_units,
                &enemy_units,
                &[point(17, 8), point(6, 14)],
                &regions,
                (None, Some(point(3, 3))),
                budgets(60_000, 0),
                VALUES,
                None,
                members,
                &[],
                &mut |a, b| Some(map.distance(a.x, a.y, b.x, b.y) / 3),
            )
            .posture
        };
        // 目標一つで測ると、西は取れる拠点 1・敵首都まで 6 手番に見え、北へ集中する。
        assert_eq!(plan_with(&[]), Some(Some(north)));
        // 拠点の並び全体で測ると、西は取れる拠点 9・敵首都まで 2 手番になり、西を主戦場に選ぶ。
        assert_eq!(
            plan_with(&[vec![north], vec![pocket, west_city]]),
            Some(Some(pocket)),
            "西の進軍路を袋地の目標一つではなく、守りの地点から届く拠点の並び全体で測る"
        );
    }
}
