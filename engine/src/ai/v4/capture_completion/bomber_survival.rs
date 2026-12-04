use super::{occupancy, reachable, units};
use crate::ai::command::AiCommand;
use crate::ai::pruning::evaluate_attack_exchange;
use crate::ai::tactics::candidates::air_move_preserves_return_fuel;
use crate::ai::tactics::small_map::air_exclusive_expected_loss_value;
use crate::ai::threat::EnemyThreatInfo;
use crate::collections::HashSet;
use crate::components::{Ammo, GridPosition, PlayerId, Property, UnitStats};
use crate::resources::{DamageChart, Map, Terrain, UnitType, master_data::MasterDataRegistry};
use crate::systems::combat::get_attackable_targets_at;
use bevy_ecs::prelude::*;

/// 爆撃機の命令が損失超過なら、同じ盤面で合法な射撃と待機を比較する。
pub(crate) fn protect(
    world: &mut World,
    player: PlayerId,
    actor: Entity,
    original: AiCommand,
) -> AiCommand {
    if std::env::var("OPENWARS_V4_BOMBER_SURVIVAL").as_deref() != Ok("1")
        || !world
            .get::<UnitStats>(actor)
            .is_some_and(|s| s.unit_type == UnitType::Bomber)
    {
        return original;
    }
    let original_target = match &original {
        AiCommand::Attack { target_entity, .. } => Some(*target_entity),
        _ => None,
    };
    let chosen = choose(world, player, actor, original);
    let chosen_target = match &chosen {
        AiCommand::Attack { target_entity, .. } => Some(*target_entity),
        _ => None,
    };
    if original_target != chosen_target {
        super::sure_kill::cancel_finish(world);
    }
    chosen
}

fn choose(world: &mut World, player: PlayerId, actor: Entity, original: AiCommand) -> AiCommand {
    let (position, old_target) = match original {
        AiCommand::Attack {
            target_pos,
            target_entity,
        } => (target_pos, Some(target_entity)),
        AiCommand::Wait { target_pos } => (target_pos, None),
        _ => return original,
    };
    let all = units(world, &HashSet::default());
    let Some(unit) = all
        .iter()
        .find(|u| u.entity == actor && u.owner == player && u.stats.unit_type == UnitType::Bomber)
    else {
        return original;
    };
    // 弾切れ航空機は無傷でも空港へ戻れば再装備できる。
    let needs_ammo = world.get::<Ammo>(actor).is_some_and(|ammo| ammo.ammo1 == 0);
    let map = world.resource::<Map>();
    let registry = world.resource::<MasterDataRegistry>();
    let board = occupancy(all.iter());
    let enemy = all
        .iter()
        .filter(|u| u.owner != player)
        .map(|u| {
            let ammo = world.get::<Ammo>(u.entity);
            EnemyThreatInfo::new(
                u.position,
                u.stats.unit_type,
                u.stats.cost,
                u.hp,
                u.stats.min_range,
                u.stats.max_range,
                u.stats.max_movement,
                ammo.map_or((0, 0), |a| (a.ammo1, a.ammo2)),
            )
        })
        .collect::<Vec<_>>();
    let sites = world
        .iter_entities()
        .filter_map(|e| Some((*e.get::<GridPosition>()?, *e.get::<Property>()?)))
        .map(|(p, property)| (p, property.terrain, property.owner_id))
        .collect::<Vec<_>>();
    let airports = sites
        .iter()
        .filter(|(_, t, o)| *t == Terrain::Airport && *o == Some(player))
        .map(|(p, _, _)| *p)
        .collect::<Vec<_>>();
    let reachable_tiles = reachable(map, registry, &board, unit)
        .into_iter()
        .filter(|&(x, y)| {
            let tile = GridPosition { x, y };
            (tile == unit.position || !board.contains_key(&(x, y)))
                && air_move_preserves_return_fuel(
                    map,
                    &sites,
                    player,
                    &unit.stats,
                    unit.position,
                    tile,
                    unit.fuel,
                )
                && (!super::is_own_production(world, registry, player, x, y)
                    || super::is_own_production(world, registry, player, position.x, position.y)
                    || ((unit.hp < 100 || needs_ammo) && airports.contains(&tile)))
        })
        .collect::<Vec<_>>();

    // 現命令と同じ期待損害を評価して正味が黒字なら、元の戦術判断を維持する。
    let evaluate = |world: &World, tile: GridPosition, target: Option<Entity>| -> Option<i64> {
        let map = world.resource::<Map>();
        let registry = world.resource::<MasterDataRegistry>();
        let chart = world.resource::<DamageChart>();
        let (gain, counter, counter_value, target_pos, damage) = if let Some(target) = target {
            let exchange = evaluate_attack_exchange(world, actor, target, tile, chart)?;
            if exchange.expected_damage == 0 {
                return None;
            }
            (
                exchange.damage_value_dealt,
                exchange.expected_counter_damage,
                exchange.counter_value_received,
                *world.get::<GridPosition>(target)?,
                exchange.expected_damage,
            )
        } else {
            (0, 0, 0, unit.position, 0)
        };
        let hp = unit.hp.saturating_sub(counter);
        let defense = map
            .get_terrain(tile.x, tile.y)
            .map_or(0, |t| registry.get_terrain_defense_bonus(t));
        let loss = air_exclusive_expected_loss_value(
            map,
            registry,
            chart,
            &board,
            &enemy,
            &unit.stats,
            unit.position,
            tile,
            hp,
            defense,
            target_pos,
            damage,
        );
        Some(i64::from(gain) - i64::from(counter_value) - i64::from(loss))
    };
    // 移動・射撃が無効な元命令も、合法な退避に置き換えられるようにする。
    let old_legal = reachable_tiles.contains(&(position.x, position.y))
        && old_target.is_none_or(|target| {
            get_attackable_targets_at(world, actor, position, position == unit.position)
                .contains(&target)
        });
    let old_score = if old_legal {
        evaluate(world, position, old_target).unwrap_or(i64::MIN)
    } else {
        i64::MIN
    };
    let needs_service = needs_ammo || (unit.hp < 100 && old_target.is_none());
    if old_score >= 0 && !needs_service {
        return original;
    }
    let topology = world.resource::<Map>().topology;
    let distance = |tile: GridPosition| {
        airports
            .iter()
            .map(|p| topology.distance((tile.x, tile.y), (p.x, p.y)))
            .min()
            .unwrap_or(0)
    };
    let mut best_score = old_score;
    let mut best_distance = distance(position);
    let mut best = original.clone();
    for (x, y) in reachable_tiles {
        let tile = GridPosition { x, y };
        let mut targets = get_attackable_targets_at(world, actor, tile, tile == unit.position)
            .into_iter()
            .map(Some)
            .collect::<Vec<_>>();
        targets.push(None);
        for target in targets {
            let Some(score) = evaluate(world, tile, target) else {
                continue;
            };
            let return_distance = distance(tile);
            if score > best_score || (score == best_score && return_distance < best_distance) {
                best_score = score;
                best_distance = return_distance;
                best = if let Some(target_entity) = target {
                    AiCommand::Attack {
                        target_pos: tile,
                        target_entity,
                    }
                } else {
                    AiCommand::Wait { target_pos: tile }
                };
            }
        }
    }
    if std::env::var_os("OPENWARS_TRACE_BOMBER_SURVIVAL").is_some() {
        eprintln!(
            "BOMBER_SURVIVAL {:?}",
            serde_json::json!({"origin":[unit.position.x,unit.position.y],"old":format!("{original:?}"),"new":format!("{best:?}"),"old_score":old_score,"score":best_score,"airports":airports.len()})
        );
    }
    best
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{ActionCompleted, Faction, Fuel, HasMoved, Health};
    use crate::resources::{GridTopology, Terrain, UnitType, master_data::UnitName};

    fn fixture() -> World {
        let md = MasterDataRegistry::load().unwrap();
        let (mut world, _) = crate::setup::initialize_world_from_master_data(&md, "map_1").unwrap();
        let entities = world.query::<Entity>().iter(&world).collect::<Vec<_>>();
        for entity in entities {
            world.despawn(entity);
        }
        world.insert_resource(Map {
            width: 8,
            height: 7,
            tiles: vec![Terrain::Plains; 56],
            topology: GridTopology::Square,
        });
        world
    }

    fn unit(world: &mut World, owner: u32, kind: UnitType, (x, y): (usize, usize)) -> Entity {
        let stats = world
            .resource::<MasterDataRegistry>()
            .create_unit_stats(&UnitName(kind.as_str().to_owned()))
            .unwrap();
        world
            .spawn((
                Faction(PlayerId(owner)),
                GridPosition { x, y },
                Health {
                    current: 100,
                    max: 100,
                },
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
                HasMoved(false),
                ActionCompleted(false),
                stats,
            ))
            .id()
    }

    #[test]
    fn bomber_with_empty_bombs_replaces_invalid_attack_with_legal_wait() {
        let mut world = fixture();
        let bomber = unit(&mut world, 2, UnitType::Bomber, (3, 3));
        let target = unit(&mut world, 1, UnitType::Infantry, (4, 3));
        let ammo = world.get_mut::<Ammo>(bomber).unwrap().into_inner();
        ammo.ammo1 = 0;
        ammo.ammo2 = 0;
        let result = choose(
            &mut world,
            PlayerId(2),
            bomber,
            AiCommand::Attack {
                target_pos: GridPosition { x: 3, y: 3 },
                target_entity: target,
            },
        );
        assert!(matches!(result, AiCommand::Wait { .. }));
    }

    #[test]
    fn empty_bomber_moves_to_friendly_airport_even_when_current_wait_is_safe() {
        let mut world = fixture();
        let bomber = unit(&mut world, 2, UnitType::Bomber, (1, 3));
        world.get_mut::<Ammo>(bomber).unwrap().ammo1 = 0;
        let airport = GridPosition { x: 6, y: 3 };
        world.spawn((
            airport,
            Property::new(Terrain::Airport, Some(PlayerId(2)), 20),
        ));
        let result = choose(
            &mut world,
            PlayerId(2),
            bomber,
            AiCommand::Wait {
                target_pos: GridPosition { x: 1, y: 3 },
            },
        );
        assert!(matches!(result, AiCommand::Wait { target_pos } if target_pos == airport));
    }

    #[test]
    fn bomber_rejects_attack_when_missile_can_destroy_it_and_safe_retreat_exists() {
        let mut world = fixture();
        let bomber = unit(&mut world, 2, UnitType::Bomber, (1, 3));
        let target = unit(&mut world, 1, UnitType::Infantry, (3, 3));
        unit(&mut world, 1, UnitType::Missiles, (6, 3));
        world.get_mut::<Health>(bomber).unwrap().current = 25;
        let result = choose(
            &mut world,
            PlayerId(2),
            bomber,
            AiCommand::Attack {
                target_pos: GridPosition { x: 3, y: 2 },
                target_entity: target,
            },
        );
        assert!(matches!(result, AiCommand::Wait { .. }));
    }

    #[test]
    fn bomber_uses_safe_attack_instead_of_retreat_when_it_can_keep_the_target() {
        let mut world = fixture();
        let bomber = unit(&mut world, 2, UnitType::Bomber, (5, 2));
        let target = unit(&mut world, 1, UnitType::HeavySpGun, (4, 3));
        unit(&mut world, 1, UnitType::Missiles, (6, 3));
        let result = choose(
            &mut world,
            PlayerId(2),
            bomber,
            AiCommand::Attack {
                target_pos: GridPosition { x: 3, y: 3 },
                target_entity: target,
            },
        );
        assert!(
            matches!(result, AiCommand::Attack { target_pos, target_entity } if target_pos == GridPosition { x: 5, y: 3 } && target_entity == target),
            "{result:?}"
        );
    }
}
