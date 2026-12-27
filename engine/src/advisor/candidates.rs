//! 候補一覧。1 番目は V4 の提案、2 番目以降は戦術の採点で上位の手か、生産のほかの選び方。

use std::cmp::Reverse;

use bevy_ecs::prelude::*;
use serde::Serialize;

use super::compare::{MoveId, MoveList};
use super::facts::{MoveFacts, facts};
use super::moves::{Cell, ProposedMove, UnitTypeKey, validate};
use super::proposal::Proposal;
use super::reason::DecisionReason;
use super::{AdvisorError, BoardVersion};
use crate::ai::decision_record::DecisionLayer;
use crate::ai::runtime::turn::{planned_production, tactics_candidates};
use crate::components::GridPosition;
use crate::resources::UnitRegistry;
use crate::session::active_player;

/// 候補の件数の既定値と上限。
pub const DEFAULT_CANDIDATES: usize = 5;
pub const MAX_CANDIDATES: usize = 10;

/// 勧められる 1 手。
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct Candidate {
    pub move_id: MoveId,
    pub label: String,
    #[serde(rename = "move")]
    pub mv: ProposedMove,
    /// 1 が V4 の提案
    pub rank: u32,
    pub facts: MoveFacts,
    /// V4 の提案にだけ付ける。ほかの手は V4 が選んだ手ではないので、理由がない
    pub reason: Option<DecisionReason>,
    /// 戦術の採点。勝率ではない。V4 が採点で提案を選んだときだけ、全候補に付ける
    pub score: Option<i32>,
}

/// 順位の付いた手。
pub(super) struct Ranked {
    pub mv: ProposedMove,
    pub rank: u32,
    score: Option<i32>,
    reason: Option<DecisionReason>,
}

impl Ranked {
    /// 事実と表記を添える。
    pub(super) fn describe(
        self,
        world: &mut World,
        moves: &mut MoveList,
        version: BoardVersion,
    ) -> Result<Candidate, AdvisorError> {
        Ok(Candidate {
            move_id: moves.id_of(version, &self.mv),
            label: self.mv.label(world),
            facts: facts(world, &self.mv)?,
            mv: self.mv,
            rank: self.rank,
            reason: self.reason,
            score: self.score,
        })
    }
}

/// `pick()` が参照しうる上位候補の上限（1 番目は提案で固定）。
const TOP_ALTERNATIVES_LIMIT: usize = MAX_CANDIDATES - 1;

/// 提案のほかに勧められる、合法で重複のない手。勧める順に並ぶ。
pub(super) struct Alternatives(Vec<(ProposedMove, Option<i32>)>);

impl Alternatives {
    /// 提案した直後の控えの盤面で集める。V4 の計画は変えない。
    pub(super) fn collect(world: &mut World, proposal: &Proposal) -> Self {
        let moves = match &proposal.mv {
            ProposedMove::EndTurn => Vec::new(),
            ProposedMove::Produce { site, .. } => production_moves(world, *site)
                .into_iter()
                .map(|mv| (mv, None))
                .collect(),
            _ => tactics_moves(world, proposal),
        };
        Self(collect_needed(moves, &proposal.mv, |mv| {
            validate(world, mv).is_ok()
        }))
    }
}

/// `pick()` が返しうる範囲（上位 `TOP_ALTERNATIVES_LIMIT` 件と、同じ部隊・別の部隊それぞれの
/// 最初の合法手）だけを検証して残す。不要な候補の `is_valid`（移動範囲探索）を省く。
fn collect_needed(
    moves: Vec<(ProposedMove, Option<i32>)>,
    proposal_mv: &ProposedMove,
    mut is_valid: impl FnMut(&ProposedMove) -> bool,
) -> Vec<(ProposedMove, Option<i32>)> {
    let actor = proposal_mv.actor();
    let mut kept: Vec<(ProposedMove, Option<i32>)> = Vec::new();
    let mut has_same_unit = false;
    let mut has_other_unit = false;
    for (mv, score) in moves {
        let same = actor.is_some_and(|unit| mv.actor() == Some(unit));
        if kept.len() >= TOP_ALTERNATIVES_LIMIT {
            let Some(_) = actor else {
                break;
            };
            if has_same_unit && has_other_unit {
                break;
            }
            if (same && has_same_unit) || (!same && has_other_unit) {
                continue;
            }
        }
        if mv != *proposal_mv && !kept.iter().any(|(other, _)| *other == mv) && is_valid(&mv) {
            if actor.is_some() {
                has_same_unit |= same;
                has_other_unit |= !same;
            }
            kept.push((mv, score));
        }
    }
    kept
}

impl Alternatives {
    /// 提案を 1 番目にした、`limit` 件までの一覧。
    pub(super) fn candidates(&self, proposal: &Proposal, limit: usize) -> Vec<Ranked> {
        let rest = limit.clamp(1, MAX_CANDIDATES) - 1;
        let first = Ranked {
            mv: proposal.mv.clone(),
            rank: 1,
            score: proposal.reason.score.filter(|_| is_scored_choice(proposal)),
            reason: Some(proposal.reason.clone()),
        };
        let others = self.pick(proposal, rest).into_iter().map(|index| {
            let (mv, score) = &self.0[index];
            (mv.clone(), *score)
        });
        std::iter::once(first)
            .chain((2..).zip(others).map(|(rank, (mv, score))| Ranked {
                mv,
                rank,
                score,
                reason: None,
            }))
            .collect()
    }

    /// 順位の高い順に選ぶ。提案と同じ部隊の手と別の部隊の手は、あれば 1 つずつ必ず入れる。
    fn pick(&self, proposal: &Proposal, count: usize) -> Vec<usize> {
        let mut picked = Vec::new();
        if let Some(unit) = proposal.mv.actor() {
            picked.extend(self.0.iter().position(|(mv, _)| mv.actor() == Some(unit)));
            picked.extend(self.0.iter().position(|(mv, _)| mv.actor() != Some(unit)));
            picked.sort_unstable();
        }
        picked.truncate(count);
        for index in 0..self.0.len() {
            if picked.len() >= count {
                break;
            }
            if !picked.contains(&index) {
                picked.push(index);
            }
        }
        picked.sort_unstable();
        picked
    }
}

/// 戦術の採点で選んだ提案か。専用の規則で決まった手には、比べられる点数がない。
fn is_scored_choice(proposal: &Proposal) -> bool {
    matches!(
        proposal.reason.layer,
        Some(DecisionLayer::Tactics | DecisionLayer::Reassigned | DecisionLayer::SquadAction)
    )
}

/// 戦術の評価で上位の手。順位の高い順、同じ順位は部隊の位置（行・列）の順。
fn tactics_moves(world: &mut World, proposal: &Proposal) -> Vec<(ProposedMove, Option<i32>)> {
    let Some(player) = active_player(world) else {
        return Vec::new();
    };
    let mut ranked = tactics_candidates(world, player);
    ranked.sort_by_key(|candidate| {
        let position = world
            .get::<GridPosition>(candidate.entity)
            .map(|p| (p.y, p.x));
        (Reverse(candidate.scored.rank), position)
    });
    let scored = is_scored_choice(proposal);
    ranked
        .into_iter()
        .map(|candidate| {
            (
                ProposedMove::from_ai(candidate.entity, &candidate.scored.command),
                scored.then_some(candidate.scored.rank.1),
            )
        })
        .collect()
}

/// この手番に V4 が買う予定の残りと、同じ施設で作れる兵種（費用の高い順）。
fn production_moves(world: &World, site: Cell) -> Vec<ProposedMove> {
    let planned = active_player(world)
        .map(|player| planned_production(world, player))
        .unwrap_or_default()
        .into_iter()
        .map(|command| ProposedMove::Produce {
            site: Cell {
                x: command.target_x,
                y: command.target_y,
            },
            unit_type: UnitTypeKey(command.unit_type),
        });
    let mut kinds: Vec<_> = world
        .get_resource::<UnitRegistry>()
        .into_iter()
        .flat_map(|registry| registry.0.values())
        .map(|stats| (Reverse(stats.cost), stats.unit_type))
        .collect();
    kinds.sort_unstable_by_key(|(cost, unit_type)| (*cost, unit_type.as_str()));
    let others = kinds
        .into_iter()
        .map(|(_, unit_type)| ProposedMove::Produce {
            site,
            unit_type: UnitTypeKey(unit_type),
        });
    planned.chain(others).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::advisor::reason::DecisionReason;

    fn wait_move(entity_raw: u32, x: usize, y: usize) -> ProposedMove {
        ProposedMove::Wait {
            unit: crate::advisor::moves::UnitKey(Entity::from_raw(entity_raw)),
            to: Cell { x, y },
        }
    }

    fn dummy_proposal(mv: ProposedMove) -> Proposal {
        Proposal {
            mv,
            reason: DecisionReason {
                recorded: false,
                detail_recorded: false,
                layer: None,
                priority: None,
                score: None,
                mission: None,
                operation: None,
                production: None,
                summary: String::new(),
                detail: None,
                detail_summary: String::new(),
            },
        }
    }

    /// 全件検証版との比較用リファレンス。
    fn collect_all_reference(
        moves: Vec<(ProposedMove, Option<i32>)>,
        proposal_mv: &ProposedMove,
        mut is_valid: impl FnMut(&ProposedMove) -> bool,
    ) -> Vec<(ProposedMove, Option<i32>)> {
        let mut kept: Vec<(ProposedMove, Option<i32>)> = Vec::new();
        for (mv, score) in moves {
            if mv != *proposal_mv && !kept.iter().any(|(other, _)| *other == mv) && is_valid(&mv) {
                kept.push((mv, score));
            }
        }
        kept
    }

    fn assert_matches_reference(
        proposal_mv: ProposedMove,
        moves: Vec<(ProposedMove, Option<i32>)>,
        invalid_x: usize,
    ) {
        let proposal = dummy_proposal(proposal_mv.clone());
        let expected_all = Alternatives(collect_all_reference(moves.clone(), &proposal_mv, |mv| {
            mv.destination().is_none_or(|d| d.x != invalid_x)
        }));
        let actual = Alternatives(collect_needed(moves, &proposal_mv, |mv| {
            mv.destination().is_none_or(|d| d.x != invalid_x)
        }));
        for limit in [1, 2, 3, 5, 10] {
            let lhs: Vec<_> = actual
                .candidates(&proposal, limit)
                .into_iter()
                .map(|r| (r.mv, r.rank, r.score))
                .collect();
            let rhs: Vec<_> = expected_all
                .candidates(&proposal, limit)
                .into_iter()
                .map(|r| (r.mv, r.rank, r.score))
                .collect();
            assert_eq!(lhs, rhs, "limit={limit}");
        }
    }

    #[test]
    fn collect_needed_matches_full_validation_for_same_and_other_units() {
        let proposal_mv = wait_move(1, 0, 0);
        // 上位 9 件以上が同一部隊で、10 件目以降に初めて別部隊が来るケース（無効手・重複含む）
        let mut same_first = vec![
            (wait_move(1, 99, 0), Some(200)),
            (proposal_mv.clone(), Some(199)),
        ];
        for y in 1..=10 {
            same_first.push((wait_move(1, 0, y), Some(150 - y as i32)));
        }
        same_first.push((wait_move(1, 0, 1), Some(140)));
        same_first.push((wait_move(2, 99, 1), Some(100)));
        same_first.push((wait_move(2, 1, 1), Some(90)));
        same_first.push((wait_move(3, 2, 2), Some(80)));
        assert_matches_reference(proposal_mv.clone(), same_first, 99);

        // 上位 9 件以上が別部隊で、10 件目以降に初めて同一部隊が来るケース
        let mut other_first = Vec::new();
        for y in 1..=11 {
            other_first.push((wait_move(2, 1, y), Some(150 - y as i32)));
        }
        other_first.push((wait_move(1, 0, 5), Some(50)));
        other_first.push((wait_move(1, 0, 6), Some(40)));
        assert_matches_reference(proposal_mv, other_first, 99);

        // actor が無い生産提案は上位 9 件で打ち切る
        let produce_mv = ProposedMove::Produce {
            site: Cell { x: 0, y: 0 },
            unit_type: UnitTypeKey(crate::resources::UnitType::Infantry),
        };
        let produce_list: Vec<_> = (1..=15).map(|y| (wait_move(2, 0, y), None)).collect();
        assert_matches_reference(produce_mv, produce_list, 99);
    }

    #[test]
    fn collect_needed_stops_calling_validator_once_needed_candidates_are_found() {
        let proposal_mv = wait_move(1, 0, 0);
        let mut moves = Vec::new();
        for y in 1..=12 {
            moves.push((wait_move(1, 0, y), Some(100 - y as i32)));
        }
        moves.push((wait_move(2, 1, 1), Some(50)));
        for y in 2..=10 {
            moves.push((wait_move(3, 2, y), Some(40 - y as i32)));
        }
        let mut calls = 0usize;
        let kept = collect_needed(moves, &proposal_mv, |_| {
            calls += 1;
            true
        });
        assert_eq!(kept.len(), TOP_ALTERNATIVES_LIMIT + 1);
        assert_eq!(calls, TOP_ALTERNATIVES_LIMIT + 1);
    }
}
