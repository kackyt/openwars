//! 次の敵手番の脅威の予測。
//!
//! 敵 1 部隊の攻撃は 1 回だけと数え、倒すのに必要な敵の数が少ない自軍から順に、射点の取り合いを
//! 考えて敵を割り当てる。敵の到達は、地形・ZOC・通行止め・燃料を含む実際の移動範囲で判定し、
//! 間接攻撃は今いる位置から届く範囲だけを数える。ダメージに乱数の上乗せは含めない。
//! 直接攻撃と間接攻撃の両方ができる敵（射程 1〜3 など）は、両方を数える。弾のない武器は使わないが、
//! 自分の拠点の上にいる敵は、手番の初めに補給を受けるので撃てる。
//!
//! V4 の安全な前進（`safe_advance`）と、助言の盤面分析が使う。どちらも今の盤面のまま手番を終えた
//! 場合の予測で、敵の生産や、敵が倒した後に空くマスは考えない。

use super::capture_completion::{UnitView, occupancy, reachable, units};
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, PlayerId, Property};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{DamageChart, Map};
use crate::systems::combat;
use crate::systems::movement::OccupantInfo;
use crate::systems::turn_management::is_resupplied_at_turn_start;
use bevy_ecs::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

type Cell = (usize, usize);

/// 自軍 1 部隊への脅威。`predicted_loss` のほかは、敵の割り当てによらない事実。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct UnitThreat {
    pub unit: Entity,
    /// 次の敵手番に攻撃が届く敵
    pub attackers: Vec<Entity>,
    /// この部隊だけを狙った場合に、倒すのに必要な最小の敵の数。全員でも倒せなければ `None`
    pub attackers_to_kill: Option<u32>,
    /// 1 発の最大ダメージ（乱数の上乗せなし）
    pub hardest_hit: u32,
    /// 敵を割り当てた結果、倒されると予測されるか
    pub predicted_loss: bool,
}

/// 次の敵手番の脅威。攻撃が届かない部隊とマスは含めない。
#[derive(Clone, PartialEq, Eq, Default, Debug)]
pub(crate) struct ThreatForecast {
    pub units: Vec<UnitThreat>,
    /// 攻撃が届くマスと、届く敵の数（行・列の順）
    pub cells: Vec<(GridPosition, u32)>,
}

/// 攻撃した相手の、戦闘後の見込み。`hp` が 0 ならいないものとして扱う。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct AttackedEnemy {
    pub unit: Entity,
    pub hp: u32,
    /// 反撃で使った分を引いた残弾
    pub ammo: (u32, u32),
}

/// 「この手を打った後」の仮定。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Assumption {
    pub unit: Entity,
    pub position: GridPosition,
    pub hp: u32,
    pub attacked: Option<AttackedEnemy>,
}

fn collect_views(
    world: &World,
    registry: &MasterDataRegistry,
    player: PlayerId,
    assumption: Option<&Assumption>,
) -> Vec<UnitView> {
    let mut all = units(world, &HashSet::default());
    if let Some(assumed) = assumption {
        for view in &mut all {
            if view.entity == assumed.unit {
                view.position = assumed.position;
                view.hp = assumed.hp;
            } else if let Some(enemy) = assumed.attacked.filter(|enemy| enemy.unit == view.entity) {
                view.hp = enemy.hp;
                view.ammo = enemy.ammo;
            }
        }
        all.retain(|view| view.hp > 0);
    }
    resupply_enemies(world, registry, player, &mut all);
    all
}

fn build_unit_threat(
    board: &Board<'_>,
    lost: &HashSet<Entity>,
    target: &UnitView,
    options: &[AttackOption],
) -> UnitThreat {
    UnitThreat {
        unit: target.entity,
        attackers: options
            .iter()
            .map(|o| board.enemies[o.enemy].entity)
            .collect(),
        attackers_to_kill: smallest_group(target.hp, options, |_| true, &HashMap::default())
            .map(|group| group.len() as u32),
        hardest_hit: options.iter().map(|o| o.damage).max().unwrap_or(0),
        predicted_loss: lost.contains(&target.entity),
    }
}

/// 次の敵手番の脅威を、敵の実際の残弾で予測する。
pub(crate) fn forecast(
    world: &World,
    player: PlayerId,
    assumption: Option<&Assumption>,
) -> ThreatForecast {
    let (Some(map), Some(registry), Some(chart)) = (
        world.get_resource::<Map>(),
        world.get_resource::<MasterDataRegistry>(),
        world.get_resource::<DamageChart>(),
    ) else {
        return ThreatForecast::default();
    };
    let all = collect_views(world, registry, player, assumption);
    // 同じ敵の到達は、部隊への攻撃とマスの両方で使う
    let occupied = occupancy(all.iter());
    let reaches: HashMap<Entity, BTreeSet<Cell>> = all
        .iter()
        .filter(|u| u.owner != player && u.stats.min_range <= 1)
        .map(|enemy| (enemy.entity, reachable(map, registry, &occupied, enemy)))
        .collect();
    let board = Board::new(map, registry, chart, &all, player, |enemy, _| {
        reaches[&enemy.entity].clone()
    });
    let lost = board.losses();
    let units = board
        .own
        .iter()
        .zip(&board.options)
        .filter(|(_, options)| !options.is_empty())
        .map(|(target, options)| build_unit_threat(&board, &lost, target, options))
        .collect();

    let mut cells: BTreeMap<Cell, u32> = BTreeMap::new();
    for enemy in board.enemies.iter().filter(|e| board.is_armed(e)) {
        for (x, y) in attacked_cells(map, enemy, reaches.get(&enemy.entity), &occupied) {
            *cells.entry((y, x)).or_default() += 1;
        }
    }
    let cells = cells
        .into_iter()
        .map(|((y, x), count)| (GridPosition { x, y }, count))
        .collect();
    ThreatForecast { units, cells }
}

/// 味方の移動後の配置で、攻撃が届く部隊と損失の見込みを調べる。
/// 退避で空いたマスや移動後の ZOC を敵の到達判定に反映する。
pub(crate) fn after_relocations(
    world: &World,
    player: PlayerId,
    positions: &HashMap<Entity, GridPosition>,
) -> Vec<(Entity, bool)> {
    let map = world.resource::<Map>();
    let registry = world.resource::<MasterDataRegistry>();
    let chart = world.resource::<DamageChart>();
    let mut all = collect_views(world, registry, player, None);
    for unit in &mut all {
        if let Some(at) = positions.get(&unit.entity) {
            unit.position = *at;
        }
    }
    let board = Board::new(map, registry, chart, &all, player, |enemy, occupied| {
        reachable(map, registry, occupied, enemy)
    });
    let lost = board.losses();
    board
        .own
        .iter()
        .zip(&board.options)
        .filter(|(_, options)| !options.is_empty())
        .map(|(unit, _)| (unit.entity, lost.contains(&unit.entity)))
        .collect()
}

/// 指定した仮定の 1 部隊についてのみ脅威を返す。
///
/// 全軍割り当て（`predicted_loss`）は `forecast` と同じ条件で計算しつつ、
/// 呼び出し側が使わない全マップの攻撃範囲走査（`cells`）と他部隊の最小撃破数探索を省く。
/// 直接攻撃の敵の到達探索も `Board::new` の遅延ガード（`max_movement + 1`）に任せることで、
/// 遠方の敵の経路探索と事前 `reaches` 構築・複製を省く。
pub(crate) fn forecast_unit(
    world: &World,
    player: PlayerId,
    assumption: &Assumption,
) -> Option<UnitThreat> {
    let (Some(map), Some(registry), Some(chart)) = (
        world.get_resource::<Map>(),
        world.get_resource::<MasterDataRegistry>(),
        world.get_resource::<DamageChart>(),
    ) else {
        return None;
    };
    let all = collect_views(world, registry, player, Some(assumption));
    let board = Board::new(map, registry, chart, &all, player, |enemy, occupied| {
        reachable(map, registry, occupied, enemy)
    });
    let lost = board.losses();
    let (target, options) = board
        .own
        .iter()
        .zip(&board.options)
        .find(|(target, _)| target.entity == assumption.unit)?;
    if options.is_empty() {
        return None;
    }
    Some(build_unit_threat(&board, &lost, target, options))
}

/// 敵の残弾を、次の敵手番の初めに拠点で補給を受けた後の値にする。補給輸送車による補給は見込まない。
pub(in crate::ai::v4) fn resupply_enemies(
    world: &World,
    registry: &MasterDataRegistry,
    player: PlayerId,
    all: &mut [UnitView],
) {
    let full = |unit: &UnitView| (unit.stats.max_ammo1, unit.stats.max_ammo2);
    let mut short = all
        .iter_mut()
        .filter(|unit| unit.owner != player && unit.ammo != full(unit))
        .peekable();
    if short.peek().is_none() {
        return;
    }
    let properties = world
        .iter_entities()
        .filter_map(|entity| {
            let property = entity.get::<Property>()?;
            Some((*entity.get()?, property.terrain, property.owner_id))
        })
        .collect::<Vec<_>>();
    for unit in short {
        if is_resupplied_at_turn_start(
            registry,
            unit.stats.unit_type,
            unit.owner,
            unit.position,
            properties.iter().copied(),
        ) {
            unit.ammo = full(unit);
        }
    }
}

/// 敵 1 部隊の攻撃が届くマス。
fn attacked_cells(
    map: &Map,
    enemy: &UnitView,
    reach: Option<&BTreeSet<Cell>>,
    occupied: &HashMap<Cell, OccupantInfo>,
) -> BTreeSet<Cell> {
    let from = (enemy.position.x, enemy.position.y);
    // 動かずに撃てる範囲。隣だけなら、直接攻撃の到達に含まれる
    let range = enemy.stats.min_range.max(1)..=enemy.stats.max_range;
    let standing = (0..map.height)
        .flat_map(|y| (0..map.width).map(move |x| (x, y)))
        .filter(|&(x, y)| range.contains(&map.distance(from.0, from.1, x, y)));
    let Some(reach) = reach else {
        return standing.collect();
    };
    reach
        .iter()
        .filter(|cell| !occupied.contains_key(cell))
        .chain(std::iter::once(&from))
        .flat_map(|&(x, y)| map.get_adjacent(x, y))
        .chain(standing)
        .collect()
}

/// 次の敵手番に倒されると予測される自軍。`reach_of` は直接攻撃の敵の到達。
pub(in crate::ai::v4) fn predicted_losses(
    map: &Map,
    registry: &MasterDataRegistry,
    chart: &DamageChart,
    all: &[UnitView],
    player: PlayerId,
    reach_of: impl Fn(&UnitView, &HashMap<Cell, OccupantInfo>) -> BTreeSet<Cell>,
) -> HashSet<Entity> {
    Board::new(map, registry, chart, all, player, reach_of).losses()
}

/// 自軍 1 部隊に対する、敵 1 部隊の攻撃。
struct AttackOption {
    damage: u32,
    /// `Board::enemies` の添字
    enemy: usize,
    /// 攻撃できる射点
    tiles: Vec<Cell>,
}

/// 両軍の部隊と、自軍ごとの攻撃候補。
struct Board<'a> {
    registry: &'a MasterDataRegistry,
    chart: &'a DamageChart,
    own: Vec<&'a UnitView>,
    enemies: Vec<&'a UnitView>,
    /// `own` と同じ並び
    options: Vec<Vec<AttackOption>>,
}

impl<'a> Board<'a> {
    fn new(
        map: &Map,
        registry: &'a MasterDataRegistry,
        chart: &'a DamageChart,
        all: &'a [UnitView],
        player: PlayerId,
        reach_of: impl Fn(&UnitView, &HashMap<Cell, OccupantInfo>) -> BTreeSet<Cell>,
    ) -> Self {
        let occupied = occupancy(all.iter());
        let (own, enemies): (Vec<_>, Vec<_>) = all.iter().partition(|u| u.owner == player);
        let mut board = Self {
            registry,
            chart,
            options: own.iter().map(|_| Vec::new()).collect(),
            own,
            enemies,
        };
        let defense = |cell: GridPosition| {
            map.get_terrain(cell.x, cell.y)
                .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain))
        };
        for (e, enemy) in board.enemies.iter().enumerate() {
            let from = (enemy.position.x, enemy.position.y);
            let distance = |to: GridPosition| map.distance(from.0, from.1, to.x, to.y);
            if enemy.stats.min_range > 1 {
                for (t, target) in board.own.iter().enumerate() {
                    let d = distance(target.position);
                    if (enemy.stats.min_range..=enemy.stats.max_range).contains(&d) {
                        let damage = board.damage(enemy, target, defense(target.position), d);
                        if damage > 0 {
                            board.options[t].push(AttackOption {
                                damage,
                                enemy: e,
                                tiles: vec![from],
                            });
                        }
                    }
                }
                continue;
            }
            // 直接攻撃: 届く範囲にいる自軍がいるときだけ到達を求める
            let near =
                |target: &&UnitView| distance(target.position) <= enemy.stats.max_movement + 1;
            if !board.own.iter().any(near) {
                continue;
            }
            let reach = reach_of(enemy, &occupied);
            for (t, target) in board.own.iter().enumerate() {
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
                let damage = board.damage(enemy, target, defense(target.position), 1);
                if damage > 0 {
                    board.options[t].push(AttackOption {
                        damage,
                        enemy: e,
                        tiles,
                    });
                }
            }
        }
        board.add_standing_fire(map);
        board
    }

    /// 直接攻撃の敵が、動かずに離れた自軍を撃つ攻撃を足す。
    fn add_standing_fire(&mut self, map: &Map) {
        for (e, enemy) in self.enemies.iter().enumerate() {
            // 間接攻撃だけの敵は `new` で数えている
            if enemy.stats.min_range > 1 {
                continue;
            }
            let from = enemy.position;
            for (t, target) in self.own.iter().enumerate() {
                let at = target.position;
                let distance = map.distance(from.x, from.y, at.x, at.y);
                if !(2..=enemy.stats.max_range).contains(&distance) {
                    continue;
                }
                let defense = map.get_terrain(at.x, at.y).map_or(0, |terrain| {
                    self.registry.get_terrain_defense_bonus(terrain)
                });
                let damage = self.damage(enemy, target, defense, distance);
                if damage == 0 {
                    continue;
                }
                let tile = (from.x, from.y);
                match self.options[t].iter_mut().find(|o| o.enemy == e) {
                    // 攻撃は 1 回なので、痛い方だけを残す。同じなら射点の選択肢が増える
                    Some(option) if option.damage > damage => {}
                    Some(option) if option.damage == damage => option.tiles.push(tile),
                    Some(option) => {
                        option.damage = damage;
                        option.tiles = vec![tile];
                    }
                    None => self.options[t].push(AttackOption {
                        damage,
                        enemy: e,
                        tiles: vec![tile],
                    }),
                }
            }
        }
    }

    fn damage(&self, enemy: &UnitView, target: &UnitView, defense: u32, distance: u32) -> u32 {
        combat::get_expected_damage(
            &enemy.stats,
            enemy.hp,
            enemy.ammo,
            &target.stats,
            defense,
            distance,
            self.registry,
            self.chart,
            false,
        )
    }

    /// 今の残弾で、自軍のどれかを傷つけられる敵か。
    fn is_armed(&self, enemy: &UnitView) -> bool {
        let distance = enemy.stats.min_range.max(1);
        self.own
            .iter()
            .any(|target| self.damage(enemy, target, 0, distance) > 0)
    }

    /// 倒される自軍を、必要な敵の数が少ない順に決める（同数なら先に見つけた自軍）。各敵は 1 回だけ使う。
    fn losses(&self) -> HashSet<Entity> {
        let mut used = vec![false; self.enemies.len()];
        let mut dead = HashSet::default();
        let mut chosen: HashMap<usize, Vec<Cell>> = HashMap::default();
        loop {
            let mut best: Option<(usize, Vec<usize>)> = None;
            for (t, target) in self.own.iter().enumerate() {
                if dead.contains(&target.entity) {
                    continue;
                }
                let group = smallest_group(target.hp, &self.options[t], |e| !used[e], &chosen);
                if let Some(group) = group
                    && best.as_ref().is_none_or(|(_, b)| group.len() < b.len())
                {
                    best = Some((t, group));
                }
            }
            let Some((t, group)) = best else {
                return dead;
            };
            dead.insert(self.own[t].entity);
            for option in self.options[t].iter().filter(|o| group.contains(&o.enemy)) {
                used[option.enemy] = true;
                chosen.insert(option.enemy, option.tiles.clone());
            }
        }
    }
}

/// HP `hp` の部隊を倒すのに必要な最小の敵の組。倒せなければ `None`。
///
/// 射点は 1 部隊に 1 マスで、`chosen` は他の自軍を倒すのに使う敵とその射点。
fn smallest_group(
    hp: u32,
    options: &[AttackOption],
    free: impl Fn(usize) -> bool,
    chosen: &HashMap<usize, Vec<Cell>>,
) -> Option<Vec<usize>> {
    let mut available = options.iter().filter(|o| free(o.enemy)).collect::<Vec<_>>();
    available.sort_by_key(|o| std::cmp::Reverse((o.damage, o.enemy)));
    let mut total = 0;
    let mut group = Vec::new();
    let mut trial = chosen.clone();
    for option in available {
        trial.insert(option.enemy, option.tiles.clone());
        if !assignable(&trial) {
            trial.remove(&option.enemy);
            continue;
        }
        group.push(option.enemy);
        total += option.damage;
        if total >= hp {
            return Some(group);
        }
    }
    None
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
    use crate::ai::v4::capture_completion::safe_advance::tests::{fixture, unit, unit_of};
    use crate::components::Ammo;
    use crate::resources::{Terrain, UnitType};

    const ME: PlayerId = PlayerId(2);

    fn at((x, y): Cell) -> GridPosition {
        GridPosition { x, y }
    }

    fn set_terrain(world: &mut World, cells: impl IntoIterator<Item = Cell>, terrain: Terrain) {
        let mut map = world.resource_mut::<Map>();
        let width = map.width;
        for (x, y) in cells {
            map.tiles[y * width + x] = terrain;
        }
    }

    /// 敵の攻撃が届くマスに数えられているか。
    fn is_attacked(forecast: &ThreatForecast, cell: Cell) -> bool {
        forecast.cells.iter().any(|(c, _)| *c == at(cell))
    }

    #[test]
    fn enemies_blocked_by_terrain_are_not_counted() {
        let mut world = fixture();
        set_terrain(&mut world, (0..12).map(|y| (5, y)), Terrain::Sea);
        unit(&mut world, 1, (6, 5), 100);
        unit(&mut world, 2, (4, 5), 100);
        let result = forecast(&world, ME, None);
        assert!(result.units.is_empty());
        assert!(!is_attacked(&result, (4, 5)));
        assert!(is_attacked(&result, (7, 5)));
    }

    #[test]
    fn one_enemy_is_used_only_once() {
        let mut world = fixture();
        unit(&mut world, 1, (5, 5), 100);
        unit(&mut world, 2, (4, 5), 10);
        unit(&mut world, 2, (6, 5), 10);
        let threats = forecast(&world, ME, None).units;
        assert_eq!(threats.len(), 2);
        assert!(threats.iter().all(|t| t.attackers.len() == 1));
        assert_eq!(threats.iter().filter(|t| t.predicted_loss).count(), 1);
    }

    #[test]
    fn attackers_need_separate_tiles() {
        let mut world = fixture();
        // (0,0) の隣は (1,0) と (0,1)。(0,1) は海なので、射点は 1 つだけ
        set_terrain(&mut world, [(0, 1)], Terrain::Sea);
        unit(&mut world, 2, (0, 0), 60);
        unit(&mut world, 1, (2, 0), 100);
        unit(&mut world, 1, (1, 1), 100);
        let threats = forecast(&world, ME, None).units;
        assert_eq!(threats[0].attackers.len(), 2);
        assert_eq!(threats[0].attackers_to_kill, None);
        assert!(!threats[0].predicted_loss);
    }

    #[test]
    fn facts_do_not_depend_on_the_assignment() {
        let mut world = fixture();
        let me = unit(&mut world, 2, (5, 5), 60);
        unit(&mut world, 1, (5, 7), 100);
        unit(&mut world, 1, (7, 5), 100);
        // 敵の 1 体は、1 体で倒せる弱った味方に回る
        unit(&mut world, 2, (8, 5), 1);
        let threats = forecast(&world, ME, None).units;
        let threat = threats.iter().find(|t| t.unit == me).unwrap();
        assert_eq!(threat.attackers_to_kill, Some(2));
        assert_eq!(threat.hardest_hit, 43);
        assert!(!threat.predicted_loss);
    }

    #[test]
    fn assumption_moves_the_unit_and_removes_a_killed_enemy() {
        let mut world = fixture();
        let me = unit(&mut world, 2, (0, 0), 100);
        let enemy = unit(&mut world, 1, (8, 8), 100);
        assert!(forecast(&world, ME, None).units.is_empty());
        let mut assumed = Assumption {
            unit: me,
            position: at((8, 7)),
            hp: 40,
            attacked: None,
        };
        let threats = forecast(&world, ME, Some(&assumed)).units;
        assert_eq!(threats[0].attackers, vec![enemy]);
        assert!(threats[0].predicted_loss);
        assumed.attacked = Some(AttackedEnemy {
            unit: enemy,
            hp: 0,
            ammo: (9, 0),
        });
        assert_eq!(
            forecast(&world, ME, Some(&assumed)),
            ThreatForecast::default()
        );
    }

    #[test]
    fn a_direct_attacker_also_fires_from_where_it_stands() {
        let mut world = fixture();
        let near = unit(&mut world, 2, (5, 3), 100);
        let far = unit(&mut world, 2, (1, 5), 100);
        let tank = unit_of(&mut world, 1, (5, 5), 100, UnitType::TankZ);
        let threatened = |world: &World| {
            let units = forecast(world, ME, None).units;
            units.iter().map(|t| t.unit).collect::<Vec<_>>()
        };
        // 動けるなら、隣まで進んでどちらも攻撃できる
        assert_eq!(threatened(&world), vec![near, far]);
        // 燃料がなければ、今の位置から距離 3 までだけに届く
        world
            .get_mut::<crate::components::Fuel>(tank)
            .unwrap()
            .current = 0;
        assert_eq!(threatened(&world), vec![near]);
        let result = forecast(&world, ME, None);
        assert_eq!(result.units[0].attackers, vec![tank]);
        assert!(result.units[0].hardest_hit > 0);
        assert!(is_attacked(&result, (5, 2)));
        assert!(!is_attacked(&result, (5, 1)));
    }

    #[test]
    fn an_enemy_without_ammo_is_no_threat() {
        let mut world = fixture();
        unit(&mut world, 2, (5, 5), 100);
        let gun = unit_of(&mut world, 1, (5, 9), 100, UnitType::Artillery);
        assert_eq!(forecast(&world, ME, None).units.len(), 1);
        let mut ammo = world.get_mut::<Ammo>(gun).unwrap();
        (ammo.ammo1, ammo.ammo2) = (0, 0);
        assert_eq!(forecast(&world, ME, None), ThreatForecast::default());

        // 自分の都市の上なら、手番の初めに補給を受けて撃てる。相手の都市では補給を受けない
        for (owner, threatened) in [(2, 0), (1, 1)] {
            let city = Property::new(Terrain::City, Some(PlayerId(owner)), 200);
            let site = world.spawn((at((5, 9)), city)).id();
            assert_eq!(forecast(&world, ME, None).units.len(), threatened);
            world.despawn(site);
        }
    }

    #[test]
    fn forecast_unit_matches_full_forecast_for_the_target_unit() {
        let mut world = fixture();
        let me = unit(&mut world, 2, (5, 5), 60);
        // 別の味方（弱った部隊）と遠方の敵（到達探索のスキップ対象）を置いて競合と遅延ガードの両方を確かめる
        unit(&mut world, 2, (8, 5), 1);
        unit(&mut world, 1, (5, 7), 100);
        unit(&mut world, 1, (7, 5), 100);
        unit(&mut world, 1, (11, 11), 100);
        let assumed = Assumption {
            unit: me,
            position: at((5, 5)),
            hp: 60,
            attacked: None,
        };
        let expected = forecast(&world, ME, Some(&assumed))
            .units
            .into_iter()
            .find(|t| t.unit == me);
        assert_eq!(forecast_unit(&world, ME, &assumed), expected);
        assert!(expected.is_some());

        // 脅威がない位置に移動した場合も None で一致する
        let safe = Assumption {
            position: at((0, 0)),
            ..assumed
        };
        assert_eq!(forecast_unit(&world, ME, &safe), None);
        assert!(
            forecast(&world, ME, Some(&safe))
                .units
                .iter()
                .all(|t| t.unit != me)
        );
    }
}
