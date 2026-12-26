//! 生産の準備、既存戦力の帰属、枠配分、即時増援、余剰動員、最終確定。

use crate::ai::v4::capital_route::model::AdvancingCapitalRouteEntities;
use crate::ai::v4::production_entry::select_unified_capture_purchases;
use crate::ai::v4::property_control::PlannedCaptureUnit;
use crate::ai::v4::property_control::next_capture_target;
use crate::ai::v4::*;

#[allow(unused_imports)]
use crate::ai::planning::decision::AdoptedTurnPortfolio;

#[derive(Clone, Copy)]
pub(in crate::ai::v4) struct ProductionInputs<'a> {
    pub(in crate::ai::v4) policy: ProductionPolicy,
    pub(in crate::ai::v4) scan: &'a BoardScan,
    pub(in crate::ai::v4) player_id: PlayerId,
    pub(in crate::ai::v4) allow_structural_slots: bool,
    pub(in crate::ai::v4) committed_combat_assignments:
        &'a HashMap<Entity, deployment::ActiveTargetAssignment>,
    pub(in crate::ai::v4) advancing_route_entities: &'a AdvancingCapitalRouteEntities,
    pub(in crate::ai::v4) turn: u32,
    pub(in crate::ai::v4) unified_capture_extras:
        Option<&'a unified_production::UnifiedBoardExtras>,
}
/// 今回の配分だけで共有する作業状態。永続的な戦略状態はRegistryが所有する。
struct ProductionState {
    ctx: ReachCtx,
    operations: Vec<Operation>,
    ledger: SlotLedger,
    plan_trace: ProductionPlanTrace,
    committed_by_operation: HashMap<usize, HashMap<Entity, deployment::ActiveTargetAssignment>>,
    allocation: AllocationState,
    rolling_plans: HashMap<usize, SelectedPlan>,
    seen_plan_ids: HashSet<plan_revision::PlanId>,
    empty_committed_entities: HashSet<Entity>,
    commands: Vec<PlannedProduction>,
    issued_plan_purchase_cost: u32,
}
pub(in crate::ai::v4) fn plan_production_with_registry(
    input: &ProductionInputs<'_>,
    plan_registry: &mut V4RollingPlanRegistry,
    contract_registry: &mut plan_contract::PlanContractRegistry,
) -> (Vec<PlannedProduction>, ProductionPlanTrace) {
    #[cfg(not(target_arch = "wasm32"))]
    let trace_timing = std::env::var_os("OPENWARS_TRACE_PROD_TIMING").is_some();
    #[cfg(not(target_arch = "wasm32"))]
    let ops_started = std::time::Instant::now();
    let mut state = prepare_operations(input, plan_registry, contract_registry);
    #[cfg(not(target_arch = "wasm32"))]
    let ops_us = ops_started.elapsed().as_micros() as u64;
    if input.policy == ProductionPolicy::Standard
        && front_force::front_force_applies(input, &mut state)
    {
        #[cfg(not(target_arch = "wasm32"))]
        let ff_started = std::time::Instant::now();
        // 地上部隊だけで戦う盤面では、作戦ごとの部隊計画に代えて、主戦場を軸にした
        // 前線の編成で買う。運ぶ手段の無い既存の砲台へ輸送車を付け、占領の需要（作戦の占領枠と
        // 統合生産の占領役）を確保してから、中心の部隊と残りの資金の補充を買い、この手番の砲台へ
        // 輸送車を付ける。部隊計画を使わないので、計画の予約や予備資金は差し引かない。
        allocate_artillery_carriers(input, &mut state);
        // 占領の需要を先に確保する。前線の編成が動けるときだけ空き施設を 1 つ残し、
        // 敵が見えない開幕など前線編成が買えない手番は全施設を占領役へ解放する。
        let kept_for_front = usize::from(front_force::can_allocate_front_force(
            input.scan,
            &state.operations,
        ));
        allocate_capture_slots(
            input,
            &mut state,
            plan_registry,
            contract_registry,
            kept_for_front,
        );
        if input.policy.reserves_unified_capture() {
            let budget = state.allocation.remaining_funds();
            allocate_unified_captures_within(input, &mut state, budget, kept_for_front);
        }
        front_force::allocate_front_force(input, &mut state, plan_registry);
        allocate_artillery_carriers(input, &mut state);
        #[cfg(not(target_arch = "wasm32"))]
        if trace_timing {
            eprintln!(
                "PROD_PIPE P{} T{} mode=front_force ops_us={} ff_us={} ops={}",
                input.player_id.0,
                input.turn,
                ops_us,
                ff_started.elapsed().as_micros(),
                state.operations.len()
            );
        }
        return finalize_turn_production(input, state, plan_registry, None);
    }
    if state.operations.is_empty() {
        allocate_unified_captures(input, &mut state, plan_registry);
        return (state.commands, state.plan_trace);
    }
    assign_committed_combat(input, &mut state);
    plan_selection_trace::record_operations(input, &state, plan_registry);
    let ferries_artillery = input.policy == ProductionPolicy::Standard;
    if ferries_artillery {
        // 運ぶ手段の無い既存の砲台へ、作戦枠より先に補給輸送車を付ける。
        allocate_artillery_carriers(input, &mut state);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let slot_started = std::time::Instant::now();
    allocate_operation_slots(input, &mut state, plan_registry, contract_registry);
    #[cfg(not(target_arch = "wasm32"))]
    let slot_us = slot_started.elapsed().as_micros() as u64;
    if ferries_artillery {
        // この手番に計画が買った砲台へ、残額で補給輸送車を付ける。
        allocate_artillery_carriers(input, &mut state);
    }
    // 作戦の必須枠（砲台・輸送車・主力）を優先したうえで、残った工場と資金から
    // 統合生産の占領役・空輸機を動的に確保する。
    #[cfg(not(target_arch = "wasm32"))]
    let unified_started = std::time::Instant::now();
    allocate_unified_captures(input, &mut state, plan_registry);
    #[cfg(not(target_arch = "wasm32"))]
    let unified_us = unified_started.elapsed().as_micros() as u64;
    let surplus = if input.policy.allocates_surplus() {
        let budget = allocate_immediate_reinforcements(input, &mut state, plan_registry);
        allocate_surplus_mobilization(input, &mut state, &budget);
        Some(budget)
    } else {
        None
    };
    #[cfg(not(target_arch = "wasm32"))]
    if trace_timing {
        eprintln!(
            "PROD_PIPE P{} T{} mode=standard ops_us={} slot_us={} unified_us={} ops={}",
            input.player_id.0,
            input.turn,
            ops_us,
            slot_us,
            unified_us,
            state.operations.len()
        );
    }
    finalize_turn_production(input, state, plan_registry, surplus)
}

fn prepare_operations(
    input: &ProductionInputs<'_>,
    plan_registry: &V4RollingPlanRegistry,
    contract_registry: &mut plan_contract::PlanContractRegistry,
) -> ProductionState {
    let ProductionInputs {
        scan,
        player_id,
        allow_structural_slots,
        ..
    } = *input;

    let mut ctx = ReachCtx::default();
    let active_objectives = plan_registry.active_objectives(player_id);
    let mut operations = operation_builder::build_operations(
        scan,
        &mut ctx,
        &active_objectives,
        player_id,
        input.policy,
    );

    input
        .policy
        .synchronize_contracts(scan, &mut operations, contract_registry);
    let mut plan_trace =
        ProductionPlanTrace::new(player_id, scan.funds, scan.free_facilities.len());

    if operations.is_empty() {
        plan_trace.fallback = true;
        // 作戦に接続されない汎用戦闘生産は行わない。戦力が必要なら、兵站確保・
        // 防衛・首都攻略のいずれかを先にOperationとして成立させる。
    }

    // campaignと切り離した汎用clusterが、固定兵站工程のCombat予算を先取りしない。
    // 防衛を最上位に保ちつつ、Capture同士では兵站工程順、その後に敵接触ETAで並べる。
    operations.sort_by_key(|op| {
        let logistics_rank = scan
            .campaign_objectives
            .iter()
            .find(|objective| objective.anchor == op.anchor)
            .and_then(|objective| objective.logistics_rank)
            .unwrap_or(u32::MAX);
        (
            operation_priority_rank(op, input.policy),
            logistics_rank,
            op.facts.enemy_contact_eta,
        )
    });
    // 要求（op.slots）は配分中に書き換えず、未充足の枠は理由付きで台帳へ記録する。
    let mut ledger = SlotLedger::new();
    if !allow_structural_slots {
        // 占領要員と輸送役は島嶼キャンペーン側で予約済み。余剰予算を同じ役割へ
        // 二重投入せず、観測済みの敵に対する迎撃・護衛・撃破だけへ使う。
        // ただし陸続きの前線はcampaign専用生産の対象外なので、別の渡洋作戦が
        // 同時に予約中でも構造枠を見送ってはならない。
        for (index, operation) in operations.iter().enumerate() {
            if operation.facts.requires_transport {
                ledger.close(index, SlotKind::Capture, UnfilledReason::CoveredByCampaign);
                ledger.close(
                    index,
                    SlotKind::Transport,
                    UnfilledReason::CoveredByCampaign,
                );
            }
        }
    }
    input
        .policy
        .reserve_capital_structure(&operations, &mut ledger);

    plan_trace.operations = operations
        .iter()
        .enumerate()
        .map(|(index, op)| production_operation_trace(op, index, &ledger, input.policy))
        .collect();

    ProductionState {
        ctx,
        operations,
        ledger,
        plan_trace,
        committed_by_operation: HashMap::default(),
        allocation: AllocationState::new(scan.funds),
        rolling_plans: HashMap::default(),
        seen_plan_ids: HashSet::default(),
        empty_committed_entities: HashSet::default(),
        commands: Vec::new(),
        issued_plan_purchase_cost: 0,
    }
}

fn assign_committed_combat(input: &ProductionInputs<'_>, state: &mut ProductionState) {
    let ProductionInputs {
        scan,
        committed_combat_assignments,
        ..
    } = *input;
    let ProductionState {
        operations,
        committed_by_operation,
        ..
    } = state;
    for (&entity, assignment) in committed_combat_assignments {
        let Some(unit) = scan
            .my_units
            .iter()
            .chain(&scan.ferried_units)
            .find(|unit| unit.entity == Some(entity))
        else {
            continue;
        };
        let assigned_operation = operations
            .iter()
            .enumerate()
            .filter(|(_, operation)| {
                assignment.objective.is_some_and(|target| {
                    operation.anchor == target
                        || operation.objective_properties.contains(&target)
                        || operation
                            .reachable_threats
                            .iter()
                            .any(|threat| threat.position == target)
                }) || operation.reachable_threats.iter().any(|threat| {
                    threat
                        .entity
                        .is_some_and(|enemy| assignment.targets.contains(&enemy))
                })
            })
            .min_by_key(|(_, operation)| {
                scan.map.distance(
                    unit.pos.x,
                    unit.pos.y,
                    operation.anchor.x,
                    operation.anchor.y,
                )
            })
            .map(|(index, _)| index);
        if let Some(index) = assigned_operation {
            committed_by_operation
                .entry(index)
                .or_default()
                .insert(entity, assignment.clone());
        }
    }
}

#[derive(Clone, Copy)]
struct SlotRequest {
    op_index: usize,
    slot_kind: SlotKind,
    spendable_funds: u32,
    per_slot_budget: u32,
    operation_kind: OperationKind,
    operation_anchor: GridPosition,
    deficit_before: f32,
    remaining_funds_before: u32,
}

struct SurplusBudget {
    funds: u32,
    unissued_plan_reserve: u32,
    contingency_reserve: u32,
    resolved: HashSet<Entity>,
}

fn finalize_turn_production(
    input: &ProductionInputs<'_>,
    state: ProductionState,
    plan_registry: &mut V4RollingPlanRegistry,
    surplus: Option<SurplusBudget>,
) -> (Vec<PlannedProduction>, ProductionPlanTrace) {
    let ProductionInputs {
        scan,
        player_id,
        turn,
        ..
    } = *input;
    let ProductionState {
        operations,
        ledger,
        mut plan_trace,
        allocation,
        seen_plan_ids,
        mut commands,
        ..
    } = state;
    production_finalize::finalize(
        scan,
        &mut commands,
        &mut plan_trace,
        plan_registry,
        input.policy.optimizes_facilities(),
    );

    plan_selection_trace::record_orders(input, &commands);
    plan_registry.reconcile_unseen_plans(player_id, turn, &seen_plan_ids);
    let remaining_funds = allocation.remaining_funds();
    plan_trace.leftover_funds = remaining_funds;
    plan_trace.unfilled_slots = unfilled_slot_traces(&operations, &ledger);
    plan_trace.demands = production_demand_traces(&operations, &ledger);
    plan_trace.reserved_funds = remaining_funds.min(surplus.map_or_else(
        || {
            let contingency_reserve = operations
                .iter()
                .map(|operation| operation.contingency_reserve_funds)
                .fold(0_u32, u32::saturating_add);
            plan_registry
                .reserved_purchase_cost(player_id)
                .saturating_add(contingency_reserve)
        },
        |budget| {
            budget
                .unissued_plan_reserve
                .saturating_add(budget.contingency_reserve)
        },
    ));
    plan_trace.uncommitted_funds = remaining_funds.saturating_sub(plan_trace.reserved_funds);
    (commands, plan_trace)
}

#[cfg(test)]
pub(in crate::ai::v4) mod test_exports {
    pub(in crate::ai::v4) use super::immediate_combat::{
        ImmediateCombatEngagement, ImmediateCombatOption, immediate_combat_options,
        select_immediate_combat_reinforcement,
    };
    pub(in crate::ai::v4) use super::mobilization::mobilization_role;
    pub(in crate::ai::v4) use crate::ai::v4::candidate::committed_entities_for_operation;
    pub(in crate::ai::v4) use crate::ai::v4::combat_input::combat_plan_input;
    pub(in crate::ai::v4) use crate::ai::v4::operation_builder::{
        build_operation, build_operations, enemy_reinforcement_assessment,
    };
    pub(in crate::ai::v4) use crate::ai::v4::slot_demand::defer_unapproved_capital_structure_for_active_segment;
}
#[cfg(test)]
pub(in crate::ai::v4) fn plan_production(
    scan: &BoardScan,
    player_id: PlayerId,
    allow_structural_slots: bool,
    committed_combat_assignments: &HashMap<Entity, deployment::ActiveTargetAssignment>,
) -> (Vec<PlannedProduction>, ProductionPlanTrace) {
    let route = AdvancingCapitalRouteEntities::default();
    let input = ProductionInputs {
        policy: ProductionPolicy::Standard,
        scan,
        player_id,
        allow_structural_slots,
        committed_combat_assignments,
        advancing_route_entities: &route,
        turn: 0,
        unified_capture_extras: None,
    };
    plan_production_with_registry(
        &input,
        &mut V4RollingPlanRegistry::default(),
        &mut plan_contract::PlanContractRegistry::default(),
    )
}

mod slot_allocation;
use slot_allocation::*;
mod plan_selection_trace;
mod production_ablation;

mod immediate_combat;
use immediate_combat::*;

mod mobilization;
use mobilization::*;

mod artillery_carriers;
use artillery_carriers::*;

mod front_force;

/// 大マップの標準経路で、作戦生産の必須枠（砲台・輸送車・主力）の後に残った工場と資金を使い、
/// 統合生産の占領役・空輸機を動的に確保する。
fn allocate_unified_captures(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
    plan_registry: &V4RollingPlanRegistry,
) {
    if !input.policy.reserves_unified_capture() {
        return;
    }
    // 予備資金や未発行計画の予約コストを差し引いた残余予算を計算する
    let contingency_reserve = state
        .operations
        .iter()
        .map(|operation| operation.contingency_reserve_funds)
        .fold(0_u32, u32::saturating_add);
    let unissued_plan_reserve = plan_registry
        .reserved_purchase_cost(input.player_id)
        .saturating_sub(state.issued_plan_purchase_cost);
    let budget = state
        .allocation
        .spendable_after(unissued_plan_reserve.saturating_add(contingency_reserve));
    allocate_unified_captures_within(input, state, budget, 0);
}

/// 統合生産の占領役・空輸機を、`budget` 以内で、空き施設を `kept_facilities` 個残して確保する。
///
/// 前線の編成は作戦ごとの部隊計画を使わないので、計画の予約や予備資金を差し引かずに呼ぶ。
fn allocate_unified_captures_within(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
    budget: u32,
    kept_facilities: usize,
) {
    let Some(extras) = input.unified_capture_extras else {
        return;
    };
    let mut remaining_budget = budget;
    if remaining_budget == 0 {
        return;
    }

    // 必須枠の確保後に残っている未使用の空き工場を抽出する
    let remaining_facilities = input
        .scan
        .free_facilities
        .iter()
        .filter(|(pos, _)| !state.allocation.is_facility_used(pos))
        .copied()
        .collect::<Vec<_>>();
    if remaining_facilities.len() <= kept_facilities {
        return;
    }
    let mut claimable_facilities = remaining_facilities.len() - kept_facilities;

    // 残余予算と空き工場を反映した一時的な盤面走査情報を作成して統合生産を計画する
    let mut capture_scan = input.scan.clone();
    capture_scan.funds = remaining_budget;
    capture_scan.free_facilities = remaining_facilities;
    let (unified, _) = unified_production::plan_unified_production(
        &capture_scan,
        extras,
        input.player_id,
        input.turn,
        input.allow_structural_slots,
        &[],
    );

    // 戦闘枠以外の占領役・空輸機のみを予算内で確保し、施設予約とトレースを記録する
    for purchase in select_unified_capture_purchases(unified, remaining_budget) {
        if claimable_facilities == 0 {
            break;
        }
        let facility = GridPosition {
            x: purchase.command.target_x,
            y: purchase.command.target_y,
        };
        let remaining_funds_before = state.allocation.remaining_funds();
        if state
            .allocation
            .try_claim(facility, purchase.cost, u32::MAX)
            .is_err()
        {
            continue;
        }
        remaining_budget = remaining_budget.saturating_sub(purchase.cost);
        claimable_facilities -= 1;
        let operation_anchor = purchase
            .deployment
            .as_ref()
            .map_or(facility, |dep| dep.anchor);
        state.plan_trace.steps.push(ProductionStepTrace {
            operation_kind: OperationKind::Capture,
            operation_anchor,
            slot_kind: purchase.role,
            deficit_before: 0.0,
            deficit_after: 0.0,
            remaining_funds_before,
            decision: ProductionDecision::Produced {
                unit_type: purchase.command.unit_type,
                cost: purchase.cost,
                facility,
            },
        });
        state.commands.push(purchase);
    }
}

fn production_operation_trace(
    op: &Operation,
    index: usize,
    ledger: &SlotLedger,
    policy: ProductionPolicy,
) -> ProductionOperationTrace {
    ProductionOperationTrace {
        kind: op.kind,
        anchor: op.anchor,
        objectives: op.objective_properties.clone(),
        slots: effective_slots(op, index, ledger),
        capture_replacement_pending: policy.reports_property_control()
            && op.capture_replacement_pending,
        requires_transport: op.facts.requires_transport,
        enemy_combat_units: op.facts.enemy_combat_units,
        enemy_reinforcement_funds: op.facts.enemy_reinforcement_funds,
        enemy_stress_reinforcement_funds: policy.stress_funds(op),
        contingency_reserve_funds: op.contingency_reserve_funds,
        reinforcement_contingencies: op
            .reinforcement_contingencies
            .iter()
            .map(|contingency| ReinforcementContingencyTrace {
                enemy_type: contingency.enemy_type,
                enemy_contact_turn: contingency.enemy_contact_turn,
                counter_type: contingency.counter_type,
                counter_facility: contingency.counter_facility,
                counter_build_turn: contingency.counter_build_turn,
                counter_contact_turn: contingency.counter_contact_turn,
                attacks_required: contingency.attacks_required,
                reserve_cost: contingency.reserve_cost,
            })
            .collect(),
        deploy_lead_time: op.facts.deploy_lead_time,
    }
}

struct SurplusPurchase {
    candidate: SlotCandidate,
    role: SlotKind,
    purpose: PurchasePurpose<PlanStepRef>,
    deployment: Option<PlannedDeployment>,
    remaining_funds_before: u32,
}
fn record_surplus_purchase(
    operation: &Operation,
    player_id: PlayerId,
    plan_trace: &mut ProductionPlanTrace,
    commands: &mut Vec<PlannedProduction>,
    purchase: SurplusPurchase,
) {
    let SurplusPurchase {
        candidate,
        role,
        purpose,
        deployment,
        remaining_funds_before,
    } = purchase;
    let operation_kind = operation.kind;
    let operation_anchor = operation.anchor;
    plan_trace.steps.push(ProductionStepTrace {
        operation_kind,
        operation_anchor,
        slot_kind: role,
        // これはMust枠を埋める購入ではない。残額で前線圧を足すため、枠不足率は
        // 0のまま記録し、rolling planとの混同を避ける。
        deficit_before: 0.0,
        deficit_after: 0.0,
        remaining_funds_before,
        decision: ProductionDecision::ProducedImmediateReinforcement {
            unit_type: candidate.unit_type,
            cost: candidate.cost,
            facility: candidate.facility,
        },
    });
    commands.push(PlannedProduction {
        command: ProduceUnitCommand {
            player_id,
            target_x: candidate.facility.x,
            target_y: candidate.facility.y,
            unit_type: candidate.unit_type,
        },
        role,
        cost: candidate.cost,
        purpose,
        deployment,
        capture_intent: None,
    });
}
