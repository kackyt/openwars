//! 判断の記録と V4 の計画から、手の理由と短い文を組み立てる。
//!
//! 記録にない理由は作らない。記録がなければ「記録なし」と返す。

use bevy_ecs::prelude::*;
use serde::Serialize;

use super::detail::{DetailReason, describe, sentence};
use super::moves::{Cell, ProposedMove};
use crate::ai::decision_record::{DecisionLayer, DecisionRecord};
use crate::ai::squad::{MissionPhase, MissionType, SquadManager, TransportPhase};
use crate::ai::v4::operation::{OperationKind, SlotKind};
use crate::ai::v4::trace::{ProductionDecision, ProductionTraceDiagnostics};
use crate::ai::v4::victory_roadmap::{StrategicPurpose, VictoryRoadmapRegistry};
use crate::components::PlayerId;

/// 手の理由。
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct DecisionReason {
    /// 基本の理由（何を狙った手か）を記録できたか
    pub recorded: bool,
    /// 詳しい理由（なぜほかの手よりよいか）を記録できたか
    pub detail_recorded: bool,
    /// 手を決めた判断の層
    pub layer: Option<DecisionLayer>,
    /// 戦術の優先度の説明。特別な優先度のない手は None
    pub priority: Option<&'static str>,
    /// 戦術の採点。勝率ではない
    pub score: Option<i32>,
    pub mission: Option<MissionReason>,
    pub operation: Option<OperationReason>,
    pub production: Option<ProductionReason>,
    /// 1〜2 文の短い理由
    pub summary: String,
    /// 比べた手と決め手。候補を比べない判断の手にはない
    pub detail: Option<DetailReason>,
    /// 決め手を述べる 1 文
    pub detail_summary: String,
}

/// 部隊が属する分隊の任務。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct MissionReason {
    pub kind: &'static str,
    pub phase: &'static str,
    pub target: Option<Cell>,
}

/// 部隊が担当する作戦。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct OperationReason {
    pub purpose: &'static str,
    pub anchor: Cell,
    pub planned_completion_turn: Option<u32>,
    /// 直前の自分の手番から続いている作戦か
    pub continued: bool,
}

/// 生産がどの作戦の、どの役割を埋めるか。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct ProductionReason {
    pub operation: &'static str,
    pub slot: &'static str,
    pub anchor: Cell,
}

/// 理由を組み立てる対象の手番。
pub(super) struct Situation {
    pub player: PlayerId,
    pub turn: u32,
    /// 直前の自分の手番にも計画を立てていたか
    pub planned_last_turn: bool,
}

/// V4 が選んだ手の理由。手を決めた直後、実行する前の控えの盤面で作る。
pub(super) fn explain(
    world: &World,
    situation: &Situation,
    mv: &ProposedMove,
    record: DecisionRecord,
) -> DecisionReason {
    let unit = mv.actor();
    let mission = unit.and_then(|unit| mission_of(world, situation.player, unit));
    let production = production_of(world, situation, mv);
    let priority = record
        .tactics
        .and_then(|choice| choice.priority.description());
    DecisionReason {
        recorded: record.layer.is_some(),
        detail_recorded: record.comparison.is_some(),
        detail: record
            .comparison
            .as_ref()
            .map(|comparison| describe(world, comparison)),
        detail_summary: sentence(record.comparison.as_ref()),
        layer: record.layer,
        priority,
        score: record.tactics.map(|choice| choice.score),
        summary: summarize(
            record.layer,
            priority,
            mission.as_ref(),
            production.as_ref(),
        ),
        operation: unit.and_then(|unit| operation_of(world, situation, unit)),
        mission,
        production,
    }
}

/// 短い理由の文。
fn summarize(
    layer: Option<DecisionLayer>,
    priority: Option<&'static str>,
    mission: Option<&MissionReason>,
    production: Option<&ProductionReason>,
) -> String {
    let Some(layer) = layer else {
        return "記録なし".to_owned();
    };
    let mut text = format!("{}。", priority.unwrap_or(layer.description()));
    if let Some((mission, target)) = mission.and_then(|m| m.target.map(|target| (m, target))) {
        text += &format!(
            "任務は{}、目標は ({},{}) です。",
            mission.kind, target.x, target.y
        );
    }
    if let Some(production) = production {
        text += &format!("{}のための{}です。", production.operation, production.slot);
    }
    text
}

fn mission_of(world: &World, player: PlayerId, unit: Entity) -> Option<MissionReason> {
    let squad = world
        .get_resource::<SquadManager>()?
        .squads
        .iter()
        .find(|squad| {
            squad.plan.owner_id.is_none_or(|owner| owner == player)
                && (squad.members.contains(&unit)
                    || *squad.transport_entity == Some(unit)
                    || squad.cargo_entities.contains(&unit))
        })?;
    Some(MissionReason {
        kind: match squad.plan.mission_type {
            MissionType::Attack => "攻撃",
            MissionType::Capture => "占領",
            MissionType::Defense => "防衛",
            MissionType::Reserve => "予備",
            MissionType::Transport => "輸送",
        },
        phase: match squad.plan.phase {
            MissionPhase::Forming => "編成中",
            MissionPhase::MovingToTarget => "移動中",
            MissionPhase::Executing => "実行中",
            MissionPhase::Completed => "完了",
            MissionPhase::Transport(TransportPhase::Pickup) => "乗せる",
            MissionPhase::Transport(TransportPhase::Transit) => "運ぶ",
            MissionPhase::Transport(TransportPhase::Drop) => "降ろす",
            MissionPhase::Transport(TransportPhase::Return) => "戻る",
        },
        target: squad.plan.target.map(Cell::from),
    })
}

fn operation_of(world: &World, situation: &Situation, unit: Entity) -> Option<OperationReason> {
    let operation = world
        .get_resource::<VictoryRoadmapRegistry>()?
        .operations_for(situation.player)
        .into_iter()
        .find(|operation| {
            operation.active
                && (operation.assigned_combat.contains(&unit)
                    || operation.assigned_capturers.contains(&unit)
                    || operation.assigned_transports.contains(&unit))
        })?;
    Some(OperationReason {
        purpose: match operation.purpose {
            StrategicPurpose::CaptureIsland => "島の占領",
            StrategicPurpose::DefendIsland => "島の防衛",
            StrategicPurpose::AssaultCapital => "首都の攻略",
        },
        anchor: operation.tactical_anchor.into(),
        planned_completion_turn: operation.planned_completion_turn,
        continued: situation.planned_last_turn && operation.created_turn < situation.turn,
    })
}

/// この手番の生産計画から、施設と兵種が一致する購入を引く。
fn production_of(
    world: &World,
    situation: &Situation,
    mv: &ProposedMove,
) -> Option<ProductionReason> {
    let ProposedMove::Produce { site, unit_type } = mv else {
        return None;
    };
    let step = world
        .get_resource::<ProductionTraceDiagnostics>()?
        .plan_for_turn(situation.player, situation.turn)?
        .steps
        .iter()
        // 同じ手番に計画を立て直すと追記されるので、新しいものを使う
        .rev()
        .find(|step| match step.decision {
            ProductionDecision::Produced {
                unit_type: planned,
                facility,
                ..
            }
            | ProductionDecision::ProducedImmediateReinforcement {
                unit_type: planned,
                facility,
                ..
            } => planned == unit_type.0 && Cell::from(facility) == *site,
            _ => false,
        })?;
    Some(ProductionReason {
        operation: match step.operation_kind {
            OperationKind::Defense => "防衛",
            OperationKind::Capture => "占領",
            OperationKind::AssaultCapital => "首都の攻略",
        },
        slot: match step.slot_kind {
            SlotKind::Intercept => "迎撃",
            SlotKind::Transport => "輸送",
            SlotKind::Capture => "占領",
            SlotKind::Combat => "戦闘",
        },
        anchor: step.operation_anchor.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_without_a_record_gets_no_invented_reason() {
        assert_eq!(summarize(None, None, None, None), "記録なし");
    }

    #[test]
    fn the_summary_joins_the_recorded_facts() {
        let mission = MissionReason {
            kind: "占領",
            phase: "移動中",
            target: Some(Cell { x: 3, y: 4 }),
        };
        let layer = Some(DecisionLayer::Tactics);
        assert_eq!(
            summarize(layer, Some("担当の拠点へ近づきます"), Some(&mission), None),
            "担当の拠点へ近づきます。任務は占領、目標は (3,4) です。"
        );
        let production = ProductionReason {
            operation: "防衛",
            slot: "迎撃",
            anchor: Cell { x: 0, y: 0 },
        };
        assert_eq!(
            summarize(
                Some(DecisionLayer::Production),
                None,
                None,
                Some(&production)
            ),
            "生産の計画に沿った購入です。防衛のための迎撃です。"
        );
    }
}
