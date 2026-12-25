//! V4の通常戦術で、地上部隊が味方航空機の給油する空港の上に止まらないことを検証する。
use super::probe_tests::{assign, pos, spawn, world};
use super::*;
use crate::ai::code_path::{CodePath, enter};
use crate::components::{Fuel, Property, UnitStats};
use crate::resources::master_data::{MasterDataRegistry, UnitName};
use crate::resources::{Map, Terrain, UnitType};

/// 装甲車(4,2)が、東端の目標(22,2)へ進む。1手番で最も目標へ近づけるマスに、首都から遠い
/// 自軍空港がある。戻り値は（盤面, 装甲車, 空港）。
fn advancing_recon() -> (World, Entity, GridPosition) {
    let mut world = world(false);
    let recon = spawn(&mut world, PlayerId(1), UnitType::Recon, pos(4, 2));
    let reach = world.get::<UnitStats>(recon).unwrap().max_movement as usize;
    let airport = pos(4 + reach, 2);
    airport_at(&mut world, airport);
    assign(&mut world, recon, MissionType::Attack, pos(22, 2));
    spawn(&mut world, PlayerId(2), UnitType::Tank, pos(24, 2));
    (world, recon, airport)
}

fn airport_at(world: &mut World, at: GridPosition) {
    let mut map = world.remove_resource::<Map>().unwrap();
    map.set_terrain(at.x, at.y, Terrain::Airport).unwrap();
    world.insert_resource(map);
    world.spawn((at, Property::new(Terrain::Airport, Some(PlayerId(1)), 200)));
}

/// 燃料が `fuel` の味方の軽戦闘機。行動は判断させない。
fn fighter(world: &mut World, at: GridPosition, fuel: u32) -> Entity {
    let fighter = spawn(world, PlayerId(1), UnitType::Fighter, at);
    world.get_mut::<Fuel>(fighter).unwrap().current = fuel;
    fighter
}

/// `skip` 以外の部隊の次の1手が、待機ならそのマス。
fn wait_cell(world: &mut World, skip: &[Entity]) -> Option<GridPosition> {
    let _path = enter(CodePath::MainCompatible);
    match decide_action(world, PlayerId(1), &skip.iter().copied().collect()) {
        Some((_, AiCommand::Wait { target_pos })) => Some(target_pos),
        other => panic!("待機のはず: {other:?}"),
    }
}

#[test]
fn ground_unit_does_not_stop_on_an_airport_a_friendly_aircraft_needs() {
    let (mut world, recon, airport) = advancing_recon();
    let fighter = fighter(&mut world, pos(airport.x, 0), 20);
    let cell = wait_cell(&mut world, &[fighter]).unwrap();
    assert_ne!(cell, airport, "給油に来る味方の空港には止まらない");
    // 進軍は続ける。
    assert!(cell.x + 2 >= airport.x, "目標へ進む: {cell:?}");

    // すでに空港の上に居るなら、どく。
    world.entity_mut(recon).insert(airport);
    assert_ne!(wait_cell(&mut world, &[fighter]), Some(airport));
}

#[test]
fn ground_unit_may_stop_on_an_airport_nobody_needs() {
    // 味方の航空機が居ない。
    let (mut world, _, airport) = advancing_recon();
    assert_eq!(wait_cell(&mut world, &[]), Some(airport));
    // 満タンの機体は給油に来ない。
    let max = world
        .resource::<MasterDataRegistry>()
        .create_unit_stats(&UnitName(UnitType::Fighter.as_str().to_string()))
        .unwrap()
        .max_fuel;
    let full = fighter(&mut world, pos(airport.x, 0), max);
    assert_eq!(wait_cell(&mut world, &[full]), Some(airport));
    // 燃料が届かない機体も来られない。
    let (mut world, _, airport) = advancing_recon();
    let far = fighter(&mut world, pos(0, 0), 3);
    assert_eq!(wait_cell(&mut world, &[far]), Some(airport));
}

#[test]
fn ground_unit_guards_an_airport_an_enemy_capturer_can_enter() {
    use crate::ai::tactics::scoring::blocks_own_air_refuel;
    let (mut world, _, airport) = advancing_recon();
    fighter(&mut world, pos(airport.x, 0), 20);
    let blocks = |world: &mut World| {
        let (_, occupancy) =
            movable_units_and_occupancy(world, PlayerId(1), &HashSet::default(), None);
        let board = TacticalBoard::observe(
            world,
            PlayerId(1),
            occupancy,
            SquadRoles::from_manager(SquadManager::default()),
        );
        blocks_own_air_refuel(&board, airport)
    };
    assert!(blocks(&mut world));
    // 敵の歩兵が次の手番に踏み込める。空けると占領されるので、守りとして残ってよい。
    let infantry = spawn(
        &mut world,
        PlayerId(2),
        UnitType::Infantry,
        pos(airport.x + 3, 2),
    );
    assert!(!blocks(&mut world));
    // 届かない距離なら、空けておく。
    world.entity_mut(infantry).insert(pos(airport.x + 4, 2));
    assert!(blocks(&mut world));
}

/// map_18（首都同士が海で隔てられ、港が無い）の本拠の近くに、HP30 の軽戦闘機を置いた盤面。
/// 本拠の空港は (6,2)(6,3)、生産圏の外の中央の空港は (8,9)。
fn damaged_fighter_near_home(funds: u32, owns_front_airport: bool) -> (World, Entity) {
    use crate::ai::v4::maritime::test_support::{empty_map, set_funds, take_property};
    let mut world = empty_map("map_18");
    let mut ai = crate::ai::PlayerAiSettings::new();
    ai.set_version(PlayerId(1), crate::ai::AiVersion::V4);
    world.insert_resource(ai);
    world.insert_resource(SquadManager::default());
    world.insert_resource(crate::ai::operation_assignment::UnitOperationRegistry::default());
    set_funds(&mut world, PlayerId(1), funds);
    if owns_front_airport {
        take_property(&mut world, 1, (8, 9));
    }
    let fighter = spawn(&mut world, PlayerId(1), UnitType::Fighter, pos(7, 6));
    world
        .get_mut::<crate::components::Health>(fighter)
        .unwrap()
        .current = 30;
    (world, fighter)
}

const HOME_AIRPORTS: [GridPosition; 2] = [GridPosition { x: 6, y: 2 }, GridPosition { x: 6, y: 3 }];

#[test]
fn damaged_aircraft_repairs_at_home_while_funds_are_the_limit() {
    let (mut world, _) = damaged_fighter_near_home(10_000, false);
    let cell = wait_cell(&mut world, &[]).unwrap();
    assert!(
        HOME_AIRPORTS.contains(&cell),
        "本拠の空港で修理する: {cell:?}"
    );
}

#[test]
fn damaged_aircraft_leaves_scarce_airport_slots_to_production() {
    // 生産に使えない中央の空港があれば、そこで修理する。
    let (mut world, _) = damaged_fighter_near_home(60_000, true);
    assert_eq!(wait_cell(&mut world, &[]), Some(pos(8, 9)));
    // 無くても、生産の枠は塞がない。すでに本拠の空港に居るなら、どく。
    let (mut world, fighter) = damaged_fighter_near_home(60_000, false);
    assert!(!HOME_AIRPORTS.contains(&wait_cell(&mut world, &[]).unwrap()));
    world.entity_mut(fighter).insert(HOME_AIRPORTS[0]);
    assert!(!HOME_AIRPORTS.contains(&wait_cell(&mut world, &[]).unwrap()));
}
