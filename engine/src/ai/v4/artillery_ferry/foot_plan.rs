//! 前衛の足元を行き先にする砲台の運搬（`OPENWARS_FERRY_FOOT_PLAN=1` で有効。既定は無効）。
//!
//! 人間ログ（map_20）の砲台の運び方を、ユーザーの判断基準から組み立てたもの
//! （`scripts/artillery_destination/rollout_criteria.py` の 1 段目の試験で 15 回中 14 回、
//! 前線の見積もりを使わず今の盤面だけで判断した版で 11〜12 回、人間の降ろし先から 1 マス以内）。
//!
//! - 前線ができる前（前衛が居ない）は、迎え撃つ要衝（敵がこちらの首都へ向かう道の上の、橋や拠点の
//!   近くで、敵より先に着けるマス。`rollout.py` の `model_target`）とその隣へ降ろす。
//! - 行き先は「前衛（前線の敵から 2 マス以内に居る自軍の直接攻撃部隊）が立っているマス」を先に選ぶ。
//!   その場所から前衛を動かして砲台を据える、を 1 組で考える（判断基準 3）。
//! - 一度決めた行き先は、まだ据えられる見込みがある間は持ち続ける（毎手番選び直すと、前線と一緒に
//!   動く行き先を追いかけて降ろせない）。
//! - 行き先の前衛（または味方）がこの手番にまだ動けるなら、輸送車の判断を保留して先に動かす。
//!   空かなければ、手番の終わりに行き先から 1 マス以内へ降ろすか、隣で待つ（判断基準 C）。
//!   前線の後ろが空くかは手番の終わりの占有で決まるので、まだ動ける味方が立つマスも候補にし、
//!   従来の受け持ちの範囲（in_zone）では絞らない。他の輸送車が行き先に決めたマスは選ばない。
//! - 候補は「着いて撃ち始められる手番が早い順、その中で敵の首都に近い順」に並べる（「撃ち続けられる所」）。
//!   行き先を選び直すときは、前の行き先に近い候補を先に選ぶ（方面を往復しない）。
//! - 持ち越した行き先へ近づけない（隣でもない）手番は、待っても進まないので、今降ろせる所のうち
//!   最も前へ降ろす。
//! - 今の手番に降ろせる候補があるのに先の候補を選ぶのは、その候補の射程に中戦車・重自走砲が
//!   居るときだけ（ユーザー指摘「1 手番遅らせて 3 歩くらい進むなら非合理ではない。ただし
//!   中戦車や重自走砲が射程に収まっていることが前提」）。
//! - 前線を作る敵に、山の上の歩兵は数えない（判断基準 A。中央の山の歩兵は砲台で 1 体ずつ片付ければよい）。
//! - 前線の敵の隣には降ろさない（判断基準 B。前衛が攻めに入るマスを砲台と輸送車で塞がない）。
//! - 1 手番で倒される位置には降ろさない（判断基準 1「着く前に取られず、撃ち続けられる所」）。
//! - 降ろす所は、前衛から 2 マス以内で、近くの前衛より敵の首都に近くない所（前衛の盾の後ろ）。

use super::{ArtilleryFerry, Cell, FAR_SITE_SEARCH_TURNS, is_artillery_carrier, is_ferried_gun};
use crate::ai::command::AiCommand;
use crate::ai::context::board::BoardUnit;
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, PlayerId};
use crate::resources::{Terrain, UnitType};
use crate::systems::movement::calculate_reachable_tile_costs;
use bevy_ecs::prelude::*;
use std::cmp::Reverse;

/// 降ろす所と、計画上の前衛との距離の上限（マス）。人間の降ろし先は前衛から 1〜2 マス。
const FRONT_SCREEN_DISTANCE: u32 = 2;
/// 前衛とみなす、前線の敵との距離の上限（マス）。
const VANGUARD_CONTACT_DISTANCE: u32 = 2;
/// 行き先を選び直すとき、前の行き先からの距離をこのマス数＋1 刻みの段に分け、近い段から選ぶ。前線が少し動いただけで
/// 別の方面へ行き先が移り、輸送車が往復するのを防ぐ。
const REPLAN_NEAR_DISTANCE: u32 = 3;

/// 前衛の足元を行き先にする運搬の切り替え（入れれば環境変数より優先する。テスト用）。
#[derive(Resource, Clone, Copy)]
pub(crate) struct FerryFootPlanSwitch(pub bool);

/// 前衛の足元を行き先にする運搬を使うか（`OPENWARS_FERRY_FOOT_PLAN`、既定は無効）。
pub(super) fn foot_plan_enabled(world: &World) -> bool {
    world.get_resource::<FerryFootPlanSwitch>().map_or_else(
        || std::env::var("OPENWARS_FERRY_FOOT_PLAN").is_ok_and(|value| value != "0"),
        |switch| switch.0,
    )
}

/// 輸送車ごとに決めた行き先（手番をまたいで持ち続ける）。
#[derive(Resource, Default)]
pub(crate) struct FerryFootPlans {
    pub(super) plans: HashMap<PlayerId, HashMap<Entity, Cell>>,
}

/// この呼び出しで判断を保留した輸送車（前衛が行き先を空けるのを待つ）。手番の通常の戦術は
/// これらを動かさない。`final_pass` の手番は保留しない（手番の終わりに必ず判断させる）。
#[derive(Resource, Default)]
pub(crate) struct FerryDeferred {
    pub(super) player_id: Option<PlayerId>,
    pub(super) turn: u32,
    pub(super) carriers: HashSet<Entity>,
    pub(super) final_pass: bool,
}

/// この手番に判断を保留している輸送車（通常の戦術から外す）。
pub(crate) fn deferred_carriers(world: &World, player_id: PlayerId, turn: u32) -> HashSet<Entity> {
    world
        .get_resource::<FerryDeferred>()
        .filter(|deferred| deferred.player_id == Some(player_id) && deferred.turn == turn)
        .map(|deferred| deferred.carriers.clone())
        .unwrap_or_default()
}

/// 保留した輸送車が残っていれば、保留を解いて運搬の判断をもう一度させる（手番の終わりの1回）。
pub(crate) fn final_ferry_pass(
    world: &mut World,
    player_id: PlayerId,
    skip: &HashSet<Entity>,
) -> Option<(Entity, AiCommand)> {
    let turn = world
        .get_resource::<crate::resources::MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    let pending = world
        .get_resource::<FerryDeferred>()
        .is_some_and(|deferred| {
            deferred.player_id == Some(player_id)
                && deferred.turn == turn
                && !deferred.final_pass
                && !deferred.carriers.is_empty()
        });
    if !pending {
        return None;
    }
    if let Some(mut deferred) = world.get_resource_mut::<FerryDeferred>() {
        deferred.final_pass = true;
        deferred.carriers.clear();
    }
    super::decide_artillery_ferry(world, player_id, skip)
}

/// 手番の終わりの1回か（保留しない）。
pub(super) fn is_final_pass(world: &World, player_id: PlayerId, turn: u32) -> bool {
    world
        .get_resource::<FerryDeferred>()
        .is_some_and(|deferred| {
            deferred.player_id == Some(player_id) && deferred.turn == turn && deferred.final_pass
        })
}

/// 敵の首都から各マスへの、補給輸送車の移動コスト（部隊は無視）。「前」の物差し。
pub(super) fn capital_costs(board: &crate::ai::context::board::PlayerBoard) -> HashMap<Cell, u32> {
    let Some(carrier) = board
        .units
        .iter()
        .find(|unit| unit.owner == board.player && is_artillery_carrier(&unit.stats))
    else {
        return HashMap::default();
    };
    let Some(capital) = board.properties.iter().find(|property| {
        property.terrain == Terrain::Capital
            && property.owner.is_some()
            && property.owner != Some(board.player)
    }) else {
        return HashMap::default();
    };
    calculate_reachable_tile_costs(
        &board.map,
        &HashMap::default(),
        (capital.position.x, capital.position.y),
        carrier.stats.movement_type,
        u32::MAX / 2,
        u32::MAX,
        board.player,
        carrier.stats.unit_type,
        &board.registry,
    )
    .into_iter()
    .collect()
}

/// 行き先の候補。
#[derive(Clone, Copy)]
struct Candidate {
    cell: Cell,
    /// 輸送車が隣へ着くまでの、この手番より後の手番数。
    turns: u32,
    /// 前衛が立っているマス。
    foot: bool,
    /// この手番に降ろせる見込みがある（着けて、空いているか前衛がこの手番に空けられる）。
    now: bool,
    /// 射程に入る中戦車・重自走砲・重戦車の数。
    heavy: usize,
}

impl ArtilleryFerry<'_> {
    /// 前線を作る敵か。山の上の歩兵は数えない（判断基準 A）。
    fn front_enemy(&self, enemy: &BoardUnit) -> bool {
        !(matches!(enemy.stats.unit_type, UnitType::Infantry | UnitType::Mech)
            && self
                .board
                .map
                .get_terrain(enemy.position.x, enemy.position.y)
                == Some(Terrain::Mountain))
    }

    /// 自軍の直接攻撃部隊（輸送専用と運ぶ砲台を除く）か。
    fn direct_combat(unit: &BoardUnit) -> bool {
        unit.stats.min_range <= 1
            && !crate::ai::v4::rolling_plan::is_non_combat_transport(&unit.stats)
            && !is_ferried_gun(&unit.stats)
    }

    /// 前衛: 前線の敵から [`VANGUARD_CONTACT_DISTANCE`] マス以内に居る自軍の直接攻撃部隊。
    fn vanguard(&self) -> Vec<&BoardUnit> {
        let enemies = self
            .enemies()
            .filter(|enemy| self.front_enemy(enemy))
            .collect::<Vec<_>>();
        self.own()
            .filter(|unit| {
                Self::direct_combat(unit)
                    && enemies.iter().any(|enemy| {
                        self.distance(Self::cell(unit.position), enemy.position)
                            <= VANGUARD_CONTACT_DISTANCE
                    })
            })
            .collect()
    }

    /// 敵の首都までの輸送車の移動コスト（小さいほど前）。
    fn to_capital(&self, cell: Cell) -> u32 {
        self.capital_costs.get(&cell).copied().unwrap_or(u32::MAX)
    }

    /// 前衛の盾の後ろか: 前衛から [`FRONT_SCREEN_DISTANCE`] マス以内で、近くの前衛より前に出ない。
    fn behind_vanguard(&self, cell: Cell, vanguard: &[&BoardUnit]) -> bool {
        if !vanguard
            .iter()
            .any(|unit| self.distance(cell, unit.position) <= FRONT_SCREEN_DISTANCE)
        {
            return false;
        }
        let nearest_front = vanguard
            .iter()
            .filter(|unit| self.distance(cell, unit.position) <= FRONT_SCREEN_DISTANCE + 1)
            .map(|unit| self.to_capital(Self::cell(unit.position)))
            .min()
            .unwrap_or(u32::MAX);
        self.to_capital(cell) >= nearest_front
    }

    /// その位置の射程に入る中戦車・重自走砲・重戦車の数。
    fn heavy_in_range(&self, gun: &BoardUnit, cell: Cell) -> usize {
        self.enemies()
            .filter(|enemy| {
                matches!(
                    enemy.stats.unit_type,
                    UnitType::MdTank | UnitType::HeavySpGun | UnitType::TankZ
                ) && (gun.stats.min_range..=gun.stats.max_range)
                    .contains(&self.distance(cell, enemy.position))
            })
            .count()
    }

    /// マスに居る自軍の前衛（行き先の足元に立つ部隊）。
    fn vanguard_on<'v>(&self, cell: Cell, vanguard: &[&'v BoardUnit]) -> Option<&'v BoardUnit> {
        vanguard
            .iter()
            .copied()
            .find(|unit| Self::cell(unit.position) == cell)
    }

    /// マスに立っていて、この手番にまだ動ける自軍の部隊（行き先を空けられる）。前衛に限らない。
    fn movable_own_on(&self, cell: Cell) -> Option<&BoardUnit> {
        self.own().find(|unit| {
            !unit.transported && Self::cell(unit.position) == cell && self.may_still_move(unit)
        })
    }

    /// その部隊がこの手番にまだ動けるか（行き先を空けられる）。
    fn may_still_move(&self, unit: &BoardUnit) -> bool {
        unit.action_completed == Some(false)
            && !self.skip.contains(&unit.entity)
            && !self.moved.contains(&unit.entity)
    }

    /// 行き先にできるマスか。`allow_foot` なら、前衛が立っているマスも認める（空けるのを待つ）。
    fn foot_site_ok(
        &self,
        gun: &BoardUnit,
        cell: Cell,
        current: Cell,
        vanguard: &[&BoardUnit],
        allow_foot: bool,
    ) -> bool {
        self.foot_site_reject(gun, cell, current, vanguard, allow_foot)
            .is_none()
    }

    /// 行き先にできないマスなら、その理由（最初に当たった条件）。
    fn foot_site_reject(
        &self,
        gun: &BoardUnit,
        cell: Cell,
        current: Cell,
        vanguard: &[&BoardUnit],
        allow_foot: bool,
    ) -> Option<&'static str> {
        // 空いているか、`allow_foot` なら前衛かこの手番にまだ動ける味方が立っている（空くのを待つ）。
        // 前線の後ろは手番の終わりの占有で決まるので、受け持ちの範囲（in_zone）では絞らない。
        let free = cell == current || !self.occupancy.contains_key(&cell);
        let vacatable = allow_foot
            && (self.vanguard_on(cell, vanguard).is_some() || self.movable_own_on(cell).is_some());
        let gun_hp = gun.health.unwrap_or(100).max(1);
        if !(free || vacatable) {
            Some("occupied")
        } else if !self.passable(&gun.stats, cell) || !self.reboardable(gun, cell) {
            Some("impassable")
        } else if self.on_own_facility(cell)
            || self.on_unowned_property(cell)
            || self.is_city_reserved_for_repair(cell, gun)
        {
            Some("property")
        } else if !self.behind_vanguard(cell, vanguard) {
            Some("not_behind")
        } else if self.threat.damage_hp(gun, cell) >= gun_hp {
            // 1 手番で倒される位置には降ろさない
            Some("threat")
        } else if self
            .enemies()
            .any(|enemy| self.front_enemy(enemy) && self.distance(cell, enemy.position) <= 1)
        {
            // 前線の敵の隣（前衛が攻めに入るマス）には降ろさない
            Some("enemy_adjacent")
        } else {
            None
        }
    }

    /// 行き先を選ぶ（[`FAR_SITE_SEARCH_TURNS`] 手番以内に着けるマスから）。
    fn choose_foot_site(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
        vanguard: &[&BoardUnit],
        previous: Option<Cell>,
    ) -> Option<Candidate> {
        let current = Self::cell(carrier.position);
        let reach = calculate_reachable_tile_costs(
            &self.board.map,
            self.occupancy,
            current,
            carrier.stats.movement_type,
            carrier
                .stats
                .max_movement
                .saturating_mul(FAR_SITE_SEARCH_TURNS),
            carrier.stats.max_fuel,
            self.board.player,
            carrier.stats.unit_type,
            &self.board.registry,
        );
        // 降ろすマスごとに、隣の止まれるマスへ着く最小コスト（今手番に止まれるかは問わない）。
        let mut drop_cost = HashMap::<Cell, u32>::default();
        for (stop, cost) in &reach {
            for cell in self.board.map.get_adjacent(stop.0, stop.1) {
                let entry = drop_cost.entry(cell).or_insert(u32::MAX);
                *entry = (*entry).min(*cost);
            }
        }
        // 他の輸送車が行き先に決めたマスは選ばない（同じマスを取り合わない）。
        let taken = self
            .foot_plans
            .borrow()
            .iter()
            .filter(|(other, _)| **other != carrier.entity)
            .map(|(_, cell)| *cell)
            .collect::<HashSet<_>>();
        let mut candidates = drop_cost
            .into_iter()
            .filter(|(cell, _)| {
                !taken.contains(cell) && self.foot_site_ok(gun, *cell, current, vanguard, true)
            })
            .map(|(cell, cost)| {
                let turns = Self::turns_to_drop(carrier, cost);
                let foot = self.vanguard_on(cell, vanguard).is_some();
                let occupied = cell != current && self.occupancy.contains_key(&cell);
                let now = turns == 0 && (!occupied || self.movable_own_on(cell).is_some());
                Candidate {
                    cell,
                    turns,
                    foot,
                    now,
                    heavy: self.heavy_in_range(gun, cell),
                }
            })
            .collect::<Vec<_>>();
        // 今降ろせる候補があるなら、先へ送る候補は中戦車・重自走砲が射程に入るものだけにする。
        if candidates.iter().any(|candidate| candidate.now) {
            candidates.retain(|candidate| candidate.now || candidate.heavy > 0);
        }
        // 前の行き先があれば、その近くの候補を先に選ぶ（4 マス刻みで近い段から。同じ方面で選び直す）。
        candidates.into_iter().max_by_key(|candidate| {
            (
                Reverse(previous.map_or(0, |cell| {
                    self.distance(
                        candidate.cell,
                        GridPosition {
                            x: cell.0,
                            y: cell.1,
                        },
                    ) / (REPLAN_NEAR_DISTANCE + 1)
                })),
                candidate.foot,
                Reverse(candidate.turns),
                Reverse(self.to_capital(candidate.cell)),
                candidate.heavy,
                self.emplacement_value(gun, candidate.cell),
                Reverse(candidate.cell),
            )
        })
    }

    /// 診断用: 前衛から [`FRONT_SCREEN_DISTANCE`] マス以内のマスを、行き先にできない理由ごとに数える。
    fn foot_rejects(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
        vanguard: &[&BoardUnit],
    ) -> Vec<(&'static str, usize)> {
        let current = Self::cell(carrier.position);
        let mut counts = HashMap::<&'static str, usize>::default();
        let map = &self.board.map;
        let cells = (0..map.height)
            .flat_map(|y| (0..map.width).map(move |x| (x, y)))
            .filter(|cell| {
                vanguard
                    .iter()
                    .any(|unit| self.distance(*cell, unit.position) <= FRONT_SCREEN_DISTANCE)
            })
            .collect::<Vec<_>>();
        for cell in cells {
            let reason = self
                .foot_site_reject(gun, cell, current, vanguard, true)
                .unwrap_or("ok_but_unreachable");
            *counts.entry(reason).or_default() += 1;
        }
        let mut counts = counts.into_iter().collect::<Vec<_>>();
        counts.sort();
        counts
    }

    /// 前衛の足元を行き先にする運搬の1手。この方式で判断しないとき（前衛が居ない、行き先が無い）は
    /// None を返し、従来の運び方に任せる。`Some(None)` は、前衛が行き先を空けるのを待つため
    /// この呼び出しでは判断を保留する。
    pub(super) fn deliver_by_foot_plan(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
    ) -> Option<Option<AiCommand>> {
        let vanguard = self.vanguard();
        // 前線ができる前（前衛が居ない）は、迎え撃つ要衝へ運ぶ。
        if vanguard.is_empty()
            && !self.capital_costs.is_empty()
            && let Some(decision) = self.deliver_to_intercept(carrier, gun)
        {
            return Some(decision);
        }
        if vanguard.is_empty() || self.capital_costs.is_empty() {
            if super::drop_diagnostics_enabled() {
                eprintln!(
                    "FERRY-FOOT id={} gun_at={:?} fallback(no vanguard={} no capital={})",
                    carrier.entity.to_bits(),
                    Self::cell(carrier.position),
                    vanguard.is_empty(),
                    self.capital_costs.is_empty(),
                );
            }
            return None;
        }
        let current = Self::cell(carrier.position);
        let fresh = !self.moved.contains(&carrier.entity);
        let previous = self.foot_plans.borrow().get(&carrier.entity).copied();
        let kept = previous.filter(|cell| self.foot_site_ok(gun, *cell, current, &vanguard, true));
        let (target, reason) = match kept {
            Some(cell) => (cell, "kept"),
            None => {
                let Some(candidate) = self.choose_foot_site(carrier, gun, &vanguard, previous)
                else {
                    if super::drop_diagnostics_enabled() {
                        eprintln!(
                            "FERRY-FOOT id={} gun_at={:?} fallback(no candidate, vanguard={}) rejects={:?}",
                            carrier.entity.to_bits(),
                            current,
                            vanguard.len(),
                            self.foot_rejects(carrier, gun, &vanguard),
                        );
                    }
                    // 前の行き先は残す（次に選び直すとき、同じ方面を先に探す）
                    return None;
                };
                if super::drop_diagnostics_enabled()
                    && let Some(prev) = previous
                {
                    // 前の行き先を捨てた理由（方面の入れ替わりを調べる）
                    eprintln!(
                        "FERRY-REPLAN id={} gun_at={:?} prev={:?} why={} new={:?} foot={} turns={} heavy={}",
                        carrier.entity.to_bits(),
                        current,
                        prev,
                        self.foot_site_reject(gun, prev, current, &vanguard, true)
                            .unwrap_or("-"),
                        candidate.cell,
                        candidate.foot,
                        candidate.turns,
                        candidate.heavy,
                    );
                }
                (
                    candidate.cell,
                    if candidate.foot { "new-foot" } else { "new" },
                )
            }
        };
        self.foot_plans.borrow_mut().insert(carrier.entity, target);
        let stops = if fresh {
            self.stops(carrier)
        } else {
            vec![current]
        };
        let hp = carrier.health.unwrap_or(100).max(1);
        let safe_stops = stops
            .iter()
            .copied()
            .filter(|stop| self.threat.damage_hp(carrier, *stop) < hp)
            .collect::<Vec<_>>();
        // 行き先にまだ前衛（か味方）が立っていて、この手番に動けるなら、先に動かす（判断を保留）。
        if fresh
            && !self.final_pass
            && target != current
            && let Some(unit) = self.movable_own_on(target)
            && safe_stops
                .iter()
                .any(|stop| *stop != target && self.distance(*stop, unit.position) <= 1)
        {
            self.deferred.borrow_mut().insert(carrier.entity);
            if super::drop_diagnostics_enabled() {
                eprintln!(
                    "FERRY-FOOT id={} gun_at={:?} plan={:?} {reason} -> defer({:?} on plan)",
                    carrier.entity.to_bits(),
                    current,
                    target,
                    unit.stats.unit_type,
                );
            }
            return Some(None);
        }
        let target_pos = GridPosition {
            x: target.0,
            y: target.1,
        };
        // 今の手番に止まれるマスと、その隣の降ろせるマスの組。
        let drops = safe_stops
            .iter()
            .flat_map(|stop| {
                self.board
                    .map
                    .get_adjacent(stop.0, stop.1)
                    .into_iter()
                    .map(move |cell| (*stop, cell))
            })
            .filter(|(stop, cell)| {
                cell != stop && self.foot_site_ok(gun, *cell, current, &vanguard, false)
            })
            .collect::<Vec<_>>();
        // 行き先と、その隣の今降ろせるマスへ降ろす（射程の中戦車・重自走砲、射撃の価値の順）。
        let near = drops
            .iter()
            .copied()
            .filter(|(_, cell)| self.distance(*cell, target_pos) <= 1)
            .max_by_key(|(stop, cell)| {
                (
                    self.heavy_in_range(gun, *cell),
                    self.emplacement_value(gun, *cell),
                    self.on_own_property(*cell),
                    Reverse(self.distance(*cell, target_pos)),
                    Reverse(self.threat.damage_hp(carrier, *stop)),
                    Reverse((*stop, *cell)),
                )
            });
        if let Some((stop, cell)) = near {
            return Some(Some(
                self.foot_drop(carrier, gun, target, reason, "drop", stop, cell),
            ));
        }
        if fresh && super::drop_diagnostics_enabled() {
            self.diagnose_no_drop(carrier, gun, target, &vanguard, &safe_stops);
        }
        // 降ろせなければ行き先へ近づく。行き先の隣まで来ていれば、そこで待つ（前衛が未着）。
        let costs = self.travel_costs(carrier, target);
        let next = safe_stops
            .iter()
            .copied()
            .filter(|stop| *stop != target)
            .min_by_key(|stop| {
                (
                    costs.get(stop).copied().unwrap_or(u32::MAX),
                    self.threat.damage_hp(carrier, *stop),
                    *stop,
                )
            })
            .unwrap_or(current);
        // 前の手番から持ち越した行き先へ近づけない（隣でもない）なら、待っても進まないので、
        // 今降ろせる所のうち最も前へ降ろす（決めた手番は 1 手番だけ待つ）。
        if fresh && reason == "kept" && next == current && self.distance(current, target_pos) > 1 {
            let stuck = drops.iter().copied().max_by_key(|(stop, cell)| {
                (
                    self.heavy_in_range(gun, *cell),
                    Reverse(self.to_capital(*cell)),
                    self.emplacement_value(gun, *cell),
                    Reverse(self.threat.damage_hp(carrier, *stop)),
                    Reverse((*stop, *cell)),
                )
            });
            if let Some((stop, cell)) = stuck {
                return Some(Some(self.foot_drop(
                    carrier,
                    gun,
                    target,
                    reason,
                    "drop-stuck",
                    stop,
                    cell,
                )));
            }
        }
        if super::drop_diagnostics_enabled() {
            eprintln!(
                "FERRY-FOOT id={} gun_at={:?} plan={:?} {reason} -> {} to={:?}",
                carrier.entity.to_bits(),
                current,
                target,
                if next == current { "wait" } else { "move" },
                next,
            );
        }
        if !fresh {
            return Some(None);
        }
        Some(Some(AiCommand::Wait {
            target_pos: GridPosition {
                x: next.0,
                y: next.1,
            },
        }))
    }

    /// 迎え撃つ要衝（前線ができる前の行き先）。`rollout.py` の `model_target` と同じ:
    /// 輸送車が行けるマスのうち、
    /// - 橋から 2 マス以内か、拠点（都市・工場・首都）の隣で、
    /// - 敵がこちらの首都へ向かう最短の道の上か、その隣にあり、
    /// - 自軍の直接攻撃部隊が敵より遅れずに着ける
    ///
    /// マスを、拠点の上を先に、自軍の首都から遠い（前の）順、輸送車から近い順に選ぶ。
    fn intercept_site(&self, carrier: &BoardUnit, gun: &BoardUnit) -> Option<Cell> {
        let map = &self.board.map;
        let own_capital = self.board.properties.iter().find(|property| {
            property.terrain == Terrain::Capital && property.owner == Some(self.board.player)
        })?;
        let own_capital = Self::cell(own_capital.position);
        let reach_from = |start: Cell, unit: &BoardUnit, occupancy: &HashMap<Cell, _>| {
            calculate_reachable_tile_costs(
                map,
                occupancy,
                start,
                unit.stats.movement_type,
                u32::MAX / 2,
                u32::MAX,
                unit.owner,
                unit.stats.unit_type,
                &self.board.registry,
            )
        };
        let empty = HashMap::default();
        // 敵の進む道（首都への最短の道の上のマス）と、敵が着くまでの手番。
        let mut flow = HashSet::<Cell>::default();
        let mut enemy_turns = HashMap::<Cell, u32>::default();
        for enemy in self.enemies() {
            let from_enemy = reach_from(Self::cell(enemy.position), enemy, &empty);
            let to_capital = reach_from(own_capital, enemy, &empty);
            let total = from_enemy.get(&own_capital).copied();
            let movement = enemy.stats.max_movement.max(1);
            for (cell, cost) in &from_enemy {
                let turns = cost.div_ceil(movement);
                let entry = enemy_turns.entry(*cell).or_insert(u32::MAX);
                *entry = (*entry).min(turns);
                if let (Some(total), Some(rest)) = (total, to_capital.get(cell))
                    && cost + rest <= total
                {
                    flow.insert(*cell);
                }
            }
        }
        // 自軍の直接攻撃部隊が着くまでの手番（敵のマスは通れない）。
        let enemy_cells = self
            .occupancy
            .iter()
            .filter(|(_, info)| info.player_id != self.board.player)
            .map(|(cell, info)| (*cell, info.clone()))
            .collect::<HashMap<_, _>>();
        let mut own_turns = HashMap::<Cell, u32>::default();
        for unit in self.own().filter(|unit| Self::direct_combat(unit)) {
            let movement = unit.stats.max_movement.max(1);
            for (cell, cost) in reach_from(Self::cell(unit.position), unit, &enemy_cells) {
                let entry = own_turns.entry(cell).or_insert(u32::MAX);
                *entry = (*entry).min(cost.div_ceil(movement));
            }
        }
        let own_capital_costs = reach_from(own_capital, carrier, &empty);
        let from_carrier = reach_from(Self::cell(carrier.position), carrier, &empty);
        let property_terrain = |cell: Cell| {
            matches!(
                map.get_terrain(cell.0, cell.1),
                Some(Terrain::City | Terrain::Factory | Terrain::Capital)
            )
        };
        let bridges = (0..map.height)
            .flat_map(|y| (0..map.width).map(move |x| (x, y)))
            .filter(|(x, y)| map.get_terrain(*x, *y) == Some(Terrain::Bridge))
            .collect::<Vec<_>>();
        let properties = self
            .board
            .properties
            .iter()
            .map(|property| Self::cell(property.position))
            .collect::<Vec<_>>();
        let at = |cell: Cell| GridPosition {
            x: cell.0,
            y: cell.1,
        };
        from_carrier
            .iter()
            .filter(|(cell, _)| self.passable(&gun.stats, **cell))
            .filter(|(cell, _)| {
                bridges
                    .iter()
                    .any(|bridge| self.distance(**cell, at(*bridge)) <= 2)
                    || properties
                        .iter()
                        .any(|property| self.distance(**cell, at(*property)) <= 1)
            })
            .filter(|(cell, _)| {
                flow.contains(cell)
                    || map
                        .get_adjacent(cell.0, cell.1)
                        .iter()
                        .any(|neighbor| flow.contains(neighbor))
            })
            .filter(|(cell, _)| {
                own_turns.get(cell).copied().unwrap_or(u32::MAX)
                    <= enemy_turns.get(cell).copied().unwrap_or(u32::MAX)
            })
            .max_by_key(|(cell, cost)| {
                (
                    property_terrain(**cell),
                    own_capital_costs.get(cell).copied().unwrap_or(0),
                    Reverse(**cost),
                    Reverse(**cell),
                )
            })
            .map(|(cell, _)| *cell)
    }

    /// 前線ができる前の運搬: 迎え撃つ要衝とその隣へ降ろし、降ろせなければ近づく。
    /// 要衝が無ければ None（従来の運び方に任せる）。
    fn deliver_to_intercept(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
    ) -> Option<Option<AiCommand>> {
        let target = self.intercept_site(carrier, gun)?;
        let current = Self::cell(carrier.position);
        let fresh = !self.moved.contains(&carrier.entity);
        let stops = if fresh {
            self.stops(carrier)
        } else {
            vec![current]
        };
        let hp = carrier.health.unwrap_or(100).max(1);
        let gun_hp = gun.health.unwrap_or(100).max(1);
        let target_pos = GridPosition {
            x: target.0,
            y: target.1,
        };
        let safe_stops = stops
            .into_iter()
            .filter(|stop| self.threat.damage_hp(carrier, *stop) < hp)
            .collect::<Vec<_>>();
        // 要衝とその隣の、今降ろせるマス（要衝の上、拠点の上、射程の中戦車・重自走砲の順）。
        let drop = safe_stops
            .iter()
            .flat_map(|stop| {
                self.board
                    .map
                    .get_adjacent(stop.0, stop.1)
                    .into_iter()
                    .map(move |cell| (*stop, cell))
            })
            .filter(|(stop, cell)| {
                cell != stop
                    && self.distance(*cell, target_pos) <= 1
                    && (*cell == current || !self.occupancy.contains_key(cell))
                    && self.passable(&gun.stats, *cell)
                    && self.reboardable(gun, *cell)
                    && !self.on_own_facility(*cell)
                    && !self.on_unowned_property(*cell)
                    && !self.is_city_reserved_for_repair(*cell, gun)
                    && self.threat.damage_hp(gun, *cell) < gun_hp
            })
            .max_by_key(|(stop, cell)| {
                (
                    *cell == target,
                    self.on_own_property(*cell),
                    self.heavy_in_range(gun, *cell),
                    self.emplacement_value(gun, *cell),
                    Reverse(self.threat.damage_hp(carrier, *stop)),
                    Reverse((*stop, *cell)),
                )
            });
        if let Some((stop, cell)) = drop {
            return Some(Some(self.foot_drop(
                carrier,
                gun,
                target,
                "intercept",
                "drop",
                stop,
                cell,
            )));
        }
        let costs = self.travel_costs(carrier, target);
        let next = safe_stops
            .iter()
            .copied()
            .filter(|stop| *stop != target)
            .min_by_key(|stop| {
                (
                    costs.get(stop).copied().unwrap_or(u32::MAX),
                    self.threat.damage_hp(carrier, *stop),
                    *stop,
                )
            })
            .unwrap_or(current);
        if super::drop_diagnostics_enabled() {
            eprintln!(
                "FERRY-FOOT id={} gun_at={:?} plan={:?} intercept -> {} to={:?}",
                carrier.entity.to_bits(),
                current,
                target,
                if next == current { "wait" } else { "move" },
                next,
            );
        }
        if !fresh {
            return Some(None);
        }
        Some(Some(AiCommand::Wait {
            target_pos: GridPosition {
                x: next.0,
                y: next.1,
            },
        }))
    }

    /// 診断用: 行き先の近くに降ろせない理由を出す（`FERRY-BLOCK`）。行き先と隣のマスごとに、
    /// 降ろせない条件・立っている部隊・隣の止まれるマスの状態を並べ、味方の部隊が居なければ
    /// 降ろせたか（`cf_no_own`）も出す。
    fn diagnose_no_drop(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
        target: Cell,
        vanguard: &[&BoardUnit],
        safe_stops: &[Cell],
    ) {
        let current = Self::cell(carrier.position);
        let map = &self.board.map;
        let occupant = |cell: Cell| {
            self.board.units.iter().find(|unit| {
                unit.is_deployed()
                    && Self::cell(unit.position) == cell
                    && unit.entity != carrier.entity
            })
        };
        let describe = |unit: &BoardUnit| {
            let side = if unit.owner == self.board.player {
                if self.moved.contains(&unit.entity) {
                    "own-moved"
                } else if self.may_still_move(unit) {
                    "own-unmoved"
                } else {
                    "own-acted"
                }
            } else {
                "enemy"
            };
            format!("{side}:{:?}", unit.stats.unit_type)
        };
        // 輸送車が今手番に通れるマス（味方は通り抜けられる）
        let reach = calculate_reachable_tile_costs(
            map,
            self.occupancy,
            current,
            carrier.stats.movement_type,
            carrier.stats.max_movement,
            carrier.fuel.unwrap_or(carrier.stats.max_fuel),
            carrier.owner,
            carrier.stats.unit_type,
            &self.board.registry,
        );
        let mut near = vec![target];
        near.extend(map.get_adjacent(target.0, target.1));
        let mut parts = Vec::new();
        for cell in &near {
            let reason = self
                .foot_site_reject(gun, *cell, current, vanguard, false)
                .unwrap_or("ok");
            let who = occupant(*cell).map(describe).unwrap_or_default();
            let stops = map
                .get_adjacent(cell.0, cell.1)
                .into_iter()
                .filter(|stop| stop != cell)
                .map(|stop| {
                    if safe_stops.contains(&stop) {
                        "S".to_string()
                    } else if let Some(unit) = occupant(stop) {
                        if reach.contains_key(&stop) {
                            format!("[{}]", describe(unit))
                        } else {
                            format!("[far {}]", describe(unit))
                        }
                    } else if reach.contains_key(&stop) {
                        "unsafe".to_string()
                    } else {
                        "far".to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(",");
            parts.push(format!("{cell:?}:{reason}{{{who}}}<{stops}>"));
        }
        // 味方の部隊が居なければ（敵だけ）、行き先の近くへ降ろせたか
        let enemy_only = self
            .occupancy
            .iter()
            .filter(|(_, info)| info.player_id != self.board.player)
            .map(|(cell, info)| (*cell, info.clone()))
            .collect::<HashMap<_, _>>();
        let hp = carrier.health.unwrap_or(100).max(1);
        let stops_cf = super::stops(self.board, &enemy_only, carrier)
            .into_iter()
            .filter(|stop| self.threat.damage_hp(carrier, *stop) < hp)
            .collect::<Vec<_>>();
        let cf_no_own = near.iter().any(|cell| {
            let reason = self.foot_site_reject(gun, *cell, current, vanguard, false);
            let own_occupied = occupant(*cell).is_some_and(|unit| unit.owner == self.board.player);
            (reason.is_none() || (reason == Some("occupied") && own_occupied))
                && stops_cf
                    .iter()
                    .any(|stop| stop != cell && map.get_adjacent(stop.0, stop.1).contains(cell))
        });
        eprintln!(
            "FERRY-BLOCK id={} gun_at={:?} plan={:?} final={} cf_no_own={} near={}",
            carrier.entity.to_bits(),
            current,
            target,
            self.final_pass,
            cf_no_own,
            parts.join(" "),
        );
    }

    /// 砲台を降ろす命令（行き先は使い終わるので消す）。
    #[allow(clippy::too_many_arguments)]
    fn foot_drop(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
        target: Cell,
        reason: &str,
        kind: &str,
        stop: Cell,
        cell: Cell,
    ) -> AiCommand {
        if super::drop_diagnostics_enabled() {
            eprintln!(
                "FERRY-FOOT id={} gun_at={:?} plan={:?} {reason} -> {kind} stop={:?} cell={:?} heavy={}",
                carrier.entity.to_bits(),
                Self::cell(carrier.position),
                target,
                stop,
                cell,
                self.heavy_in_range(gun, cell),
            );
        }
        self.foot_plans.borrow_mut().remove(&carrier.entity);
        AiCommand::Drop {
            transport_target_pos: GridPosition {
                x: stop.0,
                y: stop.1,
            },
            cargo_drop_pos: GridPosition {
                x: cell.0,
                y: cell.1,
            },
            cargo_entity: gun.entity,
        }
    }
}
