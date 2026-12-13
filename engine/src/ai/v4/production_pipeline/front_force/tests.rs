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
/// 必要数先行の購入を試す盤面: 主戦場 (5,1)、砲台の射程に高価な敵戦車 (8,1)。
/// 地形の幅は自軍首都が無いので 1、前衛の目標は 3。
fn need_first_scan() -> BoardScan {
    use crate::ai::v4::capital_route::force_demand::RoutePostureDecision;
    use UnitType::{Artillery, Recon, SupplyTruck, Tank};
    let mut scan = crate::ai::v4::test_support::multi_factory_scan();
    scan.my_income = 10_000;
    // 施設が先に尽きないよう、工場を 10 基にする（資金が購入の上限になる盤面）。
    scan.free_facilities = (0..5)
        .flat_map(|y| [(pos(0, y), Terrain::Factory), (pos(1, y), Terrain::Factory)])
        .collect();
    scan.production_facilities.clone_from(&scan.free_facilities);
    scan.route_posture = Some(RoutePostureDecision {
        main: Some(pos(5, 1)),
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
    let mut enemy = unit(Tank, 7_000, 8);
    enemy.pos = pos(8, 1);
    enemy.stats = tank;
    enemy.stats.cost = 7_000;
    scan.enemy_units = vec![enemy];
    scan
}

/// 主戦場の近くに立つ自軍の軽歩兵 `count` 体（守りを満たす）。
fn screens(count: usize) -> Vec<UnitSnapshot> {
    (0..count)
        .map(|index| {
            let mut guard = unit(UnitType::Infantry, 1_000, 4);
            guard.pos = pos(4, index);
            guard.stats.max_movement = 3;
            guard.stats.can_capture = true;
            guard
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
    // 軽歩兵 3 体と装甲車 3 両が既に前にいる（守りも前衛の車両も足りている）。
    let mut units = screens(3);
    let recon_stats = scan
        .available_types
        .iter()
        .find(|(kind, _)| *kind == UnitType::Recon)
        .unwrap()
        .1
        .clone();
    for index in 0..3 {
        let mut recon = unit(UnitType::Recon, 4_200, 5);
        recon.pos = pos(5, index);
        recon.stats = recon_stats.clone();
        units.push(recon);
    }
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
    scan.my_units = screens(3);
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
    scan.my_units = screens(3);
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
    let mut guards = screens(3);
    // 既存の装甲車 2 両。目標 3 なので不足は 1 両。
    for index in 0..2 {
        let mut recon = unit(UnitType::Recon, 4_200, 4);
        recon.pos = pos(5, index);
        recon.stats = scan
            .available_types
            .iter()
            .find(|(kind, _)| *kind == UnitType::Recon)
            .unwrap()
            .1
            .clone();
        guards.push(recon);
    }
    scan.my_units = guards;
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

/// 置き場所 1 つ分（マス, 最良の 1 射の価値）。
fn site(x: usize, value: i64) -> (GridPosition, i64) {
    (pos(x, 0), value)
}

#[test]
fn a_thin_screen_waits_whatever_else_holds() {
    use need::{GunDecision, GunWait};
    let sites = [site(1, 50_000), site(2, 50_000)];
    assert_eq!(
        need::gun_decision(&sites, 0, 20_000, 3_500, false),
        GunDecision::Wait(GunWait::ThinScreen)
    );
}

#[test]
fn a_gun_is_given_up_when_every_site_is_taken() {
    use need::GunDecision;
    let sites = [site(1, 50_000), site(2, 50_000)];
    assert_eq!(
        need::gun_decision(&sites, 2, 20_000, 3_500, true),
        GunDecision::GiveUp
    );
}

#[test]
fn a_gun_waits_when_four_shots_do_not_repay_gun_and_carrier() {
    use need::{GunDecision, GunWait};
    // 5_000 × 4 = 20_000 < 23_500
    assert_eq!(
        need::gun_decision(&[site(1, 5_000)], 0, 20_000, 3_500, true),
        GunDecision::Wait(GunWait::NoPayback)
    );
    // 6_000 × 4 = 24_000 ≥ 23_500
    assert_eq!(
        need::gun_decision(&[site(1, 6_000)], 0, 20_000, 3_500, true),
        GunDecision::Buy
    );
}

#[test]
fn gun_sites_need_a_hurtable_enemy_in_range_near_the_front() {
    let master_data = MasterDataRegistry::load().unwrap();
    let map = flat_map(30, 1);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Tank, 90);
    let gun = stats(UnitType::Artillery, 20_000);
    let (min_range, max_range) = (gun.min_range as usize, gun.max_range as usize);
    let anchor = pos(10, 0);
    let enemy_x = 10 + max_range;
    let enemies = [unit(UnitType::Tank, 6_000, enemy_x)];
    let sites = need::gun_sites(
        &map,
        &master_data,
        anchor,
        &gun,
        &enemies,
        &HashSet::default(),
        &chart,
    );
    let cells = sites.iter().map(|(cell, _)| cell.x).collect::<Vec<_>>();
    // 敵を射程に収め、主戦場から 3 マス以内のマスだけ。
    for x in &cells {
        let range = enemy_x.abs_diff(*x);
        assert!((min_range..=max_range).contains(&range), "射程外のマス {x}");
        assert!(x.abs_diff(10) <= 3, "主戦場から遠いマス {x}");
    }
    assert!(cells.contains(&10));
    // 1 射の価値は 基本ダメージ×敵の価格×敵HP÷10000（= 90×6000×100÷10000）。
    assert!(sites.iter().all(|(_, value)| *value == 5_400));
    // 損害を与えられない敵しかいなければ、置き場所は無い。
    let untouchable = [unit(UnitType::Infantry, 1_000, enemy_x)];
    assert!(
        need::gun_sites(
            &map,
            &master_data,
            anchor,
            &gun,
            &untouchable,
            &HashSet::default(),
            &chart
        )
        .is_empty()
    );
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
