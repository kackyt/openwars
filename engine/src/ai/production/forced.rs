//! 生産の固定（調査用）。`ForcedProduction` を置いた側は、AI 自身の生産判断の代わりに、
//! 指定した購入（対局ログの購入など）だけを手番の終わり（部隊を動かし終えた後）に出す。
//!
//! 分岐シミュレーション（`engine/examples/branch_sim.rs`）で、人間とAIの生産の差を除いて
//! 部隊の動かし方だけを比べるために使う。置かなければ何も変わらない。

use crate::collections::HashSet;
use crate::components::{GridPosition, PlayerId, Property};
use crate::events::ProduceUnitCommand;
use crate::resources::{MatchState, UnitType};
use bevy_ecs::prelude::*;

/// 固定する購入 1 件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForcedPurchase {
    /// 購入する手番（ラウンド）。
    pub turn: u32,
    pub player: PlayerId,
    pub unit_type: UnitType,
    /// 購入した施設。埋まっていれば、同じ側の施設のうち近い所で作る。
    pub site: (usize, usize),
}

/// 生産を固定する側と、まだ出していない購入。
#[derive(Resource, Debug, Default)]
pub struct ForcedProduction {
    pub players: HashSet<PlayerId>,
    pub purchases: Vec<ForcedPurchase>,
}

/// 固定する側なら、この手番に次に出す生産命令（`Some(None)` はこの手番の購入を出し終えた）。
/// 固定しない側は `None`（AI 自身が生産を決める）。指定の施設で作れなければ、同じ側の施設のうち
/// 指定の施設に近い所で作る。どこでも作れない購入は飛ばし、診断行に出す。
pub(crate) fn next_command(
    world: &mut World,
    player: PlayerId,
) -> Option<Option<ProduceUnitCommand>> {
    if !world
        .get_resource::<ForcedProduction>()?
        .players
        .contains(&player)
    {
        return None;
    }
    let turn = world
        .get_resource::<MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    loop {
        let purchase = {
            let mut forced = world.resource_mut::<ForcedProduction>();
            let Some(index) = forced
                .purchases
                .iter()
                .position(|purchase| purchase.player == player && purchase.turn == turn)
            else {
                return Some(None);
            };
            forced.purchases.remove(index)
        };
        let (sx, sy) = purchase.site;
        let mut sites = world
            .query::<(&GridPosition, &Property)>()
            .iter(world)
            .filter(|(_, property)| property.owner_id == Some(player))
            .map(|(position, _)| (position.x, position.y))
            .collect::<Vec<_>>();
        // 指定の施設を先に、残りは近い順
        sites.sort_by_key(|&(x, y)| ((x, y) != (sx, sy), x.abs_diff(sx) + y.abs_diff(sy), x, y));
        let mut reason = String::from("no own facility");
        for (x, y) in sites {
            let command = ProduceUnitCommand {
                player_id: player,
                target_x: x,
                target_y: y,
                unit_type: purchase.unit_type,
            };
            match super::commit::validate_issue(world, &command) {
                Ok(()) => {
                    eprintln!(
                        "FORCED-PURCHASE T{turn} P{} {:?} site=({sx},{sy}) -> ({x},{y})",
                        player.0, purchase.unit_type
                    );
                    return Some(Some(command));
                }
                Err(rejection) => reason = format!("{rejection:?}"),
            }
        }
        eprintln!(
            "FORCED-PURCHASE T{turn} P{} {:?} site=({sx},{sy}) -> failed {reason}",
            player.0, purchase.unit_type
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::GridTopology;
    use crate::resources::master_data::MasterDataRegistry;

    #[test]
    fn unforced_player_decides_its_own_production() {
        let registry = MasterDataRegistry::load().unwrap();
        let (mut world, _) = crate::setup::initialize_world_from_master_data_with_topology(
            &registry,
            "map_1",
            GridTopology::Hex,
        )
        .unwrap();
        // 固定の設定が無ければ、どの側も AI 自身が決める
        assert!(next_command(&mut world, PlayerId(1)).is_none());
        world.insert_resource(ForcedProduction {
            players: [PlayerId(2)].into_iter().collect(),
            purchases: Vec::new(),
        });
        assert!(next_command(&mut world, PlayerId(1)).is_none());
        // 固定する側で、この手番の購入が無ければ何も作らない
        assert!(matches!(next_command(&mut world, PlayerId(2)), Some(None)));
    }

    #[test]
    fn forced_purchase_is_made_at_the_nearest_own_facility_when_its_site_is_unusable() {
        let registry = MasterDataRegistry::load().unwrap();
        let (mut world, _) = crate::setup::initialize_world_from_master_data_with_topology(
            &registry,
            "map_1",
            GridTopology::Hex,
        )
        .unwrap();
        {
            let mut state = world.resource_mut::<MatchState>();
            state.current_turn_number = crate::resources::TurnNumber(3);
            state.active_player_index = crate::resources::PlayerIndex(0);
            state.current_phase = crate::resources::Phase::Main;
        }
        for player in world
            .resource_mut::<crate::resources::Players>()
            .0
            .iter_mut()
        {
            player.funds = 100_000;
        }
        let player = world.resource::<crate::resources::Players>().0[0].id;
        let factory = world
            .query::<(&GridPosition, &Property)>()
            .iter(&world)
            .find(|(_, property)| {
                property.owner_id == Some(player)
                    && property.terrain == crate::resources::Terrain::Factory
            })
            .map(|(position, _)| (position.x, position.y))
            .expect("map_1 に自軍の工場がある");
        // 指定の施設は工場の無いマス（どこにも作れない所）。近くの自軍の施設で作る。
        world.insert_resource(ForcedProduction {
            players: [player].into_iter().collect(),
            purchases: vec![ForcedPurchase {
                turn: 3,
                player,
                unit_type: UnitType::Infantry,
                site: (factory.0 + 40, factory.1),
            }],
        });
        let Some(Some(command)) = next_command(&mut world, player) else {
            panic!("固定の購入を出すはず");
        };
        assert_eq!(command.unit_type, UnitType::Infantry);
        assert!(
            super::super::commit::validate_issue(&mut world, &command).is_ok(),
            "作れる施設を選ぶはず: {command:?}"
        );
        // 出した購入は一覧から消え、この手番の購入はもう無い
        assert!(matches!(next_command(&mut world, player), Some(None)));
    }
}
