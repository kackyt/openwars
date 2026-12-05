//! 野戦で行動不能になった味方への補給。
use crate::ai::command::AiCommand;
use crate::ai::context::board::{BoardUnit, PlayerBoard};
use crate::ai::v4::artillery_ferry::{
    field_supply_need, is_artillery_carrier, reserved_carriers, stops, travel_costs,
};
use crate::ai::v4::maritime::threat::ThreatMap;
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, Health, PlayerId};
use crate::resources::{DamageChart, MatchState};
use bevy_ecs::prelude::*;
use std::cmp::Reverse;

/// 手番内は最初に決めた車両と補給対象の対応を維持する。
#[derive(Resource)]
struct FieldResupplyAssignments {
    player: PlayerId,
    turn: u32,
    targets: HashMap<Entity, Entity>,
}

/// 各補給対象に対して車両が進める安全な手と残り経路を求める。
fn action_for(
    board: &PlayerBoard,
    threat: &ThreatMap<'_>,
    truck: &BoardUnit,
    target: &BoardUnit,
) -> Option<(u32, AiCommand)> {
    let occupancy = board.occupancy();
    let current = (truck.position.x, truck.position.y);
    let hp = truck.health.unwrap_or(0);
    let safe = stops(board, &occupancy, truck)
        .into_iter()
        .filter_map(|cell| {
            let damage = threat.damage_hp(truck, cell);
            (damage < hp).then_some((cell, damage))
        })
        .collect::<Vec<_>>();
    if let Some((cell, _)) = safe
        .iter()
        .filter(|(cell, _)| {
            board
                .map
                .distance(cell.0, cell.1, target.position.x, target.position.y)
                == 1
        })
        .min_by_key(|(cell, damage)| (*damage, *cell))
    {
        return Some((
            0,
            AiCommand::Supply {
                target_pos: GridPosition {
                    x: cell.0,
                    y: cell.1,
                },
                target_entity: target.entity,
            },
        ));
    }
    let mut costs = HashMap::<(usize, usize), u32>::default();
    for goal in board.map.get_adjacent(target.position.x, target.position.y) {
        for (cell, cost) in travel_costs(board, &occupancy, truck, goal) {
            costs
                .entry(cell)
                .and_modify(|old| *old = (*old).min(cost))
                .or_insert(cost);
        }
    }
    let previous = costs.get(&current).copied().unwrap_or(u32::MAX);
    let (cell, remaining, _) = safe
        .into_iter()
        .filter_map(|(cell, damage)| {
            let cost = costs.get(&cell).copied()?;
            (cell != current && cost < previous).then_some((cell, cost, damage))
        })
        .min_by_key(|(cell, cost, damage)| (*cost, *damage, *cell))?;
    Some((
        remaining.div_ceil(truck.stats.max_movement.max(1)) + 1,
        AiCommand::Wait {
            target_pos: GridPosition {
                x: cell.0,
                y: cell.1,
            },
        },
    ))
}

/// 砲台運搬に拘束されない輸送車を、消耗した味方へ派遣する。
pub(crate) fn decide_field_resupply(
    world: &mut World,
    player: PlayerId,
    skip: &HashSet<Entity>,
) -> Option<(Entity, AiCommand)> {
    let turn = world
        .get_resource::<MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    let reserved = reserved_carriers(world, player, skip);
    let board = PlayerBoard::observe(world, player);
    let chart = world
        .get_resource::<DamageChart>()
        .cloned()
        .unwrap_or_default();
    let occupancy = board.occupancy();
    let threat = ThreatMap::new(&board, &chart, &occupancy, player);
    let eligible_truck = |unit: &BoardUnit| {
        unit.owner == player
            && unit.is_deployed()
            && is_artillery_carrier(&unit.stats)
            && unit.stats.can_supply
            && unit.action_completed == Some(false)
            && unit.fuel.is_some_and(|fuel| fuel > 0)
            && unit.health.is_some_and(|hp| hp > 0)
            && !skip.contains(&unit.entity)
            && !reserved.contains(&unit.entity)
    };
    let needs_initial = world
        .get_resource::<FieldResupplyAssignments>()
        .is_none_or(|assignments| assignments.player != player || assignments.turn != turn);
    if needs_initial {
        let mut pairs = Vec::new();
        for target in &board.units {
            let Some(need) = field_supply_need(&board, target, skip) else {
                continue;
            };
            let hp = world.get::<Health>(target.entity);
            let value = hp.map_or(0, |hp| {
                u64::from(target.stats.cost) * u64::from(hp.current) / u64::from(hp.max.max(1))
            });
            for truck in board
                .units
                .iter()
                .filter(|unit| eligible_truck(unit) && unit.entity != target.entity)
            {
                if let Some((arrival, _)) = action_for(&board, &threat, truck, target) {
                    pairs.push((need, Reverse(value), arrival, target.entity, truck.entity));
                }
            }
        }
        pairs.sort_unstable();
        let mut targets = HashMap::default();
        let mut assigned_targets = HashSet::default();
        for (_, _, _, target, truck) in pairs {
            if !targets.contains_key(&truck) && assigned_targets.insert(target) {
                targets.insert(truck, target);
            }
        }
        world.insert_resource(FieldResupplyAssignments {
            player,
            turn,
            targets,
        });
    }
    let mut assignments = world.get_resource_mut::<FieldResupplyAssignments>()?;
    assignments.targets.retain(|truck, target| {
        board
            .units
            .iter()
            .find(|unit| unit.entity == *truck)
            .is_some_and(&eligible_truck)
            && board
                .units
                .iter()
                .find(|unit| unit.entity == *target)
                .is_some_and(|unit| field_supply_need(&board, unit, skip).is_some())
    });
    let mut pairs = assignments
        .targets
        .iter()
        .map(|(truck, target)| (*truck, *target))
        .collect::<Vec<_>>();
    pairs.sort_unstable();
    pairs.into_iter().find_map(|(truck, target)| {
        let truck = board.units.iter().find(|unit| unit.entity == truck)?;
        let target = board.units.iter().find(|unit| unit.entity == target)?;
        action_for(&board, &threat, truck, target).map(|(_, command)| (truck.entity, command))
    })
}

#[cfg(test)]
mod tests;
