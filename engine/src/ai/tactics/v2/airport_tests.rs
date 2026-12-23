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
