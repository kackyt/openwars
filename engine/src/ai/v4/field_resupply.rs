//! 野戦で行動不能になった味方への補給。
use crate::ai::command::AiCommand;
use crate::ai::context::board::{BoardUnit, PlayerBoard};
use crate::ai::v4::artillery_ferry::{
    field_supply_need, is_artillery_carrier, is_ferried_gun, raw_supply_priority,
    reserved_carriers, stops, supply_need, supply_priority, travel_costs,
};
use crate::ai::v4::maritime::threat::ThreatMap;
use crate::collections::{HashMap, HashSet};
use crate::components::{
    ActionCompleted, Ammo, Faction, Fuel, GridPosition, Health, PlayerId, Transporting, UnitStats,
};
use crate::resources::{DamageChart, MatchState};
use bevy_ecs::prelude::*;

/// 手番内は最初に決めた車両と補給対象の対応を維持する。
#[derive(Resource)]
struct FieldResupplyAssignments {
    player: PlayerId,
    turn: u32,
    targets: HashMap<Entity, Entity>,
}

/// 盤面を構築する前に、補給対象と補給車の両方が存在するか調べる。
fn has_candidates(world: &mut World, player: PlayerId, skip: &HashSet<Entity>) -> bool {
    let mut query = world.query::<(
        Entity,
        &Faction,
        &UnitStats,
        &Health,
        &ActionCompleted,
        Option<&Fuel>,
        Option<&Ammo>,
        Option<&Transporting>,
        &GridPosition,
    )>();
    let mut has_target = false;
    let mut has_truck = false;
    for (entity, faction, stats, hp, done, fuel, ammo, transported, pos) in query.iter(world) {
        if faction.0 != player
            || done.0
            || hp.current == 0
            || skip.contains(&entity)
            || transported.is_some()
            || pos.x >= 9999
        {
            continue;
        }
        has_truck |= is_artillery_carrier(stats)
            && stats.can_supply
            && fuel.is_some_and(|fuel| fuel.current > 0);
        has_target |= !is_ferried_gun(stats)
            && crate::systems::supply::is_suppliable_unit_type(stats.unit_type)
            && supply_need(
                stats,
                fuel.map(|fuel| fuel.current),
                ammo.map(|ammo| (ammo.ammo1, ammo.ammo2)),
            )
            .is_some();
        if has_target && has_truck {
            return true;
        }
    }
    false
}

/// 割当先が行動済み・消滅・補給済みなら盤面観測前に解除する。
fn prune_assignments(
    world: &mut World,
    player: PlayerId,
    turn: u32,
    skip: &HashSet<Entity>,
) -> Option<bool> {
    let assignments = world.get_resource::<FieldResupplyAssignments>()?;
    if assignments.player != player || assignments.turn != turn {
        return None;
    }
    let invalid = assignments
        .targets
        .iter()
        .filter_map(|(&truck, &target)| {
            let available = |entity| {
                world.get::<Faction>(entity).is_some_and(|f| f.0 == player)
                    && world
                        .get::<ActionCompleted>(entity)
                        .is_some_and(|done| !done.0)
                    && world.get::<Health>(entity).is_some_and(|hp| hp.current > 0)
                    && !skip.contains(&entity)
            };
            let needed = world.get::<UnitStats>(target).is_some_and(|stats| {
                supply_need(
                    stats,
                    world.get::<Fuel>(target).map(|fuel| fuel.current),
                    world
                        .get::<Ammo>(target)
                        .map(|ammo| (ammo.ammo1, ammo.ammo2)),
                )
                .is_some()
            });
            let truck_fueled = world
                .get::<Fuel>(truck)
                .is_some_and(|fuel| fuel.current > 0);
            (!(available(truck) && available(target) && needed && truck_fueled)).then_some(truck)
        })
        .collect::<Vec<_>>();
    let mut assignments = world.resource_mut::<FieldResupplyAssignments>();
    for truck in invalid {
        assignments.targets.remove(&truck);
    }
    Some(!assignments.targets.is_empty())
}

/// 輸送車が決めた待機先を変えず、隣接する味方へついでに補給する。
pub(crate) fn ride_along_supply(
    board: &PlayerBoard,
    skip: &HashSet<Entity>,
    truck: Entity,
    command: AiCommand,
) -> AiCommand {
    let AiCommand::Wait { target_pos } = command else {
        return command;
    };
    let Some(carrier) = board.units.iter().find(|unit| unit.entity == truck) else {
        return AiCommand::Wait { target_pos };
    };
    if !is_artillery_carrier(&carrier.stats) || !carrier.stats.can_supply {
        return AiCommand::Wait { target_pos };
    }
    let target = board
        .units
        .iter()
        .filter(|unit| {
            unit.entity != truck
                && unit.owner == board.player
                && unit.is_deployed()
                && unit.action_completed == Some(false)
                && !skip.contains(&unit.entity)
                && unit.health.is_some_and(|hp| hp > 0)
                && crate::systems::supply::is_suppliable_unit_type(unit.stats.unit_type)
                && board
                    .map
                    .distance(target_pos.x, target_pos.y, unit.position.x, unit.position.y)
                    == 1
        })
        .filter_map(|unit| raw_supply_priority(unit).map(|priority| (priority, unit.entity)))
        .min();
    match target {
        Some((_, target_entity)) => AiCommand::Supply {
            target_pos,
            target_entity,
        },
        None => AiCommand::Wait { target_pos },
    }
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
    // 一度確定した割当が尽きた手番は、以後盤面を観測しない。
    match prune_assignments(world, player, turn, skip) {
        Some(false) => return None,
        Some(true) => {}
        None if !has_candidates(world, player, skip) => {
            // 診断（既定では無効）: 対象か車両が無い手番も、部隊の状態を残す。
            trace::initial_without_candidates(world, player, skip);
            world.insert_resource(FieldResupplyAssignments {
                player,
                turn,
                targets: HashMap::default(),
            });
            return None;
        }
        None => {}
    }
    let reserved = reserved_carriers(world, player, skip);
    // 診断（既定では無効）: 拘束理由は割当を作る最初の呼び出しでだけ求める。
    let trace_reasons = (trace::enabled()
        && world
            .get_resource::<FieldResupplyAssignments>()
            .is_none_or(|assignments| assignments.player != player || assignments.turn != turn))
    .then(|| crate::ai::v4::artillery_ferry::reserved_carrier_reasons(world, player, skip));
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
            let Some(priority) = supply_priority(&board, target, skip) else {
                continue;
            };
            for truck in board
                .units
                .iter()
                .filter(|unit| eligible_truck(unit) && unit.entity != target.entity)
            {
                if let Some((arrival, _)) = action_for(&board, &threat, truck, target) {
                    pairs.push((priority, arrival, target.entity, truck.entity));
                }
            }
        }
        pairs.sort_unstable();
        let mut targets = HashMap::default();
        let mut assigned_targets = HashSet::default();
        for (_, _, target, truck) in pairs {
            if !targets.contains_key(&truck) && assigned_targets.insert(target) {
                targets.insert(truck, target);
            }
        }
        if let Some(reasons) = &trace_reasons {
            trace::initial(
                &board,
                Some(&threat),
                turn,
                skip,
                reasons,
                &eligible_truck,
                Some(&targets),
            );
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
        action_for(&board, &threat, truck, target).map(|(_, command)| {
            (
                truck.entity,
                ride_along_supply(&board, skip, truck.entity, command),
            )
        })
    })
}

pub(crate) mod trace;

#[cfg(test)]
mod tests;
