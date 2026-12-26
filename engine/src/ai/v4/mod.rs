//! V4: 作戦駆動生産 AI。
//!
//! V1〜V3 の生産ロジック（`GamePhase` ごとの理想構成をハードコードし、
//! 構成比の差分で買うものを決める方式）とは完全に分離した独立モジュール。
//!
//! 基本方針:
//! 1. 盤面から「作戦（Operation）」＝獲る／守るべき拠点のまとまりを切り出す
//! 2. 各作戦について、観測量だけから 5 つの枠を逆算する
//!    （占領枠・撃破枠・護衛枠・輸送枠・迎撃枠）
//! 3. 空いている生産枠を、最も不足している枠から順に埋める
//!
//! 「敵を減らす」と「占領する」は別フェーズではなく同一作戦の別枠として
//! 同時に立つため、倒してから占領するのではなく並行して進む。

use crate::ai::v4::board_scan::BoardScan;
use crate::ai::v4::property_control::PlannedCaptureUnit;
use crate::ai::v4::property_control::PropertyControlObjective;

pub(crate) mod air_return;
pub(crate) mod airport_slots;
pub(crate) mod artillery_duel;
pub(crate) mod artillery_ferry;
pub mod campaign_execution;
mod candidate;
mod combat_input;
mod combat_profile;
pub mod deployment;
pub(crate) mod field_resupply;
pub(crate) mod forming_capture;
pub(crate) mod ground_refuel;
pub(crate) mod gun_guard;
pub(crate) mod gun_turn_diag;
pub(crate) mod hold_line;
pub use hold_line::hold_line_diagnostics_for_player;
pub mod logistics_plan;
pub(crate) mod maritime;
mod mission_input;
pub mod operation;
mod operation_builder;
mod operation_selection;
pub mod plan_revision;
mod production_cancellation;
mod production_entry;
pub(crate) mod production_events;
mod production_finalize;
mod production_model;
mod production_pipeline;
pub mod rolling_plan;
pub(crate) mod single_bridge;
mod slot_demand;
pub(crate) mod threat_forecast;
pub mod trace;
mod unified_production;
pub mod victory_roadmap;
use crate::ai::planning::decision::AdoptedTurnPortfolio;
use crate::ai::production::allocation::AllocationState;
use crate::ai::production::commit::{self, PurchasePurpose};
use crate::ai::production::demand::{DemandLedger, EffectiveDemandReason, UnfilledReason};
use crate::ai::production::plan_campaign_with_expansion_denial_reserve;
use crate::ai::production::turn_state::ProductionTurnState;
use crate::ai::squad::{MissionType, SquadId};
use crate::ai::turn_distance::{
    ActionTurnDistanceCache, TerrainConnectivity, calculate_action_distance_to_range,
    calculate_action_distance_to_range_after_leaving_start,
};
use crate::collections::{HashMap, HashSet};
use crate::components::{
    CargoCapacity, Faction, GridPosition, Health, PlayerId, Property, Transporting, UnitStats,
};
use crate::events::ProduceUnitCommand;
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{
    DamageChart, Map, MatchState, MovementType, Players, Terrain, UnitRegistry, UnitType,
};
use crate::systems::movement::{
    OccupantInfo, calculate_reachable_tile_costs, get_valid_movement_cost,
};
use crate::systems::transport::can_unload_from_terrain;
use bevy_ecs::prelude::*;
use operation::{
    AcquisitionMode, MAX_CAPTURE_SLOTS, OperationFacts, OperationKind, OperationSlots,
    RESERVATION_PATIENCE_TURNS, SLOT_PRIORITY, SlotKind, SlotTier, acquisition_mode, derive_slots,
};
use operation_selection::{OperationCandidate, select_operation_candidates};
use plan_revision::{
    ActivePlanObjective, DeploymentExecutionObservation, PlanDisposition, PlanStepRef,
    SelectedPlan, V4RollingPlanRegistry,
};
use rolling_plan::{
    DEFAULT_SEARCH_TURNS, EnemyPlanUnit, FriendlyPlanUnit, OpeningProductionPolicy,
    ProductionAttackProjection, RollingPlanInput, evaluate_fixed_package, plan_force_package,
    production_options,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use trace::{
    CampaignTurnForecastTrace, EnemyProductionForecastTrace, ProductionDecision,
    ProductionDemandTrace, ProductionOperationTrace, ProductionPlanTrace, ProductionStepTrace,
    ProductionTraceDiagnostics, ReinforcementContingencyTrace, RollingCombatPlanTrace,
    RollingPurchaseTrace, RollingTargetTrace, UnfilledSlotTrace, UnitPredictionTrace,
};

use candidate::*;
use operation_builder::*;
pub use production_entry::{decide_production_v4, refresh_route_posture_for_forced_production};
use production_model::*;

use slot_demand::*;

#[cfg(test)]
mod tests;

mod assignment;
pub(crate) mod capture_completion;
pub(crate) mod home_defense;
pub mod plan_contract;
pub mod property_control;
pub(crate) mod strategy_pipeline;

// 盤面snapshot、首都DAG、敵予測は担当moduleが所有し、生産方策は入口で選ぶ。
pub(crate) mod board_scan;
#[allow(unused_imports)]
pub(crate) mod capital_route;
mod enemy_forecast;
mod production_policy;
use production_policy::ProductionPolicy;
#[cfg(test)]
mod production_tests;
#[cfg(test)]
mod test_support;

pub use capital_route::commitment::capital_route_diagnostics_for_player;

#[cfg(test)]
use production_pipeline::plan_production;

/// V4 が 1 手番の間だけ使う計画と「この手番はもう試した」という印を捨てる。
///
/// 生産実績の観測済みの印（`V4ProductionObservationCache`）は、同じ手番に二重に数えない
/// ためのものなので残す。
pub(crate) fn reset_turn_plan(world: &mut World) {
    world.remove_resource::<production_model::V4ProductionTurnPlan>();
    world.remove_resource::<artillery_ferry::ArtilleryFerryIdle>();
    world.remove_resource::<artillery_ferry::FerryDeferred>();
    world.remove_resource::<maritime::sealift::SealiftIdle>();
    world.remove_resource::<air_return::keep_return::HeldAircraft>();
    world.remove_resource::<capture_completion::sure_kill::PendingFinish>();
    world.remove_resource::<home_defense::HomeDefenseRegistry>();
    world.remove_resource::<ground_refuel::shadow::TurnRefuelPlan>();
}

/// V4 の状態をすべて `to` へ写す（[`crate::ai::plan_copy`]）。
pub(crate) fn copy_state(from: &World, to: &mut World) {
    crate::ai::plan_copy::copy_resources!(from, to;
        air_return::keep_return::HeldAircraft,
        artillery_ferry::ArtilleryFerryIdle,
        artillery_ferry::FerryDeferred,
        artillery_ferry::FerryFootPlans,
        artillery_ferry::FerryTerrainCostCache,
        artillery_ferry::GunRouteAssignment,
        campaign_execution::V4CampaignExecutionRegistry,
        capital_route::force_demand::RoutePostureMemory,
        capital_route::model::CapitalRouteNodeOperationRegistry,
        capital_route::model::CapitalRoutePathRegistry,
        capital_route::model::CapitalRouteTopologyRegistry,
        capital_route::model::RouteBreakthroughRegistry,
        capture_completion::line_need::Cache,
        capture_completion::sure_kill::PendingFinish,
        deployment::V4DeploymentRegistry,
        enemy_forecast::EnemyProductionEstimator,
        field_resupply::FieldResupplyAssignments,
        ground_refuel::shadow::TurnRefuelPlan,
        hold_line::planner::InitialHoldSites,
        home_defense::HomeDefenseRegistry,
        logistics_plan::V4LogisticsPlanRegistry,
        maritime::sealift::SealiftIdle,
        maritime::sealift::assault::AssaultPlans,
        plan_contract::PlanContractRegistry,
        plan_revision::V4RollingPlanRegistry,
        production_model::V4ProductionObservationCache,
        production_model::V4ProductionTurnPlan,
        trace::ProductionTraceDiagnostics,
        unified_production::RoleFootPeak,
        victory_roadmap::VictoryRoadmapRegistry,
        victory_roadmap::strategic_selection::RoadmapStrategicCandidateRegistry,
        victory_roadmap::turn_plan::RoadmapTurnPlanRegistry,
    );
}
