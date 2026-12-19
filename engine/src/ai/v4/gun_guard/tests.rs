use super::*;
use crate::ai::v4::maritime::test_support::{naval_world, property, spawn};
use crate::resources::UnitType;

/// 12×5 の平地。砲台を (5,2) に置く。
fn field_world() -> (World, Entity) {
    let mut world = naval_world(&[
        "............",
        "............",
        "............",
        "............",
        "............",
    ]);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::MdTank, UnitType::Artillery, 82);
    chart.insert_damage(UnitType::Recon, UnitType::Artillery, 5);
    world.insert_resource(chart);
    let gun = spawn(&mut world, 1, UnitType::Artillery, 5, 2);
    (world, gun)
}

/// 守り役の部隊と、待機させるマス。待機以外の命令なら失敗にする。
fn decide(world: &World) -> Option<(Entity, (usize, usize))> {
    decide_gun_guard(world, PlayerId(1), &HashSet::default()).map(|(entity, command)| {
        let AiCommand::Wait { target_pos } = command else {
            panic!("待機以外の命令: {command:?}");
        };
        (entity, (target_pos.x, target_pos.y))
    })
}

fn mark_acted(world: &mut World, entity: Entity) {
    world.get_mut::<HasMoved>(entity).unwrap().0 = true;
    world.get_mut::<ActionCompleted>(entity).unwrap().0 = true;
}

#[test]
fn idle_infantry_blocks_the_tile_a_medium_tank_could_reach_next_to_the_gun() {
    let (mut world, _) = field_world();
    // 中戦車（移動 6）は (11,2) から砲台の右隣 (6,2) へだけ届く
    spawn(&mut world, 2, UnitType::MdTank, 11, 2);
    let infantry = spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    assert_eq!(decide(&world), Some((infantry, (6, 2))));
}

/// 砲台の居る (5,2) を自軍の都市にする（手番の初めに修理が効く）。
fn put_gun_on_own_city(world: &mut World) {
    world
        .resource_mut::<Map>()
        .set_terrain(5, 2, crate::resources::Terrain::City)
        .unwrap();
    property(world, 1, 5, 2);
}

#[test]
fn gun_on_own_city_reachable_only_by_light_attackers_is_left_unguarded() {
    let (mut world, _) = field_world();
    put_gun_on_own_city(&mut world);
    // 装甲車の砲台への基礎ダメージは 5。都市の上なら削られても次の手番の初めに直るので、
    // 人間も守っていなかった
    spawn(&mut world, 2, UnitType::Recon, 11, 2);
    spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    assert_eq!(decide(&world), None);
}

#[test]
fn gun_off_a_repair_site_is_guarded_even_from_light_attackers() {
    let (mut world, _) = field_world();
    // 平地の上の砲台は、装甲車に削られた HP が戻らないので塞ぐ
    spawn(&mut world, 2, UnitType::Recon, 11, 2);
    let infantry = spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    assert_eq!(decide(&world), Some((infantry, (6, 2))));
}

#[test]
fn gun_on_own_city_is_still_guarded_from_a_medium_tank() {
    let (mut world, _) = field_world();
    put_gun_on_own_city(&mut world);
    spawn(&mut world, 2, UnitType::MdTank, 11, 2);
    let infantry = spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    assert_eq!(decide(&world), Some((infantry, (6, 2))));
}

#[test]
fn unit_already_on_the_threatened_tile_stays_there() {
    let (mut world, _) = field_world();
    spawn(&mut world, 2, UnitType::MdTank, 11, 2);
    spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    let standing = spawn(&mut world, 1, UnitType::Infantry, 6, 2);
    assert_eq!(decide(&world), Some((standing, (6, 2))));
}

#[test]
fn guard_is_not_sent_to_a_tile_another_friendly_stands_on() {
    let (mut world, _) = field_world();
    world
        .resource_mut::<DamageChart>()
        .insert_damage(UnitType::Recon, UnitType::Infantry, 70);
    spawn(&mut world, 2, UnitType::MdTank, 11, 2);
    spawn(&mut world, 2, UnitType::Recon, 11, 4);
    // (6,2) に立つ HP 10 の軽歩兵は持ちこたえられないが、そのマスへほかの部隊は止まれない
    let standing = spawn(&mut world, 1, UnitType::Infantry, 6, 2);
    world.get_mut::<Health>(standing).unwrap().current = 10;
    let other = spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    assert_ne!(decide(&world), Some((other, (6, 2))));
}

#[test]
fn infantry_that_can_capture_this_turn_is_not_used_as_a_guard() {
    let (mut world, _) = field_world();
    spawn(&mut world, 2, UnitType::MdTank, 11, 2);
    spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    property(&mut world, 0, 7, 0);
    assert_eq!(decide(&world), None);
}

#[test]
fn acted_friendly_whose_zone_stops_the_tank_removes_the_threat() {
    let (mut world, _) = field_world();
    spawn(&mut world, 2, UnitType::MdTank, 11, 2);
    spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    // 行動済みの装甲車が (9,1) に居ると、中戦車は (9,2)・(10,1) で止まり、砲台の隣へ届かない
    let screen = spawn(&mut world, 1, UnitType::Recon, 9, 1);
    mark_acted(&mut world, screen);
    assert_eq!(decide(&world), None);
}

#[test]
fn guard_attacks_from_the_blocking_tile_when_an_enemy_is_next_to_it() {
    let (mut world, _) = field_world();
    spawn(&mut world, 2, UnitType::MdTank, 11, 2);
    // 塞ぐマス (6,2) の隣に敵の補給輸送車（反撃しない）がいれば、そこから攻撃しながら塞ぐ
    let foe = spawn(&mut world, 2, UnitType::SupplyTruck, 6, 3);
    let recon = spawn(&mut world, 1, UnitType::Recon, 5, 0);
    let (entity, command) = decide_gun_guard(&world, PlayerId(1), &HashSet::default()).unwrap();
    assert_eq!(entity, recon);
    let AiCommand::Attack {
        target_pos,
        target_entity,
    } = command
    else {
        panic!("攻撃でない命令: {command:?}");
    };
    assert_eq!((target_pos.x, target_pos.y), (6, 2));
    assert_eq!(target_entity, foe);
}

#[test]
fn unit_that_can_attack_elsewhere_fights_instead_of_guarding() {
    let (mut world, _) = field_world();
    world.resource_mut::<DamageChart>().insert_damage(
        UnitType::Infantry,
        UnitType::SupplyTruck,
        14,
    );
    spawn(&mut world, 2, UnitType::MdTank, 11, 2);
    // (3,0) から敵の補給輸送車（反撃しない）を撃てる。守りのマス (6,2) からは撃てないので、
    // 守りより攻撃を選ぶ。
    spawn(&mut world, 2, UnitType::SupplyTruck, 2, 0);
    spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    assert_eq!(decide(&world), None);
}

#[test]
fn guard_shoots_from_the_blocking_tile_even_when_the_exchange_looks_even() {
    let (mut world, _) = field_world();
    // 軽歩兵同士は与える損害と受ける反撃の価値が同じ（得にならない）が、守りのマスの隣の
    // 敵には撃つ。待機するより損害を与える。
    world
        .resource_mut::<DamageChart>()
        .insert_damage(UnitType::Infantry, UnitType::Infantry, 55);
    spawn(&mut world, 2, UnitType::MdTank, 11, 2);
    let foe = spawn(&mut world, 2, UnitType::Infantry, 6, 3);
    let infantry = spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    let (entity, command) = decide_gun_guard(&world, PlayerId(1), &HashSet::default()).unwrap();
    assert_eq!(entity, infantry);
    let AiCommand::Attack {
        target_pos,
        target_entity,
    } = command
    else {
        panic!("守りのマスから撃つはず: {command:?}");
    };
    assert_eq!((target_pos.x, target_pos.y), (6, 2));
    assert_eq!(target_entity, foe);
}

#[test]
fn unit_with_nothing_to_attack_still_guards_the_gun() {
    let (mut world, _) = field_world();
    spawn(&mut world, 2, UnitType::MdTank, 11, 2);
    // 敵の軽歩兵は居るが、この手番に届くマスの隣には居ない。撃てないので守りに使う。
    spawn(&mut world, 2, UnitType::Infantry, 0, 4);
    let infantry = spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    assert_eq!(decide(&world), Some((infantry, (6, 2))));
}

#[test]
fn weak_guard_is_used_when_the_only_attacker_must_spend_its_attack_on_it() {
    let (mut world, _) = field_world();
    spawn(&mut world, 2, UnitType::MdTank, 11, 2);
    // HP 10 の軽歩兵は中戦車に倒されうるが、倒すと中戦車は攻撃を使い切り、砲台は撃たれない
    let infantry = spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    world.get_mut::<Health>(infantry).unwrap().current = 10;
    assert_eq!(decide(&world), Some((infantry, (6, 2))));
}

#[test]
fn weak_guard_is_not_used_when_another_enemy_can_finish_it_first() {
    let (mut world, _) = field_world();
    world
        .resource_mut::<DamageChart>()
        .insert_damage(UnitType::Recon, UnitType::Infantry, 70);
    spawn(&mut world, 2, UnitType::MdTank, 11, 2);
    // 装甲車が HP 10 の軽歩兵を先に倒すと、空いたマスへ中戦車が入って砲台を撃てる
    spawn(&mut world, 2, UnitType::Recon, 11, 4);
    let infantry = spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    world.get_mut::<Health>(infantry).unwrap().current = 10;
    assert_ne!(decide(&world), Some((infantry, (6, 2))));
}

#[test]
fn weak_acted_friendly_does_not_count_as_a_wall() {
    let (mut world, _) = field_world();
    spawn(&mut world, 2, UnitType::MdTank, 11, 2);
    let infantry = spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    // 行動済みの装甲車 (9,1) の ZOC は中戦車を止めるが、HP 10 では中戦車に倒されて道が開く
    let screen = spawn(&mut world, 1, UnitType::Recon, 9, 1);
    mark_acted(&mut world, screen);
    world.get_mut::<Health>(screen).unwrap().current = 10;
    assert_eq!(decide(&world), Some((infantry, (6, 2))));
}

#[test]
fn distant_enemies_beyond_reach_plus_one_yield_no_guard() {
    let mut world = naval_world(&[".........................", "........................."]);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::MdTank, UnitType::Artillery, 82);
    world.insert_resource(chart);
    // 砲台 (5,0) に対して中戦車 (14,0) は距離 9 > max_movement(5) + 1 なので脅威にならない。
    spawn(&mut world, 1, UnitType::Artillery, 5, 0);
    spawn(&mut world, 2, UnitType::MdTank, 14, 0);
    spawn(&mut world, 1, UnitType::Infantry, 5, 1);
    assert_eq!(decide(&world), None);
}

#[test]
fn scoped_walls_and_distant_candidates_preserve_guard_selection() {
    let mut world = naval_world(&[
        ".........................",
        ".........................",
        ".........................",
        ".........................",
        ".........................",
    ]);
    let mut chart = DamageChart::new();
    chart.insert_damage(UnitType::MdTank, UnitType::Artillery, 82);
    chart.insert_damage(UnitType::MdTank, UnitType::Recon, 90);
    world.insert_resource(chart);
    // 砲台 (5,2) の隣の空きマス (6,2) を狙う中戦車 (11,2)。
    spawn(&mut world, 1, UnitType::Artillery, 5, 2);
    spawn(&mut world, 2, UnitType::MdTank, 11, 2);
    // 砲台からも敵からも遠く離れた行動済み味方（壁判定のスコープ外）と、届かない候補歩兵。
    let far_acted = spawn(&mut world, 1, UnitType::Infantry, 24, 4);
    mark_acted(&mut world, far_acted);
    spawn(&mut world, 1, UnitType::Infantry, 22, 4);
    // 脅威マス (6,2) の隣を通れる弱った行動済み装甲車は壁に数えず、届く歩兵が (6,2) を塞ぐ。
    let weak_screen = spawn(&mut world, 1, UnitType::Recon, 9, 1);
    mark_acted(&mut world, weak_screen);
    world.get_mut::<Health>(weak_screen).unwrap().current = 10;
    let guard = spawn(&mut world, 1, UnitType::Infantry, 5, 0);
    assert_eq!(decide(&world), Some((guard, (6, 2))));
}
