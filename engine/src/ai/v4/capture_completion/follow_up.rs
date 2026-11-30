//! 試験: 射点を開けてから、既存の支援射撃の評価を使って攻撃する。

use super::{UnitView, reachable, units};
use crate::ai::command::AiCommand;
use crate::ai::pruning::evaluate_attack_exchange;
use crate::collections::{HashMap, HashSet};
use crate::components::{Ammo, GridPosition, PlayerId};
use crate::resources::{DamageChart, Map, MatchState, TurnNumber, master_data::MasterDataRegistry};
use crate::systems::{combat::get_expected_damage, movement::OccupantInfo};
use bevy_ecs::prelude::*;
use std::collections::BTreeSet;

type Cell = (usize, usize);
type Board = HashMap<Cell, OccupantInfo>;
type Action = (Entity, AiCommand);

pub(super) fn enabled() -> bool {
    std::env::var("OPENWARS_V4_FOLLOW_UP_ORDER").as_deref() == Ok("1")
}

#[derive(Clone, Copy)]
struct FollowUp {
    attacker: Entity,
    firing_tile: GridPosition,
    target: Entity,
    support: Option<Entity>,
}

#[derive(Resource)]
struct PendingFollowUp {
    player: PlayerId,
    turn: TurnNumber,
    blocker: Entity,
    plan: FollowUp,
}

pub(super) struct Candidate {
    value: u64,
    blocker: Option<Entity>,
    action: Action,
    plan: FollowUp,
}

impl Candidate {
    /// 診断用: 候補の比較値。
    pub(super) fn value(&self) -> u64 {
        self.value
    }

    pub(super) fn start(self, world: &mut World, player: PlayerId) -> Action {
        if let Some(blocker) = self.blocker {
            let turn = world.resource::<MatchState>().current_turn_number;
            trace(world, "clear", &self.plan);
            world.insert_resource(PendingFollowUp {
                player,
                turn,
                blocker,
                plan: self.plan,
            });
        } else {
            trace(world, "already_open", &self.plan);
        }
        self.action
    }
}

fn trace(world: &World, stage: &str, plan: &FollowUp) {
    if std::env::var_os("OPENWARS_TRACE_FOLLOW_UP").is_some() {
        use crate::components::Faction;
        let pos = |entity| world.get::<GridPosition>(entity).map(|p| [p.x, p.y]);
        eprintln!(
            "TRACE_FOLLOW_UP {}",
            serde_json::json!({
                "stage": stage,
                "player": world.get::<Faction>(plan.attacker).map(|f| f.0.0),
                "attacker": pos(plan.attacker),
                "firing_tile": [plan.firing_tile.x, plan.firing_tile.y],
                "target": pos(plan.target),
                "support": plan.support.and_then(pos),
            })
        );
    }
}

/// 先行手の成功を盤面で確認し、残りの命令を発行する。手番をまたいで予約しない。
pub(crate) fn continue_attack(
    world: &mut World,
    player: PlayerId,
    skip: &HashSet<Entity>,
) -> Option<Action> {
    if !enabled() {
        return None;
    }
    let pending = world.remove_resource::<PendingFollowUp>()?;
    if pending.player != player
        || pending.turn != world.resource::<MatchState>().current_turn_number
    {
        return None;
    }
    let map = world.resource::<Map>();
    let registry = world.resource::<MasterDataRegistry>();
    let chart = world.resource::<DamageChart>();
    let all = units(world, skip);
    if all.iter().any(|unit| unit.entity == pending.blocker) {
        return None;
    }
    let FollowUp {
        attacker,
        firing_tile,
        target,
        support,
    } = pending.plan;
    let front = all
        .iter()
        .find(|unit| unit.entity == attacker && unit.available)?;
    let foe = all
        .iter()
        .find(|unit| unit.entity == target && unit.owner != player)?;
    let board = super::occupancy(all.iter());
    if !can_fire_from(&board, front, firing_tile)
        || !reachable(map, registry, &board, front).contains(&cell(firing_tile))
    {
        return None;
    }
    let direct = shot(world, chart, front, firing_tile, foe);
    if direct == 0 {
        return None;
    }
    if direct >= foe.hp {
        trace(world, "finish", &pending.plan);
        return Some(attack(front, firing_tile, foe));
    }
    let gun = all
        .iter()
        .find(|unit| Some(unit.entity) == support && unit.available)?;
    if direct + shot(world, chart, gun, gun.position, foe) < foe.hp {
        return None;
    }
    let action = attack(gun, gun.position, foe);
    trace(world, "support", &pending.plan);
    world.insert_resource(PendingFollowUp {
        plan: FollowUp {
            support: None,
            ..pending.plan
        },
        ..pending
    });
    Some(action)
}

fn cell(pos: GridPosition) -> Cell {
    (pos.x, pos.y)
}

fn can_fire_from(occupied: &Board, front: &UnitView, tile: GridPosition) -> bool {
    tile == front.position || !occupied.contains_key(&cell(tile))
}

fn shot(
    world: &World,
    chart: &DamageChart,
    actor: &UnitView,
    from: GridPosition,
    target: &UnitView,
) -> u32 {
    evaluate_attack_exchange(world, actor.entity, target.entity, from, chart)
        .map_or(0, |exchange| exchange.expected_damage)
}

fn attack(actor: &UnitView, from: GridPosition, target: &UnitView) -> Action {
    (
        actor.entity,
        AiCommand::Attack {
            target_pos: from,
            target_entity: target.entity,
        },
    )
}

struct PositionView<'a> {
    world: &'a World,
    map: &'a Map,
    registry: &'a MasterDataRegistry,
    chart: &'a DamageChart,
    all: &'a [UnitView],
    occupied: &'a Board,
}

impl PositionView<'_> {
    /// 先行射撃で撃破できるかは、乱数による上乗せなしのダメージで判定する。
    fn clears_with_one_shot(&self, gun: &UnitView, foe: &UnitView) -> bool {
        let Some(ammo) = self.world.get::<Ammo>(gun.entity) else {
            return false;
        };
        let defense = self
            .map
            .get_terrain(foe.position.x, foe.position.y)
            .map_or(0, |terrain| {
                self.registry.get_terrain_defense_bonus(terrain)
            });
        let distance = self.map.distance(
            gun.position.x,
            gun.position.y,
            foe.position.x,
            foe.position.y,
        );
        get_expected_damage(
            &gun.stats,
            gun.hp,
            (ammo.ammo1, ammo.ammo2),
            &foe.stats,
            defense,
            distance,
            self.registry,
            self.chart,
            false,
        ) >= foe.hp
    }

    fn merge(&self, blocker: &UnitView, front: &UnitView) -> Option<Action> {
        let destinations = reachable(self.map, self.registry, self.occupied, blocker);
        let receiver = self
            .all
            .iter()
            .filter(|unit| {
                unit.owner == blocker.owner
                    && unit.entity != blocker.entity
                    && unit.entity != front.entity
                    && unit.stats.unit_type == blocker.stats.unit_type
                    && unit.stats.max_cargo == 0
                    && unit.hp + blocker.hp
                        <= self
                            .world
                            .get::<crate::components::Health>(unit.entity)
                            .map_or(0, |hp| hp.max)
                    && destinations.contains(&cell(unit.position))
            })
            .max_by_key(|unit| {
                (
                    !unit.available,
                    unit.hp,
                    std::cmp::Reverse(unit.entity.to_bits()),
                )
            })?;
        Some((
            blocker.entity,
            AiCommand::Merge {
                target_pos: receiver.position,
                target_entity: receiver.entity,
            },
        ))
    }
}

/// 今は使えない射点を1体の撃破・合流で開ける候補だけを作る。
/// 砲の候補同士は既存の支援射撃と同じ価格×与HP、合流は仕上げる攻撃の同じ値で比較する。
pub(super) fn select(
    world: &World,
    player: PlayerId,
    all: &[UnitView],
    occupied: &Board,
    directs: &[(&UnitView, BTreeSet<Cell>)],
    baseline: u64,
    direct_totals: &HashMap<Entity, u32>,
) -> Option<Candidate> {
    let board = PositionView {
        world,
        map: world.resource::<Map>(),
        registry: world.resource::<MasterDataRegistry>(),
        chart: world.resource::<DamageChart>(),
        all,
        occupied,
    };
    let foes = all
        .iter()
        .filter(|unit| unit.owner != player)
        .collect::<Vec<_>>();
    let guns = all
        .iter()
        .filter(|unit| unit.owner == player && unit.available && unit.stats.min_range > 1)
        .collect::<Vec<_>>();
    let mut best = None::<Candidate>;
    // 同じ部隊・障害の到達範囲を、標的や射点を替えるたびに計算し直さない。
    let mut opened_reach = HashMap::<(Entity, Entity), BTreeSet<Cell>>::default();
    // 敵と砲の組は盤面ごとに一度だけ評価する。
    let clearers = foes
        .iter()
        .map(|&foe| {
            (
                foe.entity,
                guns.iter()
                    .copied()
                    .filter(|gun| board.clears_with_one_shot(gun, foe))
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<HashMap<_, _>>();
    for foe in foes.iter().copied() {
        let threshold = |best: &Option<Candidate>| best.as_ref().map_or(baseline, |c| c.value);
        let kill_value = u64::from(foe.hp) * u64::from(foe.stats.cost);
        if kill_value <= threshold(&best) {
            continue;
        }
        let adjacent = board.map.get_adjacent(foe.position.x, foe.position.y);
        let direct_total = direct_totals.get(&foe.entity).copied().unwrap_or(0);
        // 合流で射点を開けられても、同じ敵への合法な仕上げがあるならそちらを使う。
        let immediate = directs.iter().find_map(|(front, current)| {
            adjacent.iter().find_map(|&(x, y)| {
                let tile = GridPosition { x, y };
                (current.contains(&(x, y))
                    && can_fire_from(occupied, front, tile)
                    && shot(board.world, board.chart, front, tile, foe) >= foe.hp)
                    .then_some((front, tile))
            })
        });
        // 仕上げ役だけでは倒せず、実盤面の直接火力を足しても倒せない支援射撃を候補にする。
        let support = guns
            .iter()
            .filter_map(|&gun| {
                let damage = shot(board.world, board.chart, gun, gun.position, foe);
                (damage > 0 && damage < foe.hp && damage + direct_total < foe.hp).then_some((
                    u64::from(damage) * u64::from(foe.stats.cost),
                    gun,
                    damage,
                ))
            })
            .collect::<Vec<_>>();

        for &(front, ref current) in directs {
            if board.map.distance(
                front.position.x,
                front.position.y,
                foe.position.x,
                foe.position.y,
            ) > front.stats.max_movement.saturating_add(1)
            {
                continue;
            }
            for &(x, y) in &adjacent {
                let tile = GridPosition { x, y };
                if current.contains(&(x, y)) && can_fire_from(occupied, front, tile) {
                    continue;
                }
                let direct = shot(board.world, board.chart, front, tile, foe);
                if direct == 0 {
                    continue;
                }
                if let Some(blocker) = all
                    .iter()
                    .find(|unit| unit.position == tile && unit.owner == player)
                    && blocker.available
                    && blocker.hp < front.hp
                    && direct >= foe.hp
                    && kill_value > threshold(&best)
                    && shot(board.world, board.chart, blocker, tile, foe) < foe.hp
                {
                    let reach = opened_reach
                        .entry((front.entity, blocker.entity))
                        .or_insert_with(|| {
                            let mut opened = occupied.clone();
                            opened.remove(&(x, y));
                            reachable(board.map, board.registry, &opened, front)
                        });
                    // 移動を伴う既存の攻撃は Squad に任せる。その場からの保持役の仕上げだけを拾う。
                    if immediate.is_none_or(|(ready, from)| ready.position == from)
                        && reach.contains(&(x, y))
                        && let Some(action) = board.merge(blocker, front)
                    {
                        let (attacker, firing_tile, prerequisite, action) = immediate.map_or_else(
                            || (front.entity, tile, Some(blocker.entity), action),
                            |(ready, from)| (ready.entity, from, None, attack(ready, from, foe)),
                        );
                        best = Some(Candidate {
                            value: kill_value,
                            blocker: prerequisite,
                            action,
                            plan: FollowUp {
                                attacker,
                                firing_tile,
                                target: foe.entity,
                                support: None,
                            },
                        });
                    }
                }
                if immediate.is_some()
                    || occupied
                        .get(&(x, y))
                        .is_some_and(|info| info.player_id == player)
                {
                    continue;
                }
                for &(value, gun, damage) in &support {
                    if value <= threshold(&best) || direct + damage < foe.hp {
                        continue;
                    }
                    for blocker in foes
                        .iter()
                        .copied()
                        .filter(|enemy| enemy.entity != foe.entity)
                    {
                        let Some(clearer) = clearers[&blocker.entity]
                            .iter()
                            .copied()
                            .find(|unit| unit.entity != gun.entity)
                        else {
                            continue;
                        };
                        if (occupied.contains_key(&(x, y)) && blocker.position != tile)
                            || board.map.distance(
                                front.position.x,
                                front.position.y,
                                blocker.position.x,
                                blocker.position.y,
                            ) > front.stats.max_movement.saturating_add(1)
                        {
                            continue;
                        }
                        let reach = opened_reach
                            .entry((front.entity, blocker.entity))
                            .or_insert_with(|| {
                                let mut opened = occupied.clone();
                                opened.remove(&cell(blocker.position));
                                reachable(board.map, board.registry, &opened, front)
                            });
                        if reach.contains(&(x, y)) {
                            best = Some(Candidate {
                                value,
                                blocker: Some(blocker.entity),
                                action: attack(clearer, clearer.position, blocker),
                                plan: FollowUp {
                                    attacker: front.entity,
                                    firing_tile: tile,
                                    target: foe.entity,
                                    support: Some(gun.entity),
                                },
                            });
                            break;
                        }
                    }
                }
            }
        }
    }
    best
}
