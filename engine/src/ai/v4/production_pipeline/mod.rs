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
/// 標準経路の開幕展開で、作戦戦闘計画より先に占領役を確保するために必要な最小敵接触ETA（ターン）。
const OPENING_EXPANSION_MIN_CONTACT_ETA: u32 = 2;
/// 標準経路の中立拠点拡張期に、戦闘枠より先に占領役を確保するために必要な最小空き施設数。
const EXPANSION_CAPTURE_MIN_FREE_FACILITIES: usize = 3;
/// 標準経路の中立拠点拡張期に、1ターンあたり戦闘枠より先に確保する占領役の上限枠数。
const EXPANSION_CAPTURE_SLOTS_PER_TURN: usize = 2;

/// 盤上に自軍部隊がまだ存在しない開幕展開ターンで、防衛作戦や差し迫った接敵・渡海作戦が無いとき、
/// 先攻と同様に占領役を戦闘計画より先に確保すべきかを判定する。
fn should_prioritize_opening_expansion(
    input: &ProductionInputs<'_>,
    state: &ProductionState,
) -> bool {
    input.policy == ProductionPolicy::Standard
        && input.allow_structural_slots
        && input.scan.my_units.is_empty()
        && state.operations.iter().all(|op| {
            op.kind != OperationKind::Defense
                && !op.facts.requires_transport
                && op.facts.enemy_contact_eta >= OPENING_EXPANSION_MIN_CONTACT_ETA
        })
}

/// 中立拠点の取り合いが続いており防衛作戦・渡海作戦が無いターンで、十分な空き施設があるとき、
/// 戦闘枠に全施設・全資金を吸い取られる前に占領役を少数確保すべきかを判定する。
fn should_reserve_expansion_captures(
    input: &ProductionInputs<'_>,
    state: &ProductionState,
) -> bool {
    // 占領役の目標数は既存の BoardScan::capture_unit_need()（中立拠点数と下限値）を基準にし、
    // 終盤に未所有拠点が減っている場面での過剰補充を防ぐため open_properties 数で上限を切る。
    let target_capturers = input
        .scan
        .capture_unit_need()
        .min(input.scan.open_properties.len());
    let own_capturers = input
        .scan
        .my_units
        .iter()
        .filter(|u| u.stats.can_capture)
        .count();
    let needs_capturers = input.scan.neutral_property_count > 0 || own_capturers < target_capturers;
    input.policy == ProductionPolicy::Standard
        && input.allow_structural_slots
        && needs_capturers
        && state
            .operations
            .iter()
            .all(|op| op.kind != OperationKind::Defense && !op.facts.requires_transport)
        && state
            .allocation
            .free_facility_count(input.scan.free_facilities.iter().map(|(pos, _)| pos))
            >= EXPANSION_CAPTURE_MIN_FREE_FACILITIES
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
            allocate_unified_captures_within(input, &mut state, budget, kept_for_front, true);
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
    if should_prioritize_opening_expansion(input, &state) {
        // 後攻の開幕など、自軍ユニット0で敵が遠いターンは、先攻と同様に
        // 占領役を戦闘計画より先に確保して展開の遅れを防ぐ（残額は次ターン以降の主力・航空機へ回す）。
        allocate_capture_slots(input, &mut state, plan_registry, contract_registry, 0);
    } else if should_reserve_expansion_captures(input, &state) {
        // 中立拠点の拡張期・中盤の占領役不足時は、戦闘枠に全施設・全資金を吸い取られる前に一定枠だけ占領役を確保する。
        let free_slots = state
            .allocation
            .free_facility_count(input.scan.free_facilities.iter().map(|(pos, _)| pos));
        let kept_for_combat = free_slots.saturating_sub(EXPANSION_CAPTURE_SLOTS_PER_TURN);
        allocate_capture_slots(
            input,
            &mut state,
            plan_registry,
            contract_registry,
            kept_for_combat,
        );
        if input.policy.reserves_unified_capture() {
            // OP Capture の capture_units == 0 になる中盤ターンでも、空輸機を混ぜずに占領役のみ補う。
            let budget = state.allocation.remaining_funds();
            allocate_unified_captures_within(input, &mut state, budget, kept_for_combat, false);
        }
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
    allocate_unified_captures_within(input, state, budget, 0, true);
}

/// 統合生産の占領役（および `include_transport` が真なら空輸機）を、`budget` 以内で、
/// 空き施設を `kept_facilities` 個残して確保する。
///
/// 前線の編成は作戦ごとの部隊計画を使わないので、計画の予約や予備資金を差し引かずに呼ぶ。
fn allocate_unified_captures_within(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
    budget: u32,
    kept_facilities: usize,
    include_transport: bool,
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
    // 当手番で先行確保済みの購入（占領役・空輸機等）を仮想部隊として反映し、
    // 後段の統合生産評価で同一需要を二重計上しないようにする。
    for planned in &state.commands {
        if let Some((_, stats)) = input
            .scan
            .available_types
            .iter()
            .find(|(ut, _)| *ut == planned.command.unit_type)
        {
            capture_scan.my_units.push(UnitSnapshot {
                entity: None,
                pos: GridPosition {
                    x: planned.command.target_x,
                    y: planned.command.target_y,
                },
                hp: 100,
                stats: stats.clone(),
                free_cargo: stats.max_cargo,
            });
        }
    }
    let (unified, _) = unified_production::plan_unified_production(
        &capture_scan,
        extras,
        input.player_id,
        input.turn,
        input.allow_structural_slots,
        &[],
    );

    // 戦闘枠以外の占領役（および許可時は空輸機）のみを予算内で確保し、施設予約とトレースを記録する
    for purchase in select_unified_capture_purchases(unified, remaining_budget) {
        if !include_transport && purchase.role != SlotKind::Capture {
            continue;
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{ActionCompleted, Ammo, Faction, Fuel, HasMoved, Health};
    use crate::resources::{GridTopology, master_data::MasterDataRegistry};

    fn spawn_unit(world: &mut World, player_id: PlayerId, unit_type: UnitType, x: usize, y: usize) {
        let stats = world
            .resource::<UnitRegistry>()
            .0
            .get(&unit_type)
            .cloned()
            .expect("unit type should exist in registry");
        let fuel = stats.max_fuel;
        let ammo1 = stats.max_ammo1;
        let ammo2 = stats.max_ammo2;
        world.spawn((
            GridPosition { x, y },
            Faction(player_id),
            stats,
            Health {
                current: 100,
                max: 100,
            },
            Fuel {
                current: fuel,
                max: fuel,
            },
            Ammo {
                ammo1,
                ammo2,
                max_ammo1: ammo1,
                max_ammo2: ammo2,
            },
            HasMoved(false),
            ActionCompleted(false),
        ));
    }

    /// map_27 の後攻 R1 相当（先攻が本拠地で生産した遠方の敵 5 体が存在し、自軍ユニット 0 体）の盤面で、
    /// 戦闘計画（Recon等）に邪魔されずに占領役（歩兵）が 4 体確保されること。
    #[test]
    fn opening_expansion_prioritizes_capture_against_distant_enemy() {
        let _code_path =
            crate::ai::code_path::enter(crate::ai::code_path::CodePath::MainCompatible);
        let master = MasterDataRegistry::load().unwrap();
        let (mut world, _) = crate::setup::initialize_world_from_master_data_with_topology(
            &master,
            "map_27",
            GridTopology::Hex,
        )
        .unwrap();
        // 先攻（P1）の R1 開幕生産（工場3＋HQの歩兵4体＋空港の輸送ヘリ1機）を配置して後攻 R1 を再現する
        for (unit_type, x, y) in [
            (UnitType::Infantry, 3, 3),
            (UnitType::Infantry, 4, 4),
            (UnitType::Infantry, 4, 3),
            (UnitType::Infantry, 3, 4),
            (UnitType::TransportHelicopter, 2, 3),
        ] {
            spawn_unit(&mut world, PlayerId(1), unit_type, x, y);
        }
        let queries = board_scan::BoardScanQueries::prepare(&mut world);
        let mut scan = BoardScan::collect(
            &world,
            PlayerId(2),
            None,
            &queries,
            ProductionPolicy::Standard,
        )
        .unwrap();
        scan.funds = 11_000;
        let extras = unified_production::collect_board_extras(&mut world, PlayerId(2));
        let route = AdvancingCapitalRouteEntities::default();
        let input = ProductionInputs {
            policy: ProductionPolicy::Standard,
            scan: &scan,
            player_id: PlayerId(2),
            allow_structural_slots: true,
            committed_combat_assignments: &HashMap::default(),
            advancing_route_entities: &route,
            turn: 1,
            unified_capture_extras: Some(&extras),
        };
        let mut plan_registry = V4RollingPlanRegistry::default();
        let mut contract_registry = plan_contract::PlanContractRegistry::default();
        let (commands, _) =
            plan_production_with_registry(&input, &mut plan_registry, &mut contract_registry);
        let infantry_count = commands
            .iter()
            .filter(|cmd| cmd.command.unit_type == UnitType::Infantry)
            .count();
        let recon_count = commands
            .iter()
            .filter(|cmd| cmd.command.unit_type == UnitType::Recon)
            .count();
        assert!(
            infantry_count >= 4,
            "後攻R1でも地上施設で歩兵4体を確保すること: commands={commands:?}"
        );
        assert_eq!(
            recon_count, 0,
            "後攻R1で戦闘計画のReconに資金を奪われないこと: commands={commands:?}"
        );
    }

    /// 中立拠点の拡張期における占領役優先確保の判定条件を検証する。
    #[test]
    fn expansion_capture_reservation_checks_neutral_defense_and_facilities() {
        let _code_path =
            crate::ai::code_path::enter(crate::ai::code_path::CodePath::MainCompatible);
        let master = MasterDataRegistry::load().unwrap();
        let (mut world, _) = crate::setup::initialize_world_from_master_data_with_topology(
            &master,
            "map_27",
            GridTopology::Hex,
        )
        .unwrap();
        let queries = board_scan::BoardScanQueries::prepare(&mut world);
        let scan = BoardScan::collect(
            &world,
            PlayerId(2),
            None,
            &queries,
            ProductionPolicy::Standard,
        )
        .unwrap();
        let route = AdvancingCapitalRouteEntities::default();
        let plan_registry = V4RollingPlanRegistry::default();
        let mut contract_registry = plan_contract::PlanContractRegistry::default();

        // 中立拠点あり・防衛なし・空き施設3以上なら発動する
        let input = ProductionInputs {
            policy: ProductionPolicy::Standard,
            scan: &scan,
            player_id: PlayerId(2),
            allow_structural_slots: true,
            committed_combat_assignments: &HashMap::default(),
            advancing_route_entities: &route,
            turn: 2,
            unified_capture_extras: None,
        };
        let mut state = prepare_operations(&input, &plan_registry, &mut contract_registry);
        assert!(
            state
                .operations
                .iter()
                .all(|op| op.kind != OperationKind::Defense)
        );
        assert!(should_reserve_expansion_captures(&input, &state));

        // 防衛作戦がある場合は発動しない
        state.operations[0].kind = OperationKind::Defense;
        assert!(!should_reserve_expansion_captures(&input, &state));
        state.operations[0].kind = OperationKind::Capture;

        // 渡海作戦がある場合は発動しない
        state.operations[0].facts.requires_transport = true;
        assert!(!should_reserve_expansion_captures(&input, &state));
        state.operations[0].facts.requires_transport = false;

        // 島嶼キャンペーン予約中（allow_structural_slots == false）は発動しない
        let input_no_structural = ProductionInputs {
            allow_structural_slots: false,
            ..input
        };
        assert!(!should_reserve_expansion_captures(
            &input_no_structural,
            &state
        ));

        // 中立拠点が 0 でも、自軍占領役 < capture_unit_need().min(open_properties.len()) なら発動する
        let mut scan_no_neutral = scan.clone();
        scan_no_neutral.neutral_property_count = 0;
        let input_no_neutral = ProductionInputs {
            scan: &scan_no_neutral,
            ..input
        };
        assert!(should_reserve_expansion_captures(&input_no_neutral, &state));

        // 中立拠点 0 かつ未所有拠点も空なら target_capturers == 0 となり発動しない
        let mut scan_no_open = scan_no_neutral.clone();
        scan_no_open.open_properties.clear();
        let input_no_open = ProductionInputs {
            scan: &scan_no_open,
            ..input
        };
        assert!(!should_reserve_expansion_captures(&input_no_open, &state));

        // 中立拠点 0 で自軍占領役が target_capturers 以上なら発動しない
        let target_capturers = scan_no_neutral
            .capture_unit_need()
            .min(scan_no_neutral.open_properties.len());
        let mut scan_enough_cap = scan_no_neutral.clone();
        let inf_stats = world
            .resource::<UnitRegistry>()
            .0
            .get(&UnitType::Infantry)
            .cloned()
            .unwrap();
        scan_enough_cap.my_units = (0..target_capturers)
            .map(|i| UnitSnapshot {
                entity: None,
                pos: GridPosition { x: i % 8, y: 12 },
                hp: 100,
                stats: inf_stats.clone(),
                free_cargo: 0,
            })
            .collect();
        let input_enough_cap = ProductionInputs {
            scan: &scan_enough_cap,
            ..input
        };
        assert!(!should_reserve_expansion_captures(
            &input_enough_cap,
            &state
        ));

        // 未所有拠点数が capture_unit_need() より少ない終盤は open_properties 数で上限を切る
        let mut scan_late_game = scan_no_neutral.clone();
        scan_late_game.open_properties.truncate(3);
        scan_late_game.my_units = (0..3)
            .map(|i| UnitSnapshot {
                entity: None,
                pos: GridPosition { x: i % 8, y: 12 },
                hp: 100,
                stats: inf_stats.clone(),
                free_cargo: 0,
            })
            .collect();
        let input_late_game = ProductionInputs {
            scan: &scan_late_game,
            ..input
        };
        assert!(!should_reserve_expansion_captures(&input_late_game, &state));

        // 空き施設が 2 以下の場合は発動しない
        let mut scan_few_fac = scan.clone();
        scan_few_fac
            .free_facilities
            .truncate(EXPANSION_CAPTURE_MIN_FREE_FACILITIES - 1);
        let input_few_fac = ProductionInputs {
            scan: &scan_few_fac,
            ..input
        };
        assert!(!should_reserve_expansion_captures(&input_few_fac, &state));
    }

    /// 同じ後攻開幕条件でも、防衛作戦があるか敵が近接している場合は開幕展開優先が発動しないこと。
    #[test]
    fn opening_expansion_does_not_trigger_for_defense_or_immediate_contact() {
        let _code_path =
            crate::ai::code_path::enter(crate::ai::code_path::CodePath::MainCompatible);
        let master = MasterDataRegistry::load().unwrap();
        let (mut world, _) = crate::setup::initialize_world_from_master_data_with_topology(
            &master,
            "map_27",
            GridTopology::Hex,
        )
        .unwrap();
        let queries = board_scan::BoardScanQueries::prepare(&mut world);
        let scan = BoardScan::collect(
            &world,
            PlayerId(2),
            None,
            &queries,
            ProductionPolicy::Standard,
        )
        .unwrap();
        let route = AdvancingCapitalRouteEntities::default();
        let input = ProductionInputs {
            policy: ProductionPolicy::Standard,
            scan: &scan,
            player_id: PlayerId(2),
            allow_structural_slots: true,
            committed_combat_assignments: &HashMap::default(),
            advancing_route_entities: &route,
            turn: 1,
            unified_capture_extras: None,
        };
        let plan_registry = V4RollingPlanRegistry::default();
        let mut contract_registry = plan_contract::PlanContractRegistry::default();
        let mut state = prepare_operations(&input, &plan_registry, &mut contract_registry);
        assert!(!state.operations.is_empty());

        // 敵が遠い初期状態は開幕展開優先の対象
        for op in &mut state.operations {
            op.kind = OperationKind::Capture;
            op.facts.enemy_contact_eta = OPENING_EXPANSION_MIN_CONTACT_ETA;
        }
        assert!(should_prioritize_opening_expansion(&input, &state));

        // 敵が近接（enemy_contact_eta < 2）している場合は発動しない
        state.operations[0].facts.enemy_contact_eta = OPENING_EXPANSION_MIN_CONTACT_ETA - 1;
        assert!(!should_prioritize_opening_expansion(&input, &state));

        // 防衛作戦がある場合は敵が遠くても発動しない
        state.operations[0].facts.enemy_contact_eta = OPENING_EXPANSION_MIN_CONTACT_ETA;
        state.operations[0].kind = OperationKind::Defense;
        assert!(!should_prioritize_opening_expansion(&input, &state));
    }

    /// 先行確保した占領役が後段の統合生産評価へ仮想部隊として反映され、
    /// 同一の未所有拠点に対して占領役が二重購入されないこと。
    #[test]
    fn unified_capture_pass_reflects_previously_reserved_capturers() {
        let _code_path =
            crate::ai::code_path::enter(crate::ai::code_path::CodePath::MainCompatible);
        let master = MasterDataRegistry::load().unwrap();
        let (mut world, _) = crate::setup::initialize_world_from_master_data_with_topology(
            &master,
            "map_27",
            GridTopology::Hex,
        )
        .unwrap();
        let queries = board_scan::BoardScanQueries::prepare(&mut world);
        let mut scan = BoardScan::collect(
            &world,
            PlayerId(2),
            None,
            &queries,
            ProductionPolicy::Standard,
        )
        .unwrap();
        let extras = unified_production::collect_board_extras(&mut world, PlayerId(2));

        // 自軍施設から最も近い未所有拠点 1 つだけを残し、既存自軍部隊は 0 体とする
        let first_fac = scan.free_facilities[0].0;
        let closest_open = *scan
            .open_properties
            .iter()
            .min_by_key(|p| scan.map.distance(first_fac.x, first_fac.y, p.x, p.y))
            .expect("map_27 には未所有拠点が存在する");
        scan.open_properties = vec![closest_open];
        scan.neutral_properties = vec![closest_open];
        scan.neutral_property_count = 1;
        scan.my_units.clear();
        scan.funds = 20_000;
        let free_fac_count = scan.free_facilities.len();
        assert!(free_fac_count >= 2);

        let route = AdvancingCapitalRouteEntities::default();
        let input = ProductionInputs {
            policy: ProductionPolicy::Standard,
            scan: &scan,
            player_id: PlayerId(2),
            allow_structural_slots: true,
            committed_combat_assignments: &HashMap::default(),
            advancing_route_entities: &route,
            turn: 2,
            unified_capture_extras: Some(&extras),
        };
        let plan_registry = V4RollingPlanRegistry::default();
        let mut contract_registry = plan_contract::PlanContractRegistry::default();
        let mut state = prepare_operations(&input, &plan_registry, &mut contract_registry);

        // 1 回目の先行確保では 1 施設だけ使い、単一拠点用の占領役を 1 体購入する
        allocate_unified_captures_within(&input, &mut state, scan.funds, free_fac_count - 1, false);
        let first_pass_caps = state
            .commands
            .iter()
            .filter(|cmd| cmd.role == SlotKind::Capture)
            .count();
        assert_eq!(first_pass_caps, 1);

        // 2 回目（残施設を解放）でも、1 回目の占領役が仮想部隊として反映されるため二重購入しない
        let rem_budget = state.allocation.remaining_funds();
        allocate_unified_captures_within(&input, &mut state, rem_budget, 0, false);
        let second_pass_caps = state
            .commands
            .iter()
            .filter(|cmd| cmd.role == SlotKind::Capture)
            .count();
        assert_eq!(second_pass_caps, 1);
    }
}
