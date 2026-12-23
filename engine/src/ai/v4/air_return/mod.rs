//! 航空機の帰投期限。現在の敵・占有・所有を固定し、空港の退去や将来の撃破を仮定しない。
use crate::ai::context::board::{BoardUnit, PlayerBoard};
use crate::collections::HashMap;
use crate::resources::{MovementType, Terrain, UnitType};
use crate::systems::movement::{OccupantInfo, calculate_reachable_tile_costs_and_fuel};
use bevy_ecs::prelude::Entity;
use serde::Serialize;
use std::{cmp::Reverse, collections::BinaryHeap};

mod assessment;
pub(crate) mod execution;
pub(crate) mod keep_return;
pub(crate) mod outlook;
pub(crate) mod shadow;
#[cfg(test)]
mod tests;

type Cell = (usize, usize);
#[derive(Clone, Copy, Serialize)]
struct Flight {
    #[serde(skip)]
    id: Entity,
    pos: Cell,
    fuel: u32,
    spent: bool,
}

#[derive(Debug, PartialEq, Serialize)]
struct Arrival {
    pos: Cell,
    carrier: Option<u64>,
    turns: u32,
    fuel: u32,
    // 現在地でさらに待てる回数。空港地形上は日次消費がない。
    wait: Option<u32>,
}
#[derive(Debug, PartialEq, Serialize)]
enum Failure {
    CrashAtUpdate,
    Unavailable,
    NoSite,
    Occupied,
    NoRouteWithinFuel,
}
type ReturnEstimate = Result<Arrival, Failure>;

#[derive(Clone)]
struct ReturnBoard<'a> {
    board: &'a PlayerBoard,
    plane: &'a BoardUnit,
    occupied: HashMap<Cell, OccupantInfo>,
    sites: Vec<(Cell, Option<u64>)>,
    blocked: bool,
}

impl<'a> ReturnBoard<'a> {
    fn new(board: &'a PlayerBoard, id: Entity) -> Option<Self> {
        let plane = board.units.iter().find(|u| {
            u.entity == id
                && u.owner == board.player
                && u.is_deployed()
                && u.health != Some(0)
                && u.stats.movement_type == MovementType::Air
        })?;
        let mut occupied = board.occupancy();
        occupied.remove(&(plane.position.x, plane.position.y));
        let mut sites = Vec::new();
        let mut blocked = false;
        for p in &board.properties {
            if p.terrain == Terrain::Airport && p.owner == Some(board.player) {
                let pos = (p.position.x, p.position.y);
                if occupied.contains_key(&pos) {
                    blocked = true;
                } else {
                    sites.push((pos, None));
                }
            }
        }
        // 搭載命令は同じセルへ移動し、味方・非搭載・適合・空き枠をすべて必要とする。
        for ship in &board.units {
            if ship.stats.unit_type == UnitType::Carrier
                && ship.owner == board.player
                && ship.is_deployed()
                && ship.health != Some(0)
                && ship
                    .stats
                    .loadable_unit_types
                    .contains(&plane.stats.unit_type)
            {
                if ship.cargo.is_some_and(|c| c.loaded < c.max) {
                    sites.push((
                        (ship.position.x, ship.position.y),
                        Some(ship.entity.to_bits()),
                    ));
                } else {
                    blocked = true;
                }
            }
        }
        Some(Self {
            board,
            plane,
            occupied,
            sites,
            blocked,
        })
    }

    fn daily(&self, pos: Cell) -> u32 {
        if self.board.map.get_terrain(pos.0, pos.1) == Some(Terrain::Airport) {
            0
        } else {
            self.plane.stats.daily_fuel_consumption
        }
    }

    fn moves(&self, pos: Cell, fuel: u32) -> std::collections::BTreeMap<Cell, (u32, u32)> {
        let stats = &self.plane.stats;
        calculate_reachable_tile_costs_and_fuel(
            &self.board.map,
            &self.occupied,
            pos,
            stats.movement_type,
            stats.max_movement,
            fuel,
            self.board.player,
            stats.unit_type,
            &self.board.registry,
        )
    }

    fn distance(&self, p: Cell) -> u32 {
        self.sites
            .iter()
            .map(|&((x, y), _)| self.board.map.distance(p.0, p.1, x, y))
            .min()
            .unwrap_or(u32::MAX)
    }
}

fn estimate(board: &ReturnBoard, flight: Flight) -> ReturnEstimate {
    debug_assert_eq!(board.plane.entity, flight.id);
    // 日次消費前の0は墜落。空港地形と、搭載成立済みの空母到着は除く。
    if flight.spent
        && flight.fuel == 0
        && board.board.map.get_terrain(flight.pos.0, flight.pos.1) != Some(Terrain::Airport)
        && !board
            .sites
            .iter()
            .any(|s| s.0 == flight.pos && s.1.is_some())
    {
        return Err(Failure::CrashAtUpdate);
    }
    let result = route(board, flight);
    if result.is_ok() || !board.blocked {
        return result;
    }
    // 空き空港が遠すぎる場合も、味方の退去で経路が成立するかを別途検査する。
    // 仮に空けた経路は帰投可能とは扱わない。敵の退去・空母の空きは仮定しない。
    let mut cleared = board.clone();
    for p in &board.board.properties {
        let cell = (p.position.x, p.position.y);
        if p.terrain == Terrain::Airport
            && p.owner == Some(board.board.player)
            && cleared
                .occupied
                .get(&cell)
                .is_some_and(|o| o.player_id == board.board.player)
        {
            cleared.occupied.remove(&cell);
            cleared.sites.push((cell, None));
        }
    }
    if cleared.sites.is_empty() {
        Err(Failure::Unavailable)
    } else if cleared.sites.len() > board.sites.len() && route(&cleared, flight).is_ok() {
        Err(Failure::Occupied)
    } else {
        Err(Failure::NoRouteWithinFuel)
    }
}

fn route(board: &ReturnBoard, flight: Flight) -> ReturnEstimate {
    if board.sites.is_empty() {
        return Err(Failure::NoSite);
    }
    let burn = board.daily(flight.pos);
    // 移動済みなら次に動けるまでの日次分を先払い。空港への到着時は0でもよい。
    let initial = flight
        .fuel
        .saturating_sub(if flight.spent { burn } else { 0 });
    let mut queue = BinaryHeap::new();
    let mut best = HashMap::default();
    queue.push(Reverse((board.distance(flight.pos), 0, 0, flight.pos)));
    // 1辺は1手番。燃料消費＋最寄りまでの距離を下界にして、最も余裕の残る経路を選ぶ。
    while let Some(Reverse((bound, used, turns, pos))) = queue.pop() {
        if bound > initial {
            break;
        }
        if let Some(&(_, carrier)) = board.sites.iter().find(|s| s.0 == pos) {
            let fuel = initial - used;
            return Ok(Arrival {
                pos,
                carrier,
                turns: turns + u32::from(flight.spent && turns > 0),
                fuel,
                wait: fuel.checked_div(burn),
            });
        }
        if best.get(&pos).is_some_and(|&v| v <= (used, turns)) {
            continue;
        }
        best.insert(pos, (used, turns));
        for (next, (_, cost)) in board.moves(pos, initial - used) {
            if next == pos {
                continue;
            }
            let d = board.distance(next);
            // 同兵種との合流可能マスは帰投の中継点にはできない。
            if d != 0 && board.occupied.contains_key(&next) {
                continue;
            }
            let total = used + cost + if d == 0 { 0 } else { board.daily(next) };
            if total + d <= initial && best.get(&next).is_none_or(|&v| v > (total, turns + 1)) {
                queue.push(Reverse((total + d, total, turns + 1, next)));
            }
        }
    }
    Err(Failure::NoRouteWithinFuel)
}
