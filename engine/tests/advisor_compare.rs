//! 手ごとの事実と比較の検証。

#[path = "support/advisor_game.rs"]
mod advisor_game;

use advisor_game::{active, flat_board, session, session_of, unit_at, unit_of};
use bevy_ecs::prelude::*;
use engine::advisor::moves::{Cell, IllegalMove, ProposedMove, UnitKey, UnitTypeKey};
use engine::advisor::{
    AdvisorError, BoardVersion, CaptureFacts, CombatFacts, ComparedMove, CounterStatus, HpValue,
    KillChance, MoveFacts, MoveId, MoveInput,
};
use engine::ai::ai_version::AiVersion;
use engine::components::{Ammo, GridPosition, Health, PlayerId, Property};
use engine::resources::{MatchState, Terrain, UnitType};
use engine::session::GameSession;
use engine::session::command::{discard_pending_commands, pending_commands};

const P1: PlayerId = PlayerId(1);
const P2: PlayerId = PlayerId(2);

fn compare(
    game: &mut GameSession,
    moves: &[ProposedMove],
) -> Result<Vec<ComparedMove>, AdvisorError> {
    let inputs: Vec<_> = moves.iter().cloned().map(MoveInput::Direct).collect();
    let (real, advisor) = game.advisor_mut();
    advisor.compare(real, &inputs)
}

fn facts(game: &mut GameSession, mv: ProposedMove) -> MoveFacts {
    let compared = compare(game, &[mv]).unwrap().remove(0);
    assert_eq!(compared.illegal, None);
    compared.facts.unwrap()
}

fn set_hp(world: &mut World, unit: Entity, hp: u32) {
    world.get_mut::<Health>(unit).unwrap().current = hp;
}

/// (5,5) の自軍が、動かずに `at` の敵歩兵（HP `enemy_hp`）を攻撃する対局とその手。
fn duel(
    own: UnitType,
    enemy: UnitType,
    at: (usize, usize),
    enemy_hp: u32,
) -> (GameSession, ProposedMove) {
    let (mut world, _) = flat_board();
    unit_of(&mut world, 1, (5, 5), own);
    let target = unit_of(&mut world, 2, at, enemy);
    set_hp(&mut world, target, enemy_hp);
    let game = session_of(&mut world);
    let mv = ProposedMove::Attack {
        unit: unit_at(&game, (5, 5)),
        to: Cell { x: 5, y: 5 },
        target: unit_at(&game, at),
    };
    (game, mv)
}

fn duel_facts(own: UnitType, enemy: UnitType, at: (usize, usize), hp: u32) -> CombatFacts {
    let (mut game, mv) = duel(own, enemy, at, hp);
    facts(&mut game, mv).combat.unwrap()
}

#[test]
fn killing_blow_still_receives_a_counter() {
    let c = duel_facts(UnitType::Infantry, UnitType::Infantry, (5, 6), 40);
    assert_eq!(c.kill, KillChance::Certain);
    assert_eq!(c.counter, CounterStatus::Received);
    // 反撃は攻撃前の HP40 で 18〜28
    assert_eq!((c.own.after_max.raw, c.own.after_min.raw), (82, 72));
    assert_eq!(c.own.after_expected.raw, 77);
    assert!(c.dealt_value > c.received_value && c.received_value > 0);
}

#[test]
fn kill_that_depends_on_luck_is_possible() {
    let kill = |hp| duel_facts(UnitType::Infantry, UnitType::Infantry, (5, 6), hp).kill;
    // 与えるダメージは 43〜53
    assert_eq!(kill(43), KillChance::Certain);
    assert_eq!(kill(44), KillChance::Possible);
    assert_eq!(kill(53), KillChance::Possible);
    assert_eq!(kill(54), KillChance::Impossible);
}

#[test]
fn indirect_fire_receives_no_counter() {
    let c = duel_facts(UnitType::Artillery, UnitType::Recon, (5, 8), 100);
    assert_eq!(c.counter, CounterStatus::IndirectAttack);
    assert_eq!(c.own.before, c.own.after_min);
    assert_eq!(c.received_value, 0);
    // 間接攻撃の部隊は、隣から攻撃されても反撃できない
    let c = duel_facts(UnitType::Infantry, UnitType::Artillery, (5, 6), 100);
    assert_eq!(c.counter, CounterStatus::CannotCounter);
}

#[test]
fn capture_progress_uses_display_hp() {
    let capture = |hp: u32, owner: Option<PlayerId>, points: u32| {
        let (mut world, _) = flat_board();
        let unit = unit_of(&mut world, 1, (5, 5), UnitType::Infantry);
        set_hp(&mut world, unit, hp);
        let mut city = Property::new(Terrain::City, owner, 200);
        city.capture_points = points;
        world.spawn((GridPosition { x: 5, y: 6 }, city));
        let mut game = session_of(&mut world);
        let mv = ProposedMove::Capture {
            unit: unit_at(&game, (5, 5)),
            to: Cell { x: 5, y: 6 },
        };
        facts(&mut game, mv).capture.unwrap()
    };
    let expected = |repair, points_before, points_after, turns_to_complete| CaptureFacts {
        repair,
        points_before,
        points_after,
        turns_to_complete,
    };
    assert_eq!(capture(100, Some(P2), 200), expected(false, 200, 100, 2));
    assert_eq!(capture(55, None, 200), expected(false, 200, 140, 4));
    assert_eq!(capture(100, Some(P1), 50), expected(true, 50, 150, 2));
}

#[test]
fn hp_is_reported_in_both_scales() {
    let shown = |raw| HpValue::new(raw).display;
    assert_eq!((shown(44), shown(34), shown(1), shown(0)), (5, 4, 1, 0));
}

#[test]
fn illegal_and_duplicate_moves_are_listed_with_reasons() {
    let (mut game, attack) = duel(UnitType::Infantry, UnitType::Infantry, (5, 6), 100);
    let to = Cell { x: 5, y: 5 };
    let broken = UnitKey(Entity::try_from_bits(u64::from(u32::MAX - 1) | (1 << 32)).unwrap());
    let moves = [
        ProposedMove::Wait { unit: broken, to },
        ProposedMove::Wait {
            unit: unit_at(&game, (5, 6)),
            to,
        },
        attack.clone(),
        attack.clone(),
        ProposedMove::EndTurn, // 5 手目は見ない
    ];
    let result = compare(&mut game, &moves).unwrap();
    assert_eq!(result.len(), 4);
    assert_eq!(result[0].illegal, Some(IllegalMove::UnknownUnit));
    assert_eq!(result[1].illegal, Some(IllegalMove::NotYourUnit));
    assert!(
        result[..2]
            .iter()
            .all(|m| m.facts.is_none() && m.move_id.is_none())
    );
    assert!(result[2].facts.is_some());
    assert_eq!(result[2], result[3]);
    assert_eq!(result[2].label, "軽歩兵 (5,5) → (5,5) 軽歩兵 (5,6) を攻撃");
}

#[test]
fn move_ids_work_only_while_the_board_stays_the_same() {
    let (mut game, attack) = duel(UnitType::Infantry, UnitType::Infantry, (5, 6), 100);
    let first = compare(&mut game, std::slice::from_ref(&attack)).unwrap();
    let move_id = first[0].move_id.clone().unwrap();
    let by_id = |game: &mut GameSession, id: &MoveId| {
        let (real, advisor) = game.advisor_mut();
        let input = MoveInput::Id {
            move_id: id.clone(),
        };
        advisor.compare(real, &[input])
    };
    assert_eq!(by_id(&mut game, &move_id).unwrap(), first);
    for unknown in ["0:9", "", "0", "x:1", "0:-1"] {
        assert_eq!(
            by_id(&mut game, &MoveId(unknown.to_owned())),
            Err(AdvisorError::UnknownMove)
        );
    }
    game.submit(&attack.to_commands(P1));
    assert_eq!(
        by_id(&mut game, &move_id),
        Err(AdvisorError::StaleBoard {
            requested: BoardVersion(0),
            current: BoardVersion(1),
        })
    );
}

/// 移動先の危険は、反撃を受けた後の自軍と、攻撃した後の敵の HP で見積もる。
#[test]
fn exposure_assumes_the_board_after_the_move() {
    let (mut game, attack) = duel(UnitType::Infantry, UnitType::Infantry, (5, 6), 40);
    // 倒しきるので、手番の後に届く敵はいない
    let after = facts(&mut game, attack).exposure.unwrap();
    assert_eq!((after.attackers, after.attackers_to_kill), (0, None));
    assert_eq!(after.hardest_hit.before.raw, 77);
    assert_eq!(after.hardest_hit.after_min.raw, 77);
    assert!(!after.predicted_loss);

    let stay = ProposedMove::Wait {
        unit: unit_at(&game, (5, 5)),
        to: Cell { x: 5, y: 5 },
    };
    let after = facts(&mut game, stay).exposure.unwrap();
    assert_eq!((after.attackers, after.attackers_to_kill), (1, None));
    // HP40 の歩兵の 1 発は 18〜28
    assert_eq!(after.hardest_hit.after_max.raw, 82);
    assert_eq!(after.hardest_hit.after_min.raw, 72);
}

#[test]
fn production_facts_report_cost_and_remaining_funds() {
    let mut game = session("map_1", 1, AiVersion::V4, AiVersion::V4);
    let (real, advisor) = game.advisor_mut();
    let mv = advisor.propose(real).unwrap().mv.clone();
    let ProposedMove::Produce {
        unit_type: UnitTypeKey(UnitType::Infantry),
        ..
    } = mv
    else {
        panic!("歩兵の生産ではない: {mv:?}");
    };
    let production = facts(&mut game, mv.clone()).production.unwrap();
    let funds = |game: &GameSession| {
        let players = game.world().resource::<engine::resources::Players>();
        players.0[0].funds
    };
    let before = funds(&game);
    game.submit(&mv.to_commands(P1));
    assert_eq!(production.funds_after, funds(&game));
    assert_eq!(production.cost, before - funds(&game));
}

const FACTS_MAX_TURNS: u32 = 6;
const FACTS_MIN_ATTACKS: usize = 10;
const FACTS_MIN_CAPTURES: usize = 5;

/// 実際の対局の攻撃と占領が、事実として返した範囲に収まる。
#[test]
fn facts_match_what_actually_happens() {
    let mut game = session("map_1", 1, AiVersion::V4, AiVersion::V1);
    let (mut attacks, mut captures) = (0, 0);
    while game.world().resource::<MatchState>().current_turn_number.0 <= FACTS_MAX_TURNS
        && (attacks < FACTS_MIN_ATTACKS || captures < FACTS_MIN_CAPTURES)
    {
        let player = active(&game);
        engine::ai::execute_ai_turn(game.world_mut(), player);
        let commands = pending_commands(game.world());
        discard_pending_commands(game.world_mut());
        let mv = ProposedMove::from_commands(&commands);
        // 検証対象の攻撃・占領のときだけ compare() を呼び、無関係な手での計算を省く
        let expected = mv
            .as_ref()
            .filter(|mv| {
                matches!(
                    mv,
                    ProposedMove::Attack { .. } | ProposedMove::Capture { .. }
                )
            })
            .and_then(|mv| {
                compare(&mut game, std::slice::from_ref(mv))
                    .unwrap()
                    .remove(0)
                    .facts
            });
        game.submit(&commands);
        let Some(expected) = expected else { continue };

        if let (Some(combat), Some(ProposedMove::Attack { unit, target, .. })) =
            (&expected.combat, &mv)
        {
            for (change, unit) in [(&combat.own, unit), (&combat.enemy, target)] {
                let hp = game.world().get::<Health>(unit.0).map_or(0, |h| h.current);
                assert!(
                    (change.after_min.raw..=change.after_max.raw).contains(&hp),
                    "{mv:?}: {hp} が {change:?} の外"
                );
                if combat.kill == KillChance::Certain && *unit == *target {
                    assert_eq!(hp, 0);
                }
            }
            attacks += 1;
        }
        if let (Some(capture), Some(ProposedMove::Capture { to, .. })) = (&expected.capture, &mv) {
            let property = game
                .world()
                .iter_entities()
                .find(|e| {
                    e.get() == Some(&GridPosition { x: to.x, y: to.y }) && e.contains::<Property>()
                })
                .and_then(|e| e.get::<Property>().copied())
                .unwrap();
            if capture.points_after == 0 {
                assert_eq!(property.owner_id, Some(player));
            } else {
                assert_eq!(property.capture_points, capture.points_after);
            }
            captures += 1;
        }
    }
    assert!(
        attacks >= FACTS_MIN_ATTACKS && captures >= FACTS_MIN_CAPTURES,
        "{attacks} {captures}"
    );
}

/// 反撃で最後の弾を使った敵は、次の敵手番の攻撃に数えない。
#[test]
fn a_counterattack_uses_up_the_enemys_ammo() {
    let attackers_after = |rounds: u32| {
        let (mut world, _) = flat_board();
        unit_of(&mut world, 1, (5, 5), UnitType::Infantry);
        let target = unit_of(&mut world, 2, (5, 6), UnitType::Infantry);
        world.get_mut::<Ammo>(target).unwrap().ammo1 = rounds;
        let mut game = session_of(&mut world);
        let mv = ProposedMove::Attack {
            unit: unit_at(&game, (5, 5)),
            to: Cell { x: 5, y: 5 },
            target: unit_at(&game, (5, 6)),
        };
        let facts = facts(&mut game, mv);
        assert_eq!(facts.combat.unwrap().counter, CounterStatus::Received);
        facts.exposure.unwrap().attackers
    };
    assert_eq!(attackers_after(2), 1);
    assert_eq!(attackers_after(1), 0);
}
