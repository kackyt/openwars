//! 判断の記録と V4 の計画から、手の理由と短い文を組み立てる。
//!
//! 記録にない理由は作らない。記録がなければ「記録なし」と返す。

use bevy_ecs::prelude::*;
use serde::Serialize;

use super::detail::{DetailReason, describe, sentence};
use super::moves::{Cell, ProposedMove, UnitTypeKey};
use crate::ai::decision_record::{DecisionLayer, DecisionRecord};
use crate::ai::islands::IslandMap;
use crate::ai::squad::{MissionPhase, MissionType, SquadManager, TransportPhase};
use crate::ai::v4::artillery_ferry::is_ferried_gun;
use crate::ai::v4::campaign_execution::{CampaignProductionRole, V4CampaignExecutionRegistry};
use crate::ai::v4::operation::{OperationKind, SlotKind};
use crate::ai::v4::trace::{
    ProductionDecision, ProductionPlanTrace, ProductionStepTrace, ProductionTraceDiagnostics,
};
use crate::ai::v4::victory_roadmap::VictoryRoadmapRegistry;
use crate::components::{GridPosition, PlayerId};
use crate::resources::{UnitRegistry, UnitType};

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
    /// 何をする部隊か。画面では、作戦と役割の名前の代わりにこれを出す
    pub aim: &'static str,
    /// 戦闘部隊が入る計画で倒そうとしている敵の兵種。分からなければ空
    pub targets: Vec<UnitTypeKey>,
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
    let production = production_of(world, situation.player, situation.turn, mv);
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
///
/// 特別な優先度のない戦術の手は、層の説明がどれも同じ文になる。向かう先を言えるなら、それだけを出す。
fn summarize(
    layer: Option<DecisionLayer>,
    priority: Option<&'static str>,
    mission: Option<&MissionReason>,
    production: Option<&ProductionReason>,
) -> String {
    let Some(layer) = layer else {
        return "記録なし".to_owned();
    };
    let target = mission.and_then(|m| m.target);
    let mut text = match (layer, priority, target) {
        (DecisionLayer::Tactics, None, Some(_)) => String::new(),
        _ => format!("{}。", priority.unwrap_or(layer.description())),
    };
    if let Some(target) = target {
        text += &format!("({},{}) へ向かう動きです。", target.x, target.y);
    }
    if let Some(production) = production {
        text += &format!("{}部隊です。", production.aim);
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
        purpose: operation.purpose.description(),
        anchor: operation.tactical_anchor.into(),
        planned_completion_turn: operation.planned_completion_turn,
        continued: situation.planned_last_turn && operation.created_turn < situation.turn,
    })
}

/// この手番の生産計画から、施設と兵種が一致する購入を引く。
pub(super) fn production_of(
    world: &World,
    player: PlayerId,
    turn: u32,
    mv: &ProposedMove,
) -> Option<ProductionReason> {
    let ProposedMove::Produce { site, unit_type } = mv else {
        return None;
    };
    bought_for_operation(world, player, turn, *site, unit_type.0)
        .or_else(|| bought_for_island(world, player, turn, *site, unit_type.0))
}

/// 前線の作戦の枠を埋める購入。
fn bought_for_operation(
    world: &World,
    player: PlayerId,
    turn: u32,
    site: Cell,
    unit_type: UnitType,
) -> Option<ProductionReason> {
    let trace = world
        .get_resource::<ProductionTraceDiagnostics>()?
        .plan_for_turn(player, turn)?;
    let step = trace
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
            } => planned == unit_type && Cell::from(facility) == site,
            _ => false,
        })?;
    let extra = extra_of(world, step, unit_type);
    let targets = if extra.is_none() && step.slot_kind == SlotKind::Combat {
        targets_of(trace, step, unit_type)
    } else {
        Vec::new()
    };
    Some(ProductionReason {
        operation: step.operation_kind.description(),
        slot: step.slot_kind.description(),
        aim: aim_of(step.operation_kind, step.slot_kind, extra),
        targets,
        anchor: step.operation_anchor.into(),
    })
}

/// 作戦の枠を埋めるのでない買い足し。記録には最優先の作戦が書いてあるだけなので、理由にしない。
#[derive(Clone, Copy)]
enum Extra {
    /// 砲台を運ぶ輸送車
    Carrier,
    /// 主戦場を撃つ砲台
    Gun,
    /// 主戦場への編成と、残った資金の買い足し
    Line,
}

/// 占領役の買い足しは、枠を埋める占領役と目的が同じなので分けない。
fn extra_of(world: &World, step: &ProductionStepTrace, unit_type: UnitType) -> Option<Extra> {
    if !matches!(
        step.decision,
        ProductionDecision::ProducedImmediateReinforcement { .. }
    ) {
        return None;
    }
    match step.slot_kind {
        SlotKind::Transport => Some(Extra::Carrier),
        SlotKind::Combat => {
            let gun = world
                .get_resource::<UnitRegistry>()
                .and_then(|registry| registry.get_stats(unit_type))
                .is_some_and(is_ferried_gun);
            Some(if gun { Extra::Gun } else { Extra::Line })
        }
        SlotKind::Capture | SlotKind::Intercept => None,
    }
}

/// その部隊を買う戦闘計画が、倒そうとしている敵の兵種。今いる敵を先にして、3 つまで。
fn targets_of(
    trace: &ProductionPlanTrace,
    step: &ProductionStepTrace,
    unit_type: UnitType,
) -> Vec<UnitTypeKey> {
    let mut targets: Vec<_> = trace
        .rolling_combat_plans
        .iter()
        .filter(|plan| {
            plan.operation_kind == step.operation_kind
                && plan.anchor == step.operation_anchor
                && plan
                    .purchases
                    .iter()
                    .any(|p| p.build_turn == 0 && p.unit_type == unit_type)
        })
        .flat_map(|plan| &plan.targets)
        .collect();
    targets.sort_by_key(|target| target.available_turn);
    let mut kinds: Vec<UnitTypeKey> = Vec::new();
    for target in targets {
        let kind = UnitTypeKey(target.unit_type);
        if kinds.len() < 3 && !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    kinds
}

/// 島の作戦で発注した部隊。前線の作戦の記録には残らない。
fn bought_for_island(
    world: &World,
    player: PlayerId,
    turn: u32,
    site: Cell,
    unit_type: UnitType,
) -> Option<ProductionReason> {
    let (role, island, mission) = world
        .get_resource::<V4CampaignExecutionRegistry>()?
        .role_of(player, turn, (site.x, site.y), unit_type)?;
    let here = GridPosition {
        x: site.x,
        y: site.y,
    };
    let overseas = world
        .get_resource::<IslandMap>()
        .and_then(|islands| islands.get_island_at(&here))
        .is_some_and(|home| home.id != island);
    let (slot, aim) = match (role, overseas) {
        (CampaignProductionRole::Transport, true) => ("輸送", "離れた陸地へ部隊を運ぶ"),
        (CampaignProductionRole::Transport, false) => ("輸送", "前線へ部隊を運ぶ"),
        (CampaignProductionRole::Capture, true) => ("占領", "離れた陸地の拠点を占領する"),
        (CampaignProductionRole::Capture, false) => ("占領", "拠点を占領する"),
        (CampaignProductionRole::Combat, true) => ("戦闘", "離れた陸地の敵と戦う"),
        (CampaignProductionRole::Combat, false) => ("戦闘", "敵と戦う"),
    };
    Some(ProductionReason {
        operation: "島の作戦",
        slot,
        aim,
        targets: Vec::new(),
        anchor: mission.map_or(site, Cell::from),
    })
}

/// 作戦の中の役割を、何をする部隊かの文にする。
///
/// 作戦の名前だけでは、占領作戦の戦闘役（戦闘ヘリなど）まで「占領のため」になる。
fn aim_of(operation: OperationKind, slot: SlotKind, extra: Option<Extra>) -> &'static str {
    use OperationKind::{AssaultCapital, Capture, Defense};
    match extra {
        Some(Extra::Carrier) => return "砲台を前線へ運ぶ",
        Some(Extra::Gun) => return "前線の後ろから敵を撃つ",
        Some(Extra::Line) => return "前線の戦力を増やす",
        None => {}
    }
    match (slot, operation) {
        (SlotKind::Capture, Capture) => "拠点を占領する",
        // 防衛で数える占領の対象は、敵や中立に渡っている拠点だけ
        (SlotKind::Capture, Defense) => "取られた拠点を取り返す",
        (SlotKind::Capture, AssaultCapital) => "敵の首都を占領する",
        (SlotKind::Combat, Capture) => "占領の邪魔になる敵を倒す",
        (SlotKind::Combat, Defense) => "拠点に迫る敵を倒す",
        (SlotKind::Combat, AssaultCapital) => "敵の首都への道をふさぐ敵を倒す",
        (SlotKind::Transport, Capture) => "占領に向かう部隊を運ぶ",
        (SlotKind::Transport, Defense) => "拠点を取り返す部隊を運ぶ",
        (SlotKind::Transport, AssaultCapital) => "敵の首都へ向かう部隊を運ぶ",
        (SlotKind::Intercept, _) => "ほかの部隊が届かない敵を迎え撃つ",
    }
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
            "担当の拠点へ近づきます。(3,4) へ向かう動きです。"
        );
        // 特別な優先度がなければ、向かう先だけを言う。向かう先もなければ、層の説明を残す
        assert_eq!(
            summarize(layer, None, Some(&mission), None),
            "(3,4) へ向かう動きです。"
        );
        assert_eq!(
            summarize(layer, None, None, None),
            "いまの盤面で、いちばん効果が高い手です。"
        );
        // ほかの層の説明は、手ごとに違うので残す
        assert_eq!(
            summarize(Some(DecisionLayer::SureKill), None, Some(&mission), None),
            "乱数が最小でも倒しきれる攻撃です。(3,4) へ向かう動きです。"
        );
        let production = ProductionReason {
            operation: "占領",
            slot: "戦闘",
            aim: "占領の邪魔になる敵を倒す",
            targets: Vec::new(),
            anchor: Cell { x: 0, y: 0 },
        };
        assert_eq!(
            summarize(
                Some(DecisionLayer::Production),
                None,
                None,
                Some(&production)
            ),
            "生産の計画に沿った購入です。占領の邪魔になる敵を倒す部隊です。"
        );
    }

    /// 作戦の名前だけでなく、その中の役割で説明する。戦闘ヘリを「占領のため」と言わない。
    #[test]
    fn a_purchase_is_explained_by_its_role_in_the_operation() {
        use OperationKind::{AssaultCapital, Capture, Defense};
        for (operation, slot, expected) in [
            (Capture, SlotKind::Capture, "拠点を占領する"),
            (Capture, SlotKind::Combat, "占領の邪魔になる敵を倒す"),
            (Capture, SlotKind::Transport, "占領に向かう部隊を運ぶ"),
            (Defense, SlotKind::Capture, "取られた拠点を取り返す"),
            (Defense, SlotKind::Combat, "拠点に迫る敵を倒す"),
            (AssaultCapital, SlotKind::Capture, "敵の首都を占領する"),
        ] {
            assert_eq!(aim_of(operation, slot, None), expected);
        }
        // 枠を埋めるのでない買い足しは、作戦の欄を理由にしない。記録が最優先の作戦に付くだけ
        for operation in [Capture, Defense, AssaultCapital] {
            for (slot, extra, expected) in [
                (SlotKind::Transport, Extra::Carrier, "砲台を前線へ運ぶ"),
                (SlotKind::Combat, Extra::Gun, "前線の後ろから敵を撃つ"),
                (SlotKind::Combat, Extra::Line, "前線の戦力を増やす"),
            ] {
                assert_eq!(aim_of(operation, slot, Some(extra)), expected);
            }
        }
    }
}
