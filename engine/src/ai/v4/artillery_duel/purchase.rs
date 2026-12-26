//! 撃ち合いの盤面での購入。
//!
//! 対岸の敵を減らせるのは間接部隊だけなので、買えるなら砲台を最優先で買い、足りない間は
//! 安い部隊で使い切らずに貯める。例外は、砲台を撃ち続けさせる補給輸送車と、収入を増やす占領役。

use super::field::Cell;
use super::post::Outlook;
use super::{Duel, is_gun, supply};
use crate::ai::comparison::Comparison;
use crate::ai::decision_record::note_purchase;
use crate::ai::v4::maritime::foot_pass_roles::Purchase;
use crate::collections::HashSet;
use crate::components::GridPosition;
use crate::components::{PlayerId, UnitStats};
use crate::events::ProduceUnitCommand;
use crate::resources::{MovementType, Players, UnitType};
use bevy_ecs::prelude::World;
use std::cmp::Reverse;

/// 占領役1体が受け持つ拠点の数。
///
/// 占領には移動1手番と占領2手番がかかる。2つ取り終えるころ（5〜6手番目）には、最初の砲台を買う
/// 資金がたまる。それより多く受け持たせると、収入が増えるのが遅れて2門目以降が遅くなる。
const PROPERTIES_PER_CAPTURER: usize = 2;

/// 次に出す生産の指示。撃ち合いの盤面でなければNone（通常の生産に任せる）。
/// `produced` は、この手番にもう生産した拠点。
pub(crate) fn next_purchase(
    world: &mut World,
    player: PlayerId,
    produced: &HashSet<Cell>,
) -> Option<Purchase> {
    let duel = Duel::observe(world, player)?;
    let funds = world
        .get_resource::<Players>()?
        .0
        .iter()
        .find(|owner| owner.id == player)?
        .funds;
    Some(
        duel.choose_purchase(funds, produced)
            .map_or(Purchase::Finished, |(site, unit_type)| {
                note_purchase(|| {
                    let at = GridPosition {
                        x: site.0,
                        y: site.1,
                    };
                    let rule = "対岸と撃ち合うため、補給輸送車・間接部隊・占領役の順に足りない部隊を買います";
                    Comparison::ruled_purchase(at, unit_type, rule)
                });
                Purchase::Buy(ProduceUnitCommand {
                    player_id: player,
                    target_x: site.0,
                    target_y: site.1,
                    unit_type,
                })
            }),
    )
}

impl Duel {
    /// 次に買う部隊と、それを作る拠点。
    fn choose_purchase(&self, funds: u32, produced: &HashSet<Cell>) -> Option<(Cell, UnitType)> {
        let occupied: HashSet<Cell> = self.deployed().map(super::cell_of).collect();
        let sites: Vec<Cell> = self
            .production_sites(true)
            .into_iter()
            .filter(|site| !occupied.contains(site) && !produced.contains(site))
            .collect();
        self.buy_truck(funds, &sites)
            .or_else(|| self.buy_gun(funds, &sites))
            .or_else(|| self.buy_capturer(funds, &sites))
    }

    /// 間接部隊を支えきれないときの補給輸送車。補給する相手全体の近くに作る。
    ///
    /// 1門は最前線の都市で補給を受けられるので、残りを拠点の外で支えられるだけそろえる。
    fn buy_truck(&self, funds: u32, sites: &[Cell]) -> Option<(Cell, UnitType)> {
        let none = HashSet::default();
        let guns = self.guns(&none);
        let per_truck = supply::guns_per_truck(&guns).max(1);
        if self.trucks(&none).len() >= guns.len().saturating_sub(1).div_ceil(per_truck) {
            return None;
        }
        let truck = self.cheapest(funds, |stats| stats.can_supply)?;
        let site = sites.iter().copied().min_by_key(|site| {
            let far: u32 = guns.iter().map(|gun| self.distance(*site, gun.cell)).sum();
            (far, site.1, site.0)
        })?;
        Some((site, truck.unit_type))
    }

    /// 対岸を撃つ主力。敵が失う価値の見込みが最も大きい拠点で作る。
    fn buy_gun(&self, funds: u32, sites: &[Cell]) -> Option<(Cell, UnitType)> {
        let gun = self.main_gun().filter(|gun| gun.cost <= funds)?;
        let guns = self.guns(&HashSet::default());
        let outlook = Outlook::new(self, &guns, &self.foes(), None);
        let resupplied = self.trucks_have_spare_capacity(&guns);
        let site = sites.iter().copied().max_by_key(|site| {
            (
                outlook.purchase_value(gun, *site, resupplied),
                Reverse((site.1, site.0)),
            )
        })?;
        Some((site, gun.unit_type))
    }

    /// 自軍の陸地に未所有の拠点が残る間の占領役。
    fn buy_capturer(&self, funds: u32, sites: &[Cell]) -> Option<(Cell, UnitType)> {
        let open = self.open_properties();
        let have = self
            .deployed()
            .filter(|unit| unit.owner == self.player && unit.stats.can_capture)
            .count();
        if have >= open.len().div_ceil(PROPERTIES_PER_CAPTURER) {
            return None;
        }
        let capturer = self.cheapest(funds, |stats| stats.can_capture)?;
        let site = sites.iter().copied().min_by_key(|site| {
            let nearest = open.iter().map(|cell| self.distance(*site, *cell)).min();
            (nearest, site.1, site.0)
        })?;
        Some((site, capturer.unit_type))
    }

    /// 地上の敵を撃てる間接部隊のうち、最も遠くから撃てる（同じなら安い）兵種。
    ///
    /// 射程の短い自走砲やロケット砲は、撃つために敵の砲台の射程へ深く入ることになる。
    fn main_gun(&self) -> Option<&UnitStats> {
        self.ground_units()
            .filter(|stats| {
                is_gun(stats)
                    && self
                        .chart
                        .get_base_damage(stats.unit_type, stats.unit_type)
                        .is_some_and(|damage| damage > 0)
            })
            .min_by_key(|stats| {
                (
                    Reverse(stats.max_range),
                    stats.cost,
                    stats.unit_type as usize,
                )
            })
    }

    /// `funds` で買える、条件を満たす地上部隊のうち最も安い兵種。
    fn cheapest(&self, funds: u32, wanted: impl Fn(&UnitStats) -> bool) -> Option<&UnitStats> {
        self.ground_units()
            .filter(|stats| stats.cost <= funds && wanted(stats))
            .min_by_key(|stats| (stats.cost, stats.unit_type as usize))
    }

    fn ground_units(&self) -> impl Iterator<Item = &UnitStats> {
        self.units
            .0
            .values()
            .filter(|stats| !matches!(stats.movement_type, MovementType::Air | MovementType::Ship))
    }
}
