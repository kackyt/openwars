//! 試験: 自陣の奥に入った敵を、この手番に倒せなくても削る（`OPENWARS_V4_CHIP_INTRUDER=1`、既定オフ）。
//!
//! 確定撃破（[`super::sure_kill`]）は倒しきれる敵しか見ないので、倒しきれない敵は最後の汎用の段に回り、
//! 手の空いた部隊が足りなければ放置される。攻撃力は HP に比例するので、削れば次の敵手番の被害は減る。
//!
//! 人間戦 T4〜T5: 陣地線（森）より奥の (9,6) に入った敵の軽戦車に、人間は T4 に歩兵 1 体、T5 に歩兵 3 体を
//! 当てた。V4 は自分の対局で T4・T5 とも撃たず（周りの部隊は占領と森の敵の確定撃破に使われ、残った歩兵は
//! 下がって待機）、戦車は HP64〜74 のまま残った。
//!
//! - 対象: 陣地線より自陣側（陣地線の上は含まない）にいる敵。
//! - 撃つ部隊: 手の空いた直接攻撃の部隊（陣地線の保持役・入線を待つ部隊は除く）。確定撃破の後の段なので、
//!   倒しきれる敵には先に部隊が割り当たっている。
//! - 選び方: 攻撃の期待値の交換（与える損害の価値 − 受ける反撃の価値、価格×HP/最大HP）が正の組のうち、
//!   最大のもの。反撃は攻撃前の敵 HP で計算される（同時解決）。座標・手番・調整定数は使わない。

use super::{TerritoryScope, occupancy, reachable, units};
use crate::ai::command::AiCommand;
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, PlayerId};
use crate::resources::{DamageChart, Map, master_data::MasterDataRegistry};
use bevy_ecs::prelude::*;

type Action = (Entity, AiCommand);
type Cell = (usize, usize);
/// 攻撃案の比較キー: (交換の価値の差, 敵の (y, x), 部隊の (y, x))。
type ChipKey = (i64, Cell, Cell);

pub(crate) fn enabled() -> bool {
    std::env::var("OPENWARS_V4_CHIP_INTRUDER").as_deref() == Ok("1")
}

fn trace(detail: serde_json::Value) {
    if std::env::var_os("OPENWARS_TRACE_CHIP_INTRUDER").is_some() {
        eprintln!("TRACE_CHIP_INTRUDER {detail}");
    }
}

/// 自陣の奥に入った敵を削る次の 1 手。`holders` は陣地線から動かさない部隊、`entrants` は入線を待つ部隊。
pub(crate) fn decide(
    world: &World,
    player: PlayerId,
    skip: &HashSet<Entity>,
    holders: &HashSet<Entity>,
    entrants: &HashMap<Entity, GridPosition>,
) -> Option<Action> {
    if !enabled() {
        return None;
    }
    let scope = TerritoryScope::build(world, player);
    let map = world.get_resource::<Map>()?;
    // 陣地線の上の敵は、陣地線の奪い合い（保持役・入線役）の扱いに任せる
    let intruder = |pos: GridPosition| scope.contains(map, pos) && !scope.line.contains(&pos);
    best_chip(world, player, skip, holders, entrants, intruder)
}

/// [`decide`] の本体。`intruder` は削る対象の敵のマスか。
fn best_chip(
    world: &World,
    player: PlayerId,
    skip: &HashSet<Entity>,
    holders: &HashSet<Entity>,
    entrants: &HashMap<Entity, GridPosition>,
    intruder: impl Fn(GridPosition) -> bool,
) -> Option<Action> {
    let map = world.get_resource::<Map>()?;
    let registry = world.get_resource::<MasterDataRegistry>()?;
    let chart = world.get_resource::<DamageChart>()?;
    let all = units(world, skip);
    let foes = all
        .iter()
        .filter(|u| u.owner != player && intruder(u.position))
        .collect::<Vec<_>>();
    if foes.is_empty() {
        return None;
    }
    let board = occupancy(all.iter());
    let attackers = all.iter().filter(|u| {
        u.owner == player
            && u.available
            && u.stats.min_range <= 1
            && u.stats.max_range >= 1
            && !holders.contains(&u.entity)
            && !entrants.contains_key(&u.entity)
    });
    // (価値の差, 敵の座標, 部隊の座標) が最大の攻撃（同点は座標順で決める）
    let mut best: Option<(ChipKey, Action)> = None;
    for a in attackers {
        // 届く範囲に対象の敵がいない部隊は、到達マスを求めない
        if !foes.iter().any(|f| {
            map.distance(a.position.x, a.position.y, f.position.x, f.position.y)
                <= a.stats.max_movement + 1
        }) {
            continue;
        }
        let reach = reachable(map, registry, &board, a);
        for f in &foes {
            for (x, y) in map.get_adjacent(f.position.x, f.position.y) {
                let own = (x, y) == (a.position.x, a.position.y);
                if !own && (board.contains_key(&(x, y)) || !reach.contains(&(x, y))) {
                    continue;
                }
                let tile = GridPosition { x, y };
                let Some(exchange) = crate::ai::pruning::evaluate_attack_exchange(
                    world, a.entity, f.entity, tile, chart,
                ) else {
                    continue;
                };
                if exchange.expected_damage == 0 {
                    continue;
                }
                let net = i64::from(exchange.damage_value_dealt)
                    - i64::from(exchange.counter_value_received);
                if net <= 0 {
                    continue;
                }
                let key: ChipKey = (
                    net,
                    (f.position.y, f.position.x),
                    (a.position.y, a.position.x),
                );
                if best.as_ref().is_none_or(|(k, _)| key > *k) {
                    let attack = AiCommand::Attack {
                        target_pos: tile,
                        target_entity: f.entity,
                    };
                    best = Some((key, (a.entity, attack)));
                }
            }
        }
    }
    let ((net, (fy, fx), (ay, ax)), action) = best?;
    trace(serde_json::json!({"attacker": [ax, ay], "target": [fx, fy], "net": net}));
    Some(action)
}

#[cfg(test)]
mod tests {
    use super::super::sure_kill::tests::{fixture, unit};
    use super::*;
    use crate::resources::UnitType;

    fn chip(world: &World, intruder: impl Fn(GridPosition) -> bool) -> Option<Action> {
        best_chip(
            world,
            PlayerId(1),
            &HashSet::default(),
            &HashSet::default(),
            &HashMap::default(),
            intruder,
        )
    }

    /// 自陣の奥の敵の戦車は、倒しきれなくても、交換が得なら手の空いた歩兵で削る。
    /// 対象外（陣地線の外）の敵には撃たない。
    #[test]
    fn chips_intruder_that_cannot_be_killed() {
        let mut world = fixture();
        let infantry = unit(&mut world, 1, UnitType::Infantry, (2, 3), 100);
        let tank = unit(&mut world, 2, UnitType::Tank, (4, 3), 70);

        let action = chip(&world, |pos| pos == GridPosition { x: 4, y: 3 }).expect("削る");
        assert_eq!(action.0, infantry);
        match action.1 {
            AiCommand::Attack { target_entity, .. } => assert_eq!(target_entity, tank),
            other => panic!("攻撃ではない: {other:?}"),
        }
        assert!(
            chip(&world, |_| false).is_none(),
            "対象の敵がいなければ撃たない"
        );
    }

    /// 保持役・入線を待つ部隊は使わない。
    #[test]
    fn holders_and_entrants_are_not_used() {
        let mut world = fixture();
        let infantry = unit(&mut world, 1, UnitType::Infantry, (2, 3), 100);
        unit(&mut world, 2, UnitType::Tank, (4, 3), 70);
        let intruder = |pos: GridPosition| pos == GridPosition { x: 4, y: 3 };
        let holders = HashSet::from_iter([infantry]);
        assert!(
            best_chip(
                &world,
                PlayerId(1),
                &HashSet::default(),
                &holders,
                &HashMap::default(),
                intruder
            )
            .is_none()
        );
        let entrants = HashMap::from_iter([(infantry, GridPosition { x: 1, y: 1 })]);
        assert!(
            best_chip(
                &world,
                PlayerId(1),
                &HashSet::default(),
                &HashSet::default(),
                &entrants,
                intruder
            )
            .is_none()
        );
    }
}
