//! 小規模Squad編成の採用・占領順序方策。

use super::{
    CapturePlanningContext, GridPosition, PlayerId, Property, SquadManager, Terrain, World,
    is_terrain_reachable,
};
use crate::components::EntityId;
pub(super) fn adopt_portfolio(
    world: &mut World,
    player: PlayerId,
    manager: &SquadManager,
    portfolio: &crate::ai::island_campaign::IslandCampaignPortfolio,
    is_v4: bool,
) -> crate::ai::island_campaign::IslandCampaignPortfolio {
    if !is_v4 {
        return portfolio.clone();
    }
    let turn = world
        .get_resource::<crate::resources::MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    crate::ai::v4::strategy_pipeline::portfolio_for_squads(
        world,
        player,
        turn,
        portfolio.clone(),
        manager,
    )
}

/// 小規模マップでは、陣地線の敵陣側（`line.home` に含まれない側）の物件を占領候補から外す。
pub(super) fn filter_small_map_capture_targets(
    world: &World,
    player: PlayerId,
    targets: &mut Vec<GridPosition>,
    context: &CapturePlanningContext<'_>,
) {
    if crate::ai::strategy_profile::current_profile(world, player)
        != crate::ai::strategy_profile::V4StrategyProfile::SmallMapExpansion
    {
        return;
    }
    if let Some(line) = world
        .get_resource::<crate::ai::v4::hold_line::planner::InitialHoldSites>()
        .and_then(|sites| sites.line_for(player, context.map, context.registry))
    {
        targets.retain(|pos| line.home.contains(pos));
    }
}

/// 陣地線の自陣側にある前線都市集合を返す。
pub(crate) fn home_front_cities(
    world: &World,
    player: PlayerId,
    map: &crate::resources::Map,
    registry: &crate::resources::master_data::MasterDataRegistry,
) -> crate::collections::HashSet<GridPosition> {
    let mut city_positions = Vec::new();
    for entity in world.iter_entities() {
        if let (Some(pos), Some(property)) =
            (entity.get::<GridPosition>(), entity.get::<Property>())
            && property.terrain == Terrain::City
        {
            city_positions.push(*pos);
        }
    }
    let Some(line) = world
        .get_resource::<crate::ai::v4::hold_line::planner::InitialHoldSites>()
        .and_then(|sites| sites.line_for(player, map, registry))
    else {
        return Default::default();
    };
    let cities = city_positions
        .into_iter()
        .filter_map(|pos| {
            if !line.home.contains(&pos) {
                return None;
            }
            let distance = line
                .cells
                .iter()
                .map(|cell| map.distance(pos.x, pos.y, cell.x, cell.y))
                .min()?;
            Some((pos, distance))
        })
        .collect::<Vec<_>>();
    front_cities(&cities)
}

/// 小規模マップの占領目標順: 自首都から遠い順（同点は敵首都に近い順）。
/// 小規模プロファイルでない場合は通常の順序を使う。
pub(super) fn sort_small_map_capture_targets(
    world: &mut World,
    player: PlayerId,
    targets: &mut [GridPosition],
    context: &CapturePlanningContext<'_>,
) {
    if crate::ai::strategy_profile::current_profile(world, player)
        != crate::ai::strategy_profile::V4StrategyProfile::SmallMapExpansion
    {
        super::formation::sort_capture_targets_by_nearest_infantry(targets, context);
        return;
    }
    let front_cities = home_front_cities(world, player, context.map, context.registry);
    if !front_cities.is_empty() {
        sort_capture_targets_front_first(targets, &front_cities, |target| {
            context
                .infantry
                .iter()
                .map(|(_, pos, _)| context.map.distance(pos.x, pos.y, target.x, target.y) as usize)
                .min()
                .unwrap_or(usize::MAX)
        });
        return;
    }
    let enemy_capital = {
        let mut properties = world.query::<(&GridPosition, &Property)>();
        properties.iter(world).find_map(|(position, property)| {
            (property.terrain == Terrain::Capital
                && property.owner_id != Some(player)
                && property.owner_id.is_some())
            .then_some(*position)
        })
    };
    // 小規模かつ自首都なしでは従来どおり入力順を保つ。通常sortへ戻さない。
    let Some(capital) = context.capital else {
        return;
    };
    targets.sort_unstable_by_key(|target| {
        let distance = context
            .map
            .distance(capital.x, capital.y, target.x, target.y);
        let enemy_distance = enemy_capital
            .map(|enemy| context.map.distance(enemy.x, enemy.y, target.x, target.y))
            .unwrap_or(0);
        (
            std::cmp::Reverse(distance),
            enemy_distance,
            target.y,
            target.x,
        )
    });
}

/// 小規模マップの占領要員: 同島で到達できる歩兵のうち、目標に最も近いもの。
pub(super) fn select_nearest_capture_infantry(
    context: &CapturePlanningContext<'_>,
    island: crate::ai::islands::IslandId,
    target: &GridPosition,
) -> Option<usize> {
    context
        .infantry
        .iter()
        .enumerate()
        .filter(|(_, (_, position, stats))| {
            context
                .island_map
                .get_island_at(position)
                .is_some_and(|candidate| candidate.id == island)
                && is_terrain_reachable(
                    context.map,
                    context.registry,
                    (position.x, position.y),
                    (target.x, target.y),
                    stats.movement_type,
                )
        })
        .min_by_key(|(_, (entity, position, _))| {
            (
                context
                    .map
                    .distance(position.x, position.y, target.x, target.y),
                entity.id_bits(),
            )
        })
        .map(|(index, _)| index)
}

/// ゲームの戦略状況に基づいて、自動的に部隊の構築と新規メンバーの割り当てを行います。
pub(crate) fn plan_squads(world: &mut World, perspective_player: PlayerId) {
    super::formation::plan_squads_with_policy(
        world,
        perspective_player,
        super::formation::PlanningPolicy::SmallMap,
    );
}

/// 自陣側で陣地線に最も近い距離にある都市（前線都市）の集合を返す。
/// 所有・未所有を問わずに最小距離を決めることで、未占領の間も前線都市だけを選べる。
fn front_cities(cities: &[(GridPosition, u32)]) -> crate::collections::HashSet<GridPosition> {
    let Some(nearest) = cities.iter().map(|(_, distance)| *distance).min() else {
        return crate::collections::HashSet::default();
    };
    cities
        .iter()
        .filter(|(_, distance)| *distance == nearest)
        .map(|(pos, _)| *pos)
        .collect()
}

/// 小規模マップの占領目標順: 前線都市を先に並べ、それぞれ最寄りの歩兵が近い順に並べる。
fn sort_capture_targets_front_first(
    targets: &mut [GridPosition],
    front_cities: &crate::collections::HashSet<GridPosition>,
    nearest_infantry_distance: impl Fn(GridPosition) -> usize,
) {
    targets.sort_unstable_by_key(|target| {
        (
            !front_cities.contains(target),
            nearest_infantry_distance(*target),
            target.y,
            target.x,
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(x: usize, y: usize) -> GridPosition {
        GridPosition { x, y }
    }

    #[test]
    fn 前線都市を先に並べその中を最寄り歩兵の距離順にする() {
        // y=5 が前線都市（距離2）、y=3 が後方都市（距離4）。歩兵は中央 (5,4) 付近にいる想定。
        let front = front_cities(&[
            (cell(1, 5), 2),
            (cell(5, 5), 2),
            (cell(9, 5), 2),
            (cell(5, 3), 4),
        ]);
        assert!(front.contains(&cell(1, 5)));
        assert!(front.contains(&cell(5, 5)));
        assert!(front.contains(&cell(9, 5)));
        assert!(!front.contains(&cell(5, 3)));

        let mut targets = vec![cell(5, 3), cell(9, 5), cell(1, 5), cell(5, 5)];
        let infantry = cell(5, 4);
        sort_capture_targets_front_first(&mut targets, &front, |target| {
            infantry.x.abs_diff(target.x) + infantry.y.abs_diff(target.y)
        });
        // 後方都市 (5,3) は歩兵に近くても前線都市より後ろ。前線都市の中では中央 (5,5) が先頭。
        assert_eq!(targets[0], cell(5, 5));
        assert_eq!(targets[3], cell(5, 3));
    }
}
