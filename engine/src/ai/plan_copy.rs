//! V4 が手番をまたいで持つ計画を、別の World へ写す。
//!
//! 助言が「このまま生産まで進めたら何を買うか」を、使い捨ての盤面で確かめるために使う。
//! 写し忘れた状態があると見込みが実際の判断とずれるので、助言のテスト
//! （`advisor::trial`）で、盤面にある Resource がすべて写ることを確かめる。

use bevy_ecs::prelude::*;

/// `from` にある Resource を複製して `to` へ入れる。無いものは `to` からも除く。
macro_rules! copy_resources {
    ($from:expr, $to:expr; $($resource:ty),+ $(,)?) => {
        $(
            match $from.get_resource::<$resource>() {
                Some(resource) => $to.insert_resource(resource.clone()),
                None => {
                    $to.remove_resource::<$resource>();
                }
            }
        )+
    };
}
pub(crate) use copy_resources;

/// AI の状態をすべて写す。診断だけに使う `WaitProbe` は写さない。
pub(crate) fn copy_ai_state(from: &World, to: &mut World) {
    copy_resources!(from, to;
        super::ai_version::PlayerAiSettings,
        super::code_path::CodePathRegistry,
        super::dead_end_passage::DeadEndPassages,
        super::idle_audit::IdleAuditDiagnostics,
        super::island_campaign::IslandCampaignDiagnostics,
        super::islands::IslandMap,
        super::operation_assignment::UnitOperationRegistry,
        super::planning::decision::AdoptedTurnPortfolio,
        super::production::commit::IssueAudit,
        super::production::turn_state::ProductionTurnState,
        super::runtime::production_queue::AiProductionCommandQueue,
        super::runtime::production_queue::AiProductionCooldown,
        super::runtime::state::AiActionCooldown,
        super::runtime::state::AiTurnProgress,
        super::squad::SquadManager,
        super::strategy_profile::V4StrategyProfileRegistry,
        super::tactics::distance_cache::ActionDistanceCache,
        super::tactics::small_map::squad_executor::V4SquadExecutionCursor,
    );
    super::v4::copy_state(from, to);
}
