use super::*;
use crate::ai::v4::test_support::{flat_map, pos, stats};

/// 盤面のユニット 1 体分。
fn unit(unit_type: UnitType, cost: u32, x: usize) -> UnitSnapshot {
    UnitSnapshot {
        entity: None,
        pos: pos(x, 0),
        stats: stats(unit_type, cost),
        hp: 100,
        free_cargo: 0,
    }
}

/// 移動力を持たせた諸元（移動力 0 の諸元は輸送車で運ぶ砲とみなされるため）。
fn mobile(unit_type: UnitType, cost: u32, max_movement: u32) -> (UnitType, UnitStats) {
    (
        unit_type,
        UnitStats {
            max_movement,
            ..stats(unit_type, cost)
        },
    )
}

#[test]
fn the_gun_is_a_ferried_gun_that_hurts_the_enemies_on_the_board() {
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Tank, 90);
    chart.insert_damage(UnitType::HeavySpGun, UnitType::Tank, 90);
    let enemies = [unit(UnitType::Tank, 6_000, 0)];
    let available = [
        (UnitType::Artillery, stats(UnitType::Artillery, 20_000)),
        // 自分で動ける砲は輸送車で運ぶ砲ではない。
        mobile(UnitType::HeavySpGun, 16_500, 4),
    ];

    let (gun, _) = pick_gun(&available, &chart, &enemies).unwrap();
    assert_eq!(gun, UnitType::Artillery);
    // 今いる敵へ打撃を与えられなければ買わない。
    let infantry_only = [unit(UnitType::Infantry, 1_000, 0)];
    assert!(pick_gun(&available, &chart, &infantry_only).is_none());
}

/// 横 1 列の盤面。`row` の各文字が 1 マスの地形（C 首都、F 工場、A 空港、P 港、~ 海、. 平地）。
fn row_map(row: &str) -> Map {
    let tiles = row
        .chars()
        .map(|tile| match tile {
            'C' => Terrain::Capital,
            'F' => Terrain::Factory,
            'A' => Terrain::Airport,
            'P' => Terrain::Port,
            '~' => Terrain::Sea,
            _ => Terrain::Plains,
        })
        .collect::<Vec<_>>();
    Map {
        width: tiles.len(),
        height: 1,
        tiles,
        topology: crate::resources::GridTopology::Square,
    }
}

#[test]
fn a_board_with_an_airport_or_a_port_is_not_a_ground_only_board() {
    let master_data = MasterDataRegistry::load().unwrap();
    assert!(only_ground_units_producible(
        &row_map("CF....FC"),
        &master_data
    ));
    // 空港があれば航空部隊、港があれば艦船を作れる。
    assert!(!only_ground_units_producible(
        &row_map("CF..A.FC"),
        &master_data
    ));
    assert!(!only_ground_units_producible(
        &row_map("CF..P.FC"),
        &master_data
    ));
}

#[test]
fn enemy_capitals_across_the_sea_are_not_reachable_by_ground() {
    let master_data = MasterDataRegistry::load().unwrap();
    let infantry = UnitStats {
        max_movement: 3,
        can_capture: true,
        ..stats(UnitType::Infantry, 1_000)
    };
    let reachable = |row: &str| {
        enemy_capitals_reachable_by_ground(
            &row_map(row),
            &master_data,
            pos(0, 0),
            &infantry,
            PlayerId(1),
            &mut ActionTurnDistanceCache::default(),
        )
    };

    assert!(reachable("C......C"));
    assert!(!reachable("C...~~.C"));
    // 他の首都が無い盤面では、主戦場へ着けるとはみなさない。
    assert!(!reachable("C......."));
}

#[test]
fn saving_requires_a_reason_to_prioritize_fire_support() {
    // 砲台の組 23,500。手元 15,000、次の手番の収入 19,000 なら、次の手番に買える。
    let needed = 23_500;
    assert!(saves_for_gun(true, true, 15_000, 19_000, needed));
    // 支援を急ぐ理由がなければ、この手番は前で受け止める部隊を買う。
    assert!(!saves_for_gun(false, true, 15_000, 19_000, needed));
}

#[test]
fn a_gun_is_not_saved_for_when_it_is_affordable_now_or_out_of_reach_next_turn() {
    let needed = 23_500;
    // 今買える手番は貯めない（そのまま買う）。
    assert!(!saves_for_gun(true, true, 23_500, 19_000, needed));
    // 次の手番の収入でも届かないなら、何手番も前線へ送れなくなるので貯めない。
    assert!(!saves_for_gun(true, true, 4_000, 19_000, needed));
    // 部隊を 1 つも持たずに手番を終えると全滅で負けるので貯めない。
    assert!(!saves_for_gun(true, false, 15_000, 19_000, needed));
}

#[test]
fn the_main_front_is_fixed_only_when_the_route_posture_decides_it() {
    use crate::ai::v4::capital_route::force_demand::{RouteOrder, RoutePostureDecision};
    use crate::ai::v4::operation::OperationSlots;
    use crate::ai::v4::test_support::{multi_factory_scan, operation};

    let mut defense = operation(
        OperationKind::Defense,
        OperationSlots::default(),
        OperationSlots::default(),
    );
    defense.anchor = pos(3, 3);
    let operations = [defense];

    // 進軍路の判断が無い盤面では、最優先の作戦の地点（守る拠点）を主戦場にし、決まっていない扱い。
    let mut scan = multi_factory_scan();
    scan.route_posture = None;
    assert_eq!(
        main_front_anchor(&scan, &operations),
        Some(MainFront {
            anchor: pos(3, 3),
            fixed: false
        })
    );

    // 進軍路の判断が主戦場を決めていれば、その地点で決まった扱い。
    let posture = |main, orders| RoutePostureDecision {
        main,
        main_route_key: None,
        initial_route_targets: Default::default(),
        regions: Vec::new(),
        orders,
    };
    scan.route_posture = Some(posture(Some(pos(7, 1)), Vec::new()));
    assert_eq!(
        main_front_anchor(&scan, &operations),
        Some(MainFront {
            anchor: pos(7, 1),
            fixed: true
        })
    );

    // 主戦場が無くても、攻める進軍路の要衝があれば、その地点で決まった扱い。守る要衝は使わない。
    let order = |key_point, defend| RouteOrder {
        key_point,
        defend,
        staging: key_point,
        force: 0,
    };
    scan.route_posture = Some(posture(
        None,
        vec![order(pos(2, 5), true), order(pos(6, 4), false)],
    ));
    assert_eq!(
        main_front_anchor(&scan, &operations),
        Some(MainFront {
            anchor: pos(6, 4),
            fixed: true
        })
    );
}

#[test]
fn income_changes_within_one_city_keep_the_previous_decision() {
    let mut previous = None;
    for (income, expected) in [
        (23_000, true),
        (24_000, true),
        (23_000, true),
        (25_000, false),
        (23_000, false),
        (24_000, false),
        (22_000, true),
    ] {
        let shortfall = income_shortfall(previous, income, 23_500, 1_000);
        assert_eq!(shortfall, expected, "income={income}");
        previous = Some(shortfall);
    }
    assert!(!income_shortfall(None, 23_500, 23_500, 1_000));
    assert!(!income_shortfall(Some(true), 24_500, 23_500, 1_000));
    assert!(!income_shortfall(Some(false), 22_500, 23_500, 1_000));
}

#[test]
fn mobile_force_checks_ownership_majority_and_each_players_income() {
    use crate::ai::v4::test_support::multi_factory_scan;
    let mut scan = multi_factory_scan();
    scan.available_types.extend([
        mobile(UnitType::Artillery, 20_000, 1),
        mobile(UnitType::SupplyTruck, 3_500, 5),
    ]);
    scan.my_income = 24_000;
    // 標準の盤面走査では敵所有と中立の両方が open_properties に残る。
    scan.neutral_properties.clear();
    let mut occupied = unified_production::UnifiedBoardExtras::default();
    occupied.enemy_properties.push((pos(6, 2), Terrain::City));
    let input = ProductionInputs {
        policy: ProductionPolicy::Standard,
        scan: &scan,
        player_id: PlayerId(1),
        allow_structural_slots: true,
        committed_combat_assignments: &HashMap::default(),
        advancing_route_entities: &AdvancingCapitalRouteEntities::default(),
        turn: 1,
        unified_capture_extras: Some(&occupied),
    };
    let mut registry = V4RollingPlanRegistry::default();
    registry.front_income_shortfall.insert(PlayerId(2), true);
    let mut enemies = [
        unit(UnitType::Infantry, 1_000, 2),
        unit(UnitType::Tank, 6_000, 3),
    ];
    enemies[0].stats.can_capture = true;
    enemies[1].stats.can_capture = false;
    assert!(!use_mobile_force(
        &input,
        &mut registry,
        false,
        &enemies[..1]
    ));
    let second = ProductionInputs {
        player_id: PlayerId(2),
        ..input
    };
    assert!(use_mobile_force(
        &second,
        &mut registry,
        false,
        &enemies[..1]
    ));
    let neutral = ProductionInputs {
        unified_capture_extras: Some(&unified_production::UnifiedBoardExtras::default()),
        ..input
    };
    assert!(use_mobile_force(
        &neutral,
        &mut registry,
        false,
        &enemies[..1]
    ));
    assert!(!use_mobile_force(
        &neutral,
        &mut registry,
        true,
        &enemies[..1]
    ));
    assert!(!use_mobile_force(&neutral, &mut registry, false, &enemies));
}

/// 砲台がまだ無い段階で、配置予定地までに間に合う前衛を一緒に確保する。
/// 必要数先行の購入を試す盤面（横 20 × 縦 3 の平地）。
/// - 自軍首都 (0,1)、工場は x=1..3 の 9 基（資金が購入の上限になる）。敵首都 (19,1)。
/// - 主戦場 (8,1)。敵の戦車（移動力 5）は (18,1) で、主戦場の周り（半径 3）のどのマスからも
///   射程（最大 6）の外にいるが、2 手番で接触地点へ来る。
/// - 進軍路の幅は 3 なので、前衛の必要数は 4。
fn need_first_scan() -> BoardScan {
    use crate::ai::v4::capital_route::force_demand::RoutePostureDecision;
    use UnitType::{Artillery, Recon, SupplyTruck, Tank};
    let mut scan = crate::ai::v4::test_support::multi_factory_scan();
    let mut map = flat_map(20, 3);
    map.tiles[20] = Terrain::Capital;
    map.tiles[20 + 19] = Terrain::Capital;
    scan.map = map.into();
    scan.capital_position = Some(pos(0, 1));
    scan.my_income = 10_000;
    scan.free_facilities = (1..=3)
        .flat_map(|x| (0..3).map(move |y| (pos(x, y), Terrain::Factory)))
        .collect();
    scan.production_facilities.clone_from(&scan.free_facilities);
    scan.route_posture = Some(RoutePostureDecision {
        main: Some(pos(8, 1)),
        main_route_key: None,
        initial_route_targets: Default::default(),
        regions: vec![],
        orders: vec![],
    });
    let mut chart = DamageChart::new();
    chart.insert_damage(Artillery, Tank, 90);
    chart.insert_damage(Recon, Tank, 20);
    chart.insert_damage(Tank, Tank, 60);
    chart.insert_damage(Tank, Artillery, 70);
    scan.damage_chart = chart.into();
    let master = |unit_type: UnitType| {
        scan.master_data
            .create_unit_stats(&crate::resources::master_data::UnitName(
                unit_type.as_str().to_owned(),
            ))
            .unwrap()
    };
    let (gun, truck, recon, tank) = (
        master(Artillery),
        master(SupplyTruck),
        master(Recon),
        master(Tank),
    );
    scan.available_types
        .extend([(Artillery, gun), (SupplyTruck, truck), (Recon, recon)]);
    let mut enemy = unit(Tank, 7_000, 18);
    enemy.pos = pos(18, 1);
    enemy.stats = tank;
    enemy.stats.cost = 7_000;
    enemy.stats.max_movement = 5;
    scan.enemy_units = vec![enemy];
    scan
}

/// 主戦場の手前に立つ自軍の軽歩兵 `count` 体（x=6.. に縦 3 列で並べる）。
fn screens(count: usize) -> Vec<UnitSnapshot> {
    (0..count)
        .map(|index| {
            let mut guard = unit(UnitType::Infantry, 1_000, 6);
            guard.pos = pos(6 + index / 3, index % 3);
            guard.stats.max_movement = 3;
            guard.stats.can_capture = true;
            guard
        })
        .collect()
}

/// 主戦場の手前に立つ自軍の装甲車 `count` 両（x=4.. に縦 3 列で並べる）。
fn recons(scan: &BoardScan, count: usize) -> Vec<UnitSnapshot> {
    let recon_stats = scan
        .available_types
        .iter()
        .find(|(kind, _)| *kind == UnitType::Recon)
        .unwrap()
        .1
        .clone();
    (0..count)
        .map(|index| {
            let mut recon = unit(UnitType::Recon, 4_200, 4);
            recon.pos = pos(4 + index / 3, index % 3);
            recon.stats = recon_stats.clone();
            recon
        })
        .collect()
}

/// 前線の編成だけを実行した購入。
fn front_purchases(scan: &BoardScan) -> Vec<UnitType> {
    let input = ProductionInputs {
        policy: ProductionPolicy::Standard,
        scan,
        player_id: PlayerId(1),
        allow_structural_slots: true,
        committed_combat_assignments: &HashMap::default(),
        advancing_route_entities: &AdvancingCapitalRouteEntities::default(),
        turn: 1,
        unified_capture_extras: None,
    };
    let mut registry = V4RollingPlanRegistry::default();
    let mut state = prepare_operations(
        &input,
        &registry,
        &mut plan_contract::PlanContractRegistry::default(),
    );
    allocate_front_force(&input, &mut state, &mut registry);
    state.commands.iter().map(|p| p.command.unit_type).collect()
}

/// 軽歩兵以外の購入（兵種名で並べる）。
fn non_infantry(purchases: &[UnitType]) -> Vec<&'static str> {
    let mut kinds = purchases
        .iter()
        .filter(|kind| **kind != UnitType::Infantry)
        .map(|kind| kind.as_str())
        .collect::<Vec<_>>();
    kinds.sort_unstable();
    kinds
}

#[test]
fn spare_funds_go_to_infantry_once_screens_are_enough() {
    let mut scan = need_first_scan();
    // 軽歩兵 4 体と装甲車 4 両が既に前にいる（守りも前衛の車両も足りている）。
    // 敵はまだ主戦場の周りの射程の外だが、砲台が据わるころには来るので砲台は買う。
    let mut units = screens(4);
    units.extend(recons(&scan, 4));
    scan.my_units = units;
    // 資金を 100G 刻みで変えても、軽歩兵以外は砲台 1 基のまま（余りは軽歩兵だけで埋める）。
    for funds in (26_000..=60_000).step_by(100) {
        scan.funds = funds;
        assert_eq!(
            non_infantry(&front_purchases(&scan)),
            vec![UnitType::Artillery.as_str()],
            "資金 {funds}"
        );
    }
}

#[test]
fn a_saving_turn_still_buys_infantry() {
    let mut scan = need_first_scan();
    let mut units = screens(4);
    units.extend(recons(&scan, 4));
    scan.my_units = units;
    // 砲台（20_000）に足りないが、次の収入（10_000）で買える。
    scan.funds = 15_000;
    let purchases = front_purchases(&scan);
    assert!(!purchases.contains(&UnitType::Artillery), "{purchases:?}");
    assert!(purchases.contains(&UnitType::Infantry), "{purchases:?}");
}

#[test]
fn without_a_carrier_the_gun_is_given_up_for_screens_and_infantry() {
    let mut scan = need_first_scan();
    scan.available_types
        .retain(|(kind, _)| *kind != UnitType::SupplyTruck);
    scan.my_units = screens(4);
    scan.funds = 30_000;
    let purchases = front_purchases(&scan);
    assert!(!purchases.contains(&UnitType::Artillery), "{purchases:?}");
    assert!(purchases.contains(&UnitType::Recon), "{purchases:?}");
    assert!(purchases.contains(&UnitType::Infantry), "{purchases:?}");
}

#[test]
fn screen_vehicles_are_bought_only_up_to_the_shortfall() {
    let mut scan = need_first_scan();
    scan.available_types
        .retain(|(kind, _)| *kind != UnitType::SupplyTruck);
    // 既存の装甲車 3 両。前衛の必要数は 4 なので不足は 1 両。
    let mut units = screens(4);
    units.extend(recons(&scan, 3));
    scan.my_units = units;
    scan.funds = 30_000;
    let purchases = front_purchases(&scan);
    let recons = purchases
        .iter()
        .filter(|kind| **kind == UnitType::Recon)
        .count();
    assert_eq!(recons, 1, "{purchases:?}");
}

/// 占領枠を処理した後の、主戦場向けの購入だけを調べる。
fn mobile_purchases(scan: &BoardScan, anchor: GridPosition, mode: FrontForceMode) -> Vec<UnitType> {
    let input = ProductionInputs {
        policy: ProductionPolicy::Standard,
        scan,
        player_id: PlayerId(1),
        allow_structural_slots: true,
        committed_combat_assignments: &HashMap::default(),
        advancing_route_entities: &AdvancingCapitalRouteEntities::default(),
        turn: 1,
        unified_capture_extras: None,
    };
    let mut state = prepare_operations(
        &input,
        &V4RollingPlanRegistry::default(),
        &mut plan_contract::PlanContractRegistry::default(),
    );
    allocate_mobile_force(&input, &mut state, anchor, OperationKind::Capture, mode);
    state
        .commands
        .into_iter()
        .map(|p| p.command.unit_type)
        .collect()
}

#[test]
fn mobile_force_alternates_capture_units_and_spends_the_remainder() {
    use UnitType::{Infantry, Recon, Rockets};
    let mut scan = crate::ai::v4::test_support::multi_factory_scan();
    scan.available_types
        .extend([mobile(Rockets, 4_000, 4), mobile(Recon, 3_000, 5)]);
    scan.free_facilities
        .extend([(pos(2, 1), Terrain::Factory), (pos(2, 2), Terrain::Factory)]);
    scan.production_facilities.clone_from(&scan.free_facilities);
    scan.funds = 13_000;
    assert_eq!(
        mobile_purchases(&scan, pos(6, 2), FrontForceMode::Standard),
        [Rockets, Infantry, Recon, Rockets, Infantry]
    );
    assert_eq!(
        mobile_purchases(&scan, pos(6, 2), FrontForceMode::Mobile),
        [Rockets, Infantry, Recon, Infantry, Rockets]
    );
    // 最後のロケットを買えない場合も、残額で買える占領役を補う。
    scan.funds = 10_000;
    assert_eq!(
        mobile_purchases(&scan, pos(6, 2), FrontForceMode::Mobile),
        [Rockets, Infantry, Recon, Infantry, Infantry]
    );
}

#[test]
fn mobile_support_requires_a_capturable_city_within_range_across_the_barrier() {
    let mut scan = crate::ai::v4::test_support::multi_factory_scan();
    scan.capital_position = Some(pos(0, 0));
    scan.available_types[0].1.movement_type = MovementType::Infantry;
    let mut rockets = mobile(UnitType::Rockets, 6_200, 4);
    rockets.1.movement_type = MovementType::Tank;
    let range = rockets.1.max_range as usize;
    scan.available_types.push(rockets);
    let mut needs = |terrain, distance, owned| {
        let mut map = flat_map(distance + 1, 1);
        map.set_terrain(0, 0, Terrain::Capital).unwrap();
        for x in 1..distance {
            map.set_terrain(x, 0, terrain).unwrap();
        }
        map.set_terrain(distance, 0, Terrain::City).unwrap();
        scan.map = map.into();
        scan.open_properties.clear();
        scan.owned_cities.clear();
        if owned {
            scan.owned_cities.push(pos(distance, 0));
        } else {
            scan.open_properties.push(pos(distance, 0));
        }
        needs_mobile_support(&scan, PlayerId(1), &mut ActionTurnDistanceCache::default())
    };
    // 占領後も支援を続ける。橋で進入できる場合と、歩兵も渡れない場合を除く。
    assert!(needs(Terrain::River, range, false));
    assert!(needs(Terrain::River, range, true));
    assert!(!needs(Terrain::River, range + 1, false));
    assert!(!needs(Terrain::Bridge, range, false));
    assert!(!needs(Terrain::Sea, range, false));
}

#[test]
fn rockets_can_cover_an_unreachable_city_only_within_range() {
    let mut scan = crate::ai::v4::test_support::multi_factory_scan();
    let mut rockets = mobile(UnitType::Rockets, 4_000, 4);
    rockets.1.movement_type = MovementType::Tank;
    let range = rockets.1.max_range as usize;
    scan.available_types = vec![rockets];
    scan.free_facilities = vec![(pos(0, 0), Terrain::Factory)];
    scan.production_facilities.clone_from(&scan.free_facilities);
    let mut map = flat_map(range + 3, 1);
    map.set_terrain(0, 0, Terrain::Factory).unwrap();
    map.set_terrain(1, 0, Terrain::Sea).unwrap();
    map.set_terrain(range, 0, Terrain::City).unwrap();
    map.set_terrain(range + 1, 0, Terrain::City).unwrap();
    scan.map = map.into();
    scan.campaign_objectives.clear();
    scan.open_properties.clear();
    scan.neutral_properties.clear();
    assert!(mobile_purchases(&scan, pos(range, 0), FrontForceMode::Standard).is_empty());
    assert_eq!(
        mobile_purchases(&scan, pos(range, 0), FrontForceMode::Mobile),
        [UnitType::Rockets]
    );
    assert!(mobile_purchases(&scan, pos(range + 1, 0), FrontForceMode::Mobile).is_empty());
}

#[test]
fn screen_target_is_route_width_plus_one_at_least_three() {
    assert_eq!(need::screen_target(1), 3);
    assert_eq!(need::screen_target(2), 3);
    assert_eq!(need::screen_target(3), 4);
    assert_eq!(need::screen_target(6), 7);
}

/// 複数行の盤面（各行は `row_map` と同じ記号）。
fn rows_map(rows: &[&str]) -> Map {
    let maps = rows.iter().map(|row| row_map(row)).collect::<Vec<_>>();
    Map {
        width: maps[0].width,
        height: rows.len(),
        tiles: maps.into_iter().flat_map(|map| map.tiles).collect(),
        topology: crate::resources::GridTopology::Square,
    }
}

/// 主戦場 `anchor` の通路の幅（自軍首都は `own`）。敵の位置は使わない。
fn width_at(map: &Map, own: GridPosition, anchor: GridPosition) -> u32 {
    let master_data = MasterDataRegistry::load().unwrap();
    let infantry = UnitStats {
        max_movement: 3,
        can_capture: true,
        ..stats(UnitType::Infantry, 1_000)
    };
    need::route_width(map, &master_data, &infantry, anchor, own)
}

#[test]
fn a_one_tile_corridor_has_route_width_one() {
    // 1 列の盤面は、どこも幅 1 の通路になる。
    assert_eq!(width_at(&row_map("C..........C"), pos(0, 0), pos(5, 0)), 1);
}

#[test]
fn an_open_three_row_board_has_route_width_three() {
    let map = rows_map(&["............", "C..........C", "............"]);
    assert_eq!(width_at(&map, pos(0, 1), pos(5, 1)), 3);
}

#[test]
fn a_sea_gap_narrows_the_route_to_its_opening() {
    // 主戦場の手前で、3 行のうち 2 行が海で塞がれ、1 マスだけ通れる。
    let map = rows_map(&["......~.....", "C..........C", "......~....."]);
    assert_eq!(width_at(&map, pos(0, 1), pos(5, 1)), 1);
}

#[test]
fn the_screen_counts_arrivals_and_this_turns_purchases() {
    let infantry = UnitStats {
        can_capture: true,
        max_movement: 3,
        ..stats(UnitType::Infantry, 1_000)
    };
    // 盤上は 0 体。今手番に買う軽歩兵 3 体が 2 手番で着く。
    let units = vec![(infantry.clone(), Some(2)); 3];
    assert_eq!(need::screen_count(&units, 3, true), 3);
    // 車両の不足を数えるときは占領部隊を数えない。
    assert_eq!(need::screen_count(&units, 3, false), 0);
}

#[test]
fn the_screen_skips_late_or_unreachable_units() {
    let tank = UnitStats {
        max_movement: 6,
        ..stats(UnitType::Tank, 6_000)
    };
    let units = vec![
        (tank.clone(), Some(4)),
        (tank.clone(), None),
        (tank, Some(3)),
    ];
    assert_eq!(need::screen_count(&units, 3, false), 1);
}

#[test]
fn the_screen_vehicle_is_the_cheapest_that_reaches_the_front() {
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Recon, UnitType::Infantry, 70);
    chart.insert_damage(UnitType::MdTank, UnitType::Infantry, 90);
    let enemies = [unit(UnitType::Infantry, 1_000, 5)];
    let available = [
        mobile(UnitType::MdTank, 18_000, 6),
        mobile(UnitType::Recon, 4_200, 6),
    ];
    let both = HashMap::from_iter([(UnitType::MdTank, 3), (UnitType::Recon, 2)]);
    let choice = need::screen_unit_type(&available, &chart, &enemies, &both);
    assert_eq!(
        choice.map(|(unit_type, _)| unit_type),
        Some(UnitType::Recon)
    );
    // 安い方が主戦場へ着けなければ、着ける方を選ぶ。
    let only_tank = HashMap::from_iter([(UnitType::MdTank, 3)]);
    let choice = need::screen_unit_type(&available, &chart, &enemies, &only_tank);
    assert_eq!(
        choice.map(|(unit_type, _)| unit_type),
        Some(UnitType::MdTank)
    );
}

/// 着くころの見積もりに使う、移動力を持たせた歩兵。
fn walker(unit_type: UnitType, cost: u32, movement: u32) -> UnitStats {
    UnitStats {
        max_movement: movement,
        can_capture: unit_type == UnitType::Infantry,
        movement_type: crate::resources::MovementType::Infantry,
        ..stats(unit_type, cost)
    }
}

#[test]
fn turn_field_counts_turns_by_movement() {
    let master_data = MasterDataRegistry::load().unwrap();
    let map = row_map("C.........");
    let field = need::turn_field(
        &map,
        &master_data,
        &[pos(0, 0)],
        crate::resources::MovementType::Infantry,
        3,
    );
    assert_eq!(field.get(&pos(0, 0)), Some(&0));
    assert_eq!(field.get(&pos(3, 0)), Some(&1));
    assert_eq!(field.get(&pos(4, 0)), Some(&2));
    assert_eq!(field.get(&pos(9, 0)), Some(&3));
}

/// 1 列の盤面: 自軍首都 (0,0)・工場 (1,0)、敵首都 (11,0)、敵の歩兵 (10,0)。
fn forecast_on_row(enemy_x: usize) -> need::GunForecast {
    forecast_on_row_with(enemy_x, &[])
}

/// `planned` はこの手番に買う部隊（諸元, 生産する施設）。
fn forecast_on_row_with(
    enemy_x: usize,
    planned: &[(UnitStats, GridPosition)],
) -> need::GunForecast {
    forecast_on_row_with_future(enemy_x, planned, &[])
}

fn forecast_on_row_with_future(
    enemy_x: usize,
    planned: &[(UnitStats, GridPosition)],
    future_screens: &[(UnitStats, GridPosition, u32)],
) -> need::GunForecast {
    let master_data = MasterDataRegistry::load().unwrap();
    let map = row_map("CF.........C");
    let infantry = walker(UnitType::Infantry, 1_000, 3);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Infantry, 90);
    let gun = UnitStats {
        movement_type: crate::resources::MovementType::Artillery,
        max_movement: 1,
        ..stats(UnitType::Artillery, 20_000)
    };
    let truck = UnitStats {
        movement_type: crate::resources::MovementType::Tank,
        max_movement: 5,
        max_cargo: 1,
        loadable_unit_types: vec![UnitType::Artillery],
        ..stats(UnitType::SupplyTruck, 3_500)
    };
    let mut enemy = unit(UnitType::Infantry, 10_000, enemy_x);
    enemy.stats = walker(UnitType::Infantry, 10_000, 3);
    need::forecast_gun(&need::ForecastInput {
        map: &map,
        master_data: &master_data,
        capture_unit: &infantry,
        facilities: &[pos(1, 0)],
        anchor: pos(6, 0),
        own_capital: pos(0, 0),
        gun: &gun,
        carrier: &truck,
        enemies: &[enemy],
        own_units: &[],
        planned,
        future_screens,
        chart: &chart,
        guns_owned: 0,
    })
    .expect("見積もり")
}

#[test]
fn this_turns_purchases_count_as_screens_if_they_reach_the_contact_in_time() {
    // 盤上に味方がいなくても、この手番に買う部隊が据わるまでに接触地点へ着けば守りに数える。
    let nobody = forecast_on_row(10);
    assert_eq!(nobody.screens, 0);
    // この盤面は首都の隣に 1 手番で据われる。工場 (1,0) から接触地点 (6,0) まで、
    // 移動力 6 の部隊は 1 手番で着くが、移動力 3 の軽歩兵は 2 手番かかる。
    assert_eq!(nobody.settle_turns, 1);
    let fast = walker(UnitType::Infantry, 1_000, 6);
    let slow = walker(UnitType::Infantry, 1_000, 3);
    let planned = vec![
        (fast.clone(), pos(1, 0)),
        (fast, pos(1, 0)),
        (slow, pos(1, 0)),
    ];
    let with_purchases = forecast_on_row_with(10, &planned);
    // 前衛の必要数は 3。3 体目（移動力 3）が着く 2 手番目まで砲台は待ち、そこで据わる。
    assert_eq!(with_purchases.settle_turns, 2);
    assert_eq!(with_purchases.screens, 3);
}

#[test]
fn the_gun_waits_for_screens_instead_of_giving_up_the_purchase() {
    use need::{GunDecision, GunWait};
    // 前衛が 1 体もいなければ、いつまでも据われないので見送る。
    assert_eq!(
        forecast_on_row(10).decision,
        GunDecision::Wait(GunWait::ThinScreen)
    );
    // 前衛が砲台より遅れて揃うなら、砲台はそれまで待つ。据わる手番が遅れるだけで、見送らない。
    let slow = walker(UnitType::Infantry, 1_000, 3);
    let planned = vec![(slow, pos(1, 0)); 3];
    let forecast = forecast_on_row_with(10, &planned);
    assert_eq!(forecast.settle_turns, 2);
    assert_ne!(forecast.decision, GunDecision::Wait(GunWait::ThinScreen));
}

#[test]
fn the_contact_is_the_farthest_route_cell_we_reach_first() {
    // 自軍は工場 (1,0) から、敵は (10,0) から歩兵の速さで進む。
    // x=6 は双方 2 手番で着き、x=7 は敵が先に着く。
    let forecast = forecast_on_row(10);
    assert_eq!(forecast.contact, pos(6, 0));
    // 砲台の置き場所は接触地点を射程に収め、自軍が先に着ける側にある。
    assert!(forecast.sites > 0);
}

#[test]
fn payback_counts_enemies_that_reach_the_contact_while_the_gun_fires() {
    // 敵 1 体（10_000）が接触地点へ来るので、据えた後の 4 手番は毎手番 9_000 の 1 射を撃てる。
    let near = forecast_on_row(10);
    assert_eq!(near.payback, 36_000);
    assert_eq!(near.price, 23_500);
}

#[test]
fn turn_grid_to_matches_forward_turn_field_on_asymmetric_terrain() {
    let master_data = MasterDataRegistry::load().unwrap();
    // 平地・森・山・海（通行不可）・道路・都市を混ぜた 2D ヘックス盤面。
    let mut map = flat_map(6, 5);
    map.topology = crate::resources::GridTopology::Hex;
    let layout = [
        Terrain::Plains,
        Terrain::Forest,
        Terrain::Mountain,
        Terrain::Sea,
        Terrain::Road,
        Terrain::City,
    ];
    for y in 0..map.height {
        for x in 0..map.width {
            let terrain = layout[(x * 3 + y * 5) % layout.len()];
            map.set_terrain(x, y, terrain).unwrap();
        }
    }
    // 出発点・目標点に森・山・海を含む全組み合わせで検証する。
    for (movement_type, max_movement) in [
        (crate::resources::MovementType::Infantry, 3),
        (crate::resources::MovementType::Tank, 6),
        (crate::resources::MovementType::Infantry, 0),
    ] {
        for ty in 0..map.height {
            for tx in 0..map.width {
                let target = pos(tx, ty);
                let reverse =
                    need::turn_grid_to(&map, &master_data, target, movement_type, max_movement);
                for sy in 0..map.height {
                    for sx in 0..map.width {
                        let src = pos(sx, sy);
                        let forward = need::turn_field(
                            &map,
                            &master_data,
                            &[src],
                            movement_type,
                            max_movement,
                        );
                        let expected = forward.get(&target).copied();
                        let got = reverse[sy * map.width + sx];
                        let actual = (got != u32::MAX).then_some(got);
                        assert_eq!(
                            actual, expected,
                            "mismatch src={src:?} target={target:?} mt={movement_type:?} mov={max_movement}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn urgent_captures_ignore_enemy_side_neutrals_and_deduct_existing_capturers() {
    let master_data = MasterDataRegistry::load().unwrap();
    // 0:自軍首都, 1-2:自軍工場, 4:自軍寄り中立, 9:敵寄り中立, 11:敵首都
    let map = row_map("CFF.......FC");
    let infantry = walker(UnitType::Infantry, 1_000, 3);
    let facilities = [(pos(1, 0), Terrain::Factory), (pos(2, 0), Terrain::Factory)];
    let own_capital = Some(pos(0, 0));

    // 1. 中立拠点が 0 なら要求も 0。
    let empty = need::plan_urgent_captures(
        &map,
        &master_data,
        &infantry,
        &facilities,
        &[],
        &[],
        &[],
        own_capital,
        1,
    );
    assert_eq!(empty.total_neutrals, 0);
    assert!(empty.requests.is_empty());

    // 2. 自軍寄り (4,0) と敵寄り (10,0) がある場合、(10,0) は敵首都 (11,0) 側で除外される。
    //    既存ユニットが 1 体いるので、空き施設 2 - kept(1) = 1 枠で (4,0) を最寄り工場 (2,0) から要求。
    let neutrals = [pos(4, 0), pos(10, 0)];
    let dummy_tank = unit(UnitType::Tank, 7_000, 1);
    let plan = need::plan_urgent_captures(
        &map,
        &master_data,
        &infantry,
        &facilities,
        &neutrals,
        std::slice::from_ref(&dummy_tank),
        &[],
        own_capital,
        1,
    );
    assert_eq!(plan.total_neutrals, 2);
    assert_eq!(plan.winnable_neutrals, 1);
    assert_eq!(plan.covered_by_existing, 0);
    assert_eq!(plan.requests.len(), 1);
    assert_eq!(plan.requests[0].target, pos(4, 0));
    assert_eq!(plan.requests[0].facility, pos(2, 0));

    // 3. 既存占領役が (3,0) にいれば (4,0) はカバー済みとなり新規要求は 0。
    let mut existing_cap = unit(UnitType::Infantry, 1_000, 3);
    existing_cap.stats = infantry.clone();
    let covered = need::plan_urgent_captures(
        &map,
        &master_data,
        &infantry,
        &facilities,
        &neutrals,
        &[existing_cap],
        &[],
        own_capital,
        1,
    );
    assert_eq!(covered.winnable_neutrals, 1);
    assert_eq!(covered.covered_by_existing, 1);
    assert!(covered.requests.is_empty());

    // 4. 空き施設が 1 つだけでも、自軍ユニットが 0 体なら全滅回避のため最低 1 体は許可する。
    let single_fac = [(pos(1, 0), Terrain::Factory)];
    let survival = need::plan_urgent_captures(
        &map,
        &master_data,
        &infantry,
        &single_fac,
        &[pos(4, 0)],
        &[],
        &[],
        own_capital,
        1,
    );
    assert_eq!(survival.requests.len(), 1);
    // 自軍ユニットが既にいる場合は kept_for_front=1 により施設を 1 つ残して要求 0 になる。
    let kept = need::plan_urgent_captures(
        &map,
        &master_data,
        &infantry,
        &single_fac,
        &[pos(4, 0)],
        &[dummy_tank],
        &[],
        own_capital,
        1,
    );
    assert!(kept.requests.is_empty());
}

#[test]
fn future_screens_unlock_turn1_gun_purchase_when_income_supports_follow_up_infantry() {
    use need::{GunDecision, GunWait};
    // 盤上・既発注の前衛が 0 体でも、今手番残額 (delay=0) と翌手番余剰 (delay=1) で
    // 歩兵が揃う見積もりなら Buy になる。
    let infantry = walker(UnitType::Infantry, 1_000, 3);
    let future = vec![
        (infantry.clone(), pos(1, 0), 0),
        (infantry.clone(), pos(1, 0), 0),
        (infantry, pos(1, 0), 1),
    ];
    let with_future = forecast_on_row_with_future(10, &[], &future);
    assert_eq!(with_future.decision, GunDecision::Buy);
    assert_eq!(with_future.screens, 3);

    // 余剰収入がなく future_screens が空のままなら従来どおり ThinScreen で見送る。
    let without_future = forecast_on_row_with_future(10, &[], &[]);
    assert_eq!(
        without_future.decision,
        GunDecision::Wait(GunWait::ThinScreen)
    );
}

#[test]
fn mobile_force_reserves_infantry_for_open_properties_before_second_rockets() {
    use UnitType::{Infantry, Recon, Rockets};
    let mut scan = crate::ai::v4::test_support::multi_factory_scan();
    scan.available_types
        .extend([mobile(Rockets, 6_200, 4), mobile(Recon, 4_200, 5)]);
    scan.free_facilities.extend([
        (pos(2, 1), Terrain::Factory),
        (pos(2, 2), Terrain::Factory),
        (pos(3, 0), Terrain::Factory),
        (pos(3, 1), Terrain::Factory),
    ]);
    scan.production_facilities.clone_from(&scan.free_facilities);
    scan.capital_position = Some(pos(0, 0));
    scan.open_properties = vec![pos(4, 0), pos(4, 1), pos(4, 2)];
    scan.funds = 18_000;
    let bought = mobile_purchases(&scan, pos(6, 2), FrontForceMode::Standard);
    let infantry_count = bought.iter().filter(|u| **u == Infantry).count();
    assert!(
        infantry_count >= 3,
        "未所有拠点向けの軽歩兵が先に確保されるべき: {bought:?}"
    );
}

#[test]
fn defense_gun_detects_stationary_facility_and_counts_existing_defense_guns() {
    use need::{GunDecision, GunWait};
    let master_data = MasterDataRegistry::load().unwrap();
    // 0:自軍首都, 1:工場(射程5で接触地点(6,0)を直接射撃可能), 11:敵首都
    let map = row_map("CF.........C");
    let infantry = walker(UnitType::Infantry, 1_000, 3);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Infantry, 90);
    let gun = UnitStats {
        movement_type: crate::resources::MovementType::Artillery,
        max_movement: 1,
        min_range: 3,
        max_range: 6,
        ..stats(UnitType::Artillery, 20_000)
    };
    let truck = UnitStats {
        movement_type: crate::resources::MovementType::Tank,
        max_movement: 5,
        max_cargo: 1,
        loadable_unit_types: vec![UnitType::Artillery],
        ..stats(UnitType::SupplyTruck, 3_500)
    };
    let enemy_infantry = walker(UnitType::Infantry, 10_000, 3);
    let mut enemy1 = unit(UnitType::Infantry, 10_000, 10);
    enemy1.stats = enemy_infantry.clone();
    let mut enemy2 = unit(UnitType::Infantry, 10_000, 10);
    enemy2.stats = enemy_infantry;

    // 1. 敵 1 体のとき、1 基目 (defend_guns=0) は据え置き防衛砲として Buy、輸送車不要 (20_000G)。
    let one_enemy_first = need::forecast_defense_gun(
        &map,
        &master_data,
        &infantry,
        &[(pos(1, 0), Terrain::Factory)],
        &[pos(1, 0)],
        pos(6, 0),
        pos(0, 0),
        &gun,
        Some(&truck),
        std::slice::from_ref(&enemy1),
        &chart,
        0,
    )
    .expect("防衛見積もり");
    assert!(one_enemy_first.stationary);
    assert_eq!(one_enemy_first.price, 20_000);
    assert_eq!(one_enemy_first.settle_turns, 1);
    assert_eq!(one_enemy_first.best_facility, Some(pos(1, 0)));
    assert_eq!(one_enemy_first.decision, GunDecision::Buy);

    // 2. 敵 1 体のまま 2 基目 (defend_guns=1) を見積もると、2 番目の敵がいないため payback=0 -> NoPayback。
    let one_enemy_second = need::forecast_defense_gun(
        &map,
        &master_data,
        &infantry,
        &[(pos(1, 0), Terrain::Factory)],
        &[pos(1, 0)],
        pos(6, 0),
        pos(0, 0),
        &gun,
        Some(&truck),
        std::slice::from_ref(&enemy1),
        &chart,
        1,
    )
    .expect("防衛見積もり");
    assert_eq!(one_enemy_second.payback, 0);
    assert_eq!(
        one_enemy_second.decision,
        GunDecision::Wait(GunWait::NoPayback)
    );

    // 3. 敵が 2 体来ているときは 2 基目 (defend_guns=1) も Buy になる。
    let two_enemies_second = need::forecast_defense_gun(
        &map,
        &master_data,
        &infantry,
        &[(pos(1, 0), Terrain::Factory)],
        &[pos(1, 0)],
        pos(6, 0),
        pos(0, 0),
        &gun,
        Some(&truck),
        &[enemy1, enemy2],
        &chart,
        1,
    )
    .expect("防衛見積もり");
    assert_eq!(two_enemies_second.decision, GunDecision::Buy);
}

#[test]
fn stationary_defense_gun_buys_without_carrier_and_registers_pending_defense() {
    use crate::ai::v4::capital_route::force_demand::{RouteOrder, RoutePostureDecision};
    let master_data = MasterDataRegistry::load().unwrap();
    // 12x5 盤面: (0,0)自軍首都, (1,0)工場, (11,0)敵首都。
    // 防衛要衝 (6,0) に敵 (10,0) が迫り、主攻 (11,4) より防衛を優先する。
    let mut map = flat_map(12, 5);
    map.set_terrain(0, 0, Terrain::Capital).unwrap();
    map.set_terrain(1, 0, Terrain::Factory).unwrap();
    map.set_terrain(11, 0, Terrain::Capital).unwrap();
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Infantry, 90);
    chart.insert_damage(UnitType::Tank, UnitType::Infantry, 70);

    let mut scan = crate::ai::v4::test_support::multi_factory_scan();
    scan.map = map.into();
    scan.master_data = master_data.into();
    scan.damage_chart = chart.into();
    scan.capital_position = Some(pos(0, 0));
    scan.free_facilities = vec![(pos(1, 0), Terrain::Factory)];
    scan.production_facilities = vec![(pos(1, 0), Terrain::Factory)];
    let infantry = walker(UnitType::Infantry, 1_000, 3);
    let gun = UnitStats {
        movement_type: crate::resources::MovementType::Artillery,
        max_movement: 1,
        min_range: 3,
        max_range: 6,
        ..stats(UnitType::Artillery, 20_000)
    };
    let truck = UnitStats {
        movement_type: crate::resources::MovementType::Tank,
        max_movement: 5,
        max_cargo: 1,
        loadable_unit_types: vec![UnitType::Artillery],
        ..stats(UnitType::SupplyTruck, 3_500)
    };
    scan.available_types = vec![
        (UnitType::Infantry, infantry.clone()),
        (UnitType::Artillery, gun),
        (UnitType::SupplyTruck, truck),
    ];
    let mut enemy = unit(UnitType::Infantry, 10_000, 10);
    enemy.stats = walker(UnitType::Infantry, 10_000, 3);
    scan.enemy_units = vec![enemy];
    scan.funds = 20_000;
    scan.my_income = 20_000;
    scan.route_posture = Some(RoutePostureDecision {
        main: Some(pos(11, 4)),
        main_route_key: Some(pos(11, 4)),
        initial_route_targets: Default::default(),
        regions: Default::default(),
        orders: vec![
            RouteOrder {
                key_point: pos(11, 4),
                defend: false,
                staging: pos(1, 0),
                force: 50_000,
            },
            RouteOrder {
                key_point: pos(6, 0),
                defend: true,
                staging: pos(6, 0),
                force: 20_000,
            },
        ],
    });

    let route = crate::ai::v4::capital_route::model::AdvancingCapitalRouteEntities::default();
    let committed = HashMap::default();
    let input = ProductionInputs {
        policy: ProductionPolicy::Standard,
        scan: &scan,
        player_id: PlayerId(1),
        allow_structural_slots: true,
        committed_combat_assignments: &committed,
        advancing_route_entities: &route,
        turn: 1,
        unified_capture_extras: None,
    };
    let mut state = prepare_operations(
        &input,
        &V4RollingPlanRegistry::default(),
        &mut crate::ai::v4::plan_contract::PlanContractRegistry::default(),
    );
    let mut registry = V4RollingPlanRegistry::default();
    allocate_front_force(&input, &mut state, &mut registry);
    allocate_artillery_carriers(&input, &mut state);

    // 砲台のみ生産され、据え置き防衛砲なので輸送車 (SupplyTruck) は買われない。
    let produced_types: Vec<UnitType> =
        state.commands.iter().map(|c| c.command.unit_type).collect();
    assert_eq!(produced_types, vec![UnitType::Artillery]);
    assert_eq!(
        registry.pending_defense_guns.get(&PlayerId(1)),
        Some(&vec![(pos(1, 0), pos(6, 0))])
    );
}

#[test]
fn pending_defense_gun_is_not_pulled_to_attack_route() {
    use crate::ai::v4::artillery_ferry::{GunRouteAssignment, update_gun_routes};
    use crate::ai::v4::capital_route::force_demand::{
        RouteOrder, RoutePostureDecision, RoutePostureMemory,
    };
    let mut world = World::new();
    world.insert_resource(row_map("CF.........C"));
    let mut posture_mem = RoutePostureMemory::default();
    posture_mem.by_player.insert(
        PlayerId(1),
        RoutePostureDecision {
            main: Some(pos(10, 0)),
            main_route_key: Some(pos(10, 0)),
            initial_route_targets: Default::default(),
            regions: Default::default(),
            orders: vec![
                RouteOrder {
                    key_point: pos(10, 0),
                    defend: false,
                    staging: pos(1, 0),
                    force: 50_000,
                },
                RouteOrder {
                    key_point: pos(6, 0),
                    defend: true,
                    staging: pos(6, 0),
                    force: 20_000,
                },
            ],
        },
    );
    world.insert_resource(posture_mem);
    // 前ターンまでの認識済み砲台を空で初期化（今回の砲台が is_new = true になる）。
    let mut gun_routes = GunRouteAssignment::default();
    gun_routes.by_player.insert(
        PlayerId(1),
        crate::ai::v4::artillery_ferry::GunRoutes::default(),
    );
    world.insert_resource(gun_routes);

    let mut registry = V4RollingPlanRegistry::default();
    registry
        .pending_defense_guns
        .insert(PlayerId(1), vec![(pos(1, 0), pos(6, 0))]);
    world.insert_resource(registry);

    let gun_stats = UnitStats {
        movement_type: crate::resources::MovementType::Artillery,
        max_movement: 1,
        min_range: 3,
        max_range: 6,
        ..stats(UnitType::Artillery, 20_000)
    };
    let gun_entity = world
        .spawn((
            crate::components::Faction(PlayerId(1)),
            pos(1, 0),
            gun_stats,
            crate::components::ActionCompleted(false),
        ))
        .id();

    let routes = update_gun_routes(&mut world, PlayerId(1), 1);
    assert!(
        !routes.contains_key(&gun_entity),
        "pending_defense_guns の砲台は攻めの進軍路へ引き抜かれないべき: {routes:?}"
    );
    let reg = world.resource::<V4RollingPlanRegistry>();
    assert!(
        reg.pending_defense_guns
            .get(&PlayerId(1))
            .is_some_and(|v| v.is_empty()),
        "消費された pending_defense_guns は空になるべき"
    );
    assert_eq!(
        reg.defense_gun_anchors
            .get(&PlayerId(1))
            .and_then(|m| m.get(&gun_entity))
            .copied(),
        Some(pos(6, 0)),
        "消費された防衛砲台のアンカーが defense_gun_anchors に記録されるべき"
    );
}

#[test]
fn ferried_and_tracked_defense_gun_is_counted_and_prevents_overbuying() {
    use crate::ai::v4::capital_route::force_demand::{RouteOrder, RoutePostureDecision};
    let master_data = MasterDataRegistry::load().unwrap();
    let mut map = flat_map(12, 5);
    map.set_terrain(0, 0, Terrain::Capital).unwrap();
    map.set_terrain(1, 0, Terrain::Factory).unwrap();
    map.set_terrain(11, 0, Terrain::Capital).unwrap();
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Infantry, 90);
    chart.insert_damage(UnitType::Tank, UnitType::Infantry, 70);

    let mut scan = crate::ai::v4::test_support::multi_factory_scan();
    scan.map = map.into();
    scan.master_data = master_data.into();
    scan.damage_chart = chart.into();
    scan.capital_position = Some(pos(0, 0));
    scan.free_facilities = vec![(pos(1, 0), Terrain::Factory)];
    scan.production_facilities = vec![(pos(1, 0), Terrain::Factory)];
    scan.open_properties = vec![pos(11, 0)];
    let infantry = walker(UnitType::Infantry, 1_000, 3);
    let mut gun = stats(UnitType::Artillery, 20_000);
    gun.movement_type = crate::resources::MovementType::Artillery;
    gun.max_movement = 1;
    gun.min_range = 3;
    gun.max_range = 6;
    let truck = UnitStats {
        movement_type: crate::resources::MovementType::Tank,
        max_movement: 5,
        max_cargo: 1,
        loadable_unit_types: vec![UnitType::Artillery],
        ..stats(UnitType::SupplyTruck, 3_500)
    };
    scan.available_types = vec![
        (UnitType::Infantry, infantry.clone()),
        (UnitType::Artillery, gun.clone()),
        (UnitType::SupplyTruck, truck),
    ];
    let mut enemy = unit(UnitType::Infantry, 10_000, 10);
    enemy.stats = walker(UnitType::Infantry, 10_000, 3);
    scan.enemy_units = vec![enemy];
    scan.funds = 20_000;
    scan.my_income = 20_000;
    scan.route_posture = Some(RoutePostureDecision {
        main: Some(pos(11, 4)),
        main_route_key: Some(pos(11, 4)),
        initial_route_targets: Default::default(),
        regions: Default::default(),
        orders: vec![
            RouteOrder {
                key_point: pos(11, 4),
                defend: false,
                staging: pos(1, 0),
                force: 50_000,
            },
            RouteOrder {
                key_point: pos(6, 0),
                defend: true,
                staging: pos(6, 0),
                force: 20_000,
            },
        ],
    });

    // 主攻砲台が 1 門あり、さらに防衛砲台が輸送車に搭載されて主攻寄り (11, 1) を移動中。
    let mut world = World::new();
    let main_gun_entity = world.spawn_empty().id();
    let tracked_def_entity = world.spawn_empty().id();
    let mut main_gun = unit(UnitType::Artillery, 20_000, 9);
    main_gun.stats = gun.clone();
    main_gun.entity = Some(main_gun_entity);
    scan.my_units = vec![main_gun];

    let mut ferried_def_gun = unit(UnitType::Artillery, 20_000, 11);
    ferried_def_gun.pos = pos(11, 1);
    ferried_def_gun.stats = gun;
    ferried_def_gun.entity = Some(tracked_def_entity);
    scan.ferried_units = vec![ferried_def_gun];

    let mut registry = V4RollingPlanRegistry::default();
    registry
        .defense_gun_anchors
        .entry(PlayerId(1))
        .or_default()
        .insert(tracked_def_entity, pos(6, 0));

    let route = crate::ai::v4::capital_route::model::AdvancingCapitalRouteEntities::default();
    let committed = HashMap::default();
    let input = ProductionInputs {
        policy: ProductionPolicy::Standard,
        scan: &scan,
        player_id: PlayerId(1),
        allow_structural_slots: true,
        committed_combat_assignments: &committed,
        advancing_route_entities: &route,
        turn: 2,
        unified_capture_extras: None,
    };
    let mut state = prepare_operations(
        &input,
        &registry,
        &mut crate::ai::v4::plan_contract::PlanContractRegistry::default(),
    );
    allocate_front_force(&input, &mut state, &mut registry);

    // 既に防衛砲台が 1 門カウントされているため、防衛砲台の重複購入は行われない。
    assert!(
        registry
            .pending_defense_guns
            .get(&PlayerId(1))
            .is_none_or(|v| v.is_empty()),
        "輸送中かつ defense_gun_anchors 登録済みの防衛砲台があるときは追加購入しないべき: {:?}",
        registry.pending_defense_guns
    );
}

#[test]
fn opening_first_player_with_urgent_captures_still_deploys_initial_infantry() {
    use crate::ai::v4::capital_route::force_demand::{RouteOrder, RoutePostureDecision};
    use crate::events::ProduceUnitCommand;
    let master_data = MasterDataRegistry::load().unwrap();
    let mut map = flat_map(12, 3);
    map.set_terrain(0, 0, Terrain::Capital).unwrap();
    for x in [1, 3, 5, 7, 9] {
        map.set_terrain(x, 0, Terrain::Factory).unwrap();
    }
    for x in [2, 4, 6, 8, 10] {
        map.set_terrain(x, 0, Terrain::City).unwrap();
    }
    map.set_terrain(11, 0, Terrain::Capital).unwrap();

    let mut scan = crate::ai::v4::test_support::multi_factory_scan();
    scan.map = map.into();
    scan.master_data = master_data.into();
    scan.capital_position = Some(pos(0, 0));
    scan.free_facilities = vec![
        (pos(1, 0), Terrain::Factory),
        (pos(3, 0), Terrain::Factory),
        (pos(5, 0), Terrain::Factory),
        (pos(7, 0), Terrain::Factory),
        (pos(9, 0), Terrain::Factory),
    ];
    scan.production_facilities = scan.free_facilities.clone();
    scan.open_properties = vec![
        pos(2, 0),
        pos(4, 0),
        pos(6, 0),
        pos(8, 0),
        pos(10, 0),
        pos(11, 0),
    ];
    scan.neutral_properties = vec![pos(2, 0), pos(4, 0), pos(6, 0), pos(8, 0), pos(10, 0)];
    let infantry = walker(UnitType::Infantry, 1_000, 3);
    scan.available_types = vec![(UnitType::Infantry, infantry)];
    scan.enemy_units = Vec::new();
    scan.my_units = Vec::new();
    scan.ferried_units = Vec::new();
    scan.funds = 26_000;
    scan.my_income = 26_000;
    scan.route_posture = Some(RoutePostureDecision {
        main: Some(pos(11, 0)),
        main_route_key: Some(pos(11, 0)),
        initial_route_targets: Default::default(),
        regions: Default::default(),
        orders: vec![RouteOrder {
            key_point: pos(11, 0),
            defend: false,
            staging: pos(1, 0),
            force: 50_000,
        }],
    });

    let route = crate::ai::v4::capital_route::model::AdvancingCapitalRouteEntities::default();
    let committed = HashMap::default();
    let input = ProductionInputs {
        policy: ProductionPolicy::Standard,
        scan: &scan,
        player_id: PlayerId(1),
        allow_structural_slots: true,
        committed_combat_assignments: &committed,
        advancing_route_entities: &route,
        turn: 1,
        unified_capture_extras: None,
    };
    let mut registry = V4RollingPlanRegistry::default();
    let mut state = prepare_operations(
        &input,
        &registry,
        &mut crate::ai::v4::plan_contract::PlanContractRegistry::default(),
    );

    // 事前に緊急占領で 1 工場だけ軽歩兵を積んだ状態にする。
    let _ = state.allocation.try_claim(pos(1, 0), 1_000, 0);
    state.commands.push(PlannedProduction {
        command: ProduceUnitCommand {
            player_id: PlayerId(1),
            target_x: 1,
            target_y: 0,
            unit_type: UnitType::Infantry,
        },
        role: SlotKind::Capture,
        cost: 1_000,
        purpose: crate::ai::v4::production_pipeline::PurchasePurpose::Mobilization,
        deployment: None,
        capture_intent: None,
    });

    allocate_front_force(&input, &mut state, &mut registry);

    // 事前 1 体で打ち切らず、残りの空き工場（4 工場）でも軽歩兵が追加生産されること。
    assert_eq!(
        state.commands.len(),
        5,
        "先攻 T1 で緊急占領が先に積まれていても初期展開の軽歩兵を追加生産すべき: {:?}",
        state.commands
    );
}

#[test]
fn assault_direct_picks_mobile_breakthrough_tank_over_recon_and_slow_heavy() {
    let mut recon = stats(UnitType::Recon, 4_000);
    recon.movement_type = crate::resources::MovementType::Tank;
    recon.max_movement = 8;
    let mut tank = stats(UnitType::Tank, 7_000);
    tank.movement_type = crate::resources::MovementType::Tank;
    tank.max_movement = 4;
    let mut md_tank = stats(UnitType::MdTank, 10_000);
    md_tank.movement_type = crate::resources::MovementType::Tank;
    md_tank.max_movement = 6;
    let mut heavy_tank = stats(UnitType::TankZ, 16_000);
    heavy_tank.movement_type = crate::resources::MovementType::Tank;
    heavy_tank.max_movement = 4;

    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Recon, UnitType::Artillery, 5);
    chart.insert_damage(UnitType::Tank, UnitType::Artillery, 40);
    chart.insert_damage(UnitType::MdTank, UnitType::Artillery, 82);
    chart.insert_damage(UnitType::TankZ, UnitType::Artillery, 88);

    let mut enemy_art = unit(UnitType::Artillery, 20_000, 10);
    enemy_art.stats.movement_type = crate::resources::MovementType::Artillery;
    enemy_art.stats.min_range = 3;
    enemy_art.stats.max_range = 6;

    // Recon が 1 手早く着く盤面でも火力不足（5 < 35）で除外され、到着手番あたり火力の高い MdTank が選ばれる。
    let mut arrival = HashMap::default();
    arrival.insert(UnitType::Recon, 2);
    arrival.insert(UnitType::Tank, 4);
    arrival.insert(UnitType::MdTank, 3);
    arrival.insert(UnitType::TankZ, 4);

    let picked = pick_assault_direct(
        &[
            (UnitType::Recon, recon),
            (UnitType::Tank, tank),
            (UnitType::MdTank, md_tank),
            (UnitType::TankZ, heavy_tank),
        ],
        &chart,
        &[enemy_art],
        &arrival,
    )
    .map(|(t, _)| t);
    assert_eq!(picked, Some(UnitType::MdTank));
}

#[test]
fn assault_direct_buys_after_gun_and_screen_and_stops_at_pipeline_target() {
    use crate::ai::v4::capital_route::force_demand::{RouteOrder, RoutePostureDecision};
    let master_data = MasterDataRegistry::load().unwrap();
    let mut map = flat_map(12, 3);
    map.set_terrain(0, 0, Terrain::Capital).unwrap();
    for x in [1, 2, 3, 4, 5] {
        map.set_terrain(x, 0, Terrain::Factory).unwrap();
    }
    map.set_terrain(11, 0, Terrain::Capital).unwrap();

    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Artillery, 70);
    chart.insert_damage(UnitType::Recon, UnitType::Artillery, 5);
    chart.insert_damage(UnitType::MdTank, UnitType::Artillery, 82);

    let mut scan = crate::ai::v4::test_support::multi_factory_scan();
    scan.map = map.into();
    scan.master_data = master_data.into();
    scan.damage_chart = chart.into();
    scan.capital_position = Some(pos(0, 0));
    scan.free_facilities = vec![
        (pos(1, 0), Terrain::Factory),
        (pos(2, 0), Terrain::Factory),
        (pos(3, 0), Terrain::Factory),
        (pos(4, 0), Terrain::Factory),
        (pos(5, 0), Terrain::Factory),
    ];
    scan.production_facilities = scan.free_facilities.clone();
    scan.open_properties = vec![pos(11, 0)];

    let infantry = walker(UnitType::Infantry, 1_000, 3);
    let recon = UnitStats {
        movement_type: crate::resources::MovementType::Tank,
        max_movement: 8,
        ..stats(UnitType::Recon, 4_000)
    };
    let md_tank = UnitStats {
        movement_type: crate::resources::MovementType::Tank,
        max_movement: 6,
        ..stats(UnitType::MdTank, 10_000)
    };
    let mut gun = stats(UnitType::Artillery, 20_000);
    gun.movement_type = crate::resources::MovementType::Artillery;
    gun.max_movement = 1;
    gun.min_range = 3;
    gun.max_range = 6;
    let truck = UnitStats {
        movement_type: crate::resources::MovementType::Tank,
        max_movement: 5,
        max_cargo: 1,
        loadable_unit_types: vec![UnitType::Artillery],
        ..stats(UnitType::SupplyTruck, 3_500)
    };
    scan.available_types = vec![
        (UnitType::Infantry, infantry.clone()),
        (UnitType::Recon, recon.clone()),
        (UnitType::MdTank, md_tank.clone()),
        (UnitType::Artillery, gun.clone()),
        (UnitType::SupplyTruck, truck),
    ];

    // 既に自軍砲台 2 門・歩兵 2 体・前衛 3 体が居り、砲台評価が貯金でも購入でもない局面を作る。
    let mut g1 = unit(UnitType::Artillery, 20_000, 2);
    g1.stats = gun.clone();
    let mut g2 = unit(UnitType::Artillery, 20_000, 2);
    g2.stats = gun;
    let mut inf1 = unit(UnitType::Infantry, 1_000, 8);
    inf1.stats = infantry.clone();
    let mut inf2 = unit(UnitType::Infantry, 1_000, 8);
    inf2.stats = infantry.clone();
    let mut r1 = unit(UnitType::Recon, 4_000, 8);
    r1.stats = recon.clone();
    let mut r2 = unit(UnitType::Recon, 4_000, 8);
    r2.stats = recon.clone();
    let mut r3 = unit(UnitType::Recon, 4_000, 8);
    r3.stats = recon;
    scan.my_units = vec![g1, g2, inf1, inf2, r1, r2, r3];

    // 敵側に間接砲台を配置（has_hard_enemy = true）。
    let mut enemy_art = unit(UnitType::Artillery, 20_000, 11);
    enemy_art.stats.movement_type = crate::resources::MovementType::Artillery;
    enemy_art.stats.min_range = 3;
    enemy_art.stats.max_range = 6;
    scan.enemy_units = vec![enemy_art];

    // 砲台 20,000 + 輸送車 3,500 に対して資金 21,000・収入 1,000 なら砲台貯金に入らない（21,000 + 1,000 < 23,500）。
    scan.funds = 21_000;
    scan.my_income = 1_000;
    scan.route_posture = Some(RoutePostureDecision {
        main: Some(pos(11, 0)),
        main_route_key: Some(pos(11, 0)),
        initial_route_targets: Default::default(),
        regions: Default::default(),
        orders: vec![RouteOrder {
            key_point: pos(11, 0),
            defend: false,
            staging: pos(5, 0),
            force: 50_000,
        }],
    });

    let route = crate::ai::v4::capital_route::model::AdvancingCapitalRouteEntities::default();
    let committed = HashMap::default();
    let input = ProductionInputs {
        policy: ProductionPolicy::Standard,
        scan: &scan,
        player_id: PlayerId(1),
        allow_structural_slots: true,
        committed_combat_assignments: &committed,
        advancing_route_entities: &route,
        turn: 10,
        unified_capture_extras: None,
    };
    let mut registry = V4RollingPlanRegistry::default();
    let mut state = prepare_operations(
        &input,
        &registry,
        &mut crate::ai::v4::plan_contract::PlanContractRegistry::default(),
    );
    allocate_front_force(&input, &mut state, &mut registry);

    // 砲台非購入・非貯金で MdTank が最大 2 両買われ、残りは軽歩兵で埋められる。
    let md_count = state
        .commands
        .iter()
        .filter(|c| c.command.unit_type == UnitType::MdTank)
        .count();
    assert_eq!(
        md_count, 2,
        "砲台非購入手番で MdTank が最大 2 両買われるべき: {:?}",
        state.commands
    );

    // 既にパイプライン目標数（width=1 + lead_turns<=6 => 最大 7）以上の中戦車が居れば買わない。
    for _ in 0..7 {
        let mut m = unit(UnitType::MdTank, 10_000, 6);
        m.stats = md_tank.clone();
        scan.my_units.push(m);
    }
    let input_full = ProductionInputs {
        policy: ProductionPolicy::Standard,
        scan: &scan,
        player_id: PlayerId(1),
        allow_structural_slots: true,
        committed_combat_assignments: &committed,
        advancing_route_entities: &route,
        turn: 10,
        unified_capture_extras: None,
    };
    let mut state_full = prepare_operations(
        &input_full,
        &registry,
        &mut crate::ai::v4::plan_contract::PlanContractRegistry::default(),
    );
    allocate_front_force(&input_full, &mut state_full, &mut registry);
    let md_count_full = state_full
        .commands
        .iter()
        .filter(|c| c.command.unit_type == UnitType::MdTank)
        .count();
    assert_eq!(
        md_count_full, 0,
        "パイプライン目標数に到達後は MdTank を追加購入しないべき"
    );
}

#[test]
fn ferry_congestion_pauses_extra_main_gun_and_frees_funds_for_assault_direct() {
    use crate::ai::v4::capital_route::force_demand::{RouteOrder, RoutePostureDecision};
    let master_data = MasterDataRegistry::load().unwrap();
    let mut map = flat_map(12, 3);
    map.set_terrain(0, 0, Terrain::Capital).unwrap();
    for x in [1, 2, 3, 4, 5] {
        map.set_terrain(x, 0, Terrain::Factory).unwrap();
    }
    map.set_terrain(11, 0, Terrain::Capital).unwrap();

    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Artillery, 70);
    chart.insert_damage(UnitType::Recon, UnitType::Artillery, 5);
    chart.insert_damage(UnitType::MdTank, UnitType::Artillery, 82);

    let mut scan = crate::ai::v4::test_support::multi_factory_scan();
    scan.map = map.into();
    scan.master_data = master_data.into();
    scan.damage_chart = chart.into();
    scan.capital_position = Some(pos(0, 0));
    scan.free_facilities = vec![
        (pos(1, 0), Terrain::Factory),
        (pos(2, 0), Terrain::Factory),
        (pos(3, 0), Terrain::Factory),
        (pos(4, 0), Terrain::Factory),
        (pos(5, 0), Terrain::Factory),
    ];
    scan.production_facilities = scan.free_facilities.clone();
    scan.open_properties = vec![pos(11, 0)];

    let infantry = walker(UnitType::Infantry, 1_000, 3);
    let recon = UnitStats {
        movement_type: crate::resources::MovementType::Tank,
        max_movement: 8,
        ..stats(UnitType::Recon, 4_000)
    };
    let md_tank = UnitStats {
        movement_type: crate::resources::MovementType::Tank,
        max_movement: 6,
        ..stats(UnitType::MdTank, 10_000)
    };
    let mut gun = stats(UnitType::Artillery, 20_000);
    gun.movement_type = crate::resources::MovementType::Artillery;
    gun.max_movement = 1;
    gun.min_range = 3;
    gun.max_range = 6;
    let truck = UnitStats {
        movement_type: crate::resources::MovementType::Tank,
        max_movement: 5,
        max_cargo: 1,
        loadable_unit_types: vec![UnitType::Artillery],
        ..stats(UnitType::SupplyTruck, 3_500)
    };
    scan.available_types = vec![
        (UnitType::Infantry, infantry.clone()),
        (UnitType::Recon, recon.clone()),
        (UnitType::MdTank, md_tank),
        (UnitType::Artillery, gun.clone()),
        (UnitType::SupplyTruck, truck.clone()),
    ];

    // 輸送車に積まれたままの砲台が 6 門（ferried_units.len() >= 6）滞留している盤面。
    for i in 0..6 {
        let mut fg = unit(UnitType::Artillery, 20_000, 4 + (i % 4));
        fg.stats = gun.clone();
        scan.ferried_units.push(fg);
        let mut tr = unit(UnitType::SupplyTruck, 3_500, 4 + (i % 4));
        tr.stats = truck.clone();
        scan.my_units.push(tr);
        let mut rc = unit(UnitType::Recon, 4_000, 8);
        rc.stats = recon.clone();
        scan.my_units.push(rc);
    }
    for _ in 0..2 {
        let mut inf = unit(UnitType::Infantry, 1_000, 8);
        inf.stats = infantry.clone();
        scan.my_units.push(inf);
    }

    let mut enemy_art = unit(UnitType::Artillery, 20_000, 11);
    enemy_art.stats.movement_type = crate::resources::MovementType::Artillery;
    enemy_art.stats.min_range = 3;
    enemy_art.stats.max_range = 6;
    scan.enemy_units = vec![enemy_art];

    // 資金は 25,000G（砲台も買える額）だが、輸送滞留中のため砲台を見送り MdTank を買う。
    scan.funds = 25_000;
    scan.my_income = 25_000;
    scan.route_posture = Some(RoutePostureDecision {
        main: Some(pos(11, 0)),
        main_route_key: Some(pos(11, 0)),
        initial_route_targets: Default::default(),
        regions: Default::default(),
        orders: vec![RouteOrder {
            key_point: pos(11, 0),
            defend: false,
            staging: pos(5, 0),
            force: 50_000,
        }],
    });

    let route = crate::ai::v4::capital_route::model::AdvancingCapitalRouteEntities::default();
    let committed = HashMap::default();
    let input = ProductionInputs {
        policy: ProductionPolicy::Standard,
        scan: &scan,
        player_id: PlayerId(1),
        allow_structural_slots: true,
        committed_combat_assignments: &committed,
        advancing_route_entities: &route,
        turn: 12,
        unified_capture_extras: None,
    };
    let mut registry = V4RollingPlanRegistry::default();
    let mut state = prepare_operations(
        &input,
        &registry,
        &mut crate::ai::v4::plan_contract::PlanContractRegistry::default(),
    );
    allocate_front_force(&input, &mut state, &mut registry);

    let art_count = state
        .commands
        .iter()
        .filter(|c| c.command.unit_type == UnitType::Artillery)
        .count();
    let md_count = state
        .commands
        .iter()
        .filter(|c| c.command.unit_type == UnitType::MdTank)
        .count();
    assert_eq!(
        art_count, 0,
        "輸送滞留中は主攻の追加砲台を見送るべき: {:?}",
        state.commands
    );
    assert!(
        md_count >= 1,
        "浮いた資金で突破直接主力（MdTank）が買われるべき: {:?}",
        state.commands
    );
}

#[test]
fn front_force_populates_deployment_with_priority_enemies_and_capture_intent() {
    use crate::ai::v4::capital_route::force_demand::{RouteOrder, RoutePostureDecision};
    let master_data = MasterDataRegistry::load().unwrap();
    let mut map = flat_map(12, 3);
    map.set_terrain(0, 0, Terrain::Capital).unwrap();
    for x in [1, 2, 3, 4, 5] {
        map.set_terrain(x, 0, Terrain::Factory).unwrap();
    }
    map.set_terrain(6, 0, Terrain::City).unwrap();
    map.set_terrain(11, 0, Terrain::Capital).unwrap();

    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Artillery, 70);
    chart.insert_damage(UnitType::Recon, UnitType::Artillery, 5);
    chart.insert_damage(UnitType::MdTank, UnitType::Artillery, 82);
    chart.insert_damage(UnitType::MdTank, UnitType::Tank, 70);

    let mut scan = crate::ai::v4::test_support::multi_factory_scan();
    scan.map = map.into();
    scan.master_data = master_data.into();
    scan.damage_chart = chart.into();
    scan.capital_position = Some(pos(0, 0));
    scan.free_facilities = vec![
        (pos(1, 0), Terrain::Factory),
        (pos(2, 0), Terrain::Factory),
        (pos(3, 0), Terrain::Factory),
        (pos(4, 0), Terrain::Factory),
        (pos(5, 0), Terrain::Factory),
    ];
    scan.production_facilities = scan.free_facilities.clone();
    scan.neutral_properties = vec![pos(6, 0)];
    scan.open_properties = vec![pos(6, 0), pos(11, 0)];

    let infantry = walker(UnitType::Infantry, 1_000, 3);
    let recon = UnitStats {
        movement_type: crate::resources::MovementType::Tank,
        max_movement: 8,
        ..stats(UnitType::Recon, 4_000)
    };
    let md_tank = UnitStats {
        movement_type: crate::resources::MovementType::Tank,
        max_movement: 6,
        ..stats(UnitType::MdTank, 10_000)
    };
    let mut gun = stats(UnitType::Artillery, 20_000);
    gun.movement_type = crate::resources::MovementType::Artillery;
    gun.max_movement = 1;
    gun.min_range = 3;
    gun.max_range = 6;
    let truck = UnitStats {
        movement_type: crate::resources::MovementType::Tank,
        max_movement: 5,
        max_cargo: 1,
        loadable_unit_types: vec![UnitType::Artillery],
        ..stats(UnitType::SupplyTruck, 3_500)
    };
    scan.available_types = vec![
        (UnitType::Infantry, infantry.clone()),
        (UnitType::Recon, recon.clone()),
        (UnitType::MdTank, md_tank),
        (UnitType::Artillery, gun),
        (UnitType::SupplyTruck, truck),
    ];

    for _ in 0..3 {
        let mut rc = unit(UnitType::Recon, 4_000, 8);
        rc.stats = recon.clone();
        scan.my_units.push(rc);
    }

    let mut world = World::new();
    let near_tank_entity = world.spawn_empty().id();
    let far_art_entity = world.spawn_empty().id();

    let mut near_tank = unit(UnitType::Tank, 7_000, 10);
    near_tank.entity = Some(near_tank_entity);
    near_tank.stats.movement_type = crate::resources::MovementType::Tank;
    near_tank.stats.can_capture = false;

    let mut far_art = unit(UnitType::Artillery, 20_000, 11);
    far_art.entity = Some(far_art_entity);
    far_art.stats.movement_type = crate::resources::MovementType::Artillery;
    far_art.stats.min_range = 3;
    far_art.stats.max_range = 6;

    scan.enemy_units = vec![near_tank, far_art];
    scan.funds = 15_000;
    scan.my_income = 15_000;
    scan.route_posture = Some(RoutePostureDecision {
        main: Some(pos(11, 0)),
        main_route_key: Some(pos(11, 0)),
        initial_route_targets: Default::default(),
        regions: Default::default(),
        orders: vec![RouteOrder {
            key_point: pos(11, 0),
            defend: false,
            staging: pos(5, 0),
            force: 50_000,
        }],
    });

    let route = crate::ai::v4::capital_route::model::AdvancingCapitalRouteEntities::default();
    let committed = HashMap::default();
    let input = ProductionInputs {
        policy: ProductionPolicy::Standard,
        scan: &scan,
        player_id: PlayerId(1),
        allow_structural_slots: true,
        committed_combat_assignments: &committed,
        advancing_route_entities: &route,
        turn: 10,
        unified_capture_extras: None,
    };
    let mut registry = V4RollingPlanRegistry::default();
    let mut state = prepare_operations(
        &input,
        &registry,
        &mut crate::ai::v4::plan_contract::PlanContractRegistry::default(),
    );
    allocate_urgent_captures(&input, &mut state);
    allocate_front_force(&input, &mut state, &mut registry);

    let inf_cmd = state
        .commands
        .iter()
        .find(|c| c.command.unit_type == UnitType::Infantry && c.capture_intent.is_some())
        .expect("緊急占領歩兵に capture_intent が付くべき");
    assert_eq!(
        inf_cmd
            .capture_intent
            .as_ref()
            .and_then(|i| i.mission_target),
        Some(pos(6, 0))
    );

    let md_cmd = state
        .commands
        .iter()
        .find(|c| c.command.unit_type == UnitType::MdTank)
        .expect("突破直接主力 (MdTank) が生産されるべき");
    let dep = md_cmd
        .deployment
        .as_ref()
        .expect("MdTank には deployment が付与されるべき");
    assert_eq!(dep.anchor, pos(11, 0));
    assert_eq!(dep.slot_kind, SlotKind::Combat);
    assert_eq!(
        dep.priority_enemies,
        vec![far_art_entity, near_tank_entity],
        "突破主力の priority_enemies は間接砲台が先頭になるべき"
    );
}
