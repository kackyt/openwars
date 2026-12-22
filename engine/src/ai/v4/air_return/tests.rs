use super::*;
use crate::ai::v4::maritime::test_support::{load, naval_world, property, spawn};
use crate::components::PlayerId;
use crate::components::{CargoCapacity, UnitStats};
use crate::resources::UnitType::TransportHelicopter as Heli;
use bevy_ecs::world::World;

#[test]
fn shadow_uses_aircraft_position_and_fuel_once() {
    use crate::ai::command::AiCommand;
    use crate::components::GridPosition;
    let mut w = naval_world(&["................"; 6]);
    let id = spawn(&mut w, 1, Heli, 12, 5);
    let cargo = spawn(&mut w, 1, Heli, 15, 4);
    let board = PlayerBoard::observe(&mut w, PlayerId(1));
    assert_eq!(shadow::aircraft(&board).count(), 2);
    let pos = GridPosition { x: 14, y: 5 };
    for cmd in [
        AiCommand::Wait { target_pos: pos },
        AiCommand::Attack {
            target_pos: pos,
            target_entity: cargo,
        },
        AiCommand::Drop {
            transport_target_pos: pos,
            cargo_drop_pos: GridPosition { x: 15, y: 4 },
            cargo_entity: cargo,
        },
    ] {
        let row = shadow::command_row(&w, &board, id, &cmd).unwrap();
        assert_eq!(row["after"]["fuel"], 58);
        assert_eq!(row["after"]["pos"], serde_json::json!([14, 5]));
    }
    let load = AiCommand::Load {
        target_pos: GridPosition { x: 12, y: 5 },
        transport_entity: id,
    };
    let row = shadow::command_row(&w, &board, Entity::PLACEHOLDER, &load).unwrap();
    assert_eq!(row["unit"], id.to_bits());
    assert_eq!(row["after"]["fuel"], 60);
}

#[test]
fn passenger_vacates_airport_and_followup_drop_cannot_move_again() {
    use crate::ai::command::AiCommand;
    use crate::components::{GridPosition, HasMoved};
    let mut w = naval_world(&[".A"]);
    property(&mut w, 1, 1, 0);
    let id = spawn(&mut w, 1, Heli, 0, 0);
    let passenger = spawn(&mut w, 1, UnitType::Infantry, 1, 0);
    let board = PlayerBoard::observe(&mut w, PlayerId(1));
    let pos = GridPosition { x: 0, y: 0 };
    let cmd = AiCommand::Load {
        transport_entity: id,
        target_pos: pos,
    };
    let row = shadow::command_row(&w, &board, passenger, &cmd).unwrap();
    // 搭載で輸送機も行動済み。日次2と移動1を引いて到着する。
    assert_eq!(row["next"]["Ok"]["fuel"], 57);
    w.get_mut::<crate::components::Fuel>(id).unwrap().current = 2;
    let low = PlayerBoard::observe(&mut w, PlayerId(1));
    let row = shadow::command_row(&w, &low, passenger, &cmd).unwrap();
    assert_eq!(row["next"]["Err"], "NoRouteWithinFuel");
    w.get_mut::<HasMoved>(id).unwrap().0 = true;
    let cmd = AiCommand::Drop {
        transport_target_pos: pos,
        cargo_drop_pos: GridPosition { x: 1, y: 0 },
        cargo_entity: passenger,
    };
    let row = shadow::command_row(&w, &board, id, &cmd).unwrap();
    assert_eq!(row["before"]["spent"], true);
}

#[test]
fn distant_free_airport_does_not_mask_local_blockage() {
    let mut w = naval_world(&[".A....A"]);
    property(&mut w, 1, 1, 0);
    property(&mut w, 1, 6, 0);
    let id = spawn(&mut w, 1, Heli, 0, 0);
    spawn(&mut w, 1, Heli, 1, 0);
    assert_eq!(check(&mut w, id, 1, false), Err(Failure::Occupied));
    assert_eq!(check(&mut w, id, 0, false), Err(Failure::NoRouteWithinFuel));
}

#[test]
fn enemy_occupation_and_zero_before_burn_are_not_coordination() {
    let mut w = naval_world(&[".A"]);
    property(&mut w, 1, 1, 0);
    let id = spawn(&mut w, 1, Heli, 0, 0);
    let error = |w: &mut World, fuel| {
        serde_json::to_value(check(w, id, fuel, true)).unwrap()["Err"].clone()
    };
    assert_eq!(error(&mut w, 2), "NoRouteWithinFuel");
    assert_eq!(error(&mut w, 0), "CrashAtUpdate");
    spawn(&mut w, 2, Heli, 1, 0);
    assert_eq!(error(&mut w, 10), "Unavailable");
}

fn check(world: &mut World, id: Entity, fuel: u32, spent: bool) -> ReturnEstimate {
    let board = PlayerBoard::observe(world, PlayerId(1));
    let b = ReturnBoard::new(&board, id).unwrap();
    estimate(
        &b,
        Flight {
            id,
            pos: (0, 0),
            fuel,
            spent,
        },
    )
}

#[test]
fn last_departure_and_exact_zero_arrival() {
    let mut w = naval_world(&["........A"]);
    property(&mut w, 1, 8, 0);
    let id = spawn(&mut w, 1, Heli, 0, 0);
    let safe = check(&mut w, id, 12, false).unwrap();
    assert_eq!((safe.wait, safe.turns, safe.fuel), (Some(1), 2, 2));
    let last = check(&mut w, id, 10, false).unwrap();
    assert_eq!((last.wait, last.fuel), (Some(0), 0));
    assert!(check(&mut w, id, 9, false).is_err());
    assert!(check(&mut w, id, 10, true).is_err());
    assert!(check(&mut w, id, 2, true).is_err());
}

#[test]
fn foreign_airport_prevents_burn_but_does_not_supply() {
    let mut w = naval_world(&["A.A"]);
    let id = spawn(&mut w, 1, Heli, 0, 0);
    property(&mut w, 2, 0, 0);
    assert_eq!(check(&mut w, id, 2, true), Err(Failure::NoSite));
    property(&mut w, 1, 2, 0);
    let r = check(&mut w, id, 2, true).unwrap();
    assert_eq!((r.wait, r.fuel, r.pos), (None, 0, (2, 0)));
    spawn(&mut w, 1, Heli, 2, 0);
    assert_eq!(check(&mut w, id, 2, false), Err(Failure::Occupied));
}

#[test]
fn enemy_requires_a_detour_and_zoc_stops() {
    // 3行だと外周を6マスで一気に飛べる。2行に絞りZOCを必ず通す。
    let mut w = naval_world(&["..A", "..."]);
    property(&mut w, 1, 2, 0);
    let id = spawn(&mut w, 1, Heli, 0, 0);
    spawn(&mut w, 2, Heli, 1, 0);
    assert!(check(&mut w, id, 2, false).is_err());
    let r = check(&mut w, id, 20, false).unwrap();
    assert!(r.turns > 1 && r.fuel < 16);
}

#[test]
fn carrier_requires_compatibility_and_space() {
    let mut w = naval_world(&["~~"]);
    let id = spawn(&mut w, 1, Heli, 0, 0);
    let ship = spawn(&mut w, 1, UnitType::Carrier, 1, 0);
    assert_eq!(
        check(&mut w, id, 1, false).unwrap().carrier,
        Some(ship.to_bits())
    );
    load(&mut w, ship, Heli, 1);
    load(&mut w, ship, Heli, 1);
    assert!(check(&mut w, id, 1, false).is_err());
    w.get_mut::<CargoCapacity>(ship).unwrap().max = 3;
    w.get_mut::<UnitStats>(ship)
        .unwrap()
        .loadable_unit_types
        .clear();
    assert!(check(&mut w, id, 1, false).is_err());
}
