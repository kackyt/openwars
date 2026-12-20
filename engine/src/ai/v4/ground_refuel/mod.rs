//! #117 V4 地上戦闘部隊の給油優先順位と通路確保。
//!
//! 影実行（`OPENWARS_TRACE_GROUND_REFUEL`）は選択命令・乱数・既存AI状態を一切変更しない。
//! 実行モード（既定で自主給油Bを有効化、`OPENWARS_GROUND_REFUEL=A` で無効化可能）で通常Waitを差し替える（`execution`）。
//! 責務は以下のように分離する:
//! - `fuel_path`: 地形ベースの最少燃料経路探索と合法停止先の算出
//! - `demand`: 任務特定、移動前後の燃料余裕、代替戦力・閉塞・野戦補給の評価
//! - `allocator`: 候補拠点の実行可能性判定、優先順位比較、拠点×到着手番の割当
//! - `shadow`: `OPENWARS_TRACE_GROUND_REFUEL` 時の手番計画・ログ出力
//! - `execution`: 実行モードB/Cの通常Wait差し替え

pub(crate) mod allocator;
pub(crate) mod demand;
pub(crate) mod execution;
pub(crate) mod fuel_path;
pub(crate) mod shadow;

#[cfg(test)]
mod tests;

use crate::ai::context::board::BoardUnit;
use crate::ai::squad::{MissionType, SquadManager};
use crate::ai::v4::{artillery_ferry, rolling_plan};
use crate::collections::HashSet;
use crate::components::{PlayerId, UnitStats};
use crate::resources::MovementType;
use bevy_ecs::prelude::Entity;

/// 燃料の余裕（負の値は不足を表す）。符号を保持して不足と余裕ゼロを区別する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct FuelMargin(pub i32);

/// 移動・経路に要する消費燃料（使った移動力＝地形進入コストの合計）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
pub(crate) struct FuelCost(pub u32);

/// 到着や復帰に要する手番数（0は現在位置で達成/到着済み）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize)]
pub(crate) struct TurnCount(pub u32);

/// 盤面のセル座標。
pub(crate) type Cell = (usize, usize);

/// #117 の対象となる自力移動する非砲台の地上戦闘部隊か（兵種・能力だけで判定）。
///
/// - 航空・艦船は対象外
/// - 砲台（移動力1以下かつ間接）は除外、自走砲・ロケットランチャーは対象
/// - 補給輸送車・非戦闘輸送車は除外
/// - 最大燃料が0の兵種は除外
pub(crate) fn is_eligible_ground_combat_stats(stats: &UnitStats) -> bool {
    !matches!(stats.movement_type, MovementType::Air | MovementType::Ship)
        && !artillery_ferry::is_ferried_gun(stats)
        && !artillery_ferry::is_artillery_carrier(stats)
        && !rolling_plan::is_non_combat_transport(stats)
        && stats.max_fuel > 0
}

/// 専任輸送 Squad（`MissionType::Transport`）に所属するエンティティ集合を返す。
pub(crate) fn transport_squad_entities(
    manager: Option<&SquadManager>,
    player: PlayerId,
) -> HashSet<Entity> {
    let mut set = HashSet::default();
    let Some(manager) = manager else {
        return set;
    };
    for squad in manager.squads.iter().filter(|s| {
        s.plan.owner_id == Some(player) && s.plan.mission_type == MissionType::Transport
    }) {
        set.extend(squad.members.iter().copied());
        if let Some(transport) = *squad.transport_entity {
            set.insert(transport);
        }
        set.extend(squad.cargo_entities.iter().copied());
    }
    set
}

/// 盤面上のユニットが #117 の評価対象（自軍・盤上・生存・非搭載・専任輸送外・対象兵種）か。
pub(crate) fn is_eligible_ground_combat_unit(
    unit: &BoardUnit,
    player: PlayerId,
    transport_members: &HashSet<Entity>,
) -> bool {
    unit.owner == player
        && unit.is_deployed()
        && unit.health.is_some_and(|hp| hp > 0)
        && !transport_members.contains(&unit.entity)
        && is_eligible_ground_combat_stats(&unit.stats)
}
