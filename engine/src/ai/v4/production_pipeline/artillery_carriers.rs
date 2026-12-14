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
        // 据える置き場所が分かっている砲台（前線編成の主攻）は、置き場所の隣（輸送車が降ろすマス）へ
        // 着く手番で比べる。分からなければ従来どおり作戦地点へ着く手番で比べる。
        let gun_stats = scan
            .available_types
            .iter()
            .find(|(unit_type, _)| *unit_type == gun_type)
            .map(|(_, stats)| stats);
        let mut route =
            state
                .ferried_gun_sites
                .get(&gun_index)
                .zip(gun_stats)
                .map(|(sites, gun)| BoardingRoute {
                    map: &scan.map,
                    master_data: &scan.master_data,
                    player_id: input.player_id,
                    carrier_type,
                    carrier: carrier_stats,
                    gun,
                    drop_stops: sites
                        .iter()
                        .flat_map(|site| scan.map.get_adjacent(site.x, site.y))
                        .collect(),
                    stop_costs: HashMap::default(),
                });
        let best = candidates
            .into_iter()
            .filter_map(|(facility, occupant)| {
                // (据えるまでの手番, 輸送車の道のり)。道のりは同じ手番の中での余裕（味方に道を塞がれても
                // 間に合うか）を比べる細かい差。
                let (arrival, slack_cost) = match route.as_mut() {
                    Some(route) => route.emplacement(facility)?,
                    None => (
                        property_control::capture_arrival_turns(
                            &scan.map,
                            &scan.master_data,
                            (facility.x, facility.y),
                            (anchor.x, anchor.y),
                            carrier_stats.movement_type,
                            carrier_stats.max_movement,
                            carrier_stats.max_fuel,
                            input.player_id,
                            action_turns,
                        )?,
                        0,
                    ),
                };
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
                        slack_cost,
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

/// 砲台を作る施設から、置き場所の隣（輸送車が降ろすマス）までの運び方の見積もり。
///
/// 生産の次の手番、輸送車は砲台の隣のマスへ動いて砲台を乗せる（乗せた手番はもう動けない）。
/// そこで輸送車は運ぶ方向の側の隣へ寄れるので、「砲台の隣のマスのうち、降ろすマスへ最も近いマス」から
/// 次の手番以降に走る。積んだ手番には降ろせないので、走る手番は最低 1。
struct BoardingRoute<'a> {
    map: &'a Map,
    master_data: &'a MasterDataRegistry,
    player_id: PlayerId,
    carrier_type: UnitType,
    carrier: &'a UnitStats,
    gun: &'a UnitStats,
    /// 輸送車が止まって砲台を降ろせるマス（置き場所の隣）。
    drop_stops: HashSet<(usize, usize)>,
    /// 乗せるマスごとの、降ろすマスまでの道のり（届かなければ None）。
    stop_costs: HashMap<(usize, usize), Option<u32>>,
}

impl BoardingRoute<'_> {
    /// `facility` で作った砲台を降ろせるまでの手番（生産の手番から数えて「乗せる 1 手番 + 走る手番」）と、
    /// 輸送車の道のり。砲台が乗れる隣のマスが無い、または降ろすマスへ届かなければ None。
    fn emplacement(&mut self, facility: GridPosition) -> Option<(u32, u32)> {
        let enterable = |cell: (usize, usize), movement_type: MovementType| {
            self.map.get_terrain(cell.0, cell.1).is_some_and(|terrain| {
                crate::systems::movement::get_valid_movement_cost(
                    self.master_data,
                    movement_type,
                    terrain,
                )
                .is_some()
            })
        };
        // 輸送車が止まれて、砲台が1マス動いて乗り込めるマス。
        let boarding = self
            .map
            .get_adjacent(facility.x, facility.y)
            .into_iter()
            .filter(|stop| {
                enterable(*stop, self.carrier.movement_type)
                    && enterable(*stop, self.gun.movement_type)
            })
            .collect::<Vec<_>>();
        let cost = boarding
            .into_iter()
            .filter_map(|stop| self.cost_from(stop))
            .min()?;
        let drive_turns = cost.div_ceil(self.carrier.max_movement.max(1)).max(1);
        Some((1 + drive_turns, cost))
    }

    /// 乗せるマスから、降ろすマスまでの輸送車の道のり（部隊は無視）。
    fn cost_from(&mut self, stop: (usize, usize)) -> Option<u32> {
        if let Some(cost) = self.stop_costs.get(&stop) {
            return *cost;
        }
        let cost = crate::systems::movement::calculate_reachable_tile_costs(
            self.map,
            &HashMap::default(),
            stop,
            self.carrier.movement_type,
            u32::MAX / 2,
            self.carrier.max_fuel.max(1),
            self.player_id,
            self.carrier_type,
            self.master_data,
        )
        .into_iter()
        .filter(|(cell, _)| self.drop_stops.contains(cell))
        .map(|(_, cost)| cost)
        .min();
        self.stop_costs.insert(stop, cost);
        cost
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::v4::maritime::test_support::map_from_rows;
    use crate::resources::master_data::UnitName;

    fn stats(registry: &MasterDataRegistry, unit_type: UnitType) -> UnitStats {
        registry
            .create_unit_stats(&UnitName(unit_type.as_str().to_owned()))
            .unwrap()
    }

    /// 平地 1 マスあたりの輸送車の移動コスト。
    fn plains_cost(registry: &MasterDataRegistry, truck: &UnitStats) -> u32 {
        crate::systems::movement::get_valid_movement_cost(
            registry,
            truck.movement_type,
            Terrain::Plains,
        )
        .unwrap()
    }

    fn route<'a>(
        map: &'a Map,
        registry: &'a MasterDataRegistry,
        truck: &'a UnitStats,
        gun: &'a UnitStats,
        site: GridPosition,
    ) -> BoardingRoute<'a> {
        BoardingRoute {
            map,
            master_data: registry,
            player_id: PlayerId(1),
            carrier_type: UnitType::SupplyTruck,
            carrier: truck,
            gun,
            drop_stops: map.get_adjacent(site.x, site.y).into_iter().collect(),
            stop_costs: HashMap::default(),
        }
    }

    #[test]
    fn boarding_stop_on_the_site_side_shortens_the_drive() {
        let map = map_from_rows(&[
            "....................",
            "....................",
            "....................",
        ]);
        let registry = MasterDataRegistry::load().unwrap();
        let truck = stats(&registry, UnitType::SupplyTruck);
        let gun = stats(&registry, UnitType::Artillery);
        let cost = plains_cost(&registry, &truck);
        let site = GridPosition { x: 12, y: 1 };
        let mut route = route(&map, &registry, &truck, &gun, site);
        // 砲台は (5,1) で生まれ、輸送車は置き場所の側の隣 (6,1) で乗せる。そこから降ろすマス (11,1) まで 5 マス。
        let (turns, drive) = route.emplacement(GridPosition { x: 5, y: 1 }).unwrap();
        assert_eq!(drive, 5 * cost);
        assert_eq!(turns, 1 + (5 * cost).div_ceil(truck.max_movement));
        // 置き場所から遠い施設は、据えるまでの道のりが長い。
        let (far_turns, far_drive) = route.emplacement(GridPosition { x: 0, y: 1 }).unwrap();
        assert_eq!(far_drive, 10 * cost);
        assert!(far_turns >= turns);
    }

    #[test]
    fn a_gun_loaded_beside_the_site_still_unloads_on_the_next_turn() {
        let map = map_from_rows(&[
            "....................",
            "....................",
            "....................",
        ]);
        let registry = MasterDataRegistry::load().unwrap();
        let truck = stats(&registry, UnitType::SupplyTruck);
        let gun = stats(&registry, UnitType::Artillery);
        let site = GridPosition { x: 12, y: 1 };
        let mut route = route(&map, &registry, &truck, &gun, site);
        // 乗せるマス (11,1) がそのまま降ろすマスでも、積んだ手番には降ろせないので 1 手番走る扱い。
        assert_eq!(
            route.emplacement(GridPosition { x: 10, y: 1 }),
            Some((2, 0))
        );
    }

    #[test]
    fn a_facility_without_a_boarding_tile_cannot_emplace() {
        // (1,1) の工場は海に囲まれ、輸送車が隣に止まれない。
        let map = map_from_rows(&["~~~......", "~F~......", "~~~......"]);
        let registry = MasterDataRegistry::load().unwrap();
        let truck = stats(&registry, UnitType::SupplyTruck);
        let gun = stats(&registry, UnitType::Artillery);
        let mut route = route(&map, &registry, &truck, &gun, GridPosition { x: 7, y: 1 });
        assert_eq!(route.emplacement(GridPosition { x: 1, y: 1 }), None);
    }
}
