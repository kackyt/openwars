//! 占領を終えた占領役の退避。
//!
//! 自軍の陸地の拠点を取り終えると、対岸へ渡れない占領役には仕事が無い。通常の判断に任せると
//! 海沿いへ進み、射撃位置と生産拠点を塞ぐ。間接部隊の入れないセルへ退かせて、場所を空ける。

use super::field::Cell;
use super::{Duel, Foe, Gun, move_to, supply};
use crate::ai::command::AiCommand;
use crate::resources::MovementType;
use crate::systems::movement::get_valid_movement_cost;
use bevy_ecs::prelude::Entity;

/// 仕事の無い占領役を1体だけ退かせる。
pub(super) fn decide(duel: &Duel, idle: &[Gun], foes: &[Foe]) -> Option<(Entity, AiCommand)> {
    let sites = duel.production_sites(true);
    let shelters: Vec<Cell> = duel
        .field
        .own_land
        .iter()
        .copied()
        .filter(|cell| !gun_can_enter(duel, *cell))
        .collect();
    idle.iter().filter(|unit| unit.ready).find_map(|unit| {
        // 生産拠点を空ける → 間接部隊の入れないセルへ近づく → 撃たれにくいセル、の順に選ぶ。
        let cost = |cell: Cell| {
            let to_shelter = shelters
                .iter()
                .map(|shelter| duel.distance(cell, *shelter))
                .min()
                .unwrap_or(0);
            let exposure: u32 = foes
                .iter()
                .map(|foe| duel.incoming(foe, &unit.stats, cell))
                .sum();
            (sites.contains(&cell), to_shelter, exposure)
        };
        let stop = supply::stops(duel, unit)
            .into_iter()
            .min_by_key(|cell| (cost(*cell), *cell))?;
        (cost(stop) < cost(unit.cell)).then(|| move_to(unit, stop))
    })
}

/// 砲台か自走砲が入れるセルか。
fn gun_can_enter(duel: &Duel, cell: Cell) -> bool {
    duel.board
        .map
        .get_terrain(cell.0, cell.1)
        .is_some_and(|terrain| {
            [MovementType::Artillery, MovementType::Tank]
                .into_iter()
                .any(|movement| {
                    get_valid_movement_cost(&duel.board.registry, movement, terrain).is_some()
                })
        })
}

impl Duel {
    /// 自軍の陸地に未所有の拠点が残っていれば、そのセル。
    pub(super) fn open_properties(&self) -> Vec<Cell> {
        self.board
            .properties
            .iter()
            .filter(|property| property.owner != Some(self.player))
            .map(|property| (property.position.x, property.position.y))
            .filter(|cell| self.field.own_land.contains(cell))
            .collect()
    }
}
