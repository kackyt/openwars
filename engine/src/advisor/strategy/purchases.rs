//! 生産の計画。この手番の購入、次の手番以降の予定、貯めている資金、埋まらない不足。

use bevy_ecs::prelude::*;
use serde::Serialize;

use super::super::moves::{Cell, ProposedMove, UnitTypeKey};
use super::super::reason::{ProductionReason, production_of};
use super::{Planned, PurchaseBasis};
use crate::ai::production::demand::UnfilledReason;
use crate::ai::v4::plan_revision::PlanDisposition;
use crate::ai::v4::trace::{ProductionDecision, ProductionPlanTrace, ProductionTraceDiagnostics};
use crate::collections::HashSet;
use crate::components::PlayerId;
use crate::resources::{Players, UnitRegistry, UnitType};

/// 生産の計画。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct ProductionPlan {
    pub basis: PurchaseBasis,
    /// この手番にこれから買う部隊。買う順
    pub now: Vec<Purchase>,
    /// 次の手番以降に買う予定
    pub later: Planned<Vec<LaterPurchase>>,
    /// 後の購入のために取り置く資金
    pub saving: Option<Saving>,
    /// この手番の購入の後に残る資金（G）。取り置く分を含む
    pub funds_left: u32,
    /// この手番に埋まらない不足
    pub unfilled: Vec<UnfilledNeed>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Purchase {
    #[serde(rename = "move")]
    pub mv: ProposedMove,
    pub label: String,
    pub cost: u32,
    /// どの作戦の、どの役割を埋めるか。V4 の記録がなければ None
    pub purpose: Option<ProductionReason>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct LaterPurchase {
    /// 何手番後か。1 が次の自分の手番
    pub turns_ahead: u32,
    pub site: Cell,
    pub unit_type: UnitTypeKey,
    pub label: String,
    pub cost: u32,
    /// 何のための部隊か
    pub operation: &'static str,
    pub anchor: Cell,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Saving {
    pub amount: u32,
    /// 目当ての部隊。V4 の記録がなければ空
    pub unit_types: Vec<UnitTypeKey>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct UnfilledNeed {
    pub operation: &'static str,
    pub anchor: Cell,
    pub slot: &'static str,
    pub amount: u32,
    pub reason: &'static str,
}

/// `produced` は、この手番の購入 `bought` を終えた盤面。計画の記録も購入もなければ None。
pub(super) fn plan(
    produced: &World,
    player: PlayerId,
    turn: u32,
    basis: PurchaseBasis,
    bought: Vec<ProposedMove>,
) -> Option<ProductionPlan> {
    let trace = produced
        .get_resource::<ProductionTraceDiagnostics>()
        .and_then(|traces| traces.plan_for_turn(player, turn));
    if trace.is_none() && bought.is_empty() {
        return None;
    }
    let cost_of = |unit_type: UnitType| {
        produced
            .resource::<UnitRegistry>()
            .get_stats(unit_type)
            .map_or(0, |stats| stats.cost)
    };
    let now = bought
        .into_iter()
        .map(|mv| Purchase {
            label: mv.label(produced),
            cost: match &mv {
                ProposedMove::Produce { unit_type, .. } => cost_of(unit_type.0),
                _ => 0,
            },
            purpose: production_of(produced, player, turn, &mv),
            mv,
        })
        .collect();
    Some(ProductionPlan {
        basis,
        now,
        later: Planned::from_list(trace.map_or_else(Vec::new, |trace| later(produced, trace))),
        saving: trace.and_then(saving),
        funds_left: produced
            .resource::<Players>()
            .0
            .iter()
            .find(|p| p.id == player)
            .map_or(0, |p| p.funds),
        unfilled: trace.map_or_else(Vec::new, unfilled),
    })
}

/// 次の手番以降の予定。早い順。同じ施設と手番の予定が重なるときは、先の作戦のものだけにする。
fn later(produced: &World, trace: &ProductionPlanTrace) -> Vec<LaterPurchase> {
    let mut taken = HashSet::default();
    let mut later: Vec<_> = trace
        .rolling_combat_plans
        .iter()
        .filter(|plan| {
            matches!(
                plan.disposition,
                PlanDisposition::Created | PlanDisposition::Continued | PlanDisposition::Revised
            )
        })
        .flat_map(|plan| plan.purchases.iter().map(move |purchase| (plan, purchase)))
        .filter(|(_, purchase)| {
            purchase.build_turn > 0 && taken.insert((purchase.facility, purchase.build_turn))
        })
        .map(|(plan, purchase)| {
            let site = Cell::from(purchase.facility);
            let unit_type = UnitTypeKey(purchase.unit_type);
            LaterPurchase {
                turns_ahead: purchase.build_turn,
                site,
                unit_type,
                label: ProposedMove::Produce { site, unit_type }.label(produced),
                cost: purchase.cost,
                operation: plan.operation_kind.description(),
                anchor: plan.anchor.into(),
            }
        })
        .collect();
    later.sort_by_key(|purchase| (purchase.turns_ahead, purchase.site.y, purchase.site.x));
    later
}

/// 取り置く資金と、V4 が見送ったか予約した部隊。
fn saving(trace: &ProductionPlanTrace) -> Option<Saving> {
    if trace.reserved_funds == 0 {
        return None;
    }
    let mut unit_types: Vec<UnitTypeKey> = Vec::new();
    for step in &trace.steps {
        if let ProductionDecision::Deferred { unit_type, .. }
        | ProductionDecision::Reserved { unit_type, .. } = step.decision
            && !unit_types.contains(&UnitTypeKey(unit_type))
        {
            unit_types.push(UnitTypeKey(unit_type));
        }
    }
    Some(Saving {
        amount: trace.reserved_funds,
        unit_types,
    })
}

/// 埋まらない不足。島の作戦の購入が引き受けたものは、不足ではないので除く。
fn unfilled(trace: &ProductionPlanTrace) -> Vec<UnfilledNeed> {
    trace
        .unfilled_slots
        .iter()
        .filter(|slot| slot.requirement > 0 && slot.reason != UnfilledReason::CoveredByCampaign)
        .map(|slot| UnfilledNeed {
            operation: slot.operation_kind.description(),
            anchor: slot.anchor.into(),
            slot: slot.slot_kind.description(),
            amount: slot.requirement,
            reason: slot.reason.description(),
        })
        .collect()
}
