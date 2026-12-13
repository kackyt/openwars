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

/// 各マスへ着くまでの手番（出発点は 0）。手番ごとに移動力の範囲を広げる。
/// 占有・ZOC・燃料は数えない（地形だけの見積もり）。
pub(super) fn turn_field(
    map: &Map,
    master_data: &MasterDataRegistry,
    sources: &[GridPosition],
    movement_type: MovementType,
    max_movement: u32,
) -> HashMap<GridPosition, u32> {
    let mut field = sources
        .iter()
        .map(|cell| (*cell, 0_u32))
        .collect::<HashMap<_, _>>();
    if max_movement == 0 {
        return field;
    }
    let cost = |cell: GridPosition| {
        map.get_terrain(cell.x, cell.y).and_then(|terrain| {
            crate::systems::movement::get_valid_movement_cost(master_data, movement_type, terrain)
        })
    };
    let mut frontier = sources.to_vec();
    let mut turn = 0_u32;
    while !frontier.is_empty() {
        turn += 1;
        // この手番に、これまでに着いたマスから移動力の範囲で着けるマス（Dijkstra）。
        let mut spent = field
            .keys()
            .map(|cell| (*cell, 0_u32))
            .collect::<HashMap<_, _>>();
        let mut queue = std::collections::BinaryHeap::new();
        for cell in field.keys() {
            queue.push(std::cmp::Reverse((0_u32, cell.y, cell.x)));
        }
        let mut reached = Vec::new();
        while let Some(std::cmp::Reverse((used, y, x))) = queue.pop() {
            if spent
                .get(&GridPosition { x, y })
                .is_some_and(|best| *best < used)
            {
                continue;
            }
            for (nx, ny) in map.get_adjacent(x, y) {
                let next = GridPosition { x: nx, y: ny };
                let Some(step) = cost(next) else {
                    continue;
                };
                let total = used + step;
                if total > max_movement || spent.get(&next).is_some_and(|best| *best <= total) {
                    continue;
                }
                spent.insert(next, total);
                if !field.contains_key(&next) {
                    reached.push(next);
                }
                queue.push(std::cmp::Reverse((total, ny, nx)));
            }
        }
        frontier.clear();
        for cell in reached {
            if let std::collections::hash_map::Entry::Vacant(entry) = field.entry(cell) {
                entry.insert(turn);
                frontier.push(cell);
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
        chart,
        guns_owned,
    } = *input;
    let enemy_capital = nearest_other_capital(map, own_capital, anchor)?;
    let walk = |sources: &[GridPosition]| {
        turn_field(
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
    let through =
        |field: &HashMap<GridPosition, u32>, cell: GridPosition| field.get(&cell).copied();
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
    // 敵の部隊それぞれが各マスへ着く手番。
    let enemy_fields = enemies
        .iter()
        .map(|enemy| {
            turn_field(
                map,
                master_data,
                &[enemy.pos],
                enemy.stats.movement_type,
                enemy.stats.max_movement,
            )
        })
        .collect::<Vec<_>>();
    let enemy_arrival = |cell: GridPosition| {
        enemy_fields
            .iter()
            .filter_map(|field| field.get(&cell).copied())
            .min()
            .unwrap_or(u32::MAX)
    };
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
    let truck = turn_field(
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
            .filter_map(|(x, y)| truck.get(&GridPosition { x, y }).copied())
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
    // 前衛: 盤上の味方と、この手番に買う部隊（生産する施設から）が接触地点へ着く手番。
    // 直接戦闘の地上部隊（軽歩兵を含む）を数える。
    let screen_arrival = |stats: &UnitStats, from: GridPosition| {
        is_direct_ground_combat(stats)
            .then(|| {
                turn_field(
                    map,
                    master_data,
                    &[from],
                    stats.movement_type,
                    stats.max_movement,
                )
                .get(&contact)
                .copied()
            })
            .flatten()
    };
    let mut screen_arrivals = own_units
        .iter()
        .filter_map(|unit| screen_arrival(&unit.stats, unit.pos))
        .chain(
            planned
                .iter()
                .filter_map(|(stats, facility)| screen_arrival(stats, *facility)),
        )
        .collect::<Vec<_>>();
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
    let arrivals = enemies
        .iter()
        .zip(&enemy_fields)
        .filter_map(|(enemy, field)| {
            let value = shot_value(chart, gun, enemy);
            (value > 0).then(|| field.get(&contact).map(|turns| (*turns, value)))?
        })
        .collect::<Vec<_>>();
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
