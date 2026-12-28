use super::*;
use crate::ai::v4::maritime::test_support::{load, naval_world, property, spawn};
use crate::components::ActionCompleted;
use crate::resources::Map;
use crate::resources::master_data::{MasterDataRegistry, UnitName};

/// 1列の陸地。左端が敵首都、右端が自軍首都。砲台と重自走砲の撃ち合いだけを入れる。
fn line_world() -> World {
    let mut world = naval_world(&["H..............H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 15, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::HeavySpGun, 88);
    chart.insert_damage(UnitType::HeavySpGun, UnitType::Artillery, 88);
    world.insert_resource(chart);
    world
}

fn decide(world: &mut World) -> Option<(Entity, AiCommand)> {
    decide_artillery_ferry(world, PlayerId(1), &HashSet::default())
}

#[test]
fn a_screen_moves_ahead_of_the_planned_gun_before_it_arrives() {
    let mut world = line_world();
    let infantry = spawn(&mut world, 1, UnitType::Infantry, 10, 0);
    spawn(&mut world, 2, UnitType::Infantry, 3, 0);
    let mut plan = screen::GunTeams {
        staging: Some(GridPosition { x: 8, y: 0 }),
        ..Default::default()
    };
    let skip = HashSet::default();
    let order = with_ferry(&mut world, PlayerId(1), &skip, false, |ferry| {
        ferry.screen_order(&mut plan)
    });
    assert!(
        matches!(order, Some((id, AiCommand::Wait { target_pos: GridPosition { x: 7, y: 0 } })) if id == infantry)
    );
    // 次の砲座に対しては、すでに行動した部隊を再び派遣しない。
    plan.staging = Some(GridPosition { x: 9, y: 0 });
    let skip = HashSet::from_iter([infantry]);
    assert!(
        with_ferry(&mut world, PlayerId(1), &skip, false, |ferry| ferry
            .screen_order(&mut plan))
        .is_none()
    );
}

#[test]
fn screen_dispatch_waits_for_the_turn_after_purchase() {
    use crate::ai::v4::plan_revision::V4RollingPlanRegistry;
    use crate::resources::{MatchState, TurnNumber};
    let mut world = line_world();
    let player = PlayerId(1);
    spawn(&mut world, 2, UnitType::Infantry, 3, 0);
    let site = GridPosition { x: 8, y: 0 };
    let mut registry = V4RollingPlanRegistry::default();
    registry.gun_teams.insert(
        player,
        screen::GunTeams {
            execute_turn: 2,
            staging: Some(site),
            ..Default::default()
        },
    );
    world.insert_resource(registry);
    world
        .get_resource_or_insert_with(MatchState::default)
        .current_turn_number = TurnNumber(1);
    let skip = HashSet::default();
    assert!(decide_screen(&mut world, player, &skip).is_none());
    assert!(!world.resource::<V4RollingPlanRegistry>().gun_teams[&player].done);
    world.resource_mut::<MatchState>().current_turn_number = TurnNumber(2);
    assert!(decide_screen(&mut world, player, &skip).is_none());
    assert_eq!(
        world.resource::<V4RollingPlanRegistry>().gun_teams[&player].missing,
        Some(site)
    );
}

#[test]
fn the_last_screen_holds_the_front_of_the_incoming_gun() {
    let mut world = line_world();
    let recon = spawn(&mut world, 1, UnitType::Recon, 7, 0);
    spawn(&mut world, 2, UnitType::Infantry, 3, 0);
    let mut plan = screen::GunTeams {
        staging: Some(GridPosition { x: 8, y: 0 }),
        ..Default::default()
    };
    let order = with_ferry(
        &mut world,
        PlayerId(1),
        &HashSet::default(),
        false,
        |ferry| ferry.screen_order(&mut plan),
    );
    assert!(
        matches!(order, Some((id, AiCommand::Wait { target_pos: GridPosition { x: 7, y: 0 } })) if id == recon)
    );
}

#[test]
fn truck_drops_the_gun_where_it_outranges_the_enemy_gun() {
    let mut world = line_world();
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 12, 0);
    let gun = load(&mut world, truck, UnitType::Artillery, 1);
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    match command {
        AiCommand::Drop {
            cargo_drop_pos,
            cargo_entity,
            ..
        } => {
            assert_eq!(cargo_entity, gun);
            // x=6 は重自走砲（射程3〜5）に撃ち返される。射程6の x=8 から一方的に撃つ。
            assert_eq!(cargo_drop_pos, GridPosition { x: 8, y: 0 });
        }
        other => panic!("撃てる位置へ降ろすはず: {other:?}"),
    }
}

#[test]
fn gun_fires_without_moving_when_an_enemy_is_in_range() {
    let mut world = line_world();
    let gun = spawn(&mut world, 1, UnitType::Artillery, 8, 0);
    let enemy = spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, gun);
    assert!(matches!(
        command,
        AiCommand::Attack { target_pos, target_entity }
            if target_pos == GridPosition { x: 8, y: 0 } && target_entity == enemy
    ));
}

#[test]
fn gun_just_out_of_range_boards_an_adjacent_truck_instead_of_waiting() {
    let mut world = line_world();
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 11, 0);
    world.get_mut::<ActionCompleted>(truck).unwrap().0 = true;
    let gun = spawn(&mut world, 1, UnitType::Artillery, 10, 0);
    // 重自走砲は射程(6)のすぐ外。待つより運んで撃てる位置へ据える。
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, gun);
    assert!(matches!(
        command,
        AiCommand::Load { transport_entity, .. } if transport_entity == truck
    ));
}

#[test]
fn idle_gun_boards_the_truck_that_came_next_to_it() {
    let mut world = line_world();
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 13, 0);
    world.get_mut::<ActionCompleted>(truck).unwrap().0 = true;
    let gun = spawn(&mut world, 1, UnitType::Artillery, 14, 0);
    // 敵は射程のすぐ外より遠い。
    spawn(&mut world, 2, UnitType::HeavySpGun, 4, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, gun);
    assert!(matches!(
        command,
        AiCommand::Load { target_pos, transport_entity }
            if target_pos == GridPosition { x: 13, y: 0 } && transport_entity == truck
    ));
}

#[test]
fn empty_truck_goes_next_to_an_idle_gun() {
    let mut world = line_world();
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 9, 0);
    spawn(&mut world, 1, UnitType::Artillery, 14, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 1, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    let AiCommand::Wait { target_pos } = command else {
        panic!("砲台の隣へ迎えに行くはず: {command:?}");
    };
    assert_eq!(world.resource::<Map>().distance(target_pos.x, 0, 14, 0), 1);
}

/// 砲台の隣まで届かない手番に、途中の自軍の港で止まらない（港を塞ぐと戦艦を作れない）。
#[test]
fn empty_truck_does_not_stop_on_an_own_port_on_the_way_to_a_gun() {
    // 港は自軍の首都（x=19）から3マス以内にあり、戦艦を作れる。
    let port = 16;
    let mut world = naval_world(&["H...............P..H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, port, 0);
    property(&mut world, 1, 19, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::HeavySpGun, 88);
    world.insert_resource(chart);
    let reach = world
        .resource::<MasterDataRegistry>()
        .create_unit_stats(&UnitName(UnitType::SupplyTruck.as_str().to_owned()))
        .unwrap()
        .max_movement as usize;
    // 港は、今手番に届くマスのうち砲台に最も近い。
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, port - reach, 0);
    spawn(&mut world, 1, UnitType::Artillery, port + 2, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 1, 0);

    let decision = decide(&mut world);
    assert!(
        matches!(
            decision,
            Some((entity, AiCommand::Wait { target_pos }))
                if entity == truck && target_pos == GridPosition { x: port - 1, y: 0 }
        ),
        "港の手前で止まるはず: {decision:?}"
    );
}

#[test]
fn only_one_truck_is_sent_for_one_distant_gun() {
    let mut world = line_world();
    let spare = spawn(&mut world, 1, UnitType::SupplyTruck, 2, 0);
    let assigned = spawn(&mut world, 1, UnitType::SupplyTruck, 3, 0);
    spawn(&mut world, 1, UnitType::Artillery, 14, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 1, 0);
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, assigned);
    let AiCommand::Wait { target_pos } = command else {
        panic!("迎えに向かうはず");
    };
    *world.get_mut::<GridPosition>(assigned).unwrap() = target_pos;
    world.get_mut::<ActionCompleted>(assigned).unwrap().0 = true;
    let (next, _) = decide(&mut world).unwrap();
    assert_ne!(next, spare);
}

#[test]
fn full_fuel_does_not_make_a_gun_need_refueling() {
    assert!(!needs_refueling(Some(1), 1));
    assert!(needs_refueling(Some(0), 1));
    assert!(!needs_refueling(None, 1));
}

#[test]
fn landers_are_not_artillery_carriers() {
    let registry = MasterDataRegistry::load().unwrap();
    let stats = |unit_type: UnitType| {
        registry
            .create_unit_stats(&UnitName(unit_type.as_str().to_owned()))
            .unwrap()
    };
    assert!(is_artillery_carrier(&stats(UnitType::SupplyTruck)));
    assert!(!is_artillery_carrier(&stats(UnitType::Lander)));
    assert!(is_ferried_gun(&stats(UnitType::Artillery)));
    assert!(!is_ferried_gun(&stats(UnitType::HeavySpGun)));
}

#[test]
fn truck_resupplies_the_adjacent_gun_before_it_fires() {
    let mut world = line_world();
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 9, 0);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 8, 0);
    world.get_mut::<crate::components::Ammo>(gun).unwrap().ammo1 = 0;
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(matches!(
        command,
        AiCommand::Supply { target_pos, target_entity }
            if target_pos == GridPosition { x: 9, y: 0 } && target_entity == gun
    ));
}

/// 弾の残る砲台には、1発撃つごとに補給しない。補給は弾が尽きてから（人間は 122 発に補給 12 回）。
#[test]
fn truck_does_not_top_up_a_gun_that_still_has_ammo() {
    let mut world = line_world();
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 9, 0);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 8, 0);
    world.get_mut::<crate::components::Ammo>(gun).unwrap().ammo1 = 1;
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);

    let decision = decide(&mut world);
    assert!(
        !matches!(
            decision,
            Some((entity, AiCommand::Supply { .. })) if entity == truck
        ),
        "弾の残る砲台には補給しないはず: {decision:?}"
    );
}

#[test]
fn truck_next_to_an_engaged_gun_stays_instead_of_fetching_another() {
    let mut world = line_world();
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 9, 0);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 8, 0);
    world.get_mut::<ActionCompleted>(gun).unwrap().0 = true;
    // 付き添い（補給役）が付くのは弾の尽きた砲台だけ
    world.get_mut::<crate::components::Ammo>(gun).unwrap().ammo1 = 0;
    // 後方に運ぶべき砲台が居ても、交戦中の砲台の補給役は動かない。
    spawn(&mut world, 1, UnitType::Artillery, 14, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);

    // 後方の砲台が自分で歩く手とどちらが先に決まるかは問わない
    let mut decided = HashSet::default();
    let command = loop {
        let (entity, command) = decide_artillery_ferry(&mut world, PlayerId(1), &decided).unwrap();
        if entity == truck {
            break command;
        }
        assert!(decided.insert(entity), "同じ部隊の手を 2 度決めた");
    };
    assert!(matches!(
        command,
        AiCommand::Wait { target_pos } if target_pos == GridPosition { x: 9, y: 0 }
    ));
}

#[test]
fn tender_ranks_targets_by_health_fraction() {
    let mut world = naval_world(&["................", "................"]);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 9, 0);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 8, 0);
    world.get_mut::<ActionCompleted>(gun).unwrap().0 = true;
    // 付き添い（補給役）が付くのは弾の尽きた砲台だけ
    world.get_mut::<crate::components::Ammo>(gun).unwrap().ammo1 = 0;
    let weaker = spawn(&mut world, 1, UnitType::Tank, 10, 0);
    world
        .get_mut::<crate::components::Fuel>(weaker)
        .unwrap()
        .current = 0;
    world
        .get_mut::<crate::components::Health>(weaker)
        .unwrap()
        .current = 70;
    let stronger = spawn(&mut world, 1, UnitType::Tank, 9, 1);
    world
        .get_mut::<crate::components::Fuel>(stronger)
        .unwrap()
        .current = 0;
    *world
        .get_mut::<crate::components::Health>(stronger)
        .unwrap() = crate::components::Health {
        current: 50,
        max: 50,
    };
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(command, AiCommand::Supply { target_entity, .. } if target_entity == stronger)
    );
}

#[test]
fn tender_resupplies_adjacent_stranded_tank_without_moving() {
    let mut world = line_world();
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 9, 0);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 8, 0);
    world.get_mut::<ActionCompleted>(gun).unwrap().0 = true;
    // 付き添い（補給役）が付くのは弾の尽きた砲台だけ
    world.get_mut::<crate::components::Ammo>(gun).unwrap().ammo1 = 0;
    let tank = spawn(&mut world, 1, UnitType::Tank, 10, 0);
    world
        .get_mut::<crate::components::Fuel>(tank)
        .unwrap()
        .current = 0;
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(command, AiCommand::Supply { target_pos, target_entity }
        if target_pos == GridPosition { x: 9, y: 0 } && target_entity == tank)
    );
}

#[test]
fn truck_emplaces_the_gun_on_the_frontline_city_before_enemies_arrive() {
    let mut world = line_world();
    // x=9 が自軍の都市。敵の重自走砲(x=1)はまだ遠く、どこからも撃てない。
    world
        .resource_mut::<Map>()
        .set_terrain(9, 0, Terrain::City)
        .unwrap();
    property(&mut world, 1, 9, 0);
    // 輸送車(x=14)の届く範囲からは、どこへ降ろしても重自走砲を射程に捉えられない。
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 14, 0);
    let gun = load(&mut world, truck, UnitType::Artillery, 1);
    spawn(&mut world, 2, UnitType::HeavySpGun, 1, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(matches!(
        command,
        AiCommand::Drop { cargo_drop_pos, cargo_entity, .. }
            if cargo_drop_pos == GridPosition { x: 9, y: 0 } && cargo_entity == gun
    ));
}

#[test]
fn gun_waiting_for_a_ride_stays_put_to_keep_its_fuel() {
    let mut world = line_world();
    let gun = spawn(&mut world, 1, UnitType::Artillery, 14, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 1, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, gun);
    assert!(matches!(
        command,
        AiCommand::Wait { target_pos } if target_pos == GridPosition { x: 14, y: 0 }
    ));
}

#[test]
fn truck_refuels_a_stranded_gun_before_it_boards() {
    let mut world = line_world();
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 13, 0);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 14, 0);
    world
        .get_mut::<crate::components::Fuel>(gun)
        .unwrap()
        .current = 0;
    spawn(&mut world, 2, UnitType::HeavySpGun, 1, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(matches!(
        command,
        AiCommand::Supply { target_entity, .. } if target_entity == gun
    ));
}

#[test]
fn truck_does_not_drop_the_gun_where_it_could_never_board_again() {
    let mut world = line_world();
    // x=9 の自軍の都市は両隣が森。輸送車は森へ入れるが砲台は入れないので、ここへ降ろすと
    // 二度と輸送車へ乗れない。
    world
        .resource_mut::<Map>()
        .set_terrain(9, 0, Terrain::City)
        .unwrap();
    for x in [8, 10] {
        world
            .resource_mut::<Map>()
            .set_terrain(x, 0, Terrain::Forest)
            .unwrap();
    }
    property(&mut world, 1, 9, 0);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 14, 0);
    let gun = load(&mut world, truck, UnitType::Artillery, 1);
    spawn(&mut world, 2, UnitType::HeavySpGun, 1, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        !matches!(
            command,
            AiCommand::Drop { cargo_drop_pos, cargo_entity, .. }
                if cargo_drop_pos == GridPosition { x: 9, y: 0 } && cargo_entity == gun
        ),
        "乗り直せない都市へ降ろしてはいけない: {command:?}"
    );
}

#[test]
fn truck_tending_an_engaged_gun_from_a_forest_moves_where_the_gun_can_board() {
    let mut world = line_world();
    // 砲台(x=8)は重自走砲(x=2)を撃ち終えて弾が尽きた。付き添いの輸送車は森(x=7)に居て、砲台はそこへ
    // 乗り込めない。撃つ敵が居なくなったらすぐ積めるよう、平地(x=9)へ移る。
    world
        .resource_mut::<Map>()
        .set_terrain(7, 0, Terrain::Forest)
        .unwrap();
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 7, 0);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 8, 0);
    world.get_mut::<ActionCompleted>(gun).unwrap().0 = true;
    // 付き添い（補給役）が付くのは弾の尽きた砲台だけ
    world.get_mut::<crate::components::Ammo>(gun).unwrap().ammo1 = 0;
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(
            command,
            AiCommand::Wait { target_pos } if target_pos == GridPosition { x: 9, y: 0 }
        ),
        "砲台の乗り込めるマスへ移るはず: {command:?}"
    );
}

/// 射程の端の歩兵しか撃てない砲台は、隣の輸送車で運べば重自走砲を撃てる陣地があり、積む手番と
/// 運ぶ手番で割り引いてもその価値が今撃てる価値を上回るなら、撃たずに積む（歩兵を撃ち続けて
/// 後方に釘付けになるのを防ぐ。map_20 seed 5 の T14〜T18）。
#[test]
fn gun_boards_when_a_better_site_outweighs_firing_at_the_edge() {
    let mut world = line_world();
    world
        .resource_mut::<DamageChart>()
        .insert_damage(UnitType::Artillery, UnitType::Infantry, 95);
    // 砲台(x=12)は射程の端の歩兵(x=6)しか撃てず、中戦車(x=7)の後ろ(x=8)からなら重自走砲(x=2)を撃てる。
    let gun = spawn(&mut world, 1, UnitType::Artillery, 12, 0);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 13, 0);
    spawn(&mut world, 1, UnitType::MdTank, 7, 0);
    spawn(&mut world, 2, UnitType::Infantry, 6, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);

    assert!(indirect_fire_holds(&mut world, PlayerId(1), &HashSet::default()).contains(&gun));
    // 運ぶ砲台として扱われ、輸送車が積む前に前側の隣(x=11)へ寄る（積んだ後は動けないため）。
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(
            command,
            AiCommand::Wait { target_pos } if target_pos == GridPosition { x: 11, y: 0 }
        ),
        "輸送車が砲台の前側へ寄るはず: {command:?}"
    );
}

/// 運べる陣地の価値が、積む手番と運ぶ手番で割り引くと今撃てる価値に届かないなら、その場で撃ち続ける
/// （近くへ移すだけの運搬で撃てない手番を増やさない）。
#[test]
fn gun_with_a_target_keeps_firing_when_moving_does_not_pay() {
    let mut world = line_world();
    // 砲台(x=12)は今の位置から重自走砲(x=6)を撃てる。前へ運んでも撃てるのは同じ重自走砲だけ。
    let gun = spawn(&mut world, 1, UnitType::Artillery, 12, 0);
    spawn(&mut world, 1, UnitType::SupplyTruck, 13, 0);
    spawn(&mut world, 1, UnitType::MdTank, 7, 0);
    let heavy = spawn(&mut world, 2, UnitType::HeavySpGun, 6, 0);

    assert!(!indirect_fire_holds(&mut world, PlayerId(1), &HashSet::default()).contains(&gun));
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, gun);
    assert!(
        matches!(
            command,
            AiCommand::Attack { target_entity, .. } if target_entity == heavy
        ),
        "その場で撃ち続けるはず: {command:?}"
    );
}

/// 遠方の敵へ砲台を運ぶ途中で、輸送車の停止予定地の隣に戦車を置く。
fn ride_along_world() -> (World, Entity, Entity, Entity, GridPosition) {
    let mut world = naval_world(&[
        "...............................",
        "...............................",
    ]);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 20, 0);
    let gun = load(&mut world, truck, UnitType::Artillery, 1);
    spawn(&mut world, 2, UnitType::HeavySpGun, 1, 0);
    let (_, command) = with_ferry(&mut world, PlayerId(1), &HashSet::default(), false, |f| {
        f.deliver()
    })
    .unwrap();
    let AiCommand::Wait { target_pos } = command else {
        panic!("遠距離のため移動するはず: {command:?}");
    };
    let tank = spawn(&mut world, 1, UnitType::Tank, target_pos.x, 1);
    world
        .get_mut::<crate::components::Fuel>(tank)
        .unwrap()
        .current = 0;
    let (_, raw) = with_ferry(&mut world, PlayerId(1), &HashSet::default(), false, |f| {
        f.deliver()
    })
    .unwrap();
    assert!(matches!(raw, AiCommand::Wait { target_pos: actual } if actual == target_pos));
    (world, truck, gun, tank, target_pos)
}

#[test]
fn loaded_truck_resupplies_tank_along_its_delivery_route() {
    let (mut world, truck, gun, tank, stop) = ride_along_world();
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(command, AiCommand::Supply { target_pos, target_entity } if target_pos == stop && target_entity == tank)
    );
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
    crate::ai::runtime::issue::execute_ai_command(&mut world, truck, command);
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
        world.get::<crate::components::Fuel>(tank).unwrap().current,
        world.get::<UnitStats>(tank).unwrap().max_fuel
    );
    assert_eq!(world.get::<Transporting>(gun).unwrap().0, truck);
}

#[test]
fn delivery_wait_is_unchanged_if_tank_has_acted() {
    let (mut world, truck, _, tank, stop) = ride_along_world();
    world.get_mut::<ActionCompleted>(tank).unwrap().0 = true;
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(matches!(command, AiCommand::Wait { target_pos } if target_pos == stop));
}

#[test]
fn carried_gun_heads_for_the_site_on_its_own_front_rather_than_a_distant_city() {
    let mut world = naval_world(&["H.............................H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 30, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::HeavySpGun, 88);
    world.insert_resource(chart);
    // 輸送車(x=20)の届く範囲からは、どこへ降ろしても敵を射程に捉えられない。中戦車(x=5)の
    // 後ろから重自走砲(x=1)を撃てる陣地は左にある。右の自軍の都市(x=27)は敵の歩兵(x=29)に
    // 最も近い「前線の都市」だが、そこへは向かわず、撃てる陣地（左）へ向かう。
    world
        .resource_mut::<Map>()
        .set_terrain(27, 0, Terrain::City)
        .unwrap();
    property(&mut world, 1, 27, 0);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 20, 0);
    load(&mut world, truck, UnitType::Artillery, 1);
    spawn(&mut world, 1, UnitType::MdTank, 5, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 1, 0);
    spawn(&mut world, 2, UnitType::Infantry, 29, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    match command {
        AiCommand::Wait { target_pos } => assert!(
            target_pos.x < 20,
            "今の戦線の陣地（左）へ向かうはず: {target_pos:?}"
        ),
        other => panic!("陣地へ向かうはず: {other:?}"),
    }
}

#[test]
fn second_truck_next_to_an_engaged_gun_fetches_an_idle_gun() {
    let mut world = naval_world(&["H..............H", "................"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 15, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Infantry, 88);
    world.insert_resource(chart);
    // 交戦中の砲台(x=8)の両隣に輸送車が2両(x=7, x=9)。補給は1両で足りるので、もう1両は
    // 後方の撃てない砲台(x=14)を迎えに行く。
    let gun = spawn(&mut world, 1, UnitType::Artillery, 8, 0);
    world.get_mut::<ActionCompleted>(gun).unwrap().0 = true;
    spawn(&mut world, 1, UnitType::SupplyTruck, 7, 0);
    let second = spawn(&mut world, 1, UnitType::SupplyTruck, 9, 0);
    spawn(&mut world, 1, UnitType::Artillery, 14, 0);
    spawn(&mut world, 2, UnitType::Infantry, 2, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, second);
    assert!(
        matches!(
            command,
            AiCommand::Wait { target_pos } if target_pos == GridPosition { x: 13, y: 0 }
        ),
        "後方の砲台の隣へ迎えに行くはず: {command:?}"
    );
}

/// 攻めの作戦（要衝 `attack`）と守りの作戦（要衝 `defend`）を持つ配分案を置く。
fn set_route_posture(world: &mut World, attack: GridPosition, defend: GridPosition) {
    use crate::ai::v4::capital_route::force_demand::{
        RouteOrder, RoutePostureDecision, RoutePostureMemory,
    };
    let order = |key_point: GridPosition, defend: bool| RouteOrder {
        key_point,
        defend,
        staging: key_point,
        force: 0,
    };
    let mut memory = RoutePostureMemory::default();
    memory.by_player.insert(
        PlayerId(1),
        RoutePostureDecision {
            main: Some(attack),
            main_route_key: None,
            initial_route_targets: crate::ai::v4::HashMap::default(),
            regions: Vec::new(),
            orders: vec![order(attack, false), order(defend, true)],
        },
    );
    world.insert_resource(memory);
}

/// 前の手番の割り当ての記録を置く。`seen` は前の手番までに居た砲台（それ以外は新しい砲台）。
fn set_previous_guns(world: &mut World, seen: &[Entity]) {
    let mut memory = GunRouteAssignment::default();
    memory.by_player.insert(
        PlayerId(1),
        GunRoutes {
            turn: u32::MAX,
            routes: HashMap::default(),
            seen: seen.iter().copied().collect(),
        },
    );
    world.insert_resource(memory);
}

#[test]
fn existing_gun_is_not_pulled_to_the_attack_route() {
    let mut world = naval_world(&["H.............................H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 30, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::HeavySpGun, 88);
    world.insert_resource(chart);
    // 前の手番から居た砲台(x=16)は、攻めの砲台が足りなくても割り当てず（右辺の守りなどを
    // 引き抜かない）、守りの要衝(x=18)の近くで目の前の重自走砲(x=21)を撃つ。
    set_route_posture(
        &mut world,
        GridPosition { x: 3, y: 0 },
        GridPosition { x: 18, y: 0 },
    );
    let gun = spawn(&mut world, 1, UnitType::Artillery, 16, 0);
    spawn(&mut world, 1, UnitType::SupplyTruck, 15, 0);
    let enemy = spawn(&mut world, 2, UnitType::HeavySpGun, 21, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 0, 0);
    set_previous_guns(&mut world, &[gun]);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, gun);
    assert!(
        matches!(
            command,
            AiCommand::Attack { target_entity, .. } if target_entity == enemy
        ),
        "前から居た砲台はその場で撃つはず: {command:?}"
    );
}

#[test]
fn new_guns_join_the_attack_route_without_a_fixed_quota() {
    let mut world = naval_world(&["H.............................H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 30, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::HeavySpGun, 88);
    world.insert_resource(chart);
    set_route_posture(
        &mut world,
        GridPosition { x: 3, y: 0 },
        GridPosition { x: 27, y: 0 },
    );
    // 前の手番から居た2基は割り当てず、新しく作った4基は、固定の上限なしに攻めの要衝へ付ける。
    let old = [22, 24].map(|x| spawn(&mut world, 1, UnitType::Artillery, x, 0));
    let new = [8, 10, 12, 14].map(|x| spawn(&mut world, 1, UnitType::Artillery, x, 0));
    spawn(&mut world, 2, UnitType::HeavySpGun, 0, 0);
    set_previous_guns(&mut world, &old);
    decide(&mut world);
    let routes = world
        .resource::<GunRouteAssignment>()
        .by_player
        .get(&PlayerId(1))
        .unwrap()
        .routes
        .clone();
    for gun in &new {
        assert_eq!(routes.get(gun), Some(&GridPosition { x: 3, y: 0 }));
    }
    for gun in &old {
        assert_eq!(routes.get(gun), None);
    }
}

#[test]
fn new_gun_assigned_to_defend_route_by_squad_manager_is_not_hijacked_to_attack() {
    let mut world = naval_world(&["H.............................H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 30, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::HeavySpGun, 88);
    world.insert_resource(chart);
    let attack = GridPosition { x: 3, y: 0 };
    let defend = GridPosition { x: 24, y: 0 };
    set_route_posture(&mut world, attack, defend);
    set_previous_guns(&mut world, &[]);
    let defend_gun = spawn(&mut world, 1, UnitType::Artillery, 25, 0);
    let attack_gun = spawn(&mut world, 1, UnitType::Artillery, 15, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 0, 0);
    let mut manager = crate::ai::squad::SquadManager::default();
    manager.route_operation_members.insert(defend_gun, defend);
    manager.route_operation_members.insert(attack_gun, attack);
    world.insert_resource(manager);

    decide(&mut world);

    let routes = world
        .resource::<GunRouteAssignment>()
        .by_player
        .get(&PlayerId(1))
        .unwrap()
        .routes
        .clone();
    assert_eq!(routes.get(&attack_gun), Some(&attack));
    assert_eq!(routes.get(&defend_gun), None);
}

#[test]
fn gun_assigned_to_a_route_that_turned_defensive_keeps_its_post() {
    let mut world = line_world();
    // 前の手番に要衝 x=12 の攻めの作戦へ割り当てた砲台。今の配分案では x=12 付近は守りの作戦に
    // なり、攻めの作戦は反対側(x=2)。配分案の揺れで戦線の間を運び直さないよう、割り当ては
    // 外さず、前の要衝(x=12)のまま受け持ちを続ける。
    set_route_posture(
        &mut world,
        GridPosition { x: 2, y: 0 },
        GridPosition { x: 13, y: 0 },
    );
    let gun = spawn(&mut world, 1, UnitType::Artillery, 14, 0);
    let mut memory = GunRouteAssignment::default();
    memory.by_player.insert(
        PlayerId(1),
        GunRoutes {
            turn: u32::MAX,
            routes: [(gun, GridPosition { x: 12, y: 0 })].into_iter().collect(),
            seen: [gun].into_iter().collect(),
        },
    );
    world.insert_resource(memory);
    decide(&mut world);
    let routes = &world
        .resource::<GunRouteAssignment>()
        .by_player
        .get(&PlayerId(1))
        .unwrap()
        .routes;
    assert_eq!(routes.get(&gun), Some(&GridPosition { x: 12, y: 0 }));
}

#[test]
fn truck_does_not_drop_the_gun_on_an_own_factory() {
    let mut world = line_world();
    // x=8 は自軍の工場（x=9 の自軍の首都から生産範囲の内側）。重自走砲(x=2)を射程の端から撃てる
    // 位置だが、工場の上に据わるとその工場で生産できなくなるので降ろさない。
    world
        .resource_mut::<Map>()
        .set_terrain(8, 0, Terrain::Factory)
        .unwrap();
    property(&mut world, 1, 8, 0);
    world
        .resource_mut::<Map>()
        .set_terrain(9, 0, Terrain::Capital)
        .unwrap();
    property(&mut world, 1, 9, 0);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 12, 0);
    load(&mut world, truck, UnitType::Artillery, 1);
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        !matches!(
            command,
            AiCommand::Drop { cargo_drop_pos, .. } if cargo_drop_pos == GridPosition { x: 8, y: 0 }
        ),
        "工場の上へ降ろしてはいけない: {command:?}"
    );
}

#[test]
fn truck_drops_the_gun_on_an_own_city_outside_the_production_range() {
    let mut world = line_world();
    // x=8 は自軍の都市だが、自軍の首都(x=15)から生産範囲（3 マス）の外なので生産はできない。
    // 生産を塞がないので、射程の端から重自走砲(x=2)を撃てるこの都市へ降ろしてよい
    // （都市の上なら手番の初めに修理・補給が効く）。
    world
        .resource_mut::<Map>()
        .set_terrain(8, 0, Terrain::City)
        .unwrap();
    property(&mut world, 1, 8, 0);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 12, 0);
    let gun = load(&mut world, truck, UnitType::Artillery, 1);
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(
            command,
            AiCommand::Drop { cargo_drop_pos, cargo_entity, .. }
                if cargo_drop_pos == GridPosition { x: 8, y: 0 } && cargo_entity == gun
        ),
        "生産範囲の外の都市へ降ろすはず: {command:?}"
    );
}

#[test]
fn defending_gun_near_its_post_waits_without_a_target() {
    let mut world = naval_world(&["H.............................H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 30, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::HeavySpGun, 88);
    world.insert_resource(chart);
    // 守りの要衝(x=25)の近く(x=24)に据わった守りの砲台は、撃てる敵が居なくても隣の輸送車へ
    // 乗らずに待つ（積んで同じ場所へ降ろし直すだけになる）。
    set_route_posture(
        &mut world,
        GridPosition { x: 3, y: 0 },
        GridPosition { x: 25, y: 0 },
    );
    let gun = spawn(&mut world, 1, UnitType::Artillery, 24, 0);
    spawn(&mut world, 1, UnitType::SupplyTruck, 23, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 10, 0);
    set_previous_guns(&mut world, &[gun]);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, gun);
    assert!(
        matches!(
            command,
            AiCommand::Wait { target_pos } if target_pos == GridPosition { x: 24, y: 0 }
        ),
        "その場で待つはず: {command:?}"
    );
}

#[test]
fn loaded_truck_advances_through_light_threat_instead_of_stalling() {
    let mut world = line_world();
    // 敵の軽戦車(x=6)から届く軽微な脅威(ダメージ15)があるマス(x=12)を通って、
    // 目標の前線方向へ進める場合は、被弾ゼロに固執せず前進する。
    world
        .resource_mut::<DamageChart>()
        .insert_damage(UnitType::Tank, UnitType::SupplyTruck, 15);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 14, 0);
    load(&mut world, truck, UnitType::Artillery, 1);
    spawn(&mut world, 2, UnitType::Tank, 6, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    match command {
        AiCommand::Wait { target_pos } => assert!(
            target_pos.x < 14,
            "軽微な脅威を許容して前線へ前進するはず: {target_pos:?}"
        ),
        AiCommand::Drop { .. } => {}
        other => panic!("前進または降車するはず: {other:?}"),
    }
}

#[test]
fn loaded_truck_unable_to_drop_or_move_holds_position() {
    let mut world = naval_world(&["H....H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 5, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::TankZ, UnitType::SupplyTruck, 120);
    chart.insert_damage(UnitType::TankZ, UnitType::Artillery, 120);
    world.insert_resource(chart);
    // 自軍首都の隣(x=4)に積載済み輸送車が居て、x=1..=3 は敵の重戦車(x=0, 移動力5)の脅威で即死し、
    // 後ろ(x=5)は行動済みの味方が塞ぎ、x=3 にも味方が居て降車も安全な前進もできない状況では、
    // None で通常戦術へ逃がさず現在地に留める。
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 4, 0);
    load(&mut world, truck, UnitType::Artillery, 1);
    spawn(&mut world, 1, UnitType::Infantry, 3, 0);
    let rear_guard = spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    world.get_mut::<ActionCompleted>(rear_guard).unwrap().0 = true;
    spawn(&mut world, 2, UnitType::TankZ, 0, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(
            command,
            AiCommand::Wait { target_pos } if target_pos == GridPosition { x: 4, y: 0 }
        ),
        "積載輸送車は通常戦術へ漏れず現在地で待機するはず: {command:?}"
    );
}

/// 前線に置き場が無くて積んだまま待つ輸送車は、自軍の工場の上で待たない。前線に近い工場に居座ると、
/// 砲台が撃てないうえに、その工場の生産も止まり続ける。
#[test]
fn loaded_truck_with_no_room_at_the_front_does_not_wait_on_an_own_factory() {
    let factory = 8;
    let mut world = naval_world(&["H.......F..H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, factory, 0);
    property(&mut world, 1, 11, 0);
    spawn(&mut world, 2, UnitType::Tank, 2, 0);
    // 前線は、もう動けない味方で埋まっている。
    for x in 4..factory {
        let unit = spawn(&mut world, 1, UnitType::Infantry, x, 0);
        world.get_mut::<HasMoved>(unit).unwrap().0 = true;
        world.get_mut::<ActionCompleted>(unit).unwrap().0 = true;
    }
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, factory, 0);
    load(&mut world, truck, UnitType::Artillery, 1);

    // 手番の途中で判断を保留したときは、手番の最後の判断を見る。
    let decision = decide(&mut world)
        .or_else(|| final_ferry_pass(&mut world, PlayerId(1), &HashSet::default()));
    assert!(
        matches!(
            decision,
            Some((entity, AiCommand::Wait { target_pos }))
                if entity == truck && target_pos == GridPosition { x: factory + 1, y: 0 }
        ),
        "工場の隣の空きマスで待つはず: {decision:?}"
    );
}

#[test]
fn truck_prefers_drop_site_covering_more_enemies() {
    let mut world = naval_world(&["H..............H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 15, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Infantry, 95);
    world.insert_resource(chart);
    // 敵の軽歩兵（移動力3）が x=1 と x=2 に居る。x=7 も x=8 も敵の攻撃圏外で安全。
    // x=8 からは x=2 のみ射程内(距離6)だが、x=7 からは x=1(距離6) と x=2(距離5) の両方が射程内。
    // より多くの敵を射程に含む x=7 を選ぶ。
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 9, 0);
    let gun = load(&mut world, truck, UnitType::Artillery, 1);
    spawn(&mut world, 2, UnitType::Infantry, 1, 0);
    spawn(&mut world, 2, UnitType::Infantry, 2, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(
            command,
            AiCommand::Drop { cargo_drop_pos, cargo_entity, .. }
                if cargo_entity == gun && cargo_drop_pos == GridPosition { x: 7, y: 0 }
        ),
        "より多くの敵を射程に含む x=7 に降ろすはず: {command:?}"
    );
}

#[test]
fn truck_does_not_drop_gun_where_it_would_be_destroyed() {
    let mut world = line_world();
    // 味方歩兵(x=7)がスクリーンとして前に居ても、敵の重自走砲(x=2, ダメージ88)2両の集中砲火で
    // 砲台が1ターンで撃破される(damage_hp >= 100)位置 x=6 には降ろさず、安全な x=8 に降ろす。
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 11, 0);
    let gun = load(&mut world, truck, UnitType::Artillery, 1);
    spawn(&mut world, 1, UnitType::Infantry, 7, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 3, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    match command {
        AiCommand::Drop {
            cargo_drop_pos,
            cargo_entity,
            ..
        } => {
            assert_eq!(cargo_entity, gun);
            assert!(
                cargo_drop_pos.x >= 9,
                "即死する位置(x=6..=8)へ降ろしてはいけない: {cargo_drop_pos:?}"
            );
        }
        other => panic!("安全な位置へ降ろすか移動するはず: {other:?}"),
    }
}

#[test]
fn low_fuel_loaded_carrier_detours_to_own_city_to_refuel() {
    let mut world = naval_world(&["..C............."]);
    property(&mut world, 1, 2, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::HeavySpGun, 88);
    world.insert_resource(chart);
    let carrier = spawn(&mut world, 1, UnitType::SupplyTruck, 4, 0);
    load(&mut world, carrier, UnitType::Artillery, 1);
    spawn(&mut world, 2, UnitType::HeavySpGun, 14, 0);

    // 燃料 7（都市 (2, 0) までのコスト 2 + 移動力 5）では都市へ立ち寄って給油する。
    world
        .get_mut::<crate::components::Fuel>(carrier)
        .unwrap()
        .current = 7;
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, carrier);
    assert!(
        matches!(
            command,
            AiCommand::Wait { target_pos } if target_pos == GridPosition { x: 2, y: 0 }
        ),
        "味方都市へ立ち寄るはず: {command:?}"
    );

    // 燃料が半分超（35）残っていれば都市へ戻らず前線方向へ運搬する。
    world
        .get_mut::<crate::components::Fuel>(carrier)
        .unwrap()
        .current = 35;
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, carrier);
    assert!(
        matches!(
            command,
            AiCommand::Drop { cargo_drop_pos, .. } if cargo_drop_pos.x > 4
        ) || matches!(command, AiCommand::Wait { target_pos } if target_pos.x > 4),
        "十分な燃料があれば前線へ運ぶはず: {command:?}"
    );
}

#[test]
fn adjacent_truck_refuels_low_fuel_carrier_before_it_moves() {
    let mut world = naval_world(&["................"]);
    let loaded = spawn(&mut world, 1, UnitType::SupplyTruck, 5, 0);
    load(&mut world, loaded, UnitType::Artillery, 1);
    world
        .get_mut::<crate::components::Fuel>(loaded)
        .unwrap()
        .current = 2;
    let helper = spawn(&mut world, 1, UnitType::SupplyTruck, 4, 0);
    spawn(&mut world, 2, UnitType::Tank, 14, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, helper);
    assert!(
        matches!(
            command,
            AiCommand::Supply {
                target_pos,
                target_entity,
            } if target_pos == GridPosition { x: 4, y: 0 } && target_entity == loaded
        ),
        "低燃料の輸送車が動く前に隣から補給するはず: {command:?}"
    );
}

#[test]
fn low_fuel_carrier_does_not_detour_to_lethal_city() {
    let mut world = naval_world(&["..C.....", "........"]);
    property(&mut world, 1, 2, 0);
    let carrier = spawn(&mut world, 1, UnitType::SupplyTruck, 4, 0);
    load(&mut world, carrier, UnitType::Artillery, 1);
    world
        .get_mut::<crate::components::Fuel>(carrier)
        .unwrap()
        .current = 7;
    world
        .get_mut::<crate::components::Health>(carrier)
        .unwrap()
        .current = 1;
    spawn(&mut world, 2, UnitType::Tank, 2, 1);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Tank, UnitType::SupplyTruck, 100);
    world.insert_resource(chart);

    if let Some((_, command)) = decide(&mut world) {
        assert!(
            !matches!(
                command,
                AiCommand::Wait { target_pos } if target_pos == GridPosition { x: 2, y: 0 }
            ),
            "撃破される都市へ立ち寄ってはいけない: {command:?}"
        );
    }
}

#[test]
fn unreachable_truck_on_another_island_does_not_steal_meet_role() {
    let mut world = naval_world(&["..~~............"]);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::HeavySpGun, 88);
    world.insert_resource(chart);
    let island_truck = spawn(&mut world, 1, UnitType::SupplyTruck, 1, 0);
    spawn(&mut world, 1, UnitType::Artillery, 6, 0);
    let same_land_truck = spawn(&mut world, 1, UnitType::SupplyTruck, 14, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 15, 0);

    let roles = carrier_roles(&mut world, PlayerId(1), &HashSet::default());
    assert_eq!(roles.get(&island_truck), None);
    assert_eq!(
        roles.get(&same_land_truck),
        Some(&ArtilleryCarrierRole::Meet)
    );

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, same_land_truck);
    assert!(
        matches!(command, AiCommand::Wait { target_pos } if target_pos.x < 14),
        "同じ陸地の輸送車が砲台へ向かうはず: {command:?}"
    );
}

#[test]
fn gun_and_truck_stay_behind_friendly_direct_screen() {
    let mut world = line_world();
    // 敵歩兵(x=0)、味方戦車(x=6)、味方補給輸送車(x=10, 砲台積載)。
    // x=4 は敵歩兵から距離4（砲台射程6内かつ敵脅威0）だが、味方戦車(x=6)より前なので
    // 砲台を降ろしてはならず、戦車の後ろ(x>=7)へ降ろすか後ろに留まるべき。
    spawn(&mut world, 2, UnitType::Infantry, 0, 0);
    spawn(&mut world, 1, UnitType::Tank, 6, 0);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 10, 0);
    load(&mut world, truck, UnitType::Artillery, 1);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    match command {
        AiCommand::Drop {
            transport_target_pos,
            cargo_drop_pos,
            ..
        } => {
            assert!(
                cargo_drop_pos.x > 6 && transport_target_pos.x > 6,
                "味方戦車(x=6)より前の最前面へ降下・突出しではいけない: {command:?}"
            );
        }
        AiCommand::Wait { target_pos } => {
            assert!(
                target_pos.x > 6,
                "味方戦車(x=6)より前へ出てはいけない: {target_pos:?}"
            );
        }
        other => panic!("戦車の後ろで展開または待機するはず: {other:?}"),
    }
}

#[test]
fn loaded_truck_prefers_offroad_emplacement_over_road_or_bridge() {
    let mut world = naval_world(&["H..............H", "................", "................"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 15, 0);
    let mut map = world.remove_resource::<Map>().unwrap();
    for x in 1..15 {
        map.set_terrain(
            x,
            1,
            if x == 8 {
                Terrain::Bridge
            } else {
                Terrain::Road
            },
        )
        .unwrap();
    }
    world.insert_resource(map);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Infantry, 80);
    world.insert_resource(chart);

    // 敵歩兵(x=2, y=1)、味方戦車(x=5, y=1)、味方補給輸送車(x=10, y=1, 砲台積載)。
    // y=1 は道路・橋、y=0 / y=2 は平地。道路・橋ではなく脇の平地へ砲台を降ろすべき。
    spawn(&mut world, 2, UnitType::Infantry, 2, 1);
    spawn(&mut world, 1, UnitType::Tank, 5, 1);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 10, 1);
    load(&mut world, truck, UnitType::Artillery, 1);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    match command {
        AiCommand::Drop { cargo_drop_pos, .. } => {
            let map = world.resource::<Map>();
            assert!(
                !matches!(
                    map.get_terrain(cargo_drop_pos.x, cargo_drop_pos.y),
                    Some(Terrain::Road | Terrain::Bridge)
                ),
                "砲台は狭路の道路・橋上ではなく脇の平地へ降ろすべき: {cargo_drop_pos:?}"
            );
        }
        other => panic!("道路以外の安全マスへ砲台を降ろすはず: {other:?}"),
    }
}

#[test]
fn recon_counts_as_friendly_direct_screen_for_artillery_emplacement() {
    let mut world = line_world();
    world
        .resource_mut::<DamageChart>()
        .insert_damage(UnitType::Artillery, UnitType::Infantry, 80);
    // 敵歩兵(x=2)、味方装甲車(x=6)、味方補給輸送車(x=10, 砲台積載)。
    // 装甲車は歩兵を搭載できるが地上戦闘車両なので、砲台の盾（スクリーン）として機能する。
    spawn(&mut world, 2, UnitType::Infantry, 2, 0);
    spawn(&mut world, 1, UnitType::Recon, 6, 0);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 10, 0);
    load(&mut world, truck, UnitType::Artillery, 1);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    match command {
        AiCommand::Drop { cargo_drop_pos, .. } => {
            assert!(
                cargo_drop_pos.x > 6,
                "装甲車(x=6)をスクリーンとして後ろへ降ろすべき: {cargo_drop_pos:?}"
            );
        }
        other => panic!("装甲車の後ろで展開するはず: {other:?}"),
    }
}

#[test]
fn unmoved_adjacent_truck_pre_steps_toward_front_before_gun_boards() {
    let mut world = line_world();
    // 敵重自走砲(x=2)、味方砲台(x=14)、未移動の補給輸送車(x=15)。
    // そのまま x=15 で乗ると次手番の出足が 2 マス遅れるため、先に x=13 へ寄せてから乗る。
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);
    spawn(&mut world, 1, UnitType::Artillery, 14, 0);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 15, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(
            command,
            AiCommand::Wait {
                target_pos: GridPosition { x: 13, y: 0 }
            }
        ),
        "積載前に砲台の反対側（前線寄り x=13）へ移動するはず: {command:?}"
    );
}

#[test]
fn truck_comes_to_a_gun_that_ran_out_of_ammo_with_a_target_in_range() {
    let mut world = line_world();
    // 弾を撃ち尽くした砲台(x=8)。重自走砲(x=2)は射程に居るが、もう撃てない。
    // 射程に敵が居ても撃てない砲台は、補給か運搬のために輸送車(x=13)を呼ぶ。
    let gun = spawn(&mut world, 1, UnitType::Artillery, 8, 0);
    world.get_mut::<crate::components::Ammo>(gun).unwrap().ammo1 = 0;
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 13, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    // 隣まで来て、その場で補給する（移動と補給を1つの命令で行う）。
    let AiCommand::Supply {
        target_pos,
        target_entity,
    } = command
    else {
        panic!("弾の尽きた砲台の隣へ来て補給するはず: {command:?}");
    };
    assert_eq!(target_entity, gun);
    assert_eq!(world.resource::<Map>().distance(target_pos.x, 0, 8, 0), 1);
}

#[test]
fn gun_out_of_ammo_waits_for_resupply_while_a_target_is_in_range() {
    let mut world = line_world();
    // 弾の尽きた砲台(x=8)の隣に、この手番に動き終えた補給輸送車(x=9)が居る。射程に敵が
    // 居る間は積まずに待てば、次の手番の初めに補給を受けてその場で撃てる。
    let gun = spawn(&mut world, 1, UnitType::Artillery, 8, 0);
    world.get_mut::<crate::components::Ammo>(gun).unwrap().ammo1 = 0;
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 9, 0);
    world.get_mut::<ActionCompleted>(truck).unwrap().0 = true;
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);

    let decision = decide(&mut world);
    assert!(
        !matches!(decision, Some((_, AiCommand::Load { .. }))),
        "射程に敵が居る間は積まずに補給を待つはず: {decision:?}"
    );
}

#[test]
fn loaded_truck_inside_its_zone_heads_for_the_key_point_when_no_site_has_a_target() {
    let mut world = naval_world(&["H.............................H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 30, 0);
    // 攻めの要衝は x=3（受け持ちの範囲は x<=13）。輸送車(x=13)は既に範囲の中に居るが、
    // 撃てる敵の居る陣地は無い。範囲の入口（自分のすぐ隣）で足踏みせず、要衝へ向けて進む。
    set_route_posture(
        &mut world,
        GridPosition { x: 3, y: 0 },
        GridPosition { x: 29, y: 0 },
    );
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 13, 0);
    let gun = load(&mut world, truck, UnitType::Artillery, 1);
    let mut memory = GunRouteAssignment::default();
    memory.by_player.insert(
        PlayerId(1),
        GunRoutes {
            turn: u32::MAX,
            routes: [(gun, GridPosition { x: 3, y: 0 })].into_iter().collect(),
            seen: [gun].into_iter().collect(),
        },
    );
    world.insert_resource(memory);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    let AiCommand::Wait { target_pos } = command else {
        panic!("要衝へ向けて進むはず: {command:?}");
    };
    assert_eq!(
        target_pos,
        GridPosition { x: 8, y: 0 },
        "移動力いっぱい要衝へ近づくはず"
    );
}

#[test]
fn loaded_truck_passes_a_weak_straggler_to_head_for_the_screened_front() {
    let mut world = naval_world(&["H.............................H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 30, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::MdTank, 87);
    chart.insert_damage(UnitType::Artillery, UnitType::Infantry, 95);
    world.insert_resource(chart);
    // 前線: 敵の中戦車(x=2)の前に味方の戦車(x=4)が盾として立つ。後方: 弱った敵歩兵(x=26, HP10)。
    // 輸送車(x=20)はこの手番に歩兵を撃てる位置へ降ろせるが、着くまで2手番かかっても
    // 中戦車を撃てる盾の後ろの陣地の方が、割り引いても評価が大きい。降ろさずに前へ向かう。
    spawn(&mut world, 2, UnitType::MdTank, 2, 0);
    spawn(&mut world, 1, UnitType::Tank, 4, 0);
    let straggler = spawn(&mut world, 2, UnitType::Infantry, 26, 0);
    world
        .get_mut::<crate::components::Health>(straggler)
        .unwrap()
        .current = 10;
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 20, 0);
    load(&mut world, truck, UnitType::Artillery, 1);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    let AiCommand::Wait { target_pos } = command else {
        panic!("弱った敵1体のために降ろさず、前線の陣地へ向かうはず: {command:?}");
    };
    assert_eq!(target_pos, GridPosition { x: 15, y: 0 });
}

/// 前衛の足元を行き先にする運搬の盤面。左端が敵首都、右端が自軍首都。
/// 敵の戦車 (2,1) の 2 マス手前 (4,1) に自軍の戦車（前衛）、砲台を積んだ輸送車は (8,1)。
fn foot_plan_world() -> (World, Entity, Entity, Entity) {
    let mut world = naval_world(&["...............", "H.............H", "..............."]);
    property(&mut world, 2, 0, 1);
    property(&mut world, 1, 14, 1);
    spawn(&mut world, 2, UnitType::Tank, 2, 1);
    let vanguard = spawn(&mut world, 1, UnitType::Tank, 4, 1);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 8, 1);
    let gun = load(&mut world, truck, UnitType::Artillery, 1);
    (world, truck, gun, vanguard)
}

fn deferred_now(world: &World) -> HashSet<Entity> {
    deferred_carriers(world, PlayerId(1), 0)
}

/// 砲台を行き先 (4,1) から 1 マス以内へ降ろす命令か。
fn drops_near_plan(command: &AiCommand, gun: Entity) -> bool {
    matches!(
        command,
        AiCommand::Drop { cargo_entity, cargo_drop_pos, .. }
            if *cargo_entity == gun
                && cargo_drop_pos.x.abs_diff(4) + cargo_drop_pos.y.abs_diff(1) <= 1
    )
}

#[test]
fn foot_plan_waits_for_the_vanguard_to_vacate_then_drops_at_its_feet() {
    let (mut world, truck, gun, vanguard) = foot_plan_world();
    // 前衛がまだ動けるので、輸送車は判断を保留し、前衛の足元と止まるマスを置き場として予約する。
    assert!(decide(&mut world).is_none());
    assert!(deferred_now(&world).contains(&truck));
    let sites = reserved_gun_sites(&world, PlayerId(1));
    assert!(
        sites.contains(&(4, 1)),
        "前衛の足元を予約するはず: {sites:?}"
    );
    assert_eq!(sites.len(), 2, "降ろすマスと止まるマス: {sites:?}");
    // 足元に立つ前衛は、通常の戦術より先にどかす対象になる（2 度目は試さない）。
    assert_eq!(
        gun_site_blockers(&world, PlayerId(1), &HashSet::default()),
        vec![vanguard]
    );
    mark_gun_site_blocker_tried(&mut world, vanguard);
    assert!(gun_site_blockers(&world, PlayerId(1), &HashSet::default()).is_empty());

    // 前衛が前へ出て足元を空けたら、そこへ降ろす。
    *world.get_mut::<GridPosition>(vanguard).unwrap() = GridPosition { x: 3, y: 0 };
    world.get_mut::<HasMoved>(vanguard).unwrap().0 = true;
    world.get_mut::<ActionCompleted>(vanguard).unwrap().0 = true;
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(drops_near_plan(&command, gun), "{command:?}");
}

#[test]
fn foot_plan_final_pass_drops_beside_a_vanguard_that_stayed() {
    let (mut world, truck, gun, _) = foot_plan_world();
    assert!(decide(&mut world).is_none());
    // 前衛が動かずに手番の終わりが来たら、保留を解いて足元の隣へ降ろす。
    let (entity, command) = final_ferry_pass(&mut world, PlayerId(1), &HashSet::default()).unwrap();
    assert_eq!(entity, truck);
    assert!(drops_near_plan(&command, gun), "{command:?}");
    assert!(
        !matches!(command, AiCommand::Drop { cargo_drop_pos, .. } if cargo_drop_pos == GridPosition { x: 4, y: 1 }),
        "前衛の居るマスには降ろせない: {command:?}"
    );
    assert!(deferred_now(&world).is_empty());
}

#[test]
fn foot_plan_drops_at_once_when_the_vanguard_has_already_acted() {
    let (mut world, truck, gun, vanguard) = foot_plan_world();
    world.get_mut::<HasMoved>(vanguard).unwrap().0 = true;
    world.get_mut::<ActionCompleted>(vanguard).unwrap().0 = true;
    // 前衛はもう空けられないので待たない。足元は行き先から外れ、前衛から 2 マス以内で
    // 前衛より前に出ない空きマスのうち、敵の首都に最も近い所へ降ろす。
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(
            command,
            AiCommand::Drop { cargo_entity, cargo_drop_pos, .. }
                if cargo_entity == gun
                    && cargo_drop_pos.x == 3
                    && cargo_drop_pos.y != 1
        ),
        "{command:?}"
    );
    assert!(deferred_now(&world).is_empty());
}

#[test]
fn foot_plan_ignores_infantry_on_a_mountain_as_a_front() {
    let mut world = naval_world(&["...............", "H.^...........H", "..............."]);
    property(&mut world, 2, 0, 1);
    property(&mut world, 1, 14, 1);
    // 山の上の歩兵だけでは前線にならない（前衛が居ない）ので、従来の運び方で判断する。
    spawn(&mut world, 2, UnitType::Infantry, 2, 1);
    spawn(&mut world, 1, UnitType::Tank, 4, 1);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 8, 1);
    load(&mut world, truck, UnitType::Artillery, 1);
    let _ = decide(&mut world);
    assert!(deferred_now(&world).is_empty());
}

/// 輸送車に、前の手番から持ち越した行き先を入れる。
fn preset_foot_plan(world: &mut World, truck: Entity, cell: (usize, usize)) {
    let mut plans = FerryFootPlans::default();
    plans
        .plans
        .entry(PlayerId(1))
        .or_default()
        .insert(truck, cell);
    world.insert_resource(plans);
}

fn foot_plan_of(world: &World, truck: Entity) -> Option<(usize, usize)> {
    world
        .resource::<FerryFootPlans>()
        .plans
        .get(&PlayerId(1))
        .and_then(|plans| plans.get(&truck))
        .copied()
}

/// 運ぶ途中なら自軍の工場の上でも止まる（手前で止まると到着が遅れる）。工場の上から動ける手番に、
/// 居続けはしない。
#[test]
fn loaded_truck_passes_over_an_own_factory_on_its_way() {
    let factory = 18;
    let stop_from = |start: usize| {
        let mut world = naval_world(&["H.................F..H........."]);
        property(&mut world, 2, 0, 0);
        property(&mut world, 1, factory, 0);
        property(&mut world, 1, 21, 0);
        spawn(&mut world, 2, UnitType::Tank, 2, 0);
        // 前線に置き場が無いので、前の行き先へ向かい続ける。
        let other_truck = spawn(&mut world, 1, UnitType::SupplyTruck, 30, 0);
        for (unit_type, x) in [
            (UnitType::Tank, 4),
            (UnitType::Infantry, 5),
            (UnitType::Infantry, 6),
        ] {
            let unit = spawn(&mut world, 1, unit_type, x, 0);
            world.get_mut::<HasMoved>(unit).unwrap().0 = true;
            world.get_mut::<ActionCompleted>(unit).unwrap().0 = true;
        }
        let truck = spawn(&mut world, 1, UnitType::SupplyTruck, start, 0);
        load(&mut world, truck, UnitType::Artillery, 1);
        preset_foot_plan(&mut world, truck, (factory - 7, 0));
        world
            .resource_mut::<FerryFootPlans>()
            .plans
            .get_mut(&PlayerId(1))
            .unwrap()
            .insert(other_truck, (4, 0));
        match decide(&mut world) {
            Some((entity, AiCommand::Wait { target_pos })) if entity == truck => target_pos.x,
            other => panic!("行き先へ進むはず: {other:?}"),
        }
    };
    // 移動力は5なので、工場までちょうど届く。
    assert_eq!(stop_from(factory + 5), factory);
    assert_eq!(stop_from(factory), factory - 5);
}

#[test]
fn foot_plan_follows_the_nearest_vanguard_when_the_front_runs_ahead() {
    let mut world = naval_world(&[
        "....................",
        "H..................H",
        "....................",
    ]);
    property(&mut world, 2, 0, 1);
    property(&mut world, 1, 19, 1);
    spawn(&mut world, 2, UnitType::Tank, 2, 1);
    spawn(&mut world, 1, UnitType::Tank, 4, 1);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 15, 1);
    load(&mut world, truck, UnitType::Artillery, 1);
    // 前の行き先 (12,1) は、前線が (4,1) まで進んで前衛の盾の後ろではなくなった。
    // 前の行き先から 5 マス以内に候補が無いので、前の行き先に最も近い前衛の後ろへ移す。
    preset_foot_plan(&mut world, truck, (12, 1));
    let _ = decide(&mut world);
    let plan = foot_plan_of(&world, truck).unwrap();
    assert!((4..=6).contains(&plan.0), "{plan:?}");
}

#[test]
fn foot_plan_keeps_the_gun_loaded_when_the_front_has_no_room() {
    let mut world = naval_world(&["H..................H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 19, 0);
    spawn(&mut world, 2, UnitType::Tank, 2, 0);
    // 前衛 (4,0) の足元は別の輸送車の行き先で、後ろ (5,0),(6,0) はもう動けない味方でふさがっている。
    let other_truck = spawn(&mut world, 1, UnitType::SupplyTruck, 18, 0);
    for x in 4..=6 {
        let unit = spawn(
            &mut world,
            1,
            if x == 4 {
                UnitType::Tank
            } else {
                UnitType::Infantry
            },
            x,
            0,
        );
        world.get_mut::<HasMoved>(unit).unwrap().0 = true;
        world.get_mut::<ActionCompleted>(unit).unwrap().0 = true;
    }
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 15, 0);
    load(&mut world, truck, UnitType::Artillery, 1);
    // 前線に置き場が無いので、別の方面へ選び直さず、積んだまま前の行き先 (12,0) へ向かう
    // （前線より後ろには降ろさない）。
    preset_foot_plan(&mut world, truck, (12, 0));
    world
        .resource_mut::<FerryFootPlans>()
        .plans
        .get_mut(&PlayerId(1))
        .unwrap()
        .insert(other_truck, (4, 0));
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(command, AiCommand::Wait { target_pos } if target_pos.x.abs_diff(12) <= 1),
        "{command:?}"
    );
    assert_eq!(foot_plan_of(&world, truck), Some((12, 0)));
}

#[test]
fn foot_plan_shifts_within_its_sector_when_the_front_advances() {
    let (mut world, truck, _, _) = foot_plan_world();
    // 前の行き先 (8,1) は前衛 (4,1) から 4 マスで、盾の後ろではない。前の行き先から
    // 5 マス以内の、前衛の盾の後ろ（前衛から 2 マス以内）へ移す。
    preset_foot_plan(&mut world, truck, (8, 1));
    let _ = decide(&mut world);
    let plan = foot_plan_of(&world, truck).unwrap();
    assert!((4..=6).contains(&plan.0), "{plan:?}");
}

#[test]
fn foot_plan_abandons_a_plan_next_to_a_front_enemy() {
    let (mut world, truck, _, _) = foot_plan_world();
    // 前の行き先 (3,1) は前線の敵 (2,1) の隣になった。据えられないので捨て、選び直す。
    preset_foot_plan(&mut world, truck, (3, 1));
    assert!(decide(&mut world).is_none());
    assert_eq!(foot_plan_of(&world, truck), Some((4, 1)));
}

#[test]
fn foot_plan_approaches_the_vanguard_loaded_when_the_front_has_no_site() {
    let mut world = naval_world(&["H..................H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 19, 0);
    spawn(&mut world, 2, UnitType::Tank, 2, 0);
    // 前衛 (3,0) は敵の隣で、その後ろ (4,0),(5,0) は撃ち終えた砲台でふさがっている。
    spawn(&mut world, 1, UnitType::Tank, 3, 0);
    for x in 4..=5 {
        let unit = spawn(&mut world, 1, UnitType::Artillery, x, 0);
        world.get_mut::<HasMoved>(unit).unwrap().0 = true;
        world.get_mut::<ActionCompleted>(unit).unwrap().0 = true;
    }
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 12, 0);
    load(&mut world, truck, UnitType::Artillery, 1);
    // 前線に置き場が無くても、その場に降ろさず、積んだまま前衛へ近づく。
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(command, AiCommand::Wait { target_pos } if target_pos.x < 12),
        "{command:?}"
    );
}

#[test]
fn foot_plan_approaches_as_close_as_the_truck_can_reach() {
    let mut world = naval_world(&[
        "...^................",
        "H.^^^..............H",
        "...^................",
    ]);
    property(&mut world, 2, 0, 1);
    property(&mut world, 1, 19, 1);
    spawn(&mut world, 2, UnitType::Tank, 1, 1);
    // 前衛は 2 つ: 山の上の歩兵 (3,1) と戦車 (1,2)。どちらも輸送車は山にさえぎられて隣まで行けない。
    spawn(&mut world, 1, UnitType::Infantry, 3, 1);
    spawn(&mut world, 1, UnitType::Tank, 1, 2);
    // 前衛の後ろの置き場は、撃ち終えた砲台でふさがっている。
    for (x, y) in [(2, 2), (5, 1), (4, 0), (4, 2), (2, 0)] {
        let unit = spawn(&mut world, 1, UnitType::Artillery, x, y);
        world.get_mut::<HasMoved>(unit).unwrap().0 = true;
        world.get_mut::<ActionCompleted>(unit).unwrap().0 = true;
    }
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 15, 1);
    load(&mut world, truck, UnitType::Artillery, 1);
    // 前衛のマスへの道が無くても諦めず、行ける所のうち前衛に近い所へ積んだまま近づく。
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(command, AiCommand::Wait { target_pos } if target_pos.x < 15),
        "{command:?}"
    );
}

#[test]
fn foot_plan_truck_steps_closer_even_when_only_one_cell_closer_is_open() {
    // foot_plan_approaches_as_close_as_the_truck_can_reach と同じ盤面で、輸送車を前衛の近くに置く。
    // この手番に寄れるのは 1 マスだけ。この手番の移動を「1 手番かかる」と数えると、
    // 「その場（0 手番＋距離）」と「1 マス寄る（1 手番＋距離−1）」が同点になって寄らない。
    let mut world = naval_world(&[
        "...^................",
        "H.^^^..............H",
        "...^................",
    ]);
    property(&mut world, 2, 0, 1);
    property(&mut world, 1, 19, 1);
    spawn(&mut world, 2, UnitType::Tank, 1, 1);
    spawn(&mut world, 1, UnitType::Infantry, 3, 1);
    spawn(&mut world, 1, UnitType::Tank, 1, 2);
    for (x, y) in [(2, 2), (5, 1), (4, 0), (4, 2), (2, 0)] {
        let unit = spawn(&mut world, 1, UnitType::Artillery, x, y);
        world.get_mut::<HasMoved>(unit).unwrap().0 = true;
        world.get_mut::<ActionCompleted>(unit).unwrap().0 = true;
    }
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 6, 0);
    load(&mut world, truck, UnitType::Artillery, 1);
    // 旧規則に任せても寄ることがあるので、前衛へ寄る判断（approach_vanguard）そのものを確かめる。
    let command = with_ferry(
        &mut world,
        PlayerId(1),
        &HashSet::default(),
        false,
        |ferry| {
            let carrier = ferry.unit(truck).unwrap();
            let vanguard = ferry.vanguard();
            ferry.approach_vanguard(carrier, &vanguard, true)
        },
    );
    assert!(
        matches!(command, Some(AiCommand::Wait { target_pos }) if (target_pos.x, target_pos.y) != (6, 0)),
        "1 マスでも前衛へ寄るはず: {command:?}"
    );
}

/// 前衛の隣の輸送車: 1 列の陸地で、山の上の前衛の歩兵 (3,0) の後ろ (4,0) に砲台を積んだ輸送車が居る。
/// 砲台は山（前衛のマス）に入れず、前衛の後ろの置き場 (5,0) は撃ち終えた砲台でふさがっていて、
/// 前衛の足元の置き場が無い。輸送車の今のマスは前衛の隣で、これ以上は寄れない。
fn alongside_world(enemy: UnitType) -> (World, Entity) {
    let mut world = naval_world(&["H..^............H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 16, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::HeavySpGun, 88);
    world.insert_resource(chart);
    spawn(&mut world, 2, enemy, 1, 0);
    spawn(&mut world, 1, UnitType::Infantry, 3, 0);
    let blocker = spawn(&mut world, 1, UnitType::Artillery, 5, 0);
    world.get_mut::<HasMoved>(blocker).unwrap().0 = true;
    world.get_mut::<ActionCompleted>(blocker).unwrap().0 = true;
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 4, 0);
    load(&mut world, truck, UnitType::Artillery, 1);
    (world, truck)
}

#[test]
fn foot_plan_truck_alongside_the_vanguard_drops_where_the_gun_has_a_target() {
    // 射程（3〜6）に重自走砲が入る (6,0)〜(7,0) に降ろせる。前衛の隣でこれ以上寄れないので、
    // 積んだまま待たずに降ろす。
    let (mut world, truck) = alongside_world(UnitType::HeavySpGun);
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(command, AiCommand::Drop { cargo_drop_pos, .. } if cargo_drop_pos.x >= 6),
        "射程に敵が入るマスに降ろすはず: {command:?}"
    );
}

#[test]
fn foot_plan_truck_alongside_the_vanguard_holds_when_no_drop_has_a_target() {
    // 敵（軽戦車）は砲台で撃っても価値が無く（損害表に無い）、降ろす所が無い。前衛の隣のまま積んで待ち、
    // 従来の運び方のように陣地や要衝を探して前衛から離れない。
    let (mut world, truck) = alongside_world(UnitType::Tank);
    let command = decide(&mut world);
    assert!(
        command.as_ref().is_none_or(|(entity, command)| *entity != truck
            || matches!(command, AiCommand::Wait { target_pos } if (target_pos.x, target_pos.y) == (4, 0))),
        "前衛の隣で積んだまま待つはず: {command:?}"
    );
}

#[test]
fn foot_plan_truck_alongside_the_vanguard_backs_out_of_fire_while_holding() {
    // 敵の砲台 (1,0)（射程 3〜6）が輸送車の今のマス (4,0) を撃てる。こちらの砲台で撃っても価値が無く
    // （損害表に無い）、降ろす所も無い。積んだままでは撃てないので、撃たれるマスに居座らず、
    // 撃たれないマスのうち前衛に最も近い (8,0) まで下がって待つ。
    let (mut world, truck) = alongside_world(UnitType::Artillery);
    world.resource_mut::<DamageChart>().insert_damage(
        UnitType::Artillery,
        UnitType::SupplyTruck,
        40,
    );
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, truck);
    assert!(
        matches!(command, AiCommand::Wait { target_pos } if (target_pos.x, target_pos.y) == (8, 0)),
        "撃たれないマスまで下がって待つはず: {command:?}"
    );
}

#[test]
fn foot_plan_truck_that_cannot_approach_holds_instead_of_following_the_old_rule() {
    // foot_plan_approaches_as_close_as_the_truck_can_reach と同じ盤面で、輸送車はもう寄れる限り寄った (5,0)。
    // 前衛の隣ではないが、これ以上は寄れず、降ろす所も無い。従来の運び方は届かない前衛のマス (1,2) を
    // 目指して動くが、前衛の足元の運搬は従来の運び方に任せず、撃たれないその場で積んだまま待つ。
    let mut world = naval_world(&[
        "...^................",
        "H.^^^..............H",
        "...^................",
    ]);
    property(&mut world, 2, 0, 1);
    property(&mut world, 1, 19, 1);
    spawn(&mut world, 2, UnitType::Tank, 1, 1);
    spawn(&mut world, 1, UnitType::Infantry, 3, 1);
    spawn(&mut world, 1, UnitType::Tank, 1, 2);
    for (x, y) in [(2, 2), (5, 1), (4, 0), (4, 2), (2, 0)] {
        let unit = spawn(&mut world, 1, UnitType::Artillery, x, y);
        world.get_mut::<HasMoved>(unit).unwrap().0 = true;
        world.get_mut::<ActionCompleted>(unit).unwrap().0 = true;
    }
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 5, 0);
    load(&mut world, truck, UnitType::Artillery, 1);
    let command = decide(&mut world);
    assert!(
        command.as_ref().is_none_or(|(entity, command)| *entity != truck
            || matches!(command, AiCommand::Wait { target_pos } if (target_pos.x, target_pos.y) == (5, 0))),
        "その場で積んだまま待つはず: {command:?}"
    );
}

#[test]
fn foot_plan_gun_outside_its_route_fires_instead_of_boarding() {
    let mut world = naval_world(&["H.............................H"]);
    property(&mut world, 2, 0, 0);
    property(&mut world, 1, 30, 0);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::HeavySpGun, 88);
    world.insert_resource(chart);
    // gun_away_from_its_attack_route_boards_even_with_a_target_in_range と同じ盤面。
    // 前衛の足元の運搬では降ろし先を受け持ち範囲と関係なく決めるので、受け持ち範囲の外でも
    // 射程に敵（x=21 の重自走砲）が居る砲台は、乗り直さずにその場で撃つ。
    set_route_posture(
        &mut world,
        GridPosition { x: 3, y: 0 },
        GridPosition { x: 29, y: 0 },
    );
    set_previous_guns(&mut world, &[]);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 16, 0);
    spawn(&mut world, 1, UnitType::SupplyTruck, 15, 0);
    let target = spawn(&mut world, 2, UnitType::HeavySpGun, 21, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 0, 0);

    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, gun);
    assert!(
        matches!(command, AiCommand::Attack { target_entity, .. } if target_entity == target),
        "射程の重自走砲を撃つはず: {command:?}"
    );
}

/// 受け持ち（`post`）と、そのマスが受け持ちの範囲か（`in_zone`）を、読むだけの判断で求める。
fn post_and_zone(
    world: &mut World,
    gun: Entity,
    cells: &[(usize, usize)],
) -> (Option<post::GunPost>, Vec<bool>) {
    with_ferry(world, PlayerId(1), &HashSet::default(), false, |ferry| {
        let unit = ferry.unit(gun).unwrap();
        (
            ferry.post(unit),
            cells
                .iter()
                .map(|cell| ferry.in_zone(unit, *cell))
                .collect(),
        )
    })
}

#[test]
fn foot_plan_post_is_the_front_behind_the_vanguard() {
    let mut world = naval_world(&["...............", "H.............H", "..............."]);
    property(&mut world, 2, 0, 1);
    property(&mut world, 1, 14, 1);
    spawn(&mut world, 2, UnitType::Tank, 2, 1);
    spawn(&mut world, 1, UnitType::Tank, 4, 1);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 12, 1);
    // 受け持ちは前線: 向かう先は最寄りの前衛 (4,1)。範囲は前衛から射程以内で前衛より前に出ないマス
    // （従来の守り場所は使わない）。
    let (post, zone) = post_and_zone(&mut world, gun, &[(6, 1), (4, 1), (7, 1), (12, 1)]);
    let post = post.unwrap();
    assert_eq!(post.kind, post::PostKind::Front);
    assert_eq!(post.point, GridPosition { x: 4, y: 1 });
    // 砲台の射程は 3〜6: (7,1) は前衛から 3 マスで範囲の中、(12,1) は 8 マスで範囲の外。
    assert_eq!(zone, vec![true, true, true, false]);
}

#[test]
fn foot_plan_post_of_a_loaded_gun_is_its_carrier_destination() {
    let (mut world, truck, gun, _) = foot_plan_world();
    preset_foot_plan(&mut world, truck, (5, 0));
    let (post, _) = post_and_zone(&mut world, gun, &[]);
    assert_eq!(post.unwrap().point, GridPosition { x: 5, y: 0 });
}

#[test]
fn foot_plan_gun_left_behind_the_front_boards_to_move_up() {
    let mut world = naval_world(&["...............", "H.............H", "..............."]);
    property(&mut world, 2, 0, 1);
    property(&mut world, 1, 14, 1);
    spawn(&mut world, 2, UnitType::Tank, 2, 1);
    spawn(&mut world, 1, UnitType::Tank, 4, 1);
    // 前線 (4,1) から射程より後ろに取り残された、撃てる敵の居ない砲台は、隣の輸送車へ乗って前へ出る。
    let gun = spawn(&mut world, 1, UnitType::Artillery, 11, 1);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 10, 1);
    world.get_mut::<HasMoved>(truck).unwrap().0 = true;
    world.get_mut::<ActionCompleted>(truck).unwrap().0 = true;
    let (entity, command) = decide(&mut world).unwrap();
    assert_eq!(entity, gun);
    assert!(
        matches!(command, AiCommand::Load { transport_entity, .. } if transport_entity == truck),
        "{command:?}"
    );
}

/// 弾の尽きた砲台は、隣の補給輸送車の補給が済むまで先撃ちの撃ち手にしない（補給は未行動の部隊に
/// しかできないので、先に撃つと補給できなくなる）。弾が残っていれば補給を待たずに撃つ
/// （補給は弾が尽きてから）。
#[test]
fn gun_that_the_adjacent_truck_can_resupply_is_held_from_firing_first() {
    let mut world = line_world();
    spawn(&mut world, 1, UnitType::SupplyTruck, 9, 0);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 8, 0);
    spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);
    assert!(!indirect_fire_holds(&mut world, PlayerId(1), &HashSet::default()).contains(&gun));

    world.get_mut::<crate::components::Ammo>(gun).unwrap().ammo1 = 1;
    assert!(!indirect_fire_holds(&mut world, PlayerId(1), &HashSet::default()).contains(&gun));

    world.get_mut::<crate::components::Ammo>(gun).unwrap().ammo1 = 0;
    assert!(indirect_fire_holds(&mut world, PlayerId(1), &HashSet::default()).contains(&gun));
}

/// 補給の必要がある重自走砲は、この手番に隣へ来られる補給輸送車が居れば補給を待つ。
/// 届かない補給輸送車しか居なければ止めない。
#[test]
fn heavy_gun_waits_for_a_truck_that_can_reach_it_this_turn() {
    let reach_world = |truck_x: usize| {
        let mut world = line_world();
        let gun = spawn(&mut world, 1, UnitType::HeavySpGun, 4, 0);
        world
            .get_mut::<crate::components::Fuel>(gun)
            .unwrap()
            .current = 1;
        spawn(&mut world, 1, UnitType::SupplyTruck, truck_x, 0);
        (world, gun)
    };
    let (mut near, gun) = reach_world(7);
    assert!(indirect_fire_holds(&mut near, PlayerId(1), &HashSet::default()).contains(&gun));

    let (mut far, gun) = reach_world(15);
    let truck_move = MasterDataRegistry::load()
        .unwrap()
        .create_unit_stats(&UnitName(UnitType::SupplyTruck.as_str().to_owned()))
        .unwrap()
        .max_movement as usize;
    assert!(15 - 4 > truck_move + 1, "補給輸送車は隣まで届かない");
    assert!(!indirect_fire_holds(&mut far, PlayerId(1), &HashSet::default()).contains(&gun));
}

/// 北と南の 2 本の道の盤面。左の (0,2) が敵首都、右の (14,2) が自軍首都で、間は海。
/// 北の道 (6,0) と南の道 (4,4) に前衛（自軍の戦車）が居て、それぞれ 2 マス先に敵の戦車が居る。
/// 砲台を積んだ輸送車は北の道の (12,0) に居て、北の前衛の方が近い。
fn two_road_world() -> (World, Entity) {
    let mut world = naval_world(&[
        "...............",
        "..~~~~~~~~~~~..",
        "H.~~~~~~~~~~~.H",
        "..~~~~~~~~~~~..",
        "...............",
    ]);
    property(&mut world, 2, 0, 2);
    property(&mut world, 1, 14, 2);
    spawn(&mut world, 2, UnitType::Tank, 4, 0);
    spawn(&mut world, 1, UnitType::Tank, 6, 0);
    spawn(&mut world, 2, UnitType::Tank, 2, 4);
    spawn(&mut world, 1, UnitType::Tank, 4, 4);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 12, 0);
    load(&mut world, truck, UnitType::Artillery, 1);
    (world, truck)
}

/// 方面の起点（最初に選んだ迎え撃つ要衝）を入れる。
fn preset_route_anchor(world: &mut World, cell: (usize, usize)) {
    world
        .get_resource_or_insert_with(FerryFootPlans::default)
        .anchors
        .insert(PlayerId(1), cell);
}

#[test]
fn foot_plan_without_a_sector_heads_for_the_nearest_front() {
    // 方面の起点が無ければ、従来どおり近い北の前線へ運ぶ（次のテストの対照）。
    let (mut world, truck) = two_road_world();
    let _ = decide(&mut world);
    let plan = foot_plan_of(&world, truck).unwrap();
    assert!(plan.1 <= 1, "{plan:?}");
}

#[test]
fn foot_plan_does_not_carry_the_gun_to_a_front_off_its_sector() {
    // 方面の起点が南の道 (8,4) なら、北の道の前線は帯の外（迂回 14）。近くても北へは運ばず、
    // 南の道の前衛の所へ運ぶ。
    let (mut world, truck) = two_road_world();
    preset_route_anchor(&mut world, (8, 4));
    let decision = decide(&mut world);
    let plan = foot_plan_of(&world, truck).unwrap();
    assert!(plan.1 >= 3, "{plan:?}");
    if let Some((entity, AiCommand::Wait { target_pos })) = decision
        && entity == truck
    {
        assert!(target_pos.y >= 1, "北の道を進まない: {target_pos:?}");
    }
}

#[test]
fn first_intercept_site_becomes_the_sector_anchor() {
    // 前線ができる前（前衛が居ない）に選んだ迎え撃つ要衝を、方面の起点として持ち続ける。
    let mut world = naval_world(&["...............", "H.............H", "..............."]);
    property(&mut world, 2, 0, 1);
    property(&mut world, 1, 14, 1);
    spawn(&mut world, 2, UnitType::Tank, 2, 1);
    spawn(&mut world, 1, UnitType::Infantry, 12, 0);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 13, 2);
    load(&mut world, truck, UnitType::Artillery, 1);
    let _ = decide(&mut world);
    let anchor = world
        .resource::<FerryFootPlans>()
        .anchors
        .get(&PlayerId(1))
        .copied();
    assert!(anchor.is_some(), "迎え撃つ要衝を方面の起点にするはず");
}

#[test]
fn foot_plan_sector_follows_the_main_attack_of_the_route_posture() {
    // 配分案の主攻の集結点が南の道 (8,4) なら、部隊と同じく南の道の前衛の所へ運ぶ
    // （北の前線の方が近くても運ばない）。
    let (mut world, truck) = two_road_world();
    set_route_posture(
        &mut world,
        GridPosition { x: 8, y: 4 },
        GridPosition { x: 13, y: 0 },
    );
    let _ = decide(&mut world);
    let plan = foot_plan_of(&world, truck).unwrap();
    assert!(plan.1 >= 3, "{plan:?}");
}

/// 守りの砲台の盤面: 二本道の盤面の南の道に前線があり、自陣の (13,2) に砲台が据わっていて、
/// 隣の (13,3) に空の輸送車が居る。配分案の守りの要衝は `defend`。
fn defense_gun_world(defend: GridPosition) -> (World, Entity) {
    let mut world = naval_world(&[
        "...............",
        "..~~~~~~~~~~~..",
        "H.~~~~~~~~~~~.H",
        "..~~~~~~~~~~~..",
        "...............",
    ]);
    property(&mut world, 2, 0, 2);
    property(&mut world, 1, 14, 2);
    spawn(&mut world, 2, UnitType::Tank, 2, 4);
    spawn(&mut world, 1, UnitType::Tank, 4, 4);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 13, 2);
    spawn(&mut world, 1, UnitType::SupplyTruck, 13, 3);
    set_route_posture(&mut world, GridPosition { x: 8, y: 4 }, defend);
    (world, gun)
}

/// 砲台が輸送車に乗る命令か。
fn boards(decision: &Option<(Entity, AiCommand)>, gun: Entity) -> bool {
    matches!(decision, Some((entity, AiCommand::Load { .. })) if *entity == gun)
}

#[test]
fn gun_covering_a_defended_key_point_stays_instead_of_going_to_the_front() {
    // 守りの要衝 (13,0) は砲台から 2 マス（射程の中）。前線へ運ばず、その場で守る。
    let (mut world, gun) = defense_gun_world(GridPosition { x: 13, y: 0 });
    let decision = decide(&mut world);
    assert!(!boards(&decision, gun), "{decision:?}");
}

#[test]
fn gun_out_of_range_of_the_defended_key_point_is_carried_to_the_front() {
    // 守りの要衝 (8,0) は砲台から 7 マス（射程の外）。守りに残さず、前線へ運ぶ（前のテストの対照）。
    let (mut world, gun) = defense_gun_world(GridPosition { x: 8, y: 0 });
    let decision = decide(&mut world);
    assert!(boards(&decision, gun), "{decision:?}");
}

#[test]
fn multi_source_own_costs_matches_per_unit_dijkstra_across_zoc_and_profiles() {
    let world = naval_world(&[
        "..........",
        "..^^~..=..",
        "..........",
        "..=..^^...",
        "..........",
    ]);
    let map = world.resource::<Map>().clone();
    let registry = world.resource::<MasterDataRegistry>().clone();
    let mut enemy_cells = HashMap::default();
    // 敵ユニットと敵 ZOC（(3,0) に敵戦車 → 自軍部隊 (2,0) は ZOC 内スタートになる）
    enemy_cells.insert(
        (3, 0),
        OccupantInfo {
            player_id: PlayerId(2),
            is_transport: false,
            unit_type: UnitType::Tank,
            loadable_types: Vec::new(),
            free_slots: 0,
        },
    );
    enemy_cells.insert(
        (7, 2),
        OccupantInfo {
            player_id: PlayerId(2),
            is_transport: false,
            unit_type: UnitType::Infantry,
            loadable_types: Vec::new(),
            free_slots: 0,
        },
    );
    let starts = vec![(2, 0), (0, 4), (5, 2)];
    for movement_type in [MovementType::Infantry, MovementType::Tank] {
        let multi = foot_plan::multi_source_own_costs(
            &map,
            &enemy_cells,
            &starts,
            movement_type,
            PlayerId(1),
            &registry,
        );
        let mut expected: HashMap<(usize, usize), u32> = HashMap::default();
        for &start in &starts {
            let single = calculate_reachable_tile_costs(
                &map,
                &enemy_cells,
                start,
                movement_type,
                u32::MAX / 2,
                u32::MAX,
                PlayerId(1),
                UnitType::Tank,
                &registry,
            );
            for (cell, cost) in single {
                let entry = expected.entry(cell).or_insert(u32::MAX);
                *entry = (*entry).min(cost);
            }
        }
        assert_eq!(multi, expected, "movement_type={movement_type:?}");
    }
}

#[test]
fn terrain_cost_cache_shares_results_and_invalidates_on_map_change() {
    let mut world = naval_world(&["........", "........"]);
    let registry = world.resource::<MasterDataRegistry>().clone();
    let mut cache = foot_plan::FerryTerrainCostCache::default();
    let first = {
        let map = world.resource::<Map>();
        cache.get_or_compute(
            map,
            &registry,
            PlayerId(1),
            (0, 0),
            MovementType::ArmoredCar,
            UnitType::SupplyTruck,
        )
    };
    let cached = {
        let map = world.resource::<Map>();
        cache.get_or_compute(
            map,
            &registry,
            PlayerId(1),
            (0, 0),
            MovementType::ArmoredCar,
            UnitType::SupplyTruck,
        )
    };
    assert!(std::sync::Arc::ptr_eq(&first, &cached));
    // マップの地形が変化したらキャッシュを破棄して再計算する。
    world
        .resource_mut::<Map>()
        .set_terrain(3, 0, Terrain::Mountain)
        .unwrap();
    let updated = {
        let map = world.resource::<Map>();
        cache.get_or_compute(
            map,
            &registry,
            PlayerId(1),
            (0, 0),
            MovementType::ArmoredCar,
            UnitType::SupplyTruck,
        )
    };
    assert!(!std::sync::Arc::ptr_eq(&first, &updated));
    assert!(updated[&(3, 0)] > first[&(3, 0)]);
}

#[test]
fn indirect_first_fast_guard_preserves_gun_route_assignment_and_detects_shots() {
    let mut world = line_world();
    spawn(&mut world, 1, UnitType::SupplyTruck, 13, 0);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 12, 0);
    // 最初は射程外（距離 10）なので候補無し、かつ GunRouteAssignment はその手番で初期化される。
    let foe = spawn(&mut world, 2, UnitType::HeavySpGun, 2, 0);
    ensure_gun_routes(&mut world, PlayerId(1), 1);
    assert!(
        world
            .get_resource::<GunRouteAssignment>()
            .and_then(|m| m.by_player.get(&PlayerId(1)))
            .is_some_and(|r| r.seen.contains(&gun) && r.turn == 1)
    );
    assert!(
        !crate::ai::v4::capture_completion::has_available_indirect_shot_candidate(
            &world,
            PlayerId(1),
            &HashSet::default(),
        )
    );
    // 敵を射程内（距離 4）へ移すと候補ありと判定される。
    *world.get_mut::<GridPosition>(foe).unwrap() = GridPosition { x: 8, y: 0 };
    assert!(
        crate::ai::v4::capture_completion::has_available_indirect_shot_candidate(
            &world,
            PlayerId(1),
            &HashSet::default(),
        )
    );
}

#[test]
fn does_not_drop_gun_onto_bridge_even_when_only_option() {
    let mut world = line_world();
    let mut map = crate::ai::v4::test_support::flat_map(16, 3);
    // y=0, y=2 は海、y=1 の x=6..=9 は橋。橋の上しか降車候補がない状況を作る。
    for x in 0..16 {
        map.set_terrain(x, 0, Terrain::Sea).unwrap();
        map.set_terrain(x, 2, Terrain::Sea).unwrap();
    }
    for x in 6..=9 {
        map.set_terrain(x, 1, Terrain::Bridge).unwrap();
    }
    world.insert_resource(map);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Infantry, 80);
    world.insert_resource(chart);

    spawn(&mut world, 2, UnitType::Infantry, 2, 1);
    spawn(&mut world, 1, UnitType::Tank, 4, 1);
    // 輸送車 (x=7, y=1) は橋上。x=5 以前を味方で埋めておけば、空いているのは橋上 (x=6, 8, 9) のみ。
    spawn(&mut world, 1, UnitType::Infantry, 5, 1);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 7, 1);
    load(&mut world, truck, UnitType::Artillery, 1);

    if let Some((entity, command)) = decide(&mut world)
        && entity == truck
        && let AiCommand::Drop { cargo_drop_pos, .. } = command
    {
        let map = world.resource::<Map>();
        assert_ne!(
            map.get_terrain(cargo_drop_pos.x, cargo_drop_pos.y),
            Some(Terrain::Bridge),
            "橋マスへ砲台を降ろしてはいけない: {cargo_drop_pos:?}"
        );
    }
}

#[test]
fn foot_plan_does_not_drop_gun_onto_bridge() {
    let mut world = line_world();
    let mut map = crate::ai::v4::test_support::flat_map(16, 3);
    for x in 0..16 {
        map.set_terrain(x, 0, Terrain::Sea).unwrap();
        map.set_terrain(x, 2, Terrain::Sea).unwrap();
    }
    for x in 6..=9 {
        map.set_terrain(x, 1, Terrain::Bridge).unwrap();
    }
    world.insert_resource(map);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Infantry, 80);
    world.insert_resource(chart);

    spawn(&mut world, 2, UnitType::Infantry, 2, 1);
    spawn(&mut world, 1, UnitType::Tank, 4, 1);
    spawn(&mut world, 1, UnitType::Infantry, 5, 1);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 7, 1);
    load(&mut world, truck, UnitType::Artillery, 1);

    if let Some((entity, command)) = decide(&mut world)
        && entity == truck
        && let AiCommand::Drop { cargo_drop_pos, .. } = command
    {
        let map = world.resource::<Map>();
        assert_ne!(
            map.get_terrain(cargo_drop_pos.x, cargo_drop_pos.y),
            Some(Terrain::Bridge),
            "foot_plan でも橋マスへ砲台を降ろしてはいけない: {cargo_drop_pos:?}"
        );
    }
}

/// 陣地の評価を試す盤面: 敵の戦車 2 両が離れて居て、左の戦車だけを自軍の砲台が射程に収めている。
/// 積んである砲台を返す。
fn covered_enemy_world() -> (World, Entity) {
    let mut world = naval_world(&["....................", "H..................H"]);
    property(&mut world, 2, 0, 1);
    property(&mut world, 1, 19, 1);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Tank, 70);
    world.insert_resource(chart);
    spawn(&mut world, 2, UnitType::Tank, 2, 0);
    spawn(&mut world, 2, UnitType::Tank, 16, 0);
    // 左右の陣地の盾。
    spawn(&mut world, 1, UnitType::Tank, 5, 1);
    spawn(&mut world, 1, UnitType::Tank, 13, 1);
    spawn(&mut world, 1, UnitType::Artillery, 6, 0);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 9, 1);
    let gun = load(&mut world, truck, UnitType::Artillery, 1);
    (world, gun)
}

#[test]
fn a_site_is_worth_less_when_another_gun_already_covers_its_enemy() {
    // 左右の陣地は、敵だけを見れば同じ値（同じ種類の戦車が 1 両ずつ、同じ距離）。
    // 左の戦車はほかの砲台が撃つので、まだ誰も撃たない右の戦車を撃てる陣地の方が高い。
    let (mut world, gun) = covered_enemy_world();
    let skip = HashSet::default();
    with_ferry(&mut world, PlayerId(1), &skip, false, |ferry| {
        let gun = ferry.unit(gun).unwrap();
        let (left_site, right_site) = ((7, 0), (11, 0));
        assert_eq!(
            ferry.fire_value(gun, left_site),
            ferry.fire_value(gun, right_site)
        );
        let left = ferry.hp_left_by_other_guns(gun);
        let covered = ferry.site_value(gun, left_site, &left);
        let open = ferry.site_value(gun, right_site, &left);
        assert!(open > covered, "右 {open} > 左 {covered} のはず");
    });
}

/// map_47 の先攻 16 手番目（V4 対 V200）を縮めた盤面。敵首都 (8,10) の島へ陸から入る道は右の橋
/// (11..=14,12) だけで、前衛は右岸に居る。砲台を積んだ補給輸送車は、島の左上の対岸に並ぶ。
/// 返す値は、砲台を積んだ輸送車。
fn map_47_island_siege() -> (World, Vec<Entity>) {
    let data = MasterDataRegistry::load().unwrap();
    let (mut world, _) = crate::setup::initialize_world_from_master_data_with_topology(
        &data,
        "map_47",
        crate::resources::GridTopology::Hex,
    )
    .unwrap();
    let initial = world
        .query_filtered::<Entity, With<UnitStats>>()
        .iter(&world)
        .collect::<Vec<_>>();
    for unit in initial {
        world.despawn(unit);
    }
    for (unit_type, x, y) in [
        (UnitType::Tank, 10, 11),
        (UnitType::Artillery, 8, 9),
        (UnitType::Artillery, 8, 10),
        (UnitType::HeavySpGun, 7, 9),
        (UnitType::HeavySpGun, 6, 13),
        (UnitType::Recon, 10, 10),
        (UnitType::Mech, 9, 8),
        (UnitType::Mech, 7, 10),
        (UnitType::Mech, 9, 11),
        (UnitType::Infantry, 11, 12),
        (UnitType::Infantry, 12, 12),
        (UnitType::Infantry, 13, 12),
        (UnitType::Infantry, 16, 12),
        (UnitType::Tank, 14, 13),
    ] {
        spawn(&mut world, 2, unit_type, x, y);
    }
    // 右岸の前衛と、左上の対岸に居る部隊。この手番の行動は済んでいる。
    for (unit_type, x, y) in [
        (UnitType::MdTank, 16, 10),
        (UnitType::MdTank, 16, 11),
        (UnitType::Recon, 15, 11),
        (UnitType::Infantry, 15, 10),
        (UnitType::Infantry, 14, 9),
        (UnitType::Infantry, 4, 6),
        (UnitType::Recon, 2, 6),
        (UnitType::Recon, 2, 7),
        (UnitType::Recon, 1, 8),
        (UnitType::MdTank, 1, 9),
    ] {
        let unit = spawn(&mut world, 1, unit_type, x, y);
        world.get_mut::<HasMoved>(unit).unwrap().0 = true;
        world.get_mut::<ActionCompleted>(unit).unwrap().0 = true;
    }
    let trucks = [(4, 3), (4, 4), (3, 5)]
        .into_iter()
        .map(|(x, y)| {
            let truck = spawn(&mut world, 1, UnitType::SupplyTruck, x, y);
            load(&mut world, truck, UnitType::Artillery, 1);
            truck
        })
        .collect();
    preset_route_anchor(&mut world, (15, 12));
    (world, trucks)
}

#[test]
fn map_47_guns_across_the_water_fire_on_the_island_instead_of_queueing_for_the_bridge() {
    let (mut world, trucks) = map_47_island_siege();
    let mut drops = Vec::new();
    // 運搬の判断を、命令が出なくなるまで順に盤面へ反映する。
    while let Some((truck, command)) = decide(&mut world) {
        assert!(trucks.contains(&truck), "動けるのは輸送車だけ: {command:?}");
        match command {
            AiCommand::Drop {
                transport_target_pos,
                cargo_entity,
                cargo_drop_pos,
            } => {
                *world.get_mut::<GridPosition>(truck).unwrap() = transport_target_pos;
                world.entity_mut(cargo_entity).remove::<Transporting>();
                *world.get_mut::<GridPosition>(cargo_entity).unwrap() = cargo_drop_pos;
                world.get_mut::<HasMoved>(cargo_entity).unwrap().0 = true;
                world.get_mut::<ActionCompleted>(cargo_entity).unwrap().0 = true;
                drops.push(cargo_drop_pos);
            }
            AiCommand::Wait { target_pos } => {
                *world.get_mut::<GridPosition>(truck).unwrap() = target_pos;
            }
            _ => panic!("降ろすか進むだけのはず: {command:?}"),
        }
        world.get_mut::<HasMoved>(truck).unwrap().0 = true;
        world.get_mut::<ActionCompleted>(truck).unwrap().0 = true;
    }
    assert!(!drops.is_empty(), "対岸から島を撃てる所へ据えるはず");
    let topology = crate::resources::GridTopology::Hex;
    let enemies = world
        .query::<(&GridPosition, &crate::components::Faction)>()
        .iter(&world)
        .filter(|(_, faction)| faction.0 == PlayerId(2))
        .map(|(position, _)| *position)
        .collect::<Vec<_>>();
    for drop in &drops {
        assert!(
            enemies
                .iter()
                .any(|enemy| (3..=6)
                    .contains(&topology.distance((drop.x, drop.y), (enemy.x, enemy.y)))),
            "撃てる敵の居る所へ据えるはず: {drop:?}"
        );
    }
    // 残りの輸送車も、橋の前線が空くのを積んだまま待たない。
    for truck in trucks {
        assert_eq!(foot_plan_of(&world, truck), None);
    }
}

#[test]
fn map_47_site_area_takes_in_the_far_shore_but_not_the_rear() {
    let (mut world, trucks) = map_47_island_siege();
    let gun = world
        .query::<(Entity, &Transporting)>()
        .iter(&world)
        .find(|(_, transport)| transport.0 == trucks[0])
        .map(|(gun, _)| gun)
        .unwrap();
    let skip = HashSet::default();
    with_ferry(&mut world, PlayerId(1), &skip, false, |ferry| {
        let gun = ferry.unit(gun).unwrap();
        // 島の左上の対岸は、輸送車の道のりでは前線の帯の外だが、敵の首都への直線距離は前線に劣らない。
        assert!(!ferry.in_zone(gun, (4, 3)));
        assert!(ferry.in_site_area(gun, (4, 3)));
        // 前線の先頭（敵の首都から 8 マス）より 2 マスを超えて後ろの、自軍首都のそば（12 マス）は側面でもない。
        assert!(!ferry.in_site_area(gun, (4, 22)));
    });
}

#[test]
fn foot_plan_is_kept_when_the_front_is_the_best_site() {
    // 前衛の後ろより良い陣地がほかに無ければ、前衛の足元へ運ぶ（損害を見積もれる盤面でも変えない）。
    let (mut world, truck, _, _) = foot_plan_world();
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::Artillery, UnitType::Tank, 70);
    world.insert_resource(chart);
    let _ = decide(&mut world);
    assert_eq!(foot_plan_of(&world, truck), Some((4, 1)));
}
