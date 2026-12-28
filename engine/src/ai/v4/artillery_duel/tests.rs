//! 撃ち合いの盤面（map_29）の判断を、実マップで検証する（#135）。
//!
//! map_29 は縦の海で東西に分かれ、港も空港も無い。先攻の首都は (2,3)、後攻の首都は (7,10)。
use super::*;
use crate::ai::v4::maritime::foot_pass_roles::Purchase;
use crate::ai::v4::maritime::test_support::spawn;
use crate::components::{Ammo, EntityId, Fuel, Health};
use crate::resources::{GridTopology, Players, UnitType};

pub(super) const P1: PlayerId = PlayerId(1);
const P2: PlayerId = PlayerId(2);
/// 先攻の生産拠点のうち、最も前線に近い都市。砲台はここから敵の生産拠点4か所を撃てる。
const FRONT_CITY: Cell = (3, 6);
const ENEMY_CAPITAL: Cell = (7, 10);

fn world_of(name: &str) -> World {
    let master = MasterDataRegistry::load().unwrap();
    crate::setup::initialize_world_from_master_data_with_topology(&master, name, GridTopology::Hex)
        .unwrap()
        .0
}

/// 両軍が自分の陸地の拠点をすべて占領し終えた map_29。
pub(super) fn divided_world() -> World {
    let mut world = world_of("map_29");
    for player in [P1, P2] {
        let land = Duel::observe(&mut world, player).unwrap().field.own_land;
        for (position, mut property) in world
            .query::<(&GridPosition, &mut Property)>()
            .iter_mut(&mut world)
        {
            if land.contains(&(position.x, position.y)) {
                property.owner_id = Some(player);
            }
        }
    }
    world
}

fn set_funds(world: &mut World, funds: u32) {
    for player in &mut world.resource_mut::<Players>().0 {
        player.funds = funds;
    }
}

fn buy(world: &mut World) -> Option<(Cell, UnitType)> {
    match next_purchase(world, P1, &HashSet::default()).expect("撃ち合いの盤面") {
        Purchase::Buy(command) => Some(((command.target_x, command.target_y), command.unit_type)),
        Purchase::Finished => None,
    }
}

fn act(world: &mut World) -> Option<(Entity, AiCommand)> {
    match decide_action(world, P1, &HashSet::default()) {
        DuelDecision::Act(entity, command) => Some((entity, command)),
        DuelDecision::Hold(_) => None,
    }
}

fn target_of(action: Option<(Entity, AiCommand)>) -> Entity {
    match action {
        Some((_, AiCommand::Attack { target_entity, .. })) => target_entity,
        other => panic!("撃つはず: {other:?}"),
    }
}

/// 汎用の生産は「本拠から出られない地上部隊」として砲台を取り消し、資金を余らせて全滅していた。
#[test]
fn artillery_is_bought_at_the_production_site_that_reaches_the_enemy_most() {
    let mut world = divided_world();
    set_funds(&mut world, 20_000);
    assert_eq!(buy(&mut world), Some((FRONT_CITY, UnitType::Artillery)));
}

#[test]
fn funds_are_saved_until_the_artillery_is_affordable() {
    let mut world = divided_world();
    set_funds(&mut world, 19_999);
    assert_eq!(buy(&mut world), None);
}

/// 開幕は占領役を買うが、砲台を買える資金があれば、占領の途中でも砲台を先に買う。
#[test]
fn capturers_are_bought_only_while_the_artillery_is_out_of_reach() {
    let mut world = world_of("map_29");
    set_funds(&mut world, 5_000);
    assert_eq!(buy(&mut world).unwrap().1, UnitType::Infantry);
    set_funds(&mut world, 20_000);
    assert_eq!(buy(&mut world).unwrap().1, UnitType::Artillery);
}

#[test]
fn enemy_artillery_is_shot_before_infantry() {
    let mut world = divided_world();
    spawn(
        &mut world,
        1,
        UnitType::Artillery,
        FRONT_CITY.0,
        FRONT_CITY.1,
    );
    spawn(&mut world, 2, UnitType::Infantry, 7, 6);
    let artillery = spawn(&mut world, 2, UnitType::Artillery, 7, 7);
    assert_eq!(target_of(act(&mut world)), artillery);
}

/// 敵が1体も残らなければ勝つので、全滅させられる手番は、価値の小さい瀕死の敵も残さない。
#[test]
fn every_remaining_enemy_is_shot_when_the_guns_can_finish_them() {
    let mut world = divided_world();
    // (2,3) の砲台は (7,4) にだけ、(3,6) の砲台は両方に届く。
    spawn(&mut world, 1, UnitType::Artillery, 2, 3);
    spawn(
        &mut world,
        1,
        UnitType::Artillery,
        FRONT_CITY.0,
        FRONT_CITY.1,
    );
    let near = spawn(&mut world, 2, UnitType::Infantry, 7, 4);
    let far = spawn(&mut world, 2, UnitType::Infantry, 7, 7);
    for (unit, hp) in [(near, 80), (far, 10)] {
        world.get_mut::<Health>(unit).unwrap().current = hp;
    }
    let mut acted = HashSet::default();
    let mut shot = Vec::new();
    while let DuelDecision::Act(gun, command) = decide_action(&mut world, P1, &acted) {
        acted.insert(gun);
        let target = target_of(Some((gun, command)));
        world.despawn(target);
        shot.push(target);
    }
    shot.sort_by_key(|target| target.id_bits());
    assert_eq!(shot, vec![near, far]);
}

/// 砲台の燃料は1。撃てる敵が居ない後方からは、補給を受けられる都市をたどって前へ出る。
#[test]
fn artillery_without_targets_walks_along_the_supplying_properties() {
    let mut world = divided_world();
    let gun = spawn(&mut world, 1, UnitType::Artillery, 2, 2);
    let Some((mover, AiCommand::Wait { target_pos })) = act(&mut world) else {
        panic!("前へ動くはず");
    };
    assert_eq!(mover, gun);
    let duel = Duel::observe(&mut world, P1).unwrap();
    let cell = (target_pos.x, target_pos.y);
    assert!(duel.supplies(cell), "補給を受けられるセルへ: {cell:?}");
    assert!(duel.distance(cell, ENEMY_CAPITAL) < duel.distance((2, 2), ENEMY_CAPITAL));
}

/// 動けず弾も無い砲台は、通常の判断にも渡さずその場に残す。
#[test]
fn artillery_that_cannot_act_is_held_back_from_the_ordinary_tactics() {
    let mut world = divided_world();
    let gun = spawn(&mut world, 1, UnitType::Artillery, 4, 6);
    world.get_mut::<Fuel>(gun).unwrap().current = 0;
    world.get_mut::<Ammo>(gun).unwrap().ammo1 = 0;
    let DuelDecision::Hold(held) = decide_action(&mut world, P1, &HashSet::default()) else {
        panic!("動けないはず");
    };
    assert!(held.contains(&gun));
}

#[test]
fn boards_that_units_can_cross_are_left_to_the_ordinary_decisions() {
    for name in ["map_1", "map_5", "map_20", "map_33", "map_37"] {
        let mut world = world_of(name);
        assert!(
            matches!(
                decide_action(&mut world, P1, &HashSet::default()),
                DuelDecision::Hold(held) if held.is_empty()
            ),
            "{name}"
        );
        assert!(next_purchase(&mut world, P1, &HashSet::default()).is_none());
    }
}

/// 最前線の都市が塞がっていれば、次に前線へ近い拠点で作る。補給輸送車は砲台のそばで作る。
#[test]
fn later_purchases_stay_close_to_the_front() {
    let mut world = divided_world();
    spawn(
        &mut world,
        1,
        UnitType::Artillery,
        FRONT_CITY.0,
        FRONT_CITY.1,
    );
    let wounded = spawn(&mut world, 2, UnitType::Artillery, 7, 6);
    world.get_mut::<Health>(wounded).unwrap().current = 25;
    for (x, y) in [(6, 3), (6, 4), (7, 4), (7, 5)] {
        spawn(&mut world, 2, UnitType::Infantry, x, y);
    }
    set_funds(&mut world, 20_000);
    // (2,5) と (3,4) は敵の生産拠点を1か所ずつ撃てる。後方の首都 (2,3) と工場 (2,2) は撃てない。
    let (site, unit_type) = buy(&mut world).unwrap();
    assert_eq!(unit_type, UnitType::Artillery);
    assert!([(2, 5), (3, 4)].contains(&site), "前線寄りの拠点: {site:?}");
    spawn(&mut world, 1, UnitType::Artillery, site.0, site.1);
    let (truck_site, unit_type) = buy(&mut world).unwrap();
    assert_eq!(unit_type, UnitType::SupplyTruck);
    assert!(
        [(2, 5), (3, 4)].contains(&truck_site),
        "砲台のそば: {truck_site:?}"
    );
}

/// 敵の砲台と撃ち合っている間は、修理と地形の防御を受けられる都市を離れない。
#[test]
fn artillery_under_fire_keeps_shooting_from_the_city() {
    let mut world = divided_world();
    spawn(
        &mut world,
        1,
        UnitType::Artillery,
        FRONT_CITY.0,
        FRONT_CITY.1,
    );
    spawn(&mut world, 1, UnitType::SupplyTruck, 3, 5);
    let enemies = [(7, 7), (7, 6)].map(|(x, y)| spawn(&mut world, 2, UnitType::Artillery, x, y));
    assert!(enemies.contains(&target_of(act(&mut world))));
}

/// 拠点の外で弾が切れた砲台は、撃つ前に補給輸送車から弾を受け取る。
#[test]
fn a_supply_truck_refills_the_artillery_outside_the_properties() {
    let mut world = divided_world();
    let gun = spawn(&mut world, 1, UnitType::Artillery, 4, 6);
    world.get_mut::<Fuel>(gun).unwrap().current = 0;
    world.get_mut::<Ammo>(gun).unwrap().ammo1 = 0;
    spawn(&mut world, 2, UnitType::Infantry, 7, 7);
    let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 2, 5);
    let Some((
        actor,
        AiCommand::Supply {
            target_entity,
            target_pos,
        },
    )) = act(&mut world)
    else {
        panic!("補給するはず");
    };
    assert_eq!((actor, target_entity), (truck, gun));
    let duel = Duel::observe(&mut world, P1).unwrap();
    assert_eq!(duel.distance((target_pos.x, target_pos.y), (4, 6)), 1);
    assert!(
        !duel
            .production_sites(true)
            .contains(&(target_pos.x, target_pos.y))
    );
}

/// 占領を終えた歩兵は、砲台の射撃位置と生産拠点を空ける。
#[test]
fn idle_infantry_clears_the_firing_posts_and_production_sites() {
    let mut world = divided_world();
    let infantry = spawn(
        &mut world,
        1,
        UnitType::Infantry,
        FRONT_CITY.0,
        FRONT_CITY.1,
    );
    let Some((actor, AiCommand::Wait { target_pos })) = act(&mut world) else {
        panic!("退くはず");
    };
    assert_eq!(actor, infantry);
    let duel = Duel::observe(&mut world, P1).unwrap();
    assert!(
        !duel
            .production_sites(true)
            .contains(&(target_pos.x, target_pos.y))
    );
    assert_ne!((target_pos.x, target_pos.y), (4, 6));
}

/// 占領する拠点が残っている間は、歩兵を通常の判断（占領の割当）に任せる。
#[test]
fn infantry_with_properties_to_capture_is_left_to_the_ordinary_tactics() {
    let mut world = world_of("map_29");
    let infantry = spawn(&mut world, 1, UnitType::Infantry, 2, 3);
    let DuelDecision::Hold(held) = decide_action(&mut world, P1, &HashSet::default()) else {
        panic!("撃つ部隊は居ない");
    };
    assert!(!held.contains(&infantry));
}

/// 生産拠点を狙う砲台が足りていれば、余った砲台は奥に隠れた敵を撃てる所へ向かう。
#[test]
fn spare_artillery_goes_after_enemies_hiding_out_of_range() {
    let mut world = divided_world();
    // 後攻の砲台が西の山に隠れた歩兵を狙う。東岸の都市からは (0,4) に届かない。
    let hidden = (0, 4);
    spawn(&mut world, 1, UnitType::Infantry, hidden.0, hidden.1);
    for cell in [(6, 3), (7, 4), (7, 5), (7, 6), (7, 7), (6, 5)] {
        spawn(&mut world, 2, UnitType::Artillery, cell.0, cell.1);
    }
    spawn(&mut world, 2, UnitType::SupplyTruck, 7, 3);
    let duel = Duel::observe(&mut world, P2).unwrap();
    let guns = duel.guns(&HashSet::default());
    assert!(guns.iter().all(|gun| duel.distance(gun.cell, hidden) > 6));
    let mut acted = HashSet::default();
    let mut posts = Vec::new();
    while let DuelDecision::Act(unit, command) = decide_action(&mut world, P2, &acted) {
        acted.insert(unit);
        if let AiCommand::Wait { target_pos } = command {
            *world.get_mut::<GridPosition>(unit).unwrap() = target_pos;
            posts.push((target_pos.x, target_pos.y));
        }
    }
    let duel = Duel::observe(&mut world, P2).unwrap();
    assert!(
        posts.iter().any(|post| duel.distance(*post, hidden) <= 6),
        "撃てる所へ動くはず: {posts:?}"
    );
}

/// 行動済みの砲台は追い撃ちできない。残った敵をその砲台に任せて動かず、未行動の砲台が撃つ。
#[test]
fn artillery_does_not_leave_the_target_to_guns_that_have_already_acted() {
    let mut world = divided_world();
    let fired = spawn(
        &mut world,
        1,
        UnitType::Artillery,
        FRONT_CITY.0,
        FRONT_CITY.1,
    );
    let waiting = spawn(&mut world, 1, UnitType::Artillery, 2, 5);
    let wounded = spawn(&mut world, 2, UnitType::Artillery, 7, 6);
    world.get_mut::<Health>(wounded).unwrap().current = 40;
    // 射程外にも敵が残っているので、この手番に全滅はさせられない。
    spawn(&mut world, 2, UnitType::Infantry, 9, 10);
    let acted = HashSet::from_iter([fired]);
    let DuelDecision::Act(shooter, command) = decide_action(&mut world, P1, &acted) else {
        panic!("撃つはず");
    };
    assert_eq!(shooter, waiting);
    assert_eq!(target_of(Some((shooter, command))), wounded);
}
