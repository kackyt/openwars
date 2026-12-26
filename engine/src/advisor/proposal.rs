//! 控えの盤面で V4 を 1 手進め、命令を実行せずに提案として取り出す。

use bevy_ecs::prelude::*;

use super::AdvisorError;
use super::moves::{ProposedMove, validate};
use super::reason::{DecisionReason, Situation, explain};
use crate::ai::decision_record;
use crate::ai::runtime::turn::replan_from_current_board;
use crate::collections::HashMap;
use crate::components::PlayerId;
use crate::resources::MatchState;
use crate::session::active_player;
use crate::session::command::{GameCommand, discard_pending_commands, pending_commands};

/// 実行できる手が出るまで V4 に次の手を求める回数の上限。
const MAX_ATTEMPTS: usize = 64;

/// V4 が選んだ手と、その理由。
#[derive(Clone, Debug)]
pub struct Proposal {
    pub mv: ProposedMove,
    pub reason: DecisionReason,
}

/// 手番の計画の続き具合と、提案の控え。
#[derive(Default)]
pub(super) struct Planner {
    /// 今の版の提案（または提案できない理由）。同じ版の間は使い回す
    current: Option<(PlayerId, Result<Proposal, AdvisorError>)>,
    /// 控えの盤面の計画が、今の盤面に続いているか
    on_track: bool,
    /// 軍ごとの、計画を立てた手番
    planned: HashMap<PlayerId, PlannedTurns>,
}

/// 計画を立てた最後の手番と、その前に立てた手番。
#[derive(Clone, Copy)]
struct PlannedTurns {
    last: u32,
    before: Option<u32>,
}

impl Planner {
    /// 盤面に適用される命令を受け取る。提案どおりなら計画を続け、違えば次の提案で立て直す。
    pub(super) fn observe(&mut self, commands: &[GameCommand]) {
        let followed = match self.current.take() {
            Some((player, Ok(proposal))) => proposal.mv.to_commands(player) == commands,
            _ => false,
        };
        self.on_track = self.on_track && followed && !commands.contains(&GameCommand::NextPhase);
    }

    /// 今の版の提案。まだなければ V4 に考えさせる。
    pub(super) fn propose(&mut self, world: &mut World) -> Result<&Proposal, AdvisorError> {
        if self.current.is_none() {
            let player = active_player(world).ok_or(AdvisorError::NoProposal)?;
            let result = self.think(world, player);
            self.current = Some((player, result));
        }
        match &self.current {
            Some((_, Ok(proposal))) => Ok(proposal),
            Some((_, Err(error))) => Err(error.clone()),
            None => Err(AdvisorError::NoProposal),
        }
    }

    fn think(&mut self, world: &mut World, player: PlayerId) -> Result<Proposal, AdvisorError> {
        if !self.on_track {
            replan_from_current_board(world, player);
            self.on_track = true;
        }
        let turn = world.resource::<MatchState>().current_turn_number.0;
        let situation = Situation {
            player,
            turn,
            planned_last_turn: self.note_planned_turn(player, turn),
        };
        for _ in 0..MAX_ATTEMPTS {
            let (_, record) =
                decision_record::capture(|| crate::ai::execute_ai_turn(world, player));
            let commands = pending_commands(world);
            discard_pending_commands(world);
            // 買えなかった生産案は命令を出さない。対局側が受け付けない命令が出ることもある
            // （移動済みの輸送役を別の場所で降車させるなど）。どちらも V4 は試した印を付けて
            // いるので、次の 1 手を求める。
            let Some(mv) = ProposedMove::from_commands(&commands) else {
                continue;
            };
            if validate(world, &mv).is_ok() {
                let reason = explain(world, &situation, &mv, record);
                return Ok(Proposal { mv, reason });
            }
        }
        Err(AdvisorError::NoProposal)
    }

    /// この手番に計画を立てたことを控え、直前の自分の手番にも立てていたかを返す。
    fn note_planned_turn(&mut self, player: PlayerId, turn: u32) -> bool {
        let turns = self.planned.entry(player).or_insert(PlannedTurns {
            last: turn,
            before: None,
        });
        if turns.last != turn {
            *turns = PlannedTurns {
                last: turn,
                before: Some(turns.last),
            };
        }
        turns.before.is_some_and(|before| before + 1 == turn)
    }
}
