//! 砲台の運搬: 補給輸送車で砲台を撃てる位置まで運び、撃つ敵が居なくなったら積み直して前へ運ぶ
//! （V4・標準経路）。
//!
//! 砲台は射程3〜6で中戦車・重自走砲にも大きな損害を与えるが、移動力1・燃料1で自力では
//! ほとんど動けない。補給輸送車（移動力5、砲台1基を積める）で運べば、山や川を挟んだ
//! 経路の向こうの敵も撃てる位置へ据えられる。
//!
//! 降ろす位置は決め打ちせず、候補ごとに「次の手番に射程へ入る敵へ与えられる損害の価値」から
//! 「その位置で次の敵手番に受ける損害の価値」を引いて比べる。橋や山の隘路の手前は、
//! 敵がそこへ集まるので自然に高く評価される。自軍の拠点の上は補給と修理が効くので、
//! 同じ評価なら優先する。
//!
//! 積み込むと輸送部隊はその手番に動けず、載せた手番には降ろせない。そのため次の順に判断する。
//!
//! 0. 補給輸送車は、隣の弾が減った砲台へ補給する（[`ArtilleryFerry::supply`]）。
//! 1. 射程に敵が居る砲台は動かずに撃つ（[`ArtilleryFerry::fire`]）。
//! 2. 砲台を載せた補給輸送車は、撃てる位置の隣まで運んで降ろす。撃てる位置が無ければ
//!    前線へ近づく（[`ArtilleryFerry::deliver`]）。
//! 3. 今の位置から撃てる敵が居ない砲台は、隣の空の補給輸送車へ乗る（[`ArtilleryFerry::board`]）。
//! 4. 空の補給輸送車は、乗る砲台の隣へ迎えに行く（[`ArtilleryFerry::meet`]）。
//! 5. 交戦中の砲台の補給に残る補給輸送車が、砲台の乗り込めない森・山の上に居れば、
//!    砲台の隣の乗り込めるマスへ移る（[`ArtilleryFerry::tend`]）。撃つ敵が居なくなったら
//!    すぐ積み直せるようにするため。
//! 6. 砲台と、交戦中の砲台の補給に残る補給輸送車は、その場で待つ。迎えを待つ砲台も
//!    自分では動かさない（燃料1の砲台は1歩で燃料が尽き、輸送車へ乗れなくなる）
//!    （[`ArtilleryFerry::hold`]）。
//!
//! 砲台は、隣に砲台の通れるマスが一つも無いマス（森・山に囲まれた都市など）へは降ろさない。
//! そこからは二度と輸送車へ乗れず、撃つ敵が居なくなっても前へ運べなくなる。
//!
//! 攻める進軍路には、新しく作った砲台を割り当てる（[`update_gun_routes`]）。隘路の多い盤面では、
//! 射程の長い砲台が盾の後ろから回廊の敵を一方的に撃てるので、攻めの進軍路の戦力の中心に置く。
//! 既に居る砲台（守りの進軍路の砲台など）は割り当てを変えない。何基作るかは生産計画が決める。
//! 割り当てた砲台は、その進軍路の要衝の周り
//! （射程＋[`ROUTE_ZONE_MARGIN`]マス）を受け持ち、外に居れば撃てる敵が居ても積んで運ぶ。
//! 攻めの要衝は占領が進むと先へ移るので、受け持ちの範囲も前へ動き、砲台は前線について前進する。
//!
//! 撃つ敵が居なくなった（その戦線の敵を掃討し終えた）砲台は、輸送車で前へ運ぶ。行き先は
//! 「陣地」（自軍の直接攻撃部隊の盾の後ろで、次の手番に撃てる敵の価値が受ける損害を上回り、
//! 乗り直せるマス）とし、[`FAR_SITE_SEARCH_TURNS`] 手番以内の陣地のうち、評価を着くまでの
//! 手番数で割り引いた値（評価 ÷（手番数＋1））が最も大きい陣地へ向かう。近いだけで弱った敵
//! 1体しか撃てない陣地より、遠くても中戦車・重自走砲の集まる前線の陣地を選ぶ。その手番に
//! 降ろせる位置も同じ値（手番数0）で比べ、割り引いた陣地の方が大きければ降ろさずに向かう。
//! 陣地の評価は、ほかの据わっている砲台が 1 発ずつ撃った後の撃ち残しで測る
//! （[`ArtilleryFerry::hp_left_by_other_guns`]）。同じ敵を狙う砲台が増えるほど値打ちが下がるので、
//! 砲台は一か所に固まらず、多くの損害を与えられる所へまんべんなく散る。前衛の足元の運搬
//! （[`foot_plan`]）は、この評価で前線の帯の行き先がほかの陣地に劣らないときに使う。
//! 陣地は盾の後ろに限るので、前衛の出ていない序盤は遠くの陣地が候補に入らない。敵に最も近い自軍の都市
//! （盤面全体で一つ）へ向かうと、掃討した戦線から別の戦線へ運ばれてしまうので、今居る戦線を
//! 前へ押し上げる向きの陣地を先に探す。撃てる敵が居る砲台は、原則として動かさない。陣地の評価は今の
//! 敵の位置で決まるので、撃てる砲台を「より良い陣地」へ移すと、着く頃には敵が動いていて
//! また移すことになり、撃てない手番ばかり増える（分岐シミュレーションで射撃が半減した）。
//! ただし、運べる陣地の評価を着くまでの手番（積む手番を含む）で割り引いても今の位置より
//! 大きければ積む（[`ArtilleryFerry::ferry_outweighs_fire`]）。射程の端の歩兵を撃ち続けて後方に
//! 釘付けになるのを防ぐ。

use crate::ai::command::AiCommand;
use crate::ai::context::board::{BoardUnit, PlayerBoard};
use crate::ai::v4::maritime::threat::ThreatMap;
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, HasMoved, PlayerId, Transporting, UnitStats};
use crate::resources::{DamageChart, MovementType, Terrain, UnitType};
use crate::systems::movement::{
    OccupantInfo, calculate_reachable_tile_costs, calculate_reachable_tile_costs_and_fuel,
    get_valid_movement_cost,
};
use bevy_ecs::prelude::*;
use std::cell::{OnceCell, RefCell};
use std::cmp::Reverse;

mod foot_plan;
mod post;
pub(super) mod screen;
#[cfg(test)]
pub(crate) use foot_plan::reserve_gun_sites_for_test;
pub(crate) use foot_plan::{
    FerryDeferred, FerryFootPlans, deferred_carriers, final_ferry_pass, gun_site_blockers,
    mark_gun_site_blocker_tried, reserved_gun_sites,
};
pub(crate) use screen::decide_screen;

/// 盤面のセル座標。
type Cell = (usize, usize);
/// 輸送車が止まるマスの遅れ（[`ArtilleryFerry::stop_delay`]）: (自軍の生産施設に居座る, 残りの移動)。
type StopDelay = (bool, u32);

/// 射程の外でも、この距離までに敵が居れば動かずに待つ（敵が寄ってくれば撃てる）。
pub(crate) const HOLD_MARGIN: u32 = 2;

/// 進軍路に割り当てた砲台が受け持つ範囲（要衝から、射程にこのマス数を足した距離まで）。
const ROUTE_ZONE_MARGIN: u32 = 4;

/// 進軍路の受け持ちの範囲の半径（要衝からのマス数）: 射程＋[`ROUTE_ZONE_MARGIN`]。
pub(crate) fn route_zone_radius(gun: &UnitStats) -> u32 {
    gun.max_range.saturating_add(ROUTE_ZONE_MARGIN)
}

/// 向かう陣地を探す範囲（輸送車の移動手番）。
const FAR_SITE_SEARCH_TURNS: u32 = 4;

/// 陣地が無いとき、受け持ちの範囲に入る降車マスを探す範囲（輸送車の移動手番）。
const ZONE_ENTRY_TURNS: u32 = 8;

/// 積載済み補給輸送車が前線へ前進する際に許容する最大被弾割合（現在HPの50%未満）。
const CARRIER_ACCEPTABLE_THREAT_PERCENT: u32 = 50;

/// 味方スクリーン無しでも砲台の布陣を許可する軽微被弾の上限割合（現在HPの35%未満）。
const GUN_LIGHT_THREAT_PERCENT: u32 = 35;

/// 味方スクリーンに守られている位置で、全敵集中砲火見積もりのリスクを割り引く係数（50%）。
const SCREENED_RISK_WEIGHT_PERCENT: i64 = 50;

/// 降車位置の評価で、最良の標的1体に加えて射程内の2体目以降の敵を評価する重み（25%）。
const EXTRA_TARGET_WEIGHT_PERCENT: i64 = 25;

/// 降車できなかった手番の、候補マスが落ちた理由の診断を標準エラーへ出すか。
pub(crate) fn drop_diagnostics_enabled() -> bool {
    std::env::var_os("OPENWARS_FERRY_DROP_DIAG").is_some()
}

/// 降車候補マスが落ちた最初の理由。`deliver_one` の判定順と同じ。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropRejection {
    Occupied,
    Impassable,
    NotReboardable,
    OutOfZone,
    OnFacility,
    OnUnownedProperty,
    ReservedForRepair,
    /// 敵の脅威圏内で、前に味方の盾が無い。
    NoScreen,
    /// 据えても次の手番に撃てる敵が無い、またはリスクが上回る。
    NoValue,
    Accepted,
}

/// 診断の対象（どの輸送車・砲台・範囲か）。
#[derive(Clone, Copy)]
struct DropDiagSubject {
    player: PlayerId,
    carrier_id: u64,
    carrier: GridPosition,
    gun: GridPosition,
    zone: Option<GridPosition>,
}

/// 降車できなかった手番の、理由ごとの候補マス数。
#[derive(Debug, Default)]
struct DropRejections {
    counts: [u32; 10],
}

impl DropRejections {
    fn tally(&mut self, reason: DropRejection) {
        self.counts[reason as usize] += 1;
    }

    fn report(&self, subject: &DropDiagSubject, kind: &str, context: &str) {
        let DropDiagSubject {
            player,
            carrier_id,
            carrier,
            gun,
            zone,
        } = *subject;
        let zone = zone.map_or("none".to_owned(), |point| {
            format!("({},{})", point.x, point.y)
        });
        eprintln!(
            "FERRY-DROP-DIAG P{player:?} id={carrier_id} kind={kind} zone={zone} carrier=({},{}) gun=({},{}) occupied={} impassable={} \
             not_reboardable={} out_of_zone={} facility={} unowned={} repair={} no_screen={} \
             no_value={} accepted={} {context}",
            carrier.x,
            carrier.y,
            gun.x,
            gun.y,
            self.counts[DropRejection::Occupied as usize],
            self.counts[DropRejection::Impassable as usize],
            self.counts[DropRejection::NotReboardable as usize],
            self.counts[DropRejection::OutOfZone as usize],
            self.counts[DropRejection::OnFacility as usize],
            self.counts[DropRejection::OnUnownedProperty as usize],
            self.counts[DropRejection::ReservedForRepair as usize],
            self.counts[DropRejection::NoScreen as usize],
            self.counts[DropRejection::NoValue as usize],
            self.counts[DropRejection::Accepted as usize],
        );
    }
}

/// 自力でほとんど動けない間接砲（砲台）か。
pub(crate) fn is_ferried_gun(stats: &UnitStats) -> bool {
    stats.min_range > 1 && stats.max_movement <= 1
}

/// 現在燃料が最大値に満たない場合だけ補給が必要。
fn needs_refueling(fuel: Option<u32>, max_fuel: u32) -> bool {
    fuel.is_some_and(|current| current < max_fuel)
}

/// 砲台を積んで陸上を走る輸送部隊（補給輸送車）の能力か。輸送船・輸送ヘリは含めない。
pub(crate) fn is_artillery_carrier(stats: &UnitStats) -> bool {
    stats.max_cargo > 0
        && !matches!(stats.movement_type, MovementType::Air | MovementType::Ship)
        && stats.loadable_unit_types.contains(&UnitType::Artillery)
}

/// 自軍の、補給輸送車で運ぶ砲台と、それを運ぶ補給輸送車。生産施設から退避させない。
/// 砲台は工場の上から隣の輸送車へ直接乗るので、どちらを動かしても乗り込みが遅れる。
pub(crate) fn own_ferry_units(world: &mut World, player_id: PlayerId) -> HashSet<Entity> {
    let mut query = world.query::<(Entity, &crate::components::Faction, &UnitStats)>();
    query
        .iter(world)
        .filter(|(_, faction, stats)| {
            faction.0 == player_id && (is_ferried_gun(stats) || is_artillery_carrier(stats))
        })
        .map(|(entity, ..)| entity)
        .collect()
}

/// 自軍の砲台・補給輸送車の、運搬としての次の1手。担当外ならNone。
pub(crate) fn decide_artillery_ferry(
    world: &mut World,
    player_id: PlayerId,
    skip: &HashSet<Entity>,
) -> Option<(Entity, AiCommand)> {
    let turn = world
        .get_resource::<crate::resources::MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    let cached_idle = world
        .get_resource::<ArtilleryFerryIdle>()
        .is_some_and(|idle| idle.player_id == player_id && idle.turn == turn);
    if drop_diagnostics_enabled() {
        eprintln!("FERRY-TURN T{turn} P{player_id:?}");
    }
    // 砲台が1基も無い手番から記録し、後で作った砲台を新しい砲台として見分ける。
    update_gun_routes(world, player_id, turn);
    if cached_idle || !has_idle_gun_or_carrier(world, player_id, skip) {
        if std::env::var("OPENWARS_ARTILLERY_FERRY_DEBUG").is_ok() {
            eprintln!("FERRY-SKIP T{turn} P{player_id:?} cached={cached_idle}");
        }
        return None;
    }
    let (decision, deferred) = with_ferry(world, player_id, skip, true, |ferry| {
        let decision = ferry
            .supply()
            .or_else(|| ferry.supply_low_fuel_carrier())
            .or_else(|| ferry.fire())
            .or_else(|| ferry.refuel_carrier())
            .or_else(|| ferry.deliver())
            .or_else(|| ferry.pre_step_for_boarding())
            .or_else(|| ferry.board())
            .or_else(|| ferry.meet())
            .or_else(|| ferry.tend())
            .or_else(|| ferry.supply_neighbors())
            .or_else(|| ferry.vacate_facility())
            .or_else(|| ferry.hold())
            .map(|(entity, command)| {
                (
                    entity,
                    crate::ai::v4::field_resupply::ride_along_supply(
                        ferry.board,
                        skip,
                        entity,
                        command,
                    ),
                )
            });
        if std::env::var("OPENWARS_ARTILLERY_FERRY_DEBUG").is_ok() {
            let guns = ferry
                .board
                .units
                .iter()
                .filter(|unit| unit.owner == player_id && is_ferried_gun(&unit.stats))
                .map(|unit| (unit.position, unit.action_completed, unit.fuel))
                .collect::<Vec<_>>();
            let carriers = ferry
                .board
                .units
                .iter()
                .filter(|unit| unit.owner == player_id && is_artillery_carrier(&unit.stats))
                .map(|unit| (unit.position, unit.action_completed, unit.cargo))
                .collect::<Vec<_>>();
            eprintln!("FERRY T{turn} guns={guns:?} carriers={carriers:?} -> {decision:?}");
        }
        (decision, !ferry.deferred.borrow().is_empty())
    });
    // 前衛が行き先を空けるのを待って判断を保留した輸送車があれば、この手番の後で呼び直す。
    if decision.is_none() && !deferred {
        world.insert_resource(ArtilleryFerryIdle { player_id, turn });
    }
    decision
}

/// 運搬より先に間接射撃を決める層が、今は撃たせない間接部隊。
///
/// - 受け持ちの範囲の外にあり、撃たずに範囲へ運び直す砲台（[`ArtilleryFerry::leaves_zone`]）。
///   運搬の判断と食い違わないようにする。
/// - 撃つより今積んで運ぶ方が得な砲台（[`ArtilleryFerry::ferry_outweighs_fire`]）。
/// - この手番に補給を受けられる間接部隊（[`ArtilleryFerry::awaits_supply_before_firing`]）。補給は
///   未行動の部隊にしかできない（`systems::supply`）ので、先に撃たせると補給できなくなる。補給が
///   済むか、補給役がほかの行動をすれば、次の判断で撃たせる。
pub(crate) fn indirect_fire_holds(
    world: &mut World,
    player_id: PlayerId,
    skip: &HashSet<Entity>,
) -> HashSet<Entity> {
    with_ferry(world, player_id, skip, false, |ferry| {
        ferry
            .own()
            .filter(|unit| {
                ferry.can_act(unit)
                    && ((is_ferried_gun(&unit.stats)
                        && (ferry.leaves_zone(unit) || ferry.ferry_outweighs_fire(unit)))
                        || ferry.awaits_supply_before_firing(unit))
            })
            .map(|unit| unit.entity)
            .collect()
    })
}

/// 運搬の判断に必要な盤面と経路情報を構築して共有する。
/// `persist` なら、決めた行き先と保留した輸送車を World に書き戻す（読むだけの呼び出しは false）。
fn with_ferry<R>(
    world: &mut World,
    player_id: PlayerId,
    skip: &HashSet<Entity>,
    persist: bool,
    f: impl FnOnce(&ArtilleryFerry<'_>) -> R,
) -> R {
    let turn = world
        .get_resource::<crate::resources::MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    let routes = update_gun_routes(world, player_id, turn);
    let guards = guard_posts(world, player_id, &routes);
    if persist && drop_diagnostics_enabled() {
        // 診断: 砲台ごとの攻めの要衝・守り場所（手番ごとに 1 回）
        thread_local! {
            static SHOWN: RefCell<HashSet<(u32, u32)>> = RefCell::new(HashSet::default());
        }
        if SHOWN.with(|shown| shown.borrow_mut().insert((turn, player_id.0))) {
            let mut attack = routes
                .iter()
                .map(|(gun, point)| (gun.to_bits(), point.x, point.y))
                .collect::<Vec<_>>();
            attack.sort_unstable();
            let mut defend = guards
                .iter()
                .map(|(gun, point)| (gun.to_bits(), point.x, point.y))
                .collect::<Vec<_>>();
            defend.sort_unstable();
            eprintln!(
                "FERRY-ROUTES T{turn} P{} attack={attack:?} defend={defend:?}",
                player_id.0
            );
        }
    }
    let board = PlayerBoard::observe(world, player_id);
    let chart = world
        .get_resource::<DamageChart>()
        .cloned()
        .unwrap_or_default();
    let moved = board
        .units
        .iter()
        .filter(|unit| {
            world
                .get::<HasMoved>(unit.entity)
                .is_some_and(|moved| moved.0)
        })
        .map(|unit| unit.entity)
        .collect::<HashSet<_>>();
    let cargo_of = board
        .units
        .iter()
        .filter_map(|unit| {
            world
                .get::<Transporting>(unit.entity)
                .map(|transporting| (transporting.0, unit.entity))
        })
        .collect::<HashMap<_, _>>();
    let occupancy = board.occupancy();
    let threat = ThreatMap::new(&board, &chart, &occupancy, player_id);
    let committed_resupply = crate::ai::v4::field_resupply::committed_assignments(world, player_id);
    // 地形のみ移動コスト表の永続キャッシュを一時的に借り、判断が終わったら World に戻す。
    let mut terrain_cache = world
        .remove_resource::<foot_plan::FerryTerrainCostCache>()
        .unwrap_or_default();
    // 前衛の足元を行き先にする運搬の、敵の首都までのコストと持ち越した行き先。
    let capital_costs = foot_plan::capital_costs_cached(&mut terrain_cache, &board);
    let mut foot_plans = world
        .get_resource::<FerryFootPlans>()
        .and_then(|plans| plans.plans.get(&player_id).cloned())
        .unwrap_or_default();
    let alive_carriers: HashSet<Entity> = board.units.iter().map(|u| u.entity).collect();
    foot_plans.retain(|entity, _| alive_carriers.contains(entity));
    // 進軍路の配分案: 主攻の集結点（砲台の方面の起点）と、守りの要衝。
    let posture = world
        .get_resource::<crate::ai::v4::capital_route::force_demand::RoutePostureMemory>()
        .and_then(|memory| memory.by_player.get(&player_id));
    let attack_staging = posture.and_then(|decision| {
        decision
            .orders
            .iter()
            .find(|order| !order.defend && Some(order.key_point) == decision.main)
            .map(|order| (order.staging.x, order.staging.y))
    });
    let defend_points = posture
        .map(|decision| {
            decision
                .orders
                .iter()
                .filter(|order| order.defend)
                .map(|order| order.key_point)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    // 方面の起点は、配分案があれば主攻の集結点（部隊と同じ方面）、無ければ最初に選んだ迎え撃つ要衝。
    let route_anchor = attack_staging.or_else(|| {
        world
            .get_resource::<FerryFootPlans>()
            .and_then(|plans| plans.anchors.get(&player_id).copied())
    });
    let final_pass = foot_plan::is_final_pass(world, player_id, turn);
    let dead_end_mouths = world
        .get_resource::<crate::ai::dead_end_passage::DeadEndPassages>()
        .and_then(|passages| passages.carrier_mouths(player_id));
    let ferry = ArtilleryFerry {
        board: &board,
        chart: &chart,
        occupancy: &occupancy,
        threat: &threat,
        moved: &moved,
        cargo_of: &cargo_of,
        skip,
        committed_resupply: &committed_resupply,
        capital_costs: &capital_costs,
        foot_plans: RefCell::new(foot_plans),
        route_anchor: std::cell::Cell::new(route_anchor),
        band_costs: OnceCell::new(),
        defend_points,
        deferred: RefCell::new(HashSet::default()),
        reserved_sites: RefCell::new(HashSet::default()),
        final_pass,
        front: OnceCell::new(),
        intercept: RefCell::new(HashMap::default()),
        terrain_cache: RefCell::new(terrain_cache),
        intercept_shared: OnceCell::new(),
        dead_end_mouths,
    };
    let result = f(&ferry);
    let ArtilleryFerry {
        foot_plans,
        route_anchor,
        deferred,
        reserved_sites,
        terrain_cache,
        ..
    } = ferry;
    world.insert_resource(terrain_cache.into_inner());
    if persist {
        let mut stored = world.get_resource_or_insert_with(FerryFootPlans::default);
        stored.plans.insert(player_id, foot_plans.into_inner());
        if let Some(anchor) = route_anchor.get() {
            stored.anchors.insert(player_id, anchor);
        }
        let mut state = world.get_resource_or_insert_with(FerryDeferred::default);
        if state.player_id != Some(player_id) || state.turn != turn {
            state.final_pass = false;
            state.tried.clear();
        }
        state.player_id = Some(player_id);
        state.turn = turn;
        state.carriers = deferred.into_inner();
        state.sites = reserved_sites.into_inner();
    }
    result
}

/// 砲台運搬において補給輸送車に割り当てられる役割（優先度順）。
///
/// 1. `Loaded`: 砲台を積載して運搬中（最優先）
/// 2. `Tender`: 交戦中の砲台に付き添い、補給・撤収に備える
/// 3. `Meet`: 移動が必要な砲台を迎えに行く（1対1予約）
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ArtilleryCarrierRole {
    Loaded,
    Tender,
    Meet,
}

impl ArtilleryCarrierRole {
    /// 診断トレース（`FRT`）に出力する役割ラベル。
    pub(crate) fn trace_label(self) -> &'static str {
        match self {
            Self::Loaded => "loaded",
            Self::Tender => "tender",
            Self::Meet => "meet",
        }
    }
}

/// 砲台運搬が確保する輸送車と、その役割（`Loaded` → `Tender` → `Meet` の優先順）を返す。
pub(crate) fn carrier_roles(
    world: &mut World,
    player: PlayerId,
    skip: &HashSet<Entity>,
) -> HashMap<Entity, ArtilleryCarrierRole> {
    with_ferry(world, player, skip, false, |ferry| ferry.carrier_roles())
}

/// 砲台の進軍路への割り当て（砲台 → 進軍路の要衝）と、これまでに見た砲台。
#[derive(Resource, Debug, Clone, Default)]
pub(crate) struct GunRouteAssignment {
    by_player: HashMap<PlayerId, GunRoutes>,
}

#[derive(Debug, Clone, Default)]
struct GunRoutes {
    /// 割り当てを決めた手番。手番の途中では決め直さない。
    turn: u32,
    routes: HashMap<Entity, GridPosition>,
    /// 前の手番までに居た砲台。ここに無い砲台は新しく作った砲台。
    seen: HashSet<Entity>,
}

/// 自軍の砲台と、その居場所（積まれていれば輸送車の位置）・据わっているか。
fn own_guns(world: &mut World, player: PlayerId) -> Vec<(Entity, UnitStats, GridPosition, bool)> {
    let mut query = world.query::<(
        Entity,
        &crate::components::Faction,
        &UnitStats,
        &GridPosition,
        Option<&Transporting>,
    )>();
    let units = query
        .iter(world)
        .filter(|(_, faction, stats, ..)| faction.0 == player && is_ferried_gun(stats))
        .map(|(entity, _, stats, position, carrier)| {
            (
                entity,
                stats.clone(),
                *position,
                carrier.map(|carrier| carrier.0),
            )
        })
        .collect::<Vec<_>>();
    let mut guns = units
        .into_iter()
        .filter_map(|(entity, stats, position, carrier)| match carrier {
            None => Some((entity, stats, position, true)),
            Some(carrier) => world
                .get::<GridPosition>(carrier)
                .map(|at| (entity, stats, *at, false)),
        })
        .collect::<Vec<_>>();
    guns.sort_by_key(|(entity, ..)| *entity);
    guns
}

/// 手番 `turn` の砲台進軍路割当（`GunRouteAssignment`）が未確定なら確定する。既に確定済みなら何もしない。
pub(crate) fn ensure_gun_routes(world: &mut World, player: PlayerId, turn: u32) {
    let already_set = world
        .get_resource::<GunRouteAssignment>()
        .and_then(|memory| memory.by_player.get(&player))
        .is_some_and(|routes| routes.turn == turn);
    if !already_set {
        let _ = update_gun_routes(world, player, turn);
    }
}

/// 攻める進軍路（配分案の守りでない作戦）へ、新しく作った砲台を割り当てる。手番の最初に
/// 一度だけ決める。砲台を何基買うかは生産計画（RollingPlan）が決め、ここでは数を固定しない。
///
/// - 一度割り当てた砲台は外さない。前の要衝に最も近い要衝を持つ作戦が攻めの作戦なら、その
///   要衝へ付け替え（要衝が前へ移ると受け持ちも前へ動く）、守りの作戦の方が近ければ（配分案が
///   攻守を入れ替えた）前の要衝のまま、その場の受け持ちを続ける。配分案は手番ごとに揺れるので、
///   それに合わせて砲台を戦線の間で運び直したりしない。
/// - 新しく作った砲台（前の手番までに居なかった砲台）は、割り当ての少ない攻めの要衝から順に、
///   要衝に近いものを割り当てる。既に居る砲台（守りの砲台など）は引き抜かない。
fn update_gun_routes(
    world: &mut World,
    player: PlayerId,
    turn: u32,
) -> HashMap<Entity, GridPosition> {
    if let Some(routes) = world
        .get_resource::<GunRouteAssignment>()
        .and_then(|memory| memory.by_player.get(&player))
        .filter(|routes| routes.turn == turn)
    {
        return routes.routes.clone();
    }
    let previous = world
        .get_resource::<GunRouteAssignment>()
        .and_then(|memory| memory.by_player.get(&player))
        .cloned();
    let orders = world
        .get_resource::<crate::ai::v4::capital_route::force_demand::RoutePostureMemory>()
        .and_then(|memory| memory.by_player.get(&player))
        .map(|decision| {
            decision
                .orders
                .iter()
                .map(|order| (order.key_point, order.defend))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let attack_points = orders
        .iter()
        .filter(|(_, defend)| !defend)
        .map(|(point, _)| *point)
        .collect::<Vec<_>>();
    let guns = own_guns(world, player);
    let Some(map) = world.get_resource::<crate::resources::Map>() else {
        return HashMap::default();
    };
    let distance = |a: GridPosition, b: GridPosition| map.distance(a.x, a.y, b.x, b.y);
    let mut routes = HashMap::<Entity, GridPosition>::default();
    // 前の手番の割り当てを引き継ぐ。前の要衝に最も近い作戦が攻めならその要衝へ付け替える。
    for (entity, ..) in &guns {
        let Some(point) = previous
            .as_ref()
            .and_then(|routes| routes.routes.get(entity))
        else {
            continue;
        };
        let nearest = orders
            .iter()
            .min_by_key(|(candidate, _)| (distance(*candidate, *point), candidate.y, candidate.x));
        let kept = match nearest {
            Some((key_point, false)) => *key_point,
            _ => *point,
        };
        routes.insert(*entity, kept);
    }
    // 新しく作った砲台（前の手番までに居なかった砲台）を、進軍路作戦（SquadManager）の
    // 所属に従って攻め・守りに振り分ける。守りの進軍路へ配属された砲台は攻めへ引き抜かない。
    let is_new = |entity: &Entity| {
        previous
            .as_ref()
            .is_some_and(|previous| !previous.seen.contains(entity))
    };
    let squad_routes = world
        .get_resource::<crate::ai::squad::SquadManager>()
        .map(|manager| manager.route_operation_members.clone());
    let mut defending_new = HashSet::<Entity>::default();
    if let Some(squad_routes) = squad_routes.as_ref() {
        let unassigned_new_guns: Vec<Entity> = guns
            .iter()
            .map(|(entity, ..)| *entity)
            .filter(|entity| !routes.contains_key(entity) && is_new(entity))
            .collect();
        for entity in unassigned_new_guns {
            let Some(assigned) = squad_routes.get(&entity).copied() else {
                continue;
            };
            match orders.iter().min_by_key(|(candidate, _)| {
                (distance(*candidate, assigned), candidate.y, candidate.x)
            }) {
                Some((key_point, false)) => {
                    routes.insert(entity, *key_point);
                }
                Some((_, true)) => {
                    defending_new.insert(entity);
                }
                None => {}
            }
        }
    }
    // SquadManagerに所属が無い新しい砲台（単体テスト等）は、割り当ての少ない攻めの要衝から順に埋める。
    while let Some(point) = attack_points.iter().min_by_key(|point| {
        (
            routes.values().filter(|assigned| assigned == point).count(),
            point.y,
            point.x,
        )
    }) {
        let Some((entity, ..)) = guns
            .iter()
            .filter(|(entity, ..)| {
                !routes.contains_key(entity) && !defending_new.contains(entity) && is_new(entity)
            })
            .min_by_key(|(entity, _, at, _)| (distance(*at, *point), *entity))
        else {
            break;
        };
        routes.insert(*entity, *point);
    }
    let seen = guns.iter().map(|(entity, ..)| *entity).collect();
    let mut memory = world
        .remove_resource::<GunRouteAssignment>()
        .unwrap_or_default();
    memory.by_player.insert(
        player,
        GunRoutes {
            turn,
            routes: routes.clone(),
            seen,
        },
    );
    world.insert_resource(memory);
    routes
}

/// 運搬中の砲台について、記憶している攻めの進軍路の要衝を返す（生産の既存戦力照合用）。
pub(in crate::ai::v4) fn assigned_attack_route(
    world: &World,
    player: PlayerId,
    gun: Entity,
) -> Option<GridPosition> {
    world
        .get_resource::<GunRouteAssignment>()
        .and_then(|memory| memory.by_player.get(&player))
        .and_then(|routes| routes.routes.get(&gun))
        .copied()
}

/// 攻めに割り当てていない砲台の守り場所: 最も近い守りの進軍路の要衝（攻めの砲台の居ない
/// 守りは工場付近）。砲台はそこから射程以内に留まり、敵を追って前へ出ない。
fn guard_posts(
    world: &mut World,
    player: PlayerId,
    routes: &HashMap<Entity, GridPosition>,
) -> HashMap<Entity, GridPosition> {
    let defend_points = world
        .get_resource::<crate::ai::v4::capital_route::force_demand::RoutePostureMemory>()
        .and_then(|memory| memory.by_player.get(&player))
        .map(|decision| {
            decision
                .orders
                .iter()
                .filter(|order| order.defend)
                .map(|order| order.key_point)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if defend_points.is_empty() {
        return HashMap::default();
    }
    let guns = own_guns(world, player);
    let Some(map) = world.get_resource::<crate::resources::Map>() else {
        return HashMap::default();
    };
    guns.into_iter()
        .filter(|(entity, ..)| !routes.contains_key(entity))
        .filter_map(|(entity, _, at, _)| {
            defend_points
                .iter()
                .min_by_key(|point| (map.distance(at.x, at.y, point.x, point.y), point.y, point.x))
                .map(|point| (entity, *point))
        })
        .collect()
}

/// その手番に運搬の判断が尽きたことの記録。
#[derive(Resource, Debug, Clone, Copy)]
struct ArtilleryFerryIdle {
    player_id: PlayerId,
    turn: u32,
}

/// 判断の対象が居るか。盤面の観測は重いので先に調べる。自軍の砲台が居て、砲台か
/// 補給輸送車のどちらかがまだ行動できる場合に限る。
fn has_idle_gun_or_carrier(world: &mut World, player_id: PlayerId, skip: &HashSet<Entity>) -> bool {
    let mut query = world.query::<(
        Entity,
        &crate::components::Faction,
        &UnitStats,
        &crate::components::ActionCompleted,
    )>();
    let mut has_gun = false;
    let mut has_idle = false;
    for (entity, faction, stats, done) in query.iter(world) {
        if faction.0 != player_id {
            continue;
        }
        let gun = is_ferried_gun(stats);
        has_gun |= gun;
        has_idle |= !done.0 && !skip.contains(&entity) && (gun || is_artillery_carrier(stats));
    }
    has_gun && has_idle
}

/// 目的地から各セルへの移動コストを求める。
pub(crate) fn travel_costs(
    board: &PlayerBoard,
    occupancy: &HashMap<Cell, OccupantInfo>,
    carrier: &BoardUnit,
    goal: Cell,
) -> HashMap<Cell, u32> {
    calculate_reachable_tile_costs(
        &board.map,
        occupancy,
        goal,
        carrier.stats.movement_type,
        carrier
            .stats
            .max_movement
            .saturating_mul(FAR_SITE_SEARCH_TURNS.saturating_mul(4)),
        u32::MAX,
        board.player,
        carrier.stats.unit_type,
        &board.registry,
    )
    .into_iter()
    .collect()
}

/// 部隊が今手番に停止できる現在地または空きセルを返す。
pub(crate) fn stops(
    board: &PlayerBoard,
    occupancy: &HashMap<Cell, OccupantInfo>,
    unit: &BoardUnit,
) -> Vec<Cell> {
    let current = (unit.position.x, unit.position.y);
    calculate_reachable_tile_costs(
        &board.map,
        occupancy,
        current,
        unit.stats.movement_type,
        unit.stats.max_movement,
        unit.fuel.unwrap_or(unit.stats.max_fuel),
        unit.owner,
        unit.stats.unit_type,
        &board.registry,
    )
    .into_keys()
    .filter(|cell| *cell == current || !occupancy.contains_key(cell))
    .collect()
}

/// 野戦補給の緊急度。燃料切れや主武器の弾切れを先に扱う。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SupplyNeed {
    CriticalLowFuel,
    Critical,
    LowFuel,
}

/// 砲台運搬とは別の野戦補給を受ける必要があるか。
pub(crate) fn field_supply_need(
    board: &PlayerBoard,
    unit: &BoardUnit,
    skip: &HashSet<Entity>,
) -> Option<SupplyNeed> {
    use crate::systems::supply::is_suppliable_unit_type;
    if unit.owner != board.player
        || !unit.is_deployed()
        || unit.action_completed != Some(false)
        || skip.contains(&unit.entity)
        || unit.health.is_none_or(|hp| hp == 0)
        || !is_suppliable_unit_type(unit.stats.unit_type)
        || is_ferried_gun(&unit.stats)
        || board.properties.iter().any(|property| {
            property.position == unit.position
                && property.owner == Some(board.player)
                && crate::systems::turn_management::can_resupply_on_terrain(
                    &board.registry,
                    unit.stats.unit_type,
                    property.terrain,
                )
        })
    {
        return None;
    }
    supply_need(&unit.stats, unit.fuel, unit.ammo)
}

/// 燃料と主武器の残量から補給の緊急度を決める。
pub(crate) fn supply_need(
    stats: &UnitStats,
    fuel: Option<u32>,
    ammo: Option<(u32, u32)>,
) -> Option<SupplyNeed> {
    let low_fuel = fuel.is_some_and(|fuel| fuel < stats.max_movement);
    let critical = fuel == Some(0) || (stats.max_ammo1 > 0 && ammo.is_some_and(|ammo| ammo.0 == 0));
    match (critical, low_fuel) {
        (true, true) => Some(SupplyNeed::CriticalLowFuel),
        (true, false) => Some(SupplyNeed::Critical),
        (false, true) => Some(SupplyNeed::LowFuel),
        (false, false) => None,
    }
}

/// 緊急度と残存価値を共通の辞書式順序にする。
pub(crate) fn supply_priority(
    board: &PlayerBoard,
    unit: &BoardUnit,
    skip: &HashSet<Entity>,
) -> Option<(SupplyNeed, Reverse<u64>)> {
    field_supply_need(board, unit, skip)?;
    raw_supply_priority(unit)
}

/// 拠点や任務による除外前の補給優先度。
pub(crate) fn raw_supply_priority(unit: &BoardUnit) -> Option<(SupplyNeed, Reverse<u64>)> {
    let need = supply_need(&unit.stats, unit.fuel, unit.ammo)?;
    let value =
        u64::from(unit.stats.cost) * u64::from(unit.health?) / u64::from(unit.max_health?.max(1));
    Some((need, Reverse(value)))
}

/// 運搬の判断で共有する盤面。
struct ArtilleryFerry<'a> {
    board: &'a PlayerBoard,
    chart: &'a DamageChart,
    occupancy: &'a HashMap<Cell, OccupantInfo>,
    threat: &'a ThreatMap<'a>,
    /// この手番に移動済みの部隊。
    moved: &'a HashSet<Entity>,
    /// 輸送部隊から、載せている部隊へ。
    cargo_of: &'a HashMap<Entity, Entity>,
    skip: &'a HashSet<Entity>,
    /// 直近の野戦補給割当（輸送車 → 補給対象）。
    committed_resupply: &'a HashMap<Entity, Entity>,
    /// 敵の首都から各マスへの輸送車の移動コスト（前衛の足元を行き先にする運搬のときだけ）。
    capital_costs: &'a HashMap<Cell, u32>,
    /// 輸送車ごとに決めた行き先（前衛の足元を行き先にする運搬）。
    foot_plans: RefCell<HashMap<Entity, Cell>>,
    /// 方面の起点（最初に選んだ迎え撃つ要衝）。前線ができた後は、ここから敵の首都への道の帯
    /// （迂回 `ROUTE_BAND_DETOUR` 以内）の前衛と行き先だけを使う。
    route_anchor: std::cell::Cell<Option<Cell>>,
    /// 方面の起点から各マスへの輸送車の移動コスト（部隊は無視。要るときに 1 回だけ求める）。
    band_costs: OnceCell<std::sync::Arc<HashMap<Cell, u32>>>,
    /// 進軍路の配分案の守りの要衝。
    defend_points: Vec<GridPosition>,
    /// この呼び出しで判断を保留した輸送車（前衛が行き先を空けるのを待つ）。
    deferred: RefCell<HashSet<Entity>>,
    /// この呼び出しで砲台の置き場として予約したマス（立っている味方を先にどかす）。
    reserved_sites: RefCell<HashSet<Cell>>,
    /// 手番の終わりの1回（保留しない）。
    final_pass: bool,
    /// 前衛のマス（受け持ちの範囲の判定で使う。判断ごとに 1 回だけ求める）。
    front: OnceCell<Vec<Cell>>,
    /// 前線ができる前の受け持ち（輸送車ごとの迎え撃つ要衝。判断ごとに 1 回だけ求める）。
    intercept: RefCell<HashMap<Entity, Option<Cell>>>,
    /// 地形のみの全マップ移動コストキャッシュ（`World` から借りて判断後に戻す）。
    terrain_cache: RefCell<foot_plan::FerryTerrainCostCache>,
    /// 迎撃要衝計算で輸送車間・呼出内で共有するデータ。
    intercept_shared: OnceCell<Option<foot_plan::InterceptShared>>,
    /// 輸送車（砲台の運び手）にとっての行き止まりの入口。砲台を降ろさない。
    dead_end_mouths: Option<&'a HashSet<Cell>>,
}

impl ArtilleryFerry<'_> {
    fn own(&self) -> impl Iterator<Item = &BoardUnit> {
        self.board
            .units
            .iter()
            .filter(|unit| unit.owner == self.board.player && unit.is_deployed())
    }

    fn enemies(&self) -> impl Iterator<Item = &BoardUnit> {
        self.board
            .units
            .iter()
            .filter(|unit| unit.owner != self.board.player && unit.is_deployed())
    }

    fn unit(&self, entity: Entity) -> Option<&BoardUnit> {
        self.board.units.iter().find(|unit| unit.entity == entity)
    }

    fn can_act(&self, unit: &BoardUnit) -> bool {
        unit.action_completed == Some(false)
            && !self.skip.contains(&unit.entity)
            && !self.deferred.borrow().contains(&unit.entity)
    }

    fn distance(&self, from: Cell, to: GridPosition) -> u32 {
        self.board.map.distance(from.0, from.1, to.x, to.y)
    }

    fn cell(position: GridPosition) -> Cell {
        (position.x, position.y)
    }

    /// 砲台が `cell` から射程に捉える敵のうち、与える損害の価値が最大のものとその価値。
    fn best_shot(&self, gun: &BoardUnit, cell: Cell) -> Option<(&BoardUnit, i64)> {
        self.enemies()
            .filter(|enemy| {
                (gun.stats.min_range..=gun.stats.max_range)
                    .contains(&self.distance(cell, enemy.position))
            })
            .map(|enemy| (enemy, self.shot_value(gun, enemy)))
            .filter(|(_, value)| *value > 0)
            .max_by_key(|(enemy, value)| (*value, Reverse((enemy.position.y, enemy.position.x))))
    }

    /// 砲台が敵1体へ与える損害の価値（基本ダメージ×敵の価格×敵の残りHP）。
    fn shot_value(&self, gun: &BoardUnit, enemy: &BoardUnit) -> i64 {
        self.shot_value_at(gun, enemy, enemy.health.unwrap_or(100))
    }

    /// 敵の残り HP を `hp` とみなしたときの [`Self::shot_value`]。
    fn shot_value_at(&self, gun: &BoardUnit, enemy: &BoardUnit, hp: u32) -> i64 {
        i64::from(best_damage(
            self.chart,
            gun.stats.unit_type,
            enemy.stats.unit_type,
        )) * i64::from(enemy.stats.cost)
            * i64::from(hp)
            / 10_000
    }

    /// `gun` 以外の据わっている砲台が 1 発ずつ撃った後に残る、敵ごとの HP。陣地の評価は、この
    /// 撃ち残しへ与えられる損害で測る。ほかの砲台が既に受け持つ敵は値打ちが下がるので、砲台は
    /// 同じ所に固まらず、まだ撃たれていない敵を撃てる陣地へ散る。
    fn hp_left_by_other_guns(&self, gun: &BoardUnit) -> HashMap<Entity, u32> {
        let mut left = self
            .enemies()
            .map(|enemy| (enemy.entity, enemy.health.unwrap_or(100)))
            .collect::<HashMap<_, _>>();
        let mut others = self
            .own()
            .filter(|other| is_ferried_gun(&other.stats) && other.entity != gun.entity)
            .collect::<Vec<_>>();
        others.sort_by_key(|other| other.entity);
        for other in others {
            let target = self
                .enemies()
                .filter(|enemy| {
                    (other.stats.min_range..=other.stats.max_range)
                        .contains(&self.distance(Self::cell(other.position), enemy.position))
                })
                .map(|enemy| {
                    let value = self.shot_value_at(other, enemy, left[&enemy.entity]);
                    (value, Reverse((enemy.position.y, enemy.position.x)), enemy)
                })
                .filter(|(value, ..)| *value > 0)
                .max_by_key(|(value, at, _)| (*value, *at));
            if let Some((.., enemy)) = target {
                let damage = best_damage(self.chart, other.stats.unit_type, enemy.stats.unit_type);
                if let Some(hp) = left.get_mut(&enemy.entity) {
                    *hp = hp.saturating_sub(damage);
                }
            }
        }
        left
    }

    /// 陣地の評価: ほかの砲台の撃ち残し（[`Self::hp_left_by_other_guns`]）への射撃の価値から、
    /// その位置で受ける損害の価値を引く。
    fn site_value(&self, gun: &BoardUnit, cell: Cell, left: &HashMap<Entity, u32>) -> i64 {
        let fire = self.fire_value_by(gun, cell, |enemy| {
            self.shot_value_at(gun, enemy, left.get(&enemy.entity).copied().unwrap_or(0))
        });
        self.net_value(gun, cell, fire)
    }

    /// 敵が射程のすぐ外に居て、動かずに待てば次の手番に撃てそうか。
    /// 敵の移動力いっぱいまで数えると、工場の上の砲台まで待ち続けて運べなくなる。
    fn enemy_near(&self, gun: &BoardUnit) -> bool {
        self.enemies().any(|enemy| {
            self.distance(Self::cell(gun.position), enemy.position)
                <= gun.stats.max_range.saturating_add(HOLD_MARGIN)
        })
    }

    /// `cell` から撃てる敵の射撃価値: 射程内の最良の敵の価値に、ほかの敵の価値を一定割合で足す
    /// （より多くの敵を射程に含む位置を優遇する）。撃てる敵が居なければ0。
    fn fire_value(&self, gun: &BoardUnit, cell: Cell) -> i64 {
        self.fire_value_by(gun, cell, |enemy| self.shot_value(gun, enemy))
    }

    /// 敵 1 体への射撃の価値を `shot` で測る [`Self::fire_value`]。
    fn fire_value_by(&self, gun: &BoardUnit, cell: Cell, shot: impl Fn(&BoardUnit) -> i64) -> i64 {
        let mut max_shot = 0_i64;
        let mut total_sum = 0_i64;
        // 射程内の敵に対する射撃価値の最大値と合計値を計算（ヒープ割当を避けるため単一ループで処理）
        for enemy in self.enemies().filter(|enemy| {
            (gun.stats.min_range..=gun.stats.max_range)
                .contains(&self.distance(cell, enemy.position))
        }) {
            let value = shot(enemy);
            if value > 0 {
                max_shot = max_shot.max(value);
                total_sum = total_sum.saturating_add(value);
            }
        }
        let extra_sum = total_sum.saturating_sub(max_shot);
        max_shot.saturating_add(extra_sum * EXTRA_TARGET_WEIGHT_PERCENT / 100)
    }

    /// 降ろす位置の評価: 射程内の最良の敵と追加の敵の価値から、その位置で受ける損害の価値を引く。
    /// 自軍都市の上ならターン開始時に修復（最大20HP）が効くため、受ける損害の実効リスクが相殺される。
    /// 味方スクリーンに守られている場合は全敵集中砲火の上限見積もりを割り引く。
    fn emplacement_value(&self, gun: &BoardUnit, cell: Cell) -> i64 {
        self.net_value(gun, cell, self.fire_value(gun, cell))
    }

    /// 射撃の価値 `fire_value` から、その位置で受ける損害の価値を引く（[`Self::emplacement_value`]）。
    fn net_value(&self, gun: &BoardUnit, cell: Cell, fire_value: i64) -> i64 {
        if fire_value <= 0 {
            return 0;
        }

        let gun_hp = gun.health.unwrap_or(100).max(1);
        let damage_hp = self.threat.damage_hp(gun, cell);
        // 1ターンで撃破される位置は危険なため負値で棄却する
        if damage_hp >= gun_hp {
            return -1;
        }

        let net_damage_hp = if self.on_own_property(cell) {
            damage_hp.saturating_sub(20)
        } else {
            damage_hp
        };
        let raw_risk = i64::from(net_damage_hp) * i64::from(gun.stats.cost) / 100;
        // 味方スクリーンがある場合は全敵集中砲火の上限見積もりリスクを割り引く
        let risk = if self.screened(cell) {
            raw_risk * SCREENED_RISK_WEIGHT_PERCENT / 100
        } else {
            raw_risk
        };
        fire_value.saturating_sub(risk)
    }

    /// 自軍の盾の後ろか。最も近い敵との間に、その敵へより近い自軍の直接攻撃部隊がいる。
    fn screened(&self, cell: Cell) -> bool {
        let Some(enemy) = self.enemies().min_by_key(|enemy| {
            (
                self.distance(cell, enemy.position),
                enemy.position.y,
                enemy.position.x,
            )
        }) else {
            return false;
        };
        let reach = self.distance(cell, enemy.position);
        self.own().any(|unit| {
            unit.stats.min_range <= 1
                && !crate::ai::v4::rolling_plan::is_non_combat_transport(&unit.stats)
                && self.distance(cell, unit.position) < reach
                && self.board.map.distance(
                    unit.position.x,
                    unit.position.y,
                    enemy.position.x,
                    enemy.position.y,
                ) < reach
        })
    }

    /// 盤上に味方の直接戦闘部隊（非輸送専用ユニット。装甲車等の戦闘車両は含む）が存在するか。
    fn has_friendly_direct_screen(&self) -> bool {
        self.own().any(|unit| {
            unit.stats.min_range <= 1
                && !crate::ai::v4::rolling_plan::is_non_combat_transport(&unit.stats)
        })
    }

    /// 移動力1の砲台が居座ると後続の直接部隊を塞ぐ道路・橋マスか。
    fn is_corridor_tile(&self, cell: Cell) -> bool {
        matches!(
            self.board.map.get_terrain(cell.0, cell.1),
            Some(Terrain::Road | Terrain::Bridge)
        )
    }

    /// 橋マス、または輸送車にとっての行き止まりの入口か。移動力の低い砲台が居座ると、
    /// 1 本道の進軍路（橋）や、占領役だけが先へ進める通り道（入口）を永久封鎖するため降車先から除外する。
    fn on_bridge(&self, cell: Cell) -> bool {
        self.board.map.get_terrain(cell.0, cell.1) == Some(Terrain::Bridge)
            || self
                .dead_end_mouths
                .is_some_and(|mouths| mouths.contains(&cell))
    }

    /// 砲台を守る味方の直接部隊が存在するか、または敵の脅威が届かない・軽微な位置か。
    /// 1ターンで撃破される位置（damage_hp >= gun_hp）はスクリーンがあっても禁止する。
    /// 味方の直接戦闘部隊が存在する場合、交戦圏内（射程+HOLD_MARGIN以内）では
    /// 被弾0であっても味方スクリーンより前の最前面への布陣を禁止する。
    fn can_safely_emplace(&self, gun: &BoardUnit, cell: Cell) -> bool {
        let Some(nearest_enemy_dist) = self
            .enemies()
            .map(|enemy| self.distance(cell, enemy.position))
            .min()
        else {
            return true;
        };
        let gun_hp = gun.health.unwrap_or(100).max(1);
        let damage_hp = self.threat.damage_hp(gun, cell);
        // 1ターンで撃破される位置は味方スクリーンがあっても禁止する
        if damage_hp >= gun_hp {
            return false;
        }
        // 味方の直接部隊が存在し、交戦圏内に敵がいる場合は味方の盾の後ろを必須とする
        if self.has_friendly_direct_screen()
            && nearest_enemy_dist <= gun.stats.max_range.saturating_add(HOLD_MARGIN)
        {
            return self.screened(cell);
        }
        // 被弾ゼロ、または現在HPの35%未満の軽微な被弾であればスクリーン無しでも布陣を許可する
        if damage_hp == 0
            || damage_hp.saturating_mul(100) < gun_hp.saturating_mul(GUN_LIGHT_THREAT_PERCENT)
        {
            return true;
        }
        // それ以上の被弾がある場合は前方に味方直接部隊の盾（スクリーン）を必須とする
        self.screened(cell)
    }

    /// 降ろすマスごとに、隣のマスへ `origin` から輸送車が `turns` 手番以内に着く最小の移動コスト
    /// （今の手番にそこへ止まれるかは問わない）。
    fn drop_costs(&self, carrier: &BoardUnit, origin: Cell, turns: u32) -> HashMap<Cell, u32> {
        let reach = calculate_reachable_tile_costs(
            &self.board.map,
            self.occupancy,
            origin,
            carrier.stats.movement_type,
            carrier.stats.max_movement.saturating_mul(turns),
            carrier.stats.max_fuel,
            self.board.player,
            carrier.stats.unit_type,
            &self.board.registry,
        );
        let mut drop_cost = HashMap::<Cell, u32>::default();
        for (stop, cost) in &reach {
            for cell in self.board.map.get_adjacent(stop.0, stop.1) {
                let entry = drop_cost.entry(cell).or_insert(u32::MAX);
                *entry = (*entry).min(*cost);
            }
        }
        drop_cost
    }

    /// `origin` から輸送車で `turns` 手番以内に運べる陣地と、その評価（[`Self::site_value`]）・
    /// 輸送車の移動コスト。陣地は、盾の後ろにあり、評価が正で、降ろした後に乗り直せる空きマス。
    /// 輸送車の運べる範囲は、自軍の補給輸送車の足（移動種別・移動力）で測る。
    fn sites(&self, gun: &BoardUnit, origin: Cell, turns: u32) -> Vec<(Cell, i64, u32)> {
        let Some(carrier) = self.own().find(|unit| is_artillery_carrier(&unit.stats)) else {
            return Vec::new();
        };
        let drop_cost = self.drop_costs(carrier, origin, turns);
        let current = Self::cell(gun.position);
        let left = self.hp_left_by_other_guns(gun);
        let mut sites = drop_cost
            .into_iter()
            .filter(|(cell, _)| self.is_site_cell(gun, *cell, current))
            .filter_map(|(cell, cost)| {
                let value = self.site_value(gun, cell, &left);
                (value > 0).then_some((cell, value, cost))
            })
            .collect::<Vec<_>>();
        sites.sort_by_key(|(cell, ..)| *cell);
        sites
    }

    /// 陣地にできるマスか: 降ろせる空きマスで、据えても撃破されず、受け持ちの範囲か前線の側面
    /// （[`Self::in_site_area`]）にある。
    fn is_site_cell(&self, gun: &BoardUnit, cell: Cell, current: Cell) -> bool {
        self.free_drop_cell(gun, cell, current)
            && self.can_safely_emplace(gun, cell)
            && self.in_site_area(gun, cell)
    }

    /// 砲台を降ろせる地形のマスか。空きマスで、砲台が通れ、降ろした後に乗り直せ、受け持ちの
    /// 範囲に入り、自軍の生産施設・未所有の拠点・修理用に空ける都市の上ではない。
    /// 敵の脅威や射撃価値は見ない（それは据え付ける時点の判断）。
    fn droppable_cell(&self, gun: &BoardUnit, cell: Cell, current: Cell) -> bool {
        self.free_drop_cell(gun, cell, current) && self.in_zone(gun, cell)
    }

    /// 受け持ちの範囲を問わない [`Self::droppable_cell`]。
    fn free_drop_cell(&self, gun: &BoardUnit, cell: Cell, current: Cell) -> bool {
        (cell == current || !self.occupancy.contains_key(&cell))
            && self.passable(&gun.stats, cell)
            && self.reboardable(gun, cell)
            && !self.on_own_facility(cell)
            && !self.on_bridge(cell)
            && !self.on_unowned_property(cell)
            && !self.is_city_reserved_for_repair(cell, gun)
    }

    /// 陣地が無いときの行き先: 輸送車が `turns` 手番以内に着ける、受け持ちの範囲の降車マスのうち
    /// 最も早く着けるマス。要衝のマスそのものへ向かうと、要衝の周りの敵の影響で道が切れ、
    /// 直線距離で代用して行き止まりへ引き込まれる。輸送車の現在地から広げた経路なら、
    /// 輸送車自身の移動規則（敵のZOC・占有）がそのまま働く。
    fn zone_entry_site(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
        origin: Cell,
        turns: u32,
    ) -> Option<Cell> {
        let drop_cost = self.drop_costs(carrier, origin, turns);
        let current = Self::cell(gun.position);
        drop_cost
            .into_iter()
            .filter(|(cell, _)| self.droppable_cell(gun, *cell, current))
            .min_by_key(|(cell, cost)| (*cost, *cell))
            .map(|(cell, _)| cell)
    }

    /// 陣地へ着いて降ろせるまでに要る、その手番より後の手番数（その手番のうちに降ろせれば0）。
    /// `cost` は輸送車が降ろすマスの隣へ着くまでの移動コスト。
    fn turns_to_drop(carrier: &BoardUnit, cost: u32) -> u32 {
        cost.saturating_sub(1) / carrier.stats.max_movement.max(1)
    }

    /// 陣地の、着くまでの手番で割り引いた評価: 評価 ÷（着くまでの手番数＋1）。
    /// 遠くても中戦車・重自走砲の集まる陣地は、近いだけで弱った敵1体しか撃てない陣地に勝つ。
    fn discounted_value(value: i64, turns: u32) -> i64 {
        value / (i64::from(turns) + 1)
    }

    /// `turns` 手番以内に運べる陣地のうち、着くまでの手番で割り引いた評価が最も大きいマスと
    /// その割り引いた評価。陣地は [`Self::sites`] と同じく盾の後ろに限るので、前衛がまだ前に
    /// 出ていない序盤は遠くの陣地が候補に入らず、前線が押し上がると前の陣地が候補に入る。
    /// `lead` は、輸送車が動き出す前に掛かる手番数（積んだばかりなら、動けるのは次の手番からなので1）。
    fn best_site_by_time(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
        origin: Cell,
        turns: u32,
        lead: u32,
    ) -> Option<(Cell, i64)> {
        self.sites(gun, origin, turns)
            .into_iter()
            .filter_map(|(cell, value, cost)| {
                let turns = Self::turns_to_drop(carrier, cost);
                // 次の手番以降に着く陣地は、自軍の盾の後ろにあるときだけ目指す。盾の無いまま
                // 遠くへ運ぶと、着く前後に敵に詰められて砲台と輸送車を失う（序盤に多い）。
                (turns + lead == 0 || self.screened(cell))
                    .then(|| (cell, Self::discounted_value(value, turns + lead), cost))
            })
            .max_by_key(|(cell, score, cost)| (*score, Reverse(*cost), Reverse(*cell)))
            .map(|(cell, score, _)| (cell, score))
    }

    /// 目的地からの道のりを求める。
    fn travel_costs(&self, carrier: &BoardUnit, goal: Cell) -> HashMap<Cell, u32> {
        travel_costs(self.board, self.occupancy, carrier, goal)
    }

    /// 前線の都市: 敵に最も近い自軍の都市（降ろした後に乗り直せる都市に限る）。撃てる敵が
    /// まだ射程に来ていなくても、砲台をここへ据えておけば、敵が寄ってきたときに補給を
    /// 受けながら撃ち続けられる。
    fn frontline_city(&self, gun: &BoardUnit) -> Option<GridPosition> {
        self.board
            .properties
            .iter()
            .filter(|property| {
                property.owner == Some(self.board.player)
                    && property.terrain == Terrain::City
                    && self.reboardable(gun, Self::cell(property.position))
            })
            .filter_map(|property| {
                let nearest = self
                    .enemies()
                    .map(|enemy| self.distance(Self::cell(property.position), enemy.position))
                    .min()?;
                Some((nearest, property.position))
            })
            .min_by_key(|(nearest, position)| (*nearest, position.y, position.x))
            .map(|(_, position)| position)
    }

    /// 自軍の拠点（補給と修理が効く）の上か。
    fn on_own_property(&self, cell: Cell) -> bool {
        self.board.properties.iter().any(|property| {
            property.owner == Some(self.board.player) && Self::cell(property.position) == cell
        })
    }

    /// 部隊が止まれるセル（現在地か空きセル）。輸送車は、行き止まりの入口（占領役の通り道）には止まらない。
    fn stops(&self, unit: &BoardUnit) -> Vec<Cell> {
        let mut cells = stops(self.board, self.occupancy, unit);
        if is_artillery_carrier(&unit.stats)
            && let Some(mouths) = self.dead_end_mouths
        {
            cells.retain(|cell| !mouths.contains(cell));
        }
        cells
    }

    fn passable(&self, stats: &UnitStats, cell: Cell) -> bool {
        self.board
            .map
            .get_terrain(cell.0, cell.1)
            .is_some_and(|terrain| {
                terrain != Terrain::Sea
                    && get_valid_movement_cost(&self.board.registry, stats.movement_type, terrain)
                        .is_some()
            })
    }

    /// 自軍の生産施設の上か（砲台が据わると、その施設で生産できなくなる）。
    /// 都市・工場は自軍の首都から生産範囲（[`PRODUCTION_RANGE`]）の内側でだけ生産できるので、
    /// 範囲の外の都市は生産施設に数えない（人間は範囲の外の都市へ砲台をよく据えていた。
    /// 都市の上なら手番の初めに修理・補給が効く）。
    ///
    /// [`PRODUCTION_RANGE`]: crate::systems::production::PRODUCTION_RANGE
    fn on_own_facility(&self, cell: Cell) -> bool {
        let own = |property: &&crate::ai::context::board::BoardProperty| {
            property.owner == Some(self.board.player)
        };
        let capitals = self
            .board
            .properties
            .iter()
            .filter(own)
            .filter(|property| property.terrain == Terrain::Capital)
            .map(|property| property.position)
            .collect::<Vec<_>>();
        self.board.properties.iter().filter(own).any(|property| {
            Self::cell(property.position) == cell
                && self
                    .board
                    .registry
                    .is_production_facility(property.terrain.as_str())
                && crate::systems::production::is_within_production_range(
                    &capitals,
                    cell.0,
                    cell.1,
                    self.board.map.topology,
                )
        })
    }

    /// 砲台を積んだ輸送車が、行き先まで `remaining` の移動が残るマス `stop` に止まる遅れ
    /// （小さいほど良い）。
    ///
    /// 前が味方で詰まっていると、最も近いマスとして同じ工場を選び続け、その施設の生産が止まり
    /// 続ける。動かずに居続けることは避けるが、進む途中に止まるのは避けない（手前で止まると
    /// 砲台の到着が遅れる）。
    fn stop_delay(&self, carrier: &BoardUnit, stop: Cell, remaining: u32) -> StopDelay {
        let stays = stop == Self::cell(carrier.position);
        (stays && self.on_own_facility(stop), remaining)
    }

    /// 未所有の物件（敵または中立の都市・拠点など）の上か。
    /// 砲台は占領能力を持たないため、未所有物件へ降ろすと歩兵の占領を妨害してしまう。
    fn on_unowned_property(&self, cell: Cell) -> bool {
        self.board.properties.iter().any(|property| {
            property.owner != Some(self.board.player) && Self::cell(property.position) == cell
        })
    }

    /// 進軍路に割り当てた砲台が、受け持ちの範囲の外に据わっているか（撃てる敵が居ても運ぶ）。
    fn out_of_zone(&self, gun: &BoardUnit) -> bool {
        gun.is_deployed() && !self.in_zone(gun, Self::cell(gun.position))
    }

    /// 受け持ちの範囲の外として、撃たずに範囲へ運び直す砲台か。前衛の足元の運搬（`foot_plan`）では、
    /// 射程に敵が居る砲台は範囲の外でもその場で撃つ（前線は手番の途中でも動くので、撃てるのに
    /// 乗せて運び去らない）。
    fn leaves_zone(&self, gun: &BoardUnit) -> bool {
        self.out_of_zone(gun) && self.best_shot(gun, Self::cell(gun.position)).is_none()
    }

    /// 砲台をそのマスへ降ろしても、後で隣の輸送車へ乗り直せるか（隣に砲台の通れるマスがある）。
    fn reboardable(&self, gun: &BoardUnit, cell: Cell) -> bool {
        self.board
            .map
            .get_adjacent(cell.0, cell.1)
            .into_iter()
            .any(|neighbor| self.passable(&gun.stats, neighbor))
    }

    /// そのセルが自軍都市であり、かつ周囲の味方直接戦闘部隊の回復のために空けておくべきか。
    /// 都市の周囲（距離 2 以内）に消耗（HP <= 75）して回復を必要としている味方直接部隊が居る場合、
    /// その部隊の回復を阻害しないよう都市を空けておく。
    fn is_city_reserved_for_repair(&self, cell: Cell, gun: &BoardUnit) -> bool {
        if !self.on_own_property(cell) {
            return false;
        }
        let gun_needs_service = gun.health.is_some_and(|h| h < 100)
            || gun.ammo.is_some_and(|(curr, _)| curr <= 3)
            || needs_refueling(gun.fuel, gun.stats.max_fuel);
        if gun_needs_service {
            return false;
        }
        self.own().any(|unit| {
            unit.entity != gun.entity
                && !is_ferried_gun(&unit.stats)
                && !is_artillery_carrier(&unit.stats)
                && unit.health.is_some_and(|h| h <= 75)
                && self.distance(cell, unit.position) <= 2
        })
    }

    fn has_room(&self, carrier: &BoardUnit) -> bool {
        carrier
            .cargo
            .is_some_and(|cargo| cargo.max > 0 && cargo.loaded < cargo.max)
            && !self.cargo_of.contains_key(&carrier.entity)
    }

    /// 交戦中の砲台（射程のすぐ外までに敵が居る）の付き添い（補給役）の補給輸送車。砲台の隣に
    /// 居る空の補給輸送車のうち、砲台が乗り込めるマスに居るもの（無ければEntityの小さいもの）を
    /// 1両だけ選ぶ。補給は1両で足り、2両目は他の砲台を迎えに行ける。
    /// 付き添うのは弾の尽きた砲台だけ（補給は弾が尽きてから。[`Self::supply`]）。弾の残る砲台の
    /// 隣の輸送車は、後方の砲台を迎えに行ける。弾が尽きた砲台は、隣の輸送車から補給を受けるか、
    /// 迎えを呼んで積まれ、前へ運ばれる。
    fn tender_of(&self, gun: &BoardUnit) -> Option<Entity> {
        if !is_ferried_gun(&gun.stats)
            || !gun.is_deployed()
            || Self::has_ammo(gun)
            || !self.enemy_near(gun)
            || self.leaves_zone(gun)
        {
            return None;
        }
        self.own()
            .filter(|carrier| {
                is_artillery_carrier(&carrier.stats)
                    && carrier.stats.can_supply
                    && self.has_room(carrier)
                    && self.distance(Self::cell(carrier.position), gun.position) == 1
            })
            .min_by_key(|carrier| {
                (
                    !self.boardable_from(gun, Self::cell(carrier.position)),
                    carrier.entity,
                )
            })
            .map(|carrier| carrier.entity)
    }

    /// 交戦中の砲台の付き添いに選ばれた補給輸送車か（[`Self::tender_of`]）。
    /// 補給のために砲台のそばへ残し、後方の砲台を迎えに行かせない。
    fn tends_engaged_gun(&self, carrier: &BoardUnit) -> bool {
        is_artillery_carrier(&carrier.stats)
            && self
                .own()
                .any(|gun| self.tender_of(gun) == Some(carrier.entity))
    }

    /// 砲台を搭載している補給輸送車か。
    fn carries_ferried_gun(&self, carrier: &BoardUnit) -> bool {
        is_artillery_carrier(&carrier.stats)
            && self
                .cargo_of
                .get(&carrier.entity)
                .and_then(|entity| self.unit(*entity))
                .is_some_and(|gun| is_ferried_gun(&gun.stats))
    }

    /// 0. 補給輸送車は、隣の弾が尽きたか燃料が減った砲台へ、砲台が撃つ・乗る前に補給する。補給は
    ///    対象が未行動のときだけ効き、補給された砲台はその手番にまだ撃てる・乗れる。
    ///    弾は尽きるまで補給しない。1発ごとに補給すると輸送車が砲台の隣に張り付き、後方の砲台を
    ///    迎えに行けず、回廊を塞ぎ続ける（map_20 seed 12 の T21〜T27。人間は 122 発に補給 12 回）。
    ///    燃料1の砲台は1歩動くと燃料が尽き、輸送車へ乗り込む1歩も踏めなくなるので、
    ///    燃料を戻してから乗せる。
    fn supply(&self) -> Option<(Entity, AiCommand)> {
        self.own()
            .filter(|carrier| {
                is_artillery_carrier(&carrier.stats)
                    && carrier.stats.can_supply
                    && self.has_room(carrier)
                    && self.can_act(carrier)
            })
            .find_map(|carrier| {
                let gun = self
                    .own()
                    .filter(|gun| {
                        is_ferried_gun(&gun.stats)
                            && self.can_act(gun)
                            && self.distance(Self::cell(carrier.position), gun.position) == 1
                            && (!Self::has_ammo(gun)
                                || gun.fuel.is_some_and(|fuel| fuel < gun.stats.max_fuel))
                    })
                    .min_by_key(|gun| {
                        (
                            gun.fuel.unwrap_or(gun.stats.max_fuel),
                            gun.ammo.map_or(0, |(primary, _)| primary),
                            gun.entity,
                        )
                    })?;
                Some((
                    carrier.entity,
                    AiCommand::Supply {
                        target_pos: carrier.position,
                        target_entity: gun.entity,
                    },
                ))
            })
    }

    /// 指定セルがユニット自身の補給を受けられる自軍拠点か。
    fn on_own_resupply_base(&self, unit: &BoardUnit, cell: Cell) -> bool {
        self.board.properties.iter().any(|property| {
            property.position.x == cell.0
                && property.position.y == cell.1
                && property.owner == Some(self.board.player)
                && crate::systems::turn_management::can_resupply_on_terrain(
                    &self.board.registry,
                    unit.stats.unit_type,
                    property.terrain,
                )
        })
    }

    /// 0.5. 燃料が 1 手番分未満になった自軍の補給輸送車が動く前に、別の自軍補給輸送車が補給する。
    ///      砲台任務を持つ輸送車は現在地を変えずに届くときだけ補給し、余力車両は移動してでも補給する。
    fn supply_low_fuel_carrier(&self) -> Option<(Entity, AiCommand)> {
        let mut recipients = self
            .own()
            .filter(|unit| {
                is_artillery_carrier(&unit.stats)
                    && self.can_act(unit)
                    && unit.fuel.is_some_and(|fuel| fuel < unit.stats.max_movement)
                    && !self.on_own_resupply_base(unit, Self::cell(unit.position))
            })
            .collect::<Vec<_>>();
        recipients.sort_by_key(|unit| (unit.fuel.unwrap_or(0), unit.entity));
        if recipients.is_empty() {
            return None;
        }
        let roles = self.carrier_roles();
        for recipient in recipients {
            for supplier in self.own().filter(|unit| {
                is_artillery_carrier(&unit.stats)
                    && unit.stats.can_supply
                    && self.can_act(unit)
                    && !self.moved.contains(&unit.entity)
                    && unit.entity != recipient.entity
            }) {
                if roles.contains_key(&supplier.entity) {
                    if self.distance(Self::cell(supplier.position), recipient.position) == 1 {
                        return Some((
                            supplier.entity,
                            AiCommand::Supply {
                                target_pos: supplier.position,
                                target_entity: recipient.entity,
                            },
                        ));
                    }
                    continue;
                }
                let hp = supplier.health.unwrap_or(100).max(1);
                if let Some((stop, _)) = self
                    .stops(supplier)
                    .into_iter()
                    .filter(|stop| self.distance(*stop, recipient.position) == 1)
                    .filter_map(|stop| {
                        let threat_hp = self.threat.damage_hp(supplier, stop);
                        (threat_hp < hp).then_some((stop, threat_hp))
                    })
                    .min_by_key(|(stop, threat_hp)| (*threat_hp, *stop))
                {
                    return Some((
                        supplier.entity,
                        AiCommand::Supply {
                            target_pos: GridPosition {
                                x: stop.0,
                                y: stop.1,
                            },
                            target_entity: recipient.entity,
                        },
                    ));
                }
            }
        }
        None
    }

    /// 1.5. 砲台運搬の補給輸送車が最寄りの安全な自軍補給拠点へ戻れるギリギリの燃料になったら、
    ///      味方都市などの補給拠点へ立ち寄って給油する。
    fn refuel_carrier(&self) -> Option<(Entity, AiCommand)> {
        for carrier in self.own().filter(|unit| {
            is_artillery_carrier(&unit.stats)
                && self.can_act(unit)
                && !self.moved.contains(&unit.entity)
                && unit
                    .fuel
                    .is_some_and(|fuel| fuel > 0 && fuel <= unit.stats.max_fuel / 2)
        }) {
            let fuel = carrier.fuel?;
            let current = Self::cell(carrier.position);
            if self.on_own_resupply_base(carrier, current) {
                if fuel < carrier.stats.max_movement {
                    return Some((
                        carrier.entity,
                        AiCommand::Wait {
                            target_pos: carrier.position,
                        },
                    ));
                }
                continue;
            }
            let hp = carrier.health.unwrap_or(100).max(1);
            let within_fuel = calculate_reachable_tile_costs_and_fuel(
                &self.board.map,
                self.occupancy,
                current,
                carrier.stats.movement_type,
                u32::MAX,
                fuel,
                carrier.owner,
                carrier.stats.unit_type,
                &self.board.registry,
            );
            let Some((best_base, base_fuel)) = self
                .board
                .properties
                .iter()
                .filter(|property| {
                    property.owner == Some(self.board.player)
                        && crate::systems::turn_management::can_resupply_on_terrain(
                            &self.board.registry,
                            carrier.stats.unit_type,
                            property.terrain,
                        )
                })
                .filter_map(|property| {
                    let pos = (property.position.x, property.position.y);
                    if pos != current && self.occupancy.contains_key(&pos) {
                        return None;
                    }
                    let (base_cost, base_fuel) = within_fuel.get(&pos).copied()?;
                    let threat_hp = self.threat.damage_hp(carrier, pos);
                    (threat_hp < hp).then_some((
                        (
                            base_fuel,
                            base_cost,
                            self.on_own_facility(pos),
                            threat_hp,
                            pos,
                        ),
                        pos,
                        base_fuel,
                    ))
                })
                .min_by_key(|(key, _, _)| *key)
                .map(|(_, pos, base_fuel)| (pos, base_fuel))
            else {
                continue;
            };
            if fuel > base_fuel.saturating_add(carrier.stats.max_movement) {
                continue;
            }
            let step_costs = calculate_reachable_tile_costs_and_fuel(
                &self.board.map,
                self.occupancy,
                current,
                carrier.stats.movement_type,
                carrier.stats.max_movement,
                fuel,
                carrier.owner,
                carrier.stats.unit_type,
                &self.board.registry,
            );
            if step_costs.contains_key(&best_base) {
                return Some((
                    carrier.entity,
                    AiCommand::Wait {
                        target_pos: GridPosition {
                            x: best_base.0,
                            y: best_base.1,
                        },
                    },
                ));
            }
            let costs = calculate_reachable_tile_costs_and_fuel(
                &self.board.map,
                self.occupancy,
                best_base,
                carrier.stats.movement_type,
                carrier
                    .stats
                    .max_movement
                    .saturating_mul(FAR_SITE_SEARCH_TURNS.saturating_mul(4)),
                u32::MAX,
                self.board.player,
                carrier.stats.unit_type,
                &self.board.registry,
            );
            let Some(&(previous_cost, _)) = costs.get(&current) else {
                continue;
            };
            if let Some(cell) = step_costs
                .into_iter()
                .filter(|(cell, _)| *cell != current && !self.occupancy.contains_key(cell))
                .filter_map(|(cell, (_, step_fuel))| {
                    let (cost, route_fuel) = costs.get(&cell).copied()?;
                    let threat_hp = self.threat.damage_hp(carrier, cell);
                    (threat_hp < hp
                        && cost < previous_cost
                        && step_fuel.saturating_add(route_fuel) <= fuel)
                        .then_some(((cost, threat_hp, cell), cell))
                })
                .min_by_key(|(key, _)| *key)
                .map(|(_, cell)| cell)
            {
                return Some((
                    carrier.entity,
                    AiCommand::Wait {
                        target_pos: GridPosition {
                            x: cell.0,
                            y: cell.1,
                        },
                    },
                ));
            }
        }
        None
    }

    /// 撃つ前に補給を受けられる間接部隊か。運搬と前線補給が補給する条件に合わせる。
    /// - 砲台: 弾が尽きたか燃料が減っていて、隣に空きのある未行動の補給輸送車が居る（[`Self::supply`]）。
    /// - ほかの間接部隊: 補給の必要（[`supply_need`]）があり、何も積んでいない未行動の補給輸送車が
    ///   隣に居るか、この手番に隣のマスへ来られる（前線補給の派遣）。
    fn awaits_supply_before_firing(&self, unit: &BoardUnit) -> bool {
        if unit.stats.min_range <= 1 || !unit.is_deployed() || !self.can_act(unit) {
            return false;
        }
        let at = Self::cell(unit.position);
        if is_ferried_gun(&unit.stats) {
            let needs =
                !Self::has_ammo(unit) || unit.fuel.is_some_and(|fuel| fuel < unit.stats.max_fuel);
            return needs
                && self.own().any(|carrier| {
                    is_artillery_carrier(&carrier.stats)
                        && carrier.stats.can_supply
                        && self.has_room(carrier)
                        && self.can_act(carrier)
                        && self.distance(Self::cell(carrier.position), unit.position) == 1
                });
        }
        if supply_need(&unit.stats, unit.fuel, unit.ammo).is_none() {
            return false;
        }
        self.own().any(|truck| {
            is_artillery_carrier(&truck.stats)
                && truck.stats.can_supply
                && truck.is_deployed()
                && self.can_act(truck)
                && truck.fuel.is_some_and(|fuel| fuel > 0)
                && truck.cargo.is_none_or(|cargo| cargo.loaded == 0)
                && (self.distance(Self::cell(truck.position), unit.position) == 1
                    || self
                        .stops(truck)
                        .into_iter()
                        .any(|cell| self.distance(cell, unit.position) == 1 && cell != at))
        })
    }

    /// 1. 射程に敵が居る砲台は、動かずに最も価値の高い敵を撃つ。
    fn fire(&self) -> Option<(Entity, AiCommand)> {
        self.own()
            .filter(|gun| {
                is_ferried_gun(&gun.stats)
                    && self.can_act(gun)
                    && !self.moved.contains(&gun.entity)
                    && gun
                        .ammo
                        .is_none_or(|(primary, _)| primary > 0 || gun.stats.max_ammo1 == 0)
                    && !self.leaves_zone(gun)
                    && !self.ferry_outweighs_fire(gun)
            })
            .find_map(|gun| {
                let (enemy, _) = self.best_shot(gun, Self::cell(gun.position))?;
                Some((
                    gun.entity,
                    AiCommand::Attack {
                        target_pos: gun.position,
                        target_entity: enemy.entity,
                    },
                ))
            })
    }

    /// 範囲の中心から、最寄りの敵と最寄りの自軍直接部隊までの距離（診断用）。
    fn zone_context(&self, zone: Option<GridPosition>) -> String {
        let Some(point) = zone else {
            return "zone_enemy=- zone_front=-".to_owned();
        };
        let center = Self::cell(point);
        let enemy = self
            .enemies()
            .map(|enemy| self.distance(center, enemy.position))
            .min();
        let front = self
            .own()
            .filter(|unit| {
                unit.stats.min_range <= 1
                    && !crate::ai::v4::rolling_plan::is_non_combat_transport(&unit.stats)
            })
            .map(|unit| self.distance(center, unit.position))
            .min();
        let show = |value: Option<u32>| value.map_or("-".to_owned(), |v| v.to_string());
        format!("zone_enemy={} zone_front={}", show(enemy), show(front))
    }

    /// 降車候補マスが落ちる最初の理由（診断用）。判定順は `deliver_one` と同じ。
    fn drop_rejection(
        &self,
        gun: &BoardUnit,
        cell: Cell,
        current: Cell,
        left: &HashMap<Entity, u32>,
    ) -> DropRejection {
        if cell != current && self.occupancy.contains_key(&cell) {
            DropRejection::Occupied
        } else if !self.passable(&gun.stats, cell) {
            DropRejection::Impassable
        } else if !self.reboardable(gun, cell) {
            DropRejection::NotReboardable
        } else if !self.in_site_area(gun, cell) {
            DropRejection::OutOfZone
        } else if self.on_own_facility(cell) {
            DropRejection::OnFacility
        } else if self.on_unowned_property(cell) {
            DropRejection::OnUnownedProperty
        } else if self.is_city_reserved_for_repair(cell, gun) {
            DropRejection::ReservedForRepair
        } else if !self.can_safely_emplace(gun, cell) {
            DropRejection::NoScreen
        } else if self.site_value(gun, cell, left) <= 0 {
            DropRejection::NoValue
        } else {
            DropRejection::Accepted
        }
    }

    /// 2. 砲台を載せた補給輸送車を、撃てる位置の隣まで運んで降ろす。
    fn deliver(&self) -> Option<(Entity, AiCommand)> {
        for carrier in self
            .own()
            .filter(|unit| is_artillery_carrier(&unit.stats) && self.can_act(unit))
        {
            let Some(gun) = self
                .cargo_of
                .get(&carrier.entity)
                .and_then(|entity| self.unit(*entity))
                .filter(|gun| is_ferried_gun(&gun.stats))
            else {
                continue;
            };
            // 今手番に載せた砲台は降ろせない。
            if gun.action_completed != Some(false) {
                continue;
            }
            if let Some(command) = self.deliver_one(carrier, gun) {
                return Some((carrier.entity, command));
            }
        }
        None
    }

    /// 砲台をそのマスに降ろして据えてよいか（空いていて、入れて、また積めて、受け持ちの範囲で、
    /// 自軍の生産施設・未占領の拠点・修理待ちの都市でなく、据えても撃破されない）。
    /// `current` は輸送車の今のマス（輸送車が動けば空く）。
    fn can_emplace_at(&self, gun: &BoardUnit, cell: Cell, current: Cell) -> bool {
        self.droppable_cell(gun, cell, current) && self.can_safely_emplace(gun, cell)
    }

    fn deliver_one(&self, carrier: &BoardUnit, gun: &BoardUnit) -> Option<AiCommand> {
        let current = Self::cell(carrier.position);
        // 向かう先: 着くまでの手番で割り引いた評価が最も大きい陣地。
        let site = self.best_site_by_time(carrier, gun, current, FAR_SITE_SEARCH_TURNS, 0);
        // 前衛の足元を行き先にする運搬は、前線の帯の行き先が陣地に劣らないときに使う。前線が
        // 味方や地形で狭ければ、並んで待たせるより、ほかの向きから撃てる陣地へ散らす。
        // 前衛が居ないなどで判断しないときは従来の運び方。
        let beats_front = site.is_some_and(|(cell, score)| {
            !self.in_zone(gun, cell) && score > self.front_site_score(carrier, gun)
        });
        if beats_front {
            self.foot_plans.borrow_mut().remove(&carrier.entity);
        } else if let Some(decision) = self.deliver_by_foot_plan(carrier, gun) {
            return decision;
        }
        let fresh = !self.moved.contains(&carrier.entity);
        let stops = if fresh {
            self.stops(carrier)
        } else {
            vec![current]
        };
        let hp = carrier.health.unwrap_or(100).max(1);
        // (輸送車が撃破されない, 道路・橋上を避ける, 降ろす位置の評価, 輸送車の被弾が少ない, 座標)。
        type DropKey = (bool, bool, i64, Reverse<u32>, Reverse<(Cell, Cell)>);
        let mut best_drop: Option<DropKey> = None;
        // 降ろせない手番で、候補マスが落ちた理由の内訳を記録する診断（既定では無効）。
        let drop_diag = drop_diagnostics_enabled();
        let mut diag = DropRejections::default();
        // (撃破されない, 許容できる被弾以内, 味方スクリーンの後ろ, 前線に近い（[`Self::stop_delay`]）,
        // 被弾が少ない, 座標) が最大の移動先。
        // 即死しない軽微な被弾であれば前線への接近を優先し、過剰な停滞を防ぐ一方、
        // 味方の直接戦闘部隊を追い越して最前面へ飛び出すのを防ぐ。
        type MoveKey = (
            bool,
            bool,
            bool,
            Reverse<StopDelay>,
            Reverse<u32>,
            Reverse<Cell>,
        );
        let mut best_move: Option<MoveKey> = None;
        let has_screen = self.has_friendly_direct_screen() && self.enemies().next().is_some();
        // 陣地へ向かう。陣地が無ければ要衝へ、どれも無ければ前線の都市、都市も無ければ敵へ近づく。
        let left = self.hp_left_by_other_guns(gun);
        let destination = site
            .map(|(cell, _)| cell)
            // 範囲の入口は、まだ範囲の外に居るときだけの行き先。既に範囲の中なら入口は
            // 自分のすぐ隣になり、そこへ向かっても足踏みになる。要衝（下）へ向かう。
            .or_else(|| {
                if self.in_zone(gun, current) {
                    None
                } else {
                    self.zone_entry_site(carrier, gun, current, ZONE_ENTRY_TURNS)
                }
            })
            .or_else(|| self.post(gun).map(|post| Self::cell(post.point)));
        let frontline = self.frontline_city(gun);
        let travel = destination
            .or(frontline.map(Self::cell))
            .map(|goal| self.travel_costs(carrier, goal));
        let front = |cell: Cell| match (&travel, destination.or(frontline.map(Self::cell))) {
            (Some(costs), Some(goal)) => costs.get(&cell).copied().unwrap_or_else(|| {
                self.distance(
                    cell,
                    GridPosition {
                        x: goal.0,
                        y: goal.1,
                    },
                ) * 10
            }),
            _ => self
                .enemies()
                .map(|enemy| self.distance(cell, enemy.position))
                .min()
                .unwrap_or(u32::MAX),
        };
        for &stop in &stops {
            let threat_hp = self.threat.damage_hp(carrier, stop);
            let survives = threat_hp < hp;
            let acceptable_threat = threat_hp.saturating_mul(100)
                < hp.saturating_mul(CARRIER_ACCEPTABLE_THREAT_PERCENT);
            let in_front_zone = threat_hp > 0
                || self
                    .enemies()
                    .map(|enemy| self.distance(stop, enemy.position))
                    .min()
                    .is_some_and(|dist| dist <= gun.stats.max_range.saturating_add(HOLD_MARGIN));
            let behind_screen = !has_screen || !in_front_zone || self.screened(stop);
            let move_key = (
                survives,
                acceptable_threat,
                behind_screen,
                Reverse(self.stop_delay(carrier, stop, front(stop))),
                Reverse(threat_hp),
                Reverse(stop),
            );
            if best_move.is_none_or(|best| move_key > best) {
                best_move = Some(move_key);
            }
            for cell in self.board.map.get_adjacent(stop.0, stop.1) {
                if drop_diag {
                    diag.tally(self.drop_rejection(gun, cell, current, &left));
                }
                if !self.is_site_cell(gun, cell, current) {
                    continue;
                }
                let value = self.site_value(gun, cell, &left);
                if value <= 0 {
                    continue;
                }
                let key = (
                    survives,
                    !self.is_corridor_tile(cell),
                    value,
                    Reverse(threat_hp),
                    Reverse((stop, cell)),
                );
                if best_drop.is_none_or(|best| key > best) {
                    best_drop = Some(key);
                }
            }
        }
        if drop_diag && !matches!(best_drop, Some((true, ..))) {
            let post = self.post(gun);
            let (kind, zone) = (
                post.map_or("none", |post| post.label()),
                post.map(|post| post.point),
            );
            let subject = DropDiagSubject {
                player: self.board.player,
                carrier_id: carrier.entity.to_bits(),
                carrier: carrier.position,
                gun: gun.position,
                zone,
            };
            diag.report(&subject, kind, &self.zone_context(zone));
        }
        // この手番に降ろせる位置より、着くまでの手番で割り引いても評価の大きい陣地があれば、
        // 降ろさずにそこへ向かう（弱った敵1体を撃つだけの近い位置に据えて前進が止まるのを防ぐ）。
        // 既に動いた輸送車はもう進めないので、降ろせる位置があれば降ろす。
        let heading_to_site = fresh
            && site.is_some_and(|(_, score)| {
                best_drop.is_none_or(|(survives, _, value, ..)| !survives || value < score)
            });
        if let Some((true, _, value, _, Reverse((stop, cell)))) =
            best_drop.filter(|_| !heading_to_site)
        {
            if drop_diag {
                // 降ろす位置で撃てる最良の敵（兵種・位置・HP）と評価。手番の後半に他の部隊が
                // 倒す敵を当てにしていないかを、手番後の盤面と突き合わせて調べるための診断。
                let target = self.best_shot(gun, cell).map(|(enemy, _)| {
                    (
                        enemy.stats.unit_type,
                        enemy.position.x,
                        enemy.position.y,
                        enemy.health.unwrap_or(100),
                    )
                });
                eprintln!(
                    "FERRY-DROP-OK id={} at={:?} drop={:?} value={value} target={target:?} in_range={}",
                    carrier.entity.to_bits(),
                    current,
                    cell,
                    self.enemies()
                        .filter(|enemy| {
                            (gun.stats.min_range..=gun.stats.max_range)
                                .contains(&self.distance(cell, enemy.position))
                        })
                        .count(),
                );
            }
            return Some(AiCommand::Drop {
                transport_target_pos: GridPosition {
                    x: stop.0,
                    y: stop.1,
                },
                cargo_drop_pos: GridPosition {
                    x: cell.0,
                    y: cell.1,
                },
                cargo_entity: gun.entity,
            });
        }
        // 受け持ちの範囲まで来たのに撃てる位置が無ければ、範囲の中の盾の後ろ（味方より前に
        // 出ない）に据えて待つ。攻めの砲台は要衝から射程以内（距離<=3）まで前進してから据える。
        // ただし、味方スクリーンに守られた自軍都市（修復・自動補給拠点）に到達した場合は
        // 敵の接近を安全に待ち受けるため早期据え付けを許可する。
        // 向かう陣地があるときは、待つための据え付けはしない（陣地へ向かう）。
        if !heading_to_site && let Some(post) = self.post(gun) {
            let home = post.point;
            let attacking = post.advancing();
            let stops = if fresh {
                self.stops(carrier)
            } else {
                vec![current]
            };
            let wait = stops
                .into_iter()
                .filter(|stop| self.threat.damage_hp(carrier, *stop) < hp)
                .flat_map(|stop| {
                    self.board
                        .map
                        .get_adjacent(stop.0, stop.1)
                        .into_iter()
                        .map(move |cell| (stop, cell))
                })
                .filter(|(_, cell)| {
                    self.can_emplace_at(gun, *cell, current)
                        && (!attacking
                            || self.distance(*cell, home) <= 3
                            || self.on_own_property(*cell)
                            || !fresh)
                })
                .min_by_key(|(stop, cell)| {
                    let toward = if attacking {
                        self.distance(*cell, home)
                    } else {
                        self.enemies()
                            .map(|enemy| self.distance(*cell, enemy.position))
                            .min()
                            .unwrap_or_else(|| self.distance(*cell, home))
                    };
                    (
                        self.is_corridor_tile(*cell),
                        toward,
                        self.threat.damage_hp(carrier, *stop),
                        *stop,
                        *cell,
                    )
                });
            if let Some((stop, cell)) = wait {
                return Some(AiCommand::Drop {
                    transport_target_pos: GridPosition {
                        x: stop.0,
                        y: stop.1,
                    },
                    cargo_drop_pos: GridPosition {
                        x: cell.0,
                        y: cell.1,
                    },
                    cargo_entity: gun.entity,
                });
            }
        }
        // 前線の都市の隣まで来られるなら、味方の盾の後ろであることを厳格に確認して都市の上へ据える。
        if !heading_to_site && let Some(city) = frontline {
            let city_cell = Self::cell(city);
            let city_free = city_cell == current || !self.occupancy.contains_key(&city_cell);
            let stop = if fresh {
                self.stops(carrier)
            } else {
                vec![current]
            }
            .into_iter()
            .filter(|stop| {
                city_free
                    && *stop != city_cell
                    && self.distance(*stop, city) == 1
                    && self.passable(&gun.stats, city_cell)
                    && !self.is_city_reserved_for_repair(city_cell, gun)
                    && self.can_safely_emplace(gun, city_cell)
            })
            .max_by_key(|stop| {
                let threat_hp = self.threat.damage_hp(carrier, *stop);
                (threat_hp < hp, Reverse(threat_hp), Reverse(*stop))
            });
            if let Some(stop) = stop
                && self.threat.damage_hp(carrier, stop) < hp
            {
                return Some(AiCommand::Drop {
                    transport_target_pos: GridPosition {
                        x: stop.0,
                        y: stop.1,
                    },
                    cargo_drop_pos: city,
                    cargo_entity: gun.entity,
                });
            }
        }
        let (.., Reverse(stop)) = best_move?;
        if drop_diag && fresh {
            // 目標へ最も近い停止先（安全を無視）と、実際に選んだ停止先の脅威・近さを比べる。
            let closest = stops.iter().copied().min_by_key(|cell| front(*cell));
            let threat_at = |cell: Cell| self.threat.damage_hp(carrier, cell);
            // 行き先の陣地で撃つ予定の最良の敵（兵種・位置・HP）。
            let dest_target = destination.and_then(|cell| {
                self.best_shot(gun, cell).map(|(enemy, _)| {
                    (
                        enemy.stats.unit_type,
                        enemy.position.x,
                        enemy.position.y,
                        enemy.health.unwrap_or(100),
                    )
                })
            });
            eprintln!(
                "FERRY-MOVE-DIAG id={} hp={} dest={} dest_src={} dest_cell={:?} dest_target={dest_target:?} at={:?} to={:?} stops={} cur(threat={},front={}) chosen(threat={},front={}) closest(threat={},front={})",
                carrier.entity.to_bits(),
                hp,
                destination.is_some(),
                if site.is_some() {
                    "site"
                } else {
                    "route_or_guard"
                },
                destination,
                current,
                stop,
                stops.len(),
                threat_at(current),
                front(current),
                threat_at(stop),
                front(stop),
                closest.map_or(0, threat_at),
                closest.map_or(0, front),
            );
        }
        (fresh && stop != current).then_some(AiCommand::Wait {
            target_pos: GridPosition {
                x: stop.0,
                y: stop.1,
            },
        })
    }

    /// 運ぶべき砲台（未行動・未移動・燃料あり）: 受け持ちの範囲の外に居る砲台と、今の位置から
    /// 撃てる敵が居らず、他に撃てる場所がある砲台。射程のすぐ外に敵が居ても待たせない。
    /// 待っても敵が射程へ来るとは限らず、運べば次の手番から撃てる位置へ据えられる。
    fn idle_guns(&self) -> Vec<&BoardUnit> {
        self.own()
            .filter(|gun| {
                is_ferried_gun(&gun.stats)
                    && self.can_act(gun)
                    && !self.moved.contains(&gun.entity)
                    && gun.fuel.is_none_or(|fuel| fuel > 0)
                    && (self.leaves_zone(gun)
                        // 弾の尽きた砲台は、射程に敵が居てももう撃てない。補給か運搬のために
                        // 輸送車を呼ぶ（呼ばないと、交戦中と見なされたまま据わり続ける）。
                        || !Self::has_ammo(gun)
                        || (self.best_shot(gun, Self::cell(gun.position)).is_none()
                            && self.has_better_place(gun))
                        || self.ferry_outweighs_fire(gun))
            })
            .collect()
    }

    /// 主武器の弾が残っているか（弾を使わない武器なら常に真）。
    fn has_ammo(gun: &BoardUnit) -> bool {
        gun.ammo
            .is_none_or(|(primary, _)| primary > 0 || gun.stats.max_ammo1 == 0)
    }

    /// 弾の尽きた砲台が、射程に敵の居る位置で、隣の補給輸送車の補給を待つべきか。
    /// 補給は手番の初めの [`Self::supply`] で行われ、その手番のうちにその場で撃てる。
    /// 撃つ敵が居なければ待たずに積んで前へ運ぶ（撃ち尽くした砲台を前へ送る）。
    fn awaits_resupply(&self, gun: &BoardUnit) -> bool {
        !Self::has_ammo(gun)
            && self.best_shot(gun, Self::cell(gun.position)).is_some()
            && self.own().any(|carrier| {
                is_artillery_carrier(&carrier.stats)
                    && carrier.stats.can_supply
                    && self.has_room(carrier)
                    && self.distance(Self::cell(carrier.position), gun.position) == 1
            })
    }

    /// 撃てる敵の居ない砲台に、運んで撃てる場所、または前進すべき攻めの作戦目標があるか。
    fn has_better_place(&self, gun: &BoardUnit) -> bool {
        let current = Self::cell(gun.position);
        // 自軍の生産施設（工場・首都など）の上にいる砲台は、施設を空けて後続の生産を
        // 可能にするために絶対に運ぶ。
        if self.on_own_facility(current) {
            return true;
        }
        // 受け持ちの無い砲台は、従来は常に運ぶ（配分案が無い）。前衛の足元の運搬では敵が居ないときなので、
        // 撃てる陣地が無ければ運ばない。
        let Some(post) = self.post(gun) else {
            return self
                .sites(gun, current, FAR_SITE_SEARCH_TURNS)
                .iter()
                .any(|(cell, ..)| *cell != current);
        };
        // 4手番以内に今すぐ敵を撃てる陣地があるなら運ぶ。
        if self
            .sites(gun, current, FAR_SITE_SEARCH_TURNS)
            .iter()
            .any(|(cell, ..)| *cell != current)
        {
            return true;
        }
        // 攻めの砲台は、撃てる敵が居なくなっても要衝（進軍目標）が遠いなら前進のために運ぶ。
        // （守りの砲台は陣地で寄ってくる敵を待つため、前進運搬はしない。前線の受け持ちは範囲が前衛に
        // ついて動くので、範囲の外に出たときに運ぶ）
        if post.presses_to_point() && self.distance(current, post.point) > 2 {
            return true;
        }
        false
    }

    /// 撃てる敵が居る砲台でも、隣の輸送車へ今積んで運ぶ方が得か（撃たずに積む）。
    ///
    /// - 残る価値: 今の位置から撃てる射撃価値（[`Self::fire_value`]）。毎手番この価値で撃てる。
    /// - 運ぶ価値: 隣の輸送車で運べる陣地の評価を、着いて撃ち始めるまでの手番で割り引いた値
    ///   （[`Self::best_site_by_time`]。積んだ手番は輸送車が動けないので1手番多く割り引く）。
    ///
    /// 射程の端へ次々に入ってくる歩兵を撃ち続けて、前線の中戦車・重自走砲を撃てる陣地へ
    /// 運ばれないまま後方に釘付けになるのを防ぐ（map_20 seed 5 の T14〜T18）。人間は手番ごとに
    /// 「運ぶ価値 − 残る価値」の大きい砲台から積んでいた。運ぶ価値は割り引くので、今の位置の
    /// 2倍以上の価値の陣地が無ければ撃ち続ける（近くへ移すだけの運搬で撃てない手番を増やさない）。
    fn ferry_outweighs_fire(&self, gun: &BoardUnit) -> bool {
        if !is_ferried_gun(&gun.stats) || !gun.is_deployed() || !Self::has_ammo(gun) {
            return false;
        }
        let current = Self::cell(gun.position);
        if self.best_shot(gun, current).is_none() {
            return false;
        }
        let Some(carrier) = self
            .own()
            .filter(|carrier| {
                is_artillery_carrier(&carrier.stats)
                    && self.has_room(carrier)
                    && self.boardable_from(gun, Self::cell(carrier.position))
            })
            .min_by_key(|carrier| (carrier.position.y, carrier.position.x))
        else {
            return false;
        };
        // 残る価値は被弾の見込みを引かない。引くと、敵が寄ってきただけで価値が負になり、
        // 撃てる砲台を脅威から逃がす運搬（前進にならない）になる（map_20 seed 7）。
        let stay = self.fire_value(gun, current);
        let go = self
            .best_site_by_time(
                carrier,
                gun,
                Self::cell(carrier.position),
                FAR_SITE_SEARCH_TURNS,
                1,
            )
            .map_or(0, |(_, score)| score);
        if drop_diagnostics_enabled() {
            eprintln!(
                "FERRY-WEIGH gun={} at={current:?} stay={stay} go={go}",
                gun.entity.to_bits()
            );
        }
        go > stay
    }

    /// 砲台がそのセルへ1歩で乗り込めるか。
    fn boardable_from(&self, gun: &BoardUnit, cell: Cell) -> bool {
        self.distance(cell, gun.position) == 1 && self.passable(&gun.stats, cell)
    }

    /// 3a. 砲台の隣に居る未移動の空輸送車が、積載前に前線側へ一歩寄せられるなら先に移動する。
    ///
    /// 砲台を積んだ時点で輸送車は移動済みになりその手番に動けなくなるため、先に砲台を挟んで
    /// 前線側の隣接マスへ寄せてから同手番内に積み込むことで、次手番の展開を1ターン早める。
    fn pre_step_for_boarding(&self) -> Option<(Entity, AiCommand)> {
        for gun in self.idle_guns() {
            let already_has_moved_carrier = self.own().any(|carrier| {
                is_artillery_carrier(&carrier.stats)
                    && self.has_room(carrier)
                    && (!self.can_act(carrier) || self.moved.contains(&carrier.entity))
                    && self.boardable_from(gun, Self::cell(carrier.position))
            });
            if already_has_moved_carrier {
                continue;
            }
            let Some(dest) = self.post(gun).map(|post| post.point).or_else(|| {
                self.enemies()
                    .min_by_key(|enemy| {
                        (
                            self.distance(Self::cell(gun.position), enemy.position),
                            enemy.position.y,
                            enemy.position.x,
                        )
                    })
                    .map(|enemy| enemy.position)
            }) else {
                continue;
            };
            let mut candidates = self
                .own()
                .filter(|carrier| {
                    is_artillery_carrier(&carrier.stats)
                        && self.has_room(carrier)
                        && self.can_act(carrier)
                        && !self.moved.contains(&carrier.entity)
                        && self.boardable_from(gun, Self::cell(carrier.position))
                })
                .collect::<Vec<_>>();
            candidates.sort_by_key(|carrier| (carrier.position.y, carrier.position.x));
            for carrier in candidates {
                let current = Self::cell(carrier.position);
                let current_dist = self.distance(current, dest);
                let best_step = self
                    .stops(carrier)
                    .into_iter()
                    .filter(|&step| {
                        step != current
                            && !self.occupancy.contains_key(&step)
                            && self.boardable_from(gun, step)
                            && self.threat.damage_hp(carrier, step) == 0
                            && self.distance(step, dest) < current_dist
                    })
                    .min_by_key(|&step| (self.distance(step, dest), step.1, step.0));
                if let Some(step) = best_step {
                    return Some((
                        carrier.entity,
                        AiCommand::Wait {
                            target_pos: GridPosition {
                                x: step.0,
                                y: step.1,
                            },
                        },
                    ));
                }
            }
        }
        None
    }

    /// 3. 運ぶべき砲台が、隣の空の補給輸送車へ乗る。
    fn board(&self) -> Option<(Entity, AiCommand)> {
        for gun in self.idle_guns() {
            if self.awaits_resupply(gun) {
                continue;
            }
            // まだ動ける輸送車へ乗るとその手番には運べないが、既に隣に居るなら次の手番に
            // 運べる。迎えに来て行動を終えた輸送車を優先する。
            let carrier = self
                .own()
                .filter(|carrier| {
                    is_artillery_carrier(&carrier.stats)
                        && self.has_room(carrier)
                        && self.boardable_from(gun, Self::cell(carrier.position))
                })
                .min_by_key(|carrier| {
                    (
                        self.can_act(carrier) && !self.moved.contains(&carrier.entity),
                        carrier.position.y,
                        carrier.position.x,
                    )
                });
            if let Some(carrier) = carrier {
                if drop_diagnostics_enabled() {
                    // 砲台が乗る理由（受け持ち範囲の外・弾切れ・撃てる敵が居ない）
                    let current = Self::cell(gun.position);
                    eprintln!(
                        "FERRY-BOARD gun={} at={:?} carrier={} out_of_zone={} post={:?} ammo={} shot={} better={}",
                        gun.entity.to_bits(),
                        current,
                        carrier.entity.to_bits(),
                        self.out_of_zone(gun),
                        self.post(gun)
                            .map(|post| (post.label(), post.point.x, post.point.y)),
                        Self::has_ammo(gun),
                        self.best_shot(gun, current).is_some(),
                        self.has_better_place(gun),
                    );
                }
                return Some((
                    gun.entity,
                    AiCommand::Load {
                        target_pos: carrier.position,
                        transport_entity: carrier.entity,
                    },
                ));
            }
        }
        None
    }

    /// 積載中（`Loaded`）・付き添い中（`Tender`）の車両を返す。
    fn loaded_and_tender_roles(&self) -> HashMap<Entity, ArtilleryCarrierRole> {
        let mut roles = HashMap::default();
        for carrier in self
            .own()
            .filter(|carrier| is_artillery_carrier(&carrier.stats))
        {
            if self.cargo_of.contains_key(&carrier.entity) {
                roles.insert(carrier.entity, ArtilleryCarrierRole::Loaded);
            } else if self.tends_engaged_gun(carrier) {
                roles.insert(carrier.entity, ArtilleryCarrierRole::Tender);
            }
        }
        roles
    }

    /// 継続中の野戦補給と、砲台迎えより早く到着できる燃料 0 部隊救出に譲る輸送車集合を返す。
    fn resupply_reserved_carriers(
        &self,
        roles: &HashMap<Entity, ArtilleryCarrierRole>,
        guns: &[&BoardUnit],
    ) -> HashSet<Entity> {
        let can_resupply_truck = |unit: &BoardUnit| {
            is_artillery_carrier(&unit.stats)
                && unit.stats.can_supply
                && self.has_room(unit)
                && self.can_act(unit)
                && unit.fuel.is_some_and(|fuel| fuel > 0)
                && !roles.contains_key(&unit.entity)
        };
        let mut reserved_for_resupply = HashSet::default();
        let mut covered_targets = HashSet::default();
        // 1. 継続中の燃料0部隊救出を保護する。
        let mut committed = self.committed_resupply.iter().collect::<Vec<_>>();
        committed.sort_unstable();
        for (&truck_entity, &target_entity) in committed {
            let Some(truck) = self
                .unit(truck_entity)
                .filter(|unit| unit.owner == self.board.player && unit.is_deployed())
                .filter(|unit| can_resupply_truck(unit))
            else {
                continue;
            };
            let Some(target) = self.unit(target_entity).filter(|unit| {
                unit.owner == self.board.player
                    && unit.is_deployed()
                    && unit.fuel == Some(0)
                    && field_supply_need(self.board, unit, self.skip).is_some()
            }) else {
                continue;
            };
            if crate::ai::v4::field_resupply::action_for_with_occupancy(
                self.board,
                self.occupancy,
                self.threat,
                truck,
                target,
            )
            .is_some()
                && !reserved_for_resupply.contains(&truck.entity)
                && covered_targets.insert(target.entity)
            {
                reserved_for_resupply.insert(truck.entity);
            }
        }
        // 2. 未カバーの燃料0部隊に対し、砲台迎えより早く到着できるなら野戦補給に譲る。
        if !guns.is_empty() {
            let stranded = self
                .own()
                .filter(|unit| {
                    unit.fuel == Some(0)
                        && !covered_targets.contains(&unit.entity)
                        && field_supply_need(self.board, unit, self.skip).is_some()
                })
                .collect::<Vec<_>>();
            if !stranded.is_empty() {
                let mut candidates = Vec::new();
                for truck in self.own().filter(|unit| {
                    can_resupply_truck(unit) && !reserved_for_resupply.contains(&unit.entity)
                }) {
                    for &target in &stranded {
                        if target.entity == truck.entity {
                            continue;
                        }
                        if let Some((resupply_turns, _)) =
                            crate::ai::v4::field_resupply::action_for_with_occupancy(
                                self.board,
                                self.occupancy,
                                self.threat,
                                truck,
                                target,
                            )
                        {
                            candidates.push((
                                resupply_turns,
                                self.distance(Self::cell(truck.position), target.position),
                                target.entity,
                                truck.entity,
                            ));
                        }
                    }
                }
                candidates.sort_unstable();
                for (resupply_turns, _, target_entity, truck_entity) in candidates {
                    if reserved_for_resupply.contains(&truck_entity)
                        || covered_targets.contains(&target_entity)
                    {
                        continue;
                    }
                    let Some(truck) = self.unit(truck_entity) else {
                        continue;
                    };
                    let min_gun_dist = guns
                        .iter()
                        .map(|gun| self.distance(Self::cell(truck.position), gun.position))
                        .min()
                        .unwrap_or(u32::MAX);
                    let meet_turns = min_gun_dist
                        .saturating_sub(1)
                        .div_ceil(truck.stats.max_movement.max(1));
                    if resupply_turns < meet_turns {
                        reserved_for_resupply.insert(truck_entity);
                        covered_targets.insert(target_entity);
                    }
                }
            }
        }
        reserved_for_resupply
    }

    /// 輸送車が実際に砲台へ近づける（別島や敵脅威で完全に到達不能でない）かを判定する。
    fn can_meet_gun(&self, carrier: &BoardUnit, gun: &BoardUnit) -> bool {
        let current = Self::cell(carrier.position);
        if self.boardable_from(gun, current) {
            return true;
        }
        let hp = carrier.health.unwrap_or(100).max(1);
        let safe_stops = self
            .stops(carrier)
            .into_iter()
            .filter(|stop| self.threat.damage_hp(carrier, *stop) < hp)
            .collect::<Vec<_>>();
        if safe_stops
            .iter()
            .any(|stop| self.boardable_from(gun, *stop))
        {
            return true;
        }
        let mut costs = HashMap::<Cell, u32>::default();
        for goal in self
            .board
            .map
            .get_adjacent(gun.position.x, gun.position.y)
            .into_iter()
            .filter(|goal| self.boardable_from(gun, *goal))
        {
            for (cell, cost) in travel_costs(self.board, self.occupancy, carrier, goal) {
                costs
                    .entry(cell)
                    .and_modify(|old| *old = (*old).min(cost))
                    .or_insert(cost);
            }
        }
        let Some(&previous) = costs.get(&current) else {
            return false;
        };
        safe_stops
            .into_iter()
            .any(|stop| stop != current && costs.get(&stop).is_some_and(|&c| c < previous))
    }

    /// 積載中（`Loaded`）・付き添い中（`Tender`）・迎え担当（`Meet`）の車両を優先度順・重複なく決める。
    ///
    /// `Loaded` と `Tender` は常に最優先。継続中の野戦補給と、砲台迎えより早く到着できる
    /// 燃料 0 部隊の救出には `Meet` を譲り、チャタリングを防ぐ。
    fn carrier_roles(&self) -> HashMap<Entity, ArtilleryCarrierRole> {
        let mut roles = self.loaded_and_tender_roles();
        let guns = self.idle_guns();
        let reserved_for_resupply = self.resupply_reserved_carriers(&roles, &guns);
        let mut pairs = self
            .own()
            .filter(|carrier| {
                is_artillery_carrier(&carrier.stats)
                    && self.has_room(carrier)
                    && !roles.contains_key(&carrier.entity)
                    && !reserved_for_resupply.contains(&carrier.entity)
            })
            .flat_map(|carrier| {
                guns.iter().map(move |gun| {
                    (
                        self.distance(Self::cell(carrier.position), gun.position),
                        carrier.entity,
                        gun.entity,
                    )
                })
            })
            .collect::<Vec<_>>();
        pairs.sort_unstable();
        let mut paired_guns = HashSet::default();
        for (_, carrier, gun) in pairs {
            if roles.contains_key(&carrier) || paired_guns.contains(&gun) {
                continue;
            }
            let Some(carrier_unit) = self.unit(carrier) else {
                continue;
            };
            let Some(gun_unit) = self.unit(gun) else {
                continue;
            };
            if self.can_meet_gun(carrier_unit, gun_unit) {
                paired_guns.insert(gun);
                roles.insert(carrier, ArtilleryCarrierRole::Meet);
            }
        }
        roles
    }

    /// 4. 空の補給輸送車が、運ぶべき砲台の隣へ迎えに行く。既に隣に迎えが居る砲台は除く。
    fn meet(&self) -> Option<(Entity, AiCommand)> {
        if !self.own().any(|unit| {
            is_artillery_carrier(&unit.stats)
                && self.can_act(unit)
                && self.has_room(unit)
                && !self.moved.contains(&unit.entity)
        }) {
            return None;
        }
        let pending = self
            .idle_guns()
            .into_iter()
            .filter(|gun| {
                !self.own().any(|carrier| {
                    is_artillery_carrier(&carrier.stats)
                        && self.has_room(carrier)
                        && !self.can_act(carrier)
                        && self.boardable_from(gun, Self::cell(carrier.position))
                })
            })
            .collect::<Vec<_>>();
        if pending.is_empty() {
            return None;
        }
        let roles = self.carrier_roles();
        for carrier in self.own().filter(|unit| {
            is_artillery_carrier(&unit.stats)
                && self.can_act(unit)
                && self.has_room(unit)
                && !self.moved.contains(&unit.entity)
                && roles.get(&unit.entity) == Some(&ArtilleryCarrierRole::Meet)
        }) {
            let hp = carrier.health.unwrap_or(100).max(1);
            // (撃破されない, 砲台が乗れる, 自軍の生産施設を塞がない, 砲台に近い, 被弾が少ない, 座標) が
            // 最大の待ち合わせ先。まだ砲台が乗れない途中の手番に港や工場で止まると、生産が止まる。
            let best = self
                .stops(carrier)
                .into_iter()
                .filter_map(|stop| {
                    let nearest = pending
                        .iter()
                        .map(|gun| self.distance(stop, gun.position))
                        .min()?;
                    let boardable = pending.iter().any(|gun| self.boardable_from(gun, stop));
                    let threat_hp = self.threat.damage_hp(carrier, stop);
                    Some((
                        threat_hp < hp,
                        boardable,
                        !self.on_own_facility(stop),
                        Reverse(nearest),
                        Reverse(threat_hp),
                        Reverse(stop),
                    ))
                })
                .max();
            let Some((.., Reverse(stop))) = best else {
                continue;
            };
            // これ以上近づけなければ、その場で砲台を待つ（命令を出さないと通常の戦術に落ち、
            // 攻撃の部隊として前へ出されて撃たれる）。
            return Some((
                carrier.entity,
                AiCommand::Wait {
                    target_pos: GridPosition {
                        x: stop.0,
                        y: stop.1,
                    },
                },
            ));
        }
        None
    }

    /// 5. 交戦中の砲台に付き添う補給輸送車が、砲台の乗り込めないマス（森・山）に居れば、
    ///    砲台の隣の乗り込めるマスへ移る。砲台は撃つ敵が居なくなった手番にすぐ乗れる。
    fn tend(&self) -> Option<(Entity, AiCommand)> {
        self.own()
            .filter(|carrier| {
                self.can_act(carrier)
                    && !self.moved.contains(&carrier.entity)
                    && self.tends_engaged_gun(carrier)
            })
            .find_map(|carrier| {
                let current = Self::cell(carrier.position);
                let guns = self
                    .own()
                    .filter(|gun| self.tender_of(gun) == Some(carrier.entity))
                    .collect::<Vec<_>>();
                if guns.iter().any(|gun| self.boardable_from(gun, current)) {
                    return None;
                }
                let hp = carrier.health.unwrap_or(100).max(1);
                // (付き添う砲台が乗れる, 被弾が少ない, 座標) が最大の、撃破されない移動先。
                let (_, stop) = self
                    .stops(carrier)
                    .into_iter()
                    .filter(|stop| guns.iter().any(|gun| self.boardable_from(gun, *stop)))
                    .filter_map(|stop| {
                        let threat_hp = self.threat.damage_hp(carrier, stop);
                        (threat_hp < hp).then_some((Reverse(threat_hp), Reverse(stop)))
                    })
                    .max()
                    .map(|(threat, Reverse(stop))| (threat, stop))?;
                Some((
                    carrier.entity,
                    AiCommand::Wait {
                        target_pos: GridPosition {
                            x: stop.0,
                            y: stop.1,
                        },
                    },
                ))
            })
    }

    /// 砲台の付き添いを維持したまま隣の部隊へ補給する。
    fn supply_neighbors(&self) -> Option<(Entity, AiCommand)> {
        self.own()
            .filter(|carrier| {
                self.can_act(carrier)
                    && carrier.stats.can_supply
                    && !self.moved.contains(&carrier.entity)
                    && self.tends_engaged_gun(carrier)
            })
            .find_map(|carrier| {
                let target = self
                    .own()
                    .filter_map(|unit| {
                        let priority = supply_priority(self.board, unit, self.skip)?;
                        (unit.entity != carrier.entity
                            && self.distance(Self::cell(carrier.position), unit.position) == 1)
                            .then_some((priority, unit.entity))
                    })
                    .min()?;
                Some((
                    carrier.entity,
                    AiCommand::Supply {
                        target_pos: carrier.position,
                        target_entity: target.1,
                    },
                ))
            })
    }

    /// 5.5 自軍生産施設（工場・首都など）の上にいる補給輸送車や砲台は、
    ///     施設を塞いで後続の生産を止めることを防ぐため、施設の外へ退く（vacate）。
    fn vacate_facility(&self) -> Option<(Entity, AiCommand)> {
        let roles = self.loaded_and_tender_roles();
        let guns = self.idle_guns();
        let reserved_for_resupply = self.resupply_reserved_carriers(&roles, &guns);
        // まず補給輸送車: 移動力があるので前線方向の空きマスへ進む（野戦補給担当は目的方向へ動かすため除外）
        for carrier in self.own().filter(|unit| {
            is_artillery_carrier(&unit.stats)
                && self.can_act(unit)
                && !self.moved.contains(&unit.entity)
                && !reserved_for_resupply.contains(&unit.entity)
                && self.on_own_facility(Self::cell(unit.position))
        }) {
            let current = Self::cell(carrier.position);
            let hp = carrier.health.unwrap_or(100).max(1);
            let best_stop = self
                .stops(carrier)
                .into_iter()
                .filter(|stop| *stop != current && !self.on_own_facility(*stop))
                .min_by_key(|stop| {
                    let nearest_enemy = self
                        .enemies()
                        .map(|e| self.distance(*stop, e.position))
                        .min()
                        .unwrap_or(u32::MAX);
                    let threat_hp = self.threat.damage_hp(carrier, *stop);
                    (threat_hp >= hp, nearest_enemy, threat_hp, *stop)
                });
            if let Some(stop) = best_stop {
                return Some((
                    carrier.entity,
                    AiCommand::Wait {
                        target_pos: GridPosition {
                            x: stop.0,
                            y: stop.1,
                        },
                    },
                ));
            }
        }
        // 砲台: 工場の上にいる砲台で、隣に空いている平地等があれば1歩出て工場を空ける
        for gun in self.own().filter(|unit| {
            is_ferried_gun(&unit.stats)
                && self.can_act(unit)
                && !self.moved.contains(&unit.entity)
                && unit.fuel.is_none_or(|f| f > 0)
                && self.on_own_facility(Self::cell(unit.position))
        }) {
            let current = Self::cell(gun.position);
            let empty_adjacent = self
                .board
                .map
                .get_adjacent(current.0, current.1)
                .into_iter()
                .filter(|cell| {
                    !self.occupancy.contains_key(cell)
                        && self.passable(&gun.stats, *cell)
                        && !self.on_own_facility(*cell)
                        && !self.on_bridge(*cell)
                })
                .min_by_key(|cell| {
                    let threat = self.threat.damage_hp(gun, *cell);
                    (threat, *cell)
                });
            if let Some(target) = empty_adjacent {
                return Some((
                    gun.entity,
                    AiCommand::Wait {
                        target_pos: GridPosition {
                            x: target.0,
                            y: target.1,
                        },
                    },
                ));
            }
        }
        None
    }

    /// 6. 砲台、交戦中の砲台の補給に残る補給輸送車、および砲台を搭載中の補給輸送車は、
    ///    動かずにその場で待つ。砲台は燃料1で、自分で1歩動くと輸送車へ乗れなくなるので、
    ///    迎えを待つ砲台も通常の戦術で動かさない。積載済み輸送車が動けないときに通常戦術へ
    ///    漏れ出して後方へ逃走するのも防ぐ。
    ///    ただし、自軍の生産施設の上にいる場合は後続の生産を塞ぐため待機させない。
    fn hold(&self) -> Option<(Entity, AiCommand)> {
        self.own()
            .find(|unit| {
                self.can_act(unit)
                    && !self.moved.contains(&unit.entity)
                    && (is_ferried_gun(&unit.stats)
                        || self.tends_engaged_gun(unit)
                        || self.carries_ferried_gun(unit))
                    && !self.on_own_facility(Self::cell(unit.position))
            })
            .map(|unit| {
                (
                    unit.entity,
                    AiCommand::Wait {
                        target_pos: unit.position,
                    },
                )
            })
    }
}

/// 主武器・副武器のうち有効な方の基本ダメージ。
fn best_damage(chart: &DamageChart, attacker: UnitType, defender: UnitType) -> u32 {
    chart.get_base_damage(attacker, defender).unwrap_or(0).max(
        chart
            .get_base_damage_secondary(attacker, defender)
            .unwrap_or(0),
    )
}

#[cfg(test)]
mod tests;
