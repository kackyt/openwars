//! 助言で扱う手の型（命令との変換、合法性の判定）のテスト。

use crate::advisor_game::{flat_board, session, unit_of};
use bevy_ecs::prelude::*;
use engine::advisor::moves::{Cell, IllegalMove, ProposedMove, UnitKey, UnitTypeKey, validate};
use engine::ai::ai_version::AiVersion;
use engine::components::EntityId;
use engine::components::{
    ActionCompleted, CargoCapacity, GridPosition, HasMoved, PlayerId, Property, Transporting,
};
use engine::resources::{MatchState, Players, Terrain, UnitType};
use engine::session::active_player;
use engine::session::command::{
    GameCommand, discard_pending_commands, pending_commands, send_commands,
};

const P1: PlayerId = PlayerId(1);

fn cell(x: usize, y: usize) -> Cell {
    Cell { x, y }
}

fn key(entity: Entity) -> UnitKey {
    UnitKey(entity)
}

/// 9 種類の手すべて。
fn every_kind() -> Vec<ProposedMove> {
    let (unit, other, to) = (
        key(engine::components::entity_from_index(1)),
        key(engine::components::entity_from_index(2)),
        cell(3, 4),
    );
    vec![
        ProposedMove::Wait { unit, to },
        ProposedMove::Attack {
            unit,
            to,
            target: other,
        },
        ProposedMove::Capture { unit, to },
        ProposedMove::Supply {
            unit,
            to,
            target: other,
        },
        ProposedMove::Merge {
            unit,
            to,
            target: other,
        },
        ProposedMove::Load {
            unit,
            to,
            transport: other,
        },
        ProposedMove::Drop {
            unit,
            to,
            cargo: other,
            drop_to: cell(3, 5),
        },
        ProposedMove::Produce {
            site: to,
            unit_type: UnitTypeKey(UnitType::Bcopters),
        },
        ProposedMove::EndTurn,
    ]
}

#[test]
fn commands_round_trip_for_every_kind() {
    for mv in every_kind() {
        assert_eq!(
            ProposedMove::from_commands(&mv.to_commands(P1)),
            Some(mv.clone()),
            "{mv:?}"
        );
    }
}

/// 1 つの手になっていない命令列は読まない。
#[test]
fn unrelated_command_sequences_are_not_a_move() {
    let wait = ProposedMove::Wait {
        unit: key(engine::components::entity_from_index(1)),
        to: cell(0, 0),
    }
    .to_commands(P1);
    let other = ProposedMove::Wait {
        unit: key(engine::components::entity_from_index(2)),
        to: cell(0, 0),
    }
    .to_commands(P1);
    for commands in [
        vec![],
        vec![wait[0].clone()],
        vec![wait[1].clone()],
        vec![wait[0].clone(), other[1].clone()],
        vec![wait[0].clone(), wait[1].clone(), GameCommand::NextPhase],
        vec![GameCommand::UndoMove],
    ] {
        assert_eq!(ProposedMove::from_commands(&commands), None, "{commands:?}");
    }
}

#[test]
fn indirect_attack_after_moving_is_rejected() {
    let (mut world, _) = flat_board();
    // 砲台の射程は 3〜6。far は 1 マス進めば射程に入る
    let gun = unit_of(&mut world, 1, (2, 2), UnitType::Artillery);
    let near = unit_of(&mut world, 2, (5, 2), UnitType::Infantry);
    let far = unit_of(&mut world, 2, (9, 2), UnitType::Infantry);

    let fire = |to, target| ProposedMove::Attack {
        unit: key(gun),
        to,
        target: key(target),
    };
    assert_eq!(validate(&mut world, &fire(cell(2, 2), near)), Ok(()));
    assert_eq!(
        validate(&mut world, &fire(cell(3, 2), far)),
        Err(IllegalMove::IndirectAfterMove)
    );
    assert_eq!(
        validate(&mut world, &fire(cell(2, 2), far)),
        Err(IllegalMove::OutOfAttackRange)
    );

    // 以前の Move で移動済みのときも撃てない
    world.get_mut::<HasMoved>(gun).unwrap().0 = true;
    assert_eq!(
        validate(&mut world, &fire(cell(2, 2), near)),
        Err(IllegalMove::IndirectAfterMove)
    );
    // 移動済みの部隊は、今いるマスでの行動だけが合法
    assert_eq!(
        validate(
            &mut world,
            &ProposedMove::Wait {
                unit: key(gun),
                to: cell(3, 2)
            }
        ),
        Err(IllegalMove::OutOfMoveRange)
    );
    assert_eq!(
        validate(
            &mut world,
            &ProposedMove::Wait {
                unit: key(gun),
                to: cell(2, 2)
            }
        ),
        Ok(())
    );
}

#[test]
fn broken_requests_get_a_reason_instead_of_a_panic() {
    let (mut world, _) = flat_board();
    let own = unit_of(&mut world, 1, (2, 2), UnitType::Infantry);
    let acted = unit_of(&mut world, 1, (2, 4), UnitType::Infantry);
    world.get_mut::<ActionCompleted>(acted).unwrap().0 = true;
    let enemy = unit_of(&mut world, 2, (8, 8), UnitType::Infantry);
    let carrier = unit_of(&mut world, 1, (5, 5), UnitType::TransportHelicopter);
    let cargo = unit_of(&mut world, 1, (9999, 9999), UnitType::Infantry);
    world.entity_mut(cargo).insert(Transporting(carrier));
    world.get_mut::<CargoCapacity>(carrier).unwrap().loaded = vec![cargo];
    world.spawn((
        GridPosition { x: 0, y: 0 },
        Property::new(Terrain::Capital, Some(P1), 200),
    ));
    world.resource_mut::<Players>().0[0].funds = 0;
    let missing = key(engine::components::entity_from_index(9999));

    let wait = |unit, to| ProposedMove::Wait { unit, to };
    let huge = cell(usize::MAX, usize::MAX);
    let produce = |site, kind| ProposedMove::Produce {
        site,
        unit_type: UnitTypeKey(kind),
    };
    let drop = |cargo, drop_to| ProposedMove::Drop {
        unit: key(carrier),
        to: cell(5, 5),
        cargo,
        drop_to,
    };
    let cases = [
        (wait(missing, cell(2, 2)), IllegalMove::UnknownUnit),
        // 搭載中の部隊は盤上にいない
        (wait(key(cargo), cell(5, 5)), IllegalMove::UnknownUnit),
        (wait(key(enemy), cell(8, 8)), IllegalMove::NotYourUnit),
        (wait(key(own), cell(99, 99)), IllegalMove::OutOfMoveRange),
        (wait(key(own), huge), IllegalMove::OutOfMoveRange),
        (wait(key(acted), cell(2, 4)), IllegalMove::AlreadyActed),
        // 味方のいるマスには止まれない
        (wait(key(own), cell(2, 4)), IllegalMove::OutOfMoveRange),
        (
            ProposedMove::Capture {
                unit: key(own),
                to: cell(2, 2),
            },
            IllegalMove::NotCapturable,
        ),
        (
            ProposedMove::Attack {
                unit: key(own),
                to: cell(2, 2),
                target: key(own),
            },
            IllegalMove::InvalidPartner,
        ),
        (
            ProposedMove::Attack {
                unit: key(own),
                to: cell(2, 2),
                target: missing,
            },
            IllegalMove::UnknownUnit,
        ),
        (
            ProposedMove::Attack {
                unit: key(own),
                to: cell(2, 2),
                target: key(cargo),
            },
            IllegalMove::UnknownUnit,
        ),
        (
            ProposedMove::Merge {
                unit: key(own),
                to: cell(2, 2),
                target: key(own),
            },
            IllegalMove::InvalidPartner,
        ),
        (
            ProposedMove::Load {
                unit: key(own),
                to: cell(2, 2),
                transport: key(own),
            },
            IllegalMove::InvalidPartner,
        ),
        (
            ProposedMove::Supply {
                unit: key(own),
                to: cell(2, 2),
                target: missing,
            },
            IllegalMove::UnknownUnit,
        ),
        // 輸送していない部隊の降車
        (drop(key(own), cell(5, 6)), IllegalMove::InvalidPartner),
        (drop(key(carrier), cell(5, 6)), IllegalMove::InvalidPartner),
        (drop(missing, cell(5, 6)), IllegalMove::UnknownUnit),
        (drop(key(cargo), huge), IllegalMove::OutOfMoveRange),
        (drop(key(cargo), cell(7, 7)), IllegalMove::OutOfMoveRange),
        (
            produce(huge, UnitType::Infantry),
            IllegalMove::FacilityUnavailable,
        ),
        (
            produce(cell(1, 1), UnitType::Infantry),
            IllegalMove::FacilityUnavailable,
        ),
        (
            produce(cell(0, 0), UnitType::Battleship),
            IllegalMove::UnitNotProducible,
        ),
        (
            produce(cell(0, 0), UnitType::Infantry),
            IllegalMove::InsufficientFunds,
        ),
    ];
    for (mv, reason) in cases {
        assert_eq!(validate(&mut world, &mv), Err(reason), "{mv:?}");
    }
    assert_eq!(validate(&mut world, &ProposedMove::EndTurn), Ok(()));
}

/// 輸送役が移動して空いた元のマスには降ろせる（対局側の実行と同じ）。
/// 判定は盤面を変えない。
#[test]
fn cargo_can_be_dropped_on_the_tile_the_transport_left() {
    let (mut world, mut schedule) = flat_board();
    let carrier = unit_of(&mut world, 1, (5, 5), UnitType::TransportHelicopter);
    let cargo = unit_of(&mut world, 1, (9999, 9999), UnitType::Infantry);
    world.entity_mut(cargo).insert(Transporting(carrier));
    world.get_mut::<CargoCapacity>(carrier).unwrap().loaded = vec![cargo];
    let mv = ProposedMove::Drop {
        unit: key(carrier),
        to: cell(6, 5),
        cargo: key(cargo),
        drop_to: cell(5, 5),
    };

    assert_eq!(validate(&mut world, &mv), Ok(()));
    assert_eq!(
        *world.get::<GridPosition>(carrier).unwrap(),
        GridPosition { x: 5, y: 5 }
    );
    assert!(!world.get::<HasMoved>(carrier).unwrap().0);

    send_commands(&mut world, &mv.to_commands(P1));
    schedule.run(&mut world);
    assert_eq!(
        *world.get::<GridPosition>(cargo).unwrap(),
        GridPosition { x: 5, y: 5 }
    );
}

#[test]
fn unit_keys_are_strings_in_json() {
    let mv = ProposedMove::Attack {
        unit: key(Entity::from_id_bits(4294967399).unwrap()),
        to: cell(1, 2),
        target: key(engine::components::entity_from_index(3)),
    };
    let json = serde_json::to_value(&mv).unwrap();
    assert_eq!(json["kind"], "attack");
    assert_eq!(json["unit"], "4294967399");
    assert_eq!(serde_json::from_value::<ProposedMove>(json).unwrap(), mv);
    for broken in ["\"0x\"", "\"\"", "\"-1\"", "\"18446744073709551615\"", "7"] {
        assert!(serde_json::from_str::<UnitKey>(broken).is_err(), "{broken}");
    }

    let kind = UnitTypeKey(UnitType::TransportHelicopter);
    assert_eq!(serde_json::to_value(kind).unwrap(), "transporthelicopter");
    assert_eq!(
        serde_json::from_str::<UnitTypeKey>("\"bcopters\"").unwrap(),
        UnitTypeKey(UnitType::Bcopters)
    );
    assert!(serde_json::from_str::<UnitTypeKey>("\"ufo\"").is_err());
}

#[test]
fn labels_name_the_units_in_japanese() {
    let (mut world, _) = flat_board();
    let copter = unit_of(&mut world, 1, (10, 10), UnitType::Bcopters);
    let recon = unit_of(&mut world, 2, (11, 8), UnitType::Recon);
    let mv = ProposedMove::Attack {
        unit: key(copter),
        to: cell(11, 7),
        target: key(recon),
    };
    assert_eq!(
        mv.label(&world),
        "戦闘ヘリ (10,10) → (11,7) 装甲車 (11,8) を攻撃"
    );
}

const SMALL_MAP_VERDICT_TURNS: u32 = 4;
const ISLAND_MAP_VERDICT_TURNS: u32 = 6;
const STANDARD_MAP_VERDICT_TURNS: u32 = 3;

/// V4 が出す命令はすべて手に直せて同じ命令列に戻り、合法性の判定は対局側の実行結果と一致する。
///
/// V4 は、移動済みの輸送役に別の場所での降車を命じるなど、対局側が受け付けない命令も出す。
/// そのため「すべて合法」ではなく「合法と判定した手だけが実行される」ことを確かめる。
/// `max_turns` ターン目までの、受け付けられなかった命令の数を返す。
fn check_verdicts(map: &str, p2: AiVersion, max_turns: u32) -> usize {
    let mut rejected = 0;
    let mut session = session(map, 1, AiVersion::V4, p2);
    for step in 0..4000 {
        let state = session.world().resource::<MatchState>();
        if state.current_turn_number.0 > max_turns || state.game_over.is_some() {
            return rejected;
        }
        let player = active_player(session.world()).unwrap();
        let acted = engine::ai::execute_ai_turn(session.world_mut(), player).is_some();
        let commands = pending_commands(session.world());
        // 実行は submit に任せる
        discard_pending_commands(session.world_mut());
        if commands.is_empty() {
            // 監査だけの購入案は、手があっても命令を出さない
            assert!(acted, "{map} step {step}: 命令のない手番終了");
            session.submit(&commands);
            continue;
        }
        let context = format!("{map} step {step}: {commands:?}");
        let mv = ProposedMove::from_commands(&commands).expect(&context);
        assert_eq!(mv.to_commands(player), commands, "{context}");
        let verdict = validate(session.world_mut(), &mv);
        let funds = funds_of(session.world(), player);
        session.submit(&commands);
        assert_eq!(
            was_executed(session.world(), player, funds, &mv),
            verdict.is_ok(),
            "{context}: {verdict:?}"
        );
        rejected += usize::from(verdict.is_err());
    }
    panic!("{map}: 手数の上限を超過");
}

#[test]
fn validation_agrees_with_the_game_on_a_small_map() {
    check_verdicts("map_1", AiVersion::V1, SMALL_MAP_VERDICT_TURNS);
}

#[test]
fn validation_agrees_with_the_game_on_an_island_map() {
    // 受け付けられない命令の側も、少なくとも 1 件は確かめている
    assert!(check_verdicts("map_3", AiVersion::V4, ISLAND_MAP_VERDICT_TURNS) > 0);
}

#[test]
fn validation_agrees_with_the_game_on_a_standard_map() {
    check_verdicts("map_6", AiVersion::V1, STANDARD_MAP_VERDICT_TURNS);
}

fn funds_of(world: &World, player: PlayerId) -> u32 {
    let players = &world.resource::<Players>().0;
    players.iter().find(|p| p.id == player).unwrap().funds
}

/// 手を送った後の盤面から、手が実行されたかを読む。`funds` は送る前の資金。
fn was_executed(world: &World, player: PlayerId, funds: u32, mv: &ProposedMove) -> bool {
    match mv {
        ProposedMove::Drop { cargo, drop_to, .. } => {
            world.get::<Transporting>(cargo.0).is_none()
                && world.get::<GridPosition>(cargo.0)
                    == Some(&GridPosition {
                        x: drop_to.x,
                        y: drop_to.y,
                    })
        }
        ProposedMove::Produce { .. } => funds_of(world, player) < funds,
        ProposedMove::EndTurn => active_player(world) != Some(player),
        ProposedMove::Wait { unit, .. }
        | ProposedMove::Attack { unit, .. }
        | ProposedMove::Capture { unit, .. }
        | ProposedMove::Supply { unit, .. }
        | ProposedMove::Merge { unit, .. }
        | ProposedMove::Load { unit, .. } => {
            // 反撃や合流で消えた部隊も、行動はしている
            world.get::<ActionCompleted>(unit.0).is_none_or(|a| a.0)
        }
    }
}
