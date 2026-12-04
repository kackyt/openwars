//! 安全な前進（試験スイッチ `OPENWARS_V4_SAFE_ADVANCE=1`、既定オフ）。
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
//! 診断スクリプトの `line_vulnerability.py` の予測と同じ規則（人間戦の森の損失で検証済み）。
//! 座標・手番・調整定数は使わない。

use super::{UnitView, occupancy, reachable, units};
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, PlayerId};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{DamageChart, Map};
use bevy_ecs::prelude::*;

type Cell = (usize, usize);

pub(crate) fn enabled() -> bool {
    std::env::var("OPENWARS_V4_SAFE_ADVANCE").as_deref() == Ok("1")
}

/// 試験スイッチ `OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES=1`（既定オフ）: 間接攻撃の部隊の前進先に、
/// 今いる敵に加えて敵の空いた生産拠点（次の敵手番に部隊が出うるマス）を射程に入れるマスも含める。
pub(crate) fn sites_as_targets() -> bool {
    std::env::var("OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES").as_deref() == Ok("1")
}

/// 敵の空いた生産拠点: 敵の生産拠点のうち、部隊が乗っていないマス（次の敵手番に部隊が出うる）。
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

/// 部隊 `attacker` がマス `tile` から敵 `target` を乱数によらず倒せる（基礎ダメージが敵の HP 以上）とき、
/// 倒すと、同じマスで撃たずに待つ場合より、次の敵手番に倒されると予測される自軍が増えるか。
/// 倒すと、その敵がいたマスが空き、後ろの元気な敵がそこから自軍を撃てる。弱った敵を残せば、
/// そのマスは塞がったまま（その敵自身の攻撃は弱い）。倒す側は反撃を受ける（反撃は攻撃を受ける前の
/// HP で決まる）。予測は [`survives`] と同じ割当（各敵は1回だけ攻撃、射点の取り合い、乱数の上乗せなし）。
/// 倒しきれない攻撃、`target` の隣に攻撃する部隊のほかに自軍がいない場合は `false`。
pub(crate) fn kill_exposes_allies(
    world: &World,
    player: PlayerId,
    attacker: Entity,
    tile: GridPosition,
    target: Entity,
    counter: u32,
) -> bool {
    let (Some(map), Some(registry), Some(chart)) = (
        world.get_resource::<Map>(),
        world.get_resource::<MasterDataRegistry>(),
        world.get_resource::<DamageChart>(),
    ) else {
        return false;
    };
    let base = units(world, &HashSet::default());
    let (Some(a), Some(t)) = (
        base.iter().find(|u| u.entity == attacker),
        base.iter().find(|u| u.entity == target),
    ) else {
        return false;
    };
    let (origin, at) = (a.position, t.position);
    // 敵の隣に、攻撃する部隊のほかの自軍がいなければ、空くマスで危うくなる自軍はいない
    let neighbors = map.get_adjacent(at.x, at.y);
    if !base.iter().any(|u| {
        u.owner == player
            && u.entity != attacker
            && neighbors.contains(&(u.position.x, u.position.y))
    }) {
        return false;
    }
    // 乱数によらず倒せるか（基礎ダメージ）
    let defense = map
        .get_terrain(at.x, at.y)
        .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain));
    let damage = crate::systems::combat::get_expected_damage(
        &a.stats,
        a.hp,
        (u32::MAX, u32::MAX),
        &t.stats,
        defense,
        map.distance(tile.x, tile.y, at.x, at.y),
        registry,
        chart,
        false,
    );
    if damage < t.hp {
        return false;
    }
    let occupied = occupancy(base.iter());
    fill_base_reach(map, registry, &base, &occupied, player);
    // 撃たずに待つ盤面と、倒した盤面（敵を除き、攻撃した部隊は反撃を受けた HP）
    let board = |kill: bool| -> (Vec<UnitView>, bool) {
        let mut views = units(world, &HashSet::default());
        if kill {
            views.retain(|u| u.entity != target);
        }
        let mut attacker_dead = false;
        for u in views.iter_mut().filter(|u| u.entity == attacker) {
            u.position = tile;
            if kill {
                u.hp = u.hp.saturating_sub(counter);
                attacker_dead = u.hp == 0;
            }
        }
        views.retain(|u| u.hp > 0);
        (views, attacker_dead)
    };
    // 攻撃した部隊の元の位置・射点・空くマスから「移動力＋1」より遠い敵は、到達が変わらない
    let moved = |enemy: &UnitView| {
        [origin, tile, at].iter().any(|cell| {
            map.distance(enemy.position.x, enemy.position.y, cell.x, cell.y)
                <= enemy.stats.max_movement + 1
        })
    };
    let losses =
        |views: &[UnitView]| {
            BASE_REACH.with(|cache| {
                let cache = cache.borrow();
                let reaches = cache.as_ref().map(|(_, reaches)| reaches);
                predicted_losses(map, registry, chart, views, player, |enemy, occupied| {
                    match reaches.and_then(|reaches| reaches.get(&enemy.entity)) {
                        Some(reach) if !moved(enemy) => reach.clone(),
                        _ => reachable(map, registry, occupied, enemy),
                    }
                })
                .len()
            })
        };
    let (wait, _) = board(false);
    let (kill, attacker_dead) = board(true);
    losses(&kill) + usize::from(attacker_dead) > losses(&wait)
}

/// 部隊 `attacker` がマス `tile` から敵 `target` を乱数によらず倒したとき、同じマスで撃たずに待つ場合と
/// 比べて「次の敵手番に倒されると予測される自軍の価値（価格×HP/最大HP）」がどれだけ純増するかを返す。
/// 倒すことで助かる味方がいればその価値は差し引く。`target` の隣に攻撃者以外の自軍がいない場合は 0。
pub(crate) fn kill_added_loss_value(
    world: &World,
    player: PlayerId,
    attacker: Entity,
    tile: GridPosition,
    target: Entity,
    counter: u32,
) -> u64 {
    let (Some(map), Some(registry), Some(chart)) = (
        world.get_resource::<Map>(),
        world.get_resource::<MasterDataRegistry>(),
        world.get_resource::<DamageChart>(),
    ) else {
        return 0;
    };
    let base = units(world, &HashSet::default());
    let (Some(a), Some(t)) = (
        base.iter().find(|u| u.entity == attacker),
        base.iter().find(|u| u.entity == target),
    ) else {
        return 0;
    };
    let (origin, at) = (a.position, t.position);
    let neighbors = map.get_adjacent(at.x, at.y);
    if !base.iter().any(|u| {
        u.owner == player
            && u.entity != attacker
            && neighbors.contains(&(u.position.x, u.position.y))
    }) {
        return 0;
    }
    let occupied = occupancy(base.iter());
    fill_base_reach(map, registry, &base, &occupied, player);
    let board = |kill: bool| -> (Vec<UnitView>, bool) {
        let mut views = units(world, &HashSet::default());
        if kill {
            views.retain(|u| u.entity != target);
        }
        let mut attacker_dead = false;
        for u in views.iter_mut().filter(|u| u.entity == attacker) {
            u.position = tile;
            if kill {
                u.hp = u.hp.saturating_sub(counter);
                attacker_dead = u.hp == 0;
            }
        }
        views.retain(|u| u.hp > 0);
        (views, attacker_dead)
    };
    let moved = |enemy: &UnitView| {
        [origin, tile, at].iter().any(|cell| {
            map.distance(enemy.position.x, enemy.position.y, cell.x, cell.y)
                <= enemy.stats.max_movement + 1
        })
    };
    let losses =
        |views: &[UnitView]| -> HashSet<Entity> {
            BASE_REACH.with(|cache| {
                let cache = cache.borrow();
                let reaches = cache.as_ref().map(|(_, reaches)| reaches);
                predicted_losses(map, registry, chart, views, player, |enemy, occupied| {
                    match reaches.and_then(|reaches| reaches.get(&enemy.entity)) {
                        Some(reach) if !moved(enemy) => reach.clone(),
                        _ => reachable(map, registry, occupied, enemy),
                    }
                })
            })
        };
    let (wait, _) = board(false);
    let (kill, attacker_dead) = board(true);
    let wait_losses = losses(&wait);
    let mut kill_losses = losses(&kill);
    if attacker_dead {
        kill_losses.insert(attacker);
    }
    let unit_value = |entity: Entity| -> u64 {
        let Some(u) = wait.iter().find(|v| v.entity == entity) else {
            return 0;
        };
        let max_hp = world
            .get::<crate::components::Health>(entity)
            .map_or(100, |h| h.max)
            .max(1);
        u64::from(u.stats.cost) * u64::from(u.hp) / u64::from(max_hp)
    };
    let added: u64 = kill_losses
        .difference(&wait_losses)
        .map(|&e| unit_value(e))
        .sum();
    let saved: u64 = wait_losses
        .difference(&kill_losses)
        .map(|&e| unit_value(e))
        .sum();
    added.saturating_sub(saved)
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
            unit.entity.to_bits(),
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

/// 次の敵手番に倒されると予測される自軍。
fn predicted_losses(
    map: &Map,
    registry: &MasterDataRegistry,
    chart: &DamageChart,
    all: &[UnitView],
    player: PlayerId,
    reach_of: impl Fn(
        &UnitView,
        &HashMap<Cell, crate::systems::movement::OccupantInfo>,
    ) -> std::collections::BTreeSet<Cell>,
) -> HashSet<Entity> {
    let occupied = occupancy(all.iter());
    let own = all.iter().filter(|u| u.owner == player).collect::<Vec<_>>();
    let enemies = all.iter().filter(|u| u.owner != player).collect::<Vec<_>>();
    let defense = |cell: GridPosition| {
        map.get_terrain(cell.x, cell.y)
            .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain))
    };
    let damage = |enemy: &UnitView, target: &UnitView, distance: u32| {
        crate::systems::combat::get_expected_damage(
            &enemy.stats,
            enemy.hp,
            (u32::MAX, u32::MAX),
            &target.stats,
            defense(target.position),
            distance,
            registry,
            chart,
            false,
        )
    };
    // 自軍ごとの攻撃候補: (ダメージ, 敵の添字, 射点)
    let mut options: Vec<Vec<(u32, usize, Vec<Cell>)>> = vec![Vec::new(); own.len()];
    for (e, enemy) in enemies.iter().enumerate() {
        let from = (enemy.position.x, enemy.position.y);
        if enemy.stats.min_range > 1 {
            for (t, target) in own.iter().enumerate() {
                let d = map.distance(from.0, from.1, target.position.x, target.position.y);
                if (enemy.stats.min_range..=enemy.stats.max_range).contains(&d) {
                    let dmg = damage(enemy, target, d);
                    if dmg > 0 {
                        options[t].push((dmg, e, vec![from]));
                    }
                }
            }
            continue;
        }
        // 直接攻撃: 届く範囲にいる自軍がいるときだけ到達を求める
        let near = own.iter().any(|target| {
            map.distance(from.0, from.1, target.position.x, target.position.y)
                <= enemy.stats.max_movement + 1
        });
        if !near {
            continue;
        }
        let reach = reach_of(enemy, &occupied);
        for (t, target) in own.iter().enumerate() {
            let tiles = map
                .get_adjacent(target.position.x, target.position.y)
                .into_iter()
                .filter(|cell| {
                    *cell == from || (reach.contains(cell) && !occupied.contains_key(cell))
                })
                .collect::<Vec<_>>();
            if tiles.is_empty() {
                continue;
            }
            let dmg = damage(enemy, target, 1);
            if dmg > 0 {
                options[t].push((dmg, e, tiles));
            }
        }
    }
    // 倒せる自軍を、必要な敵の数が少ない順に（同数なら先に見つけた自軍）。各敵は1回だけ使う。
    let mut used = vec![false; enemies.len()];
    let mut dead = vec![false; own.len()];
    let mut chosen: HashMap<usize, Vec<Cell>> = HashMap::default();
    loop {
        let mut best: Option<(usize, Vec<usize>)> = None;
        for (t, target) in own.iter().enumerate() {
            if dead[t] {
                continue;
            }
            let mut avail = options[t]
                .iter()
                .filter(|(_, e, _)| !used[*e])
                .collect::<Vec<_>>();
            avail.sort_by_key(|(dmg, e, _)| std::cmp::Reverse((*dmg, *e)));
            let mut total = 0;
            let mut need = Vec::new();
            let mut trial = chosen.clone();
            for (dmg, e, tiles) in avail {
                trial.insert(*e, tiles.clone());
                if !assignable(&trial) {
                    trial.remove(e);
                    continue;
                }
                need.push(*e);
                total += dmg;
                if total >= target.hp {
                    break;
                }
            }
            if total >= target.hp && best.as_ref().is_none_or(|(_, b)| need.len() < b.len()) {
                best = Some((t, need));
            }
        }
        let Some((t, need)) = best else {
            break;
        };
        dead[t] = true;
        for e in need {
            used[e] = true;
            if let Some((_, _, tiles)) = options[t].iter().find(|(_, x, _)| *x == e) {
                chosen.insert(e, tiles.clone());
            }
        }
    }
    own.iter()
        .zip(dead)
        .filter(|(_, d)| *d)
        .map(|(u, _)| u.entity)
        .collect()
}

/// 選んだ敵それぞれに、別々の射点を割り当てられるか（二部マッチング）。
fn assignable(attacks: &HashMap<usize, Vec<Cell>>) -> bool {
    fn assign(
        enemy: usize,
        attacks: &HashMap<usize, Vec<Cell>>,
        owner: &mut HashMap<Cell, usize>,
        seen: &mut HashSet<Cell>,
    ) -> bool {
        for &tile in &attacks[&enemy] {
            if !seen.insert(tile) {
                continue;
            }
            let previous = owner.get(&tile).copied();
            if previous.is_none_or(|p| assign(p, attacks, owner, seen)) {
                owner.insert(tile, enemy);
                return true;
            }
        }
        false
    }
    let mut owner = HashMap::default();
    let mut keys = attacks.keys().copied().collect::<Vec<_>>();
    keys.sort_unstable();
    keys.into_iter()
        .all(|enemy| assign(enemy, attacks, &mut owner, &mut HashSet::default()))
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

    fn unit(world: &mut World, player: u32, cell: Cell, hp: u32) -> Entity {
        unit_of(world, player, cell, hp, UnitType::Infantry)
    }

    fn unit_of(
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

    /// 弱った敵を倒すと、その敵がいたマスから後ろの元気な敵が弱った守り手を撃てるようになるなら、
    /// 倒すと予測損失が増える。後ろに敵がいなければ増えない。倒しきれない攻撃は対象外。
    #[test]
    fn kill_exposes_allies_when_a_fresh_enemy_can_use_the_freed_tile() {
        let setup = |fresh: bool, cripple_hp: u32| {
            let mut world = fixture();
            let holder = unit(&mut world, 2, (5, 5), 20); // 弱った守り手
            for cell in [(4, 5), (6, 5), (5, 4)] {
                unit(&mut world, 2, cell, 100); // 守り手の他の隣を塞ぐ味方
            }
            let attacker = unit(&mut world, 2, (5, 3), 100);
            let cripple = unit(&mut world, 1, (5, 6), cripple_hp); // 守り手の正面の弱った敵
            if fresh {
                unit(&mut world, 1, (5, 8), 100); // 後ろの元気な敵
            }
            (world, holder, attacker, cripple)
        };
        // 射点 (6,6) から撃つ（反撃は小さいので 0 とする）
        let tile = GridPosition { x: 6, y: 6 };
        let (world, _, attacker, cripple) = setup(true, 5);
        assert!(kill_exposes_allies(
            &world,
            PlayerId(2),
            attacker,
            tile,
            cripple,
            0
        ));
        let (world, _, attacker, cripple) = setup(false, 5);
        assert!(
            !kill_exposes_allies(&world, PlayerId(2), attacker, tile, cripple, 0),
            "後ろに敵がいなければ、倒しても損失は増えない"
        );
        let (world, _, attacker, cripple) = setup(true, 100);
        assert!(
            !kill_exposes_allies(&world, PlayerId(2), attacker, tile, cripple, 0),
            "倒しきれない攻撃は対象外"
        );
    }

    /// 弱った敵（HP5）を倒してマスが空くと後ろの元気な敵に HP20 の味方が倒される場面では、
    /// `kill_added_loss_value` が味方の価値（HP20 分）を返し、HP5 の敵の価値を上回る。
    /// 後ろに敵がいなければ 0。
    #[test]
    fn kill_added_loss_value_exceeds_cripple_value_when_fresh_enemy_exposes_ally() {
        let setup = |fresh: bool| {
            let mut world = fixture();
            let _holder = unit(&mut world, 2, (5, 5), 20);
            for cell in [(4, 5), (6, 5), (5, 4)] {
                unit(&mut world, 2, cell, 100);
            }
            let attacker = unit(&mut world, 2, (5, 3), 100);
            let cripple = unit(&mut world, 1, (5, 6), 5);
            if fresh {
                unit(&mut world, 1, (5, 8), 100);
            }
            (world, attacker, cripple)
        };
        let tile = GridPosition { x: 6, y: 6 };
        let (world, attacker, cripple) = setup(true);
        let added = kill_added_loss_value(&world, PlayerId(2), attacker, tile, cripple, 0);
        let cripple_cost = world
            .get::<crate::components::UnitStats>(cripple)
            .unwrap()
            .cost;
        let cripple_value = u64::from(cripple_cost) * 5 / 100;
        assert!(
            added > cripple_value,
            "弱った敵を倒して増える自軍予測損失価値 ({added}) は、弱った敵の価値 ({cripple_value}) を上回る"
        );
        let (world, attacker, cripple) = setup(false);
        assert_eq!(
            kill_added_loss_value(&world, PlayerId(2), attacker, tile, cripple, 0),
            0,
            "後ろに敵がいなければ予測損失価値は増えない"
        );
    }

    /// 自軍の航空部隊を撃てる距離の敵（対空戦車）は航空部隊への損害の価値を持ち、届かない敵は持たない。
    #[test]
    fn air_threat_value_counts_enemies_that_can_hit_own_aircraft() {
        let mut world = fixture();
        unit_of(&mut world, 2, (5, 5), 100, UnitType::Bomber);
        let anti_air = unit_of(&mut world, 1, (5, 7), 100, UnitType::AntiAir);
        let far = unit(&mut world, 1, (5, 11), 100); // 歩兵: 移動力＋1 より遠い
        let views = units(&world, &HashSet::default());
        let view = |e: Entity| views.iter().find(|u| u.entity == e).unwrap();
        assert!(super::super::indirect_value::air_threat_value(&world, view(anti_air)) > 0);
        assert_eq!(
            super::super::indirect_value::air_threat_value(&world, view(far)),
            0
        );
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
