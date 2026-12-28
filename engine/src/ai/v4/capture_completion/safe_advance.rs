//! 安全な前進。
//!
//! 人間戦の盤面では、攻撃も占領もしない元気な部隊は、次の手番に占領できる前のマス（拠点の上か隣）が
//! 「安全」なら前へ出て、安全なマスがなければ残る（7件すべて）。押し上げの局面のような全体の
//! 切り替えはなく、部隊ごとに決まる。
//!
//! 安全: その部隊をそのマスに置いた盤面で、次の敵手番の攻撃を割り当てたとき、その部隊が倒される
//! 対象に入らないこと。割当は、各敵の攻撃は1回だけ、敵の実際の到達（ZOC・通行不可。その部隊が
//! そのマスに立つことで変わる分も含めて求め直す）から攻撃できる自軍に、倒すのに必要な敵の数が
//! 少ない自軍から順に、射点の取り合いを考えて割り当てる。敵は自軍全体から倒せる相手を選ぶので、
//! 攻撃しうる敵が多いマスでも、ほかに倒しやすい自軍がいれば倒されない。ダメージは乱数の上乗せなし。
//! 割当は `threat_forecast` と共用する。診断スクリプトの `line_vulnerability.py` の予測と同じ規則（人間戦の森の損失で検証済み）。
//! 座標・手番・調整定数は使わない。

use super::{UnitView, occupancy, reachable, units};
use crate::ai::v4::threat_forecast::{predicted_losses, resupply_enemies};
use crate::collections::{HashMap, HashSet};
use crate::components::EntityId;
use crate::components::{GridPosition, PlayerId};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{DamageChart, Map};
use bevy_ecs::prelude::*;

type Cell = (usize, usize);

/// 敵の空いた生産拠点: 敵の生産拠点のうち、部隊が乗っていないマス（次の敵手番に部隊が出うる）。
/// 間接攻撃の部隊の前進先は、今いる敵に加えて、これを射程に入れるマスも含める。
pub(crate) fn free_enemy_sites(world: &World, player: PlayerId) -> Vec<GridPosition> {
    let occupied = units(world, &HashSet::default())
        .iter()
        .map(|view| view.position)
        .collect::<HashSet<_>>();
    super::enemy_production_cells(world, player)
        .into_iter()
        .filter(|site| !occupied.contains(site))
        .collect()
}

/// 次の敵手番に、地上の直接攻撃の敵が止まれる空きマスと、そこへ届く敵の数（今の盤面での到達。ZOC・
/// 通行不可を含む）。到達は [`survives`] と同じ使い回しの表から読む。
pub(crate) fn ground_enemy_stops(world: &World, player: PlayerId) -> HashMap<Cell, u32> {
    let (Some(map), Some(registry)) = (
        world.get_resource::<Map>(),
        world.get_resource::<MasterDataRegistry>(),
    ) else {
        return HashMap::default();
    };
    let all = units(world, &HashSet::default());
    let occupied = occupancy(all.iter());
    fill_base_reach(map, registry, &all, &occupied, player);
    BASE_REACH.with(|cache| {
        let cache = cache.borrow();
        let mut stops: HashMap<Cell, u32> = HashMap::default();
        let Some((_, reaches)) = cache.as_ref() else {
            return stops;
        };
        // 地上の敵だけ（空の敵は拠点を占領できず、地上の部隊で塞いでも回り込める）
        for enemy in all.iter().filter(|u| {
            u.owner != player
                && u.stats.min_range <= 1
                && u.stats.movement_type != crate::resources::MovementType::Air
        }) {
            for cell in reaches.get(&enemy.entity).into_iter().flatten() {
                if !occupied.contains_key(cell) {
                    *stops.entry(*cell).or_default() += 1;
                }
            }
        }
        stops
    })
}

/// 今の盤面での直接攻撃の敵ごとの到達を、使い回しの表に入れる（盤面が変わっていれば作り直す）。
fn fill_base_reach(
    map: &Map,
    registry: &MasterDataRegistry,
    all: &[UnitView],
    occupied: &HashMap<Cell, crate::systems::movement::OccupantInfo>,
    player: PlayerId,
) {
    let board = fingerprint(map, all);
    BASE_REACH.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.as_ref().is_none_or(|(key, _)| *key != board) {
            *cache = Some((board, HashMap::default()));
        }
        let (_, reaches) = cache.as_mut().unwrap();
        for enemy in all
            .iter()
            .filter(|u| u.owner != player && u.stats.min_range <= 1)
        {
            reaches
                .entry(enemy.entity)
                .or_insert_with(|| reachable(map, registry, occupied, enemy));
        }
    });
}

/// 部隊 `unit` をマス `tile` に置いたとき、次の敵手番に倒されないか。
pub(crate) fn survives(world: &World, player: PlayerId, unit: Entity, tile: GridPosition) -> bool {
    survives_with(world, player, unit, tile, None)
}

/// [`survives`] の HP を指定できる版（`hp` が `Some` なら、その部隊の HP をその値に置き換えて判定する。
/// 攻撃で反撃を受けた後に生き延びられるかを見るのに使う）。
pub(crate) fn survives_with(
    world: &World,
    player: PlayerId,
    unit: Entity,
    tile: GridPosition,
    hp: Option<u32>,
) -> bool {
    let (Some(map), Some(registry), Some(chart)) = (
        world.get_resource::<Map>(),
        world.get_resource::<MasterDataRegistry>(),
        world.get_resource::<DamageChart>(),
    ) else {
        return true;
    };
    let mut all = units(world, &HashSet::default());
    let Some(index) = all.iter().position(|view| view.entity == unit) else {
        return true;
    };
    let origin = all[index].position;
    // 動かす前の盤面での敵ごとの到達マス（同じ盤面の間は使い回す）
    let occupied = occupancy(all.iter());
    fill_base_reach(map, registry, &all, &occupied, player);
    resupply_enemies(world, registry, player, &mut all);
    all[index].position = tile;
    if let Some(hp) = hp {
        if hp == 0 {
            return false;
        }
        all[index].hp = hp;
    }
    BASE_REACH.with(|cache| {
        let cache = cache.borrow();
        let base = cache.as_ref().map(|(_, reaches)| reaches);
        // 部隊の元の位置からも新しい位置からも「移動力＋1」より遠い敵は、到達マスが変わらない
        let moved = |enemy: &UnitView| {
            let near = |cell: GridPosition| {
                map.distance(enemy.position.x, enemy.position.y, cell.x, cell.y)
                    <= enemy.stats.max_movement + 1
            };
            near(origin) || near(tile)
        };
        !predicted_losses(
            map,
            registry,
            chart,
            &all,
            player,
            |enemy, occupied| match base.and_then(|reaches| reaches.get(&enemy.entity)) {
                Some(reach) if !moved(enemy) => reach.clone(),
                _ => reachable(map, registry, occupied, enemy),
            },
        )
        .contains(&unit)
    })
}

/// 盤面の指紋と、その盤面での直接攻撃の敵ごとの到達マス。
type ReachCache = Option<(u64, HashMap<Entity, std::collections::BTreeSet<Cell>>)>;

thread_local! {
    /// [`survives`] の使い回し（盤面が変わるまで）。
    static BASE_REACH: std::cell::RefCell<ReachCache> = const { std::cell::RefCell::new(None) };
}

/// 盤面の指紋（マップの大きさ・形状・地形と、部隊ごとの番号・位置・HP・燃料・所属）。キャッシュは
/// スレッドごとに残るので、別のマップや別の対局の盤面と取り違えないようにマップも含める。
fn fingerprint(map: &Map, all: &[UnitView]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (map.width, map.height, format!("{:?}", map.topology)).hash(&mut hasher);
    for terrain in &map.tiles {
        (*terrain as u8).hash(&mut hasher);
    }
    for unit in all {
        (
            unit.entity.id_bits(),
            unit.position.x,
            unit.position.y,
            unit.hp,
            unit.fuel,
            unit.owner.0,
        )
            .hash(&mut hasher);
    }
    hasher.finish()
}

#[cfg(test)]
pub(in crate::ai::v4) mod tests {
    use super::*;
    use crate::components::{
        ActionCompleted, Ammo, Faction, Fuel, HasMoved, Health, UnitId, UnitStats,
    };
    use crate::resources::master_data::UnitName;
    use crate::resources::{GridTopology, Terrain, UnitType};

    /// 平地だけの 12x12 の盤面（部隊なし）。
    pub(in crate::ai::v4) fn fixture() -> World {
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

    pub(in crate::ai::v4) fn unit(world: &mut World, player: u32, cell: Cell, hp: u32) -> Entity {
        unit_of(world, player, cell, hp, UnitType::Infantry)
    }

    pub(in crate::ai::v4) fn unit_of(
        world: &mut World,
        player: u32,
        (x, y): Cell,
        hp: u32,
        unit_type: UnitType,
    ) -> Entity {
        let stats: UnitStats = world
            .resource::<MasterDataRegistry>()
            .create_unit_stats(&UnitName(unit_type.as_str().to_owned()))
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
                    current: hp,
                    max: 100,
                },
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id()
    }

    /// 敵の歩兵1体が平地の歩兵に与えるダメージ（乱数の上乗せなし）。
    fn infantry_damage(world: &World) -> u32 {
        let stats: UnitStats = world
            .resource::<MasterDataRegistry>()
            .create_unit_stats(&UnitName(UnitType::Infantry.as_str().to_owned()))
            .unwrap();
        crate::systems::combat::get_expected_damage(
            &stats,
            100,
            (u32::MAX, u32::MAX),
            &stats,
            0,
            1,
            world.resource::<MasterDataRegistry>(),
            world.resource::<DamageChart>(),
            false,
        )
    }

    /// 敵の空いた生産拠点は、敵の生産拠点から部隊の乗ったマス（敵味方とも）を除いたもの。
    #[test]
    fn free_enemy_sites_exclude_occupied_sites() {
        use crate::components::Property;
        let mut world = fixture();
        for ((x, y), terrain) in [
            ((5, 10), Terrain::Capital),
            ((5, 8), Terrain::City),
            ((6, 9), Terrain::City),
        ] {
            world.spawn((
                GridPosition { x, y },
                Property::new(terrain, Some(PlayerId(1)), 200),
            ));
        }
        unit(&mut world, 2, (5, 8), 100); // 自軍が乗った拠点
        unit(&mut world, 1, (6, 9), 100); // 敵が乗った拠点
        let sites = free_enemy_sites(&world, PlayerId(2));
        assert_eq!(sites, vec![GridPosition { x: 5, y: 10 }]);
    }

    /// 敵が止まれる空きマスは、地上の敵の到達（ZOC で止まる）から数え、部隊の乗ったマスと空の敵は数えない。
    #[test]
    fn ground_enemy_stops_count_ground_enemies_on_free_tiles() {
        let mut world = fixture();
        unit(&mut world, 2, (5, 5), 100); // 自軍
        unit(&mut world, 1, (5, 8), 100); // 地上の敵 A
        unit(&mut world, 1, (6, 8), 100); // 地上の敵 B
        unit_of(&mut world, 1, (2, 2), 100, UnitType::Bcopters); // 空の敵（数えない）
        let stops = ground_enemy_stops(&world, PlayerId(2));
        assert_eq!(
            stops.get(&(5, 6)),
            Some(&2),
            "自軍の隣の空きマスへは A も B も止まれる"
        );
        assert_eq!(stops.get(&(5, 5)), None, "部隊の乗ったマスは数えない");
        assert_eq!(stops.get(&(5, 4)), None, "自軍の ZOC の奥へは届かない");
        assert_eq!(stops.get(&(2, 3)), None, "空の敵の到達は数えない");
    }

    /// HP を指定すると、その HP で生き延びられるかを判定する（攻撃で反撃を受けた後の HP を見るのに使う）。
    #[test]
    fn survives_with_uses_the_given_hp() {
        let mut world = fixture();
        let damage = infantry_damage(&world);
        assert!(damage > 0 && damage < 100);
        let me = unit(&mut world, 2, (5, 5), 100);
        unit(&mut world, 1, (5, 7), 100); // 1体だけ届く敵
        let tile = GridPosition { x: 5, y: 5 };
        assert!(
            survives(&world, PlayerId(2), me, tile),
            "HP100 なら敵1体では倒されない"
        );
        assert!(
            !survives_with(&world, PlayerId(2), me, tile, Some(damage / 2)),
            "敵1体の基礎ダメージの半分の HP なら倒される"
        );
        assert!(!survives_with(&world, PlayerId(2), me, tile, Some(0)));
    }

    /// 弾のない間接部隊は撃てないので、射程内に入っても倒されない。
    #[test]
    fn an_empty_gun_does_not_make_a_tile_unsafe() {
        let mut world = fixture();
        let me = unit(&mut world, 2, (5, 5), 10);
        let gun = unit_of(&mut world, 1, (5, 9), 100, UnitType::Artillery);
        let tile = GridPosition { x: 5, y: 5 };
        assert!(!survives(&world, PlayerId(2), me, tile));
        let mut ammo = world.get_mut::<Ammo>(gun).unwrap();
        (ammo.ammo1, ammo.ammo2) = (0, 0);
        assert!(survives(&world, PlayerId(2), me, tile));
    }

    /// 直接攻撃もできる部隊が、動かずに離れたマスを撃つ攻撃も数える。
    #[test]
    fn a_heavy_tank_makes_distant_tiles_unsafe_without_moving() {
        let mut world = fixture();
        let me = unit(&mut world, 2, (5, 2), 10);
        let tank = unit_of(&mut world, 1, (5, 5), 100, UnitType::TankZ);
        // 燃料がないので、隣へは動けない
        world.get_mut::<Fuel>(tank).unwrap().current = 0;
        let safe = |y| survives(&world, PlayerId(2), me, GridPosition { x: 5, y });
        assert!(!safe(2), "距離 3 は射程内");
        assert!(safe(1), "距離 4 は射程外");
    }

    /// 敵2体で倒せる部隊でも、敵の1体が1体で倒せる弱った味方に回るなら、倒されない（各敵の攻撃は1回）。
    /// 弱った味方がいなければ、2体に倒される。
    #[test]
    fn each_enemy_attacks_once_so_a_weaker_ally_draws_an_attack() {
        let mut world = fixture();
        let damage = infantry_damage(&world);
        assert!(damage > 0 && damage < 100);
        // 歩兵2体で倒せて、1体では倒せない HP
        let hp = (damage + 1).min(2 * damage);
        let me = unit(&mut world, 2, (5, 5), hp);
        unit(&mut world, 1, (8, 6), 100); // 弱った味方の隣の敵（自分にも届く）
        unit(&mut world, 1, (5, 7), 100); // 自分にだけ届く敵
        let tile = GridPosition { x: 5, y: 5 };
        assert!(!survives(&world, PlayerId(2), me, tile), "敵2体で倒される");
        unit(&mut world, 2, (8, 5), 1); // (8,6) の敵が1体で倒せる弱った味方
        assert!(
            survives(&world, PlayerId(2), me, tile),
            "(8,6) の敵は弱った味方を倒すのに使われる"
        );
    }
}
