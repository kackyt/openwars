//! V4生産判断の状態契約。
//!
//! 固定seedのAI対戦を数ターン進め、V4の各手番について「計画した購入案」と
//! 「実際に適用された生産」と「未充足として残した要求」の整合を検証する。
//! 盤面や行動列の一致（golden）ではなく、どの実装でも守るべき不変条件だけを見るため、
//! 戦略変更（S）を入れた後も同じ契約で検証できる。
//!
//! - 1手番の購入案は同じ施設を二度使わず、合計費用が配分開始時の資金を超えない。
//! - 購入案の各費用は兵種の実単価と一致する（別の購入の分を上乗せしない）。
//! - 計画した購入案は、発行直前の検証で取り消されない限り、同じ兵種で生産として適用される。
//! - 候補なし・計画なしで見送った枠は、実在した要求（要求量>0）に対する判断として記録される。
//! - 発行直前の検証で取り消した購入案は、通常の対局では発生しない。

use bevy_ecs::event::EventCursor;
use bevy_ecs::prelude::*;
use engine::ai::ai_version::{AiVersion, PlayerAiSettings};
use engine::ai::execute_ai_turn;
use engine::ai::production::commit::{IssueAudit, IssueRejection};
use engine::ai::production::demand::UnfilledReason;
use engine::ai::v4::operation::{OperationKind, SlotKind};
use engine::ai::v4::trace::{
    ProductionDecision, ProductionPlanTrace, ProductionStepTrace, ProductionTraceDiagnostics,
    UnfilledSlotTrace,
};
use engine::collections::{HashMap, HashSet};
use engine::components::*;
use engine::events::*;
use engine::resources::master_data::MasterDataRegistry;
use engine::resources::*;
/// 1ターン内で許容するAIステップ数の上限（無限ループ検出用）
const MAX_STEPS_PER_TURN: usize = 400;

/// 固定seed・固定AI版でマップを初期化する。
fn new_game(map_name: &str, seed: u64, p1: AiVersion, p2: AiVersion) -> (World, Schedule) {
    let master_data = MasterDataRegistry::load().expect("マスターデータの読み込みに失敗");
    let (mut world, schedule) = engine::setup::initialize_world_from_master_data_with_topology(
        &master_data,
        map_name,
        GridTopology::Hex,
    )
    .expect("ワールド初期化に失敗");
    world.insert_resource(GameRng::new(seed));
    let mut ai_settings = PlayerAiSettings::default();
    ai_settings.set_version(PlayerId(1), p1);
    ai_settings.set_version(PlayerId(2), p2);
    world.insert_resource(ai_settings);
    (world, schedule)
}

/// V4の1手番で観測した計画と実適用。
struct TurnObservation {
    turn: u32,
    player: PlayerId,
    funds_at_start: u32,
    produced: Vec<UnitProducedEvent>,
}

/// 1手番の契約照合結果。無検証すり抜けを防ぐため照合件数も返す。
struct TurnContractReport {
    violations: Vec<String>,
    trace_checked: bool,
    checked_planned_purchases: usize,
    checked_unfilled_slots: usize,
}

/// 1手番をAIに最後まで実行させ、その手番に適用された生産を返す。
fn play_one_turn(
    world: &mut World,
    schedule: &mut Schedule,
    cursor: &mut EventCursor<UnitProducedEvent>,
    active: PlayerId,
) -> Vec<UnitProducedEvent> {
    let mut produced = Vec::new();
    for _ in 0..MAX_STEPS_PER_TURN {
        let action = execute_ai_turn(world, active);
        schedule.run(world);
        produced.extend(
            cursor
                .read(world.resource::<Events<UnitProducedEvent>>())
                .filter(|event| event.player_id == active)
                .cloned(),
        );
        if action.is_none() {
            return produced;
        }
    }
    panic!("P{} がステップ上限を超過", active.0);
}

/// 計画traceと実適用を照合し、契約違反と実際に照合した件数を返す。
fn check_turn_contracts(world: &World, observation: &TurnObservation) -> TurnContractReport {
    let mut violations = Vec::new();
    let context = format!("T{} P{}", observation.turn, observation.player.0);

    // 発行直前の検証による取消は、計画と実盤面の食い違いを意味する。
    if let Some(audit) = world.get_resource::<IssueAudit>()
        && !audit.rejected().is_empty()
    {
        violations.push(format!(
            "{context}: 発行直前に取り消した購入案がある: {:?}",
            audit.rejected()
        ));
    }

    let Some(trace) = world
        .get_resource::<ProductionTraceDiagnostics>()
        .and_then(|diagnostics| diagnostics.by_player.get(&observation.player))
    else {
        // 生産計画を立てなかった手番（島嶼campaign専用生産のみ等）は個別の違反にはしない。
        // ただしシナリオ全体で一度も照合されない状況は呼び出し側の件数検査で失敗させる。
        return TurnContractReport {
            violations,
            trace_checked: false,
            checked_planned_purchases: 0,
            checked_unfilled_slots: 0,
        };
    };

    if trace.funds > observation.funds_at_start {
        violations.push(format!(
            "{context}: 配分開始資金 {} が手番開始時の資金 {} を超える",
            trace.funds, observation.funds_at_start
        ));
    }

    let mut facilities = HashSet::default();
    let mut planned_cost = 0_u32;
    let mut planned_by_type: HashMap<UnitType, u32> = HashMap::default();
    let mut checked_planned_purchases = 0_usize;
    for step in &trace.steps {
        let (unit_type, cost, facility) = match step.decision {
            ProductionDecision::Produced {
                unit_type,
                cost,
                facility,
            }
            | ProductionDecision::ProducedImmediateReinforcement {
                unit_type,
                cost,
                facility,
            } => (unit_type, cost, facility),
            ProductionDecision::Unfilled { .. }
            | ProductionDecision::Deferred { .. }
            | ProductionDecision::Reserved { .. } => continue,
        };
        checked_planned_purchases += 1;
        // 発注する購入額は兵種の実単価でなければならない。砲台と輸送車の組の値段のように、
        // 別の購入の分を上乗せした額を命令へ載せると、合計が二重に数えられる。
        if let Some(stats) = world.resource::<UnitRegistry>().0.get(&unit_type)
            && stats.cost != cost
        {
            violations.push(format!(
                "{context}: {unit_type:?} の購入額 {cost} が実単価 {} と異なる",
                stats.cost
            ));
        }
        if !facilities.insert(facility) {
            violations.push(format!(
                "{context}: 施設 ({},{}) を同じ手番で二度使う購入案",
                facility.x, facility.y
            ));
        }
        planned_cost = planned_cost.saturating_add(cost);
        *planned_by_type.entry(unit_type).or_default() += 1;
    }
    if planned_cost > trace.funds {
        violations.push(format!(
            "{context}: 購入案の合計 {planned_cost} が配分開始資金 {} を超える",
            trace.funds
        ));
    }

    // 計画した購入案は、同じ兵種の生産として適用されている（施設は確定前の最適化で
    // 入れ替わり得るため兵種単位で照合する。campaign専用生産の分だけ実適用が多くてよい）。
    let mut produced_by_type: HashMap<UnitType, u32> = HashMap::default();
    for event in &observation.produced {
        *produced_by_type.entry(event.unit_type).or_default() += 1;
    }
    for (unit_type, planned) in &planned_by_type {
        let produced = produced_by_type.get(unit_type).copied().unwrap_or(0);
        if produced < *planned {
            violations.push(format!(
                "{context}: {unit_type:?} を {planned} 体計画したが適用は {produced} 体"
            ));
        }
    }

    // 候補・計画の不在で見送った枠は、実在した要求に対する判断でなければならない。
    let checked_unfilled_slots = trace.unfilled_slots.len();
    for unfilled in &trace.unfilled_slots {
        let searched = matches!(
            unfilled.reason,
            UnfilledReason::NoCandidate
                | UnfilledReason::NoForcePackage
                | UnfilledReason::NoExecutablePlan
        );
        if searched && unfilled.requirement == 0 {
            violations.push(format!(
                "{context}: 要求0の枠を {:?} で見送った記録: {unfilled:?}",
                unfilled.reason
            ));
        }
    }
    TurnContractReport {
        violations,
        trace_checked: true,
        checked_planned_purchases,
        checked_unfilled_slots,
    }
}

/// 指定ターンまでAI同士を対戦させ、V4手番ごとに契約を検証する。
fn run_contract_scenario(
    map: &str,
    seed: u64,
    p1: AiVersion,
    p2: AiVersion,
    turns: u32,
    require_unfilled: bool,
) {
    let (mut world, mut schedule) = new_game(map, seed, p1, p2);
    let mut cursor = EventCursor::<UnitProducedEvent>::default();
    let mut violations = Vec::new();
    let mut checked_turns = 0_usize;
    let mut traced_turns = 0_usize;
    let mut checked_planned_purchases = 0_usize;
    let mut checked_unfilled_slots = 0_usize;
    loop {
        let (turn, active, game_over) = {
            let ms = world.resource::<MatchState>();
            let players = world.resource::<Players>();
            (
                ms.current_turn_number.0,
                players.0[ms.active_player_index.0].id,
                ms.game_over.is_some(),
            )
        };
        if game_over || turn > turns {
            break;
        }
        let is_v4 = world.resource::<PlayerAiSettings>().get_version(active) == AiVersion::V4;
        let funds_at_start = world
            .resource::<Players>()
            .0
            .iter()
            .find(|player| player.id == active)
            .map_or(0, |player| player.funds);
        if is_v4 {
            // 診断リソースは判断に使われない。手番ごとに空にして当手番分だけを照合する。
            world.remove_resource::<ProductionTraceDiagnostics>();
            world.remove_resource::<IssueAudit>();
        }
        let produced = play_one_turn(&mut world, &mut schedule, &mut cursor, active);
        if is_v4 {
            checked_turns += 1;
            let report = check_turn_contracts(
                &world,
                &TurnObservation {
                    turn,
                    player: active,
                    funds_at_start,
                    produced,
                },
            );
            violations.extend(report.violations);
            if report.trace_checked {
                traced_turns += 1;
            }
            checked_planned_purchases += report.checked_planned_purchases;
            checked_unfilled_slots += report.checked_unfilled_slots;
        }
    }
    assert!(checked_turns > 0, "{map}: V4の手番を一度も検証していない");
    assert!(
        traced_turns > 0,
        "{map}: ProductionTraceDiagnostics が一度も記録されず照合が実行されなかった"
    );
    assert!(
        checked_planned_purchases > 0,
        "{map}: 計画購入案の照合が一度も実行されなかった"
    );
    if require_unfilled {
        assert!(
            checked_unfilled_slots > 0,
            "{map}: 未充足枠の照合が一度も実行されなかった"
        );
    }
    assert!(
        violations.is_empty(),
        "{map} seed={seed}: 生産判断の契約違反\n{}",
        violations.join("\n")
    );
}

#[test]
fn v4_small_map_production_contracts() {
    // 小規模拡張経路（196セル以下）。HEAD実測でT1〜T6の全手番が Produced=5・未充足0のため、
    // 初動と次手番継続（T1〜T2）で計画→実適用の接続を検証する。
    const TURNS: u32 = 2;
    run_contract_scenario("map_1", 1, AiVersion::V4, AiVersion::V200, TURNS, false);
}

#[test]
fn v4_small_map_second_player_production_contracts() {
    // 小規模拡張経路の後手。HEAD実測でT1〜T6の全手番が Produced=3〜5・未充足0のためT1〜T2に絞る。
    const TURNS: u32 = 2;
    run_contract_scenario("map_2", 2, AiVersion::V200, AiVersion::V4, TURNS, false);
}

#[test]
fn v4_standard_map_production_contracts() {
    // 通常経路。HEAD実測でT1〜T2から Produced/Unfilled/Reserved および NoCandidate(4枠) がすべて出るため、
    // 2ターンで未充足枠を含む契約照合を網羅できる。
    const TURNS: u32 = 2;
    run_contract_scenario("map_6", 1, AiVersion::V4, AiVersion::V200, TURNS, true);
}

#[test]
fn v4_standard_map_second_player_production_contracts() {
    // 通常経路の後手。HEAD実測でT1〜T4は Produced=6/ProducedImmediateReinforcement=1・未充足0で、
    // T5の NoCandidate(1枠) は map_6 の T1〜T2 で既に網羅されているためT1〜T2に絞る。
    const TURNS: u32 = 2;
    run_contract_scenario("map_25", 2, AiVersion::V200, AiVersion::V4, TURNS, false);
}

/// 人工入力の契約単体テスト用に最小限のWorldとObservationを組み立てる。
fn synthetic_world(unit_cost: u32) -> World {
    let mut world = World::new();
    let mut units = HashMap::default();
    units.insert(
        UnitType::Infantry,
        UnitStats {
            unit_type: UnitType::Infantry,
            cost: unit_cost,
            max_movement: 3,
            movement_type: MovementType::Infantry,
            max_fuel: 99,
            max_ammo1: 10,
            ammo1_cost: 0,
            max_ammo2: 0,
            ammo2_cost: 0,
            min_range: 1,
            max_range: 1,
            daily_fuel_consumption: 0,
            can_capture: true,
            can_supply: false,
            max_cargo: 0,
            loadable_unit_types: Vec::new(),
        },
    );
    world.insert_resource(UnitRegistry(units));
    world
}

fn produced_step(unit_type: UnitType, cost: u32, facility: GridPosition) -> ProductionStepTrace {
    ProductionStepTrace {
        operation_kind: OperationKind::Capture,
        operation_anchor: facility,
        slot_kind: SlotKind::Capture,
        deficit_before: 1.0,
        deficit_after: 0.0,
        remaining_funds_before: cost,
        decision: ProductionDecision::Produced {
            unit_type,
            cost,
            facility,
        },
    }
}

fn record_trace(world: &mut World, trace: ProductionPlanTrace) {
    let mut diagnostics = ProductionTraceDiagnostics::default();
    diagnostics.record(1, trace);
    world.insert_resource(diagnostics);
}

fn base_observation(player: PlayerId, funds_at_start: u32) -> TurnObservation {
    TurnObservation {
        turn: 1,
        player,
        funds_at_start,
        produced: Vec::new(),
    }
}

fn produced_event(
    player: PlayerId,
    unit_type: UnitType,
    facility: GridPosition,
) -> UnitProducedEvent {
    UnitProducedEvent {
        player_id: player,
        target_x: facility.x,
        target_y: facility.y,
        unit_type,
        entity: Entity::from_raw(1),
    }
}

#[test]
fn contract_check_detects_rejected_issue() {
    let player = PlayerId(1);
    let mut world = synthetic_world(1_000);
    let mut audit = IssueAudit::default();
    audit.record(
        1,
        ProduceUnitCommand {
            player_id: player,
            target_x: 0,
            target_y: 0,
            unit_type: UnitType::Infantry,
        },
        IssueRejection::InsufficientFunds {
            required: 1_000,
            available: 500,
        },
    );
    world.insert_resource(audit);

    let report = check_turn_contracts(&world, &base_observation(player, 500));
    assert!(
        report
            .violations
            .iter()
            .any(|v| v.contains("発行直前に取り消した購入案")),
        "{:?}",
        report.violations
    );
}

#[test]
fn contract_check_detects_trace_funds_exceeding_start_funds() {
    let player = PlayerId(1);
    let mut world = synthetic_world(1_000);
    let trace = ProductionPlanTrace::new(player, 2_000, 1);
    record_trace(&mut world, trace);

    let report = check_turn_contracts(&world, &base_observation(player, 1_000));
    assert!(
        report.violations.iter().any(|v| v.contains("配分開始資金")),
        "{:?}",
        report.violations
    );
}

#[test]
fn contract_check_detects_unit_cost_mismatch() {
    let player = PlayerId(1);
    let facility = GridPosition { x: 1, y: 1 };
    let mut world = synthetic_world(1_000);
    let mut trace = ProductionPlanTrace::new(player, 5_000, 1);
    trace
        .steps
        .push(produced_step(UnitType::Infantry, 1_500, facility));
    record_trace(&mut world, trace);

    let mut observation = base_observation(player, 5_000);
    observation
        .produced
        .push(produced_event(player, UnitType::Infantry, facility));
    let report = check_turn_contracts(&world, &observation);
    assert_eq!(report.checked_planned_purchases, 1);
    assert!(
        report.violations.iter().any(|v| v.contains("実単価")),
        "{:?}",
        report.violations
    );
}

#[test]
fn contract_check_detects_duplicate_facility_usage() {
    let player = PlayerId(1);
    let facility = GridPosition { x: 2, y: 2 };
    let mut world = synthetic_world(1_000);
    let mut trace = ProductionPlanTrace::new(player, 5_000, 1);
    trace
        .steps
        .push(produced_step(UnitType::Infantry, 1_000, facility));
    trace
        .steps
        .push(produced_step(UnitType::Infantry, 1_000, facility));
    record_trace(&mut world, trace);

    let mut observation = base_observation(player, 5_000);
    observation
        .produced
        .push(produced_event(player, UnitType::Infantry, facility));
    observation
        .produced
        .push(produced_event(player, UnitType::Infantry, facility));
    let report = check_turn_contracts(&world, &observation);
    assert_eq!(report.checked_planned_purchases, 2);
    assert!(
        report
            .violations
            .iter()
            .any(|v| v.contains("同じ手番で二度使う")),
        "{:?}",
        report.violations
    );
}

#[test]
fn contract_check_detects_total_cost_over_budget() {
    let player = PlayerId(1);
    let mut world = synthetic_world(1_000);
    let mut trace = ProductionPlanTrace::new(player, 1_500, 2);
    trace.steps.push(produced_step(
        UnitType::Infantry,
        1_000,
        GridPosition { x: 1, y: 0 },
    ));
    trace.steps.push(produced_step(
        UnitType::Infantry,
        1_000,
        GridPosition { x: 2, y: 0 },
    ));
    record_trace(&mut world, trace);

    let mut observation = base_observation(player, 2_000);
    observation.produced.push(produced_event(
        player,
        UnitType::Infantry,
        GridPosition { x: 1, y: 0 },
    ));
    observation.produced.push(produced_event(
        player,
        UnitType::Infantry,
        GridPosition { x: 2, y: 0 },
    ));
    let report = check_turn_contracts(&world, &observation);
    assert!(
        report.violations.iter().any(|v| v.contains("購入案の合計")),
        "{:?}",
        report.violations
    );
}

#[test]
fn contract_check_detects_missing_produced_event() {
    let player = PlayerId(1);
    let facility = GridPosition { x: 3, y: 1 };
    let mut world = synthetic_world(1_000);
    let mut trace = ProductionPlanTrace::new(player, 5_000, 1);
    trace
        .steps
        .push(produced_step(UnitType::Infantry, 1_000, facility));
    record_trace(&mut world, trace);

    let report = check_turn_contracts(&world, &base_observation(player, 5_000));
    assert_eq!(report.checked_planned_purchases, 1);
    assert!(
        report
            .violations
            .iter()
            .any(|v| v.contains("計画したが適用は")),
        "{:?}",
        report.violations
    );
}

#[test]
fn contract_check_detects_zero_requirement_unfilled_slot_for_search_reasons() {
    let player = PlayerId(1);
    for reason in [
        UnfilledReason::NoCandidate,
        UnfilledReason::NoForcePackage,
        UnfilledReason::NoExecutablePlan,
    ] {
        let mut world = synthetic_world(1_000);
        let mut trace = ProductionPlanTrace::new(player, 5_000, 1);
        trace.unfilled_slots.push(UnfilledSlotTrace {
            operation_kind: OperationKind::Capture,
            anchor: GridPosition { x: 0, y: 0 },
            slot_kind: SlotKind::Capture,
            requirement: 0,
            reason,
        });
        record_trace(&mut world, trace);

        let report = check_turn_contracts(&world, &base_observation(player, 5_000));
        assert_eq!(report.checked_unfilled_slots, 1);
        assert!(
            report.violations.iter().any(|v| v.contains("要求0の枠")),
            "reason={reason:?}: {:?}",
            report.violations
        );
    }
}

#[test]
fn contract_check_reports_unchecked_when_trace_is_missing() {
    let player = PlayerId(1);
    let world = synthetic_world(1_000);
    let report = check_turn_contracts(&world, &base_observation(player, 5_000));
    assert!(!report.trace_checked);
    assert_eq!(report.checked_planned_purchases, 0);
    assert_eq!(report.checked_unfilled_slots, 0);
    assert!(report.violations.is_empty());
}
