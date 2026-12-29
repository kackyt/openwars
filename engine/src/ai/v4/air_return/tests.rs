use super::*;
use crate::ai::v4::maritime::test_support::{naval_world, property, spawn};
use crate::components::EntityId;
use crate::components::PlayerId;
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
    assert_eq!(row["unit"], id.id_bits());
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
fn carrier_is_not_a_landing_site() {
    let mut w = naval_world(&["~~"]);
    let id = spawn(&mut w, 1, Heli, 0, 0);
    spawn(&mut w, 1, UnitType::Carrier, 1, 0);
    assert_eq!(check(&mut w, id, 1, false), Err(Failure::NoSite));
}

/// 幅10の地図の右端に自軍空港を置き、V4の輸送ヘリを指定位置・燃料で置く。
fn wait_world(x: usize, fuel: u32) -> (World, Entity) {
    use crate::ai::{AiVersion, PlayerAiSettings};
    let mut w = naval_world(&["..........A"; 1]);
    property(&mut w, 1, 10, 0);
    let mut settings = PlayerAiSettings::new();
    settings.set_version(PlayerId(1), AiVersion::V4);
    w.insert_resource(settings);
    let id = spawn(&mut w, 1, Heli, x, 0);
    w.get_mut::<crate::components::Fuel>(id).unwrap().current = fuel;
    (w, id)
}

fn wait_at(x: usize) -> crate::ai::command::AiCommand {
    crate::ai::command::AiCommand::Wait {
        target_pos: crate::components::GridPosition { x, y: 0 },
    }
}

fn landing(w: &mut World, id: Entity, command: &crate::ai::command::AiCommand) -> Option<Cell> {
    execution::landing_for_wait(w, id, command).map(|p| (p.x, p.y))
}

#[test]
fn wait_that_loses_return_becomes_landing() {
    // 空港まで5マス、燃料6。待機すると日次2を引かれて4となり届かない。
    let (mut w, id) = wait_world(5, 6);
    assert_eq!(landing(&mut w, id, &wait_at(5)), Some((10, 0)));
    // 遠ざかる移動を伴う待機も同じ。
    assert_eq!(landing(&mut w, id, &wait_at(4)), Some((10, 0)));
    // 手前まで近づくだけでは、日次消費の分だけ足りなくなる。
    assert_eq!(landing(&mut w, id, &wait_at(9)), Some((10, 0)));
    // 元の命令がすでに着陸なら変えない。
    assert_eq!(landing(&mut w, id, &wait_at(10)), None);
    // 発行口でも着陸の待機に替わる。
    let issued = execution::land_instead_of_waiting(&mut w, id, wait_at(5));
    assert_eq!(format!("{issued:?}"), format!("{:?}", wait_at(10)));
}

#[test]
fn wait_is_kept_when_return_is_safe_far_or_already_spent() {
    use crate::components::HasMoved;
    // 余裕があり、待っても帰れる。
    let (mut w, id) = wait_world(5, 20);
    assert_eq!(landing(&mut w, id, &wait_at(5)), None);
    // 帰投に2手番かかる（移動力7に対し10マス）。
    let (mut w, id) = wait_world(0, 12);
    assert_eq!(landing(&mut w, id, &wait_at(0)), None);
    // すでに帰れない。
    let (mut w, id) = wait_world(5, 4);
    assert_eq!(landing(&mut w, id, &wait_at(5)), None);
    // 移動済み。
    let (mut w, id) = wait_world(5, 6);
    w.get_mut::<HasMoved>(id).unwrap().0 = true;
    assert_eq!(landing(&mut w, id, &wait_at(5)), None);
}

#[test]
fn only_v4_wait_is_replaced() {
    use crate::ai::command::AiCommand;
    use crate::ai::{AiVersion, PlayerAiSettings};
    use crate::components::GridPosition;
    let (mut w, id) = wait_world(5, 6);
    let enemy = spawn(&mut w, 2, UnitType::Infantry, 4, 0);
    let pos = GridPosition { x: 5, y: 0 };
    let attack = AiCommand::Attack {
        target_pos: pos,
        target_entity: enemy,
    };
    let drop = AiCommand::Drop {
        transport_target_pos: pos,
        cargo_drop_pos: GridPosition { x: 6, y: 0 },
        cargo_entity: enemy,
    };
    assert_eq!(landing(&mut w, id, &attack), None);
    assert_eq!(landing(&mut w, id, &drop), None);
    assert!(landing(&mut w, id, &wait_at(5)).is_some());
    w.resource_mut::<PlayerAiSettings>()
        .set_version(PlayerId(1), AiVersion::V200);
    assert_eq!(landing(&mut w, id, &wait_at(5)), None);
}

#[test]
fn one_airport_accepts_only_one_landing() {
    // 1機目が着陸した後は空港が塞がるので、2機目を同じ空港へ向かわせない。
    let (mut w, first) = wait_world(5, 6);
    let second = spawn(&mut w, 1, Heli, 6, 0);
    w.get_mut::<crate::components::Fuel>(second)
        .unwrap()
        .current = 5;
    assert_eq!(landing(&mut w, second, &wait_at(6)), Some((10, 0)));
    let mut pos = w.get_mut::<crate::components::GridPosition>(first).unwrap();
    pos.x = 10;
    assert_eq!(landing(&mut w, second, &wait_at(6)), None);
}

#[test]
fn replaced_landing_is_recorded_with_its_own_layer() {
    use crate::ai::comparison::{Comparison, Subject};
    use crate::ai::decision_record::{
        DecisionLayer, capture, note_comparison, note_layer, note_tactics,
    };
    use crate::ai::runtime::turn::{issue_transport_command, issue_unit_command_from};
    use crate::ai::tactics::scoring::ActionPriority;
    use crate::ai::v4::ground_refuel::execution::CommandSource;

    // 通常の戦術が Wait を選んだ記録を付けてから発行する
    let issue = |fuel: u32, transport: bool| {
        let (mut w, id) = wait_world(5, fuel);
        capture(|| {
            note_tactics(id, ActionPriority::RouteAdvance, 10);
            note_comparison(id, || {
                Comparison::ruled(Subject::Unit(id, wait_at(5)), "規則")
            });
            note_layer(id, DecisionLayer::CapturePlan);
            if transport {
                issue_transport_command(&mut w, id, wait_at(5));
            } else {
                issue_unit_command_from(&mut w, id, wait_at(5), CommandSource::Normal);
            }
        })
        .1
    };
    for transport in [false, true] {
        // 待つと帰れなくなる燃料では着陸へ替わり、元の手の理由は残らない
        let record = issue(6, transport);
        assert_eq!(record.layer, Some(DecisionLayer::LandingInstead));
        assert!(record.tactics.is_none());
        assert!(record.comparison.is_none());
        // 差し替えがなければ、先の記録のまま
        let record = issue(20, transport);
        assert_eq!(record.layer, Some(DecisionLayer::CapturePlan));
        assert!(record.tactics.is_some());
        assert!(record.comparison.is_some());
    }
}
