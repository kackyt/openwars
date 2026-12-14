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

/// 各地形の移動コスト配列を作成する（通行不可は None）。
fn build_tile_costs(
    map: &Map,
    master_data: &MasterDataRegistry,
    movement_type: MovementType,
) -> Vec<Option<u32>> {
    let mut costs = Vec::with_capacity(map.width * map.height);
    for y in 0..map.height {
        for x in 0..map.width {
            let cost = map.get_terrain(x, y).and_then(|terrain| {
                crate::systems::movement::get_valid_movement_cost(
                    master_data,
                    movement_type,
                    terrain,
                )
            });
            costs.push(cost);
        }
    }
    costs
}

/// 各マスへ着くまでの手番（出発点は 0、未到達は `u32::MAX`）。手番ごとに移動力の範囲を広げる。
/// 占有・ZOC・燃料は数えない（地形だけの見積もり）。
pub(super) fn turn_grid(
    map: &Map,
    master_data: &MasterDataRegistry,
    sources: &[GridPosition],
    movement_type: MovementType,
    max_movement: u32,
) -> Vec<u32> {
    let len = map.width * map.height;
    let mut field = vec![u32::MAX; len];
    for cell in sources {
        if cell.x < map.width && cell.y < map.height {
            field[cell.y * map.width + cell.x] = 0;
        }
    }
    if max_movement == 0 || sources.is_empty() {
        return field;
    }
    let tile_costs = build_tile_costs(map, master_data, movement_type);
    let mut active_boundary: Vec<usize> = field
        .iter()
        .enumerate()
        .filter_map(|(idx, &t)| (t != u32::MAX).then_some(idx))
        .collect();
    let mut spent = vec![u32::MAX; len];
    let mut queue = std::collections::BinaryHeap::new();
    let mut reached = Vec::new();
    let mut turn = 0_u32;

    while !active_boundary.is_empty() {
        turn += 1;
        spent.fill(u32::MAX);
        queue.clear();
        for (idx, &t) in field.iter().enumerate() {
            if t != u32::MAX {
                spent[idx] = 0;
            }
        }
        for &idx in &active_boundary {
            queue.push(std::cmp::Reverse((0_u32, idx)));
        }
        reached.clear();
        while let Some(std::cmp::Reverse((used, idx))) = queue.pop() {
            if spent[idx] < used {
                continue;
            }
            let x = idx % map.width;
            let y = idx / map.width;
            for (nx, ny) in map.get_adjacent(x, y) {
                let nidx = ny * map.width + nx;
                let Some(step) = tile_costs[nidx] else {
                    continue;
                };
                let total = used + step;
                if total > max_movement || spent[nidx] <= total {
                    continue;
                }
                spent[nidx] = total;
                if field[nidx] == u32::MAX {
                    reached.push(nidx);
                }
                queue.push(std::cmp::Reverse((total, nidx)));
            }
        }
        if reached.is_empty() {
            break;
        }
        for &nidx in &reached {
            if field[nidx] == u32::MAX {
                field[nidx] = turn;
                active_boundary.push(nidx);
            }
        }
        // 全隣接マスが到達済みのセルは次ターン以降の展開に寄与しないため境界から外す。
        active_boundary.retain(|&idx| {
            let x = idx % map.width;
            let y = idx / map.width;
            map.get_adjacent(x, y)
                .into_iter()
                .any(|(nx, ny)| field[ny * map.width + nx] == u32::MAX)
        });
    }
    field
}

/// 各マスから目標マス `target` へ着くまでの手番（`target` 自体は 0、未到達は `u32::MAX`）。
///
/// 順方向 `turn_grid(&[src])[target]` と数学的に完全同値。
/// 順方向の辺 `prev -> cur` は進入先 `cur` の地形コストを消費するため、逆方向 `cur -> prev` でも `cur` の地形コストを消費する。
pub(super) fn turn_grid_to(
    map: &Map,
    master_data: &MasterDataRegistry,
    target: GridPosition,
    movement_type: MovementType,
    max_movement: u32,
) -> Vec<u32> {
    let len = map.width * map.height;
    let mut field = vec![u32::MAX; len];
    if target.x >= map.width || target.y >= map.height {
        return field;
    }
    let target_idx = target.y * map.width + target.x;
    field[target_idx] = 0;
    if max_movement == 0 {
        return field;
    }
    let tile_costs = build_tile_costs(map, master_data, movement_type);
    let mut active_boundary = vec![target_idx];
    let mut spent = vec![u32::MAX; len];
    let mut queue = std::collections::BinaryHeap::new();
    let mut reached = Vec::new();
    let mut turn = 0_u32;

    while !active_boundary.is_empty() {
        turn += 1;
        spent.fill(u32::MAX);
        queue.clear();
        for (idx, &t) in field.iter().enumerate() {
            if t != u32::MAX {
                spent[idx] = 0;
            }
        }
        for &idx in &active_boundary {
            queue.push(std::cmp::Reverse((0_u32, idx)));
        }
        reached.clear();
        while let Some(std::cmp::Reverse((used, idx))) = queue.pop() {
            if spent[idx] < used {
                continue;
            }
            // 順方向で prev -> idx へ入るコストが tile_costs[idx] なので、逆方向も tile_costs[idx] を使う。
            let Some(step) = tile_costs[idx] else {
                continue;
            };
            let total = used + step;
            if total > max_movement {
                continue;
            }
            let x = idx % map.width;
            let y = idx / map.width;
            for (px, py) in map.get_adjacent(x, y) {
                let pidx = py * map.width + px;
                if spent[pidx] <= total {
                    continue;
                }
                spent[pidx] = total;
                if field[pidx] == u32::MAX {
                    reached.push(pidx);
                }
                queue.push(std::cmp::Reverse((total, pidx)));
            }
        }
        if reached.is_empty() {
            break;
        }
        for &pidx in &reached {
            if field[pidx] == u32::MAX {
                field[pidx] = turn;
                active_boundary.push(pidx);
            }
        }
        active_boundary.retain(|&idx| {
            let x = idx % map.width;
            let y = idx / map.width;
            map.get_adjacent(x, y)
                .into_iter()
                .any(|(px, py)| field[py * map.width + px] == u32::MAX)
        });
    }
    field
}

/// 各マスへ着くまでの手番（出発点は 0）。手番ごとに移動力の範囲を広げる。
/// 占有・ZOC・燃料は数えない（地形だけの見積もり）。
#[cfg(test)]
pub(super) fn turn_field(
    map: &Map,
    master_data: &MasterDataRegistry,
    sources: &[GridPosition],
    movement_type: MovementType,
    max_movement: u32,
) -> HashMap<GridPosition, u32> {
    let grid = turn_grid(map, master_data, sources, movement_type, max_movement);
    let mut field = HashMap::default();
    for y in 0..map.height {
        for x in 0..map.width {
            let t = grid[y * map.width + x];
            if t != u32::MAX {
                field.insert(GridPosition { x, y }, t);
            }
        }
    }
    field
}

/// 着くころの砲台の見積もりに使う盤面の部品。
pub(super) struct ForecastInput<'a> {
    pub(super) map: &'a Map,
    pub(super) master_data: &'a MasterDataRegistry,
    /// 自軍の占領部隊（接触地点を測る足）。
    pub(super) capture_unit: &'a UnitStats,
    /// 自軍の生産施設（輸送車と前に立つ部隊の出発点）。
    pub(super) facilities: &'a [GridPosition],
    /// 主戦場の地点（どの進軍路で接するかを決める）。
    pub(super) anchor: GridPosition,
    pub(super) own_capital: GridPosition,
    pub(super) gun: &'a UnitStats,
    pub(super) carrier: &'a UnitStats,
    pub(super) enemies: &'a [UnitSnapshot],
    pub(super) own_units: &'a [UnitSnapshot],
    /// この手番に買う部隊（諸元, 生産する施設）。次の手番から施設を出て動く。
    pub(super) planned: &'a [(UnitStats, GridPosition)],
    /// 砲台購入後の残額・翌手番以降の余剰収入で補充見込みの前衛（諸元, 生産施設, 生産遅延手番）。
    pub(super) future_screens: &'a [(UnitStats, GridPosition, u32)],
    pub(super) chart: &'a DamageChart,
    pub(super) guns_owned: usize,
}

/// 「砲台が着いて据わったとき」の見積もり。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GunForecast {
    /// 主戦場の進軍路で、自軍が敵より先に（同時を含む）着ける最も前のマス。
    pub(super) contact: GridPosition,
    /// 接触地点を射程に収め、自軍が先に着ける側の、砲台を置けるマスの数。
    pub(super) sites: usize,
    /// その置き場所のマス。この手番に買う砲台を、どの施設で作れば最も早く据えられるかの比較に使う。
    pub(super) site_cells: Vec<GridPosition>,
    /// 据わる手番: 輸送車が置き場所へ着く手番（移動＋積む 1 手番）と、前衛が必要数だけ
    /// 接触地点に揃う手番の遅い方。前衛が揃わなければ輸送車の手番。
    pub(super) settle_turns: u32,
    /// 据えてから 4 手番に撃てる、接触地点へ来た敵への 1 射の価値の合計。
    pub(super) payback: i64,
    /// 砲台と輸送車の価格の合計。
    pub(super) price: i64,
    /// 据わる手番までに接触地点へ着いている自軍の直接戦闘の地上部隊（軽歩兵を含む）の数。
    pub(super) screens: u32,
    /// 前衛の必要数（接触地点での進軍路の幅 + 1、最低 3）。
    pub(super) screen_target: u32,
    pub(super) decision: GunDecision,
}

/// 砲台を、据わったときの盤面で評価する。
///
/// 1. 接触地点: 自軍首都〜主戦場〜敵首都の最短の進軍路（手番で測る）上で、自軍が敵より先に
///    着ける最も前のマス。敵は今いる部隊の速さで、自軍は生産施設から占領部隊の速さで測る。
/// 2. 置き場所: 接触地点を射程に収め、自軍が敵より先に着け、輸送車で隣まで運べる、砲台の入れるマス。
/// 3. 回収: 敵は自軍首都へ向かい、前の守りで接触地点に止まるとみなす。据えた次の手番から
///    4 手番、毎手番、接触地点に着いた敵のうち最も価値の高い 1 体を撃つ。その合計を価格と比べる。
/// 4. 守り: 前衛（盤上の味方とこの手番に買う部隊）が必要数だけ接触地点に揃うまで、砲台は待つ。
///    据わる手番をその分遅らせて回収を測る。前衛がいつまでも揃わないときだけ見送る。
///
/// 敵首都・自軍の進路が無ければ None。
pub(super) fn forecast_gun(input: &ForecastInput<'_>) -> Option<GunForecast> {
    let ForecastInput {
        map,
        master_data,
        capture_unit,
        facilities,
        anchor,
        own_capital,
        gun,
        carrier,
        enemies,
        own_units,
        planned,
        future_screens,
        chart,
        guns_owned,
    } = *input;
    let enemy_capital = nearest_other_capital(map, own_capital, anchor)?;
    let walk = |sources: &[GridPosition]| {
        turn_grid(
            map,
            master_data,
            sources,
            capture_unit.movement_type,
            capture_unit.max_movement,
        )
    };
    let own = walk(facilities);
    let from_capital = walk(&[own_capital]);
    let from_anchor = walk(&[anchor]);
    let from_enemy_capital = walk(&[enemy_capital]);
    let cell_idx = |cell: GridPosition| cell.y * map.width + cell.x;
    let through = |field: &[u32], cell: GridPosition| {
        let turns = field[cell_idx(cell)];
        (turns != u32::MAX).then_some(turns)
    };
    // 主戦場を通る最短の進軍路（手番で測る）。自軍首都→主戦場、主戦場→敵首都の両区間。
    let leg_own = through(&from_capital, anchor)?;
    let leg_enemy = through(&from_anchor, enemy_capital)?;
    let on_route = |cell: GridPosition| {
        let first = through(&from_capital, cell)
            .zip(through(&from_anchor, cell))
            .is_some_and(|(a, b)| a + b == leg_own);
        let second = through(&from_anchor, cell)
            .zip(through(&from_enemy_capital, cell))
            .is_some_and(|(a, b)| a + b == leg_enemy);
        first || second
    };
    // 敵の部隊の移動種別ごとにまとめて最小到着手番を求め、各マスでの最短敵到着を合成する。
    let mut enemy_groups: HashMap<(MovementType, u32), Vec<GridPosition>> = HashMap::default();
    for enemy in enemies {
        enemy_groups
            .entry((enemy.stats.movement_type, enemy.stats.max_movement))
            .or_default()
            .push(enemy.pos);
    }
    let mut enemy_min_arrival = vec![u32::MAX; map.width * map.height];
    for ((movement_type, max_movement), positions) in &enemy_groups {
        let grid = turn_grid(map, master_data, positions, *movement_type, *max_movement);
        for (acc, &val) in enemy_min_arrival.iter_mut().zip(&grid) {
            *acc = (*acc).min(val);
        }
    }
    let enemy_arrival = |cell: GridPosition| enemy_min_arrival[cell_idx(cell)];
    let cells = (0..map.height)
        .flat_map(|y| (0..map.width).map(move |x| GridPosition { x, y }))
        .collect::<Vec<_>>();
    let contact = cells
        .iter()
        .copied()
        .filter(|cell| on_route(*cell))
        .filter_map(|cell| {
            let ours = through(&own, cell)?;
            (ours <= enemy_arrival(cell)).then_some((ours, cell))
        })
        .max_by_key(|(ours, cell)| {
            (
                *ours,
                std::cmp::Reverse(enemy_arrival(*cell)),
                std::cmp::Reverse((cell.y, cell.x)),
            )
        })
        .map(|(_, cell)| cell)?;
    // 置き場所と、輸送車で据わるまでの手番。
    let truck = turn_grid(
        map,
        master_data,
        facilities,
        carrier.movement_type,
        carrier.max_movement,
    );
    let gun_enters = |cell: GridPosition| {
        map.get_terrain(cell.x, cell.y).is_some_and(|terrain| {
            crate::systems::movement::get_valid_movement_cost(
                master_data,
                gun.movement_type,
                terrain,
            )
            .is_some()
        })
    };
    let distance = |a: GridPosition, b: GridPosition| map.distance(a.x, a.y, b.x, b.y);
    let settle = |cell: GridPosition| {
        map.get_adjacent(cell.x, cell.y)
            .into_iter()
            .filter_map(|(x, y)| through(&truck, GridPosition { x, y }))
            .min()
            .map(|turns| turns + 1)
    };
    let sites = cells
        .iter()
        .copied()
        .filter(|cell| {
            gun_enters(*cell)
                && (gun.min_range..=gun.max_range).contains(&distance(*cell, contact))
                && through(&own, *cell).is_some_and(|ours| ours <= enemy_arrival(*cell))
        })
        .filter_map(|cell| settle(cell).map(|turns| (cell, turns)))
        .collect::<Vec<_>>();
    // 輸送車で置き場所へ着ける最も早い手番（前衛を待たない場合）。
    let truck_turns = sites
        .iter()
        .map(|(_, turns)| *turns)
        .min()
        .unwrap_or(u32::MAX);
    // contact への到着手番は、接触地点からの逆方向距離を移動種別ごとにキャッシュして O(1) 参照する。
    let mut to_contact_cache: HashMap<(MovementType, u32), Vec<u32>> = HashMap::default();
    let mut arrival_to_contact =
        |movement_type: MovementType, max_movement: u32, from: GridPosition| -> Option<u32> {
            if from.x >= map.width || from.y >= map.height {
                return None;
            }
            let grid = to_contact_cache
                .entry((movement_type, max_movement))
                .or_insert_with(|| {
                    turn_grid_to(map, master_data, contact, movement_type, max_movement)
                });
            let turns = grid[cell_idx(from)];
            (turns != u32::MAX).then_some(turns)
        };
    // 回収計算用に、各敵が contact へ着く手番と 1 射の価値を集める。
    let arrivals = enemies
        .iter()
        .filter_map(|enemy| {
            let value = shot_value(chart, gun, enemy);
            (value > 0).then(|| {
                arrival_to_contact(
                    enemy.stats.movement_type,
                    enemy.stats.max_movement,
                    enemy.pos,
                )
                .map(|turns| (turns, value))
            })?
        })
        .collect::<Vec<_>>();
    // 前衛: 盤上の味方と、この手番に買う部隊（生産する施設から）が接触地点へ着く手番。
    // 直接戦闘の地上部隊（軽歩兵を含む）を数える。
    let mut screen_arrivals = Vec::new();
    for unit in own_units {
        if is_direct_ground_combat(&unit.stats)
            && let Some(turns) =
                arrival_to_contact(unit.stats.movement_type, unit.stats.max_movement, unit.pos)
        {
            screen_arrivals.push(turns);
        }
    }
    for (stats, facility) in planned {
        if is_direct_ground_combat(stats)
            && let Some(turns) =
                arrival_to_contact(stats.movement_type, stats.max_movement, *facility)
        {
            screen_arrivals.push(turns);
        }
    }
    for (stats, facility, delay) in future_screens {
        if is_direct_ground_combat(stats)
            && let Some(turns) =
                arrival_to_contact(stats.movement_type, stats.max_movement, *facility)
        {
            screen_arrivals.push(turns.saturating_add(*delay));
        }
    }
    screen_arrivals.sort_unstable();
    let screen_target = screen_target(route_width(
        map,
        master_data,
        capture_unit,
        contact,
        own_capital,
    ));
    // 前衛が必要数だけ揃う手番。揃わなければ None。
    let screens_ready = usize::try_from(screen_target)
        .ok()
        .and_then(|target| target.checked_sub(1))
        .and_then(|index| screen_arrivals.get(index).copied());
    // 据わる手番: 輸送車が着く手番と、前衛が揃う手番の遅い方（前衛が揃うまで砲台は待つ）。
    let settle_turns = screens_ready.map_or(truck_turns, |ready| truck_turns.max(ready));
    // 回収: 据えた次の手番から 4 手番、接触地点に着いた敵のうち最も価値の高い 1 体を撃つ。
    let payback = if sites.is_empty() {
        0
    } else {
        (1..=GUN_PAYBACK_TURNS as u32)
            .map(|offset| {
                let turn = settle_turns.saturating_add(offset);
                arrivals
                    .iter()
                    .filter(|(arrive, _)| *arrive <= turn)
                    .map(|(_, value)| *value)
                    .max()
                    .unwrap_or(0)
            })
            .sum::<i64>()
    };
    let price = i64::from(gun.cost) + i64::from(carrier.cost);
    // 据わる手番までに接触地点へ着いている前衛の数（診断用）。
    let screens = u32::try_from(
        screen_arrivals
            .iter()
            .filter(|turns| **turns <= settle_turns)
            .count(),
    )
    .unwrap_or(u32::MAX);
    // 前衛がいつまでも揃わなければ、据われないので見送る。
    let decision = if screens_ready.is_none() {
        GunDecision::Wait(GunWait::ThinScreen)
    } else if sites.len() <= guns_owned {
        GunDecision::GiveUp
    } else if payback < price {
        GunDecision::Wait(GunWait::NoPayback)
    } else {
        GunDecision::Buy
    };
    Some(GunForecast {
        contact,
        sites: sites.len(),
        site_cells: sites.iter().map(|(cell, _)| *cell).collect(),
        settle_turns,
        payback,
        price,
        screens,
        screen_target,
        decision,
    })
}

/// 主戦場の地点に最も近い、自軍首都以外の首都。
fn nearest_other_capital(
    map: &Map,
    own_capital: GridPosition,
    anchor: GridPosition,
) -> Option<GridPosition> {
    (0..map.height)
        .flat_map(|y| (0..map.width).map(move |x| GridPosition { x, y }))
        .filter(|cell| {
            *cell != own_capital && map.get_terrain(cell.x, cell.y) == Some(Terrain::Capital)
        })
        .min_by_key(|cell| {
            (
                map.distance(cell.x, cell.y, anchor.x, anchor.y),
                cell.y,
                cell.x,
            )
        })
}

/// 敵より先に確保できる未カバー中立拠点への占領要求 1 件。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct UrgentCaptureRequest {
    pub(super) target: GridPosition,
    pub(super) facility: GridPosition,
    pub(super) our_turns: u32,
    pub(super) enemy_turns: u32,
}

/// 緊急中立占領の需要見積もり結果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct UrgentCapturePlan {
    /// 盤面の中立拠点総数。
    pub(super) total_neutrals: usize,
    /// 自軍が敵より先に（同時含む）到達できる中立拠点数。
    pub(super) winnable_neutrals: usize,
    /// 既存の盤上占領役でカバー済みの中立拠点数。
    pub(super) covered_by_existing: usize,
    /// 新規生産を要求する占領役（近い目標順、空き施設 1 つを前線用に残した上限内）。
    pub(super) requests: Vec<UrgentCaptureRequest>,
}

/// 盤面上の中立拠点に対し、敵より先に確保でき、かつ既存占領役で未カバーの占領需要を見積もる。
#[allow(clippy::too_many_arguments)]
pub(super) fn plan_urgent_captures(
    map: &Map,
    master_data: &MasterDataRegistry,
    capture_unit: &UnitStats,
    free_facilities: &[(GridPosition, Terrain)],
    neutrals: &[GridPosition],
    own_units: &[UnitSnapshot],
    enemy_units: &[UnitSnapshot],
    own_capital: Option<GridPosition>,
    kept_for_front: usize,
) -> UrgentCapturePlan {
    let total_neutrals = neutrals.len();
    if neutrals.is_empty() {
        return UrgentCapturePlan::default();
    }

    let len = map.width * map.height;
    let cell_idx = |cell: GridPosition| cell.y * map.width + cell.x;

    // 1. 敵の占領到着手番マップ（盤上の敵占領役 ＋ 敵首都からの翌手番生産）。
    let mut enemy_min_arrival = vec![u32::MAX; len];
    let mut enemy_groups: HashMap<(MovementType, u32), Vec<GridPosition>> = HashMap::default();
    for enemy in enemy_units {
        if enemy.stats.can_capture {
            enemy_groups
                .entry((enemy.stats.movement_type, enemy.stats.max_movement))
                .or_default()
                .push(enemy.pos);
        }
    }
    for ((mt, mov), positions) in &enemy_groups {
        let grid = turn_grid(map, master_data, positions, *mt, *mov);
        for (acc, &val) in enemy_min_arrival.iter_mut().zip(&grid) {
            *acc = (*acc).min(val);
        }
    }
    let enemy_capitals: Vec<GridPosition> = (0..map.height)
        .flat_map(|y| (0..map.width).map(move |x| GridPosition { x, y }))
        .filter(|cell| {
            Some(*cell) != own_capital && map.get_terrain(cell.x, cell.y) == Some(Terrain::Capital)
        })
        .collect();
    if !enemy_capitals.is_empty() {
        let from_capitals = turn_grid(
            map,
            master_data,
            &enemy_capitals,
            capture_unit.movement_type,
            capture_unit.max_movement,
        );
        for (acc, &val) in enemy_min_arrival.iter_mut().zip(&from_capitals) {
            *acc = (*acc).min(val.saturating_add(1));
        }
    }

    // 2. 生産可能な空き施設からの新造到着手番（翌手番移動のため +1）。
    let producible_facilities: Vec<GridPosition> = free_facilities
        .iter()
        .filter(|(_, terrain)| {
            master_data.can_produce_unit(terrain.as_str(), capture_unit.unit_type)
        })
        .map(|(pos, _)| *pos)
        .collect();
    let new_unit_grid = if producible_facilities.is_empty() {
        vec![u32::MAX; len]
    } else {
        turn_grid(
            map,
            master_data,
            &producible_facilities,
            capture_unit.movement_type,
            capture_unit.max_movement,
        )
    };

    // 3. 既存の盤上占領役と、目標ごとの逆方向到着手番キャッシュ。
    let own_capturers: Vec<&UnitSnapshot> = own_units
        .iter()
        .filter(|unit| unit.stats.can_capture)
        .collect();
    let mut to_neutral_cache: HashMap<(GridPosition, MovementType, u32), Vec<u32>> =
        HashMap::default();
    let mut arrival_to_neutral =
        |target: GridPosition, mt: MovementType, mov: u32, from: GridPosition| -> u32 {
            if from.x >= map.width || from.y >= map.height {
                return u32::MAX;
            }
            let grid = to_neutral_cache
                .entry((target, mt, mov))
                .or_insert_with(|| turn_grid_to(map, master_data, target, mt, mov));
            grid[cell_idx(from)]
        };

    // 4. 自軍が敵より先に（同時含む）着ける中立拠点を抽出し、近い順に並べる。
    let mut winnable: Vec<(u32, u32, GridPosition)> = Vec::new();
    for &neutral in neutrals {
        if neutral.x >= map.width || neutral.y >= map.height {
            continue;
        }
        let nidx = cell_idx(neutral);
        let enemy_turns = enemy_min_arrival[nidx];
        let mut best_our = new_unit_grid[nidx].saturating_add(1);
        for capturer in &own_capturers {
            let t = arrival_to_neutral(
                neutral,
                capturer.stats.movement_type,
                capturer.stats.max_movement,
                capturer.pos,
            );
            best_our = best_our.min(t);
        }
        if best_our != u32::MAX && best_our <= enemy_turns {
            winnable.push((best_our, enemy_turns, neutral));
        }
    }
    winnable.sort_by_key(|(our, _, pos)| (*our, pos.y, pos.x));
    let winnable_neutrals = winnable.len();

    // 5. 既存の盤上占領役でカバー済みの中立拠点を差し引く。
    let mut used_capturers = vec![false; own_capturers.len()];
    let mut covered_by_existing = 0_usize;
    let mut uncovered: Vec<(u32, GridPosition)> = Vec::new();
    for &(_, enemy_turns, neutral) in &winnable {
        let best_existing = own_capturers
            .iter()
            .enumerate()
            .filter(|(idx, _)| !used_capturers[*idx])
            .filter_map(|(idx, capturer)| {
                let t = arrival_to_neutral(
                    neutral,
                    capturer.stats.movement_type,
                    capturer.stats.max_movement,
                    capturer.pos,
                );
                (t != u32::MAX && t <= enemy_turns)
                    .then_some(((t, capturer.pos.y, capturer.pos.x), idx))
            })
            .min_by_key(|(key, _)| *key);
        if let Some((_, idx)) = best_existing {
            used_capturers[idx] = true;
            covered_by_existing += 1;
        } else {
            uncovered.push((enemy_turns, neutral));
        }
    }

    // 6. 未カバーの中立拠点に対して、前線用の空き施設を残した範囲で最寄り空き施設を割り当てる。
    let max_requests = if own_units.is_empty() && !producible_facilities.is_empty() {
        producible_facilities
            .len()
            .saturating_sub(kept_for_front)
            .max(1)
    } else {
        producible_facilities.len().saturating_sub(kept_for_front)
    };
    let mut used_facilities = vec![false; producible_facilities.len()];
    let mut requests = Vec::new();
    for (enemy_turns, neutral) in uncovered {
        if requests.len() >= max_requests {
            break;
        }
        let best_facility = producible_facilities
            .iter()
            .enumerate()
            .filter(|(idx, _)| !used_facilities[*idx])
            .filter_map(|(idx, &fac)| {
                let t = arrival_to_neutral(
                    neutral,
                    capture_unit.movement_type,
                    capture_unit.max_movement,
                    fac,
                )
                .saturating_add(1);
                let dist = map.distance(fac.x, fac.y, neutral.x, neutral.y);
                (t != u32::MAX && t <= enemy_turns).then_some(((t, dist, fac.y, fac.x), idx, fac))
            })
            .min_by_key(|(key, _, _)| *key);
        if let Some(((our_turns, _, _, _), idx, facility)) = best_facility {
            used_facilities[idx] = true;
            requests.push(UrgentCaptureRequest {
                target: neutral,
                facility,
                our_turns,
                enemy_turns,
            });
        }
    }

    UrgentCapturePlan {
        total_neutrals,
        winnable_neutrals,
        covered_by_existing,
        requests,
    }
}

/// 防衛副方面での砲台見積もり（据え置き防衛砲・移動防衛砲の両対応）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DefenseGunForecast {
    /// 防衛方面の要衝。
    pub(super) anchor: GridPosition,
    /// 防衛方面の接触地点。
    pub(super) contact: GridPosition,
    /// 生産施設そのものから接触地点を射程内に収められる据え置き防衛砲か（true なら輸送車不要）。
    pub(super) stationary: bool,
    /// 最良の生産施設候補（据え置きなら射程内の空き施設、移動砲なら最寄り施設）。
    pub(super) best_facility: Option<GridPosition>,
    /// 有効な置き場所の数。
    pub(super) sites: usize,
    /// 据わる手番（据え置き防衛砲なら生産翌手番の 1）。
    pub(super) settle_turns: u32,
    /// 据えてから 4 手番の回収見込み（既存防衛砲の数だけ上位の敵を除いた N+1 番目の敵の価値合計）。
    pub(super) payback: i64,
    /// 必要価格（据え置きなら砲台単価のみ、移動砲なら砲台＋輸送車）。
    pub(super) price: i64,
    pub(super) decision: GunDecision,
}

/// 防衛副方面での砲台を、据え置き防衛砲（輸送車不要）優先で見積もる。
#[allow(clippy::too_many_arguments)]
pub(super) fn forecast_defense_gun(
    map: &Map,
    master_data: &MasterDataRegistry,
    capture_unit: &UnitStats,
    free_facilities: &[(GridPosition, Terrain)],
    all_facilities: &[GridPosition],
    anchor: GridPosition,
    own_capital: GridPosition,
    gun: &UnitStats,
    carrier: Option<&UnitStats>,
    defend_enemies: &[UnitSnapshot],
    chart: &DamageChart,
    defend_guns_owned: usize,
) -> Option<DefenseGunForecast> {
    if defend_enemies.is_empty() {
        return None;
    }
    let enemy_capital = nearest_other_capital(map, own_capital, anchor)?;
    let walk = |sources: &[GridPosition]| {
        turn_grid(
            map,
            master_data,
            sources,
            capture_unit.movement_type,
            capture_unit.max_movement,
        )
    };
    let own = walk(all_facilities);
    let from_capital = walk(&[own_capital]);
    let from_anchor = walk(&[anchor]);
    let from_enemy_capital = walk(&[enemy_capital]);
    let cell_idx = |cell: GridPosition| cell.y * map.width + cell.x;
    let through = |field: &[u32], cell: GridPosition| {
        let turns = field[cell_idx(cell)];
        (turns != u32::MAX).then_some(turns)
    };
    let leg_own = through(&from_capital, anchor)?;
    let leg_enemy = through(&from_anchor, enemy_capital)?;
    let on_route = |cell: GridPosition| {
        let first = through(&from_capital, cell)
            .zip(through(&from_anchor, cell))
            .is_some_and(|(a, b)| a + b == leg_own);
        let second = through(&from_anchor, cell)
            .zip(through(&from_enemy_capital, cell))
            .is_some_and(|(a, b)| a + b == leg_enemy);
        first || second
    };

    let mut enemy_groups: HashMap<(MovementType, u32), Vec<GridPosition>> = HashMap::default();
    for enemy in defend_enemies {
        enemy_groups
            .entry((enemy.stats.movement_type, enemy.stats.max_movement))
            .or_default()
            .push(enemy.pos);
    }
    let mut enemy_min_arrival = vec![u32::MAX; map.width * map.height];
    for ((mt, mov), positions) in &enemy_groups {
        let grid = turn_grid(map, master_data, positions, *mt, *mov);
        for (acc, &val) in enemy_min_arrival.iter_mut().zip(&grid) {
            *acc = (*acc).min(val);
        }
    }
    let enemy_arrival = |cell: GridPosition| enemy_min_arrival[cell_idx(cell)];
    let cells: Vec<GridPosition> = (0..map.height)
        .flat_map(|y| (0..map.width).map(move |x| GridPosition { x, y }))
        .collect();
    let contact = cells
        .iter()
        .copied()
        .filter(|cell| on_route(*cell))
        .filter_map(|cell| {
            let ours = through(&own, cell)?;
            (ours <= enemy_arrival(cell)).then_some((ours, cell))
        })
        .max_by_key(|(ours, cell)| {
            (
                *ours,
                std::cmp::Reverse(enemy_arrival(*cell)),
                std::cmp::Reverse((cell.y, cell.x)),
            )
        })
        .map(|(_, cell)| cell)?;

    let distance = |a: GridPosition, b: GridPosition| map.distance(a.x, a.y, b.x, b.y);
    let stationary_sites: Vec<GridPosition> = free_facilities
        .iter()
        .filter(|(fac, terrain)| {
            master_data.can_produce_unit(terrain.as_str(), gun.unit_type)
                && (gun.min_range..=gun.max_range).contains(&distance(*fac, contact))
                && through(&own, *fac).is_some_and(|ours| ours <= enemy_arrival(*fac))
        })
        .map(|(fac, _)| *fac)
        .collect();

    let (stationary, best_facility, sites, settle_turns, price) = if !stationary_sites.is_empty() {
        let best = stationary_sites
            .iter()
            .copied()
            .min_by_key(|fac| (distance(*fac, contact), fac.y, fac.x));
        (
            true,
            best,
            stationary_sites.len(),
            1_u32,
            i64::from(gun.cost),
        )
    } else if let Some(truck_stats) = carrier {
        let truck = turn_grid(
            map,
            master_data,
            all_facilities,
            truck_stats.movement_type,
            truck_stats.max_movement,
        );
        let gun_enters = |cell: GridPosition| {
            map.get_terrain(cell.x, cell.y).is_some_and(|terrain| {
                crate::systems::movement::get_valid_movement_cost(
                    master_data,
                    gun.movement_type,
                    terrain,
                )
                .is_some()
            })
        };
        let settle = |cell: GridPosition| {
            map.get_adjacent(cell.x, cell.y)
                .into_iter()
                .filter_map(|(x, y)| through(&truck, GridPosition { x, y }))
                .min()
                .map(|turns| turns + 1)
        };
        let mobile_sites: Vec<(GridPosition, u32)> = cells
            .iter()
            .copied()
            .filter(|cell| {
                gun_enters(*cell)
                    && (gun.min_range..=gun.max_range).contains(&distance(*cell, contact))
                    && through(&own, *cell).is_some_and(|ours| ours <= enemy_arrival(*cell))
            })
            .filter_map(|cell| settle(cell).map(|turns| (cell, turns)))
            .collect();
        let truck_turns = mobile_sites
            .iter()
            .map(|(_, turns)| *turns)
            .min()
            .unwrap_or(u32::MAX);
        let best = free_facilities
            .iter()
            .filter(|(_, terrain)| master_data.can_produce_unit(terrain.as_str(), gun.unit_type))
            .map(|(fac, _)| *fac)
            .min_by_key(|fac| (distance(*fac, contact), fac.y, fac.x));
        (
            false,
            best,
            mobile_sites.len(),
            truck_turns,
            i64::from(gun.cost) + i64::from(truck_stats.cost),
        )
    } else {
        (false, None, 0, u32::MAX, i64::from(gun.cost))
    };

    let mut to_contact_cache: HashMap<(MovementType, u32), Vec<u32>> = HashMap::default();
    let arrivals: Vec<(u32, i64)> = defend_enemies
        .iter()
        .filter_map(|enemy| {
            let value = shot_value(chart, gun, enemy);
            if value <= 0 || enemy.pos.x >= map.width || enemy.pos.y >= map.height {
                return None;
            }
            let grid = to_contact_cache
                .entry((enemy.stats.movement_type, enemy.stats.max_movement))
                .or_insert_with(|| {
                    turn_grid_to(
                        map,
                        master_data,
                        contact,
                        enemy.stats.movement_type,
                        enemy.stats.max_movement,
                    )
                });
            let turns = grid[cell_idx(enemy.pos)];
            (turns != u32::MAX).then_some((turns, value))
        })
        .collect();

    let payback = if sites == 0 {
        0
    } else {
        (1..=GUN_PAYBACK_TURNS as u32)
            .map(|offset| {
                let turn = settle_turns.saturating_add(offset);
                let mut vals: Vec<i64> = arrivals
                    .iter()
                    .filter(|(arrive, _)| *arrive <= turn)
                    .map(|(_, val)| *val)
                    .collect();
                vals.sort_unstable_by(|a, b| b.cmp(a));
                vals.get(defend_guns_owned).copied().unwrap_or(0)
            })
            .sum::<i64>()
    };

    let decision = if sites == 0 || (!stationary && sites <= defend_guns_owned) {
        GunDecision::GiveUp
    } else if payback < price {
        GunDecision::Wait(GunWait::NoPayback)
    } else {
        GunDecision::Buy
    };

    Some(DefenseGunForecast {
        anchor,
        contact,
        stationary,
        best_facility,
        sites,
        settle_turns,
        payback,
        price,
        decision,
    })
}
