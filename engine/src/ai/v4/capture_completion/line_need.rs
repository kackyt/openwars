//! 陣地線のマスを守る必要があるか。
//!
//! 陣地線のマスを守る必要があるのは、そのマスを空けたら次の敵手番に敵の地上部隊が入れるときだけ。
//! 人間戦では、森は攻撃する位置として使われ（森へ入る手の8割は攻撃）、守る必要のない森に
//! 待機だけで入る手は少ない。人間が陣地線を手放したのは、森の自軍を全部どけても敵が森にも
//! 自陣にも届かない手番（T13）だけ。V4 は、空けても敵が入れないマスにも待機で部隊を入れていた。
//!
//! - 自軍がいるマスは、その部隊をどけた盤面で敵の到達を求める（今の盤面では自軍のマスに敵は入れない）。
//! - 空いたマスは、今の盤面で敵の到達を求める。敵がいるマスは対象にしない。
//! - 空中部隊は陣地線で止められないので数えない。敵が次の手番に生産する部隊は動けないので、盤面の部隊だけを見る。
//! - 1手ごとにその時点の盤面で判定するので、攻撃で敵を倒した後は、倒した敵の分だけ守るマスが減る。
//! - 座標・手番・調整定数は使わない。

use super::{UnitView, occupancy, units};
use crate::collections::HashSet;
use crate::components::EntityId;
use crate::components::{GridPosition, PlayerId};
use crate::resources::Map;
use crate::resources::master_data::MasterDataRegistry;
use bevy_ecs::prelude::*;

/// 直前に求めた判定（同じ盤面・同じプレイヤー・同じマスなら使い回す）。
/// 1手の中で、占領・陣地線の割当と要地評価が同じ盤面で同じ判定をするため。
#[derive(Resource, Clone)]
pub(in crate::ai::v4) struct Cache {
    player: PlayerId,
    board: u64,
    cells: HashSet<GridPosition>,
    needed: HashSet<GridPosition>,
}

/// 盤面の指紋（部隊の位置・HP・所属）。部隊が動くか HP が変われば変わる。
fn fingerprint(all: &[UnitView]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for unit in all {
        (
            unit.entity.id_bits(),
            unit.position.x,
            unit.position.y,
            unit.hp,
            unit.owner.0,
        )
            .hash(&mut hasher);
    }
    hasher.finish()
}

/// 1手の始めに、陣地線のマスについて判定を求めて保存する（`turn.rs` から呼ぶ）。
/// 同じ1手の中で、占領・陣地線の割当と要地評価がこの結果を読む。
pub(crate) fn refresh(world: &mut World, player: PlayerId) {
    let cells = super::line_cells(world, player);
    let all = units(world, &HashSet::default());
    let needed = match (
        world.get_resource::<Map>(),
        world.get_resource::<MasterDataRegistry>(),
    ) {
        (Some(map), Some(registry)) => {
            let capturing = capturing_units(world, &all, player);
            needed_among(map, registry, &all, player, &cells, &capturing)
        }
        _ => HashSet::default(),
    };
    world.insert_resource(Cache {
        player,
        board: fingerprint(&all),
        cells: cells.into_iter().collect(),
        needed,
    });
}

/// `cells` のうち、空けたら次の敵手番に敵の地上部隊が入れるマス。
/// 保存した判定が同じ盤面・同じマスのものならそれを使い、違えば求め直す。
pub(crate) fn needed_cells(
    world: &World,
    player: PlayerId,
    cells: &[GridPosition],
) -> HashSet<GridPosition> {
    let all = units(world, &HashSet::default());
    if let Some(cache) = world.get_resource::<Cache>()
        && cache.player == player
        && cache.board == fingerprint(&all)
        && cache.cells.len() == cells.len()
        && cells.iter().all(|cell| cache.cells.contains(cell))
    {
        return cache.needed.clone();
    }
    let (Some(map), Some(registry)) = (
        world.get_resource::<Map>(),
        world.get_resource::<MasterDataRegistry>(),
    ) else {
        return HashSet::default();
    };
    let capturing = capturing_units(world, &all, player);
    needed_among(map, registry, &all, player, cells, &capturing)
}

/// 自分の所有でない拠点の上にいる、占領できる敵の部隊（占領中の敵）。占領は続けないと進まないので、
/// 次の手番も占領を続けて陣地線へは来ないとみなす（人間戦 T3: 敵の部隊は軽戦車1台を除いて敵陣の拠点の上で
/// 占領中で、人間は守る必要のある森7マスを空けて歩兵10体すべてで占領した。次の敵手番に敵は森へ入らなかった）。
fn capturing_units(world: &World, all: &[UnitView], player: PlayerId) -> HashSet<Entity> {
    let owners = world
        .iter_entities()
        .filter_map(|entity| {
            let position = *entity.get::<GridPosition>()?;
            let property = entity.get::<crate::components::Property>()?;
            (property.max_capture_points > 0).then_some((position, property.owner_id))
        })
        .collect::<crate::collections::HashMap<_, _>>();
    all.iter()
        .filter(|unit| {
            unit.owner != player
                && unit.stats.can_capture
                && owners
                    .get(&unit.position)
                    .is_some_and(|owner| *owner != Some(unit.owner))
        })
        .map(|unit| unit.entity)
        .collect()
}

fn needed_among(
    map: &Map,
    registry: &MasterDataRegistry,
    all: &[UnitView],
    player: PlayerId,
    cells: &[GridPosition],
    capturing: &HashSet<Entity>,
) -> HashSet<GridPosition> {
    let occupied = occupancy(all.iter());
    // 各敵の移動コストの表（今の盤面、1回だけ求める）
    let tables = all
        .iter()
        .filter(|unit| {
            unit.owner != player && unit.stats.movement_type != crate::resources::MovementType::Air
        })
        // 試験: 占領中の敵（自分の所有でない拠点の上の敵）は占領を続けるとみなし、入ってくる敵に数えない
        .filter(|enemy| !capturing.contains(&enemy.entity))
        // 移動コストは1以上なので、どのマスからも移動力より遠い敵は入れない
        .filter(|enemy| {
            cells.iter().any(|cell| {
                map.distance(enemy.position.x, enemy.position.y, cell.x, cell.y)
                    <= enemy.stats.max_movement
            })
        })
        .map(|enemy| (enemy, costs(map, registry, &occupied, enemy)))
        .collect::<Vec<_>>();
    let mut needed = HashSet::default();
    for &cell in cells {
        let key = (cell.x, cell.y);
        let enters = match occupied.get(&key) {
            Some(occ) if occ.player_id != player => continue,
            // 空いたマス: 今の盤面で敵が入れるか
            None => tables.iter().any(|(_, table)| table.contains_key(&key)),
            // 自軍がいるマス: その部隊をどけた盤面で敵が入れるか。
            // どけた盤面でこのマスに入る経路は、最初にこのマスの隣 p に着く。p までの経路と費用は
            // このマスの部隊の有無に左右されない（ZOC で止まるのはこのマスの隣だけで、p より手前には
            // 隣がない）。p から入れるのは、p が出発地点か、どけた盤面で p が止まるマスでない
            // （このマス以外の自軍の隣でない）ときで、費用と燃料が足りるとき。
            Some(_) => tables.iter().any(|(enemy, table)| {
                let Some(step) = map.get_terrain(cell.x, cell.y).and_then(|terrain| {
                    crate::systems::movement::get_valid_movement_cost(
                        registry,
                        enemy.stats.movement_type,
                        terrain,
                    )
                }) else {
                    return false;
                };
                let start = (enemy.position.x, enemy.position.y);
                map.get_adjacent(cell.x, cell.y).into_iter().any(|p| {
                    let Some(&(cost, fuel)) = table.get(&p) else {
                        return false;
                    };
                    let stops = p != start
                        && map.get_adjacent(p.0, p.1).into_iter().any(|q| {
                            q != key && occupied.get(&q).is_some_and(|occ| occ.player_id == player)
                        });
                    !stops && cost + step <= enemy.stats.max_movement && fuel + step <= enemy.fuel
                })
            }),
        };
        if enters {
            needed.insert(cell);
        }
    }
    needed
}

/// 敵1体の、今の盤面での移動コストと燃料の表（エンジンの `calculate_reachable_tile_costs` と同じ規則：
/// ZOC のマスで止まる、相手の部隊のマスは通れない）。味方の部隊のマスも含める（通り抜けられる）。
fn costs(
    map: &Map,
    registry: &MasterDataRegistry,
    occupied: &crate::collections::HashMap<(usize, usize), crate::systems::movement::OccupantInfo>,
    unit: &UnitView,
) -> crate::collections::HashMap<(usize, usize), (u32, u32)> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let start = (unit.position.x, unit.position.y);
    let mut best = crate::collections::HashMap::<(usize, usize), (u32, u32)>::default();
    let mut heap = BinaryHeap::new();
    best.insert(start, (0, 0));
    heap.push(Reverse((0_u32, 0_u32, start)));
    while let Some(Reverse((cost, fuel, position))) = heap.pop() {
        if best.get(&position).is_some_and(|&(c, _)| cost > c) {
            continue;
        }
        if fuel >= unit.fuel {
            continue;
        }
        if position != start
            && crate::systems::movement::is_enemy_zoc(
                map, occupied, unit.owner, position.0, position.1,
            )
        {
            continue;
        }
        for next in map.get_adjacent(position.0, position.1) {
            if occupied
                .get(&next)
                .is_some_and(|occ| occ.player_id != unit.owner)
            {
                continue;
            }
            let Some(step) = map.get_terrain(next.0, next.1).and_then(|terrain| {
                crate::systems::movement::get_valid_movement_cost(
                    registry,
                    unit.stats.movement_type,
                    terrain,
                )
            }) else {
                continue;
            };
            let (next_cost, next_fuel) = (cost + step, fuel + step);
            if next_cost <= unit.stats.max_movement
                && next_fuel <= unit.fuel
                && best.get(&next).is_none_or(|&(c, _)| next_cost < c)
            {
                best.insert(next, (next_cost, next_fuel));
                heap.push(Reverse((next_cost, next_fuel, next)));
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{
        ActionCompleted, Ammo, Faction, Fuel, HasMoved, Health, UnitId, UnitStats,
    };
    use crate::resources::master_data::UnitName;
    use crate::resources::{GridTopology, Terrain, UnitType};

    /// 平地だけの 12x12 の盤面（部隊なし）。
    fn fixture() -> World {
        let master = MasterDataRegistry::load().unwrap();
        let (mut world, _) =
            crate::setup::initialize_world_from_master_data(&master, "map_1").unwrap();
        let entities: Vec<Entity> = world
            .query_filtered::<Entity, With<crate::components::GridPosition>>()
            .iter(&world)
            .collect();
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

    fn unit(world: &mut World, player: u32, kind: UnitType, (x, y): (usize, usize)) -> Entity {
        let stats: UnitStats = world
            .resource::<MasterDataRegistry>()
            .create_unit_stats(&UnitName(kind.as_str().to_owned()))
            .unwrap();
        let id = UnitId(uuid::Uuid::from_u128(
            world.entities().count_spawned() as u128 + 1000,
        ));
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
                    current: 100,
                    max: 100,
                },
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id()
    }

    fn cell(x: usize, y: usize) -> GridPosition {
        GridPosition { x, y }
    }

    /// 自軍がいるマスでも、どけたら敵が入れるなら守る必要がある。敵の届かないマスと、
    /// 敵がいるマスは守る必要がない。
    #[test]
    fn held_cell_is_needed_only_if_an_enemy_could_enter_it() {
        let mut world = fixture();
        unit(&mut world, 1, UnitType::Infantry, (2, 5));
        unit(&mut world, 1, UnitType::Infantry, (9, 5));
        unit(&mut world, 2, UnitType::Infantry, (2, 6));
        // P1 から見る: (2,5) は隣の敵 (2,6) が入れる。(9,5) は敵から 7 マス離れていて入れない
        let needed = needed_cells(&world, PlayerId(1), &[cell(2, 5), cell(9, 5)]);
        assert_eq!(needed, HashSet::from_iter([cell(2, 5)]));
        // P2 から見る: 自軍の (2,6) は敵 (2,5) が入れる。空いた (9,10) は届かない。敵のいる (9,5) は対象外
        let needed = needed_cells(&world, PlayerId(2), &[cell(2, 6), cell(9, 10), cell(9, 5)]);
        assert_eq!(needed, HashSet::from_iter([cell(2, 6)]));
    }

    /// 空中部隊は陣地線で止められないので数えない。
    #[test]
    fn air_units_do_not_make_a_cell_needed() {
        let mut world = fixture();
        unit(&mut world, 1, UnitType::Bomber, (2, 4));
        let needed = needed_cells(&world, PlayerId(2), &[cell(2, 6)]);
        assert!(needed.is_empty());
    }

    /// 占領中の敵（自分の所有でない拠点の上）は、陣地線へ来る敵に数えない。
    #[test]
    fn capturing_enemy_does_not_make_a_cell_needed() {
        let mut world = fixture();
        unit(&mut world, 1, UnitType::Infantry, (2, 7));
        world.spawn((
            GridPosition { x: 2, y: 7 },
            crate::components::Property::new(Terrain::City, None, 200),
        ));
        let all = units(&world, &HashSet::default());
        let capturing = capturing_units(&world, &all, PlayerId(2));
        assert_eq!(capturing.len(), 1);
        let map = world.resource::<Map>();
        let registry = world.resource::<MasterDataRegistry>();
        let cells = [cell(2, 6)];
        assert!(
            needed_among(
                map,
                registry,
                &all,
                PlayerId(2),
                &cells,
                &HashSet::default()
            )
            .contains(&cell(2, 6))
        );
        assert!(needed_among(map, registry, &all, PlayerId(2), &cells, &capturing).is_empty());
    }

    /// 燃料1の敵軽戦車は、進入コスト2の森を通って陣地線に到達できない（移動コスト消費への追従）。
    #[test]
    fn enemy_with_fuel_1_cannot_enter_cost_2_forest() {
        let mut world = fixture();
        let tank = unit(&mut world, 1, UnitType::Tank, (2, 7));
        world.get_mut::<Fuel>(tank).unwrap().current = 1;
        world
            .resource_mut::<Map>()
            .set_terrain(2, 6, Terrain::Forest)
            .unwrap();
        let all = units(&world, &HashSet::default());
        let map = world.resource::<Map>();
        let registry = world.resource::<MasterDataRegistry>();
        let cells = [cell(2, 6)];
        assert!(
            needed_among(
                map,
                registry,
                &all,
                PlayerId(2),
                &cells,
                &HashSet::default()
            )
            .is_empty()
        );
    }
}
