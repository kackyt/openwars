//! 砲台の運搬（[`crate::ai::v4::artillery_ferry`]）に使う補給輸送車を、砲台の数に合わせて買う。
//!
//! 計画は砲台を「補給輸送車で運ばれる」前提で、輸送車との組の値段で評価して買う。
//! 砲台は工場の上から隣の輸送車へ直接乗るのが最も早いので、この手番に買った砲台には、
//! 組で確保済みの資金で隣の施設に輸送車を付ける。作戦枠の前に呼べば、運ぶ手段の無い
//! 既存の砲台へ残額で輸送車を付ける。

use super::*;
use crate::ai::v4::artillery_ferry::{is_artillery_carrier, is_ferried_gun};

/// 計画が砲台の購入額に上乗せして確保した、補給輸送車の分の資金。
///
/// 計画は砲台を輸送車との組の値段で評価する。発注する命令・traceは兵種ごとの実単価で記録するので、
/// 組の値段が実単価を上回る分（上乗せ）を、輸送車を買うための確保額として取り出す。
pub(super) fn carrier_surcharge(unit_type: UnitType, planned_cost: u32, scan: &BoardScan) -> u32 {
    scan.available_types
        .iter()
        .find(|(candidate, _)| *candidate == unit_type)
        .filter(|(_, stats)| is_ferried_gun(stats))
        .map_or(0, |(_, stats)| planned_cost.saturating_sub(stats.cost))
}

/// 既存の砲台が、防衛副方面（`order.defend == true`）の据え置き防衛砲（輸送車不要）であるか。
///
/// 防衛要衝が全進軍路の中で最も近く、かつ「生産施設上に立っている」または「防衛要衝から最大射程以内」
/// であれば、運搬不要の据え置き防衛砲とみなす。
pub(super) fn is_stationary_defense_gun(scan: &BoardScan, unit: &UnitSnapshot) -> bool {
    if !is_ferried_gun(&unit.stats) {
        return false;
    }
    let Some(posture) = scan.route_posture.as_ref() else {
        return false;
    };
    let Some(nearest) = posture.orders.iter().min_by_key(|o| {
        (
            scan.map
                .distance(unit.pos.x, unit.pos.y, o.key_point.x, o.key_point.y),
            o.key_point.y,
            o.key_point.x,
        )
    }) else {
        return false;
    };
    if !nearest.defend {
        return false;
    }
    let on_facility = scan
        .production_facilities
        .iter()
        .any(|(fac, _)| *fac == unit.pos);
    let within_range = scan.map.distance(
        unit.pos.x,
        unit.pos.y,
        nearest.key_point.x,
        nearest.key_point.y,
    ) <= unit.stats.max_range;
    on_facility || within_range
}

/// 砲台に対して足りない補給輸送車を、残額と空き施設で買う。新しく買う砲台の隣の施設を
/// 優先し、次の手番にすぐ積み込めるようにする。
pub(super) fn allocate_artillery_carriers(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
) {
    let ProductionInputs {
        scan, player_id, ..
    } = *input;
    let Some((carrier_type, carrier_stats)) = scan
        .available_types
        .iter()
        .find(|(_, stats)| is_artillery_carrier(stats))
        .map(|(unit_type, stats)| (*unit_type, stats.clone()))
    else {
        return;
    };
    let is_gun_type = |unit_type: UnitType| {
        scan.available_types
            .iter()
            .any(|(candidate, stats)| *candidate == unit_type && is_ferried_gun(stats))
    };
    // 輸送中の部隊は盤面に居ないので、満載の補給輸送車は砲台も1基数える。
    let carriers = scan
        .my_units
        .iter()
        .filter(|unit| is_artillery_carrier(&unit.stats))
        .collect::<Vec<_>>();
    // 据え置き防衛砲は運搬不要なので、輸送車需要から除外する。
    let guns = scan
        .my_units
        .iter()
        .filter(|unit| is_ferried_gun(&unit.stats) && !is_stationary_defense_gun(scan, unit))
        .map(|unit| unit.pos)
        .collect::<Vec<_>>();
    // 近くに補給輸送車が居ない孤立した砲台（護衛を失って前線に取り残された砲台）。
    let unescorted_guns = scan
        .my_units
        .iter()
        .filter(|unit| {
            is_ferried_gun(&unit.stats)
                && !is_stationary_defense_gun(scan, unit)
                && !carriers
                    .iter()
                    .any(|c| scan.map.distance(c.pos.x, c.pos.y, unit.pos.x, unit.pos.y) <= 2)
        })
        .map(|unit| unit.pos)
        .collect::<Vec<_>>();
    place_new_guns_for_fastest_emplacement(
        input,
        state,
        (carrier_type, &carrier_stats),
        &is_gun_type,
    );
    let new_guns = state
        .commands
        .iter()
        .filter(|planned| is_gun_type(planned.command.unit_type))
        .map(|planned| GridPosition {
            x: planned.command.target_x,
            y: planned.command.target_y,
        })
        .filter(|pos| !state.stationary_defense_guns.contains(pos))
        .collect::<Vec<_>>();
    let new_carriers = state
        .commands
        .iter()
        .filter(|planned| planned.command.unit_type == carrier_type)
        .count();
    let gun_count = guns.len()
        + new_guns.len()
        + carriers
            .iter()
            .filter(|carrier| carrier.free_cargo == 0)
            .count();
    let wanted = gun_count.saturating_sub(carriers.len() + new_carriers);
    if wanted == 0 {
        return;
    }
    let Some((operation_kind, operation_anchor)) = state
        .operations
        .first()
        .map(|operation| (operation.kind, operation.anchor))
    else {
        return;
    };
    for _ in 0..wanted {
        let allocation = &state.allocation;
        // 新しい砲台の隣、なければ既存の砲台に近い空き施設。
        let facility = scan
            .free_facilities
            .iter()
            .filter(|(position, terrain)| {
                !allocation.is_facility_used(position)
                    && scan.can_produce(*terrain, carrier_type)
                    // 最寄り施設を選ぶ前に除外し、別の合法な施設も検討する。
                    && allocation.remaining_funds() >= carrier_stats.cost
            })
            .map(|(position, _)| *position)
            .min_by_key(|position| {
                let to_new = new_guns
                    .iter()
                    .map(|gun| scan.map.distance(position.x, position.y, gun.x, gun.y))
                    .min()
                    .unwrap_or(u32::MAX);
                let to_unescorted = unescorted_guns
                    .iter()
                    .map(|gun| scan.map.distance(position.x, position.y, gun.x, gun.y))
                    .min()
                    .unwrap_or(u32::MAX);
                let to_existing = guns
                    .iter()
                    .map(|gun| scan.map.distance(position.x, position.y, gun.x, gun.y))
                    .min()
                    .unwrap_or(u32::MAX);
                // 今手番に買った砲台の輸送車はその砲台の隣に置き、無ければ孤立した既存の砲台に近い施設を優先。
                let nearest = if !new_guns.is_empty() {
                    to_new
                } else if !unescorted_guns.is_empty() {
                    to_unescorted
                } else {
                    to_existing
                };
                (nearest, position.y, position.x)
            });
        let Some(facility) = facility else {
            return;
        };
        let remaining_funds_before = state.allocation.remaining_funds();
        // 輸送車も実単価で資金と施設を確保する。確保できなければ買わない。
        if state
            .allocation
            .try_claim(facility, carrier_stats.cost, 0)
            .is_err()
        {
            return;
        }
        // 生産traceは購入案と1対1で記録する。補給輸送車はどの作戦の枠でもないので、
        // 最優先の作戦の地点へ記録する。
        state.plan_trace.steps.push(ProductionStepTrace {
            operation_kind,
            operation_anchor,
            slot_kind: SlotKind::Transport,
            deficit_before: 0.0,
            deficit_after: 0.0,
            remaining_funds_before,
            decision: ProductionDecision::ProducedImmediateReinforcement {
                unit_type: carrier_type,
                cost: carrier_stats.cost,
                facility,
            },
        });
        state.commands.push(PlannedProduction {
            command: ProduceUnitCommand {
                player_id,
                target_x: facility.x,
                target_y: facility.y,
                unit_type: carrier_type,
            },
            role: SlotKind::Transport,
            cost: carrier_stats.cost,
            purpose: PurchasePurpose::Mobilization,
            deployment: None,
            capture_intent: None,
        });
    }
}

/// この手番に買う砲台の生産施設を、作戦地点へ据えられるまでの手番が最も早い施設へ移す。
///
/// 砲台は生産の次の手番に隣の補給輸送車へ乗り、輸送車の足で作戦地点まで運ばれる。
/// 前線へ据える手番は、どの施設で作るかと隣に輸送車を作れるかで決まるので、
/// 「輸送車が作戦地点へ着く手番 + 隣に輸送車を作れなければ迎えを待つ1手番」で比べる。
/// 空いている施設へはそのまま移し、他の購入（砲台・輸送車以外）が使う施設とは入れ替える。
fn place_new_guns_for_fastest_emplacement(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
    carrier: (UnitType, &UnitStats),
    is_gun_type: &dyn Fn(UnitType) -> bool,
) {
    let scan = input.scan;
    let (carrier_type, carrier_stats) = carrier;
    let facility_of = |planned: &PlannedProduction| GridPosition {
        x: planned.command.target_x,
        y: planned.command.target_y,
    };
    let terrain_at = |position: GridPosition| {
        scan.production_facilities
            .iter()
            .find(|(facility, _)| *facility == position)
            .map(|(_, terrain)| *terrain)
    };
    // 購入とtraceは1対1で積まれるので、購入の順に作戦地点を引く。
    let anchors = state
        .plan_trace
        .steps
        .iter()
        .filter(|step| {
            matches!(
                step.decision,
                ProductionDecision::Produced { .. }
                    | ProductionDecision::ProducedImmediateReinforcement { .. }
            )
        })
        .map(|step| step.operation_anchor)
        .collect::<Vec<_>>();
    if anchors.len() != state.commands.len() {
        return;
    }
    for (gun_index, &anchor) in anchors.iter().enumerate() {
        let gun_type = state.commands[gun_index].command.unit_type;
        if !is_gun_type(gun_type) {
            continue;
        }
        let current = facility_of(&state.commands[gun_index]);
        if state.stationary_defense_guns.contains(&current) {
            continue;
        }
        // 候補施設と、そこを使っている別の購入（空き施設ならNone）。
        let mut candidates = vec![(current, None)];
        candidates.extend(
            scan.free_facilities
                .iter()
                .filter(|(facility, terrain)| {
                    !state.allocation.is_facility_used(facility)
                        && scan.can_produce(*terrain, gun_type)
                })
                .map(|(facility, _)| (*facility, None)),
        );
        candidates.extend(
            (0..state.commands.len())
                .filter(|other| *other != gun_index)
                .filter(|other| {
                    let planned = &state.commands[*other];
                    let facility = facility_of(planned);
                    !is_gun_type(planned.command.unit_type)
                        && planned.command.unit_type != carrier_type
                        && terrain_at(facility)
                            .is_some_and(|terrain| scan.can_produce(terrain, gun_type))
                        && terrain_at(current).is_some_and(|terrain| {
                            scan.can_produce(terrain, planned.command.unit_type)
                        })
                })
                .map(|other| (facility_of(&state.commands[other]), Some(other))),
        );
        let allocation = &state.allocation;
        let action_turns = &mut state.ctx.action_turns;
        let best = candidates
            .into_iter()
            .filter_map(|(facility, occupant)| {
                let arrival = property_control::capture_arrival_turns(
                    &scan.map,
                    &scan.master_data,
                    (facility.x, facility.y),
                    (anchor.x, anchor.y),
                    carrier_stats.movement_type,
                    carrier_stats.max_movement,
                    carrier_stats.max_fuel,
                    input.player_id,
                    action_turns,
                )?;
                // 移った後に空く施設（空き施設へ移るなら今の施設）も輸送車の生産に使える。
                let vacated = if occupant.is_none() && facility != current {
                    Some(current)
                } else {
                    None
                };
                let truck_beside = scan.free_facilities.iter().any(|(neighbor, terrain)| {
                    (!allocation.is_facility_used(neighbor) || vacated == Some(*neighbor))
                        && *neighbor != facility
                        && scan.can_produce(*terrain, carrier_type)
                        && scan
                            .map
                            .distance(neighbor.x, neighbor.y, facility.x, facility.y)
                            == 1
                });
                let emplaced = arrival.saturating_add(u32::from(!truck_beside));
                let distance = scan
                    .map
                    .distance(facility.x, facility.y, anchor.x, anchor.y);
                // 同じ手番なら今の施設を保ち、無用な入れ替えをしない。
                Some((
                    (
                        emplaced,
                        u32::from(facility != current),
                        distance,
                        facility.y,
                        facility.x,
                    ),
                    facility,
                    occupant,
                ))
            })
            .min_by_key(|(key, _, _)| *key);
        let Some((_, facility, occupant)) = best else {
            continue;
        };
        if facility == current {
            continue;
        }
        match occupant {
            Some(other) => {
                set_facility(&mut state.commands[other], current);
            }
            None => {
                if state.allocation.move_claim(current, facility).is_err() {
                    continue;
                }
            }
        }
        set_facility(&mut state.commands[gun_index], facility);
    }
}

/// 購入の生産施設を書き換える。占領の意図も同じ施設を指す。
fn set_facility(planned: &mut PlannedProduction, facility: GridPosition) {
    planned.command.target_x = facility.x;
    planned.command.target_y = facility.y;
    if let Some(intent) = planned.capture_intent.as_mut() {
        intent.command.target_x = facility.x;
        intent.command.target_y = facility.y;
    }
}
