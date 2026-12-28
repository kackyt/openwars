//! 守るべき陣地線のマスを作っている敵を、占領できない部隊で先に倒す。
//!
//! 人間戦 T13 では、人間は歩兵で攻撃せず、歩兵の進路を塞ぐ近くの敵を装甲車で倒し、歩兵を前進・
//! 占領に回して敵の生産拠点を押さえた。V4 は同じ敵を歩兵2体（陣地線への入線役と保持役）で倒し、
//! 歩兵が陣地線に残っていた。陣地線のマスを守る必要があるのは、その隣などに敵がいて、空けたら敵が
//! 入れるからで、その敵を倒せば守る必要がなくなる。占領できない部隊でその敵を倒せるなら先に倒し、
//! 入線・前進・占領はその後の盤面で決める。
//!
//! 対象の敵: 守る必要のある陣地線のマス（`line_need`）の隣にいる敵の地上部隊で、その敵を除いた盤面なら、
//! 今は届かない占領役が、どの部隊も乗っていない敵の生産拠点へ届くようになるもの（倒して自由になる占領役に
//! 行き先がある場合だけ。人間戦 T12 は敵の生産拠点までの道を敵が塞いでいて行き先がなく、人間も歩兵で
//! 攻撃している）。到達はエンジンと同じ規則。
//! 陣地線のマスの上に入り込んだ敵は対象にしない（この層は陣地線の先へ出る道を開けるためのもの）。
//! 倒し手: 占領できない直接攻撃の部隊で、届く空きマスから乱数が最小でも1回で倒しきれるもの。
//! 選ぶ順: 敵の価値（価格×HP）が大きい順、同じなら敵の生産拠点の上から攻撃できる組、次に倒し手の温存価値
//! （単独で倒せる敵の数）が小さい順。攻撃位置も敵の生産拠点の上を優先する（上にいれば敵はそこで生産できない）。
//! 座標・手番・調整定数は使わない。

use super::{occupancy, reachable, units};
use crate::ai::command::AiCommand;
use crate::ai::tactics::candidates::{air_move_preserves_return_fuel, airport_facts};
use crate::collections::HashSet;
use crate::components::{GridPosition, PlayerId};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{DamageChart, Map, Terrain};
use bevy_ecs::prelude::*;

/// 選ぶ順の鍵: (敵の価値, 敵の生産拠点の上から攻撃できるか, 倒し手の温存価値の小ささ)。
type Key = (u64, bool, std::cmp::Reverse<u32>);

/// 次の1手（守るべきマスを作っている敵への、占領できない部隊の撃破）。
pub(crate) fn decide(
    world: &World,
    player: PlayerId,
    skip: &HashSet<Entity>,
) -> Option<(Entity, AiCommand)> {
    let map = world.get_resource::<Map>()?;
    let registry = world.get_resource::<MasterDataRegistry>()?;
    let chart = world.get_resource::<DamageChart>()?;
    let cells = super::line_cells(world, player);
    let needed = super::line_need::needed_cells(world, player, &cells);
    if needed.is_empty() {
        return None;
    }
    let all = units(world, skip);
    let sites = super::enemy_production_cells(world, player);
    let (killer, tile, target) = select(
        map,
        registry,
        chart,
        &all,
        player,
        &cells,
        &needed,
        &sites,
        &airport_facts(world),
    )?;
    if std::env::var_os("OPENWARS_TRACE_CLEAR_BLOCKERS").is_some() {
        let at = |e: Entity| {
            all.iter()
                .find(|u| u.entity == e)
                .map(|u| [u.position.x, u.position.y])
        };
        eprintln!(
            "TRACE_CLEAR_BLOCKERS {}",
            serde_json::json!({"killer": at(killer), "tile": [tile.x, tile.y], "target": at(target)})
        );
    }
    Some((
        killer,
        AiCommand::Attack {
            target_pos: tile,
            target_entity: target,
        },
    ))
}

/// 倒し手・攻撃するマス・対象の敵を選ぶ（`cells` は陣地線のマス、`needed` はそのうち守る必要のあるマス、
/// `sites` は敵の生産拠点）。
#[allow(clippy::too_many_arguments)]
fn select(
    map: &Map,
    registry: &MasterDataRegistry,
    chart: &DamageChart,
    all: &[super::UnitView],
    player: PlayerId,
    cells: &[GridPosition],
    needed: &HashSet<GridPosition>,
    sites: &[GridPosition],
    airports: &[(GridPosition, Terrain, Option<PlayerId>)],
) -> Option<(Entity, GridPosition, Entity)> {
    let board = occupancy(all.iter());
    // 撃破で自由になる占領役の行き先: どの部隊も乗っていない敵の生産拠点
    let free_sites = sites
        .iter()
        .copied()
        .filter(|p| !board.contains_key(&(p.x, p.y)))
        .collect::<Vec<_>>();
    if free_sites.is_empty() {
        return None;
    }
    // 候補: 守るべきマスの隣にいる敵の地上部隊（陣地線のマスの上に入り込んだ敵は除く。この層は前へ出る道を
    // 開けるためのもので、入り込んだ敵は通常の撃破で扱う）
    let candidates = all
        .iter()
        .filter(|u| {
            u.owner != player
                && u.stats.movement_type != crate::resources::MovementType::Air
                && !cells.contains(&u.position)
                && needed
                    .iter()
                    .any(|c| map.distance(c.x, c.y, u.position.x, u.position.y) == 1)
        })
        .collect::<Vec<_>>();
    // 倒し手: 占領できない直接攻撃の部隊。乱数が最小でも1回で倒しきれる組だけ（到達は後で確かめる）
    let killers = all
        .iter()
        .filter(|u| {
            u.owner == player
                && u.available
                && !u.stats.can_capture
                && u.stats.min_range <= 1
                && u.stats.max_range >= 1
        })
        .collect::<Vec<_>>();
    let pairs = killers
        .iter()
        .flat_map(|k| candidates.iter().map(move |b| (*k, *b)))
        .filter(|(k, b)| super::sure_kill::base(map, registry, chart, k, b) >= b.hp)
        .collect::<Vec<_>>();
    if pairs.is_empty() {
        return None;
    }
    // その敵を除くと、今は空いた敵の生産拠点へ届かない占領役が届くようになるか
    let capturers = all
        .iter()
        .filter(|u| u.owner == player && u.available && u.stats.can_capture)
        .collect::<Vec<_>>();
    let reaches_site = |board: &crate::collections::HashMap<
        (usize, usize),
        crate::systems::movement::OccupantInfo,
    >,
                        unit: &super::UnitView| {
        let reach = reachable(map, registry, board, unit);
        free_sites.iter().any(|p| reach.contains(&(p.x, p.y)))
    };
    let mut already = crate::collections::HashMap::<Entity, bool>::default();
    let mut enabling = crate::collections::HashMap::<Entity, bool>::default();
    let mut opens = |blocker: &super::UnitView| -> bool {
        if let Some(&v) = enabling.get(&blocker.entity) {
            return v;
        }
        let mut without = board.clone();
        without.remove(&(blocker.position.x, blocker.position.y));
        let v = capturers.iter().any(|c| {
            map.distance(
                c.position.x,
                c.position.y,
                blocker.position.x,
                blocker.position.y,
            ) <= c.stats.max_movement + 1
                && !*already
                    .entry(c.entity)
                    .or_insert_with(|| reaches_site(&board, c))
                && reaches_site(&without, c)
        });
        enabling.insert(blocker.entity, v);
        v
    };
    // 攻撃位置は敵の生産拠点の上を優先する（倒し手は占領できない部隊。上にいれば敵はそこで生産できない）
    let on_site = |cell: (usize, usize)| sites.iter().any(|p| (p.x, p.y) == cell);
    let defense = |cell: (usize, usize)| {
        map.get_terrain(cell.0, cell.1)
            .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain))
    };
    let foes = all.iter().filter(|u| u.owner != player).collect::<Vec<_>>();
    // 倒し手ごとの到達と温存価値（単独で倒しきれる敵の数、移動力+1の範囲）は必要になったら1回だけ
    let mut killer_info = crate::collections::HashMap::<
        Entity,
        (std::collections::BTreeSet<(usize, usize)>, u32),
    >::default();
    let mut best: Option<(Key, Entity, GridPosition, Entity)> = None;
    for (killer, blocker) in pairs {
        if !opens(blocker) {
            continue;
        }
        let own = (killer.position.x, killer.position.y);
        let (reach, strength) = killer_info.entry(killer.entity).or_insert_with(|| {
            let strength = foes
                .iter()
                .filter(|f| {
                    map.distance(own.0, own.1, f.position.x, f.position.y)
                        <= killer.stats.max_movement + 1
                        && super::sure_kill::base(map, registry, chart, killer, f) >= f.hp
                })
                .count() as u32;
            (reachable(map, registry, &board, killer), strength)
        });
        let tile = map
            .get_adjacent(blocker.position.x, blocker.position.y)
            .into_iter()
            .filter(|cell| *cell == own || (reach.contains(cell) && !board.contains_key(cell)))
            .filter(|&(x, y)| {
                air_move_preserves_return_fuel(
                    map,
                    airports,
                    player,
                    &killer.stats,
                    killer.position,
                    GridPosition { x, y },
                    killer.fuel,
                )
            })
            .max_by_key(|&cell| {
                (
                    on_site(cell),
                    defense(cell),
                    std::cmp::Reverse((cell.1, cell.0)),
                )
            });
        let Some(tile) = tile else {
            continue;
        };
        let key = (
            u64::from(blocker.stats.cost) * u64::from(blocker.hp),
            on_site(tile),
            std::cmp::Reverse(*strength),
        );
        if best.as_ref().is_none_or(|(k, ..)| key > *k) {
            best = Some((
                key,
                killer.entity,
                GridPosition {
                    x: tile.0,
                    y: tile.1,
                },
                blocker.entity,
            ));
        }
    }
    best.map(|(_, killer, tile, target)| (killer, tile, target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{ActionCompleted, Ammo, Faction, Fuel, HasMoved, Health, UnitId};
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
        let stats = world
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

    /// 保持役の歩兵 (5,5) の守るべきマスの隣に敵の歩兵 (5,6)。その敵がいると ZOC で、歩兵は空いた敵の
    /// 生産拠点 (5,8) へ届かない。装甲車 (8,5) がその敵を1回で倒せる。
    struct Board {
        world: World,
        car: Entity,
        blocker: Entity,
    }

    fn board() -> Board {
        let mut world = fixture();
        unit(&mut world, 2, UnitType::Infantry, (5, 5));
        let car = unit(&mut world, 2, UnitType::Recon, (8, 5));
        let blocker = unit(&mut world, 1, UnitType::Infantry, (5, 6));
        // 装甲車の乱数の上乗せなしの1回で倒しきれる HP にする
        let all = units(&world, &HashSet::default());
        let find = |e: Entity| all.iter().find(|u| u.entity == e).unwrap();
        let damage = super::super::sure_kill::base(
            world.resource::<Map>(),
            world.resource::<MasterDataRegistry>(),
            world.resource::<DamageChart>(),
            find(car),
            find(blocker),
        );
        assert!(damage > 0);
        world.get_mut::<Health>(blocker).unwrap().current = damage.min(100);
        Board {
            world,
            car,
            blocker,
        }
    }

    fn run(world: &World, sites: &[GridPosition]) -> Option<(Entity, GridPosition, Entity)> {
        let all = units(world, &HashSet::default());
        select(
            world.resource::<Map>(),
            world.resource::<MasterDataRegistry>(),
            world.resource::<DamageChart>(),
            &all,
            PlayerId(2),
            &[cell(5, 5)],
            &HashSet::from_iter([cell(5, 5)]),
            sites,
            &airport_facts(world),
        )
    }

    /// 倒せば保持役が生産拠点へ届くようになる敵を、占領できない装甲車で倒す。
    #[test]
    fn non_capturer_clears_the_enemy_that_blocks_the_way_to_a_production_site() {
        let b = board();
        let (killer, _, target) = run(&b.world, &[cell(5, 8)]).expect("装甲車で倒す");
        assert_eq!(killer, b.car);
        assert_eq!(target, b.blocker);
    }

    #[test]
    fn clear_blockers_aircraft_reserves_return_fuel() {
        let mut b = board();
        b.world.despawn(b.car);
        let airport = cell(10, 6);
        b.world
            .resource_mut::<Map>()
            .set_terrain(10, 6, Terrain::Airport)
            .unwrap();
        b.world.spawn((
            airport,
            crate::components::Property::new(Terrain::Airport, Some(PlayerId(2)), 100),
        ));
        let bomber = unit(&mut b.world, 2, UnitType::Bomber, (8, 6));
        let daily = b
            .world
            .get::<crate::components::UnitStats>(bomber)
            .unwrap()
            .daily_fuel_consumption;
        // 最短の射点 (6,6) へ2、そこから空港へ4。空港外での日次消費も必要。
        b.world.get_mut::<Fuel>(bomber).unwrap().current = 6 + daily;
        let sites = [cell(5, 8)];
        b.world.get_mut::<Health>(b.blocker).unwrap().current = 1;
        assert!(
            matches!(run(&b.world, &sites), Some((killer, _, target)) if killer == bomber && target == b.blocker)
        );
        b.world.get_mut::<Fuel>(bomber).unwrap().current -= 1;
        assert!(
            run(&b.world, &sites).is_none(),
            "帰投できる射点がなければ排除を任せない"
        );
    }

    /// 生産拠点に敵が乗っていて行き先がなければ、何もしない（歩兵も撃破に使える局面）。
    #[test]
    fn nothing_when_no_free_production_site_opens() {
        let mut b = board();
        unit(&mut b.world, 1, UnitType::Infantry, (5, 8));
        assert!(run(&b.world, &[cell(5, 8)]).is_none());
    }

    /// 占領できない部隊がいなければ、何もしない。
    #[test]
    fn nothing_without_a_non_capturer() {
        let mut b = board();
        b.world.despawn(b.car);
        assert!(run(&b.world, &[cell(5, 8)]).is_none());
    }

    /// 敵の生産拠点は、敵の所有で、生産施設の地形で、敵の首都から生産できる距離にあるマス。
    #[test]
    fn enemy_production_sites_follow_the_production_rules() {
        use crate::components::Property;
        let mut world = fixture();
        let property = |world: &mut World, (x, y): (usize, usize), terrain, owner: u32| {
            world.spawn((
                GridPosition { x, y },
                Property::new(terrain, Some(PlayerId(owner)), 200),
            ));
        };
        property(&mut world, (5, 10), Terrain::Capital, 1);
        property(&mut world, (5, 7), Terrain::City, 1); // 首都から 3
        property(&mut world, (5, 6), Terrain::City, 1); // 首都から 4
        property(&mut world, (4, 10), Terrain::City, 2); // 自軍の都市
        let sites = super::super::enemy_production_cells(&world, PlayerId(2));
        assert!(sites.contains(&cell(5, 10)));
        assert!(sites.contains(&cell(5, 7)));
        assert!(!sites.contains(&cell(5, 6)));
        assert!(!sites.contains(&cell(4, 10)));
    }
}
