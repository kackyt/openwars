//! 勝ち筋、作戦の一覧、前の手番からの変化。

use serde::Serialize;

use super::super::moves::{Cell, UnitTypeKey};
use super::super::proposal::KnownOperation;
use super::Plan;
use super::targets::CaptureTarget;
use crate::ai::v4::victory_roadmap::{StrategicOperation, StrategicPurpose};
use crate::components::GridPosition;

/// 勝ち筋。勝利する手番の予定は、手番ごとに大きく変わるので返さない。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct VictoryPlan {
    /// 敵の首都の占領か、敵の全滅か
    pub route: &'static str,
    pub capital: Option<Cell>,
    /// 首都を攻める作戦の、今の段階
    pub stage: Option<&'static str>,
    /// 首都を攻める作戦を進められない理由。V4 の記録
    pub blocked: Option<String>,
}

/// 島や前線ごとの作戦。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct OperationView {
    pub id: u64,
    pub purpose: &'static str,
    /// 作戦の代表の地点
    pub anchor: Cell,
    pub stage: &'static str,
    /// 島ごとの判断と、その理由。V4 の記録
    pub decision: Option<&'static str>,
    pub reason: Option<String>,
    /// 直前の自分の手番から続いている作戦か
    pub continued: bool,
    /// 目標の拠点をすべて取り終えるまでの手番数。今の手番を 1 と数える。首都の攻略では返さない
    pub turns_to_complete: Option<u32>,
    pub blocked: Option<String>,
    pub assigned: AssignedForce,
    pub shortfall: Option<Shortfall>,
    /// 目標だが、この手番にはまだ狙っていない拠点
    pub later_targets: Vec<Cell>,
}

/// 作戦に割り当てた部隊の数。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct AssignedForce {
    pub transports: usize,
    pub capturers: usize,
    pub combat: usize,
}

/// 作戦に足りない戦力。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct Shortfall {
    /// 足りない輸送の枠の数と、使う輸送部隊
    pub transport_slots: u32,
    pub transport: Option<UnitTypeKey>,
    pub capturers: u32,
    /// 敵の島へ運ぶ地上の戦闘部隊
    pub ground_combat: u32,
    pub combat: u32,
    /// そろえるのに要る資金（G）
    pub budget: u32,
}

/// 前の手番の計画と比べた変化。
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize)]
pub struct PlanChanges {
    pub added: Vec<OperationRef>,
    /// 目標の拠点をすべて取った作戦
    pub finished: Vec<OperationRef>,
    pub dropped: Vec<OperationRef>,
    /// 続けているが、代表の地点を移した作戦
    pub retargeted: Vec<Retargeted>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct OperationRef {
    pub id: u64,
    pub purpose: &'static str,
    pub anchor: Cell,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct Retargeted {
    pub id: u64,
    pub purpose: &'static str,
    pub from: Cell,
    pub to: Cell,
}

pub(super) fn victory(plan: &Plan) -> Option<VictoryPlan> {
    let roadmap = plan.roadmap?;
    let assault = roadmap.enemy_capital.and_then(|capital| {
        plan.operations
            .iter()
            .find(|op| op.objective_properties.contains(&capital))
    });
    Some(VictoryPlan {
        route: roadmap.route.description(),
        capital: roadmap.enemy_capital.map(Cell::from),
        stage: assault.map(|op| op.phase.description()),
        blocked: assault.and_then(|op| blocked(op)),
    })
}

fn blocked(op: &StrategicOperation) -> Option<String> {
    op.blocked_reason.as_ref().map(|r| r.description())
}

pub(super) fn views(
    plan: &Plan,
    previous: Option<&[KnownOperation]>,
    captures: &[CaptureTarget],
) -> Vec<OperationView> {
    plan.operations
        .iter()
        .map(|op| {
            let assignment = plan
                .portfolio
                .and_then(|portfolio| portfolio.assignment_for(op.island_id));
            // 同じ島に首都の攻略と手前の作戦があるときは、この手番に動かす方だけに島の判断を付ける
            let is_current =
                assignment.is_none_or(|assigned| assigned.target_position == op.tactical_anchor);
            let assessment = plan
                .portfolio
                .filter(|_| is_current)
                .and_then(|p| p.islands.iter().find(|i| i.island_id == op.island_id));
            let shortfall = assignment
                .filter(|_| is_current)
                .map(|assigned| &assigned.purchase_shortfall)
                .map(|missing| Shortfall {
                    transport_slots: missing.transport_slots,
                    transport: missing.preferred_transport.map(UnitTypeKey),
                    capturers: missing.capture_units,
                    ground_combat: missing.ground_combat_units,
                    combat: missing.combat_units,
                    budget: missing.total_budget,
                })
                .filter(|s| s.transport_slots + s.capturers + s.ground_combat + s.combat > 0);
            OperationView {
                id: op.id.0,
                purpose: op.purpose.description(),
                anchor: op.tactical_anchor.into(),
                stage: op.phase.description(),
                decision: assessment.map(|a| a.decision.description()),
                reason: assessment.map(|a| a.decision_reason.clone()),
                continued: previous
                    .is_some_and(|known| known.iter().any(|k| k.is(op.id, op.purpose))),
                turns_to_complete: op
                    .planned_completion_turn
                    .filter(|_| op.purpose != StrategicPurpose::AssaultCapital)
                    .and_then(|turn| turn.checked_sub(plan.turn))
                    .map(|turns| turns + 1),
                blocked: blocked(op),
                assigned: AssignedForce {
                    transports: op.assigned_transports.len(),
                    capturers: op.assigned_capturers.len(),
                    combat: op.assigned_combat.len(),
                },
                shortfall,
                later_targets: later_targets(plan, op, captures),
            }
        })
        .collect()
}

fn later_targets(plan: &Plan, op: &StrategicOperation, captures: &[CaptureTarget]) -> Vec<Cell> {
    let mut cells: Vec<GridPosition> = op
        .objective_properties
        .iter()
        .copied()
        .filter(|at| plan.can_be_taken(*at))
        .filter(|at| !captures.iter().any(|target| target.at == (*at).into()))
        .collect();
    cells.sort_unstable_by_key(|at| (at.y, at.x));
    cells.into_iter().map(Cell::from).collect()
}

pub(super) fn changes(plan: &Plan, previous: &[KnownOperation]) -> PlanChanges {
    let now: Vec<_> = plan
        .operations
        .iter()
        .map(|op| KnownOperation::of(op))
        .collect();
    compare(previous, &now, |at| plan.owns(at))
}

/// 前と今の作戦を（番号、目的）で比べる。作戦の番号は島ごとに使い回されるので、目的が
/// 変わった作戦は、前の作戦が終わって新しい作戦が加わったものと数える。
fn compare(
    before: &[KnownOperation],
    now: &[KnownOperation],
    owned: impl Fn(GridPosition) -> bool,
) -> PlanChanges {
    let mut changes = PlanChanges::default();
    for op in now {
        match before.iter().find(|old| old.is(op.id, op.purpose)) {
            None => changes.added.push(op.view()),
            Some(old) if old.anchor != op.anchor => changes.retargeted.push(Retargeted {
                id: op.id.0,
                purpose: op.purpose.description(),
                from: old.anchor.into(),
                to: op.anchor.into(),
            }),
            Some(_) => {}
        }
    }
    for old in before {
        if now.iter().any(|op| op.is(old.id, old.purpose)) {
            continue;
        }
        let done = !old.objectives.is_empty() && old.objectives.iter().all(|at| owned(*at));
        let ended = if done {
            &mut changes.finished
        } else {
            &mut changes.dropped
        };
        ended.push(old.view());
    }
    changes
}

impl KnownOperation {
    fn view(&self) -> OperationRef {
        OperationRef {
            id: self.id.0,
            purpose: self.purpose.description(),
            anchor: self.anchor.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::v4::victory_roadmap::StrategicOperationId;

    fn at(x: usize) -> GridPosition {
        GridPosition { x, y: 0 }
    }

    /// 代表の地点が `x`、目標が `objectives` の作戦。
    fn operation(
        id: u64,
        purpose: StrategicPurpose,
        x: usize,
        objectives: &[usize],
    ) -> KnownOperation {
        KnownOperation {
            id: StrategicOperationId(id),
            purpose,
            anchor: at(x),
            objectives: objectives.iter().map(|x| at(*x)).collect(),
        }
    }

    fn ids(operations: &[OperationRef]) -> Vec<u64> {
        operations.iter().map(|op| op.id).collect()
    }

    #[test]
    fn changes_tell_added_finished_dropped_and_retargeted_apart() {
        use StrategicPurpose::{AssaultCapital, CaptureIsland};
        let before = [
            operation(1, AssaultCapital, 9, &[9]),
            operation(2, CaptureIsland, 1, &[1, 2]),
            operation(3, CaptureIsland, 3, &[3, 4]),
            operation(4, CaptureIsland, 5, &[5, 6]),
        ];
        let now = [
            operation(1, AssaultCapital, 9, &[9]),
            operation(4, CaptureIsland, 6, &[5, 6]),
            operation(5, CaptureIsland, 7, &[7]),
        ];
        // 1 と 2 は取り終えた。3 と 4 のうち、取ったのは 3 だけ
        let changes = compare(&before, &now, |at| at.x <= 3);
        assert_eq!(ids(&changes.added), [5]);
        assert_eq!(ids(&changes.finished), [2]);
        assert_eq!(ids(&changes.dropped), [3]);
        assert_eq!(
            changes.retargeted,
            [Retargeted {
                id: 4,
                purpose: "島の占領",
                from: Cell { x: 5, y: 0 },
                to: Cell { x: 6, y: 0 },
            }]
        );
    }

    #[test]
    fn a_changed_purpose_is_a_new_operation() {
        let before = [operation(2, StrategicPurpose::CaptureIsland, 1, &[1])];
        let now = [operation(2, StrategicPurpose::DefendIsland, 1, &[1])];
        let changes = compare(&before, &now, |_| true);
        assert_eq!(changes.added[0].purpose, "島の防衛");
        assert_eq!(changes.finished[0].purpose, "島の占領");
        assert!(changes.dropped.is_empty() && changes.retargeted.is_empty());
    }
}
