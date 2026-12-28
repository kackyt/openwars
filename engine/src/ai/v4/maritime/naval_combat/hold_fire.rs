//! 戦艦が撃たずに、他の部隊へ任せる敵の判断（歩兵と装甲車だけが渡れる隘路の盤面）。
//!
//! 戦艦の主砲は6発で、撃ち尽くすと自軍の港まで補給に戻り、平均で5手番ほど撃てない。安い歩兵に
//! 弾を使うと、戦車や自走砲を撃つ弾が足りなくなる。そこで、まだ動いていない他の部隊だけで
//! 倒しきれる敵の歩兵しか狙えない戦艦は、他の部隊が動き終わるまで待つ。歩兵が残っていれば、
//! そのとき撃つので、任せたまま撃ち漏らすことはない。
//!
//! 次の敵は任せず、今までどおり戦艦が先に撃つ。
//!
//! - 歩兵以外。戦艦の間接攻撃は反撃を受けないので、戦車や自走砲は戦艦が撃つ方がよい。
//! - 倒すと、装甲車が敵の生産拠点へより近づける歩兵。装甲車に倒させると、その装甲車の手番が
//!   攻撃で終わり、奥へ進めない。

use super::NavalBoard;
use crate::ai::context::board::BoardUnit;
use crate::collections::{HashMap, HashSet};
use crate::components::EntityId;
use crate::resources::MovementType;
use crate::systems::movement::{
    OccupantInfo, calculate_reachable_tile_costs, get_valid_movement_cost,
};
use bevy_ecs::prelude::Entity;
use std::cell::LazyCell;
use std::collections::BTreeSet;

/// 盤面のセル座標。
type Cell = (usize, usize);

/// 敵1体を攻撃できる部隊。
struct Attacker {
    entity: Entity,
    /// 乱数を除いた損害（HP）。
    damage: u32,
    /// 敵を攻撃できるマス。
    cells: Vec<Cell>,
}

impl NavalBoard<'_> {
    /// 他の部隊に任せる敵の歩兵。`ready` は行動できる戦艦、`skip` はこの手番に動かせない部隊。
    ///
    /// 1部隊は1体の敵にだけ数え、戦艦が撃っても戦果の小さい敵から順に割り当てる。
    pub(super) fn infantry_left_to_others(
        &self,
        ready: &HashSet<Entity>,
        skip: &HashSet<Entity>,
    ) -> HashSet<Entity> {
        let mut targets: Vec<(u32, &BoardUnit)> = self
            .enemies
            .iter()
            .filter(|enemy| enemy.stats.movement_type == MovementType::Infantry)
            .filter_map(|enemy| {
                let best_shot = self
                    .shots_at(enemy, ready)
                    .filter(|damage| *damage > 0)
                    .map(|damage| self.target_value(enemy, damage))
                    .max()?;
                Some((best_shot, *enemy))
            })
            .collect();
        if targets.is_empty() {
            return HashSet::default();
        }
        targets.sort_by_key(|(best_shot, enemy)| (*best_shot, enemy.position.x, enemy.position.y));

        let others: Vec<(&BoardUnit, Vec<Cell>)> = self
            .unacted_others(skip)
            .map(|unit| {
                let cells = if unit.stats.min_range <= 1 {
                    self.stops(unit, self.occupancy)
                } else {
                    // 間接部隊は、移動した手番には撃てない。
                    vec![(unit.position.x, unit.position.y)]
                };
                (unit, cells)
            })
            .collect();
        let mut used: HashSet<Entity> = HashSet::default();
        let mut left = HashSet::default();
        // 経路の計算は重く、敵によって変わらないので、要るときに1回だけ求める。
        let travel = LazyCell::new(|| self.travel_to_enemy_production());
        for (_, enemy) in targets {
            if let Some(squad) = self.squad_to_destroy(enemy, &others, &used)
                && !self.opens_the_way(enemy, ready, skip, &travel)
            {
                left.insert(enemy.entity);
                used.extend(squad);
            }
        }
        left
    }

    /// `others` のうち `used` 以外で、`enemy` を乱数によらず倒しきれる部隊の組。損害の大きい部隊から
    /// 選ぶ。倒しきれなければNone。
    fn squad_to_destroy(
        &self,
        enemy: &BoardUnit,
        others: &[(&BoardUnit, Vec<Cell>)],
        used: &HashSet<Entity>,
    ) -> Option<Vec<Entity>> {
        let mut attackers: Vec<Attacker> = others
            .iter()
            .filter(|(unit, _)| !used.contains(&unit.entity))
            .filter_map(|(unit, cells)| self.attacker(unit, cells, enemy))
            .collect();
        attackers.sort_by_key(|attacker| {
            (
                std::cmp::Reverse(attacker.damage),
                attacker.entity.id_bits(),
            )
        });
        let mut seats: HashMap<Cell, usize> = HashMap::default();
        let mut squad = Vec::new();
        let mut total = 0;
        for (index, attacker) in attackers.iter().enumerate() {
            if !take_seat(index, &attackers, &mut seats, &mut HashSet::default()) {
                continue;
            }
            squad.push(attacker.entity);
            total += attacker.damage;
            if total >= enemy.health.unwrap_or(100) {
                return Some(squad);
            }
        }
        None
    }

    /// `cells` のどれかに止まった `unit` が `enemy` を攻撃する場合の、損害と攻撃できるマス。
    /// 直接攻撃の部隊は敵の隣から攻撃する。
    fn attacker(&self, unit: &BoardUnit, cells: &[Cell], enemy: &BoardUnit) -> Option<Attacker> {
        let range = if unit.stats.min_range <= 1 {
            1..=1
        } else {
            unit.stats.min_range..=unit.stats.max_range
        };
        let distance = |cell: &Cell| {
            self.board
                .map
                .distance(cell.0, cell.1, enemy.position.x, enemy.position.y)
        };
        let cells: Vec<Cell> = cells
            .iter()
            .copied()
            .filter(|cell| range.contains(&distance(cell)))
            .collect();
        let damage = self.expected_damage(unit, enemy, enemy.position, distance(cells.first()?));
        (damage > 0).then_some(Attacker {
            entity: unit.entity,
            damage,
            cells,
        })
    }

    /// 戦艦が `enemy` を倒すと、まだ動いていない装甲車が、この手番に敵の生産拠点へより近づけるか。
    /// 撃てる戦艦が全部撃っても倒しきれない敵なら偽。`travel` は各セルから敵の生産拠点へ移るコスト。
    fn opens_the_way(
        &self,
        enemy: &BoardUnit,
        ready: &HashSet<Entity>,
        skip: &HashSet<Entity>,
        travel: &LazyCell<HashMap<Cell, u32>, impl FnOnce() -> HashMap<Cell, u32>>,
    ) -> bool {
        if self.shots_at(enemy, ready).sum::<u32>() < enemy.health.unwrap_or(100) {
            return false;
        }
        let mut cleared = self.occupancy.clone();
        cleared.remove(&(enemy.position.x, enemy.position.y));
        let closest = |unit: &BoardUnit, occupancy: &HashMap<Cell, OccupantInfo>| {
            self.stops(unit, occupancy)
                .iter()
                .filter_map(|cell| travel.get(cell).copied())
                .min()
                .unwrap_or(u32::MAX)
        };
        self.unacted_others(skip)
            .filter(|unit| unit.stats.movement_type == MovementType::ArmoredCar)
            .any(|unit| closest(unit, &cleared) < closest(unit, self.occupancy))
    }

    /// 部隊の居ない盤面で、装甲車が各セルから最寄りの敵の生産拠点へ移るコスト。
    fn travel_to_enemy_production(&self) -> HashMap<Cell, u32> {
        let map = &self.board.map;
        let mut travel: HashMap<Cell, u32> = HashMap::default();
        let mut open: BTreeSet<(u32, Cell)> = BTreeSet::new();
        for property in self.board.properties.iter().filter(|property| {
            property.owner != Some(self.player_id) && self.board.is_producing(property)
        }) {
            let cell = (property.position.x, property.position.y);
            travel.insert(cell, 0);
            open.insert((0, cell));
        }
        // 拠点から逆にたどる。隣のセルから `cell` へ移るコストは、`cell` の地形で決まる。
        while let Some((cost, cell)) = open.pop_first() {
            let Some(enter) = map.get_terrain(cell.0, cell.1).and_then(|terrain| {
                get_valid_movement_cost(&self.board.registry, MovementType::ArmoredCar, terrain)
            }) else {
                continue;
            };
            for next in map.get_adjacent(cell.0, cell.1) {
                let through = cost + enter;
                if travel.get(&next).is_none_or(|known| through < *known) {
                    travel.insert(next, through);
                    open.insert((through, next));
                }
            }
        }
        travel
    }

    /// `ready` の戦艦それぞれが、今の位置から `enemy` に与える損害（撃てなければ0）。
    fn shots_at<'b>(
        &'b self,
        enemy: &'b BoardUnit,
        ready: &'b HashSet<Entity>,
    ) -> impl Iterator<Item = u32> + 'b {
        self.board
            .units
            .iter()
            .filter(|ship| ready.contains(&ship.entity))
            .map(|ship| {
                let distance = self.distance(ship.position, enemy.position);
                self.expected_damage(ship, enemy, enemy.position, distance)
            })
    }

    /// まだ動いていない、艦船以外の自軍の部隊。
    fn unacted_others<'b>(
        &'b self,
        skip: &'b HashSet<Entity>,
    ) -> impl Iterator<Item = &'b BoardUnit> + 'b {
        self.board.units.iter().filter(|unit| {
            unit.owner == self.player_id
                && unit.is_deployed()
                && unit.action_completed == Some(false)
                && !skip.contains(&unit.entity)
                && unit.stats.movement_type != MovementType::Ship
        })
    }

    /// 占有 `occupancy` の盤面で、部隊がこの手番に止まれるマス（今の位置を含む）。
    fn stops(&self, unit: &BoardUnit, occupancy: &HashMap<Cell, OccupantInfo>) -> Vec<Cell> {
        let at = (unit.position.x, unit.position.y);
        calculate_reachable_tile_costs(
            &self.board.map,
            occupancy,
            at,
            unit.stats.movement_type,
            unit.stats.max_movement,
            unit.fuel.unwrap_or(unit.stats.max_fuel),
            unit.owner,
            unit.stats.unit_type,
            &self.board.registry,
        )
        .into_keys()
        .filter(|cell| *cell != at && !occupancy.contains_key(cell))
        .chain(std::iter::once(at))
        .collect()
    }
}

/// `attackers[index]` に、敵を攻撃できる空いた1マスを割り当てる。空きが無ければ、先に割り当てた
/// 部隊を別のマスへ移して空ける。空けられなければ偽。
fn take_seat(
    index: usize,
    attackers: &[Attacker],
    seats: &mut HashMap<Cell, usize>,
    tried: &mut HashSet<Cell>,
) -> bool {
    for cell in &attackers[index].cells {
        if !tried.insert(*cell) {
            continue;
        }
        let free = match seats.get(cell).copied() {
            None => true,
            Some(other) => take_seat(other, attackers, seats, tried),
        };
        if free {
            seats.insert(*cell, index);
            return true;
        }
    }
    false
}
