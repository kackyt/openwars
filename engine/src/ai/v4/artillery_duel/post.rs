//! 間接部隊の位置取り。
//!
//! 今いるセルから撃ち続ける場合と、別のセルへ移って撃つ場合を、同じ期間に敵が失う価値で比べる。
//! 砲台は燃料が1しかないので、補給を受けられる拠点か補給輸送車が無いと、2手番以上は歩けない。

use super::field::Cell;
use super::{Duel, Foe, Gun, is_gun, move_to};
use crate::ai::command::AiCommand;
use crate::collections::{HashMap, HashSet};
use crate::components::UnitStats;
use crate::systems::movement::calculate_reachable_tile_costs_and_fuel;
use bevy_ecs::prelude::Entity;
use std::cmp::Reverse;

/// 別のセルへ動く方が得な間接部隊を、1体だけ動かす。
pub(super) fn decide(duel: &Duel, guns: &[Gun], foes: &[Foe]) -> Option<(Entity, AiCommand)> {
    let spare = duel.trucks_have_spare_capacity(guns);
    // 拠点の外に居る部隊は、もう補給輸送車の受け持ちに入っている。
    let has_truck = duel.has_truck();
    guns.iter().filter(|gun| gun.ready).find_map(|gun| {
        let resupplied = spare || (has_truck && !duel.supplies(gun.cell));
        let plan = Outlook::new(duel, guns, foes, Some(gun.entity)).plan(gun, resupplied);
        Some(move_to(gun, plan.step?))
    })
}

/// 自軍の拠点が、手番の始めに回復させるHP（`turn_management` の物件による修理）。
const PROPERTY_REPAIR_HP: u32 = 20;

/// 間接部隊1体のこれからの動き方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Plan {
    /// 期間全体で敵が失う価値の見込み。早く失わせるほど大きい（[`Outlook::total`]）。
    pub(super) total: u64,
    /// 射撃位置に着くまでの手番数。とどまるなら0。
    turns: u32,
    /// 動く方が得なときの、次の1歩のセル。
    pub(super) step: Option<Cell>,
}

/// 間接部隊1体を足したときに、セルごとに見込める撃ち合いの成果。
pub(super) struct Outlook<'a> {
    duel: &'a Duel,
    foes: Vec<Target>,
    /// 手番ごとの、ほかの間接部隊が撃った後の敵のHP（`foes` の順）。
    left: Vec<Vec<u32>>,
    /// 今は空いている敵の生産拠点に現れる敵と、1手番に現れる価値のうちこの部隊の取り分。
    arrivals: Vec<(Foe, u64)>,
    occupied: Vec<Cell>,
}

/// 試算に使う敵1体。
struct Target {
    foe: Foe,
    /// HPを1減らすごとに敵が失う価値。
    value_per_hp: u64,
    /// 敵が間接部隊なら、それが今撃てる自軍のほかの間接部隊の数。
    rivals: Option<u32>,
}

impl<'a> Outlook<'a> {
    pub(super) fn new(duel: &'a Duel, guns: &[Gun], foes: &[Foe], except: Option<Entity>) -> Self {
        let others: Vec<&Gun> = guns
            .iter()
            .filter(|gun| Some(gun.entity) != except)
            .collect();
        let targets: Vec<Target> = foes
            .iter()
            .map(|foe| Target {
                value_per_hp: duel.loss(foe, foe.hp) / u64::from(foe.hp.max(1)),
                rivals: is_gun(&foe.stats).then(|| {
                    others
                        .iter()
                        .filter(|gun| duel.incoming(foe, &gun.stats, gun.cell) > 0)
                        .count() as u32
                }),
                foe: foe.clone(),
            })
            .collect();
        let sites = duel.production_sites(false);
        let arrival_value = duel.income(false) / (sites.len().max(1) as u64);
        // 現れる敵は、最も遠くから撃ってくる間接部隊とみなす。
        let model = duel
            .units
            .0
            .values()
            .filter(|stats| is_gun(stats))
            .max_by_key(|stats| (stats.max_range, stats.cost, stats.unit_type as usize));
        let arrivals = model.map_or_else(Vec::new, |stats| {
            sites
                .into_iter()
                .filter(|site| foes.iter().all(|foe| foe.cell != *site))
                .map(|cell| {
                    let foe = Foe {
                        entity: None,
                        cell,
                        stats: stats.clone(),
                        hp: 100,
                    };
                    // 同じ拠点を撃てるほかの間接部隊と分け合う。狙う部隊が足りていれば取り分は
                    // 小さくなり、余った部隊は拠点から離れて隠れた敵を撃ちに行く。
                    let sharing = others
                        .iter()
                        .filter(|gun| {
                            let full = (gun.stats.max_ammo1, gun.stats.max_ammo2);
                            duel.hit(&gun.stats, 100, full, gun.cell, &foe) > 0
                        })
                        .count() as u64;
                    (foe, arrival_value / (sharing + 1))
                })
                .collect()
        });
        let horizon = others
            .iter()
            .map(|gun| horizon(&gun.stats))
            .max()
            .unwrap_or(0);
        Self {
            left: volleys(duel, &others, &targets, horizon),
            foes: targets,
            duel,
            arrivals,
            occupied: duel
                .deployed()
                .filter(|unit| Some(unit.entity) != except)
                .map(super::cell_of)
                .collect(),
        }
    }

    /// `gun` がとどまる場合と、着けるセルへ移る場合のうち、最も得な動き方。
    /// `resupplied` は、拠点でないセルでも補給輸送車から補給を受けられるか。
    pub(super) fn plan(&self, gun: &Gun, resupplied: bool) -> Plan {
        self.plan_from(gun, 0, resupplied)
    }

    /// 新しく作った `stats` の部隊が、`site` から最も得に動いたときの価値。同じ価値なら、早く
    /// 射撃位置に着く方が大きい（拠点の外では弾薬の数で打ち止めになり、遅れが価値に表れない）。
    pub(super) fn purchase_value(
        &self,
        stats: &UnitStats,
        site: Cell,
        resupplied: bool,
    ) -> (u64, Reverse<u32>) {
        let gun = Gun {
            entity: Entity::PLACEHOLDER,
            cell: site,
            stats: stats.clone(),
            hp: 100,
            ammo: (stats.max_ammo1, stats.max_ammo2),
            fuel: stats.max_fuel,
            ready: true,
        };
        // 作った部隊は、次の手番から動ける。
        let plan = self.plan_from(&gun, 1, resupplied);
        (plan.total, Reverse(plan.turns))
    }

    /// `start` 手番後から動ける `gun` の、最も得な動き方。
    fn plan_from(&self, gun: &Gun, start: u32, resupplied: bool) -> Plan {
        let stay = self.total(gun, gun.cell, start, resupplied);
        travel(self.duel, gun, resupplied)
            .into_iter()
            .filter(|(cell, _)| *cell != gun.cell && !self.occupied.contains(cell))
            .map(|(cell, (turns, step))| {
                let total = self.total(gun, cell, start + turns, resupplied);
                (total, Reverse((turns, cell.1, cell.0)), step)
            })
            .max()
            .filter(|(total, ..)| *total > stay)
            .map_or(
                Plan {
                    total: stay,
                    turns: 0,
                    step: None,
                },
                |(total, Reverse((turns, ..)), step)| Plan {
                    total,
                    turns,
                    step: Some(step),
                },
            )
    }

    /// ほかの間接部隊が `turn` 手番後の射撃まで終えたときの、`index` 番目の敵のHP。
    ///
    /// 見積もりの長さはほかの部隊の弾数で決まる。それより先の手番では、最後のHPのまま変わらない。
    fn foe_hp(&self, turn: u32, index: usize) -> u32 {
        self.left
            .get(turn as usize)
            .or(self.left.last())
            .map_or(self.foes[index].foe.hp, |left| left[index])
    }

    /// `first` 手番後から `cell` で撃つときの、期間全体で敵が失う価値。失った後に残る手番数で重みを付ける。
    ///
    /// ほかの間接部隊が撃った後に残る敵のうち、最も価値の大きい標的を毎手番撃つ。敵の間接部隊は、
    /// 射程内の自軍の間接部隊のどれか1つを撃ち返す。どちらの損害もHPに比例するので、撃ち合いの
    /// 相手を先に削れば、その後の被害も減る。自軍の拠点では手番ごとにHPが回復し、弾薬も戻る。
    ///
    /// 自軍の損失は資金では差し引かず、HPが減って撃つ力が落ちる分だけを数える。この盤面では終盤に
    /// 資金が余り、失った砲台の値段を惜しむと互いに引いて決着しなくなる。
    fn total(&self, gun: &Gun, cell: Cell, first: u32, resupplied: bool) -> u64 {
        let duel = self.duel;
        let stats = &gun.stats;
        let full = (stats.max_ammo1, stats.max_ammo2);
        let supplied = duel.supplies(cell);
        // HPが満ちた部隊どうしの、1発のダメージ。
        let dealt: Vec<u32> = self
            .foes
            .iter()
            .map(|target| duel.hit(stats, 100, full, cell, &target.foe.at_full_hp()))
            .collect();
        let taken: Vec<u32> = self
            .foes
            .iter()
            .map(|target| match target.rivals {
                Some(rivals) => duel.incoming(&target.foe.at_full_hp(), stats, cell) / (rivals + 1),
                None => 0,
            })
            .collect();
        let arrivals: u64 = self
            .arrivals
            .iter()
            .map(|(foe, share)| share * u64::from(duel.hit(stats, 100, full, cell, foe)) / 100)
            .sum();
        let mut hp = gun.hp;
        let mut ammo = gun.ammo.0;
        let mut shot = vec![0_u32; self.foes.len()];
        let mut total = 0_u64;
        let horizon = horizon(stats);
        for turn in 0..horizon {
            // 削られた敵は、残りの期間ずっと撃つ力が落ちたままになる。
            let lasting = u64::from(horizon - turn);
            let left =
                |index: usize, shot: &[u32]| self.foe_hp(turn, index).saturating_sub(shot[index]);
            if supplied && turn >= first.max(1) {
                hp = (hp + PROPERTY_REPAIR_HP).min(100);
            }
            if turn >= first && (supplied && turn > 0 || resupplied || ammo > 0) {
                ammo = ammo.saturating_sub(1);
                let best = (0..self.foes.len())
                    .map(|index| {
                        let damage = (dealt[index] * hp / 100).min(left(index, &shot));
                        (
                            u64::from(damage) * self.foes[index].value_per_hp,
                            damage,
                            index,
                        )
                    })
                    .max_by_key(|(value, _, index)| (*value, Reverse(*index)));
                // 敵が新しく現れるのは、次の手番から。
                let expected = if turn == 0 {
                    0
                } else {
                    arrivals * u64::from(hp) / 100
                };
                match best {
                    Some((value, damage, index)) if value > expected => {
                        shot[index] += damage;
                        total += value * lasting;
                    }
                    _ => total += expected * lasting,
                }
            }
            let lost: u32 = (0..self.foes.len())
                .map(|index| taken[index] * left(index, &shot) / 100)
                .sum::<u32>()
                .min(hp);
            hp -= lost;
            if hp == 0 {
                break;
            }
        }
        total
    }
}

/// `guns` が毎手番、価値の大きい順に1発ずつ撃つときの、手番ごとの敵の残りHP。
/// 行動済みの部隊は、次の手番から撃つ。
fn volleys(duel: &Duel, guns: &[&Gun], targets: &[Target], horizon: u32) -> Vec<Vec<u32>> {
    let power: Vec<Vec<u32>> = guns
        .iter()
        .map(|gun| {
            targets
                .iter()
                .map(|target| {
                    duel.hit(
                        &gun.stats,
                        gun.hp,
                        gun.ammo,
                        gun.cell,
                        &target.foe.at_full_hp(),
                    )
                })
                .collect()
        })
        .collect();
    let mut left: Vec<u32> = targets.iter().map(|target| target.foe.hp).collect();
    (0..horizon)
        .map(|turn| {
            let mut waiting: Vec<usize> = (0..guns.len())
                .filter(|&gun| turn > 0 || guns[gun].ready)
                .collect();
            while let Some((_, _, gun, target)) = waiting
                .iter()
                .flat_map(|&gun| (0..targets.len()).map(move |target| (gun, target)))
                .map(|(gun, target)| {
                    let damage = power[gun][target].min(left[target]);
                    (
                        u64::from(damage) * targets[target].value_per_hp,
                        Reverse((gun, target)),
                        gun,
                        target,
                    )
                })
                .filter(|(value, ..)| *value > 0)
                .max()
            {
                left[target] -= power[gun][target].min(left[target]);
                waiting.retain(|other| *other != gun);
            }
            left.clone()
        })
        .collect()
}

/// 位置取りを比べる期間（手番数）。
fn horizon(stats: &UnitStats) -> u32 {
    stats.max_ammo1 * 2
}

/// `gun` が着けるセルごとの、着くまでの手番数と最初の1歩。
fn travel(duel: &Duel, gun: &Gun, resupplied: bool) -> HashMap<Cell, (u32, Cell)> {
    let mut found: HashMap<Cell, (u32, Cell)> = HashMap::default();
    let mut occupancy = duel.board.occupancy();
    occupancy.remove(&gun.cell);
    let mut frontier: Vec<(Cell, u32, Option<Cell>)> = vec![(gun.cell, gun.fuel, None)];
    for turns in 1..=horizon(&gun.stats) {
        let mut next: HashMap<Cell, (u32, Cell)> = HashMap::default();
        for (start, fuel, first) in frontier {
            for (cell, (_, used)) in calculate_reachable_tile_costs_and_fuel(
                &duel.board.map,
                &occupancy,
                start,
                gun.stats.movement_type,
                gun.stats.max_movement,
                fuel,
                duel.player,
                gun.stats.unit_type,
                &duel.board.registry,
            ) {
                if cell == start || found.contains_key(&cell) || occupancy.contains_key(&cell) {
                    continue;
                }
                let step = first.unwrap_or(cell);
                let left = if resupplied || duel.supplies(cell) {
                    gun.stats.max_fuel
                } else {
                    fuel.saturating_sub(used)
                };
                let entry = next.entry(cell).or_insert((left, step));
                if left > entry.0 {
                    *entry = (left, step);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        let mut reached: Vec<(Cell, u32, Cell)> = next
            .into_iter()
            .map(|(cell, (fuel, step))| (cell, fuel, step))
            .collect();
        reached.sort_unstable();
        for (cell, _, step) in &reached {
            found.insert(*cell, (turns, *step));
        }
        frontier = reached
            .into_iter()
            .filter(|(_, fuel, _)| *fuel > 0)
            .map(|(cell, fuel, step)| (cell, fuel, Some(step)))
            .collect();
        // 2手番目から先は、ほかの間接部隊だけが居続けるとみなす。
        if turns == 1 {
            let guns: HashSet<Cell> = duel
                .deployed()
                .filter(|unit| is_gun(&unit.stats))
                .map(super::cell_of)
                .collect();
            occupancy.retain(|cell, _| guns.contains(cell));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::super::tests::{P1, divided_world};
    use super::*;
    use crate::ai::v4::maritime::test_support::spawn;
    use crate::resources::UnitType;

    /// 弾数の少ない部隊の射撃だけを見積もった後の手番でも、倒した敵は生き返らない。
    #[test]
    fn enemies_stay_dead_beyond_the_forecast_of_shorter_lived_guns() {
        let mut world = divided_world();
        // ロケットの見積もりは8手番、砲台は10手番。
        spawn(&mut world, 1, UnitType::Rockets, 4, 5);
        spawn(&mut world, 2, UnitType::Infantry, 7, 5);
        let duel = Duel::observe(&mut world, P1).unwrap();
        let guns = duel.guns(&HashSet::default());
        let outlook = Outlook::new(&duel, &guns, &duel.foes(), None);
        let artillery = duel.units.get_stats(UnitType::Artillery).unwrap();
        assert!(horizon(artillery) > horizon(&guns[0].stats));
        for turn in 5..horizon(artillery) {
            assert_eq!(outlook.foe_hp(turn, 0), 0, "{turn}手番後");
        }
    }

    /// 行動済みの部隊は、この手番にはもう撃てない。次の手番から射撃に加わる。
    #[test]
    fn guns_that_have_acted_join_the_forecast_from_the_next_turn() {
        let mut world = divided_world();
        let gun = spawn(&mut world, 1, UnitType::Artillery, 3, 6);
        spawn(&mut world, 2, UnitType::Artillery, 7, 6);
        let duel = Duel::observe(&mut world, P1).unwrap();
        let hp = |acted: HashSet<Entity>, turn| {
            let guns = duel.guns(&acted);
            Outlook::new(&duel, &guns, &duel.foes(), None).foe_hp(turn, 0)
        };
        assert!(hp(HashSet::default(), 0) < 100);
        assert_eq!(hp(HashSet::from_iter([gun]), 0), 100);
        assert!(hp(HashSet::from_iter([gun]), 1) < 100);
    }
}
