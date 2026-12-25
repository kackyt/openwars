//! 補給輸送車による、拠点の外の間接部隊への補給。
//!
//! 砲台は弾薬5発・燃料1で、拠点の外では5発撃つと撃てず動けなくなる。補給は行動前の部隊にしか
//! できないので、間接部隊が撃つ・動くより先に補給する。

use super::field::Cell;
use super::post::Outlook;
use super::{Duel, Foe, Gun, move_to, position};
use crate::ai::command::AiCommand;
use crate::collections::HashSet;
use crate::systems::movement::calculate_reachable_tile_costs_and_fuel;
use bevy_ecs::prelude::Entity;
use std::cmp::Reverse;

/// 補給を受けると撃てる価値が増える間接部隊へ、補給輸送車を1両だけ動かす。
pub(super) fn decide(
    duel: &Duel,
    trucks: &[Gun],
    guns: &[Gun],
    foes: &[Foe],
) -> Option<(Entity, AiCommand)> {
    if !trucks.iter().any(|truck| truck.ready) {
        return None;
    }
    let mut needs: Vec<(u64, &Gun)> = guns
        .iter()
        .filter(|gun| gun.ready && !duel.supplies(gun.cell))
        .filter_map(|gun| {
            let gain = supply_gain(duel, guns, foes, gun);
            (gain > 0).then_some((gain, gun))
        })
        .collect();
    needs.sort_by_key(|(gain, gun)| (Reverse(*gain), gun.cell.1, gun.cell.0));
    for truck in trucks.iter().filter(|truck| truck.ready) {
        let reach = stops(duel, truck);
        for (_, gun) in &needs {
            let stop = reach
                .iter()
                .copied()
                .filter(|cell| duel.distance(*cell, gun.cell) == 1)
                .min_by_key(|cell| standing_cost(duel, guns, foes, truck, *cell));
            if let Some(stop) = stop {
                return Some((
                    truck.entity,
                    AiCommand::Supply {
                        target_pos: position(stop),
                        target_entity: gun.entity,
                    },
                ));
            }
        }
    }
    None
}

/// 補給する相手の居ない補給輸送車を、拠点の外の間接部隊のそばで待たせる。
pub(super) fn stand_by(
    duel: &Duel,
    trucks: &[Gun],
    guns: &[Gun],
    foes: &[Foe],
) -> Option<(Entity, AiCommand)> {
    let truck = trucks.iter().find(|truck| truck.ready)?;
    let stop = stops(duel, truck)
        .into_iter()
        .min_by_key(|cell| standing_cost(duel, guns, foes, truck, *cell))?;
    Some(move_to(truck, stop))
}

/// 弾薬と燃料を満たしたときに、`gun` が敵へ与える価値の増える分。
fn supply_gain(duel: &Duel, guns: &[Gun], foes: &[Foe], gun: &Gun) -> u64 {
    let outlook = Outlook::new(duel, guns, foes, Some(gun.entity));
    let full = Gun {
        ammo: (gun.stats.max_ammo1, gun.stats.max_ammo2),
        fuel: gun.stats.max_fuel,
        ..gun.clone()
    };
    outlook
        .plan(&full, false)
        .total
        .saturating_sub(outlook.plan(gun, false).total)
}

/// この手番に止まれるセル（今いるセルを含む）。
pub(super) fn stops(duel: &Duel, truck: &Gun) -> Vec<Cell> {
    let mut occupancy = duel.board.occupancy();
    occupancy.remove(&truck.cell);
    calculate_reachable_tile_costs_and_fuel(
        &duel.board.map,
        &occupancy,
        truck.cell,
        truck.stats.movement_type,
        truck.stats.max_movement,
        truck.fuel,
        duel.player,
        truck.stats.unit_type,
        &duel.board.registry,
    )
    .into_keys()
    .filter(|cell| !occupancy.contains_key(cell))
    .collect()
}

/// 補給輸送車がそのセルに居座る不都合。生産拠点を塞がず、撃たれにくく、拠点の外の間接部隊に
/// 多く接するセルほど小さい。
fn standing_cost(
    duel: &Duel,
    guns: &[Gun],
    foes: &[Foe],
    truck: &Gun,
    cell: Cell,
) -> (bool, Reverse<usize>, u32, u32, Cell) {
    let nearest = guns
        .iter()
        .filter(|gun| !duel.supplies(gun.cell))
        .map(|gun| duel.distance(cell, gun.cell))
        .min()
        .unwrap_or(0);
    let neighbours = guns
        .iter()
        .filter(|gun| !duel.supplies(gun.cell) && duel.distance(cell, gun.cell) == 1)
        .count();
    let exposure: u32 = foes
        .iter()
        .map(|foe| duel.incoming(foe, &truck.stats, cell))
        .sum();
    (
        duel.production_sites(true).contains(&cell),
        Reverse(neighbours),
        nearest,
        exposure,
        cell,
    )
}

impl Duel {
    /// 自軍の、間接部隊へ補給できる部隊。
    pub(super) fn trucks(&self, acted: &HashSet<Entity>) -> Vec<Gun> {
        self.own_units(acted, |stats| stats.can_supply)
    }

    pub(super) fn has_truck(&self) -> bool {
        !self.trucks(&HashSet::default()).is_empty()
    }

    /// 拠点の外に間接部隊をもう1体置いても、補給輸送車で弾薬を保てるか。
    pub(super) fn trucks_have_spare_capacity(&self, guns: &[Gun]) -> bool {
        let trucks = self.trucks(&HashSet::default()).len();
        let outside = guns.iter().filter(|gun| !self.supplies(gun.cell)).count();
        outside < trucks * guns_per_truck(guns)
    }
}

/// 補給輸送車1両で支えられる間接部隊の数。補給は1手番に1体で、受けた部隊は弾薬の数だけの手番を
/// 撃ち続けられる。
pub(super) fn guns_per_truck(guns: &[Gun]) -> usize {
    guns.iter()
        .map(|gun| gun.stats.max_ammo1 as usize)
        .min()
        .unwrap_or(0)
}
