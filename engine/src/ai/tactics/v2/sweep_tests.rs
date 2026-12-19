//! 掃討の局面（全軍で敵の3倍以上）で、攻めの任務の部隊が敵の砲の射程の手前で止まらないことを検証する。
use super::probe_tests::{assign, pos, spawn, world};
use super::*;
use crate::resources::UnitType;

const GUN_X: usize = 14;

/// P1 の中戦車 (5,2) が攻めの任務で (20,2) へ向かう。P2 の砲台 (GUN_X,2) の射程は 3〜6 マス。
fn tank_facing_a_gun() -> (World, Entity) {
    let mut world = world(false);
    let tank = spawn(&mut world, PlayerId(1), UnitType::MdTank, pos(5, 2));
    assign(&mut world, tank, MissionType::Attack, pos(20, 2));
    spawn(&mut world, PlayerId(2), UnitType::Artillery, pos(GUN_X, 2));
    world
        .resource_mut::<crate::resources::DamageChart>()
        .insert_damage(UnitType::Artillery, UnitType::MdTank, 87);
    (world, tank)
}

fn destination(world: &mut World, tank: Entity, accepts_exposure: bool) -> GridPosition {
    let (_, occupancy) = movable_units_and_occupancy(world, PlayerId(1), &HashSet::default(), None);
    let squads = SquadRoles::from_manager(world.resource::<SquadManager>().clone());
    let board = TacticalBoard::observe(world, PlayerId(1), occupancy, squads);
    let mut unit = UnitTactics::observe(world, &board, tank, None).unwrap();
    unit.accepts_exposure = accepts_exposure;
    let best = with_turn_distances(world, &board, |world, distances| {
        best_action_for_unit(world, &board, &unit, None, true, distances, None)
    });
    match best.command() {
        Some(AiCommand::Wait { target_pos }) => *target_pos,
        other => panic!("{other:?}"),
    }
}

#[test]
fn attacking_tank_advances_into_gun_range_only_when_exposure_is_accepted() {
    let (mut world, tank) = tank_facing_a_gun();
    let gun = pos(GUN_X, 2);
    let in_range = |at: GridPosition| at.x.abs_diff(gun.x) + at.y.abs_diff(gun.y) <= 6;
    let cautious = destination(&mut world, tank, false);
    let sweeping = destination(&mut world, tank, true);
    assert!(!in_range(cautious), "{cautious:?}");
    assert!(in_range(sweeping), "{cautious:?} {sweeping:?}");
}

#[test]
fn sweeping_starts_at_three_times_the_enemy_value() {
    let (mut world, _) = tank_facing_a_gun();
    // 中戦車 18000 対 砲台 20000: 掃討ではない。
    assert!(!crate::ai::v4::capital_route::force_demand::sweeping(
        &world,
        PlayerId(1)
    ));
    // 中戦車を4体（72000）にすると、砲台の3倍（60000）以上。
    for x in 0..3 {
        spawn(&mut world, PlayerId(1), UnitType::MdTank, pos(x, 0));
    }
    assert!(crate::ai::v4::capital_route::force_demand::sweeping(
        &world,
        PlayerId(1)
    ));
}
