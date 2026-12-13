//! 前線の編成で、資金より先に決める「要るもの」。
//!
//! 資金の端数で前衛や砲台の購入が入れ替わらないよう、盤面だけから次を決める。
//! - 前衛の必要数: 進軍路の幅 + 1（最低 3）。ユーザーの目安。
//! - 砲台を買うか: 置き場所が残っているか、据えてから 4 手番で価格を回収できるか、守りが足りているか。
//!
//! 資金は呼び出し側（`allocate_front_force`）が、実行の時期と端数の軽歩兵にだけ使う。

use super::*;
use crate::ai::v4::capital_route::model::CAPITAL_ROUTE_REGION_RADIUS;
use crate::ai::v4::rolling_plan::FlowGraph;

/// 前衛の必要数の下限。広い盤面でも、狭い通路でも 3 両は前に置く（ユーザーの目安）。
const MIN_SCREENS: u32 = 3;

/// 前衛の必要数: 進軍路の幅 + 1。ただし最低 3。
pub(super) fn screen_target(width: u32) -> u32 {
    width.saturating_add(1).max(MIN_SCREENS)
}

/// 主戦場の地点を通る進軍路の幅（地形だけで測る）。
///
/// 主戦場の地点から `CAPITAL_ROUTE_REGION_RADIUS` 以内の、占領部隊が入れるマスだけを使い、
/// 自陣側の縁から敵陣側の縁へ抜ける経路を塞ぐのに要る最少のマス数（最小点カット）を返す。
/// 敵の位置は使わないので、同じ地点なら手番によって値が揺れない。
/// - 自陣側の縁: 範囲の縁のマスのうち、主戦場の地点より自軍首都に近いもの。
/// - 敵陣側の縁: 範囲の縁のマスのうち、主戦場の地点より敵首都（最も近い他の首都）に近いもの。
///
/// 両側に当たる縁のマス（真横）はどちらにも含めない。縁が片側でも欠けたら 1 とする。
pub(super) fn route_width(
    map: &Map,
    master_data: &MasterDataRegistry,
    capture_unit: &UnitStats,
    anchor: GridPosition,
    own_capital: GridPosition,
) -> u32 {
    let distance = |a: GridPosition, b: GridPosition| map.distance(a.x, a.y, b.x, b.y);
    // 敵首都: 主戦場の地点に最も近い、自軍首都以外の首都。
    let Some(enemy_capital) = (0..map.height)
        .flat_map(|y| (0..map.width).map(move |x| GridPosition { x, y }))
        .filter(|cell| {
            *cell != own_capital && map.get_terrain(cell.x, cell.y) == Some(Terrain::Capital)
        })
        .min_by_key(|cell| (distance(*cell, anchor), cell.y, cell.x))
    else {
        return 1;
    };
    let passable = |cell: GridPosition| {
        map.get_terrain(cell.x, cell.y).is_some_and(|terrain| {
            crate::systems::movement::get_valid_movement_cost(
                master_data,
                capture_unit.movement_type,
                terrain,
            )
            .is_some()
        })
    };
    let radius = CAPITAL_ROUTE_REGION_RADIUS;
    let cells = (anchor.y.saturating_sub(radius as usize)..=anchor.y + radius as usize)
        .flat_map(|y| {
            (anchor.x.saturating_sub(radius as usize)..=anchor.x + radius as usize)
                .map(move |x| GridPosition { x, y })
        })
        .filter(|cell| {
            cell.x < map.width
                && cell.y < map.height
                && distance(*cell, anchor) <= radius
                && passable(*cell)
        })
        .collect::<Vec<_>>();
    let index_of = cells
        .iter()
        .enumerate()
        .map(|(index, cell)| (*cell, index))
        .collect::<HashMap<_, _>>();
    let own_side = |cell: GridPosition| distance(cell, own_capital) < distance(anchor, own_capital);
    let enemy_side =
        |cell: GridPosition| distance(cell, enemy_capital) < distance(anchor, enemy_capital);
    // 頂点 v を v_in = 2v, v_out = 2v+1 に分け、v_in→v_out の容量を 1 にする（1 マス 1 体）。
    const INFINITE: u32 = u32::MAX / 4;
    let source = cells.len() * 2;
    let sink = source + 1;
    let mut graph = FlowGraph::new(sink + 1);
    let (mut has_source, mut has_sink) = (false, false);
    for (index, cell) in cells.iter().enumerate() {
        graph.add_edge(index * 2, index * 2 + 1, 1);
        if distance(*cell, anchor) == radius {
            match (own_side(*cell), enemy_side(*cell)) {
                (true, false) => {
                    graph.add_edge(source, index * 2, INFINITE);
                    has_source = true;
                }
                (false, true) => {
                    graph.add_edge(index * 2 + 1, sink, INFINITE);
                    has_sink = true;
                }
                _ => {}
            }
        }
        for (x, y) in map.get_adjacent(cell.x, cell.y) {
            if let Some(next) = index_of.get(&GridPosition { x, y }) {
                graph.add_edge(index * 2 + 1, next * 2, INFINITE);
            }
        }
    }
    if !has_source || !has_sink {
        return 1;
    }
    graph.max_flow(source, sink).clamp(1, INFINITE)
}

/// 据えてから価格を回収するまでに見込む手番（ユーザーの目安。運ぶ手番は数えない）。
const GUN_PAYBACK_TURNS: i64 = 4;

/// この手番に砲台を買うかの判断。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GunDecision {
    /// 砲台と輸送車を買う（資金が足りなければ、その分を貯める）。
    Buy,
    /// この手番は買わない。
    Wait(GunWait),
    /// 置き場所が埋まっていて、足しても攻撃に貢献できない。
    GiveUp,
}

/// 砲台を見送る理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GunWait {
    /// 守り（前に立つ部隊）が足りない。
    ThinScreen,
    /// 最良の置き場所でも、4 手番の射撃で価格を回収できない。
    NoPayback,
}

/// 砲台 1 射の価値（基本ダメージ×敵の価格×敵の残り HP ÷ 10000）。損害のおおよその金額。
/// 運搬側（`artillery_ferry` の `shot_value`）と同じ式。
fn shot_value(chart: &DamageChart, gun: &UnitStats, enemy: &UnitSnapshot) -> i64 {
    i64::from(best_damage(chart, gun.unit_type, enemy.stats.unit_type))
        * i64::from(enemy.stats.cost)
        * i64::from(enemy.hp)
        / 10_000
}

/// 砲台の置き場所の候補と、各マスから撃てる最良の 1 射の価値。
///
/// 盾の有無は条件にしない（盾は据える陣地へ後から派遣する）。次をすべて満たすマス:
/// - 主戦場の地点から `CAPITAL_ROUTE_REGION_RADIUS` 以内で、空いている。
/// - 砲台が入れる地形。
/// - 射程内に、損害を与えられる敵がいる。
/// - 1 手番で撃破されない。そのマスへ届く敵（移動力＋射程以内）の基本ダメージの和が 100 未満。
pub(super) fn gun_sites(
    map: &Map,
    master_data: &MasterDataRegistry,
    anchor: GridPosition,
    gun: &UnitStats,
    enemies: &[UnitSnapshot],
    occupied: &HashSet<GridPosition>,
    chart: &DamageChart,
) -> Vec<(GridPosition, i64)> {
    let radius = CAPITAL_ROUTE_REGION_RADIUS as usize;
    let distance = |a: GridPosition, b: GridPosition| map.distance(a.x, a.y, b.x, b.y);
    (anchor.y.saturating_sub(radius)..=anchor.y + radius)
        .flat_map(|y| {
            (anchor.x.saturating_sub(radius)..=anchor.x + radius)
                .map(move |x| GridPosition { x, y })
        })
        .filter(|cell| {
            cell.x < map.width
                && cell.y < map.height
                && distance(*cell, anchor) <= CAPITAL_ROUTE_REGION_RADIUS
                && !occupied.contains(cell)
                && map.get_terrain(cell.x, cell.y).is_some_and(|terrain| {
                    crate::systems::movement::get_valid_movement_cost(
                        master_data,
                        gun.movement_type,
                        terrain,
                    )
                    .is_some()
                })
        })
        .filter_map(|cell| {
            let best = enemies
                .iter()
                .filter(|enemy| {
                    (gun.min_range..=gun.max_range).contains(&distance(cell, enemy.pos))
                })
                .map(|enemy| shot_value(chart, gun, enemy))
                .max()
                .filter(|value| *value > 0)?;
            let threat = enemies
                .iter()
                .filter(|enemy| {
                    enemy.stats.max_range > 0
                        && distance(cell, enemy.pos)
                            <= enemy.stats.max_movement + enemy.stats.max_range
                })
                .map(|enemy| best_damage(chart, enemy.stats.unit_type, gun.unit_type))
                .sum::<u32>();
            (threat < 100).then_some((cell, best))
        })
        .collect()
}

/// 砲台を買うかの判断（判定順は設計書 5.1・6.5）。資金は入力にしない。
/// 1. 守りが薄ければ見送る（序盤は軽歩兵も守りに数えるのは呼び出し側）。
/// 2. 置き場所の候補が、既存の砲台（盤上＋積載中）の数以下なら諦める。
/// 3. 最良の 1 射の価値 × 4 が、砲台と輸送車の価格に届かなければ見送る。
pub(super) fn gun_decision(
    sites: &[(GridPosition, i64)],
    guns_owned: usize,
    gun_cost: u32,
    carrier_cost: u32,
    screen_ready: bool,
) -> GunDecision {
    if !screen_ready {
        return GunDecision::Wait(GunWait::ThinScreen);
    }
    if sites.len() <= guns_owned {
        return GunDecision::GiveUp;
    }
    let best = sites.iter().map(|(_, value)| *value).max().unwrap_or(0);
    let price = i64::from(gun_cost) + i64::from(carrier_cost);
    if best.saturating_mul(GUN_PAYBACK_TURNS) < price {
        return GunDecision::Wait(GunWait::NoPayback);
    }
    GunDecision::Buy
}

/// 主戦場で前に立つ部隊の数。`units` は部隊ごとの（諸元, 主戦場への到着手番）。
///
/// 直接戦闘の地上部隊のうち、到着手番が `deadline` 以下のものを数える。
/// - 守りの判定（砲台を見送るか）は、軽歩兵などの占領部隊も数える（`include_capturers = true`）。
/// - 前衛の車両の不足は、占領部隊を除いて数える（`include_capturers = false`）。
pub(super) fn screen_count(
    units: &[(UnitStats, Option<u32>)],
    deadline: u32,
    include_capturers: bool,
) -> u32 {
    let count = units
        .iter()
        .filter(|(stats, arrival)| {
            is_direct_ground_combat(stats)
                && (include_capturers || !stats.can_capture)
                && arrival.is_some_and(|turns| turns <= deadline)
        })
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// 買う前衛の車両の兵種: 直接戦闘・占領できない・敵に損害を与えられる・主戦場へ着ける兵種のうち、
/// 最も安いもの。同じ価格なら敵から受ける打撃の平均が小さいもの、次に兵種名の順。
/// `arrival` は兵種ごとの主戦場への到着手番（着けない兵種は含まない）。資金では絞らない。
pub(super) fn screen_unit_type(
    available: &[(UnitType, UnitStats)],
    chart: &DamageChart,
    enemies: &[UnitSnapshot],
    arrival: &HashMap<UnitType, u32>,
) -> Option<(UnitType, UnitStats)> {
    available
        .iter()
        .filter(|(unit_type, stats)| {
            is_direct_ground_combat(stats)
                && !stats.can_capture
                && stats.cost > 0
                && arrival.contains_key(unit_type)
                && mean_damage_to(chart, *unit_type, enemies) > 0
        })
        .min_by_key(|(unit_type, stats)| {
            (
                stats.cost,
                mean_damage_from(chart, *unit_type, enemies),
                unit_type.as_str(),
            )
        })
        .map(|(unit_type, stats)| (*unit_type, stats.clone()))
}
