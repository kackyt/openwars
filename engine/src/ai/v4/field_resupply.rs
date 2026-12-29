//! 野戦で行動不能になった味方への補給。
use crate::ai::command::AiCommand;
use crate::ai::context::board::{BoardUnit, PlayerBoard};
use crate::ai::v4::artillery_ferry::{
    ArtilleryCarrierRole, carrier_roles, field_supply_need, is_artillery_carrier, is_ferried_gun,
    raw_supply_priority, supply_need, supply_priority,
};
use crate::ai::v4::maritime::threat::ThreatMap;
use crate::collections::{HashMap, HashSet};
use crate::components::EntityId;
use crate::components::{
    ActionCompleted, Ammo, Faction, Fuel, GridPosition, Health, PlayerId, Transporting, UnitStats,
};
use crate::resources::{DamageChart, MatchState, Terrain};
use crate::systems::movement::{OccupantInfo, calculate_reachable_tile_costs_and_fuel};
use bevy_ecs::prelude::*;

/// 補給輸送車に手番ごとに割り当てる役割。
///
/// 砲台の輸送・補給（`Artillery*`）を最優先で確保し、その任務を持たない余力車両にだけ
/// 他ユニットへの野戦補給（`FieldResupply`）を割り当てる。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SupplyTruckRole {
    /// 砲台を積載して運搬中。
    ArtilleryLoaded,
    /// 交戦中の砲台に付き添い、補給・撤収に備える。
    ArtilleryTender,
    /// 移動が必要な砲台を迎えに行く。
    ArtilleryMeet,
    /// 砲台運搬に拘束されていない余力車両として野戦補給を担当する。
    FieldResupply { target: Entity },
    /// どの任務にも割り当てられていない待機状態。
    Idle,
}

impl From<ArtilleryCarrierRole> for SupplyTruckRole {
    fn from(role: ArtilleryCarrierRole) -> Self {
        match role {
            ArtilleryCarrierRole::Loaded => Self::ArtilleryLoaded,
            ArtilleryCarrierRole::Tender => Self::ArtilleryTender,
            ArtilleryCarrierRole::Meet => Self::ArtilleryMeet,
        }
    }
}

impl SupplyTruckRole {
    /// 砲台の輸送・補給任務に拘束されているか。
    pub(crate) fn is_artillery_task(self) -> bool {
        matches!(
            self,
            Self::ArtilleryLoaded | Self::ArtilleryTender | Self::ArtilleryMeet
        )
    }

    /// 診断トレース（`FRT`）の `reserved=` 欄に出力するラベル。
    pub(crate) fn reserved_label(self) -> &'static str {
        match self {
            Self::ArtilleryLoaded => ArtilleryCarrierRole::Loaded.trace_label(),
            Self::ArtilleryTender => ArtilleryCarrierRole::Tender.trace_label(),
            Self::ArtilleryMeet => ArtilleryCarrierRole::Meet.trace_label(),
            Self::FieldResupply { .. } | Self::Idle => "no",
        }
    }
}

/// プレイヤーごとの野戦補給の割当履歴。手番内は初回割当を維持し、
/// 次手番では継続中の救出任務を砲台迎え（`Meet`）に奪われないよう参照する。
#[derive(Resource, Default, Clone)]
pub(in crate::ai::v4) struct FieldResupplyAssignments {
    by_player: HashMap<PlayerId, PlayerResupplyAssignments>,
}

#[derive(Clone)]
struct PlayerResupplyAssignments {
    turn: u32,
    /// 今手番でまだ行動していない割当キュー（`prune_assignments` で消化される）。
    targets: HashMap<Entity, Entity>,
    /// 今手番に確定した割当の記録（行動済みになっても消さず、次手番の継続保護に使う）。
    committed: HashMap<Entity, Entity>,
}

/// 記録されている直近の野戦補給割当（輸送車 → 補給対象）を返す。
pub(crate) fn committed_assignments(world: &World, player: PlayerId) -> HashMap<Entity, Entity> {
    world
        .get_resource::<FieldResupplyAssignments>()
        .and_then(|assignments| assignments.by_player.get(&player))
        .map(|entry| entry.committed.clone())
        .unwrap_or_default()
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
    let entry = world
        .get_resource::<FieldResupplyAssignments>()?
        .by_player
        .get(&player)?;
    if entry.turn != turn {
        return None;
    }
    let initial_targets_count = entry.targets.len();
    let invalid = entry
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
    if invalid.is_empty() {
        return Some(initial_targets_count > 0);
    }
    let mut assignments = world.resource_mut::<FieldResupplyAssignments>();
    let targets = &mut assignments
        .by_player
        .get_mut(&player)
        .expect("player entry checked above")
        .targets;
    for truck in invalid {
        targets.remove(&truck);
    }
    Some(!targets.is_empty())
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
        .min_by_key(|(priority, entity)| (*priority, entity.id_bits()));
    match target {
        Some((_, target_entity)) => AiCommand::Supply {
            target_pos,
            target_entity,
        },
        None => AiCommand::Wait { target_pos },
    }
}

/// 野戦補給で経路探索する最大手番数（マップ全体への高コスト探索を防ぐ）。
const MAX_RESUPPLY_SEARCH_TURNS: u32 = 6;

/// 部隊が今手番に停止できる現在地または空きセルと、そこまでの `(移動コスト, 消費燃料)` を返す。
pub(super) fn stop_costs(
    board: &PlayerBoard,
    occupancy: &HashMap<(usize, usize), OccupantInfo>,
    unit: &BoardUnit,
) -> Vec<((usize, usize), u32, u32)> {
    let current = (unit.position.x, unit.position.y);
    calculate_reachable_tile_costs_and_fuel(
        &board.map,
        occupancy,
        current,
        unit.stats.movement_type,
        unit.stats.max_movement,
        unit.fuel.unwrap_or(unit.stats.max_fuel),
        unit.owner,
        unit.stats.unit_type,
        &board.registry,
    )
    .into_iter()
    .filter(|(cell, _)| *cell == current || !occupancy.contains_key(cell))
    .map(|(cell, (cost, fuel_used))| (cell, cost, fuel_used))
    .collect()
}

/// 補給対象の隣接マスから、探索上限手番以内の各セルへの `(移動コスト, 消費燃料)` を求める。
pub(super) fn resupply_route_costs(
    board: &PlayerBoard,
    occupancy: &HashMap<(usize, usize), OccupantInfo>,
    truck: &BoardUnit,
    target: &BoardUnit,
) -> HashMap<(usize, usize), (u32, u32)> {
    let max_search_range = truck
        .stats
        .max_movement
        .saturating_mul(MAX_RESUPPLY_SEARCH_TURNS);
    let mut costs = HashMap::<(usize, usize), (u32, u32)>::default();
    if board.map.distance(
        truck.position.x,
        truck.position.y,
        target.position.x,
        target.position.y,
    ) > max_search_range.saturating_add(1)
    {
        return costs;
    }
    let truck_pos = (truck.position.x, truck.position.y);
    for goal in board
        .map
        .get_adjacent(target.position.x, target.position.y)
        .into_iter()
        .filter(|goal| {
            (*goal == truck_pos || !occupancy.contains_key(goal))
                && board
                    .map
                    .get_terrain(goal.0, goal.1)
                    .and_then(|terrain| {
                        crate::systems::movement::get_valid_movement_cost(
                            &board.registry,
                            truck.stats.movement_type,
                            terrain,
                        )
                    })
                    .is_some()
        })
    {
        for (cell, cost_and_fuel) in calculate_reachable_tile_costs_and_fuel(
            &board.map,
            occupancy,
            goal,
            truck.stats.movement_type,
            max_search_range,
            u32::MAX,
            board.player,
            truck.stats.unit_type,
            &board.registry,
        ) {
            costs
                .entry(cell)
                .and_modify(|old| {
                    if cost_and_fuel < *old {
                        *old = cost_and_fuel;
                    }
                })
                .or_insert(cost_and_fuel);
        }
    }
    costs
}

/// 各補給対象に対して車両が進める安全な手と残り経路を求める。
pub(crate) fn action_for(
    board: &PlayerBoard,
    threat: &ThreatMap<'_>,
    truck: &BoardUnit,
    target: &BoardUnit,
) -> Option<(u32, AiCommand)> {
    let occupancy = board.occupancy();
    action_for_with_occupancy(board, &occupancy, threat, truck, target)
}

/// 呼び出し側で構築済みの `occupancy` を使って補給経路と候補手を求める。
pub(crate) fn action_for_with_occupancy(
    board: &PlayerBoard,
    occupancy: &HashMap<(usize, usize), OccupantInfo>,
    threat: &ThreatMap<'_>,
    truck: &BoardUnit,
    target: &BoardUnit,
) -> Option<(u32, AiCommand)> {
    // 自力で動ける対象は今手番に隣接補給できるときのみ候補とする。
    // どの passable 地形も移動コスト 1 以上のため、距離 max_movement + 1 超なら届かない。
    if target.fuel != Some(0)
        && board.map.distance(
            truck.position.x,
            truck.position.y,
            target.position.x,
            target.position.y,
        ) > truck.stats.max_movement.saturating_add(1)
    {
        return None;
    }
    let current = (truck.position.x, truck.position.y);
    let hp = truck.health.unwrap_or(0);
    let safe = stop_costs(board, occupancy, truck)
        .into_iter()
        .filter_map(|(cell, _, step_fuel)| {
            let damage = threat.damage_hp(truck, cell);
            (damage < hp).then_some((cell, step_fuel, damage))
        })
        .collect::<Vec<_>>();
    if let Some((cell, _, _)) = safe
        .iter()
        .filter(|(cell, _, _)| {
            board
                .map
                .distance(cell.0, cell.1, target.position.x, target.position.y)
                == 1
        })
        .min_by_key(|(cell, _, damage)| (*damage, *cell))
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
    // 今手番に隣接補給できないとき、まだ自力で動ける対象を複数ターンかけて追いかけない。
    if target.fuel != Some(0) {
        return None;
    }
    let truck_fuel = truck.fuel.unwrap_or(truck.stats.max_fuel);
    let costs = resupply_route_costs(board, occupancy, truck, target);
    let (previous_cost, _) = costs.get(&current).copied()?;
    let (cell, remaining, _) = safe
        .into_iter()
        .filter_map(|(cell, step_fuel, damage)| {
            let (cost, route_fuel) = costs.get(&cell).copied()?;
            (cell != current
                && cost < previous_cost
                && step_fuel.saturating_add(route_fuel) <= truck_fuel)
                .then_some((cell, cost, damage))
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
            let mut assignments =
                world.get_resource_or_insert_with(FieldResupplyAssignments::default);
            assignments.by_player.insert(
                player,
                PlayerResupplyAssignments {
                    turn,
                    targets: HashMap::default(),
                    committed: HashMap::default(),
                },
            );
            return None;
        }
        None => {}
    }
    let artillery_roles = carrier_roles(world, player, skip);
    let board = PlayerBoard::observe(world, player);
    let chart = world
        .get_resource::<DamageChart>()
        .cloned()
        .unwrap_or_default();
    let occupancy = board.occupancy();
    let threat = ThreatMap::new(&board, &chart, &occupancy, player);
    let mut truck_roles = board
        .units
        .iter()
        .filter(|unit| {
            unit.owner == player
                && unit.is_deployed()
                && is_artillery_carrier(&unit.stats)
                && unit.stats.can_supply
        })
        .map(|unit| {
            let role = artillery_roles
                .get(&unit.entity)
                .copied()
                .map_or(SupplyTruckRole::Idle, SupplyTruckRole::from);
            (unit.entity, role)
        })
        .collect::<HashMap<_, _>>();
    let eligible_truck = |unit: &BoardUnit| {
        unit.owner == player
            && unit.is_deployed()
            && is_artillery_carrier(&unit.stats)
            && unit.stats.can_supply
            && unit.action_completed == Some(false)
            && unit.fuel.is_some_and(|fuel| fuel > 0)
            && unit.health.is_some_and(|hp| hp > 0)
            && !skip.contains(&unit.entity)
            && !artillery_roles.contains_key(&unit.entity)
    };
    let needs_initial = world
        .get_resource::<FieldResupplyAssignments>()
        .and_then(|assignments| assignments.by_player.get(&player))
        .is_none_or(|entry| entry.turn != turn);
    if needs_initial {
        let prev_targets = committed_assignments(world, player);
        let mut targets = HashMap::default();
        let mut assigned_targets = HashSet::default();
        // 前手番から継続中の燃料0部隊の救出任務を最優先で引き継ぐ（チャタリング防止）。
        let mut prev_pairs = prev_targets.into_iter().collect::<Vec<_>>();
        prev_pairs.sort_unstable_by_key(|(truck, target)| (truck.id_bits(), target.id_bits()));
        for (truck_entity, target_entity) in prev_pairs {
            let Some(truck) = board
                .units
                .iter()
                .find(|unit| unit.entity == truck_entity && eligible_truck(unit))
            else {
                continue;
            };
            let Some(target) = board.units.iter().find(|unit| {
                unit.entity == target_entity
                    && unit.fuel == Some(0)
                    && field_supply_need(&board, unit, skip).is_some()
            }) else {
                continue;
            };
            if action_for_with_occupancy(&board, &occupancy, &threat, truck, target).is_some()
                && !targets.contains_key(&truck.entity)
                && assigned_targets.insert(target.entity)
            {
                targets.insert(truck.entity, target.entity);
                truck_roles.insert(
                    truck.entity,
                    SupplyTruckRole::FieldResupply {
                        target: target.entity,
                    },
                );
            }
        }
        let mut pairs = Vec::new();
        for target in &board.units {
            if assigned_targets.contains(&target.entity) {
                continue;
            }
            let Some(priority) = supply_priority(&board, target, skip) else {
                continue;
            };
            for truck in board.units.iter().filter(|unit| {
                eligible_truck(unit)
                    && unit.entity != target.entity
                    && !targets.contains_key(&unit.entity)
            }) {
                if let Some((arrival, _)) =
                    action_for_with_occupancy(&board, &occupancy, &threat, truck, target)
                {
                    pairs.push((priority, arrival, target.entity, truck.entity));
                }
            }
        }
        pairs.sort_unstable_by_key(|(priority, arrival, target, truck)| {
            (*priority, *arrival, target.id_bits(), truck.id_bits())
        });
        for (_, _, target, truck) in pairs {
            if !targets.contains_key(&truck) && assigned_targets.insert(target) {
                targets.insert(truck, target);
                truck_roles.insert(truck, SupplyTruckRole::FieldResupply { target });
            }
        }
        if trace::enabled() {
            trace::initial(
                &board,
                Some(&threat),
                turn,
                skip,
                &truck_roles,
                &eligible_truck,
                Some(&targets),
            );
        }
        let mut assignments = world.get_resource_or_insert_with(FieldResupplyAssignments::default);
        let committed = targets.clone();
        assignments.by_player.insert(
            player,
            PlayerResupplyAssignments {
                turn,
                targets,
                committed,
            },
        );
    }
    let mut assignments = world.get_resource_mut::<FieldResupplyAssignments>()?;
    let entry = assignments.by_player.get_mut(&player)?;
    entry.targets.retain(|truck, target| {
        board
            .units
            .iter()
            .find(|unit| unit.entity == *truck)
            .is_some_and(eligible_truck)
            && board
                .units
                .iter()
                .find(|unit| unit.entity == *target)
                .is_some_and(|unit| field_supply_need(&board, unit, skip).is_some())
    });
    let mut pairs = entry
        .targets
        .iter()
        .map(|(truck, target)| (*truck, *target))
        .collect::<Vec<_>>();
    pairs.sort_unstable_by_key(|(truck, target)| (truck.id_bits(), target.id_bits()));
    pairs.into_iter().find_map(|(truck, target)| {
        let truck = board.units.iter().find(|unit| unit.entity == truck)?;
        let target = board.units.iter().find(|unit| unit.entity == target)?;
        action_for_with_occupancy(&board, &occupancy, &threat, truck, target).map(|(_, command)| {
            (
                truck.entity,
                ride_along_supply(&board, skip, truck.entity, command),
            )
        })
    })
}

/// 砲台の運搬にも野戦補給の割当にも就いていない補給輸送車の行動（V4）。
///
/// 補給輸送車は攻撃手段を持たないので、通常の戦術（攻撃・占領の部隊）には渡さない。渡すと
/// 戦闘部隊と同じように前へ出され、敵の隣で撃たれる（map_20 の基準 16 局で、輸送車の被弾 89 回の
/// うち 61 回は、直前の手番に通常の戦術が Attack 任務として動かしたものだった）。代わりに補給に回す。
///
/// どちらの場合も、砲台の迎えが要ればすぐ向かえるよう、次の手番に輸送車の移動（地形・敵の ZOC・
/// 占有を含む）1手番分で砲台の乗り込めるマスへ着けるマスに置く。
///
/// 1. 敵の攻撃が届かず砲台の近くのマスから、燃料か弾が減った未行動の味方の隣へ行けるなら、そこで
///    補給する（減った割合の大きい味方、同じなら価値の大きい味方を先に）。
/// 2. 補給できなければ、燃料か弾が減った味方（居なければ直接攻撃の味方）に最も近づけるマスで待つ。
///    敵の攻撃が届かないマスを先に、その中で砲台の近くのマスを先に選ぶ。届かないマスが無ければ
///    撃破されないマスのうち被弾の少ない所を選ぶ。
///
/// 砲台は運搬が補給を決める（弾が尽きてから）ので、ここでは補給しない。自軍の生産施設の上には
/// 止まらない（後続の生産を塞ぐ）。
/// 燃料・HP があり未行動で配置済みの自軍補給輸送車（砲台運搬・補給兼用）が1両でも居るか。
/// 全車が行動済みのステップで重い `carrier_roles` / `PlayerBoard::observe` を避けるために先に調べる。
fn has_unacted_supply_carrier(world: &mut World, player: PlayerId, skip: &HashSet<Entity>) -> bool {
    let mut query = world.query::<(
        Entity,
        &Faction,
        &GridPosition,
        &UnitStats,
        Option<&Transporting>,
        Option<&crate::components::CargoCapacity>,
        &Health,
        &Fuel,
        &ActionCompleted,
    )>();
    query.iter(world).any(
        |(entity, faction, position, stats, transporting, cargo, health, fuel, done)| {
            faction.0 == player
                && position.x < 9999
                && transporting.is_none()
                // 積載中は `carrier_roles` で必ず Loaded に入り、`decide_supply_standby` が除外する。
                && cargo.is_none_or(|capacity| capacity.loaded.is_empty())
                && is_artillery_carrier(stats)
                && stats.can_supply
                && !done.0
                && fuel.current > 0
                && health.current > 0
                && !skip.contains(&entity)
        },
    )
}

pub(crate) fn decide_supply_standby(
    world: &mut World,
    player: PlayerId,
    skip: &HashSet<Entity>,
) -> Option<(Entity, AiCommand)> {
    if !has_unacted_supply_carrier(world, player, skip) {
        let turn = world
            .get_resource::<MatchState>()
            .map_or(0, |state| state.current_turn_number.0);
        crate::ai::v4::artillery_ferry::ensure_gun_routes(world, player, turn);
        return None;
    }
    let artillery_roles = carrier_roles(world, player, skip);
    let board = PlayerBoard::observe(world, player);
    let idle_trucks = {
        let mut trucks = board
            .units
            .iter()
            .filter(|unit| {
                unit.owner == player
                    && unit.is_deployed()
                    && is_artillery_carrier(&unit.stats)
                    && unit.stats.can_supply
                    && unit.action_completed == Some(false)
                    && unit.fuel.is_some_and(|fuel| fuel > 0)
                    && unit.health.is_some_and(|hp| hp > 0)
                    && !skip.contains(&unit.entity)
                    && !artillery_roles.contains_key(&unit.entity)
            })
            .collect::<Vec<_>>();
        trucks.sort_unstable_by_key(|unit| unit.entity.id_bits());
        trucks
    };
    if idle_trucks.is_empty() {
        return None;
    }
    let chart = world
        .get_resource::<DamageChart>()
        .cloned()
        .unwrap_or_default();
    let occupancy = board.occupancy();
    let threat = ThreatMap::new(&board, &chart, &occupancy, player);
    // 補給を受けたい味方: 燃料か弾が最大より減った、補給できる兵種の部隊（砲台・補給輸送車は除く）。
    let needy = board
        .units
        .iter()
        .filter(|unit| {
            unit.owner == player
                && unit.is_deployed()
                && !is_ferried_gun(&unit.stats)
                && !is_artillery_carrier(&unit.stats)
                && crate::systems::supply::is_suppliable_unit_type(unit.stats.unit_type)
                && supply_deficit(unit) > 0
        })
        .collect::<Vec<_>>();
    // 補給が要らないときに寄り添う直接攻撃の味方。
    let direct = board
        .units
        .iter()
        .filter(|unit| {
            unit.owner == player
                && unit.is_deployed()
                && unit.stats.min_range <= 1
                && !crate::ai::v4::rolling_plan::is_non_combat_transport(&unit.stats)
        })
        .collect::<Vec<_>>();
    let own_property_at = |cell: (usize, usize)| {
        board.properties.iter().find(|property| {
            (property.position.x, property.position.y) == cell && property.owner == Some(player)
        })
    };
    let on_own_facility = |cell: (usize, usize)| {
        own_property_at(cell).is_some_and(|property| {
            matches!(
                property.terrain,
                Terrain::Factory | Terrain::Capital | Terrain::Airport | Terrain::Port
            )
        })
    };
    // 居続けると生産が止まるマス。首都の生産範囲にある都市も含む。都市は控える先
    // からは外さず、居続けることだけを避ける（外すと map_47 後攻の戦力差が大きく悪化した）。
    let blocks_production = |cell: (usize, usize)| {
        on_own_facility(cell)
            || own_property_at(cell).is_some_and(|property| board.is_producing(property))
    };
    let map = &board.map;
    // 地図上に居る自軍の砲台が乗り込めるマス（砲台の隣の、砲台が入れる空きマス）。控えている輸送車は、
    // 迎えが要ればすぐ向かえるよう、次の手番にこのどれかへ着ける所に置く。
    let guns = board
        .units
        .iter()
        .filter(|unit| unit.owner == player && unit.is_deployed() && is_ferried_gun(&unit.stats))
        .collect::<Vec<_>>();
    let boarding_cells = guns
        .iter()
        .flat_map(|gun| {
            map.get_adjacent(gun.position.x, gun.position.y)
                .into_iter()
                .filter(|cell| {
                    !occupancy.contains_key(cell)
                        && map.get_terrain(cell.0, cell.1).is_some_and(|terrain| {
                            terrain != Terrain::Sea
                                && crate::systems::movement::get_valid_movement_cost(
                                    &board.registry,
                                    gun.stats.movement_type,
                                    terrain,
                                )
                                .is_some()
                        })
                })
        })
        .collect::<HashSet<_>>();
    for truck in idle_trucks {
        let current = (truck.position.x, truck.position.y);
        let hp = truck.health.unwrap_or(0);
        let mut stops = stop_costs(&board, &occupancy, truck)
            .into_iter()
            .map(|(cell, ..)| (cell, threat.damage_hp(truck, cell)))
            .filter(|(cell, damage)| *damage < hp && (*cell == current || !on_own_facility(*cell)))
            // 自力で先へ進めない輸送車は、突破できる占領役の通り道（行き止まりの入口）で控えない
            .filter(|(cell, _)| {
                !crate::ai::dead_end_passage::is_mouth_for(
                    world,
                    player,
                    &truck.stats,
                    truck.position,
                    *cell,
                )
            })
            .collect::<Vec<_>>();
        // 自軍の生産施設に居れば、外に攻撃の届かないマスがある限り施設を空ける（居座ると生産が止まる）。
        if blocks_production(current)
            && stops
                .iter()
                .any(|(cell, damage)| *cell != current && *damage == 0)
        {
            stops.retain(|(cell, _)| *cell != current);
        }
        // 次の手番に、輸送車の移動（地形・敵の ZOC・占有を含む）1手番分で砲台の乗り込めるマスへ
        // 着けるマスの集合。砲台が居なければどこでもよい。
        let near_gun_stops = stops
            .iter()
            .filter(|(stop, _)| {
                if guns.is_empty() {
                    return true;
                }
                if boarding_cells.is_empty() {
                    return false;
                }
                if boarding_cells.contains(stop) {
                    return true;
                }
                if boarding_cells.iter().all(|&(bx, by)| {
                    map.distance(stop.0, stop.1, bx, by) > truck.stats.max_movement
                }) {
                    return false;
                }
                calculate_reachable_tile_costs_and_fuel(
                    map,
                    &occupancy,
                    *stop,
                    truck.stats.movement_type,
                    truck.stats.max_movement,
                    truck.fuel.unwrap_or(truck.stats.max_fuel),
                    player,
                    truck.stats.unit_type,
                    &board.registry,
                )
                .keys()
                .any(|cell| boarding_cells.contains(cell))
            })
            .map(|(stop, _)| *stop)
            .collect::<HashSet<_>>();
        let near_gun = |cell: (usize, usize)| near_gun_stops.contains(&cell);
        // 1. 敵の攻撃が届かず、砲台の迎えにすぐ向かえるマスから、隣の未行動の味方へ補給する。
        let supply = stops
            .iter()
            .filter(|(cell, damage)| *damage == 0 && near_gun(*cell))
            .flat_map(|&(stop, _)| {
                needy
                    .iter()
                    .filter(move |unit| {
                        unit.entity != truck.entity
                            && unit.action_completed == Some(false)
                            && !skip.contains(&unit.entity)
                            && map.distance(stop.0, stop.1, unit.position.x, unit.position.y) == 1
                    })
                    .map(move |unit| (stop, *unit))
            })
            .max_by_key(|(stop, unit)| {
                (
                    supply_deficit(unit),
                    u64::from(unit.stats.cost) * u64::from(unit.health.unwrap_or(0)),
                    *stop == current,
                    std::cmp::Reverse(*stop),
                )
            });
        if let Some((stop, unit)) = supply {
            return Some((
                truck.entity,
                AiCommand::Supply {
                    target_pos: GridPosition {
                        x: stop.0,
                        y: stop.1,
                    },
                    target_entity: unit.entity,
                },
            ));
        }
        // 2. 補給を受けたい味方（居なければ直接攻撃の味方）へ近づいて待つ。
        let goals = if needy.is_empty() { &direct } else { &needy };
        let to_goal = |cell: (usize, usize)| {
            goals
                .iter()
                .filter(|unit| unit.entity != truck.entity)
                .map(|unit| {
                    board
                        .map
                        .distance(cell.0, cell.1, unit.position.x, unit.position.y)
                })
                .min()
                .unwrap_or(0)
        };
        let Some(&(stop, _)) = stops.iter().min_by_key(|(cell, damage)| {
            (
                *damage > 0,
                !near_gun(*cell),
                to_goal(*cell),
                *damage,
                *cell != current,
                *cell,
            )
        }) else {
            continue;
        };
        return Some((
            truck.entity,
            AiCommand::Wait {
                target_pos: GridPosition {
                    x: stop.0,
                    y: stop.1,
                },
            },
        ));
    }
    None
}

/// 燃料・主武器の弾の、最大からの減り具合（千分率の和）。0 なら補給は要らない。
fn supply_deficit(unit: &BoardUnit) -> u32 {
    let fuel = unit
        .fuel
        .filter(|_| unit.stats.max_fuel > 0)
        .map_or(0, |fuel| {
            unit.stats.max_fuel.saturating_sub(fuel) * 1000 / unit.stats.max_fuel
        });
    let ammo = unit
        .ammo
        .filter(|_| unit.stats.max_ammo1 > 0)
        .map_or(0, |(primary, _)| {
            unit.stats.max_ammo1.saturating_sub(primary) * 1000 / unit.stats.max_ammo1
        });
    fuel + ammo
}

pub(crate) mod trace;

#[cfg(test)]
mod tests;
