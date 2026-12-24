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

/// map_37 で `start` に居る空の装甲車が、橋の向こう (10,12) への攻撃任務で選ぶ移動先。
fn empty_carrier_on_map_37(start: GridPosition, spearheads_foot_pass: bool) -> GridPosition {
    let data = crate::resources::master_data::MasterDataRegistry::load().unwrap();
    let (mut world, _) = crate::setup::initialize_world_from_master_data_with_topology(
        &data,
        "map_37",
        crate::resources::GridTopology::Hex,
    )
    .unwrap();
    let initial = world
        .query_filtered::<Entity, With<crate::components::UnitStats>>()
        .iter(&world)
        .collect::<Vec<_>>();
    for unit in initial {
        world.despawn(unit);
    }
    world.init_resource::<SquadManager>();
    let mut ai = crate::ai::PlayerAiSettings::default();
    ai.set_version(PlayerId(1), crate::ai::AiVersion::V4);
    world.insert_resource(ai);
    world.init_resource::<crate::ai::operation_assignment::UnitOperationRegistry>();
    let carrier = spawn(&mut world, PlayerId(1), UnitType::Recon, start);
    // 輸送役を兼ねる（歩兵を運べる）が、今は積荷が無い。
    world
        .entity_mut(carrier)
        .insert(crate::components::CargoCapacity {
            max: 1,
            loaded: Vec::new(),
        });
    assign(&mut world, carrier, MissionType::Attack, pos(10, 12));
    let (_, occupancy) =
        movable_units_and_occupancy(&mut world, PlayerId(1), &HashSet::default(), None);
    let squads = SquadRoles::from_manager(world.resource::<SquadManager>().clone());
    let board = TacticalBoard::observe(&mut world, PlayerId(1), occupancy, squads);
    let mut unit = UnitTactics::observe(&world, &board, carrier, None).unwrap();
    unit.accepts_exposure = true;
    unit.spearheads_foot_pass = spearheads_foot_pass;
    let best = with_turn_distances(&mut world, &board, |world, distances| {
        best_action_for_unit(world, &board, &unit, None, true, distances, None)
    });
    match best.command() {
        Some(AiCommand::Wait { target_pos }) => *target_pos,
        other => panic!("{other:?}"),
    }
}

#[test]
fn map_37_empty_carrier_crosses_the_bridge_when_it_spearheads_the_foot_pass() {
    // 橋の西の入口の山。積荷を取りに工場へ戻る加点があると留まり、無ければ出口まで渡る。
    for start in [pos(5, 11), pos(6, 10)] {
        assert_eq!(empty_carrier_on_map_37(start, false), pos(5, 11));
        assert_eq!(empty_carrier_on_map_37(start, true), pos(8, 11));
    }
}
