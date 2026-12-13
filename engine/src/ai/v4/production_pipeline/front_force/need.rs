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
