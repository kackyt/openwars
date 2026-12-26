//! 控えの盤面で V4 を 1 手進め、命令を実行せずに提案として取り出す。

use bevy_ecs::prelude::*;

use super::AdvisorError;
use super::moves::{ProposedMove, validate};
use super::reason::{DecisionReason, Situation, explain};
use crate::ai::comparison::{Comparison, Subject};
use crate::ai::decision_record;
use crate::ai::runtime::turn::replan_from_current_board;
use crate::ai::v4::victory_roadmap::{
    StrategicOperation, StrategicOperationId, StrategicPurpose, VictoryRoadmapRegistry,
};
use crate::collections::HashMap;
use crate::components::{GridPosition, PlayerId};
use crate::resources::{MatchState, UnitType};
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
    /// 今の計画が比べた購入。購入は手番の最初にまとめて計画されるので、出し終えるまで持つ
    purchases: Vec<Comparison>,
    /// 軍ごとの、計画を立てた手番
    planned: HashMap<PlayerId, PlannedTurns>,
    /// 軍ごとの、直前の自分の手番に有効だった作戦。直前の手番に計画していなければ入れない
    previous: HashMap<PlayerId, Vec<KnownOperation>>,
}

/// 計画を立て直す前に控えた作戦。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct KnownOperation {
    pub id: StrategicOperationId,
    pub purpose: StrategicPurpose,
    pub anchor: GridPosition,
    pub objectives: Vec<GridPosition>,
}

impl KnownOperation {
    pub(super) fn of(operation: &StrategicOperation) -> Self {
        Self {
            id: operation.id,
            purpose: operation.purpose,
            anchor: operation.tactical_anchor,
            objectives: operation.objective_properties.clone(),
        }
    }

    /// 同じ作戦か。番号は島ごとに使い回されるので、目的も見る。
    pub(super) fn is(&self, id: StrategicOperationId, purpose: StrategicPurpose) -> bool {
        self.id == id && self.purpose == purpose
    }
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

    /// 直前の自分の手番に有効だった作戦。その手番に計画していなければ None。
    pub(super) fn previous_operations(&self, player: PlayerId) -> Option<&[KnownOperation]> {
        self.previous.get(&player).map(Vec::as_slice)
    }

    fn think(&mut self, world: &mut World, player: PlayerId) -> Result<Proposal, AdvisorError> {
        let turn = world.resource::<MatchState>().current_turn_number.0;
        // 計画を立て直すと前の手番の作戦が書き換わるので、その前に控える
        let planned_last_turn = self.note_planned_turn(world, player, turn);
        if !self.on_track {
            replan_from_current_board(world, player);
            self.purchases.clear();
            self.on_track = true;
        }
        let situation = Situation {
            player,
            turn,
            planned_last_turn,
        };
        for _ in 0..MAX_ATTEMPTS {
            let (_, mut record) =
                decision_record::capture(|| crate::ai::execute_ai_turn(world, player));
            self.purchases.append(&mut record.purchases);
            let commands = pending_commands(world);
            discard_pending_commands(world);
            // 買えなかった生産案は命令を出さない。対局側が受け付けない命令が出ることもある
            // （移動済みの輸送役を別の場所で降車させるなど）。どちらも V4 は試した印を付けて
            // いるので、次の 1 手を求める。
            let Some(mv) = ProposedMove::from_commands(&commands) else {
                continue;
            };
            if validate(world, &mv).is_ok() {
                if let ProposedMove::Produce { site, unit_type } = &mv {
                    record.comparison = self.purchase_comparison(site.position(), unit_type.0);
                }
                let reason = explain(world, &situation, &mv, record);
                return Ok(Proposal { mv, reason });
            }
        }
        Err(AdvisorError::NoProposal)
    }

    /// 今の計画で、施設 `site` の `unit_type` の購入を選んだときの比較。
    fn purchase_comparison(&self, site: GridPosition, unit_type: UnitType) -> Option<Comparison> {
        let planned = |wanted: &dyn Fn(GridPosition) -> bool| {
            self.purchases.iter().rfind(|comparison| {
                matches!(comparison.first.subject,
                    Subject::Purchase(at, kind) if kind == unit_type && wanted(at))
            })
        };
        planned(&|at| at == site).cloned().or_else(|| {
            // 計画の最後に、同じ手番の購入どうしで施設を入れ替えることがある
            let mut moved = planned(&|_| true)?.clone();
            moved.rule = moved
                .rule
                .or(Some("早く着くように、作る施設を入れ替えました"));
            Some(moved)
        })
    }

    /// この手番に計画を立てたことを控え、直前の自分の手番にも立てていたかを返す。
    /// 手番が変わっていれば、前の手番の作戦も控える。
    fn note_planned_turn(&mut self, world: &World, player: PlayerId, turn: u32) -> bool {
        let turns = self.planned.entry(player).or_insert(PlannedTurns {
            last: turn,
            before: None,
        });
        let is_new_turn = turns.last != turn;
        if is_new_turn {
            *turns = PlannedTurns {
                last: turn,
                before: Some(turns.last),
            };
        }
        let planned_last_turn = turns.before.is_some_and(|before| before + 1 == turn);
        if is_new_turn {
            self.previous.remove(&player);
            if planned_last_turn
                && let Some(registry) = world.get_resource::<VictoryRoadmapRegistry>()
            {
                let operations = registry.operations_for(player);
                let active = operations.into_iter().filter(|operation| operation.active);
                self.previous
                    .insert(player, active.map(KnownOperation::of).collect());
            }
        }
        planned_last_turn
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::ai_version::{AiVersion, PlayerAiSettings};
    use crate::ai::comparison::{Choice, Key};
    use crate::resources::master_data::MasterDataRegistry;

    const A: GridPosition = GridPosition { x: 1, y: 1 };
    const B: GridPosition = GridPosition { x: 2, y: 2 };

    fn bought(site: GridPosition, unit_type: UnitType, cost: u32) -> Comparison {
        Comparison {
            first: Choice::new(
                Subject::Purchase(site, unit_type),
                vec![Key::lower("費用", cost)],
            ),
            others: Vec::new(),
            tie: "",
            rule: None,
            need: None,
        }
    }

    /// 施設と兵種の一致を優先し、同じ購入を計画し直していれば新しい方を使う。
    #[test]
    fn a_purchase_is_matched_by_site_then_by_type() {
        let planner = Planner {
            purchases: vec![
                bought(A, UnitType::Tank, 1),
                bought(A, UnitType::Tank, 2),
                bought(B, UnitType::Recon, 3),
            ],
            ..Planner::default()
        };
        let found = planner.purchase_comparison(A, UnitType::Tank).unwrap();
        assert_eq!(found, bought(A, UnitType::Tank, 2));
        // 計画の後で施設が入れ替わった購入は、そのことを規則として添える
        let moved = planner.purchase_comparison(B, UnitType::Tank).unwrap();
        assert_eq!(moved.first, bought(A, UnitType::Tank, 2).first);
        assert!(moved.rule.is_some());
        assert_eq!(planner.purchase_comparison(A, UnitType::Bomber), None);
    }

    /// 計画を立て直したら、前の計画の購入は残さない。
    #[test]
    fn a_rebuilt_plan_forgets_old_purchases() {
        let master = MasterDataRegistry::load().unwrap();
        let (mut world, _) =
            crate::setup::initialize_world_from_master_data(&master, "map_1").unwrap();
        let mut settings = PlayerAiSettings::default();
        settings.set_version(PlayerId(1), AiVersion::V4);
        world.insert_resource(settings);
        let stale = bought(A, UnitType::Bomber, 1);
        let mut planner = Planner {
            purchases: vec![stale.clone()],
            ..Planner::default()
        };
        planner.propose(&mut world).unwrap();
        assert!(!planner.purchases.contains(&stale));
        assert!(!planner.purchases.is_empty());
    }
}
