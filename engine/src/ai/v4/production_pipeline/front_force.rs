//! 前線の編成で買う生産。
//!
//! 作戦ごとの部隊計画（rolling plan）は、作戦ごとに今見えている敵を倒す組み合わせを選ぶ。
//! そのため、1 手番の資金を 1 つの作戦がすべて使い、作戦が手番ごとに入れ替わって兵種が散らばる。
//! ここでは主戦場を軸に、占領の需要（既存の段）を確保した後、毎手番、次の順で買う。
//!
//! 主戦場が固定されず、歩兵だけが進入できる都市をロケットで支援できる場合は、
//! ロケット・軽歩兵・装甲車・軽歩兵を繰り返し買う。それ以外で主戦場が固定されず、
//! 敵の占領役が過半数で収入不足か中立拠点の需要があれば、ロケット・軽歩兵・装甲車を
//! 順に買う。残りの場合は次の順で買う。
//!
//! 1. 中心の部隊（どちらか 1 つ）
//!    - 進軍路の集結点に砲台と前衛を一組で送る。既存の前衛が間に合わなければ、
//!      到着期限を満たす安価な部隊を先に手配する。配置先の不足も次の生産へ引き継ぐ。
//!    - 前衛を確保でき、既存の砲台がどれも輸送中か射程内に敵がいれば、砲台を 1 基買う。
//!      次の収入で輸送車と合わせて買える場合、進軍路で主戦場が決まっているときや、
//!      収入で劣り車両が追随できない都市を初砲台で支援できるときに貯める。
//!    - 砲台を買わない手番は、主戦場へ最も早く着く兵種のうち、今いる敵から受ける打撃が
//!      最も小さい直接戦闘部隊（前で受け止める役）を 1 両買う。
//! 2. 残りの資金で、最も安い占領できる部隊と、直接戦闘の車両を交互に買う。車両は、空き施設
//!    1 つあたりの資金で買えるなら中心の部隊と同じ選び方の兵種、買えなければ最も安い車両。
//!    資金が先に尽きる盤面（map_20）では最も安い車両のまま、施設が先に尽きる盤面（map_47 の
//!    V4 先手）では強い車両になる。
//!
//! 砲台の輸送車は既存の段（`artillery_carriers`）が付けるので、砲台を買う手番は輸送車の分の
//! 資金と施設を残す。生産する施設は、主戦場の地点へ着くまでの手番が最も少ない施設を選ぶ。
//!
//! map_20（P2、P1 の購入は人間ログに固定、seed 1〜16、T34）で確かめた形。
//! - 残りの資金を安い部隊で使い切らずに貯めると、T34 の P1 残存が悪くなった（2.75 → 7.50）。
//!   P1 は安い歩兵を攻めに出てきて砲台の射程へ入るので、歩兵の数が砲台の戦果を支えている。
//! - 砲台の手番にも中心の部隊を買うと、補充の数が減って悪くなった（0.88 → 2.88）。

use super::*;
use crate::ai::comparison::{Key, Need, TypeChoice};
use crate::ai::decision_record::note_purchase;
use crate::ai::v4::artillery_ferry::{is_artillery_carrier, is_ferried_gun};
use crate::ai::v4::rolling_plan::is_non_combat_transport;

/// 診断出力のスイッチ。
fn diagnostics_enabled() -> bool {
    std::env::var_os("OPENWARS_FRONT_FORCE_DIAG").is_some()
}

/// 地上を動く部隊か（航空・艦船でない）。
fn is_ground(stats: &UnitStats) -> bool {
    !matches!(stats.movement_type, MovementType::Air | MovementType::Ship)
}

/// 前で受け止める役になれる直接戦闘の地上部隊か。
fn is_direct_ground_combat(stats: &UnitStats) -> bool {
    is_ground(stats) && stats.min_range <= 1 && !is_non_combat_transport(stats)
}

/// この盤面が前線の編成の前提を満たすか。満たさない盤面は作戦ごとの部隊計画で買う。
///
/// 前線の編成は地上部隊だけを買い、主戦場へ地上で送る。次の 2 つが成り立つ盤面に限る。
/// どちらも対局中に変わらないので、手番ごとに生産の方式が入れ替わることはない。
/// 1. 盤面のどの拠点でも地上部隊しか作れない（両軍とも航空・艦船を持てない）。
/// 2. 自軍の首都から敵の首都まで、占領できる最も安い部隊が地上で着ける。
pub(super) fn front_force_applies(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
) -> bool {
    let scan = input.scan;
    if !only_ground_units_producible(&scan.map, &scan.master_data) {
        return false;
    }
    let (Some(capital), Some(reference)) = (scan.capital_position, scan.reference_capture_unit())
    else {
        return false;
    };
    enemy_capitals_reachable_by_ground(
        &scan.map,
        &scan.master_data,
        capital,
        reference,
        input.player_id,
        &mut state.ctx.action_turns,
    )
}

/// 盤面のどの地形でも、航空・艦船の部隊を作れないか。
pub(super) fn only_ground_units_producible(map: &Map, master_data: &MasterDataRegistry) -> bool {
    let non_ground_types = master_data
        .units
        .values()
        .filter(|record| matches!(record.movement_type, MovementType::Air | MovementType::Ship))
        .filter_map(|record| master_data.unit_type_for_name(&record.name.0).ok())
        .collect::<Vec<_>>();
    // 地形の種類は少ないので、同じ地形を何度も調べないよう名前でまとめる。
    let terrain_names = map
        .tiles
        .iter()
        .map(|terrain| terrain.as_str())
        .collect::<HashSet<_>>();
    !terrain_names.iter().any(|terrain| {
        non_ground_types
            .iter()
            .any(|unit_type| master_data.can_produce_unit(terrain, *unit_type))
    })
}

/// 自軍の首都から、盤面にある他の首都すべてへ、基準の部隊が地上で着けるか。
///
/// 燃料は補給できるので数えず、地形で通れるかだけを見る。他の首都が無ければ着けないとみなす。
pub(super) fn enemy_capitals_reachable_by_ground(
    map: &Map,
    master_data: &MasterDataRegistry,
    capital: GridPosition,
    reference: &UnitStats,
    player_id: PlayerId,
    cache: &mut ActionTurnDistanceCache,
) -> bool {
    let enemy_capitals = (0..map.height)
        .flat_map(|y| (0..map.width).map(move |x| GridPosition { x, y }))
        .filter(|position| {
            *position != capital
                && map.get_terrain(position.x, position.y) == Some(Terrain::Capital)
        })
        .collect::<Vec<_>>();
    !enemy_capitals.is_empty()
        && enemy_capitals.iter().all(|enemy_capital| {
            property_control::capture_arrival_turns(
                map,
                master_data,
                (capital.x, capital.y),
                (enemy_capital.x, enemy_capital.y),
                reference.movement_type,
                reference.max_movement,
                0,
                player_id,
                cache,
            )
            .is_some()
        })
}

/// 盤面に立っている砲台（積まれていないもの）のうち、遊んでいる砲台の数。
///
/// 射程内に、打撃を与えられる敵がいない砲台を「遊んでいる」とみなす。
/// 輸送車に積まれている砲台は `my_units` に含まれない（運ばれている途中なので働いている）。
pub(super) fn idle_gun_count(
    map: &Map,
    chart: &DamageChart,
    my_units: &[UnitSnapshot],
    enemy_units: &[UnitSnapshot],
) -> usize {
    my_units
        .iter()
        .filter(|gun| is_ferried_gun(&gun.stats))
        .filter(|gun| {
            !enemy_units.iter().any(|enemy| {
                let distance = map.distance(gun.pos.x, gun.pos.y, enemy.pos.x, enemy.pos.y);
                distance >= gun.stats.min_range
                    && distance <= gun.stats.max_range
                    && best_damage(chart, gun.stats.unit_type, enemy.stats.unit_type) > 0
            })
        })
        .count()
}

/// 砲台の到着までに前衛を用意する。輸送車の出発に搭載の1手番を加えた見積もり。
/// 既存の直接部隊が間に合うなら追加購入しない。間に合う兵種から費用の安い順に選ぶ。
fn prepare_screen(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
    site: GridPosition,
    carrier: &UnitStats,
    outstanding: bool,
    kind: OperationKind,
    team: &mut artillery_ferry::screen::GunTeams,
) -> bool {
    let scan = input.scan;
    let mut eta = |from: GridPosition, stats: &UnitStats| {
        property_control::capture_arrival_turns(
            &scan.map,
            &scan.master_data,
            (from.x, from.y),
            (site.x, site.y),
            stats.movement_type,
            stats.max_movement,
            stats.max_fuel,
            input.player_id,
            &mut state.ctx.action_turns,
        )
    };
    let facilities: Vec<_> = scan
        .free_facilities
        .iter()
        .filter(|(p, _)| !state.allocation.is_facility_used(p))
        .collect();
    let deadline = if outstanding {
        0
    } else {
        facilities
            .iter()
            .filter(|(_, terrain)| scan.can_produce(*terrain, carrier.unit_type))
            .filter_map(|(p, _)| eta(*p, carrier))
            .min()
            .unwrap_or_default()
            .saturating_add(1)
    };
    // 初回集結では同じ作戦の先行部隊を使える。既設砲台が支援する範囲では
    // その前衛を二重に数えない。実際に派遣できなかった地点にも兼任を見込まない。
    let forming = !outstanding
        && !scan.my_units.iter().any(|u| {
            is_ferried_gun(&u.stats)
                && scan.map.distance(u.pos.x, u.pos.y, site.x, site.y) <= u.stats.max_range
        });
    // 作戦台帳の目標は集結点ではなく攻めの要衝（mission_input::combat_assignments）。
    let route_target = scan.route_posture.as_ref().and_then(|posture| {
        posture
            .orders
            .iter()
            .find(|order| {
                !order.defend && order.staging == site && Some(order.key_point) == posture.main
            })
            .map(|order| order.key_point)
    });
    // 行動時に手が空いていなくても、次の手番には予定地に着ける味方を重複購入しない。
    if scan.my_units.iter().any(|u| {
        let assignment = u
            .entity
            .and_then(|id| input.committed_combat_assignments.get(&id));
        let available = assignment.is_none_or(|a| {
            forming
                && a.objective
                    .is_some_and(|target| target == site || Some(target) == route_target)
        });
        is_direct_ground_combat(&u.stats)
            && available
            && (scan.map.distance(u.pos.x, u.pos.y, site.x, site.y) <= 1
                || eta(u.pos, &u.stats).is_some_and(|n| n <= deadline.max(1)))
    }) {
        return true;
    }
    let candidates: Vec<_> = scan
        .available_types
        .iter()
        .filter(|(_, s)| is_direct_ground_combat(s) && s.cost <= state.allocation.remaining_funds())
        .filter_map(|(ty, s)| {
            let turns = facilities
                .iter()
                .filter(|(_, terrain)| scan.can_produce(*terrain, *ty))
                .filter_map(|(p, _)| eta(*p, s))
                .min()?;
            Some(((turns.saturating_sub(deadline), s.cost, turns), (*ty, s)))
        })
        .collect();
    let Some(&((late, _, _), (ty, stats))) = candidates.iter().min_by_key(|(rank, _)| *rank) else {
        return false;
    };
    let why = TypeChoice::compared(|| {
        candidates.iter().map(|((late, cost, turns), (ty, _))| {
            let keys = vec![
                Key::lower("砲台の到着に遅れる手番の数", *late),
                Key::lower("費用", *cost),
                Key::lower(ARRIVAL, *turns),
            ];
            (*ty, keys)
        })
    })
    .with_need(Some(Need {
        role: "砲台の前に立つ部隊",
        missing: 1,
    }));
    if !buy(
        input,
        state,
        (ty, stats),
        site,
        kind,
        FrontForceMode::Standard,
        &why,
    ) {
        return false;
    }
    let cmd = &state.commands.last().expect("購入済みの前衛").command;
    team.reinforcement = Some((
        GridPosition {
            x: cmd.target_x,
            y: cmd.target_y,
        },
        ty,
        site,
    ));
    late == 0
}

/// 敵の地上部隊それぞれへの打撃の平均（敵の数で重み付け）。敵がいなければ 0。
fn mean_damage_to(chart: &DamageChart, attacker: UnitType, enemies: &[UnitSnapshot]) -> u32 {
    let targets = enemies
        .iter()
        .filter(|enemy| is_ground(&enemy.stats))
        .collect::<Vec<_>>();
    if targets.is_empty() {
        return 0;
    }
    let total = targets
        .iter()
        .map(|enemy| best_damage(chart, attacker, enemy.stats.unit_type))
        .sum::<u32>();
    total / u32::try_from(targets.len()).unwrap_or(u32::MAX)
}

/// 敵それぞれから受ける打撃の平均（攻撃できる敵の数で重み付け）。敵がいなければ 0。
fn mean_damage_from(chart: &DamageChart, defender: UnitType, enemies: &[UnitSnapshot]) -> u32 {
    let attackers = enemies
        .iter()
        .filter(|enemy| enemy.stats.max_range > 0)
        .collect::<Vec<_>>();
    if attackers.is_empty() {
        return 0;
    }
    let total = attackers
        .iter()
        .map(|enemy| best_damage(chart, enemy.stats.unit_type, defender))
        .sum::<u32>();
    total / u32::try_from(attackers.len()).unwrap_or(u32::MAX)
}

/// 最も早い施設から着くまでの手番の名前。
const ARRIVAL: &str = "前線に着くまでの手番";

/// 砲台の候補（今いる敵への打撃の平均、兵種、能力）。
fn gun_candidates<'a>(
    available: &'a [(UnitType, UnitStats)],
    chart: &DamageChart,
    enemies: &[UnitSnapshot],
) -> Vec<(u32, &'a UnitType, &'a UnitStats)> {
    available
        .iter()
        .filter(|(_, stats)| is_ferried_gun(stats) && stats.cost > 0)
        .filter_map(|(unit_type, stats)| {
            let damage = mean_damage_to(chart, *unit_type, enemies);
            (damage > 0).then_some((damage, unit_type, stats))
        })
        .collect()
}

/// [`pick_gun`] が比べた値。
fn gun_reason(
    available: &[(UnitType, UnitStats)],
    chart: &DamageChart,
    enemies: &[UnitSnapshot],
) -> TypeChoice {
    TypeChoice::compared(|| {
        let candidates = gun_candidates(available, chart, enemies);
        candidates.into_iter().map(|(damage, unit_type, stats)| {
            let efficiency = f64::from(damage) * 1000.0 / f64::from(stats.cost);
            let keys = vec![
                Key::higher("費用 1000 あたりのダメージ", efficiency),
                Key::lower("費用", stats.cost),
            ];
            (*unit_type, keys)
        })
    })
    .with_need(Some(Need {
        role: "前線を撃つ砲台",
        missing: 1,
    }))
}

/// 買う砲台の兵種。今いる敵への打撃の平均が費用あたりで最も大きい、輸送車で運ぶ砲。
pub(super) fn pick_gun(
    available: &[(UnitType, UnitStats)],
    chart: &DamageChart,
    enemies: &[UnitSnapshot],
) -> Option<(UnitType, UnitStats)> {
    gun_candidates(available, chart, enemies)
        .into_iter()
        // 打撃÷費用の比較は、割り算を避けて掛け算で比べる。
        .max_by(
            |(left_damage, left_type, left), (right_damage, right_type, right)| {
                (u64::from(*left_damage) * u64::from(right.cost))
                    .cmp(&(u64::from(*right_damage) * u64::from(left.cost)))
                    .then_with(|| right.cost.cmp(&left.cost))
                    .then_with(|| right_type.as_str().cmp(left_type.as_str()))
            },
        )
        .map(|(_, unit_type, stats)| (*unit_type, stats.clone()))
}

/// 中心の部隊の候補（主戦場へ着くまでの手番、兵種、能力）。
fn core_candidates<'a>(
    available: &'a [(UnitType, UnitStats)],
    chart: &DamageChart,
    enemies: &[UnitSnapshot],
    budget: u32,
    arrival_turns: &HashMap<UnitType, u32>,
) -> Vec<(u32, &'a UnitType, &'a UnitStats)> {
    available
        .iter()
        .filter(|(unit_type, stats)| {
            is_direct_ground_combat(stats)
                && !stats.can_capture
                && stats.cost > 0
                && stats.cost <= budget
                && mean_damage_to(chart, *unit_type, enemies) > 0
        })
        .filter_map(|(unit_type, stats)| {
            // 主戦場へ着けない兵種は、前で受け止められないので候補にしない。
            arrival_turns
                .get(unit_type)
                .map(|turns| (*turns, unit_type, stats))
        })
        .collect()
}

/// [`pick_core_direct`] が比べた値。
fn core_reason(
    available: &[(UnitType, UnitStats)],
    chart: &DamageChart,
    enemies: &[UnitSnapshot],
    budget: u32,
    arrival_turns: &HashMap<UnitType, u32>,
) -> TypeChoice {
    TypeChoice::compared(|| {
        let candidates = core_candidates(available, chart, enemies, budget, arrival_turns);
        candidates.into_iter().map(|(turns, unit_type, stats)| {
            let keys = vec![
                Key::lower(ARRIVAL, turns),
                Key::lower(
                    "敵から受けるダメージの平均",
                    mean_damage_from(chart, *unit_type, enemies),
                ),
                Key::higher(
                    "敵へのダメージの平均",
                    mean_damage_to(chart, *unit_type, enemies),
                ),
                Key::lower("費用", stats.cost),
            ];
            (*unit_type, keys)
        })
    })
}

/// 前で受け止める中心の部隊。`budget` 以内で買える直接戦闘の地上部隊のうち、主戦場へ最も早く
/// 着く兵種に絞り、今いる敵から受ける打撃の平均が最も小さいもの（同じなら与える打撃が大きいもの、
/// 次に安いもの）。`arrival_turns` は兵種ごとの、空き施設から主戦場へ着くまでの最も少ない手番で、
/// どの空き施設からも主戦場へ着けない兵種は含まない（候補にしない）。
pub(super) fn pick_core_direct(
    available: &[(UnitType, UnitStats)],
    chart: &DamageChart,
    enemies: &[UnitSnapshot],
    budget: u32,
    arrival_turns: &HashMap<UnitType, u32>,
) -> Option<(UnitType, UnitStats)> {
    let candidates = core_candidates(available, chart, enemies, budget, arrival_turns);
    // 主戦場へ最も早く着く兵種だけに絞る（遅れて着く部隊は前で受け止められない）。
    let earliest = candidates.iter().map(|(turns, _, _)| *turns).min()?;
    candidates
        .into_iter()
        .filter(|(turns, _, _)| *turns == earliest)
        .map(|(_, unit_type, stats)| (*unit_type, stats))
        .min_by_key(|(unit_type, stats)| {
            (
                mean_damage_from(chart, *unit_type, enemies),
                std::cmp::Reverse(mean_damage_to(chart, *unit_type, enemies)),
                stats.cost,
                unit_type.as_str(),
            )
        })
        .map(|(unit_type, stats)| (unit_type, stats.clone()))
}

/// 補充の候補。`capture` は、占領できる部隊か車両か。
fn filler_candidates<'a>(
    available: &'a [(UnitType, UnitStats)],
    chart: &DamageChart,
    enemies: &[UnitSnapshot],
    arrival_turns: &HashMap<UnitType, u32>,
    capture: bool,
) -> Vec<&'a (UnitType, UnitStats)> {
    available
        .iter()
        .filter(|(unit_type, stats)| {
            is_direct_ground_combat(stats)
                && stats.can_capture == capture
                && stats.cost > 0
                && mean_damage_to(chart, *unit_type, enemies) > 0
                && (capture || arrival_turns.contains_key(unit_type))
        })
        .collect()
}

/// [`pick_fillers`] が比べた値。
fn filler_reason(
    available: &[(UnitType, UnitStats)],
    chart: &DamageChart,
    enemies: &[UnitSnapshot],
    arrival_turns: &HashMap<UnitType, u32>,
    capture: bool,
) -> TypeChoice {
    TypeChoice::compared(|| {
        filler_candidates(available, chart, enemies, arrival_turns, capture)
            .into_iter()
            .map(|(unit_type, stats)| (*unit_type, vec![Key::lower("費用", stats.cost)]))
    })
}

/// 残りの資金で交互に買う 2 兵種: 最も安い占領できる部隊と、主戦場へ着ける最も安い直接戦闘の
/// 車両。`arrival_turns` は `pick_core_direct` と同じ、主戦場へ着ける車両の兵種ごとの手番。
/// 占領部隊は途中の拠点も取るので、主戦場へ着けるかでは絞らない。
pub(super) fn pick_fillers(
    available: &[(UnitType, UnitStats)],
    chart: &DamageChart,
    enemies: &[UnitSnapshot],
    arrival_turns: &HashMap<UnitType, u32>,
) -> Vec<(UnitType, UnitStats)> {
    let cheapest = |capture: bool| {
        filler_candidates(available, chart, enemies, arrival_turns, capture)
            .into_iter()
            .min_by_key(|(unit_type, stats)| (stats.cost, unit_type.as_str()))
            .map(|(unit_type, stats)| (*unit_type, stats.clone()))
    };
    [cheapest(true), cheapest(false)]
        .into_iter()
        .flatten()
        .collect()
}

/// 主戦場の地点と、それを進軍路の判断が決めたか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MainFront {
    pub(super) anchor: GridPosition,
    /// 進軍路の判断（主戦場か攻める進軍路の要衝）で決まった地点か。そうでなければ最優先の作戦の
    /// 地点で、守る拠点が脅かされるたびに手番ごとに入れ替わる。
    pub(super) fixed: bool,
}

/// 主戦場の地点。進軍路の判断の主戦場、無ければ攻める進軍路の要衝、無ければ最優先の作戦の地点。
pub(super) fn main_front_anchor(scan: &BoardScan, operations: &[Operation]) -> Option<MainFront> {
    scan.route_posture
        .as_ref()
        .and_then(|posture| {
            posture.main.or_else(|| {
                posture
                    .orders
                    .iter()
                    .find(|order| !order.defend)
                    .map(|order| order.key_point)
            })
        })
        .map(|anchor| MainFront {
            anchor,
            fixed: true,
        })
        .or_else(|| {
            operations.first().map(|operation| MainFront {
                anchor: operation.anchor,
                fixed: false,
            })
        })
}

/// 砲台の組（砲台と、要るなら輸送車）のために、この手番は何も買わずに貯めるか。
///
/// 次の手番の収入と合わせれば買えるが今は足りないとき、前線への増援を遅らせてでも
/// 射撃支援を優先する理由があれば貯める。主戦場が動かなければ、その手番の遅れは
/// 移動 1 の砲台が着いてから取り返せる。主戦場が守る拠点ごとに入れ替わる盤面（map_22 の V4 後手）
/// では、砲台を買う手番と貯める手番が交互に続いて直接戦闘の部隊が出ず、占領に来た敵を押し返せない。
/// そのため主戦場が動くときの貯蓄は、地形による支援不足を補う最初の砲台に限る。
/// また、部隊を 1 つも持たずに手番を終えると全滅で負ける（T2 以降）ので、その手番は貯めない。
pub(super) fn saves_for_gun(
    prioritize_gun: bool,
    has_units_after_turn: bool,
    remaining: u32,
    income: u32,
    needed: u32,
) -> bool {
    prioritize_gun
        && has_units_after_turn
        && remaining < needed
        && remaining.saturating_add(income) >= needed
}

/// 都市一つの増減で判定が反転し続けないよう、境界付近では直前の状態を保つ。
fn income_shortfall(previous: Option<bool>, income: u32, cost: u32, city_income: u32) -> bool {
    let threshold = match previous {
        None => cost,
        Some(true) => cost.saturating_add(city_income),
        Some(false) => cost.saturating_sub(city_income),
    };
    income < threshold
}

/// 標準の盤面走査では中立と敵所有が open_properties にまとまっている。
/// 作戦の対象に残っている中立拠点だけを数える。
fn has_neutral_objective(input: &ProductionInputs<'_>) -> bool {
    let scan = input.scan;
    scan.campaign_objectives
        .iter()
        .flat_map(|objective| &objective.objective_properties)
        .any(|pos| {
            scan.neutral_properties.contains(pos)
                || (scan.open_properties.contains(pos)
                    && input.unified_capture_extras.is_some_and(|extras| {
                        !extras
                            .enemy_properties
                            .iter()
                            .any(|(enemy, _)| enemy == pos)
                    }))
        })
}

/// 収入だけに履歴を使い、作戦目標と敵編成の変化は即座に反映する。
fn use_mobile_force(
    input: &ProductionInputs<'_>,
    registry: &mut V4RollingPlanRegistry,
    front_fixed: bool,
    enemies: &[UnitSnapshot],
) -> bool {
    let scan = input.scan;
    let price = |kind| {
        scan.available_types
            .iter()
            .find(|(unit, _)| *unit == kind)
            .map(|(_, stats)| stats.cost)
    };
    let shortfall = price(UnitType::Artillery)
        .zip(price(UnitType::SupplyTruck))
        .is_some_and(|(gun, truck)| {
            let history = &mut registry.front_income_shortfall;
            let current = income_shortfall(
                history.get(&input.player_id).copied(),
                scan.my_income,
                gun.saturating_add(truck),
                scan.master_data.landscape_income(Terrain::City.as_str()),
            );
            history.insert(input.player_id, current);
            current
        });
    !front_fixed
        && enemies
            .iter()
            .filter(|enemy| enemy.stats.can_capture)
            .count()
            > enemies.len() / 2
        && (shortfall || has_neutral_objective(input))
}

/// 通常の編成と、占領役を厚くして機動部隊を量産する編成。
#[derive(Clone, Copy, PartialEq, Eq)]
enum FrontForceMode {
    Standard,
    Mobile,
}

/// 占領役が進入でき、ロケットは外から支援する必要がある都市を探す。
/// 奪い合う都市は防衛にも増援が要るので、所有者にかかわらず地形で判断する。
fn needs_mobile_support(
    scan: &BoardScan,
    player: PlayerId,
    cache: &mut ActionTurnDistanceCache,
) -> bool {
    let (Some(capital), Some(infantry), Some((_, rockets))) = (
        scan.capital_position,
        scan.reference_capture_unit(),
        scan.available_types
            .iter()
            .find(|(kind, _)| *kind == UnitType::Rockets),
    ) else {
        return false;
    };
    let origin = (capital.x, capital.y);
    let empty = HashMap::default();
    scan.open_properties
        .iter()
        .chain(&scan.owned_cities)
        .any(|city| {
            if scan.map.get_terrain(city.x, city.y) != Some(Terrain::City) {
                return false;
            }
            let target = (city.x, city.y);
            // 補給と一時的な占有を除き、地形と移動力による進入可否を比較する。
            let mut can_enter = |stats: &UnitStats| {
                property_control::capture_arrival_turns(
                    &scan.map,
                    &scan.master_data,
                    origin,
                    target,
                    stats.movement_type,
                    stats.max_movement,
                    0,
                    player,
                    cache,
                )
                .is_some()
            };
            !can_enter(rockets)
                && can_enter(infantry)
                && crate::ai::turn_distance::calculate_action_distance_to_range(
                    &scan.map,
                    &scan.master_data,
                    &empty,
                    origin,
                    target,
                    rockets.movement_type,
                    rockets.max_movement,
                    u32::MAX,
                    rockets.min_range,
                    rockets.max_range,
                    player,
                    cache,
                )
                .is_some()
        })
}

/// 購入できない兵種を飛ばし、資金か到達可能な施設が尽きるまで繰り返す。
fn allocate_mobile_force(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
    anchor: GridPosition,
    operation_kind: OperationKind,
    mode: FrontForceMode,
) {
    // ロケットと装甲車のそれぞれに占領役を組み合わせ、前線での占領を続けられるようにする。
    use UnitType::{Infantry, Recon, Rockets};
    let order = [Rockets, Infantry, Recon, Infantry];
    let count = match mode {
        FrontForceMode::Standard => order.len() - 1,
        FrontForceMode::Mobile => order.len(),
    };
    let candidates = order.map(|kind| {
        input
            .scan
            .available_types
            .iter()
            .find(|(unit, _)| *unit == kind)
    });
    loop {
        let before = state.commands.len();
        for (kind, stats) in candidates[..count].iter().flatten().copied() {
            if state.allocation.remaining_funds() >= stats.cost {
                buy(
                    input,
                    state,
                    (*kind, stats),
                    anchor,
                    operation_kind,
                    mode,
                    &TypeChoice::ruled("間接部隊・歩兵・装甲車を、決まった順に買います"),
                );
            }
        }
        if state.commands.len() == before {
            break;
        }
    }
}

/// 占領役は入れるが、手持ちの直接戦闘車両に地形で追随できないものがあり、
/// 生産施設から間接射撃で支援できる都市を探す。首都を共通の出発点とし、燃料と一時的な占有は除く。
fn needs_fire_support(
    scan: &BoardScan,
    player: PlayerId,
    gun: &UnitStats,
    cache: &mut ActionTurnDistanceCache,
) -> bool {
    let (Some(capital), Some(infantry)) = (scan.capital_position, scan.reference_capture_unit())
    else {
        return false;
    };
    let can_enter =
        |target: GridPosition, stats: &UnitStats, cache: &mut ActionTurnDistanceCache| {
            property_control::capture_arrival_turns(
                &scan.map,
                &scan.master_data,
                (capital.x, capital.y),
                (target.x, target.y),
                stats.movement_type,
                stats.max_movement,
                0,
                player,
                cache,
            )
            .is_some()
        };
    scan.open_properties.iter().copied().any(|target| {
        scan.map.get_terrain(target.x, target.y) == Some(Terrain::City)
            && scan.production_facilities.iter().any(|(site, terrain)| {
                let range = scan.map.distance(site.x, site.y, target.x, target.y);
                (gun.min_range..=gun.max_range).contains(&range)
                    && scan.can_produce(*terrain, gun.unit_type)
            })
            && can_enter(target, infantry, cache)
            && scan.my_units.iter().any(|unit| {
                !unit.stats.can_capture
                    && is_direct_ground_combat(&unit.stats)
                    && !can_enter(target, &unit.stats, cache)
            })
    })
}

/// 前線の編成が購入判断を実行できる状態か（主戦場が決まり、地上敵が見えている）。
pub(super) fn can_allocate_front_force(scan: &BoardScan, operations: &[Operation]) -> bool {
    main_front_anchor(scan, operations).is_some()
        && scan.enemy_units.iter().any(|enemy| is_ground(&enemy.stats))
}

/// 前線の編成で、この手番の購入を確保する。
pub(super) fn allocate_front_force(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
    registry: &mut V4RollingPlanRegistry,
) {
    let ProductionInputs {
        scan, player_id, ..
    } = *input;
    let Some(MainFront {
        anchor,
        fixed: front_fixed,
    }) = main_front_anchor(scan, &state.operations)
    else {
        return;
    };
    let operation_kind = state
        .operations
        .iter()
        .find(|operation| operation.anchor == anchor)
        .or(state.operations.first())
        .map_or(OperationKind::Capture, |operation| operation.kind);
    let enemies = scan
        .enemy_units
        .iter()
        .filter(|enemy| is_ground(&enemy.stats))
        .cloned()
        .collect::<Vec<_>>();
    // 敵が見えなければ兵種の良し悪しを敵から測れないので、この段では買わない。
    if enemies.is_empty() {
        return;
    }
    let mode = if !front_fixed && needs_mobile_support(scan, player_id, &mut state.ctx.action_turns)
    {
        FrontForceMode::Mobile
    } else {
        FrontForceMode::Standard
    };
    if mode == FrontForceMode::Mobile || use_mobile_force(input, registry, front_fixed, &enemies) {
        allocate_mobile_force(input, state, anchor, operation_kind, mode);
        return;
    }
    let chart = &scan.damage_chart;
    let income = if scan.my_income > 0 {
        scan.my_income
    } else {
        scan.funds
    };
    let carrier = scan
        .available_types
        .iter()
        .find(|(_, stats)| is_artillery_carrier(stats))
        .map(|(_, stats)| stats.clone());

    // 1. 中心の部隊。
    let idle_guns = idle_gun_count(&scan.map, chart, &scan.my_units, &enemies);
    let gun = carrier
        .as_ref()
        .and_then(|_| pick_gun(&scan.available_types, chart, &enemies));
    // 輸送車が砲台の数に足りないときは、輸送車の分を残す（既存の段が後で買う）。
    let carriers = scan
        .my_units
        .iter()
        .filter(|unit| is_artillery_carrier(&unit.stats))
        .count();
    let guns_owned = scan
        .my_units
        .iter()
        .filter(|unit| is_ferried_gun(&unit.stats))
        .count()
        + scan.ferried_units.len();
    let carrier_reserve = match (&gun, &carrier) {
        (Some(_), Some(carrier)) if carriers < guns_owned + 1 => carrier.cost,
        _ => 0,
    };
    // 輸送中の組の未充足を先に回収し、新しい砲台の前衛は進軍路の集結点へ先行させる。
    let mut ready = true;
    let mut screen_site = None;
    if front_fixed && let Some(truck) = carrier.as_ref() {
        let team = registry.gun_teams.entry(player_id).or_default();
        let missing = team
            .missing
            .filter(|_| team.execute_turn == input.turn && guns_owned > 0);
        *team = Default::default();
        team.execute_turn = input.turn.saturating_add(1);
        // 貯金だけの手番には、まだ存在しない砲台のための派遣を発行しない。
        let can_form = gun.as_ref().is_some_and(|(_, stats)| {
            idle_guns == 0 && state.allocation.remaining_funds() >= stats.cost + carrier_reserve
        });
        if missing.is_some() || can_form {
            let site = missing
                .or_else(|| {
                    scan.route_posture
                        .as_ref()?
                        .orders
                        .iter()
                        .find(|order| !order.defend && order.key_point == anchor)
                        .map(|order| order.staging)
                })
                .unwrap_or(anchor);
            ready = prepare_screen(
                input,
                state,
                site,
                truck,
                missing.is_some(),
                operation_kind,
                team,
            );
            screen_site = Some(site);
            team.staging = Some(site);
        }
    }
    let wanted_gun = gun.as_ref().filter(|_| {
        idle_guns == 0
            && ready
            && (carrier_reserve == 0 || has_spare_facility(input, state, carrier_reserve))
    });
    let has_units_after_turn =
        !scan.my_units.is_empty() || !scan.ferried_units.is_empty() || !state.commands.is_empty();
    let remaining = state.allocation.remaining_funds();
    let saving_for_gun = wanted_gun.is_some_and(|(_, gun_stats)| {
        saves_for_gun(
            front_fixed
                || (guns_owned == 0
                    && scan.enemy_income > income
                    && needs_fire_support(scan, player_id, gun_stats, &mut state.ctx.action_turns)),
            has_units_after_turn,
            remaining,
            income,
            gun_stats.cost + carrier_reserve,
        )
    });
    let mut reserved = 0_u32;
    let mut core_choice = "none";
    let mut bought_fillers = Vec::new();
    let count_direct_vehicles = |units: &[UnitSnapshot]| {
        units
            .iter()
            .filter(|unit| is_direct_ground_combat(&unit.stats) && !unit.stats.can_capture)
            .count()
    };
    let my_direct_vehicles = count_direct_vehicles(&scan.my_units);
    let enemy_direct_vehicles = count_direct_vehicles(&enemies);
    if saving_for_gun {
        // 砲台と輸送車を翌手番に買うための不足分だけを残し、収入が砲台組に届かず前衛が敵より少ない間は補充を途切れさせない。
        if my_direct_vehicles < enemy_direct_vehicles
            && let Some((_, gun_stats)) = wanted_gun
            && income < gun_stats.cost + carrier_reserve
        {
            // 同手番の先行支出（占領役など）が翌手番も掛かる前提で、砲台組の貯金額に見込む。
            let prior_spend = scan.funds.saturating_sub(remaining);
            let keep = (gun_stats.cost + carrier_reserve + prior_spend).saturating_sub(income);
            let budget = remaining.saturating_sub(keep);
            let arrival = core_arrival_turns(input, state, anchor);
            if let Some((vehicle, stats)) =
                pick_fillers(&scan.available_types, chart, &enemies, &arrival)
                    .into_iter()
                    .find(|(_, stats)| !stats.can_capture && stats.cost <= budget)
                && buy(
                    input,
                    state,
                    (vehicle, &stats),
                    anchor,
                    operation_kind,
                    mode,
                    &filler_reason(&scan.available_types, chart, &enemies, &arrival, false),
                )
            {
                bought_fillers.push(vehicle.as_str());
            }
        }
    } else {
        if let Some((gun_type, gun_stats)) = wanted_gun
            && buy(
                input,
                state,
                (*gun_type, gun_stats),
                anchor,
                operation_kind,
                mode,
                &gun_reason(&scan.available_types, chart, &enemies),
            )
        {
            reserved = carrier_reserve;
            core_choice = "gun";
        } else {
            // 砲台を買わない手番は、主戦場へ最も早く着く兵種のうち、毎手番の収入と手元の資金で
            // 買える最も打たれ強い直接戦闘部隊を 1 両買う。
            let arrival = core_arrival_turns(input, state, anchor);
            let budget = income.min(state.allocation.remaining_funds());
            let types = &scan.available_types;
            if let Some((core_type, core_stats)) =
                pick_core_direct(types, chart, &enemies, budget, &arrival)
                && buy(
                    input,
                    state,
                    (core_type, &core_stats),
                    anchor,
                    operation_kind,
                    mode,
                    &core_reason(types, chart, &enemies, budget, &arrival),
                )
            {
                core_choice = core_type.as_str();
            }
        }

        // 2. 残りの資金で、占領部隊と車両を交互に買う。輸送車の分の資金と施設は残す。
        let arrival = core_arrival_turns(input, state, anchor);
        let fillers = pick_fillers(&scan.available_types, chart, &enemies, &arrival);
        // 買えなかった兵種は、この手番はもう買わない（他の兵種の補充は続ける）。
        let mut exhausted = vec![false; fillers.len()];
        loop {
            let mut progressed = false;
            for (index, (filler_type, filler_stats)) in fillers.iter().enumerate() {
                let spendable = state.allocation.remaining_funds().saturating_sub(reserved);
                if exhausted[index]
                    || spendable < filler_stats.cost
                    || !has_spare_facility(input, state, reserved)
                {
                    continue;
                }
                // 車両は、空き施設 1 つあたりの資金で買える中心の部隊と同じ選び方の兵種に上げる。
                // 資金が先に尽きる盤面では 1 つあたりの資金が最も安い車両に届かず、安い車両のまま。
                // 施設が先に尽きる盤面では、安い車両で施設を埋めると資金が余るので、強い車両を買う。
                // 占領部隊は占領の速さが値打ちなので、高い兵種に上げない。
                let upgraded = (!filler_stats.can_capture)
                    .then(|| {
                        let share = spendable / fill_facility_count(input, state, reserved);
                        let arrival = core_arrival_turns(input, state, anchor);
                        let types = &scan.available_types;
                        let picked = pick_core_direct(types, chart, &enemies, share, &arrival)?;
                        let why = core_reason(types, chart, &enemies, share, &arrival);
                        Some((picked, why))
                    })
                    .flatten();
                let cheapest;
                let (filler_type, filler_stats, why) = match &upgraded {
                    Some(((unit_type, stats), why)) => (unit_type, stats, why),
                    None => {
                        let capture = filler_stats.can_capture;
                        let types = &scan.available_types;
                        cheapest = filler_reason(types, chart, &enemies, &arrival, capture);
                        (filler_type, filler_stats, &cheapest)
                    }
                };
                if !buy(
                    input,
                    state,
                    (*filler_type, filler_stats),
                    anchor,
                    operation_kind,
                    mode,
                    why,
                ) {
                    exhausted[index] = true;
                    continue;
                }
                bought_fillers.push(filler_type.as_str());
                progressed = true;
            }
            if !progressed {
                break;
            }
        }
    }
    if diagnostics_enabled() {
        eprintln!(
            "FRONT-FORCE {}",
            serde_json::json!({
                "turn": input.turn, "player": player_id.0, "anchor": [anchor.x, anchor.y],
                "funds": scan.funds, "income": income, "idle_guns": idle_guns,
                "screen_site": screen_site.map(|p| [p.x,p.y]), "screen_ready": ready,
                "guns": guns_owned, "carriers": carriers, "core": core_choice, "saving": saving_for_gun, "front_fixed": front_fixed,
                "fillers": bought_fillers, "left": state.allocation.remaining_funds(),
            })
        );
    }
}

/// 補充に使える空き施設の数（1 以上）。輸送車の分の資金を残す手番は、輸送車の施設を 1 つ除く。
fn fill_facility_count(
    input: &ProductionInputs<'_>,
    state: &ProductionState,
    reserved: u32,
) -> u32 {
    let free = input
        .scan
        .free_facilities
        .iter()
        .filter(|(position, _)| !state.allocation.is_facility_used(position))
        .count()
        .saturating_sub(usize::from(reserved > 0))
        .max(1);
    u32::try_from(free).unwrap_or(u32::MAX)
}

/// 部隊をもう 1 つ買っても、輸送車の分の施設が残るか。
///
/// 輸送車の分の資金を残す手番（`reserved > 0`）は、輸送車を作れる空き施設も 1 つ残す。
/// 残さないと、資金はあっても施設が無くて、この手番の砲台に輸送車が付かない。
fn has_spare_facility(
    input: &ProductionInputs<'_>,
    state: &ProductionState,
    reserved: u32,
) -> bool {
    if reserved == 0 {
        return true;
    }
    let scan = input.scan;
    let Some((carrier_type, _)) = scan
        .available_types
        .iter()
        .find(|(_, stats)| is_artillery_carrier(stats))
    else {
        return true;
    };
    let free_for_carrier = scan
        .free_facilities
        .iter()
        .filter(|(position, terrain)| {
            !state.allocation.is_facility_used(position)
                && scan.can_produce(*terrain, *carrier_type)
        })
        .count();
    free_for_carrier > 1
}

/// 中心の部隊の候補それぞれが、空いている施設から主戦場の地点へ着くまでの最も少ない手番。
fn core_arrival_turns(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
    anchor: GridPosition,
) -> HashMap<UnitType, u32> {
    let scan = input.scan;
    let mut turns_by_type = HashMap::default();
    for (unit_type, stats) in scan
        .available_types
        .iter()
        .filter(|(_, stats)| is_direct_ground_combat(stats) && !stats.can_capture)
    {
        let turns = scan
            .free_facilities
            .iter()
            .filter(|(position, terrain)| {
                !state.allocation.is_facility_used(position)
                    && scan.can_produce(*terrain, *unit_type)
            })
            .filter_map(|(position, _)| {
                property_control::capture_arrival_turns(
                    &scan.map,
                    &scan.master_data,
                    (position.x, position.y),
                    (anchor.x, anchor.y),
                    stats.movement_type,
                    stats.max_movement,
                    stats.max_fuel,
                    input.player_id,
                    &mut state.ctx.action_turns,
                )
            })
            .min();
        if let Some(turns) = turns {
            turns_by_type.insert(*unit_type, turns);
        }
    }
    turns_by_type
}

/// 1 部隊を、主戦場の地点へ着く手番が最も少ない空き施設で確保し、購入と trace を積む。
/// 機動部隊を量産する場合は、間接部隊が主戦場を射程に収められる施設も候補にする。
fn buy(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
    (unit_type, stats): (UnitType, &UnitStats),
    anchor: GridPosition,
    operation_kind: OperationKind,
    mode: FrontForceMode,
    why: &TypeChoice,
) -> bool {
    let scan = input.scan;
    let allocation = &state.allocation;
    let action_turns = &mut state.ctx.action_turns;
    let candidates: Vec<_> = scan
        .free_facilities
        .iter()
        .filter(|(position, terrain)| {
            !allocation.is_facility_used(position) && scan.can_produce(*terrain, unit_type)
        })
        .filter_map(|(position, _)| {
            let turns = property_control::capture_arrival_turns(
                &scan.map,
                &scan.master_data,
                (position.x, position.y),
                (anchor.x, anchor.y),
                stats.movement_type,
                stats.max_movement,
                stats.max_fuel,
                input.player_id,
                action_turns,
            );
            // 自走する間接部隊は主戦場の地形に進入できなくても、射程内まで到達できれば支援できる。
            // 地形で到達できる施設を調べるため、通常の到着判定と同様に一時的な占有は無視する。
            let turns = turns.or_else(|| {
                if mode != FrontForceMode::Mobile || stats.min_range <= 1 || is_ferried_gun(stats) {
                    return None;
                }
                crate::ai::turn_distance::calculate_action_distance_to_range(
                    &scan.map,
                    &scan.master_data,
                    &HashMap::default(),
                    (position.x, position.y),
                    (anchor.x, anchor.y),
                    stats.movement_type,
                    stats.max_movement,
                    stats.max_fuel,
                    stats.min_range,
                    stats.max_range,
                    input.player_id,
                    action_turns,
                )
                .map(|d| d.turns)
            });
            // 砲台は後の段で輸送車を手配するため、自力で着けない施設も最後に候補にする。
            let turns = match turns {
                Some(turns) => turns,
                None if is_ferried_gun(stats) => u32::MAX,
                None => return None,
            };
            Some((turns, *position))
        })
        .collect();
    let facility = candidates
        .iter()
        .min_by_key(|(turns, position)| (*turns, position.y, position.x))
        .map(|(_, position)| *position);
    let Some(facility) = facility else {
        return false;
    };
    let compared = why.at_site(unit_type, facility, |candidate| {
        if candidate == unit_type {
            let key = |turns: u32| {
                // 兵種を選ぶときに比べた、最も早い施設からの手番とは別の値
                let key = Key::lower("その施設から前線に着くまでの手番", turns);
                if turns == u32::MAX {
                    key.with_text("輸送車が要る")
                } else {
                    key
                }
            };
            return candidates
                .iter()
                .map(|(turns, at)| (*at, Some(key(*turns))))
                .collect();
        }
        // ほかの兵種の施設は選んでいない。同じ施設を優先して、作れる所を 1 つ示す
        let free = scan
            .free_facilities
            .iter()
            .filter(|(at, terrain)| {
                !allocation.is_facility_used(at) && scan.can_produce(*terrain, candidate)
            })
            .map(|(at, _)| *at);
        free.min_by_key(|at| (*at != facility, at.y, at.x))
            .map(|at| (at, None))
            .into_iter()
            .collect()
    });
    let remaining_funds_before = state.allocation.remaining_funds();
    if state.allocation.try_claim(facility, stats.cost, 0).is_err() {
        return false;
    }
    let slot_kind = if stats.can_capture {
        SlotKind::Capture
    } else {
        SlotKind::Combat
    };
    note_purchase(|| compared);
    // 購入と trace は 1 対 1 で積む（砲台の施設の付け替えが trace の地点を読む）。
    state.plan_trace.steps.push(ProductionStepTrace {
        operation_kind,
        operation_anchor: anchor,
        slot_kind,
        deficit_before: 0.0,
        deficit_after: 0.0,
        remaining_funds_before,
        decision: ProductionDecision::ProducedImmediateReinforcement {
            unit_type,
            cost: stats.cost,
            facility,
        },
    });
    state.commands.push(PlannedProduction {
        command: ProduceUnitCommand {
            player_id: input.player_id,
            target_x: facility.x,
            target_y: facility.y,
            unit_type,
        },
        role: slot_kind,
        cost: stats.cost,
        purpose: PurchasePurpose::Mobilization,
        deployment: None,
        capture_intent: None,
    });
    true
}

#[cfg(test)]
mod tests;
