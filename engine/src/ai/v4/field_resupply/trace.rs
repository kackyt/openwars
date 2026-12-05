//! 野戦補給の診断トレース（`OPENWARS_TRACE_FIELD_RESUPPLY`、既定では無効）。
//!
//! 「補給の要る部隊がどれだけ居て、なぜ届かないか」を対局後に集計できるよう、
//! 標準エラーへ1行1事実の `key=value` 形式で出す。判断には一切使わない。
//!
//! - `FRS` … 自軍部隊ごとの状態（手番開始時 `START` と、野戦補給の最初の呼び出し時 `INIT`）。
//! - `FRT` … 補給輸送車ごとの状態（同上）。`INIT` では砲台運搬の拘束理由と、野戦補給で使えるか。
//! - `FRA` … 野戦補給の対象ごとの割り当て結果（割り当てた車両と到着見込み、または届かない理由）。
//! - `FRC` … 補給輸送車へ出した命令（野戦補給の全命令と、砲台運搬の Supply 命令）。
use super::{action_for, stop_costs};
use crate::ai::command::AiCommand;
use crate::ai::context::board::{BoardUnit, PlayerBoard};
use crate::ai::v4::artillery_ferry::{
    field_supply_need, is_artillery_carrier, is_ferried_gun, supply_need, travel_costs,
};
use crate::ai::v4::maritime::threat::ThreatMap;
use crate::collections::{HashMap, HashSet};
use crate::components::PlayerId;
use crate::resources::MatchState;
use bevy_ecs::prelude::*;
use std::sync::OnceLock;

/// トレースが有効か。環境変数は1回だけ読む。
pub(crate) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("OPENWARS_TRACE_FIELD_RESUPPLY").is_some())
}

/// 手番開始時の状態を出した手番の記録（トレース有効時だけ挿入する）。
#[derive(Resource)]
struct TurnStartTraced {
    player: PlayerId,
    turn: u32,
}

fn current_turn(world: &World) -> u32 {
    world
        .get_resource::<MatchState>()
        .map_or(0, |state| state.current_turn_number.0)
}

/// 手番の最初の1回だけ、自軍部隊と補給輸送車の状態を出す。
pub(crate) fn turn_start(world: &mut World, player: PlayerId) {
    if !enabled() {
        return;
    }
    let turn = current_turn(world);
    if world
        .get_resource::<TurnStartTraced>()
        .is_some_and(|mark| mark.player == player && mark.turn == turn)
    {
        return;
    }
    world.insert_resource(TurnStartTraced { player, turn });
    let board = PlayerBoard::observe(world, player);
    dump_units(&board, "START", turn, &HashSet::default(), None, &|_| false);
}

/// 対象外の理由（[`field_supply_need`] の判定順と同じ）。対象なら "target"、補給不要なら "no_need"。
fn exclusion(board: &PlayerBoard, unit: &BoardUnit, skip: &HashSet<Entity>) -> &'static str {
    use crate::systems::supply::is_suppliable_unit_type;
    if !unit.is_deployed() {
        "not_deployed"
    } else if unit.action_completed != Some(false) {
        "acted"
    } else if skip.contains(&unit.entity) {
        "skip"
    } else if unit.health.is_none_or(|hp| hp == 0) {
        "dead"
    } else if !is_suppliable_unit_type(unit.stats.unit_type) {
        "not_suppliable"
    } else if is_ferried_gun(&unit.stats) {
        "ferried_gun"
    } else if field_supply_need(board, unit, skip).is_some() {
        "target"
    } else if supply_need(&unit.stats, unit.fuel, unit.ammo).is_some() {
        // 補給は要るが、自軍拠点の上で手番開始補給を受けられる。
        "on_base"
    } else {
        "no_need"
    }
}

/// 自軍拠点の上で手番開始補給を受けられるマスに居るか。
fn on_resupply_base(board: &PlayerBoard, unit: &BoardUnit) -> bool {
    board.properties.iter().any(|property| {
        property.position == unit.position
            && property.owner == Some(board.player)
            && crate::systems::turn_management::can_resupply_on_terrain(
                &board.registry,
                unit.stats.unit_type,
                property.terrain,
            )
    })
}

/// 最も近い敵部隊（地図上に居るもの）までの距離。敵が居なければ u32::MAX。
fn enemy_distance(board: &PlayerBoard, unit: &BoardUnit) -> u32 {
    board
        .units
        .iter()
        .filter(|enemy| enemy.owner != board.player && enemy.is_deployed())
        .map(|enemy| {
            board.map.distance(
                unit.position.x,
                unit.position.y,
                enemy.position.x,
                enemy.position.y,
            )
        })
        .min()
        .unwrap_or(u32::MAX)
}

/// 自軍部隊と補給輸送車の状態を出す。`roles` は INIT のときだけ渡す。
fn dump_units(
    board: &PlayerBoard,
    phase: &str,
    turn: u32,
    skip: &HashSet<Entity>,
    roles: Option<&HashMap<Entity, super::SupplyTruckRole>>,
    eligible: &dyn Fn(&BoardUnit) -> bool,
) {
    let player = board.player.0;
    for unit in board.units.iter().filter(|unit| unit.owner == board.player) {
        let (ammo1, ammo2) = unit.ammo.unwrap_or((0, 0));
        let raw = supply_need(&unit.stats, unit.fuel, unit.ammo);
        eprintln!(
            "FRS {phase} T{turn} P{player} id={} type={:?} pos=({},{}) fuel={}/{} mv={} ammo1={}/{} ammo2={}/{} \
             hp={}/{} acted={} skip={} deployed={} on_base={} need={} raw={} excl={} enemy_d={}",
            unit.entity.to_bits(),
            unit.stats.unit_type,
            unit.position.x,
            unit.position.y,
            unit.fuel.map_or(-1, i64::from),
            unit.stats.max_fuel,
            unit.stats.max_movement,
            ammo1,
            unit.stats.max_ammo1,
            ammo2,
            unit.stats.max_ammo2,
            unit.health.unwrap_or(0),
            unit.max_health.unwrap_or(0),
            unit.action_completed == Some(true),
            skip.contains(&unit.entity),
            unit.is_deployed(),
            on_resupply_base(board, unit),
            need_label(field_supply_need(board, unit, skip)),
            need_label(raw),
            exclusion(board, unit, skip),
            enemy_distance(board, unit),
        );
        if is_artillery_carrier(&unit.stats) && unit.stats.can_supply {
            let cargo = unit
                .cargo
                .map_or("-".to_owned(), |c| format!("{}/{}", c.loaded, c.max));
            let reserved_label = roles.map_or("?", |roles| {
                roles
                    .get(&unit.entity)
                    .map_or("no", |role| role.reserved_label())
            });
            eprintln!(
                "FRT {phase} T{turn} P{player} id={} pos=({},{}) fuel={}/{} acted={} skip={} deployed={} cargo={cargo} \
                 reserved={reserved_label} eligible={} enemy_d={}",
                unit.entity.to_bits(),
                unit.position.x,
                unit.position.y,
                unit.fuel.map_or(-1, i64::from),
                unit.stats.max_fuel,
                unit.action_completed == Some(true),
                skip.contains(&unit.entity),
                unit.is_deployed(),
                eligible(unit),
                enemy_distance(board, unit),
            );
        }
    }
}

fn need_label(need: Option<crate::ai::v4::artillery_ferry::SupplyNeed>) -> &'static str {
    use crate::ai::v4::artillery_ferry::SupplyNeed;
    match need {
        None => "none",
        Some(SupplyNeed::CriticalLowFuel) => "critical_low_fuel",
        Some(SupplyNeed::Critical) => "critical",
        Some(SupplyNeed::LowFuel) => "low_fuel",
    }
}

/// 割り当てに使えない理由（[`action_for`] が None を返した場合の内訳）。
/// - "no_safe_stop": 止まれる安全なマスが1つも無い
/// - "target_mobile": 今手番に届かず、対象が自力で動けるため待機追尾しない
/// - "no_path": 対象の隣まで経路が無い（探索範囲の外を含む）
/// - "low_truck_fuel": 近づく安全なマスはあるが、輸送車の燃料が補給位置まで足りない
/// - "no_safe_progress": 経路はあるが近づける安全なマスが無い
fn infeasible_reason(
    board: &PlayerBoard,
    threat: &ThreatMap<'_>,
    truck: &BoardUnit,
    target: &BoardUnit,
) -> &'static str {
    let occupancy = board.occupancy();
    let current = (truck.position.x, truck.position.y);
    let hp = truck.health.unwrap_or(0);
    let safe = stop_costs(board, &occupancy, truck)
        .into_iter()
        .filter(|(cell, _)| threat.damage_hp(truck, *cell) < hp)
        .collect::<Vec<_>>();
    if safe.is_empty() {
        return "no_safe_stop";
    }
    if target.fuel != Some(0) {
        return "target_mobile";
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
    let Some(&previous) = costs.get(&current) else {
        return "no_path";
    };
    let truck_fuel = truck.fuel.unwrap_or(truck.stats.max_fuel);
    let has_progress = safe
        .iter()
        .any(|(cell, _)| *cell != current && costs.get(cell).is_some_and(|&cost| cost < previous));
    let has_fueled_progress = safe.iter().any(|(cell, step_cost)| {
        *cell != current
            && costs.get(cell).is_some_and(|&cost| {
                cost < previous && step_cost.saturating_add(cost) <= truck_fuel
            })
    });
    if has_progress && !has_fueled_progress {
        return "low_truck_fuel";
    }
    "no_safe_progress"
}

/// 野戦補給の最初の呼び出しで、部隊・輸送車の状態と、対象ごとの割り当て結果を出す。
/// `assignment` は割当を作った場合だけ渡す（対象か車両が無く早期に返った場合は None）。
pub(crate) fn initial(
    board: &PlayerBoard,
    threat: Option<&ThreatMap<'_>>,
    turn: u32,
    skip: &HashSet<Entity>,
    roles: &HashMap<Entity, super::SupplyTruckRole>,
    eligible: &dyn Fn(&BoardUnit) -> bool,
    assignment: Option<&HashMap<Entity, Entity>>,
) {
    let player = board.player.0;
    dump_units(board, "INIT", turn, skip, Some(roles), eligible);
    let trucks = board
        .units
        .iter()
        .filter(|unit| eligible(unit))
        .collect::<Vec<_>>();
    let by_target = assignment
        .map(|targets| {
            targets
                .iter()
                .map(|(truck, target)| (*target, *truck))
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default();
    for target in board
        .units
        .iter()
        .filter(|unit| field_supply_need(board, unit, skip).is_some())
    {
        let nearest = trucks
            .iter()
            .map(|truck| {
                board.map.distance(
                    truck.position.x,
                    truck.position.y,
                    target.position.x,
                    target.position.y,
                )
            })
            .min()
            .map_or(-1, i64::from);
        let Some(threat) = threat else {
            eprintln!(
                "FRA T{turn} P{player} target={} result=unassigned reason=no_candidates eligible_trucks={} nearest_d={nearest}",
                target.entity.to_bits(),
                trucks.len(),
            );
            continue;
        };
        if let Some(truck) = by_target.get(&target.entity) {
            let truck = trucks.iter().find(|unit| unit.entity == *truck);
            let (arrival, kind, d) = truck
                .and_then(|truck| {
                    let (arrival, command) = action_for(board, threat, truck, target)?;
                    let kind = match command {
                        AiCommand::Supply { .. } => "supply",
                        _ => "wait",
                    };
                    let d = board.map.distance(
                        truck.position.x,
                        truck.position.y,
                        target.position.x,
                        target.position.y,
                    );
                    Some((arrival, kind, d))
                })
                .unwrap_or((u32::MAX, "?", u32::MAX));
            eprintln!(
                "FRA T{turn} P{player} target={} result=assigned truck={} arrival={arrival} first={kind} d={d} \
                 eligible_trucks={} nearest_d={nearest}",
                target.entity.to_bits(),
                truck.map_or(0, |truck| truck.entity.to_bits()),
                trucks.len(),
            );
            continue;
        }
        // 割り当てなかった対象: 使える車両ごとに、届く手があったか・無ければその理由を数える。
        let mut feasible = 0u32;
        let mut reasons = HashMap::<&'static str, u32>::default();
        for truck in trucks.iter().filter(|truck| truck.entity != target.entity) {
            if action_for(board, threat, truck, target).is_some() {
                feasible += 1;
            } else {
                *reasons
                    .entry(infeasible_reason(board, threat, truck, target))
                    .or_default() += 1;
            }
        }
        let reason = if trucks.is_empty() {
            "no_eligible_truck"
        } else if feasible > 0 {
            "trucks_taken"
        } else {
            "no_feasible_truck"
        };
        eprintln!(
            "FRA T{turn} P{player} target={} result=unassigned reason={reason} eligible_trucks={} feasible={feasible} \
             no_safe_stop={} no_path={} no_safe_progress={} nearest_d={nearest} target_mobile={} low_truck_fuel={}",
            target.entity.to_bits(),
            trucks.len(),
            reasons.get("no_safe_stop").copied().unwrap_or(0),
            reasons.get("no_path").copied().unwrap_or(0),
            reasons.get("no_safe_progress").copied().unwrap_or(0),
            reasons.get("target_mobile").copied().unwrap_or(0),
            reasons.get("low_truck_fuel").copied().unwrap_or(0),
        );
    }
}

/// 補給輸送車へ出した命令を出す。`via` は "field"（野戦補給）か "ferry"（砲台運搬）。
/// 砲台運搬は Supply 命令だけを出す（補給の回数を数えるため）。
pub(crate) fn command(world: &World, via: &str, entity: Entity, command: &AiCommand) {
    if !enabled() {
        return;
    }
    let target = match command {
        AiCommand::Supply { target_entity, .. } => Some(*target_entity),
        _ if via == "field" => None,
        _ => return,
    };
    let turn = current_turn(world);
    let player = world
        .get::<crate::components::Faction>(entity)
        .map_or(0, |faction| faction.0.0);
    let target_type = target
        .and_then(|target| world.get::<crate::components::UnitStats>(target))
        .map_or("-".to_owned(), |stats| format!("{:?}", stats.unit_type));
    eprintln!(
        "FRC T{turn} P{player} via={via} truck={} target={} target_type={target_type} cmd={command:?}",
        entity.to_bits(),
        target.map_or(0, |target| target.to_bits()),
    );
}

/// 野戦補給の最初の呼び出しで、盤面と拘束理由を求めて [`initial`] を呼ぶ（対象か車両が無く
/// 早期に返る経路用）。ここでの拘束理由の計算は、同じ手番の砲台運搬が既に進軍路の割り当てを
/// 確定させた後なので、判断に影響しない。
pub(crate) fn initial_without_candidates(
    world: &mut World,
    player: PlayerId,
    skip: &HashSet<Entity>,
) {
    if !enabled() {
        return;
    }
    let turn = current_turn(world);
    let artillery_roles = crate::ai::v4::artillery_ferry::carrier_roles(world, player, skip);
    let roles = artillery_roles
        .into_iter()
        .map(|(entity, role)| (entity, super::SupplyTruckRole::from(role)))
        .collect::<HashMap<_, _>>();
    let board = PlayerBoard::observe(world, player);
    let eligible = |unit: &BoardUnit| {
        unit.owner == player
            && unit.is_deployed()
            && is_artillery_carrier(&unit.stats)
            && unit.stats.can_supply
            && unit.action_completed == Some(false)
            && unit.fuel.is_some_and(|fuel| fuel > 0)
            && unit.health.is_some_and(|hp| hp > 0)
            && !skip.contains(&unit.entity)
            && roles
                .get(&unit.entity)
                .is_none_or(|role| !role.is_artillery_task())
    };
    initial(&board, None, turn, skip, &roles, &eligible, None);
}
