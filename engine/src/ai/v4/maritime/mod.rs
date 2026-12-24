//! V4の海上・航空戦域。
//!
//! 島で隔てられた盤面では、陸上部隊の作戦だけでは戦力が前線へ届かない。
//! このモジュールは次の3つを担う。
//!
//! - [`naval_combat`] — 戦艦の射撃・射撃位置取り・補給帰還（移動後に撃てない間接射撃）。
//! - [`sealift`] — 輸送船・輸送ヘリで、仕事の無い陸塊に取り残された地上部隊を
//!   未所有の拠点や敵の残る陸塊へ運ぶ。
//! - [`carrier`] — 揚陸先で、装甲車に載せた歩兵を拠点の近くへ降ろす。
//! - [`threat`] — 次の敵手番に受ける期待損害（敵が実際に隣接できるかで直接攻撃を数える）。
//! - [`production`] — 運べない地上部隊の買い足しを止め、余った資金で輸送部隊・戦艦・
//!   航空機を補う。
//!
//! 艦船を使うかどうかは [`theater::MaritimeTheater`] が盤面から判定する。港があっても
//! 陸続きで敵が艦船を持たない盤面では艦船を買わない。

pub(crate) mod carrier;
pub(crate) mod foot_pass_roles;
pub(crate) mod force_balance;
pub(crate) mod front;
pub(crate) mod landmass;
pub(crate) mod naval_combat;
pub(crate) mod production;
pub(crate) mod sealift;
pub(crate) mod theater;
pub(crate) mod threat;

#[cfg(test)]
mod foot_pass_tests;
#[cfg(test)]
pub(crate) mod test_support;

pub(crate) use carrier::decide_carrier_drop;
pub(crate) use naval_combat::{NavalDecision, decide_naval_action, decide_naval_first};
pub(crate) use production::{decide_supplementary_production, rejects_ground_purchase};
pub(crate) use sealift::{decide_port_relief, decide_sealift_action, landing_party};

/// 自軍と敵の首都が、歩兵と装甲車だけが渡れる隘路で結ばれている盤面か
/// （[`front::NarrowFront::observe_foot_pass`]）。
pub(crate) fn has_foot_pass(
    world: &mut bevy_ecs::prelude::World,
    player_id: crate::components::PlayerId,
) -> bool {
    let board = crate::ai::context::board::PlayerBoard::observe(world, player_id);
    front::NarrowFront::observe_foot_pass(&board, player_id).is_some()
}
