//! 盤面分析の検証。

#[path = "support/advisor_game.rs"]
mod advisor_game;

use advisor_game::{active, flat_board, follow_proposal, play, session, session_of, unit_of};
use engine::advisor::moves::{Cell, ProposedMove, validate};
use engine::advisor::{BoardAnalysis, KillChance};
use engine::ai::ai_version::AiVersion;
use engine::ai::eval::compute_objective_metrics;
use engine::components::{GridPosition, Health, PlayerId, Property};
use engine::resources::{MatchState, Terrain, UnitType};
use engine::session::GameSession;

const P1: PlayerId = PlayerId(1);

fn analyze(game: &mut GameSession) -> BoardAnalysis {
    let (real, advisor) = game.advisor_mut();
    advisor.analyze(real).unwrap().clone()
}

const SUMMARY_TURNS: [u32; 2] = [1, 3];
const OPPORTUNITY_CASES: [(&str, u32); 2] = [("map_6", 4), ("map_1", 4)];
const INVARIANCE_TURNS: u32 = 3;
const MIN_INVARIANCE_MOVES: usize = 15;

fn at_turn(map: &str, turn: u32) -> GameSession {
    let mut game = session(map, 1, AiVersion::V4, AiVersion::V1);
    while game.world().resource::<MatchState>().current_turn_number.0 < turn || active(&game) != P1
    {
        game.step_ai();
    }
    game
}

#[test]
fn both_sides_are_summarised() {
    for turn in SUMMARY_TURNS {
        let mut game = at_turn("map_1", turn);
        let analysis = analyze(&mut game);
        for side in [&analysis.own, &analysis.enemy] {
            let metrics = compute_objective_metrics(game.world_mut(), PlayerId(side.player));
            assert_eq!(side.income, metrics.income_per_turn);
            assert_eq!(side.properties, metrics.owned_properties);
            assert!(side.income > 0 && side.properties > 0);
            assert_eq!(side.army_value > 0, turn > 1);
        }
        assert_eq!((analysis.own.player, analysis.enemy.player), (1, 2));
        assert_eq!(analysis.own.value_dealt, analysis.enemy.value_received);
    }
}

/// 自軍の都市 (5,5) に、`from` の敵歩兵が占領を終えるまでの手番数。
fn capture_turns(from: (usize, usize), points: u32) -> Option<u32> {
    let (mut world, _) = flat_board();
    let mut city = Property::new(Terrain::City, Some(P1), 200);
    city.capture_points = points;
    world.spawn((GridPosition { x: 5, y: 5 }, city));
    unit_of(&mut world, 2, from, UnitType::Infantry);
    let analysis = analyze(&mut session_of(&mut world));
    let threats = analysis.property_threats;
    assert!(threats.len() <= 1);
    threats.first().map(|threat| {
        assert_eq!((threat.at, threat.terrain), (Cell { x: 5, y: 5 }, "都市"));
        threat.turns
    })
}

#[test]
fn capture_threat_counts_turns_from_the_next_enemy_turn() {
    assert_eq!(capture_turns((5, 8), 200), Some(2));
    assert_eq!(capture_turns((5, 9), 200), Some(3));
    assert_eq!(capture_turns((5, 5), 200), Some(2));
}

#[test]
fn an_almost_captured_property_is_more_urgent() {
    assert_eq!(capture_turns((5, 8), 100), Some(1));
}

#[test]
fn listed_kills_and_captures_are_legal() {
    let counts: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = OPPORTUNITY_CASES
            .iter()
            .map(|&(map, turn)| {
                scope.spawn(move || {
                    let mut game = at_turn(map, turn);
                    let analysis = analyze(&mut game);
                    for opportunity in analysis.kills.iter().chain(&analysis.captures) {
                        assert_eq!(validate(game.world_mut(), &opportunity.mv), Ok(()));
                    }
                    let mut targets: Vec<_> = analysis
                        .kills
                        .iter()
                        .map(|kill| match kill.mv {
                            ProposedMove::Attack { target, .. } => target.0,
                            ref other => panic!("攻撃ではない: {other:?}"),
                        })
                        .collect();
                    targets.sort_unstable();
                    targets.dedup();
                    assert_eq!(targets.len(), analysis.kills.len(), "敵ごとに 1 手");
                    (analysis.kills.len(), analysis.captures.len())
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let kills: usize = counts.iter().map(|(k, _)| *k).sum();
    let captures: usize = counts.iter().map(|(_, c)| *c).sum();
    assert!(kills > 0 && captures > 0, "{kills} {captures}");
}

/// 敵ごとに、確定撃破を優先し、同じなら与える損害の大きい手を挙げる。
#[test]
fn a_certain_kill_is_preferred() {
    let (mut world, _) = flat_board();
    unit_of(&mut world, 1, (4, 5), UnitType::Infantry);
    unit_of(&mut world, 1, (6, 5), UnitType::MdTank);
    let target = unit_of(&mut world, 2, (5, 5), UnitType::Infantry);
    world.get_mut::<Health>(target).unwrap().current = 50;
    let mut game = session_of(&mut world);
    let kills = analyze(&mut game).kills;
    assert_eq!(kills.len(), 1);
    assert_eq!(kills[0].kill, Some(KillChance::Certain));
    assert_eq!(
        kills[0].mv.actor(),
        Some(advisor_game::unit_at(&game, (6, 5)).0)
    );
}

#[test]
fn units_most_likely_to_be_lost_come_first() {
    let (mut world, _) = flat_board();
    unit_of(&mut world, 1, (2, 2), UnitType::Infantry);
    let weak = unit_of(&mut world, 1, (8, 8), UnitType::Infantry);
    world.get_mut::<Health>(weak).unwrap().current = 20;
    unit_of(&mut world, 2, (2, 4), UnitType::Infantry);
    unit_of(&mut world, 2, (8, 10), UnitType::Infantry);
    let analysis = analyze(&mut session_of(&mut world));
    let threats = &analysis.unit_threats;
    assert_eq!(threats.len(), 2);
    assert_eq!(threats[0].at, Cell { x: 8, y: 8 });
    assert!(threats[0].predicted_loss && !threats[1].predicted_loss);
    assert_eq!(threats[0].attackers_to_kill, Some(1));
    assert_eq!(threats[1].hardest_hit.after_max.raw, 57);
    assert!(!analysis.threat_cells.is_empty());
}

#[test]
fn analysis_does_not_change_later_proposals() {
    let new = || session("map_1", 1, AiVersion::V4, AiVersion::V1);
    let (plain, analysed) = std::thread::scope(|scope| {
        let plain_handle = scope.spawn(|| play(&mut new(), INVARIANCE_TURNS, follow_proposal));
        let analysed_handle = scope.spawn(|| {
            play(&mut new(), INVARIANCE_TURNS, |game| {
                analyze(game);
                follow_proposal(game)
            })
        });
        (
            plain_handle.join().unwrap(),
            analysed_handle.join().unwrap(),
        )
    });
    assert!(plain.p1.len() >= MIN_INVARIANCE_MOVES);
    assert_eq!(analysed.p1, plain.p1);
}

#[test]
fn assumptions_are_always_included() {
    let analysis = analyze(&mut at_turn("map_1", 1));
    assert_eq!(analysis.assumptions.len(), 3);
}

/// 場面 10 のおすすめは占領だが、危険な軽歩兵には個別に退避手がある。
#[test]
fn scene_10_offers_distinct_legal_retreats_out_of_enemy_range() {
    use engine::advisor::MoveInput;
    use engine::resources::master_data::MasterDataRegistry;
    use std::collections::BTreeSet;

    let save =
        include_str!("../../docs/07-project-management/plans/advisor-sidebar-34/scenes/10.sav");
    let mut game =
        GameSession::from_save(save.trim(), &MasterDataRegistry::load().unwrap()).unwrap();
    let analysis = analyze(&mut game);
    let mut origins = BTreeSet::new();
    let mut destinations = BTreeSet::new();
    assert_eq!(analysis.retreats.len(), 3);
    for retreat in &analysis.retreats {
        let ProposedMove::Wait { unit, to } = retreat.mv else {
            panic!("退避は移動して待機")
        };
        let threat = analysis
            .unit_threats
            .iter()
            .find(|t| t.unit == unit && t.predicted_loss)
            .unwrap();
        assert_ne!(to, threat.at);
        origins.insert((threat.at.x, threat.at.y));
        assert!(destinations.insert((to.x, to.y)));
        assert_eq!(validate(game.world_mut(), &retreat.mv), Ok(()));
        let (real, advisor) = game.advisor_mut();
        let result = advisor
            .compare(
                real,
                &[MoveInput::Id {
                    move_id: retreat.move_id.clone(),
                }],
            )
            .unwrap();
        assert_eq!(result[0].label, retreat.label);
        let exposure = result[0].facts.as_ref().unwrap().exposure.as_ref().unwrap();
        assert_eq!(exposure.attackers, 0);
        assert!(!exposure.predicted_loss);
    }
    assert_eq!(origins, BTreeSet::from([(4, 7), (5, 7), (6, 7)]));
    // 全員が前線を空けた後、退避した部隊への攻撃と後方の新たな危険を実際の盤面と照合する。
    for retreat in &analysis.retreats {
        let version = game.advisor_mut().1.version();
        game.execute_move(&MoveInput::Direct(retreat.mv.clone()), version)
            .unwrap();
    }
    let after = analyze(&mut game);
    for retreat in &analysis.retreats {
        assert!(
            !after
                .unit_threats
                .iter()
                .any(|t| Some(t.unit.0) == retreat.mv.actor())
        );
    }
    let losses: Vec<_> = after
        .unit_threats
        .iter()
        .filter(|t| t.predicted_loss)
        .collect();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].at, Cell { x: 4, y: 8 });
    assert_eq!(analysis.new_losses_after_retreats, vec![losses[0].unit]);
}

#[test]
fn exhausted_unit_is_still_at_risk_but_cannot_retreat() {
    let (mut world, _) = flat_board();
    let unit = unit_of(&mut world, 1, (5, 5), UnitType::Infantry);
    world.get_mut::<Health>(unit).unwrap().current = 1;
    world
        .get_mut::<engine::components::ActionCompleted>(unit)
        .unwrap()
        .0 = true;
    unit_of(&mut world, 2, (5, 4), UnitType::Infantry);
    let analysis = analyze(&mut session_of(&mut world));
    assert!(analysis.unit_threats.iter().any(|t| t.predicted_loss));
    assert!(analysis.retreats.is_empty());
}
