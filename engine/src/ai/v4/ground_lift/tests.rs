use super::*;
use crate::ai::v4::maritime::test_support::{load, naval_world, property, spawn};
use crate::components::ActionCompleted;

/// 両端に首都を置いた1列の陸地。重歩兵の重自走砲への損害だけを入れる。
fn land_world(row: &str) -> World {
    let mut world = naval_world(&[row]);
    let width = row.len();
    property(&mut world, 1, 0, 0);
    property(&mut world, 2, width - 1, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Mech, UnitType::HeavySpGun, 25);
    world.insert_resource(chart);
    world
}

fn decide(world: &mut World) -> Option<(Entity, AiCommand)> {
    decide_ground_lift(world, PlayerId(1), &HashSet::default())
}

#[test]
fn loaded_recon_drops_its_mech_within_striking_range_of_a_heavy_gun() {
    let mut world = land_world("H..................H");
    let recon = spawn(&mut world, 1, UnitType::Recon, 3, 0);
    let mech = load(&mut world, recon, UnitType::Mech, 1);
    spawn(&mut world, 2, UnitType::HeavySpGun, 12, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, recon);
    match command {
        AiCommand::Drop {
            transport_target_pos,
            cargo_drop_pos,
            cargo_entity,
        } => {
            assert_eq!(cargo_entity, mech);
            // 装甲車は移動力6で x=9 まで進み、重自走砲に最も近い隣へ降ろす。
            assert_eq!(transport_target_pos, GridPosition { x: 9, y: 0 });
            assert_eq!(cargo_drop_pos, GridPosition { x: 10, y: 0 });
        }
        other => panic!("重自走砲の近くへ降ろすはず: {other:?}"),
    }
}

#[test]
fn loaded_recon_takes_the_open_road_instead_of_crawling_into_the_mountains() {
    // 敵の重自走砲へ直線で近づくと山（装甲車は1マスに移動力6）へ入る。道は一度後ろへ
    // 戻ってから南の平地を回る。道なりの方が早く着くので、山へは入らない。
    let mut world = naval_world(&["H..^^^^^^^^^^.H", ".~~~~~~~~~~~~~.", "..............."]);
    property(&mut world, 1, 0, 0);
    property(&mut world, 2, 14, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Mech, UnitType::HeavySpGun, 25);
    world.insert_resource(chart);
    let recon = spawn(&mut world, 1, UnitType::Recon, 2, 0);
    load(&mut world, recon, UnitType::Mech, 1);
    spawn(&mut world, 2, UnitType::HeavySpGun, 13, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, recon);
    let AiCommand::Wait { target_pos } = command else {
        panic!("降ろせないので前線へ近づくはず: {command:?}");
    };
    assert_ne!(target_pos, GridPosition { x: 3, y: 0 }, "山へ入った");
    assert_eq!(target_pos.y, 2, "南の平地を回るはず: {target_pos:?}");
}

#[test]
fn loaded_recon_does_not_end_its_move_on_an_own_factory() {
    // 前線へ最も近い止まり先は自軍の工場だが、そこで手番を終えると次の手番の初めに
    // 通常の戦術がどかしてしまう。工場の上には止まらない。
    let mut world = naval_world(&["H.F^^^^^^^^^^^^^^^^H"]);
    property(&mut world, 1, 0, 0);
    property(&mut world, 1, 2, 0);
    property(&mut world, 2, 19, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Mech, UnitType::HeavySpGun, 25);
    world.insert_resource(chart);
    let recon = spawn(&mut world, 1, UnitType::Recon, 1, 0);
    load(&mut world, recon, UnitType::Mech, 1);
    spawn(&mut world, 2, UnitType::HeavySpGun, 18, 0);

    let decision = decide(&mut world);
    assert!(
        !matches!(
            decision,
            Some((_, AiCommand::Wait { target_pos })) if target_pos == GridPosition { x: 2, y: 0 }
        ),
        "工場の上で手番を終えた: {decision:?}"
    );
}

#[test]
fn loaded_recon_heads_for_the_main_front_rather_than_the_nearest_gun() {
    use crate::ai::v4::capital_route::force_demand::{
        RouteOrder, RoutePostureDecision, RoutePostureMemory,
    };
    let mut world = land_world("H........................H");
    let recon = spawn(&mut world, 1, UnitType::Recon, 8, 0);
    load(&mut world, recon, UnitType::Mech, 1);
    // 近くの重自走砲は主攻の方面の外にある。主攻は敵の首都寄りの (20,0)。
    spawn(&mut world, 2, UnitType::HeavySpGun, 3, 0);
    let main = GridPosition { x: 20, y: 0 };
    let mut memory = RoutePostureMemory::default();
    memory.by_player.insert(
        PlayerId(1),
        RoutePostureDecision {
            main: Some(main),
            main_route_key: None,
            initial_route_targets: crate::ai::v4::HashMap::default(),
            regions: Vec::new(),
            orders: vec![RouteOrder {
                key_point: main,
                defend: false,
                staging: main,
                force: 0,
            }],
        },
    );
    world.insert_resource(memory);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, recon);
    let AiCommand::Wait { target_pos } = command else {
        panic!("主攻の方面へ運ぶはず: {command:?}");
    };
    assert!(
        target_pos.x > 8,
        "主攻と逆の重自走砲へ向かった: {target_pos:?}"
    );
}

#[test]
fn empty_recon_meets_a_rear_mech_on_the_front_side_of_its_reach() {
    let mut world = land_world("H..................H");
    let recon = spawn(&mut world, 1, UnitType::Recon, 8, 0);
    spawn(&mut world, 1, UnitType::Mech, 1, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 15, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, recon);
    let AiCommand::Wait { target_pos } = command else {
        panic!("重歩兵の届くセルへ迎えに行くはず: {command:?}");
    };
    // 重歩兵（移動力2）が届くセルのうち、最も前線寄り。
    assert_eq!(target_pos, GridPosition { x: 3, y: 0 });
}

#[test]
fn recon_that_already_dropped_its_rider_fights_instead_of_fetching_another() {
    let mut world = land_world("H..................H");
    let recon = spawn(&mut world, 1, UnitType::Recon, 8, 0);
    spawn(&mut world, 1, UnitType::Mech, 1, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 15, 0);
    // 一度歩兵を降ろした装甲車は、送迎に戻らない。
    world.insert_resource(GroundLiftDelivered {
        carriers: [recon].into_iter().collect(),
    });

    assert!(decide(&mut world).is_none());
}

#[test]
fn dropping_a_rider_releases_the_recon_to_combat() {
    let mut world = land_world("H..................H");
    let recon = spawn(&mut world, 1, UnitType::Recon, 3, 0);
    load(&mut world, recon, UnitType::Mech, 1);
    spawn(&mut world, 2, UnitType::HeavySpGun, 12, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, recon);
    assert!(matches!(command, AiCommand::Drop { .. }), "{command:?}");
    assert!(
        world
            .resource::<GroundLiftDelivered>()
            .carriers
            .contains(&recon)
    );
}

#[test]
fn empty_recon_meets_the_rider_just_produced_rather_than_one_already_walking() {
    // 自軍の工場 (1,0) に生産したばかりの重歩兵、その先に歩き出した重歩兵が居る。
    let mut world = land_world("HF.................H");
    property(&mut world, 1, 1, 0);
    let recon = spawn(&mut world, 1, UnitType::Recon, 8, 0);
    spawn(&mut world, 1, UnitType::Mech, 1, 0);
    spawn(&mut world, 1, UnitType::Mech, 6, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 18, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, recon);
    let AiCommand::Wait { target_pos } = command else {
        panic!("生産したばかりの重歩兵を迎えに行くはず: {command:?}");
    };
    // 工場の重歩兵（移動力2）が届き、工場の外のセル。
    assert!(
        (2..=3).contains(&target_pos.x),
        "歩き出した重歩兵を迎えに行った: {target_pos:?}"
    );
}

#[test]
fn rear_mech_boards_the_recon_that_came_to_meet_it() {
    let mut world = land_world("H..................H");
    let recon = spawn(&mut world, 1, UnitType::Recon, 3, 0);
    world.get_mut::<ActionCompleted>(recon).unwrap().0 = true;
    let mech = spawn(&mut world, 1, UnitType::Mech, 1, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 15, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, mech);
    let AiCommand::Load {
        target_pos,
        transport_entity,
    } = command
    else {
        panic!("迎えの装甲車へ乗るはず: {command:?}");
    };
    assert_eq!(transport_entity, recon);
    assert_eq!(target_pos, GridPosition { x: 3, y: 0 });
}

#[test]
fn rear_infantry_boards_the_recon_that_came_to_meet_it() {
    let mut world = land_world("H..................H");
    world
        .resource_mut::<DamageChart>()
        .insert_damage(UnitType::Infantry, UnitType::HeavySpGun, 15);
    let recon = spawn(&mut world, 1, UnitType::Recon, 3, 0);
    world.get_mut::<ActionCompleted>(recon).unwrap().0 = true;
    // 軽歩兵（移動力3）も、前線まで歩いて3手番以上かかるなら装甲車へ乗る。
    let infantry = spawn(&mut world, 1, UnitType::Infantry, 1, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 15, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, infantry);
    let AiCommand::Load {
        transport_entity, ..
    } = command
    else {
        panic!("迎えの装甲車へ乗るはず: {command:?}");
    };
    assert_eq!(transport_entity, recon);
}

#[test]
fn mech_close_to_the_front_walks_instead_of_waiting_for_a_ride() {
    let mut world = land_world("H..................H");
    let recon = spawn(&mut world, 1, UnitType::Recon, 3, 0);
    world.get_mut::<ActionCompleted>(recon).unwrap().0 = true;
    // 重自走砲まで4マス。歩いて2手番以内に届く。
    spawn(&mut world, 1, UnitType::Mech, 4, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 8, 0);

    assert!(decide(&mut world).is_none());
}

#[test]
fn capitals_on_different_islands_leave_recons_to_the_sealift() {
    let mut world = naval_world(&["H....~~~~....H"]);
    property(&mut world, 1, 0, 0);
    property(&mut world, 2, 13, 0);
    let recon = spawn(&mut world, 1, UnitType::Recon, 2, 0);
    load(&mut world, recon, UnitType::Mech, 1);
    spawn(&mut world, 2, UnitType::HeavySpGun, 11, 0);

    assert!(decide(&mut world).is_none());
}

#[test]
fn recon_does_not_drop_its_mech_behind_an_infantry_screen() {
    // 重自走砲(x=12)の前後を歩兵が塞ぐ2列の盤面。x=10へ降ろしても、重歩兵は
    // 歩兵のZOCで止まり、重自走砲の隣の空きセルへ入れない。
    let mut world = naval_world(&["H..................H", "H~~~~~~~~~~~~~~~~~~~"]);
    property(&mut world, 1, 0, 0);
    property(&mut world, 2, 19, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Mech, UnitType::HeavySpGun, 25);
    world.insert_resource(chart);
    let recon = spawn(&mut world, 1, UnitType::Recon, 3, 0);
    load(&mut world, recon, UnitType::Mech, 1);
    spawn(&mut world, 2, UnitType::Infantry, 11, 0);
    spawn(&mut world, 2, UnitType::Infantry, 13, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 12, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, recon);
    assert!(
        !matches!(command, AiCommand::Drop { .. }),
        "突けない重自走砲の手前では降ろさないはず: {command:?}"
    );
}
