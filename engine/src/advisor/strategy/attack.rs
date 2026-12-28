//! 攻める場所。「この手番、どこを攻めればよいか」に、1 か所だけで答える。
//!
//! 動ける部隊が今すぐ攻撃できる敵を、ゲームの規則どおりに調べ、いちばん敵を減らせる場所を選ぶ。
//! V4 同士の対局（8 マップ、24 局）では、V4 がその手番に減らした敵の 8 割が、この場所にいた。
//! V4 の分隊の行き先は使わない。広いマップでは遠くの敵を目標に持つので、実際に戦う場所と合わない。

use std::cmp::Reverse;

use bevy_ecs::prelude::*;
use serde::Serialize;

use super::super::analysis::{self, Stop};
use super::super::facts::{AmmoLeft, Counter, combat_with_counter};
use super::super::moves::{Cell, UnitKey, UnitTypeKey};
use super::Plan;
use super::targets::{CaptureTarget, ProductionRange, Stakes};
use crate::collections::{HashMap, HashSet};
use crate::components::{
    ActionCompleted, Ammo, Faction, GridPosition, Health, PlayerId, Property, Transporting,
    UnitStats,
};
use crate::resources::Map;
use crate::systems::combat;

/// 1 か所とみなす広さ。中心の敵から、このマス数まで。届くかどうかの判定には使わない。
const RADIUS: u32 = 3;
/// 満タンの HP。
const MAX_HP: u32 = 100;

/// 「どこを攻めればよいか」への答え。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AttackAdvice {
    /// この手番に攻める場所
    Strike { value: AttackPlan },
    /// 攻撃が届く敵がいない。次に向かう拠点。勧める拠点がなければ None
    Advance { value: Option<Prize> },
    /// 動ける部隊が残っていない
    Done,
}

impl AttackAdvice {
    /// この手番に攻める場所。
    pub fn strike(&self) -> Option<&AttackPlan> {
        match self {
            Self::Strike { value } => Some(value),
            Self::Advance { .. } | Self::Done => None,
        }
    }
}

/// 攻める場所。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct AttackPlan {
    /// 中心にいる敵のマス
    pub at: Cell,
    /// 場所の呼び名に使う、中心からいちばん近い拠点。`radius` より遠ければ None
    pub landmark: Option<Landmark>,
    pub radius: u32,
    /// だれが、どこから、どの敵を攻撃するか。損害を大きく与える順
    pub strikes: Vec<Strike>,
    /// 攻撃する敵。`strikes` に出てくる順
    pub targets: Vec<AttackTarget>,
    /// 与える損害の見込み（G）
    pub dealt: u32,
    /// 反撃で受ける損害の見込み（G）。先に削った敵の反撃が弱まる分は、引いてある
    pub received: u32,
    /// 範囲にいる部隊と、攻撃に加わる部隊の、費用 × HP の合計（G）
    pub own: u64,
    /// 範囲にいる敵の、費用 × HP の合計（G）
    pub enemy: u64,
    /// ここで敵を減らすと取りに行ける拠点のうち、取ると最も有利になるもの
    pub prize: Option<Prize>,
}

/// 目印の拠点。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct Landmark {
    pub at: Cell,
    pub terrain: &'static str,
}

/// 1 部隊の攻撃。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct Strike {
    pub unit: UnitKey,
    pub unit_type: UnitTypeKey,
    /// 攻撃するマス。動かずに攻撃するなら今いるマス
    pub to: Cell,
    pub target: UnitKey,
}

/// 攻撃する敵。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct AttackTarget {
    pub unit: UnitKey,
    pub unit_type: UnitTypeKey,
    pub at: Cell,
    /// 全員で攻撃すると倒せる見込みか。乱数があるので確定ではない
    pub defeated: bool,
}

/// これから取りに行く拠点。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Prize {
    pub at: Cell,
    pub terrain: &'static str,
    /// 取ると何が有利になるか。ルールから分かることしかなければ None
    pub reason: Option<String>,
}

/// 今すぐできる攻撃。部隊と敵の組ごとに 1 つ。
pub(super) struct Attack {
    unit: Entity,
    target: Entity,
    /// 与えるダメージの期待値
    damage: u32,
    /// 攻撃できるマスと、そこで受ける反撃。反撃の小さい順
    from: Vec<(Option<Counter>, Cell)>,
}

/// 動ける部隊が今すぐできる攻撃を、部隊と敵の位置（行・列）の順にすべて挙げる。盤面は変えない。
pub(super) fn available(world: &mut World, player: PlayerId) -> Vec<Attack> {
    let mut found: HashMap<(Entity, Entity), Attack> = HashMap::default();
    for Stop { unit, at, still } in analysis::stops(world, player) {
        for target in combat::get_attackable_targets_at(world, unit, at, still) {
            let Some((facts, counter)) = combat_with_counter(world, unit, at.into(), target) else {
                continue;
            };
            let damage = facts.enemy.before.raw - facts.enemy.after_expected.raw;
            let attack = found.entry((unit, target)).or_insert_with(|| Attack {
                unit,
                target,
                damage,
                from: Vec::new(),
            });
            // 距離で使う武器が変わると、ダメージも変わる。強い方で撃てるマスだけを残す
            if damage > attack.damage {
                attack.damage = damage;
                attack.from.clear();
            }
            if damage == attack.damage {
                attack.from.push((counter, at.into()));
            }
        }
    }
    let mut attacks: Vec<_> = found.into_values().collect();
    for attack in &mut attacks {
        // 部隊の HP で頭打ちにする前のダメージで比べる。どこでも全滅するなら、守りの固いマスを選ぶ
        attack.from.sort_unstable_by_key(|(counter, at)| {
            let weapon = counter.and_then(|counter| counter.weapons[0]);
            let damage = weapon.map_or(0, |(_, profile)| profile.damage(MAX_HP));
            (damage, at.y, at.x)
        });
    }
    let position = |unit: Entity| world.get::<GridPosition>(unit).map(|at| (at.y, at.x));
    attacks.sort_unstable_by_key(|attack| (position(attack.unit), position(attack.target)));
    attacks
}

/// 盤面にいる敵。
#[derive(Clone, Copy)]
struct Foe {
    unit: Entity,
    unit_type: UnitTypeKey,
    at: GridPosition,
    hp: u32,
    ammo: AmmoLeft,
    cost: u32,
}

/// 盤面にいる敵。位置（行・列）の順。
fn foes(plan: &Plan) -> Vec<Foe> {
    let mut foes: Vec<_> = plan
        .world
        .iter_entities()
        .filter(|unit| !unit.contains::<Transporting>())
        .filter(|unit| {
            unit.get::<Faction>()
                .is_some_and(|side| side.0 != plan.player)
        })
        .filter_map(|unit| {
            let stats = unit.get::<UnitStats>()?;
            Some(Foe {
                unit: unit.id(),
                unit_type: UnitTypeKey(stats.unit_type),
                at: *unit.get()?,
                hp: unit.get::<Health>()?.current,
                ammo: unit
                    .get::<Ammo>()
                    .map_or((0, 0), |ammo| (ammo.ammo1, ammo.ammo2)),
                cost: stats.cost,
            })
        })
        .collect();
    foes.sort_unstable_by_key(|foe| (foe.at.y, foe.at.x));
    foes
}

/// 1 か所への攻撃の割り当て。
#[derive(Default)]
struct Assault<'a> {
    strikes: Vec<(&'a Attack, Cell)>,
    /// 攻撃した敵と、残る HP の見込み。攻撃する順
    left: Vec<(Entity, u32)>,
    dealt: u32,
    received: u32,
}

/// 次に割り当てる攻撃。
struct Next<'a> {
    attack: &'a Attack,
    to: Cell,
    dealt: u32,
    received: u32,
    /// 反撃した後の、敵の残弾
    ammo: AmmoLeft,
}

/// `foes` だけを相手に、敵をいちばん減らせる攻撃から順に割り当てる。
///
/// 1 部隊は 1 回だけ攻撃し、同じマスには 1 部隊しか止まれない。先に削った敵は、残りの HP までしか
/// 減らせず、反撃も残りの HP と残弾で計算する。
fn assign<'a>(attacks: &'a [Attack], foes: &[&Foe]) -> Assault<'a> {
    // 攻撃を割り当てるたびに、敵の HP と残弾を減らしていく
    let mut now: HashMap<Entity, Foe> = foes.iter().map(|foe| (foe.unit, **foe)).collect();
    let mut pool: Vec<&Attack> = attacks
        .iter()
        .filter(|attack| now.contains_key(&attack.target))
        .collect();
    let mut taken: HashSet<Cell> = HashSet::default();
    let mut assault = Assault::default();
    loop {
        let next = pool
            .iter()
            .filter_map(|&attack| {
                let (counter, to) = attack.from.iter().find(|(_, to)| !taken.contains(to))?;
                let foe = now[&attack.target];
                let hit = counter.and_then(|counter| {
                    let (damage, ammo) = counter.hit(foe.hp, foe.ammo)?;
                    Some((counter.received_value(damage), ammo))
                });
                let (received, ammo) = hit.unwrap_or((0, foe.ammo));
                Some(Next {
                    attack,
                    to: *to,
                    dealt: foe.cost * attack.damage.min(foe.hp) / MAX_HP,
                    received,
                    ammo,
                })
            })
            .filter(|next| next.dealt > 0)
            // 同じよさなら、並び（部隊の位置の順）が先のものを選ぶ
            .rev()
            .max_by_key(|next| (next.dealt, Reverse(next.received)));
        let Some(next) = next else {
            return assault;
        };
        let target = next.attack.target;
        let foe = now.get_mut(&target).expect("相手は foes にいる");
        foe.hp = foe.hp.saturating_sub(next.attack.damage);
        foe.ammo = next.ammo;
        let left = foe.hp;
        match assault.left.iter_mut().find(|(unit, _)| *unit == target) {
            Some((_, hp)) => *hp = left,
            None => assault.left.push((target, left)),
        }
        assault.strikes.push((next.attack, next.to));
        assault.dealt += next.dealt;
        assault.received += next.received;
        taken.insert(next.to);
        pool.retain(|other| other.unit != next.attack.unit);
    }
}

/// 答えを決める。`captures` は、取ると特に有利になる拠点。
pub(super) fn advise(
    plan: &Plan,
    attacks: &[Attack],
    sites: &ProductionRange,
    captures: &[CaptureTarget],
) -> AttackAdvice {
    if let Some(value) = place(plan, attacks, sites) {
        return AttackAdvice::Strike { value };
    }
    let can_act = plan.world.iter_entities().any(|unit| {
        !unit.contains::<Transporting>()
            && unit
                .get::<Faction>()
                .is_some_and(|side| side.0 == plan.player)
            && unit.get::<ActionCompleted>().is_some_and(|done| !done.0)
    });
    if !can_act {
        return AttackAdvice::Done;
    }
    // 島の作戦の目標は、このあと最初に戦う場所といちばんよく合う（それでも 4 割弱）
    let offensives = plan.portfolio.map(|p| p.active_offensives.as_slice());
    let aims = offensives
        .unwrap_or_default()
        .iter()
        .map(|offensive| offensive.target_position)
        .chain(captures.iter().map(|target| target.at.position()));
    AttackAdvice::Advance {
        value: first_step(plan, sites, aims),
    }
}

/// 優先する順に並んだ拠点から、勧める最初の 1 つを選ぶ。なければ None。
fn first_step(
    plan: &Plan,
    sites: &ProductionRange,
    mut aims: impl Iterator<Item = GridPosition>,
) -> Option<Prize> {
    let at = aims.find(|at| plan.is_worth_naming(*at))?;
    Some(Prize {
        at: at.into(),
        terrain: plan.property(at)?.terrain.as_str(),
        reason: Stakes::of(plan, sites, at).gains().into_iter().next(),
    })
}

/// `counts` に当てはまる部隊の、費用 × HP の合計（G）。自軍、敵軍の順。搭載中の部隊は含まない。
fn powers(plan: &Plan, counts: impl Fn(Entity, GridPosition) -> bool) -> (u64, u64) {
    let (mut own, mut enemy) = (0, 0);
    for unit in plan.world.iter_entities() {
        let (Some(at), Some(side), Some(stats), Some(hp)) = (
            unit.get::<GridPosition>(),
            unit.get::<Faction>(),
            unit.get::<UnitStats>(),
            unit.get::<Health>(),
        ) else {
            continue;
        };
        if unit.contains::<Transporting>() || !counts(unit.id(), *at) {
            continue;
        }
        let value = u64::from(stats.cost) * u64::from(hp.current) / u64::from(hp.max.max(1));
        if side.0 == plan.player {
            own += value;
        } else {
            enemy += value;
        }
    }
    (own, enemy)
}

/// この手番に攻める場所。今すぐ攻撃が届く敵がいなければ None。
fn place(plan: &Plan, attacks: &[Attack], sites: &ProductionRange) -> Option<AttackPlan> {
    let map = plan.world.resource::<Map>();
    let distance = |a: GridPosition, b: GridPosition| map.distance(a.x, a.y, b.x, b.y);
    let foes = foes(plan);
    let (center, assault) = foes
        .iter()
        .map(|center| {
            let near: Vec<&Foe> = foes
                .iter()
                .filter(|foe| distance(center.at, foe.at) <= RADIUS)
                .collect();
            let assault = assign(attacks, &near);
            // 同じ顔ぶれを攻撃するなら、その真ん中にいる敵を中心にする
            let spread: u32 = near
                .iter()
                .filter(|foe| assault.left.iter().any(|(unit, _)| *unit == foe.unit))
                .map(|foe| distance(center.at, foe.at))
                .sum();
            (center.at, assault, spread)
        })
        .filter(|(_, assault, _)| assault.dealt > 0)
        .max_by_key(|(at, assault, spread)| (assault.dealt, Reverse((*spread, at.y, at.x))))
        .map(|(at, assault, _)| (at, assault))?;

    let near: Vec<(u32, GridPosition, &Property)> = plan
        .properties
        .iter()
        .map(|((y, x), property)| (GridPosition { x: *x, y: *y }, property))
        .map(|(at, property)| (distance(center, at), at, property))
        .filter(|(far, ..)| *far <= RADIUS)
        .collect();
    let mut prizes: Vec<_> = near
        .iter()
        .filter(|(_, at, _)| plan.can_be_taken(*at))
        .map(|(far, at, _)| {
            let rank = Stakes::of(plan, sites, *at).rank();
            (Reverse(rank), *far, at.y, at.x)
        })
        .collect();
    prizes.sort_unstable();
    let prize = first_step(
        plan,
        sites,
        prizes
            .iter()
            .map(|(.., y, x)| GridPosition { x: *x, y: *y }),
    );
    let attackers: HashSet<Entity> = assault.strikes.iter().map(|(a, _)| a.unit).collect();
    let (own, enemy) = powers(plan, |unit, at| {
        distance(center, at) <= RADIUS || attackers.contains(&unit)
    });
    let targets = assault
        .left
        .iter()
        .filter_map(|(unit, left)| {
            let foe = foes.iter().find(|foe| foe.unit == *unit)?;
            Some(AttackTarget {
                unit: UnitKey(foe.unit),
                unit_type: foe.unit_type,
                at: foe.at.into(),
                defeated: *left == 0,
            })
        })
        .collect();
    let strikes = assault
        .strikes
        .iter()
        .filter_map(|(attack, to)| {
            Some(Strike {
                unit: UnitKey(attack.unit),
                unit_type: UnitTypeKey(plan.world.get::<UnitStats>(attack.unit)?.unit_type),
                to: *to,
                target: UnitKey(attack.target),
            })
        })
        .collect();
    Some(AttackPlan {
        at: center.into(),
        landmark: near
            .iter()
            .min_by_key(|(far, at, _)| (*far, at.y, at.x))
            .map(|(_, at, property)| Landmark {
                at: (*at).into(),
                terrain: property.terrain.as_str(),
            }),
        radius: RADIUS,
        strikes,
        targets,
        dealt: assault.dealt,
        received: assault.received,
        own,
        enemy,
        prize,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::UnitType;
    use crate::systems::combat::AttackProfile;

    fn foe(unit: u32, hp: u32, cost: u32) -> Foe {
        Foe {
            unit: crate::components::entity_from_index(unit),
            unit_type: UnitTypeKey(UnitType::Infantry),
            at: GridPosition { x: 0, y: 0 },
            hp,
            ammo: (9, 0),
            cost,
        }
    }

    /// `from` は、反撃の基礎ダメージ（0 なら反撃なし）と、攻撃するマスの x。
    /// 攻撃する部隊は HP 100、費用 1,000G とする。
    fn attack(unit: u32, target: u32, damage: u32, from: &[(u32, usize)]) -> Attack {
        Attack {
            unit: crate::components::entity_from_index(unit),
            target: crate::components::entity_from_index(target),
            damage,
            from: from
                .iter()
                .map(|(base_damage, x)| {
                    let counter = (*base_damage > 0).then_some(Counter {
                        weapons: [
                            Some((
                                1,
                                AttackProfile {
                                    base_damage: *base_damage,
                                    defense_bonus: 0,
                                    is_counter: true,
                                },
                            )),
                            None,
                        ],
                        health: Health {
                            current: 100,
                            max: 100,
                        },
                        cost: 1000,
                    });
                    (counter, Cell { x: *x, y: 0 })
                })
                .collect(),
        }
    }

    fn pairs(assault: &Assault) -> Vec<(u32, u32, usize)> {
        assault
            .strikes
            .iter()
            .map(|(attack, to)| (attack.unit.index_u32(), attack.target.index_u32(), to.x))
            .collect()
    }

    /// 倒しきった敵へ、余った部隊を重ねない。
    #[test]
    fn units_move_on_once_a_target_is_beaten() {
        let foes = [foe(10, 50, 8000), foe(11, 100, 1000)];
        let attacks = [
            attack(1, 10, 60, &[(0, 1)]),
            attack(1, 11, 60, &[(0, 1)]),
            attack(2, 10, 55, &[(0, 2)]),
            attack(2, 11, 40, &[(0, 2)]),
        ];
        let assault = assign(&attacks, &foes.each_ref());
        assert_eq!(pairs(&assault), [(1, 10, 1), (2, 11, 2)]);
        // 残りの HP（50）を超える分は数えない
        assert_eq!(assault.dealt, 4000 + 400);
        let left: Vec<_> = assault.left.iter().map(|(_, hp)| *hp).collect();
        assert_eq!(left, [0, 60]);
    }

    /// 攻撃できるマスが 1 つしかなければ、何部隊いても 1 部隊しか攻撃できない。
    #[test]
    fn one_cell_holds_one_attacker() {
        let foes = [foe(10, 100, 1000)];
        let narrow = [attack(1, 10, 30, &[(0, 1)]), attack(2, 10, 30, &[(0, 1)])];
        assert_eq!(pairs(&assign(&narrow, &foes.each_ref())), [(1, 10, 1)]);
        let wide = [
            attack(1, 10, 30, &[(0, 1)]),
            attack(2, 10, 30, &[(0, 1), (10, 2)]),
        ];
        assert_eq!(
            pairs(&assign(&wide, &foes.each_ref())),
            [(1, 10, 1), (2, 10, 2)]
        );
    }

    /// 先に削った敵の反撃は、残った HP の分だけ弱まる。
    #[test]
    fn a_weakened_target_strikes_back_less() {
        let foes = [foe(10, 100, 1000)];
        let attacks = [attack(1, 10, 60, &[(50, 1)]), attack(2, 10, 30, &[(50, 2)])];
        let assault = assign(&attacks, &foes.each_ref());
        // 反撃は (50 × 敵の HP + 100) / 100 で、乱数の期待値の 5 を足す。敵の HP は 100 から 40 になる
        assert_eq!(assault.received, 10 * (51 + 5) + 10 * (21 + 5));
    }
}
