//! 手番内のユニット行動済みクールダウンと部隊編成済みフラグ。手番境界で破棄する。
use super::production_queue::AiProductionCooldown;
use crate::collections::HashSet;
use crate::components::PlayerId;
use bevy_ecs::prelude::*;

#[derive(Resource, Default, Clone)]
pub struct AiActionCooldown(pub HashSet<Entity>);

/// ターン開始時にAIの冷却リストをクリアするシステム。
pub fn clear_ai_cooldowns_system(
    mut events: MessageReader<crate::events::GamePhaseChangedEvent>,
    action_cooldown: Option<ResMut<AiActionCooldown>>,
    prod_cooldown: Option<ResMut<AiProductionCooldown>>,
) {
    if events.is_empty() {
        return;
    }
    events.clear();

    if let Some(mut ac) = action_cooldown {
        ac.0.clear();
    }
    if let Some(mut pc) = prod_cooldown {
        pc.0.clear();
    }
}

/// 手番の計画だけを捨てる（助言どおりに打たれず、今の盤面から考え直すとき）。
///
/// 分隊・作戦・進軍路など、手番をまたぐ計画と、敵の観測の記録は残す。
pub(crate) fn reset_turn_plan(world: &mut World) {
    world.remove_resource::<AiActionCooldown>();
    world.remove_resource::<AiProductionCooldown>();
    world.remove_resource::<AiTurnProgress>();
    world.remove_resource::<super::production_queue::AiProductionCommandQueue>();
    world.remove_resource::<crate::ai::planning::decision::AdoptedTurnPortfolio>();
    world.remove_resource::<crate::ai::production::turn_state::ProductionTurnState>();
    world.remove_resource::<crate::ai::tactics::distance_cache::ActionDistanceCache>();
    crate::ai::v4::reset_turn_plan(world);
}

#[derive(Resource, Default, Clone)]
pub(crate) struct AiTurnProgress {
    player_id: Option<PlayerId>,
    squads_planned: bool,
}
impl AiTurnProgress {
    pub(crate) fn mark_squads_planned(&mut self, player_id: PlayerId) {
        if self.player_id != Some(player_id) {
            self.clear();
            self.player_id = Some(player_id);
        }
        self.squads_planned = true;
    }
    pub(crate) fn squads_planned(&self, player_id: PlayerId) -> bool {
        self.player_id == Some(player_id) && self.squads_planned
    }
    pub(crate) fn clear(&mut self) {
        self.player_id = None;
        self.squads_planned = false;
    }
}
