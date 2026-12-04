//! 航空部隊の進路を開く陸部隊・間接部隊との連携（試験スイッチ `OPENWARS_V4_AIR_CORRIDOR_COOP=1`、既定オフ）。
//!
//! 爆撃機などの航空部隊は敵の ZOC に隣接するとその場で停止してしまい、目標（敵砲台・重自走砲等）や
//! 外周の迂回ルートへ抜けられなくなる。この層では、目標へ直行できない航空部隊の進路上で ZOC を
//! 張っている敵を、陸部隊または間接部隊の 1 撃確定撃破で先に排除できるなら優先して排除する。
//! 座標・手番・調整定数は使わない。

use super::{UnitView, occupancy, reachable, units};
use crate::ai::command::AiCommand;
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, PlayerId};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{DamageChart, Map, MovementType};
use crate::systems::combat::get_expected_damage;
use bevy_ecs::prelude::*;

pub(crate) fn enabled() -> bool {
    std::env::var("OPENWARS_V4_AIR_CORRIDOR_COOP").as_deref() == Ok("1")
}

/// 選ぶ順: (今手番に目標の隣へ届くようになるか, 目標までの最短距離の縮み, ブロッカー価値, 排除役の安価さ)。
type Key = (bool, u32, u64, std::cmp::Reverse<u32>);

/// 航空部隊の進路を開く陸・間接部隊の 1 手を選ぶ。
pub(crate) fn decide(
    world: &World,
    player: PlayerId,
    skip: &HashSet<Entity>,
    holders: &HashSet<Entity>,
    entrants: &HashMap<Entity, GridPosition>,
) -> Option<(Entity, AiCommand)> {
    let map = world.get_resource::<Map>()?;
    let registry = world.get_resource::<MasterDataRegistry>()?;
    let chart = world.get_resource::<DamageChart>()?;
    let all = units(world, skip);
    let (killer, tile, blocker) = select(map, registry, chart, &all, player, holders, entrants)?;
    Some((
        killer,
        AiCommand::Attack {
            target_pos: tile,
            target_entity: blocker,
        },
    ))
}

/// 航空部隊 `air` にとって 1 ターンあたり正味期待交換価値（VPT）最大の目標を選ぶ。
fn best_air_goal<'a>(
    map: &Map,
    registry: &MasterDataRegistry,
    chart: &DamageChart,
    air: &UnitView,
    foes: &[&'a UnitView],
) -> Option<&'a UnitView> {
    const MEAN_BONUS: u32 = 5;
    foes.iter()
        .copied()
        .filter_map(|foe| {
            let defense = map
                .get_terrain(foe.position.x, foe.position.y)
                .map_or(0, |t| registry.get_terrain_defense_bonus(t));
            let base_dmg = get_expected_damage(
                &air.stats, air.hp, air.ammo, &foe.stats, defense, 1, registry, chart, false,
            );
            if base_dmg == 0 {
                return None;
            }
            let dealt =
                u64::from(foe.stats.cost) * u64::from((base_dmg + MEAN_BONUS).min(foe.hp)) / 100;
            let counter = if foe.stats.min_range <= 1 && foe.stats.max_range >= 1 {
                let c_base = get_expected_damage(
                    &foe.stats, foe.hp, foe.ammo, &air.stats, 0, 1, registry, chart, true,
                );
                if c_base > 0 {
                    u64::from(air.stats.cost) * u64::from((c_base + MEAN_BONUS).min(air.hp)) / 100
                } else {
                    0
                }
            } else {
                0
            };
            let net = dealt.saturating_sub(counter);
            if net == 0 {
                return None;
            }
            let d = map.distance(
                air.position.x,
                air.position.y,
                foe.position.x,
                foe.position.y,
            );
            let turns = d
                .saturating_sub(1)
                .div_ceil(air.stats.max_movement.max(1))
                .max(1);
            Some((net / u64::from(turns), foe))
        })
        .max_by_key(|(vpt, foe)| (*vpt, std::cmp::Reverse(foe.entity.to_bits())))
        .map(|(_, foe)| foe)
}

fn select(
    map: &Map,
    registry: &MasterDataRegistry,
    chart: &DamageChart,
    all: &[UnitView],
    player: PlayerId,
    holders: &HashSet<Entity>,
    entrants: &HashMap<Entity, GridPosition>,
) -> Option<(Entity, GridPosition, Entity)> {
    let board = occupancy(all.iter());
    let foes = all.iter().filter(|u| u.owner != player).collect::<Vec<_>>();
    let airs = all
        .iter()
        .filter(|u| {
            u.owner == player
                && u.available
                && u.stats.movement_type == MovementType::Air
                && !u.stats.can_capture
                && u.stats.min_range <= 1
                && u.hp >= 70
                && (u.stats.max_ammo1 == 0 || u.ammo.0 > 0)
        })
        .collect::<Vec<_>>();
    if airs.is_empty() {
        return None;
    }
    let killers = all
        .iter()
        .filter(|u| {
            u.owner == player
                && u.available
                && u.stats.movement_type != MovementType::Air
                && !holders.contains(&u.entity)
                && !entrants.contains_key(&u.entity)
        })
        .collect::<Vec<_>>();
    if killers.is_empty() {
        return None;
    }

    let mut killer_reach: HashMap<Entity, std::collections::BTreeSet<(usize, usize)>> =
        HashMap::default();
    let defense = |cell: (usize, usize)| {
        map.get_terrain(cell.0, cell.1)
            .map_or(0, |t| registry.get_terrain_defense_bonus(t))
    };

    let mut best: Option<(Key, Entity, GridPosition, Entity)> = None;
    for air in airs {
        let Some(goal) = best_air_goal(map, registry, chart, air, &foes) else {
            continue;
        };
        let air_pos = (air.position.x, air.position.y);
        let goal_adj = map
            .get_adjacent(goal.position.x, goal.position.y)
            .into_iter()
            .filter(|cell| *cell == air_pos || !board.contains_key(cell))
            .collect::<Vec<_>>();
        if goal_adj.is_empty() {
            continue;
        }
        let reach_now = reachable(map, registry, &board, air);
        // すでに今手番で目標の隣に届くなら排除は不要
        if goal_adj.iter().any(|p| reach_now.contains(p)) {
            continue;
        }
        let dist_now = reach_now
            .iter()
            .filter(|&&cell| cell == air_pos || !board.contains_key(&cell))
            .map(|&(x, y)| map.distance(x, y, goal.position.x, goal.position.y))
            .min()
            .unwrap_or(u32::MAX);

        for blocker in &foes {
            if blocker.entity == goal.entity {
                continue;
            }
            if map.distance(air_pos.0, air_pos.1, blocker.position.x, blocker.position.y)
                > air.stats.max_movement + 1
            {
                continue;
            }
            // このブロッカーを 1 撃確定撃破できる排除役を探す
            let mut best_killer: Option<(u32, Entity, GridPosition)> = None;
            for killer in &killers {
                let k_pos = (killer.position.x, killer.position.y);
                if killer.stats.min_range > 1 {
                    let d = map.distance(k_pos.0, k_pos.1, blocker.position.x, blocker.position.y);
                    if d < killer.stats.min_range || d > killer.stats.max_range {
                        continue;
                    }
                    let dmg = get_expected_damage(
                        &killer.stats,
                        killer.hp,
                        killer.ammo,
                        &blocker.stats,
                        defense((blocker.position.x, blocker.position.y)),
                        d,
                        registry,
                        chart,
                        false,
                    );
                    if dmg < blocker.hp {
                        continue;
                    }
                    let cand = (
                        killer.stats.cost,
                        killer.entity,
                        GridPosition {
                            x: k_pos.0,
                            y: k_pos.1,
                        },
                    );
                    if best_killer.as_ref().is_none_or(|(c, _, _)| cand.0 < *c) {
                        best_killer = Some(cand);
                    }
                } else if killer.stats.max_range >= 1 {
                    if super::sure_kill::base(map, registry, chart, killer, blocker) < blocker.hp {
                        continue;
                    }
                    let reach = killer_reach
                        .entry(killer.entity)
                        .or_insert_with(|| reachable(map, registry, &board, killer));
                    let Some(tile) = map
                        .get_adjacent(blocker.position.x, blocker.position.y)
                        .into_iter()
                        .filter(|cell| {
                            *cell == k_pos || (reach.contains(cell) && !board.contains_key(cell))
                        })
                        .max_by_key(|&cell| (defense(cell), std::cmp::Reverse(cell)))
                    else {
                        continue;
                    };
                    let cand = (
                        killer.stats.cost,
                        killer.entity,
                        GridPosition {
                            x: tile.0,
                            y: tile.1,
                        },
                    );
                    if best_killer.as_ref().is_none_or(|(c, _, _)| cand.0 < *c) {
                        best_killer = Some(cand);
                    }
                }
            }
            let Some((killer_cost, killer_entity, tile)) = best_killer else {
                continue;
            };

            let mut without = board.clone();
            without.remove(&(blocker.position.x, blocker.position.y));
            let reach_without = reachable(map, registry, &without, air);
            let reaches_goal_now = goal_adj.iter().any(|p| reach_without.contains(p));
            let dist_without = reach_without
                .iter()
                .filter(|&&cell| cell == air_pos || !without.contains_key(&cell))
                .map(|&(x, y)| map.distance(x, y, goal.position.x, goal.position.y))
                .min()
                .unwrap_or(u32::MAX);
            if !reaches_goal_now && dist_without >= dist_now {
                continue;
            }

            let blocker_val = u64::from(blocker.stats.cost) * u64::from(blocker.hp) / 100;
            let key: Key = (
                reaches_goal_now,
                dist_now.saturating_sub(dist_without),
                blocker_val,
                std::cmp::Reverse(killer_cost),
            );
            if best.as_ref().is_none_or(|(b, _, _, _)| key > *b) {
                best = Some((key, killer_entity, tile, blocker.entity));
            }
        }
    }
    best.map(|(_, killer, tile, blocker)| (killer, tile, blocker))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{ActionCompleted, Ammo, Faction, Fuel, HasMoved, Health, UnitId};
    use crate::resources::master_data::UnitName;
    use crate::resources::{GridTopology, Terrain, UnitType};

    fn fixture() -> World {
        let master = MasterDataRegistry::load().unwrap();
        let (mut world, _) =
            crate::setup::initialize_world_from_master_data(&master, "map_1").unwrap();
        let entities: Vec<Entity> = world.query::<Entity>().iter(&world).collect();
        for entity in entities {
            world.despawn(entity);
        }
        world.insert_resource(Map {
            width: 12,
            height: 12,
            tiles: vec![Terrain::Plains; 144],
            topology: GridTopology::Square,
        });
        world
    }

    fn spawn(
        world: &mut World,
        player: u32,
        kind: UnitType,
        (x, y): (usize, usize),
        hp: u32,
    ) -> Entity {
        let stats = world
            .resource::<MasterDataRegistry>()
            .create_unit_stats(&UnitName(kind.as_str().to_owned()))
            .unwrap();
        let id = UnitId(uuid::Uuid::from_u128(world.entities().len() as u128 + 1000));
        world
            .spawn((
                id,
                Faction(PlayerId(player)),
                GridPosition { x, y },
                Fuel {
                    current: stats.max_fuel,
                    max: stats.max_fuel,
                },
                Ammo {
                    ammo1: stats.max_ammo1,
                    max_ammo1: stats.max_ammo1,
                    ammo2: stats.max_ammo2,
                    max_ammo2: stats.max_ammo2,
                },
                stats,
                Health {
                    current: hp,
                    max: 100,
                },
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id()
    }

    /// 爆撃機の進路上の ZOC を張っている敵を倒すと目標（砲台）へ届くようになるとき、陸部隊で先に排除する。
    #[test]
    fn clears_ground_enemy_whose_zoc_blocks_bomber_corridor() {
        let mut world = fixture();
        // 爆撃機 (1,1) の移動力は 6。砲台 (1,8) の隣 (1,7) まで距離 6 だが、
        // (2,4) の敵歩兵が (1,4) に ZOC を張っているため (1,4) で止まって届かない。
        let _bomber = spawn(&mut world, 2, UnitType::Bomber, (1, 1), 100);
        let _arty = spawn(&mut world, 1, UnitType::Artillery, (1, 8), 100);
        let blocker = spawn(&mut world, 1, UnitType::Infantry, (2, 4), 10);
        let tank = spawn(&mut world, 2, UnitType::Tank, (3, 4), 100);

        let action = decide(
            &world,
            PlayerId(2),
            &HashSet::default(),
            &HashSet::default(),
            &HashMap::default(),
        )
        .expect("ZOCブロッカーを排除すべき");
        assert_eq!(action.0, tank);
        assert!(matches!(
            action.1,
            AiCommand::Attack { target_entity, .. } if target_entity == blocker
        ));
    }

    /// 倒しても爆撃機の到達・目標距離が改善しない敵は排除対象にしない。
    #[test]
    fn skips_enemy_that_does_not_improve_bomber_reach() {
        let mut world = fixture();
        let _bomber = spawn(&mut world, 2, UnitType::Bomber, (1, 1), 100);
        let _arty = spawn(&mut world, 1, UnitType::Artillery, (1, 8), 100);
        // (7,2) の敵は (1,1)->(1,7) の進路に無関係
        let _unrelated = spawn(&mut world, 1, UnitType::Infantry, (7, 2), 10);
        let _tank = spawn(&mut world, 2, UnitType::Tank, (7, 3), 100);

        let action = decide(
            &world,
            PlayerId(2),
            &HashSet::default(),
            &HashSet::default(),
            &HashMap::default(),
        );
        assert!(action.is_none());
    }
}
