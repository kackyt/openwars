//! 間接部隊の射撃の割り当て。

use super::{Duel, Foe, Gun, position};
use crate::ai::command::AiCommand;
use bevy_ecs::prelude::Entity;
use std::cmp::Reverse;

/// 1発の割り当て（撃ち手と標的の番号、敵が失う価値）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shot {
    gun: usize,
    foe: usize,
    value: u64,
}

/// この手番のうちに敵を全滅させられるなら、そのための次の1発。
pub(super) fn finish(duel: &Duel, guns: &[Gun], foes: &[Foe]) -> Option<(Entity, AiCommand)> {
    command(guns, foes, finish_all(duel, guns, foes, &ready(guns))?)
}

/// この手番に撃つ1発を選ぶ。撃てる標的が無ければNone。
pub(super) fn decide(duel: &Duel, guns: &[Gun], foes: &[Foe]) -> Option<(Entity, AiCommand)> {
    command(guns, foes, best_shot(duel, guns, foes, &ready(guns))?)
}

fn ready(guns: &[Gun]) -> Vec<usize> {
    (0..guns.len()).filter(|&gun| guns[gun].ready).collect()
}

fn command(guns: &[Gun], foes: &[Foe], shot: Shot) -> Option<(Entity, AiCommand)> {
    let gun = &guns[shot.gun];
    Some((
        gun.entity,
        AiCommand::Attack {
            target_pos: position(gun.cell),
            target_entity: foes[shot.foe].entity?,
        },
    ))
}

/// 敵が失う価値の最も大きい1発。
///
/// 価値が同じなら、ほかに撃てる標的の少ない部隊から撃つ（標的を選べる部隊を後へ残す）。
fn best_shot(duel: &Duel, guns: &[Gun], foes: &[Foe], shooters: &[usize]) -> Option<Shot> {
    shooters
        .iter()
        .filter_map(|&gun| {
            let targets: Vec<Shot> = foes
                .iter()
                .enumerate()
                .filter_map(|(index, foe)| {
                    let damage = hit_by(duel, &guns[gun], foe);
                    (damage > 0).then(|| Shot {
                        gun,
                        foe: index,
                        value: duel.loss(foe, damage),
                    })
                })
                .collect();
            let best = targets
                .iter()
                .copied()
                .max_by_key(|shot| (shot.value, Reverse(shot.foe)))?;
            Some((best, targets.len()))
        })
        .max_by_key(|(shot, choices)| (shot.value, Reverse(*choices), Reverse(shot.gun)))
        .map(|(shot, _)| shot)
}

/// この手番のうちに敵を全滅させられる割り当てがあれば、その最初の1発。
///
/// 敵の部隊が1つも残らなければその場で勝つので、価値の大きい順ではなく、全員を倒しきれる順に撃つ。
/// 撃てる部隊の少ない敵から、標的を選べない部隊を先に当てる。
fn finish_all(duel: &Duel, guns: &[Gun], foes: &[Foe], ready: &[usize]) -> Option<Shot> {
    if foes.is_empty() || ready.len() < foes.len() {
        return None;
    }
    let choices = |gun: usize| {
        foes.iter()
            .filter(|foe| hit_by(duel, &guns[gun], foe) > 0)
            .count()
    };
    let mut order: Vec<(usize, Vec<usize>)> = foes
        .iter()
        .enumerate()
        .map(|(index, foe)| {
            let mut covering: Vec<usize> = ready
                .iter()
                .copied()
                .filter(|&gun| hit_by(duel, &guns[gun], foe) > 0)
                .collect();
            covering.sort_by_key(|&gun| (choices(gun), gun));
            (index, covering)
        })
        .collect();
    order.sort_by_key(|(index, covering)| (covering.len(), *index));
    let mut used = vec![false; guns.len()];
    let mut first = None;
    for (index, covering) in order {
        let mut foe = foes[index].clone();
        for gun in covering {
            if foe.hp == 0 {
                break;
            }
            if used[gun] {
                continue;
            }
            used[gun] = true;
            let damage = hit_by(duel, &guns[gun], &foe);
            first.get_or_insert(Shot {
                gun,
                foe: index,
                value: duel.loss(&foe, damage),
            });
            foe.hp -= damage;
        }
        if foe.hp > 0 {
            return None;
        }
    }
    first
}

/// 今のセルから撃つ1発で減らせるHP。
fn hit_by(duel: &Duel, gun: &Gun, foe: &Foe) -> u32 {
    duel.hit(&gun.stats, gun.hp, gun.ammo, gun.cell, foe)
}
