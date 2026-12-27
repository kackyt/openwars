use super::super::model::OpeningProductionPolicy;
use super::super::small_map_tests::{input, stats};
use super::super::{
    Arc, GridPosition, PlannedPurchase, ProductionPlanOption, ProductionSlot, UnitType,
    funding_suffices,
};
use super::*;
use crate::collections::HashSet;

const SEARCH_TURNS: u32 = 3;
const SEARCH_FACILITIES: usize = 3;
const BCOPTER_COST: u32 = 7_500;
const RECON_COST: u32 = 4_200;
const DOMINATED_BCOPTER_COST: u32 = 9_000;
const EXPECTED_PRUNED_DOMINATED_OPTIONS: usize = (SEARCH_TURNS as usize) * SEARCH_FACILITIES;
const STANDARD_INITIAL_FUNDS: u32 = 30_000;
const STANDARD_INCOME_PER_TURN: u32 = 10_000;
const STANDARD_HARD_DEADLINE: u32 = 4;
const INTERDICTION_DEADLINE: u32 = 3;
const INFEASIBLE_INITIAL_FUNDS: u32 = 8_000;
const INFEASIBLE_HARD_DEADLINE: u32 = 2;
const ENEMY_INITIAL_HP: u32 = 100;
const SEARCH_BEAM_WIDTH_FOR_TEST: usize = 4;

fn option(x: usize, build_turn: u32, unit_type: UnitType, cost: u32) -> ProductionPlanOption {
    ProductionPlanOption {
        purchase: PlannedPurchase {
            facility: GridPosition { x, y: 0 },
            unit_type,
            build_turn,
            cost,
        },
        stats: stats(unit_type, cost, 6),
        engageable_enemy_indices: vec![0],
        capture_target: None,
        capture_arrival_turn: None,
        capture_completion_turn: None,
        capture_durability: None,
        capture_blocking_enemy_index: None,
    }
}

// 3施設×3手番に、同じ枠で劣後する高額の同兵種を混ぜた入力。
fn searched_input() -> RollingPlanInput {
    let mut input = input();
    input.production_options.clear();
    // 偵察車は安く被弾も無いが与ダメージが攻撃ヘリより低く、相互に支配しない。
    Arc::make_mut(&mut input.damage_chart).insert_damage(UnitType::Recon, UnitType::Infantry, 30);
    for build_turn in 0..SEARCH_TURNS {
        for x in 0..SEARCH_FACILITIES {
            input
                .production_options
                .push(option(x, build_turn, UnitType::Bcopters, BCOPTER_COST));
            input
                .production_options
                .push(option(x, build_turn, UnitType::Recon, RECON_COST));
            input.production_options.push(option(
                x,
                build_turn,
                UnitType::Bcopters,
                DOMINATED_BCOPTER_COST,
            ));
        }
    }
    input.current_funds = STANDARD_INITIAL_FUNDS;
    input.income_per_turn = STANDARD_INCOME_PER_TURN;
    input.hard_deadline = Some(STANDARD_HARD_DEADLINE);
    input.search_beam_width = SEARCH_BEAM_WIDTH_FOR_TEST;
    input
}

/// 選択された購入列が予算・費用集計・生産枠一意性・劣後候補除外の契約を満たすことを検証する。
fn assert_plan_budget_and_slots(input: &RollingPlanInput, plan: &ForcePackagePlan) {
    assert!(
        funding_suffices(input, &plan.purchases),
        "購入列が累積予算を超えている: {:?}",
        plan.purchases
    );
    let cost_sum: u32 = plan.purchases.iter().map(|purchase| purchase.cost).sum();
    assert_eq!(plan.production_cost, cost_sum);
    let mut used_slots = HashSet::default();
    for purchase in &plan.purchases {
        let slot = ProductionSlot {
            facility: purchase.facility,
            build_turn: purchase.build_turn,
        };
        assert!(
            used_slots.insert(slot),
            "同一の生産枠が重複している: {slot:?}"
        );
        assert_ne!(
            purchase.cost, DOMINATED_BCOPTER_COST,
            "同一枠で劣後する高額候補が選ばれている: {purchase:?}"
        );
    }
}

#[test]
fn force_package_standard_beam_search_meets_deadline_and_budget() {
    let input = searched_input();
    let plan = plan_force_package(&input).expect("標準探索の計画");
    assert!(plan.search_truncated);
    assert_eq!(plan.candidates_pruned, EXPECTED_PRUNED_DOMINATED_OPTIONS);
    assert!(plan.feasible);
    assert!(!plan.purchases.is_empty());
    assert!(
        plan.elimination_turn
            .is_some_and(|turn| turn <= STANDARD_HARD_DEADLINE),
        "期限内に敵を排除できること: {:?}",
        plan.elimination_turn
    );
    assert_eq!(plan.target_forecasts.len(), 1);
    assert_eq!(plan.target_forecasts[0].remaining_hp, 0);
    assert_plan_budget_and_slots(&input, &plan);
}

#[test]
fn force_package_interdiction_priority_hits_before_deadline() {
    let mut input = searched_input();
    input.prioritize_deadline_interdiction = true;
    input.interdiction_deadlines = vec![(0, INTERDICTION_DEADLINE)];
    input.deadline_target_index = Some(0);
    let plan = plan_force_package(&input).expect("妨害優先の計画");
    assert!(plan.search_truncated);
    assert_eq!(plan.candidates_pruned, EXPECTED_PRUNED_DOMINATED_OPTIONS);
    assert!(plan.interdiction_contracts_satisfied(&input.interdiction_deadlines));
    assert!(
        plan.interdiction_first_attack_turn()
            .is_some_and(|turn| turn <= INTERDICTION_DEADLINE),
        "妨害期限内に初撃を入れられること: {:?}",
        plan.interdiction_first_attack_turn()
    );
    assert!(!plan.purchases.is_empty());
    assert_plan_budget_and_slots(&input, &plan);
}

#[test]
fn force_package_small_map_ordering_attacks_earliest_and_eliminates() {
    // 施設(2,0)で T0 生産した移動力6・射程1ユニットは available_turn=1、
    // 敵(8,0)までの距離6に対し travel=ceil((6-1)/6)=1 のため、最短初撃ターンは 1+1=2。
    const EARLIEST_SMALL_MAP_FIRST_ATTACK_TURN: u32 = 2;

    let _code_path = crate::ai::code_path::enter(crate::ai::code_path::CodePath::Extended);
    let mut input = searched_input();
    input.opening_policy = OpeningProductionPolicy::SmallMapExpansion;
    let plan = plan_force_package(&input).expect("小規模順位の計画");
    assert!(plan.search_truncated);
    assert_eq!(plan.candidates_pruned, EXPECTED_PRUNED_DOMINATED_OPTIONS);
    assert!(plan.feasible);
    assert!(
        plan.elimination_turn
            .is_some_and(|turn| turn <= STANDARD_HARD_DEADLINE),
        "期限内に敵を排除できること: {:?}",
        plan.elimination_turn
    );
    assert_eq!(
        plan.first_attack_turn,
        Some(EARLIEST_SMALL_MAP_FIRST_ATTACK_TURN)
    );
    assert_eq!(plan.target_forecasts.len(), 1);
    assert_eq!(plan.target_forecasts[0].remaining_hp, 0);
    assert_plan_budget_and_slots(&input, &plan);
}

#[test]
fn force_package_early_returns_evaluate_current_formation_only() {
    let mut no_enemy = searched_input();
    no_enemy.enemies.clear();
    let plan = plan_force_package(&no_enemy).expect("敵なしでも計画を返す");
    assert_eq!(plan.candidates_considered, 1);
    assert!(!plan.search_truncated);
    assert!(plan.purchases.is_empty());
    assert_eq!(plan.production_cost, 0);
    assert!(plan.feasible);
    assert!(plan.target_forecasts.is_empty());

    let mut no_option = searched_input();
    no_option.production_options.clear();
    let plan = plan_force_package(&no_option).expect("生産枠なしでも計画を返す");
    assert_eq!(plan.candidates_considered, 1);
    assert!(!plan.search_truncated);
    assert!(plan.purchases.is_empty());
    assert_eq!(plan.production_cost, 0);
    assert!(!plan.feasible);
    assert_eq!(plan.target_forecasts.len(), 1);
    assert_eq!(plan.target_forecasts[0].remaining_hp, ENEMY_INITIAL_HP);
}

#[test]
fn force_package_infeasible_selection_deploys_best_effort_current_screen() {
    let mut input = searched_input();
    input.current_funds = INFEASIBLE_INITIAL_FUNDS;
    input.income_per_turn = 0;
    input.hard_deadline = Some(INFEASIBLE_HARD_DEADLINE);
    let plan = plan_force_package(&input).expect("実行不能でも最善努力案を返す");
    assert!(!plan.feasible, "最善努力案の補完経路を通る入力であること");
    assert!(!plan.purchases.is_empty());
    assert!(
        plan.purchases
            .iter()
            .any(|purchase| purchase.build_turn == 0),
        "現在の空き枠・現金を寝かせずに購入すること: {:?}",
        plan.purchases
    );
    assert!(plan.production_cost <= input.current_funds);
    assert_eq!(plan.target_forecasts.len(), 1);
    assert!(
        plan.target_forecasts[0].remaining_hp < ENEMY_INITIAL_HP,
        "敵HPを実際に削ること: {:?}",
        plan.target_forecasts[0]
    );
    assert_plan_budget_and_slots(&input, &plan);
}
