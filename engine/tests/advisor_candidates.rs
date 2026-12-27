//! 候補一覧の検証。

#[path = "support/advisor_game.rs"]
mod advisor_game;

use advisor_game::{active, follow_proposal, play, session};
use engine::advisor::moves::{ProposedMove, validate};
use engine::advisor::{Candidate, DEFAULT_CANDIDATES, MoveInput};
use engine::ai::ai_version::AiVersion;
use engine::components::PlayerId;
use engine::resources::{MatchState, Players};
use engine::session::GameSession;

const P1: PlayerId = PlayerId(1);

fn candidates(game: &mut GameSession, limit: usize) -> Vec<Candidate> {
    let (real, advisor) = game.advisor_mut();
    advisor.candidates(real, limit).unwrap()
}

fn v4_game(map: &str) -> GameSession {
    session(map, 1, AiVersion::V4, AiVersion::V4)
}

/// `turn` ターン目の P1 の手番の初めまで進める。
fn at_turn(map: &str, turn: u32) -> GameSession {
    let mut game = v4_game(map);
    while game.world().resource::<MatchState>().current_turn_number.0 < turn || active(&game) != P1
    {
        game.step_ai();
    }
    game
}

#[test]
fn the_proposal_comes_first_and_all_moves_are_legal() {
    let mut game = at_turn("map_6", 4);
    let list = candidates(&mut game, DEFAULT_CANDIDATES);
    assert_eq!(list.len(), 5);
    let (real, advisor) = game.advisor_mut();
    let proposal = advisor.propose(real).unwrap().clone();
    assert_eq!(list[0].mv, proposal.mv);
    assert_eq!(list[0].reason, Some(proposal.reason));
    assert!(list[1..].iter().all(|c| c.reason.is_none()));
    for (index, candidate) in list.iter().enumerate() {
        assert_eq!(candidate.rank as usize, index + 1);
        assert_eq!(validate(game.world_mut(), &candidate.mv), Ok(()));
        assert!(!list[..index].iter().any(|c| c.mv == candidate.mv));
    }
    // 件数は 1〜10 に丸める
    assert_eq!(candidates(&mut game, 0).len(), 1);
    assert_eq!(candidates(&mut game, 1000).len(), 10);
    assert_eq!(candidates(&mut game, DEFAULT_CANDIDATES), list);

    // 比較すると、候補一覧での順位と同じ番号が付く
    let input = MoveInput::Id {
        move_id: list[2].move_id.clone(),
    };
    let (real, advisor) = game.advisor_mut();
    let compared = advisor.compare(real, &[input]).unwrap().remove(0);
    assert_eq!(compared.candidate_rank, Some(3));
    assert_eq!(compared.move_id, Some(list[2].move_id.clone()));
    assert_eq!(compared.facts.as_ref(), Some(&list[2].facts));
}

#[test]
fn alternatives_cover_the_same_unit_and_another_unit() {
    for map in ["map_6", "map_1"] {
        let mut game = at_turn(map, 4);
        let list = candidates(&mut game, 3);
        let unit = list[0].mv.actor();
        assert!(unit.is_some());
        let others = &list[1..];
        assert!(others.iter().any(|c| c.mv.actor() == unit), "{map}");
        assert!(others.iter().any(|c| c.mv.actor() != unit), "{map}");
    }
}

/// 部隊の手は、V4 が採点で選ばなかったときも、ほかの手には採点が付く。購入には付かない。
#[test]
fn unit_moves_keep_their_scores_even_when_the_proposal_has_none() {
    let (mut all, mut others_only, mut purchases) = (false, false, false);
    play(&mut v4_game("map_1"), 5, |game| {
        let list = candidates(game, DEFAULT_CANDIDATES);
        let (first, others) = list.split_first().unwrap();
        if matches!(first.mv, ProposedMove::Produce { .. }) {
            assert!(list.iter().all(|c| c.score.is_none()), "{list:#?}");
            purchases |= !others.is_empty();
        } else {
            assert!(others.iter().all(|c| c.score.is_some()), "{list:#?}");
            all |= first.score.is_some() && !others.is_empty();
            others_only |= first.score.is_none() && !others.is_empty();
        }
        follow_proposal(game)
    });
    assert!(all && others_only && purchases);
}

/// 毎手 `candidates` を呼んでも、提案の手順は変わらない。
fn assert_listing_does_not_change_proposals(map: &str, turns: u32) {
    let new = || session(map, 1, AiVersion::V4, AiVersion::V1);
    let plain = play(&mut new(), turns, follow_proposal);
    let listed = play(&mut new(), turns, |game| {
        candidates(game, DEFAULT_CANDIDATES);
        follow_proposal(game)
    });
    assert!(plain.p1.len() >= 10);
    assert_eq!(listed.p1, plain.p1);
    assert_eq!(listed.p2, plain.p2);
}

#[test]
fn listing_candidates_does_not_change_later_proposals_on_a_small_map() {
    assert_listing_does_not_change_proposals("map_1", 4);
}

#[test]
fn listing_candidates_does_not_change_later_proposals_on_a_standard_map() {
    assert_listing_does_not_change_proposals("map_6", 2);
}

#[test]
fn listing_candidates_does_not_change_later_proposals_on_an_island_map() {
    assert_listing_does_not_change_proposals("map_3", 3);
}

#[test]
fn listing_candidates_does_not_change_later_proposals_on_a_single_bridge_map() {
    assert_listing_does_not_change_proposals("map_5", 3);
}

#[test]
fn production_candidates_are_affordable_at_the_same_site() {
    let mut game = v4_game("map_1");
    let funds = game.world().resource::<Players>().0[0].funds;
    let list = candidates(&mut game, 10);
    let site = |mv: &ProposedMove| match mv {
        ProposedMove::Produce { site, .. } => *site,
        other => panic!("生産ではない: {other:?}"),
    };
    let first = site(&list[0].mv);
    assert!(list.len() > 1);
    assert!(list[1..].iter().any(|c| site(&c.mv) == first));
    for candidate in &list {
        let production = candidate.facts.production.as_ref().unwrap();
        assert_eq!(production.funds_after, funds - production.cost);
        assert_eq!(validate(game.world_mut(), &candidate.mv), Ok(()));
    }
}

#[test]
fn end_turn_is_the_only_candidate_when_nothing_is_left() {
    let mut game = v4_game("map_1");
    let list = loop {
        let list = candidates(&mut game, DEFAULT_CANDIDATES);
        if list[0].mv == ProposedMove::EndTurn {
            break list;
        }
        game.submit(&list[0].mv.to_commands(P1));
    };
    assert_eq!(list.len(), 1);
}
