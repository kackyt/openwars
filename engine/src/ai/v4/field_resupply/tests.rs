use super::*;
use crate::ai::v4::maritime::test_support::{load, naval_world, property, spawn};
use crate::components::{ActionCompleted, Fuel, GridPosition, Health, UnitStats};
use crate::resources::{DamageChart, UnitType};

#[test]
fn truck_resupplies_stranded_tank_without_a_gun() {
    let mut world = naval_world(&["........"]);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 1, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 3, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;
    let result = decide_field_resupply(&mut world, PlayerId(1), &HashSet::default());
    let Some((
        entity,
        AiCommand::Supply {
            target_pos,
            target_entity,
        },
    )) = result
    else {
        panic!("補給命令が必要");
    };
    assert_eq!((entity, target_entity), (truck, tank));
    // 命令発行から移動・補給まで実際のシステムを通し、対象の行動状態を確認する。
    world.insert_resource(crate::resources::MatchState {
        current_phase: crate::resources::Phase::Main,
        ..Default::default()
    });
    world.insert_resource(crate::resources::Players(vec![
        crate::resources::Player::new(1, "P1".into()),
    ]));
    world.insert_resource(Messages::<crate::events::MoveUnitCommand>::default());
    world.insert_resource(Messages::<crate::events::UnitMovedEvent>::default());
    world.insert_resource(Messages::<crate::events::SupplyUnitCommand>::default());
    world.insert_resource(Messages::<crate::events::UnitSuppliedEvent>::default());
    crate::ai::runtime::issue::execute_ai_command(
        &mut world,
        truck,
        AiCommand::Supply {
            target_pos,
            target_entity,
        },
    );
    let mut schedule = Schedule::default();
    schedule.add_systems(
        (
            crate::systems::movement::move_unit_system,
            crate::systems::supply::supply_unit_system,
        )
            .chain(),
    );
    schedule.run(&mut world);
    assert_eq!(
        world.get::<Fuel>(tank).unwrap().current,
        world.get::<UnitStats>(tank).unwrap().max_fuel
    );
    assert!(!world.get::<ActionCompleted>(tank).unwrap().0);
}

#[test]
fn empty_fuel_precedes_empty_ammo_when_both_are_critical() {
    let mut world = naval_world(&["........", "........"]);
    spawn(&mut world, 1, UnitType::SupplyTruck, 2, 0);
    let stranded = spawn(&mut world, 1, UnitType::Tank, 1, 0);
    world.get_mut::<Fuel>(stranded).unwrap().current = 0;
    let costly = spawn(&mut world, 1, UnitType::MdTank, 3, 0);
    world
        .get_mut::<crate::components::Ammo>(costly)
        .unwrap()
        .ammo1 = 0;
    assert!(
        matches!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()), Some((_, AiCommand::Supply { target_entity, .. })) if target_entity == stranded)
    );
}

#[test]
fn empty_world_is_skipped_before_board_observation() {
    let mut world = World::new();
    assert!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()).is_none());
    assert!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()).is_none());
}

#[test]
fn completed_assignment_skips_subsequent_board_observation() {
    let mut world = naval_world(&["........"]);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 1, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 3, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;
    assert!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()).is_some());
    world.get_mut::<ActionCompleted>(truck).unwrap().0 = true;
    // 盤面が存在しない状態でも、失効後には再観測に進まない。
    world.remove_resource::<crate::resources::Map>();
    assert!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()).is_none());
    assert!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()).is_none());
}

#[test]
fn loaded_truck_is_not_dispatched() {
    let mut world = naval_world(&["........"]);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 1, 0);
    load(&mut world, truck, UnitType::Artillery, 1);
    let tank = spawn(&mut world, 1, UnitType::Tank, 3, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;
    assert!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()).is_none());
}

#[test]
fn own_city_is_not_a_field_supply_target() {
    let mut world = naval_world(&["...C...."]);
    property(&mut world, 1, 3, 0);
    spawn(&mut world, 1, UnitType::SupplyTruck, 1, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 3, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;
    assert!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()).is_none());
}

#[test]
fn distant_truck_advances_toward_stranded_tank() {
    let mut world = naval_world(&["...................."]);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 1, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 12, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;
    let result = decide_field_resupply(&mut world, PlayerId(1), &HashSet::default());
    assert!(
        matches!(result, Some((entity, AiCommand::Wait { target_pos })) if entity == truck && target_pos.x > 1 && target_pos.x < 12)
    );
}

#[test]
fn fuel_threshold_is_one_full_move() {
    let mut world = naval_world(&["........"]);
    spawn(&mut world, 1, UnitType::SupplyTruck, 1, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 3, 0);
    let movement = world.get::<UnitStats>(tank).unwrap().max_movement;
    world.get_mut::<Fuel>(tank).unwrap().current = movement;
    assert!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()).is_none());
    world.get_mut::<Fuel>(tank).unwrap().current = movement - 1;
    // 初回の割当は手番中に再計算しないため、新たな手番として初期化する。
    world.remove_resource::<FieldResupplyAssignments>();
    assert!(
        matches!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()), Some((_, AiCommand::Supply { target_entity, .. })) if target_entity == tank)
    );
}

#[test]
fn no_suicidal_stop_is_selected() {
    let mut world = naval_world(&["........", "........"]);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 1, 0);
    world.get_mut::<Health>(truck).unwrap().current = 1;
    let tank = spawn(&mut world, 1, UnitType::Tank, 3, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;
    spawn(&mut world, 2, UnitType::Tank, 3, 1);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Tank, UnitType::SupplyTruck, 100);
    world.insert_resource(chart);
    let board = PlayerBoard::observe(&mut world, PlayerId(1));
    let occupancy = board.occupancy();
    let chart = world.resource::<DamageChart>();
    let threat = ThreatMap::new(&board, chart, &occupancy, PlayerId(1));
    let unit = board
        .units
        .iter()
        .find(|unit| unit.entity == truck)
        .unwrap();
    let damages = crate::ai::v4::artillery_ferry::stops(&board, &occupancy, unit)
        .into_iter()
        .map(|cell| (cell, threat.damage_hp(unit, cell)))
        .collect::<Vec<_>>();
    let result = decide_field_resupply(&mut world, PlayerId(1), &HashSet::default());
    assert!(result.is_none(), "{result:?} 脅威 {damages:?}");
}

#[test]
fn spare_truck_supplies_while_other_fetches_gun() {
    let mut world = naval_world(&["................"]);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::HeavySpGun, 88);
    world.insert_resource(chart);
    let fetcher = spawn(&mut world, 1, UnitType::SupplyTruck, 8, 0);
    let spare = spawn(&mut world, 1, UnitType::SupplyTruck, 2, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 4, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;
    spawn(&mut world, 1, UnitType::Artillery, 14, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 0, 0);
    let (entity, command) = crate::ai::v4::artillery_ferry::decide_artillery_ferry(
        &mut world,
        PlayerId(1),
        &HashSet::default(),
    )
    .unwrap();
    assert_eq!(entity, fetcher);
    let AiCommand::Wait { target_pos } = command else {
        panic!("砲台を迎えに行くはず")
    };
    *world.get_mut::<GridPosition>(fetcher).unwrap() = target_pos;
    world.get_mut::<ActionCompleted>(fetcher).unwrap().0 = true;
    assert!(
        matches!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()), Some((entity, AiCommand::Supply { target_entity, .. })) if entity == spare && target_entity == tank)
    );
}

#[test]
fn truck_without_enough_fuel_to_reach_target_is_not_dispatched() {
    let mut world = naval_world(&["................"]);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 1, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 8, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;
    // (1,0) から補給位置 (7,0) までコスト 6。燃料 1 では途中で立ち往生するため割り当てない。
    world.get_mut::<Fuel>(truck).unwrap().current = 1;
    assert!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()).is_none());
    // 燃料 6 あれば補給位置まで到達できるため前進する。
    world.remove_resource::<FieldResupplyAssignments>();
    world.get_mut::<Fuel>(truck).unwrap().current = 6;
    assert!(matches!(
        decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()),
        Some((entity, AiCommand::Wait { .. })) if entity == truck
    ));
}

#[test]
fn distant_truck_does_not_chase_moving_low_fuel_target() {
    let mut world = naval_world(&["................"]);
    spawn(&mut world, 1, UnitType::SupplyTruck, 1, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 12, 0);
    // 燃料 1 は LowFuel だが、今手番に届かず対象が自力で動けるため追いかけない。
    world.get_mut::<Fuel>(tank).unwrap().current = 1;
    assert!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()).is_none());
}

#[test]
fn artillery_roles_take_priority_over_field_resupply() {
    let mut world = naval_world(&["................"]);
    let tender = spawn(&mut world, 1, UnitType::SupplyTruck, 7, 0);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 8, 0);
    world.get_mut::<crate::components::Ammo>(gun).unwrap().ammo1 = 0;
    // 砲台の近くに敵がいて弾が尽きているため、隣の輸送車は交戦中の砲台の付き添い（Tender）になる。
    spawn(&mut world, 2, UnitType::Tank, 10, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 6, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;
    let roles =
        crate::ai::v4::artillery_ferry::carrier_roles(&mut world, PlayerId(1), &HashSet::default());
    assert_eq!(roles.get(&tender), Some(&ArtilleryCarrierRole::Tender));
    assert!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()).is_none());
}

#[test]
fn committed_resupply_truck_is_not_hijacked_by_distant_gun_meet() {
    let mut world = naval_world(&["........................"]);
    world.insert_resource(crate::resources::MatchState {
        current_turn_number: crate::resources::TurnNumber(1),
        ..Default::default()
    });
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 1, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 12, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;

    let Some((entity, AiCommand::Wait { target_pos })) =
        decide_field_resupply(&mut world, PlayerId(1), &HashSet::default())
    else {
        panic!("T1 で戦車へ向かって前進するはず");
    };
    assert_eq!(entity, truck);

    // 実戦と同様に T1 内で行動済み後の 2 回目呼び出しを挟んでから T2 へ進める。
    *world.get_mut::<GridPosition>(truck).unwrap() = target_pos;
    world.get_mut::<ActionCompleted>(truck).unwrap().0 = true;
    assert!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()).is_none());

    // T2 へ進め、遠方に新しい砲台が出現しても途中奪取されない。
    world.get_mut::<ActionCompleted>(truck).unwrap().0 = false;
    world
        .resource_mut::<crate::resources::MatchState>()
        .current_turn_number = crate::resources::TurnNumber(2);
    spawn(&mut world, 1, UnitType::Artillery, 22, 0);

    let roles =
        crate::ai::v4::artillery_ferry::carrier_roles(&mut world, PlayerId(1), &HashSet::default());
    assert!(
        !roles.contains_key(&truck),
        "継続中の野戦補給輸送車が砲台迎えに奪われてはいけない: {roles:?}"
    );
    assert!(
        matches!(
            decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()),
            Some((e, _)) if e == truck
        ),
        "T2 も同じ戦車の補給を継続するはず"
    );
}

#[test]
fn committed_resupply_truck_on_own_factory_is_not_vacated_backward() {
    let mut world = naval_world(&[".....F.................."]);
    property(&mut world, 1, 5, 0);
    world.insert_resource(crate::resources::MatchState {
        current_turn_number: crate::resources::TurnNumber(1),
        ..Default::default()
    });
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 1, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 12, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;

    // T1 で前進し、工場 (5, 0) の上で停止した状態で T2 を迎える。
    assert!(matches!(
        decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()),
        Some((entity, AiCommand::Wait { .. })) if entity == truck
    ));
    *world.get_mut::<GridPosition>(truck).unwrap() = GridPosition { x: 5, y: 0 };
    world.get_mut::<ActionCompleted>(truck).unwrap().0 = true;
    assert!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()).is_none());

    world.get_mut::<ActionCompleted>(truck).unwrap().0 = false;
    world
        .resource_mut::<crate::resources::MatchState>()
        .current_turn_number = crate::resources::TurnNumber(2);
    // 左側に敵がいて vacate_facility なら左へ退避する配置、かつ砲台が1基いる状態。
    spawn(&mut world, 2, UnitType::Tank, 0, 0);
    spawn(&mut world, 1, UnitType::Artillery, 22, 0);

    let ferry_cmd = crate::ai::v4::artillery_ferry::decide_artillery_ferry(
        &mut world,
        PlayerId(1),
        &HashSet::default(),
    );
    assert!(
        !matches!(ferry_cmd, Some((entity, _)) if entity == truck),
        "継続中の野戦補給輸送車を工場から逆方向へ退避させてはいけない: {ferry_cmd:?}"
    );
    assert!(
        matches!(
            decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()),
            Some((entity, AiCommand::Wait { target_pos })) if entity == truck && target_pos.x > 5
        ),
        "工場から戦車方向へ前進を続けるはず"
    );
}

#[test]
fn truck_with_enough_fuel_tiles_crosses_forest_to_resupply() {
    let mut world = naval_world(&[".........."]);
    {
        let mut map = world.resource_mut::<crate::resources::Map>();
        for x in 2..=7 {
            map.set_terrain(x, 0, crate::resources::Terrain::Forest)
                .unwrap();
        }
    }
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 1, 0);
    // (1,0) から補給位置 (7,0) まで 6 マス。燃料は使った移動力分だけ減るため、
    // 森（移動コスト2）6マスで消費燃料は 12。燃料が12あれば到達できる。
    world.get_mut::<Fuel>(truck).unwrap().current = 12;
    let tank = spawn(&mut world, 1, UnitType::Tank, 8, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;

    assert!(
        matches!(
            decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()),
            Some((entity, AiCommand::Wait { target_pos })) if entity == truck && target_pos.x > 1
        ),
        "移動力ベースの消費燃料で足りるなら派遣されるはず"
    );
}

#[test]
fn truck_does_not_head_toward_target_across_impassable_barrier() {
    // 1マスの海を挟んだ対岸の燃料0戦車に対して、海マスを目標にした逆探索で前進しない。
    let mut world = naval_world(&["...~."]);
    spawn(&mut world, 1, UnitType::SupplyTruck, 1, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 4, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;

    assert!(decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()).is_none());
}

#[test]
fn closer_stranded_tank_is_resupplied_before_fetching_distant_gun() {
    // ケース1: 燃料0の戦車（今手番で即補給可能）の方が遠い砲台より早いなら野戦補給を優先。
    let mut world = naval_world(&["........................"]);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 5, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 3, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;
    spawn(&mut world, 1, UnitType::Artillery, 20, 0);

    let ferry_cmd = crate::ai::v4::artillery_ferry::decide_artillery_ferry(
        &mut world,
        PlayerId(1),
        &HashSet::default(),
    );
    assert!(
        !matches!(ferry_cmd, Some((entity, _)) if entity == truck),
        "近い燃料0戦車より遠い砲台迎えを優先してはいけない: {ferry_cmd:?}"
    );
    assert!(matches!(
        decide_field_resupply(&mut world, PlayerId(1), &HashSet::default()),
        Some((entity, AiCommand::Supply { target_entity, .. }))
            if entity == truck && target_entity == tank
    ));

    // ケース2: 近い砲台の方が早く迎えられるなら砲台迎えを優先。
    let mut world = naval_world(&["........................"]);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Infantry, 88);
    world.insert_resource(chart);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 5, 0);
    spawn(&mut world, 1, UnitType::Artillery, 8, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 20, 0);
    world.get_mut::<Fuel>(tank).unwrap().current = 0;
    spawn(&mut world, 2, UnitType::Infantry, 23, 0);

    let roles =
        crate::ai::v4::artillery_ferry::carrier_roles(&mut world, PlayerId(1), &HashSet::default());
    assert_eq!(roles.get(&truck), Some(&ArtilleryCarrierRole::Meet));
}

/// 運搬にも野戦補給にも就いていない輸送車は、敵の攻撃が届かないマスから、弾の減った未行動の
/// 味方へ補給する（攻撃の部隊として前へ出さない）。
#[test]
fn idle_truck_supplies_a_depleted_ally_from_a_safe_cell() {
    let mut world = naval_world(&["................"]);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Infantry, UnitType::SupplyTruck, 30);
    world.insert_resource(chart);
    // 敵の歩兵(x=0)の攻撃は x=4 まで届く。弾の減った味方の戦車(x=5)の隣は x=4（届く）と x=6（届かない）。
    spawn(&mut world, 2, UnitType::Infantry, 0, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 5, 0);
    world
        .get_mut::<crate::components::Ammo>(tank)
        .unwrap()
        .ammo1 = 1;
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 10, 0);

    let decision = decide_supply_standby(&mut world, PlayerId(1), &HashSet::default());
    assert!(
        matches!(
            decision,
            Some((entity, AiCommand::Supply { target_pos, target_entity }))
                if entity == truck
                    && target_entity == tank
                    && target_pos == GridPosition { x: 6, y: 0 }
        ),
        "攻撃の届かない x=6 から補給するはず: {decision:?}"
    );
}

/// 補給の要る味方が居なければ、敵の攻撃が届かない所で味方の近くに控える（敵の隣へ出ない）。
#[test]
fn idle_truck_without_a_supply_target_waits_out_of_enemy_reach() {
    let mut world = naval_world(&["................"]);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Infantry, UnitType::SupplyTruck, 30);
    world.insert_resource(chart);
    spawn(&mut world, 2, UnitType::Infantry, 0, 0);
    spawn(&mut world, 1, UnitType::Tank, 5, 0);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 10, 0);

    let decision = decide_supply_standby(&mut world, PlayerId(1), &HashSet::default());
    assert!(
        matches!(
            decision,
            Some((entity, AiCommand::Wait { target_pos }))
                if entity == truck && target_pos == GridPosition { x: 6, y: 0 }
        ),
        "味方の隣で攻撃の届かない x=6 に控えるはず: {decision:?}"
    );
}

/// 自軍の港に居る輸送車は、味方の隣であってもそこで控えず、港を空ける（戦艦を作れるように）。
#[test]
fn idle_truck_leaves_an_own_port_even_when_it_is_next_to_an_ally() {
    let mut world = naval_world(&["......P........."]);
    property(&mut world, 1, 6, 0);
    spawn(&mut world, 1, UnitType::Tank, 5, 0);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 6, 0);

    let decision = decide_supply_standby(&mut world, PlayerId(1), &HashSet::default());
    assert!(
        matches!(
            decision,
            Some((entity, AiCommand::Wait { target_pos }))
                if entity == truck && [4, 7].contains(&target_pos.x)
        ),
        "港の外の、味方に最も近いマスに控えるはず: {decision:?}"
    );
}

/// 首都の生産範囲（3マス）にある都市でも部隊を作れるので、港と同じように空ける。範囲の外の都市は
/// 生産に使わないので、味方の隣に居続けてよい。
#[test]
fn idle_truck_leaves_an_own_city_only_within_the_production_range() {
    for (row, capital, leaves) in [
        ("...H..C.........", 3, true),
        ("..H...C.........", 2, false),
    ] {
        let mut world = naval_world(&[row]);
        property(&mut world, 1, capital, 0);
        property(&mut world, 1, 6, 0);
        spawn(&mut world, 1, UnitType::Tank, 5, 0);
        let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 6, 0);

        let decision = decide_supply_standby(&mut world, PlayerId(1), &HashSet::default());
        let Some((entity, AiCommand::Wait { target_pos })) = decision else {
            panic!("{row}: 控えのマスを選ぶはず: {decision:?}");
        };
        assert_eq!(entity, truck);
        assert_eq!(target_pos.x != 6, leaves, "{row}: {target_pos:?}");
    }
}

/// 砲台の運搬の役（付き添い）に就いている輸送車は、控えの対象にしない。
#[test]
fn truck_with_an_artillery_role_is_not_put_on_standby() {
    let mut world = naval_world(&["................"]);
    let tender = spawn(&mut world, 1, UnitType::SupplyTruck, 7, 0);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 8, 0);
    world.get_mut::<crate::components::Ammo>(gun).unwrap().ammo1 = 0;
    spawn(&mut world, 2, UnitType::Tank, 10, 0);
    let ally = spawn(&mut world, 1, UnitType::Tank, 6, 0);
    world
        .get_mut::<crate::components::Ammo>(ally)
        .unwrap()
        .ammo1 = 1;

    let decision = decide_supply_standby(&mut world, PlayerId(1), &HashSet::default());
    assert!(
        !matches!(decision, Some((entity, _)) if entity == tender),
        "付き添いの輸送車は動かさないはず: {decision:?}"
    );
}

/// 補給の相手が遠くても、次の手番に砲台の乗り込めるマスへ着ける範囲を離れて追いかけない。
/// 近さは直線距離ではなく、輸送車の移動手番で測る（山を回り込む道は直線距離より遠い）。
#[test]
fn idle_truck_stays_within_one_turn_of_the_guns() {
    // 1列の平地。砲台(x=20)と輸送車(x=18)、補給の要る戦車は遠く(x=2)。
    let mut world = naval_world(&["..............................."]);
    // 砲台は行動済みで、今は迎えが要らない（輸送車は運搬の役に就かない）。
    let gun = spawn(&mut world, 1, UnitType::Artillery, 20, 0);
    world.get_mut::<ActionCompleted>(gun).unwrap().0 = true;
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 18, 0);
    let tank = spawn(&mut world, 1, UnitType::Tank, 2, 0);
    world
        .get_mut::<crate::components::Ammo>(tank)
        .unwrap()
        .ammo1 = 1;
    let movement = world.get::<UnitStats>(truck).unwrap().max_movement as usize;

    let decision = decide_supply_standby(&mut world, PlayerId(1), &HashSet::default());
    let Some((entity, AiCommand::Wait { target_pos })) = decision else {
        panic!("控えて待つはず: {decision:?}");
    };
    assert_eq!(entity, truck);
    // 平地 1 マスの移動コストは 1 なので、砲台の乗り込めるマス(x=19)まで 1 手番で着ける所に留まる。
    assert_eq!(
        target_pos.x,
        19 - movement,
        "1手番で砲台の隣へ戻れる範囲のうち、補給の要る味方に最も近い所で待つはず: {target_pos:?}"
    );
}

/// 直線距離が近くても、海を回り込んで何手番もかかる砲台は「すぐ向かえる」に数えない。
/// その砲台に縛られず、補給の要る味方へ向かう。
#[test]
fn gun_across_the_sea_does_not_hold_the_truck_back() {
    // 中の段は海で、x=10 だけが渡れる。砲台(2,0)と輸送車(2,2)は直線で 2 マスだが、道のりは
    // x=10 を回って 17（移動力 5 で 4 手番）。
    let mut world = naval_world(&["................", "~~~~~~~~~~.~~~~~", "................"]);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 2, 0);
    world.get_mut::<ActionCompleted>(gun).unwrap().0 = true;
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 2, 2);
    let tank = spawn(&mut world, 1, UnitType::Tank, 14, 2);
    world
        .get_mut::<crate::components::Ammo>(tank)
        .unwrap()
        .ammo1 = 1;
    let movement = world.get::<UnitStats>(truck).unwrap().max_movement as usize;

    let decision = decide_supply_standby(&mut world, PlayerId(1), &HashSet::default());
    assert!(
        matches!(
            decision,
            Some((entity, AiCommand::Wait { target_pos }))
                if entity == truck && target_pos == GridPosition { x: 2 + movement, y: 2 }
        ),
        "補給の要る戦車へ向かうはず: {decision:?}"
    );
}
