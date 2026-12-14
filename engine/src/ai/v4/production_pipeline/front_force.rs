//! 前線の編成で買う生産（試験、`OPENWARS_V4_FRONT_FORCE=1`、既定オフ）。
//!
//! 作戦ごとの部隊計画（rolling plan）は、作戦ごとに今見えている敵を倒す組み合わせを選ぶ。
//! そのため、1 手番の資金を 1 つの作戦がすべて使い、作戦が手番ごとに入れ替わって兵種が散らばる。
//! ここでは主戦場を軸に、占領の需要（既存の段）を確保した後、毎手番、次の順で買う。
//!
//! 主戦場が固定されず、歩兵だけが進入できる都市をロケットで支援できる場合は、
//! ロケット・軽歩兵・装甲車・軽歩兵を繰り返し買う。それ以外で主戦場が固定されず、
//! 敵の占領役が過半数で収入不足か中立拠点の需要があれば、ロケット・軽歩兵・装甲車を
//! 順に買う。残りの場合は、資金より先に要るもの（`need`）を決めてから、次の順で買う。
//! 資金の端数で前衛や砲台の購入が入れ替わらないよう、端数は軽歩兵だけで埋める。
//!
//! 1. 砲台: 置き場所が残り、据えてから 4 手番で価格（輸送車込み）を回収でき、守りが足りて
//!    いれば買う。守りは、砲台が主戦場へ着くまでに着ける直接戦闘の部隊（軽歩兵も含む）で数え、
//!    前衛の必要数（進軍路の幅 + 1、最低 3）に届けば足りているとする。資金が足りなければ、
//!    次の収入で埋まる差額だけを残す。
//! 2. 前衛の車両: 主戦場へ着ける最も安い直接戦闘の車両を、前衛の必要数に足りない分だけ買う。
//! 3. 端数: 残りの資金と施設を、最も安い占領部隊（軽歩兵）で埋める。
//!
//! 砲台の輸送車は既存の段（`artillery_carriers`）が付けるので、砲台を買う手番は輸送車の分の
//! 資金と施設を残す。生産する施設は、主戦場の地点へ着くまでの手番が最も少ない施設を選ぶ。
//!
//! map_20（P2、P1 の購入は人間ログに固定、seed 1〜16、T34）で確かめた形。
//! - 残りの資金を安い部隊で使い切らずに貯めると、T34 の P1 残存が悪くなった（2.75 → 7.50）。
//!   P1 は安い歩兵を攻めに出てきて砲台の射程へ入るので、歩兵の数が砲台の戦果を支えている。
//! - 砲台の手番にも中心の部隊を買うと、補充の数が減って悪くなった（0.88 → 2.88）。

use super::*;
use crate::ai::v4::artillery_ferry::{is_artillery_carrier, is_ferried_gun};
use crate::ai::v4::rolling_plan::is_non_combat_transport;

/// 資金より先に決める必要数と砲台の判断。
mod need;

/// 試験スイッチ。
pub(in crate::ai::v4) fn front_force_enabled() -> bool {
    std::env::var_os("OPENWARS_V4_FRONT_FORCE").is_some()
}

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

/// 買う砲台の兵種。今いる敵への打撃の平均が費用あたりで最も大きい、輸送車で運ぶ砲。
pub(super) fn pick_gun(
    available: &[(UnitType, UnitStats)],
    chart: &DamageChart,
    enemies: &[UnitSnapshot],
) -> Option<(UnitType, UnitStats)> {
    available
        .iter()
        .filter(|(_, stats)| is_ferried_gun(stats) && stats.cost > 0)
        .filter_map(|(unit_type, stats)| {
            let damage = mean_damage_to(chart, *unit_type, enemies);
            (damage > 0).then_some((damage, unit_type, stats))
        })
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

/// 前線の押し上げと敵防衛線（間接砲台・主力）の突破に使う直接戦闘車両を選ぶ。
/// 軽歩兵や装甲車のような低火力偵察車両（平均与ダメ 35 未満）を除き、
/// 到着手番あたりの突破力が高い車両（標準データでは中戦車）を選定する。
fn pick_assault_direct(
    available: &[(UnitType, UnitStats)],
    chart: &DamageChart,
    enemies: &[UnitSnapshot],
    arrival: &HashMap<UnitType, u32>,
) -> Option<(UnitType, UnitStats)> {
    let hard_targets: Vec<UnitSnapshot> = enemies
        .iter()
        .filter(|e| e.stats.min_range > 1 || !e.stats.can_capture)
        .cloned()
        .collect();
    let target_slice = if hard_targets.is_empty() {
        enemies
    } else {
        &hard_targets
    };
    available
        .iter()
        .filter(|(unit_type, stats)| {
            is_direct_ground_combat(stats)
                && !stats.can_capture
                && stats.cost > 0
                && !is_artillery_carrier(stats)
                && arrival.contains_key(unit_type)
        })
        .filter_map(|(unit_type, stats)| {
            let dmg = mean_damage_to(chart, *unit_type, target_slice);
            let turns = arrival.get(unit_type).copied()?;
            (dmg >= 35).then_some((dmg, turns, unit_type, stats))
        })
        .max_by(|(ld, lt, ltype, lstats), (rd, rt, rtype, rstats)| {
            let l_score = ld.saturating_mul(100) / (*lt).max(1);
            let r_score = rd.saturating_mul(100) / (*rt).max(1);
            let l_taken = mean_damage_from(chart, **ltype, target_slice);
            let r_taken = mean_damage_from(chart, **rtype, target_slice);
            l_score
                .cmp(&r_score)
                .then_with(|| r_taken.cmp(&l_taken))
                .then_with(|| rstats.cost.cmp(&lstats.cost))
                .then_with(|| rtype.as_str().cmp(ltype.as_str()))
        })
        .map(|(_, _, unit_type, stats)| (*unit_type, stats.clone()))
}

fn unused_free_facilities(input: &ProductionInputs<'_>, state: &ProductionState) -> usize {
    input
        .scan
        .free_facilities
        .iter()
        .filter(|(pos, _)| !state.allocation.is_facility_used(pos))
        .count()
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

/// `plan_urgent_captures` の要求リストを順次確保し、命令とトレースに積む。
fn issue_urgent_capture_requests(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
    requests: Vec<need::UrgentCaptureRequest>,
    capture_type: UnitType,
    capture_unit: &UnitStats,
) {
    let island_map =
        (!requests.is_empty()).then(|| crate::ai::islands::IslandMap::analyze(&input.scan.map));
    for req in requests {
        let remaining_funds_before = state.allocation.remaining_funds();
        if remaining_funds_before < capture_unit.cost {
            break;
        }
        if state
            .allocation
            .try_claim(req.facility, capture_unit.cost, 0)
            .is_err()
        {
            continue;
        }
        state.plan_trace.steps.push(ProductionStepTrace {
            operation_kind: OperationKind::Capture,
            operation_anchor: req.target,
            slot_kind: SlotKind::Capture,
            deficit_before: 0.0,
            deficit_after: 0.0,
            remaining_funds_before,
            decision: ProductionDecision::ProducedImmediateReinforcement {
                unit_type: capture_type,
                cost: capture_unit.cost,
                facility: req.facility,
            },
        });
        let command = ProduceUnitCommand {
            player_id: input.player_id,
            target_x: req.facility.x,
            target_y: req.facility.y,
            unit_type: capture_type,
        };
        let capture_intent = island_map
            .as_ref()
            .and_then(|map| map.get_island_at(&req.target))
            .map(
                |island| crate::ai::v4::campaign_execution::CampaignProductionIntent {
                    command: command.clone(),
                    island_id: island.id,
                    role: crate::ai::v4::campaign_execution::CampaignProductionRole::Capture,
                    mission_target: Some(req.target),
                },
            );
        state.commands.push(PlannedProduction {
            command,
            role: SlotKind::Capture,
            cost: capture_unit.cost,
            purpose: PurchasePurpose::Mobilization,
            deployment: None,
            capture_intent,
        });
    }
}

/// 購入できない兵種を飛ばし、資金か到達可能な施設が尽きるまで繰り返す。
/// 機動力重視の盤面では、中盤以降も占領役が枯渇しないよう、1 周目（主力のロケット・歩兵・装甲車）を
/// 確保したあと、2 周目の高価な部隊で資金を使い切る前に未所有拠点向けの軽歩兵を補う。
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
    let mut round = 0_u32;
    loop {
        let before = state.commands.len();
        for (kind, stats) in candidates[..count].iter().flatten().copied() {
            if state.allocation.remaining_funds() >= stats.cost {
                buy(input, state, (*kind, stats), anchor, operation_kind, mode);
            }
        }
        round += 1;
        if round == 1 {
            let scan = input.scan;
            if !scan.open_properties.is_empty()
                && let Some((filler_type, filler_stats)) =
                    cheapest_capture_unit(&scan.available_types)
            {
                let unused_count = scan
                    .free_facilities
                    .iter()
                    .filter(|(pos, terrain)| {
                        !state.allocation.is_facility_used(pos)
                            && scan.can_produce(*terrain, filler_type)
                    })
                    .count();
                let fill_count = unused_count.saturating_sub(2);
                for _ in 0..fill_count {
                    if state.allocation.remaining_funds() < filler_stats.cost
                        || !buy(
                            input,
                            state,
                            (filler_type, &filler_stats),
                            anchor,
                            operation_kind,
                            mode,
                        )
                    {
                        break;
                    }
                }
            }
        }
        if state.commands.len() == before {
            break;
        }
    }
}

/// 盤面上の中立拠点一覧を返す（標準走査では `open_properties` から敵所有を除いた座標）。
fn neutral_properties(input: &ProductionInputs<'_>) -> Vec<GridPosition> {
    let scan = input.scan;
    if !scan.neutral_properties.is_empty() {
        return scan.neutral_properties.clone();
    }
    let Some(extras) = input.unified_capture_extras else {
        return Vec::new();
    };
    scan.open_properties
        .iter()
        .copied()
        .filter(|pos| {
            !extras
                .enemy_properties
                .iter()
                .any(|(enemy, _)| enemy == pos)
        })
        .collect()
}

/// 緊急中立占領（敵より先に確保でき、既存占領役で未カバーの中立拠点）を生産する。
/// 前線用に空き施設を 1 つ残す（ただし自軍 0 体のときは全滅回避のため最低 1 体確保）。
pub(super) fn allocate_urgent_captures(input: &ProductionInputs<'_>, state: &mut ProductionState) {
    let scan = input.scan;
    let Some((capture_type, capture_unit)) = cheapest_capture_unit(&scan.available_types) else {
        return;
    };
    let neutrals = neutral_properties(input);
    let unused_facilities: Vec<(GridPosition, Terrain)> = scan
        .free_facilities
        .iter()
        .filter(|(pos, _)| !state.allocation.is_facility_used(pos))
        .copied()
        .collect();
    let plan = need::plan_urgent_captures(
        &scan.map,
        &scan.master_data,
        &capture_unit,
        &unused_facilities,
        &neutrals,
        &scan.my_units,
        &scan.enemy_units,
        scan.capital_position,
        1,
    );
    if diagnostics_enabled() {
        let own_capturers = scan
            .my_units
            .iter()
            .filter(|unit| unit.stats.can_capture)
            .count();
        let enemies = scan
            .enemy_units
            .iter()
            .filter(|enemy| is_ground(&enemy.stats))
            .count();
        let targets: Vec<[usize; 2]> = plan
            .requests
            .iter()
            .map(|r| [r.target.x, r.target.y])
            .collect();
        let facilities: Vec<[usize; 2]> = plan
            .requests
            .iter()
            .map(|r| [r.facility.x, r.facility.y])
            .collect();
        eprintln!(
            "FRONT-FORCE-CAPTURE {}",
            serde_json::json!({
                "turn": input.turn,
                "player": input.player_id.0,
                "enemies": enemies,
                "own_units": scan.my_units.len(),
                "own_capturers": own_capturers,
                "funds": scan.funds,
                "free_facilities": scan.free_facilities.len(),
                "total_neutrals": plan.total_neutrals,
                "winnable_neutrals": plan.winnable_neutrals,
                "covered_by_existing": plan.covered_by_existing,
                "requested": plan.requests.len(),
                "targets": targets,
                "facilities": facilities,
            })
        );
    }
    issue_urgent_capture_requests(input, state, plan.requests, capture_type, &capture_unit);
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
    let enemies = scan
        .enemy_units
        .iter()
        .filter(|enemy| is_ground(&enemy.stats))
        .cloned()
        .collect::<Vec<_>>();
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
    // 敵が見えない手番（先攻 T1 等）は、まだ盤面に自軍が 0 体なら全滅回避と初期展開のため
    // 主戦場・中立拠点向けに軽歩兵を必要数だけ出して終える。既に展開済みなら買わない。
    if enemies.is_empty() {
        let has_deployed_units = !scan.my_units.is_empty() || !scan.ferried_units.is_empty();
        if !has_deployed_units
            && let Some((filler_type, filler_stats)) = cheapest_capture_unit(&scan.available_types)
        {
            let width = scan
                .reference_capture_unit()
                .zip(scan.capital_position)
                .map_or(1, |(capture_unit, own_capital)| {
                    need::route_width(
                        &scan.map,
                        &scan.master_data,
                        capture_unit,
                        anchor,
                        own_capital,
                    )
                });
            let target = need::screen_target(width);
            for _ in 0..target {
                if state.allocation.remaining_funds() < filler_stats.cost
                    || !buy(
                        input,
                        state,
                        (filler_type, &filler_stats),
                        anchor,
                        operation_kind,
                        FrontForceMode::Standard,
                    )
                {
                    break;
                }
            }
            // 中立拠点や作戦の占領要求数に満たない場合は、残りの工場で初期占領歩兵を補充する。
            let capture_need = state
                .operations
                .iter()
                .map(|op| op.slots.capture_units as usize)
                .sum::<usize>()
                .max(neutral_properties(input).len());
            let planned_capturers = state
                .commands
                .iter()
                .filter(|c| {
                    scan.available_types
                        .iter()
                        .find(|(t, _)| *t == c.command.unit_type)
                        .is_some_and(|(_, s)| s.can_capture)
                })
                .count();
            let extra_capturers = capture_need.saturating_sub(planned_capturers);
            for _ in 0..extra_capturers {
                if state.allocation.remaining_funds() < filler_stats.cost
                    || !buy(
                        input,
                        state,
                        (filler_type, &filler_stats),
                        anchor,
                        operation_kind,
                        FrontForceMode::Standard,
                    )
                {
                    break;
                }
            }
        }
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
    let gun = carrier
        .as_ref()
        .and_then(|_| pick_gun(&scan.available_types, chart, &enemies));
    let mobile_guns_owned = scan
        .my_units
        .iter()
        .filter(|unit| {
            is_ferried_gun(&unit.stats)
                && !artillery_carriers::is_stationary_defense_gun(scan, unit)
        })
        .count()
        + scan.ferried_units.len();
    let carriers = scan
        .my_units
        .iter()
        .filter(|unit| is_artillery_carrier(&unit.stats))
        .count();
    // 輸送車が移動砲台の数に足りないときは、輸送車の分を残す（既存の段が後で買う）。
    let carrier_reserve = match (&gun, &carrier) {
        (Some(_), Some(carrier)) if carriers < mobile_guns_owned + 1 => carrier.cost,
        _ => 0,
    };

    // --- 1. 資金より先に、要るものを決める ---
    // 前衛の必要数 = 進軍路の幅（地形だけで測る）+ 1、最低 3。
    let width = scan
        .reference_capture_unit()
        .zip(scan.capital_position)
        .map_or(1, |(capture_unit, own_capital)| {
            need::route_width(
                &scan.map,
                &scan.master_data,
                capture_unit,
                anchor,
                own_capital,
            )
        });
    let target = need::screen_target(width);
    // 前に立つ部隊: 他の方面に割り当て済みでない自軍と、この手番に既に積んだ購入。主戦場への到着手番を添える。
    let front_units = front_units(input, state, anchor);
    let vehicle_shortfall =
        target.saturating_sub(need::screen_count(&front_units, u32::MAX, false));
    // 砲台は「着いて据わったとき」の盤面で評価する（接触地点・前衛が揃うまでの待ち・4 手番の回収）。
    let needed_for_gun = gun
        .as_ref()
        .map_or(0, |(_, stats)| stats.cost.saturating_add(carrier_reserve));
    let forecast = match (&gun, &carrier) {
        (Some((_, gun_stats)), Some(truck)) => gun_forecast(
            input,
            state,
            anchor,
            &enemies,
            gun_stats,
            truck,
            mobile_guns_owned,
            needed_for_gun,
            income,
            target,
        ),
        _ => None,
    };
    // 砲台か輸送車を作れない、または見積もれない盤面では、砲台は買えない。
    let decision = forecast
        .as_ref()
        .map_or(need::GunDecision::GiveUp, |forecast| forecast.decision);
    let def_candidate = gun.as_ref().and_then(|(_, gun_stats)| {
        evaluate_defense_gun(
            input,
            state,
            registry,
            &enemies,
            gun_stats,
            carrier.as_ref(),
            forecast.as_ref(),
        )
    });

    // --- 2. 砲台: 防衛副方面と主攻を比較し、買うか、資金が足りなければ砲台と輸送車の分だけ残す ---
    let has_units_after_turn =
        !scan.my_units.is_empty() || !scan.ferried_units.is_empty() || !state.commands.is_empty();
    // 資金の予約（以降の購入で使わない額）と、施設の予約（輸送車の施設を残すか）。
    let mut funds_reserved = 0_u32;
    let mut facility_reserve = 0_u32;
    let mut gun_bought = false;
    let mut defense_gun_bought = false;
    // 既に輸送車に積まれたまま前線へ降ろせていない砲台が前線幅以上滞留しているときは、
    // 主攻の追加砲台を待って突破主力へ資金を回す（立ち上げ期と据え置き防衛砲は止めない）。
    let ferried_guns = scan.ferried_units.len();
    let ferry_congested = mobile_guns_owned >= 6 && ferried_guns >= (width as usize * 2).max(6);
    let main_wants = decision == need::GunDecision::Buy && !ferry_congested;
    let prefer_defense = match (&def_candidate, forecast.as_ref(), main_wants) {
        (Some((_, df, def_guns)), Some(mf), true) => {
            (*def_guns == 0 && mobile_guns_owned > 0)
                || (df.payback.saturating_mul(mf.price) > mf.payback.saturating_mul(df.price))
        }
        (Some(_), _, false) => true,
        _ => false,
    };
    if prefer_defense
        && let (Some((gun_type, gun_stats)), Some((def_anchor, def_forecast, _))) =
            (gun.as_ref(), def_candidate.as_ref())
    {
        let remaining = state.allocation.remaining_funds();
        let def_priorities = sorted_priority_enemies(&scan.map, &enemies, *def_anchor, false, 8);
        if def_forecast.stationary
            && let Some(fac) = def_forecast.best_facility
        {
            if remaining >= gun_stats.cost
                && state.allocation.try_claim(fac, gun_stats.cost, 0).is_ok()
            {
                state.plan_trace.steps.push(ProductionStepTrace {
                    operation_kind: OperationKind::Defense,
                    operation_anchor: *def_anchor,
                    slot_kind: SlotKind::Combat,
                    deficit_before: 0.0,
                    deficit_after: 0.0,
                    remaining_funds_before: remaining,
                    decision: ProductionDecision::ProducedImmediateReinforcement {
                        unit_type: *gun_type,
                        cost: gun_stats.cost,
                        facility: fac,
                    },
                });
                state.commands.push(PlannedProduction {
                    command: ProduceUnitCommand {
                        player_id,
                        target_x: fac.x,
                        target_y: fac.y,
                        unit_type: *gun_type,
                    },
                    role: SlotKind::Combat,
                    cost: gun_stats.cost,
                    purpose: PurchasePurpose::Mobilization,
                    deployment: Some(make_front_deployment(
                        *def_anchor,
                        SlotKind::Combat,
                        def_priorities,
                    )),
                    capture_intent: None,
                });
                state.stationary_defense_guns.insert(fac);
                registry
                    .pending_defense_guns
                    .entry(player_id)
                    .or_default()
                    .push((fac, *def_anchor));
                defense_gun_bought = true;
            }
        } else {
            let needed = gun_stats.cost + carrier_reserve;
            if remaining >= needed
                && (carrier_reserve == 0 || has_spare_facility(input, state, carrier_reserve))
                && buy_with_priority(
                    input,
                    state,
                    (*gun_type, gun_stats),
                    *def_anchor,
                    OperationKind::Defense,
                    mode,
                    def_priorities,
                )
            {
                if let Some(last) = state.commands.last() {
                    registry
                        .pending_defense_guns
                        .entry(player_id)
                        .or_default()
                        .push((
                            GridPosition {
                                x: last.command.target_x,
                                y: last.command.target_y,
                            },
                            *def_anchor,
                        ));
                }
                funds_reserved = carrier_reserve;
                facility_reserve = carrier_reserve;
                defense_gun_bought = true;
            }
        }
    }
    if !defense_gun_bought
        && main_wants
        && let Some((gun_type, gun_stats)) = gun.as_ref()
    {
        let needed = gun_stats.cost + carrier_reserve;
        let remaining = state.allocation.remaining_funds();
        if remaining >= needed
            && (carrier_reserve == 0 || has_spare_facility(input, state, carrier_reserve))
            && buy(
                input,
                state,
                (*gun_type, gun_stats),
                anchor,
                operation_kind,
                mode,
            )
        {
            gun_bought = true;
            funds_reserved = carrier_reserve;
            facility_reserve = carrier_reserve;
            // 据える置き場所を残し、施設の選び直し（輸送車の手当て）で置き場所への早さを比べる。
            if let Some(forecast) = forecast.as_ref()
                && !forecast.site_cells.is_empty()
            {
                state
                    .ferried_gun_sites
                    .insert(state.commands.len() - 1, forecast.site_cells.clone());
            }
        } else if saves_for_gun(true, has_units_after_turn, remaining, income, needed) {
            // 次の手番の収入で差額を埋めるので、今残すのは「必要額 − 次の収入」だけ。
            // 残りは軽歩兵の補充に回し、貯める手番でも前線への補充を止めない。
            funds_reserved = needed.saturating_sub(income);
        }
    }
    // 砲台を買った手番は、前衛の派遣先（進軍路の集結点）を記録し、輸送中の組の不足も引き継ぐ。
    let screen_site = record_gun_team(
        input,
        registry,
        anchor,
        front_fixed,
        carrier.is_some(),
        gun_bought,
        mobile_guns_owned,
    );

    // --- 2b. 占領役枯渇の安全弁: 未所有拠点があり占領役が 2 体未満なら先に補充する ---
    let mut safety_infantry = 0_u32;
    if !scan.open_properties.is_empty()
        && let Some((filler_type, filler_stats)) = cheapest_capture_unit(&scan.available_types)
    {
        let capturer_types: HashSet<UnitType> = scan
            .available_types
            .iter()
            .filter(|(_, stats)| stats.can_capture)
            .map(|(unit_type, _)| *unit_type)
            .collect();
        let existing_capturers = scan
            .my_units
            .iter()
            .filter(|unit| unit.stats.can_capture)
            .count();
        let planned_capturers = state
            .commands
            .iter()
            .filter(|planned| capturer_types.contains(&planned.command.unit_type))
            .count();
        let mut total_capturers = existing_capturers + planned_capturers;
        while total_capturers < 2
            && state
                .allocation
                .remaining_funds()
                .saturating_sub(funds_reserved)
                >= filler_stats.cost
            && has_spare_facility(input, state, facility_reserve)
            && buy(
                input,
                state,
                (filler_type, &filler_stats),
                anchor,
                operation_kind,
                mode,
            )
        {
            total_capturers += 1;
            safety_infantry += 1;
        }
    }

    // --- 3. 前衛の車両: 不足分を、予約を除いた資金と空き施設の範囲で買う ---
    let arrival = core_arrival_turns(input, state, anchor);
    let screen_candidate = need::screen_unit_type(&scan.available_types, chart, &enemies, &arrival);
    let mut vehicles_bought = 0_u32;
    if let Some((screen_type, screen_stats)) = screen_candidate.as_ref() {
        while vehicles_bought < vehicle_shortfall
            && state
                .allocation
                .remaining_funds()
                .saturating_sub(funds_reserved)
                >= screen_stats.cost
            && has_spare_facility(input, state, facility_reserve)
            && buy(
                input,
                state,
                (*screen_type, screen_stats),
                anchor,
                operation_kind,
                mode,
            )
        {
            vehicles_bought += 1;
        }
    }

    // --- 3b. 突破・押し上げ用の直接主力: 砲台を買わず貯金中でもない手番で前線パイプラインを補う ---
    let hard_enemies: Vec<UnitSnapshot> = enemies
        .iter()
        .filter(|e| e.stats.min_range > 1 || !e.stats.can_capture)
        .cloned()
        .collect();
    let hard_enemy_count = hard_enemies.len();
    if !gun_bought
        && !defense_gun_bought
        && funds_reserved == 0
        && (mobile_guns_owned >= 2 || decision != need::GunDecision::Buy)
        && hard_enemy_count > 0
        && let Some((assault_type, assault_stats)) =
            pick_assault_direct(&scan.available_types, chart, &enemies, &arrival)
    {
        let lead_turns = arrival.get(&assault_type).copied().unwrap_or(3).clamp(2, 6) as usize;
        let assault_target = (width as usize + lead_turns).max(hard_enemy_count);
        let owned_assault = scan
            .my_units
            .iter()
            .filter(|u| {
                is_direct_ground_combat(&u.stats)
                    && !u.stats.can_capture
                    && u.stats.cost >= assault_stats.cost
            })
            .count();
        let max_buy = assault_target.saturating_sub(owned_assault).min(3);
        let min_free = 2 + usize::from(facility_reserve > 0);
        let assault_priorities = sorted_priority_enemies(&scan.map, &hard_enemies, anchor, true, 8);
        for _ in 0..max_buy {
            if unused_free_facilities(input, state) <= min_free
                || state
                    .allocation
                    .remaining_funds()
                    .saturating_sub(funds_reserved)
                    < assault_stats.cost
                || !buy_with_priority(
                    input,
                    state,
                    (assault_type, &assault_stats),
                    anchor,
                    operation_kind,
                    mode,
                    assault_priorities.clone(),
                )
            {
                break;
            }
        }
    }

    // --- 4. 端数: 残りは最も安い占領部隊（軽歩兵）で埋める ---
    let mut infantry_bought = safety_infantry;
    if let Some((filler_type, filler_stats)) = cheapest_capture_unit(&scan.available_types) {
        while state
            .allocation
            .remaining_funds()
            .saturating_sub(funds_reserved)
            >= filler_stats.cost
            && has_spare_facility(input, state, facility_reserve)
            && buy(
                input,
                state,
                (filler_type, &filler_stats),
                anchor,
                operation_kind,
                mode,
            )
        {
            infantry_bought += 1;
        }
    }
    if diagnostics_enabled() {
        let forecast_json = forecast.as_ref().map(|f| {
            serde_json::json!({
                "contact": [f.contact.x, f.contact.y], "sites": f.sites, "settle": f.settle_turns,
                "payback": f.payback, "price": f.price, "screens": f.screens,
                "screen_target": f.screen_target,
            })
        });
        eprintln!(
            "FRONT-FORCE {}",
            serde_json::json!({
                "turn": input.turn, "player": player_id.0, "anchor": [anchor.x, anchor.y],
                "route_width": width, "screen_target": target,
                "vehicle_shortfall": vehicle_shortfall, "gun_decision": format!("{decision:?}"),
                "gun_bought": gun_bought, "reserved": funds_reserved,
                "funds": scan.funds, "income": income,
                "screen_site": screen_site.map(|p| [p.x,p.y]),
                "guns": mobile_guns_owned, "carriers": carriers, "front_fixed": front_fixed,
                "defense_gun_bought": defense_gun_bought,
                "vehicles": vehicles_bought, "infantry": infantry_bought,
                "left": state.allocation.remaining_funds(), "forecast": forecast_json,
            })
        );
    }
}

/// 防衛副方面（`order.defend == true`）の砲台・据え置き防衛砲の需要を評価し、最も投資効率の高い
/// `Buy` 候補を返す（診断有効時は全防衛方面を `FRONT-FORCE-DEFENSE` へログ出力する）。
fn evaluate_defense_gun(
    input: &ProductionInputs<'_>,
    state: &ProductionState,
    registry: &V4RollingPlanRegistry,
    enemies: &[UnitSnapshot],
    gun_stats: &UnitStats,
    carrier: Option<&UnitStats>,
    main_forecast: Option<&need::GunForecast>,
) -> Option<(GridPosition, need::DefenseGunForecast, usize)> {
    let main_decision = main_forecast.map_or(need::GunDecision::GiveUp, |f| f.decision);
    let scan = input.scan;
    let posture = scan.route_posture.as_ref()?;
    let capture_unit = scan.reference_capture_unit()?;
    let own_capital = scan.capital_position?;
    let all_facilities: Vec<GridPosition> = scan
        .production_facilities
        .iter()
        .map(|(pos, _)| *pos)
        .collect();
    let unused_facilities: Vec<(GridPosition, Terrain)> = scan
        .free_facilities
        .iter()
        .filter(|(pos, _)| !state.allocation.is_facility_used(pos))
        .copied()
        .collect();
    let nearest_order_is = |pos: GridPosition, target: GridPosition| -> bool {
        posture
            .orders
            .iter()
            .min_by_key(|o| {
                (
                    scan.map
                        .distance(pos.x, pos.y, o.key_point.x, o.key_point.y),
                    o.key_point.y,
                    o.key_point.x,
                )
            })
            .is_some_and(|o| o.key_point == target)
    };
    let mut best: Option<(GridPosition, need::DefenseGunForecast, usize)> = None;
    for order in posture.orders.iter().filter(|o| o.defend) {
        let defend_enemies: Vec<UnitSnapshot> = enemies
            .iter()
            .filter(|enemy| nearest_order_is(enemy.pos, order.key_point))
            .cloned()
            .collect();
        let tracked = registry.defense_gun_anchors.get(&input.player_id);
        let all_guns: Vec<&UnitSnapshot> = scan
            .my_units
            .iter()
            .chain(&scan.ferried_units)
            .filter(|unit| is_ferried_gun(&unit.stats))
            .collect();
        let tracked_count = all_guns
            .iter()
            .filter(|unit| {
                let assigned = unit
                    .entity
                    .and_then(|e| tracked.and_then(|m| m.get(&e)))
                    .copied()
                    .unwrap_or(unit.pos);
                nearest_order_is(assigned, order.key_point)
            })
            .count();
        // まだ `update_gun_routes` に消費されていない pending の防衛砲台も二重カウントを避けて加算する。
        let pending_extra =
            registry
                .pending_defense_guns
                .get(&input.player_id)
                .map_or(0, |pending| {
                    pending
                        .iter()
                        .filter(|(fac, saved_anchor)| {
                            nearest_order_is(*saved_anchor, order.key_point)
                                && !all_guns.iter().any(|u| {
                                    u.pos == *fac
                                        && u.entity.is_none_or(|e| {
                                            tracked.is_none_or(|m| !m.contains_key(&e))
                                        })
                                })
                        })
                        .count()
                });
        let defend_guns = tracked_count + pending_extra;
        let def = need::forecast_defense_gun(
            &scan.map,
            &scan.master_data,
            capture_unit,
            &unused_facilities,
            &all_facilities,
            order.key_point,
            own_capital,
            gun_stats,
            carrier,
            &defend_enemies,
            &scan.damage_chart,
            defend_guns,
        );
        if diagnostics_enabled() {
            eprintln!(
                "FRONT-FORCE-DEFENSE {}",
                serde_json::json!({
                    "turn": input.turn,
                    "player": input.player_id.0,
                    "defend_anchor": [order.key_point.x, order.key_point.y],
                    "defend_enemies": defend_enemies.len(),
                    "defend_guns": defend_guns,
                    "contact": def.as_ref().map(|d| [d.contact.x, d.contact.y]),
                    "stationary": def.as_ref().map(|d| d.stationary),
                    "best_facility": def.as_ref().and_then(|d| d.best_facility.map(|p| [p.x, p.y])),
                    "sites": def.as_ref().map(|d| d.sites),
                    "settle": def.as_ref().map(|d| d.settle_turns),
                    "payback": def.as_ref().map(|d| d.payback),
                    "price": def.as_ref().map(|d| d.price),
                    "decision": def.as_ref().map(|d| format!("{:?}", d.decision)),
                    "main_payback": main_forecast.map(|f| f.payback),
                    "main_price": main_forecast.map(|f| f.price),
                    "main_decision": format!("{main_decision:?}"),
                })
            );
        }
        if let Some(df) = def
            && df.decision == need::GunDecision::Buy
        {
            let replace = match &best {
                None => true,
                Some((_, cur, _)) => {
                    df.payback.saturating_mul(cur.price) > cur.payback.saturating_mul(df.price)
                }
            };
            if replace {
                best = Some((order.key_point, df, defend_guns));
            }
        }
    }
    best
}

/// 砲台を「着いて据わったとき」の盤面で評価した見積もり（`need::forecast_gun`）。
/// 自軍首都・占領部隊が無い盤面では見積もれない（None）。
#[allow(clippy::too_many_arguments)]
fn gun_forecast(
    input: &ProductionInputs<'_>,
    state: &ProductionState,
    anchor: GridPosition,
    enemies: &[UnitSnapshot],
    gun: &UnitStats,
    carrier: &UnitStats,
    guns_owned: usize,
    needed_for_gun: u32,
    income: u32,
    screen_target: u32,
) -> Option<need::GunForecast> {
    let scan = input.scan;
    let capture_unit = scan.reference_capture_unit()?;
    let own_capital = scan.capital_position?;
    let facilities = scan
        .production_facilities
        .iter()
        .map(|(position, _)| *position)
        .collect::<Vec<_>>();
    // この手番に既に積んだ購入（緊急中立占領の軽歩兵など）。前衛として数える。
    let planned = state
        .commands
        .iter()
        .filter_map(|planned| {
            let (_, stats) = scan
                .available_types
                .iter()
                .find(|(kind, _)| *kind == planned.command.unit_type)?;
            Some((
                stats.clone(),
                GridPosition {
                    x: planned.command.target_x,
                    y: planned.command.target_y,
                },
            ))
        })
        .collect::<Vec<_>>();
    // 砲台（＋輸送車）を買った後の残額と翌手番以降の余剰収入で補充見込みの軽歩兵。
    let mut future_screens = Vec::new();
    if let Some((_, filler)) = cheapest_capture_unit(&scan.available_types)
        && filler.cost > 0
    {
        let reserved_fac = if needed_for_gun > gun.cost { 2 } else { 1 };
        let mut free_for_filler: Vec<GridPosition> = scan
            .free_facilities
            .iter()
            .filter(|(pos, terrain)| {
                !state.allocation.is_facility_used(pos)
                    && scan.can_produce(*terrain, filler.unit_type)
            })
            .map(|(pos, _)| *pos)
            .collect();
        free_for_filler.sort_by_key(|pos| {
            (
                scan.map.distance(pos.x, pos.y, anchor.x, anchor.y),
                pos.y,
                pos.x,
            )
        });
        let remaining = state.allocation.remaining_funds();
        if remaining >= needed_for_gun {
            let cap_now = free_for_filler.len().saturating_sub(reserved_fac);
            let count_now = ((remaining - needed_for_gun) / filler.cost) as usize;
            for &fac in free_for_filler.iter().take(cap_now.min(count_now)) {
                future_screens.push((filler.clone(), fac, 0_u32));
            }
        }
        let surplus_per_turn = income.saturating_sub(needed_for_gun);
        if surplus_per_turn >= filler.cost {
            let mut all_for_filler: Vec<GridPosition> = scan
                .production_facilities
                .iter()
                .filter(|(_, terrain)| scan.can_produce(*terrain, filler.unit_type))
                .map(|(pos, _)| *pos)
                .collect();
            all_for_filler.sort_by_key(|pos| {
                (
                    scan.map.distance(pos.x, pos.y, anchor.x, anchor.y),
                    pos.y,
                    pos.x,
                )
            });
            let cap_next = all_for_filler.len().saturating_sub(reserved_fac);
            let count_next = (surplus_per_turn / filler.cost) as usize;
            let limit = (screen_target as usize).saturating_add(2);
            for delay in 1..=2_u32 {
                if future_screens.len() >= limit {
                    break;
                }
                for &fac in all_for_filler.iter().take(cap_next.min(count_next)) {
                    future_screens.push((filler.clone(), fac, delay));
                    if future_screens.len() >= limit {
                        break;
                    }
                }
            }
        }
    }
    need::forecast_gun(&need::ForecastInput {
        map: &scan.map,
        master_data: &scan.master_data,
        capture_unit,
        facilities: &facilities,
        anchor,
        own_capital,
        gun,
        carrier,
        enemies,
        own_units: &scan.my_units,
        planned: &planned,
        future_screens: &future_screens,
        chart: &scan.damage_chart,
        guns_owned,
    })
}

/// 前に立つ候補の部隊と、主戦場への到着手番（着けなければ None）。
///
/// 他の方面（主戦場から `CAPITAL_ROUTE_REGION_RADIUS` より遠い目標）に割り当て済みの部隊は除く。
/// この手番に既に積んだ購入（占領枠の軽歩兵など）も、生産する施設からの到着手番で加える。
fn front_units(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
    anchor: GridPosition,
) -> Vec<(UnitStats, Option<u32>)> {
    let scan = input.scan;
    let radius = crate::ai::v4::capital_route::model::CAPITAL_ROUTE_REGION_RADIUS;
    let mut units = Vec::new();
    for unit in scan.my_units.iter().filter(|unit| {
        is_direct_ground_combat(&unit.stats)
            && unit
                .entity
                .and_then(|id| input.committed_combat_assignments.get(&id))
                .and_then(|assignment| assignment.objective)
                .is_none_or(|objective| {
                    scan.map
                        .distance(objective.x, objective.y, anchor.x, anchor.y)
                        <= radius
                })
    }) {
        let turns = arrival_turns(input, state, unit.pos, anchor, &unit.stats);
        units.push((unit.stats.clone(), turns));
    }
    let planned = state
        .commands
        .iter()
        .map(|planned| {
            (
                planned.command.unit_type,
                GridPosition {
                    x: planned.command.target_x,
                    y: planned.command.target_y,
                },
            )
        })
        .collect::<Vec<_>>();
    for (unit_type, facility) in planned {
        let Some((_, stats)) = scan
            .available_types
            .iter()
            .find(|(kind, stats)| *kind == unit_type && is_direct_ground_combat(stats))
        else {
            continue;
        };
        let turns = arrival_turns(input, state, facility, anchor, stats);
        units.push((stats.clone(), turns));
    }
    units
}

/// `from` から主戦場の地点まで、`stats` の部隊が着く手番（地形だけ。着けなければ None）。
fn arrival_turns(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
    from: GridPosition,
    anchor: GridPosition,
    stats: &UnitStats,
) -> Option<u32> {
    let scan = input.scan;
    property_control::capture_arrival_turns(
        &scan.map,
        &scan.master_data,
        (from.x, from.y),
        (anchor.x, anchor.y),
        stats.movement_type,
        stats.max_movement,
        stats.max_fuel,
        input.player_id,
        &mut state.ctx.action_turns,
    )
}

/// 最も安い占領部隊（端数を埋める軽歩兵）。
fn cheapest_capture_unit(available: &[(UnitType, UnitStats)]) -> Option<(UnitType, UnitStats)> {
    available
        .iter()
        .filter(|(_, stats)| is_direct_ground_combat(stats) && stats.can_capture && stats.cost > 0)
        .min_by_key(|(unit_type, stats)| (stats.cost, unit_type.as_str()))
        .map(|(unit_type, stats)| (*unit_type, stats.clone()))
}

/// 砲台の組の派遣先を更新する。主戦場が進軍路で決まり、輸送車を作れる盤面に限る。
///
/// 前衛の購入は購入の流れ（前衛の車両・軽歩兵）が担うので、ここでは派遣先だけを記録する。
/// 輸送中の組の不足地点（`missing`）を引き継ぎ、新しく砲台を買った手番は進軍路の集結点を記録する。
fn record_gun_team(
    input: &ProductionInputs<'_>,
    registry: &mut V4RollingPlanRegistry,
    anchor: GridPosition,
    front_fixed: bool,
    has_carrier: bool,
    gun_bought: bool,
    guns_owned: usize,
) -> Option<GridPosition> {
    if !front_fixed || !has_carrier {
        return None;
    }
    let scan = input.scan;
    let team = registry.gun_teams.entry(input.player_id).or_default();
    let missing = team
        .missing
        .filter(|_| team.execute_turn == input.turn && guns_owned > 0);
    *team = Default::default();
    team.execute_turn = input.turn.saturating_add(1);
    if missing.is_none() && !gun_bought {
        return None;
    }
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
    team.staging = Some(site);
    Some(site)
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
) -> bool {
    buy_with_priority(
        input,
        state,
        (unit_type, stats),
        anchor,
        operation_kind,
        mode,
        Vec::new(),
    )
}

fn buy_with_priority(
    input: &ProductionInputs<'_>,
    state: &mut ProductionState,
    (unit_type, stats): (UnitType, &UnitStats),
    anchor: GridPosition,
    operation_kind: OperationKind,
    mode: FrontForceMode,
    priority_enemies: Vec<Entity>,
) -> bool {
    let scan = input.scan;
    let allocation = &state.allocation;
    let action_turns = &mut state.ctx.action_turns;
    let facility = scan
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
            Some(((turns, position.y, position.x), *position))
        })
        .min_by_key(|(key, _)| *key)
        .map(|(_, position)| position);
    let Some(facility) = facility else {
        return false;
    };
    let remaining_funds_before = state.allocation.remaining_funds();
    if state.allocation.try_claim(facility, stats.cost, 0).is_err() {
        return false;
    }
    let slot_kind = if stats.can_capture {
        SlotKind::Capture
    } else {
        SlotKind::Combat
    };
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
    let deployment = (slot_kind == SlotKind::Combat)
        .then(|| make_front_deployment(anchor, SlotKind::Combat, priority_enemies));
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
        deployment,
        capture_intent: None,
    });
    true
}

/// 前線編成で生産した Combat ユニットの配備意図を組み立てる。
fn make_front_deployment(
    anchor: GridPosition,
    slot_kind: SlotKind,
    priority_enemies: Vec<Entity>,
) -> PlannedDeployment {
    PlannedDeployment {
        anchor,
        staging_anchor: anchor,
        posture: crate::ai::v4::deployment::DeploymentPosture::Execute,
        slot_kind,
        priority_enemies,
        threat_horizon: 0,
        forecast: crate::ai::v4::deployment::DeploymentForecast::default(),
        plan_step: None,
        operation_binding: None,
    }
}

/// 優先攻撃対象の敵 Entity リストを返す（間接部隊優先または拠点への近さ順）。
fn sorted_priority_enemies(
    map: &Map,
    enemies: &[UnitSnapshot],
    anchor: GridPosition,
    indirect_first: bool,
    limit: usize,
) -> Vec<Entity> {
    let mut ranked: Vec<(usize, u32, usize, usize, u64, Entity)> = enemies
        .iter()
        .filter_map(|e| {
            let entity = e.entity?;
            let tier = if indirect_first && e.stats.min_range <= 1 {
                1
            } else {
                0
            };
            let dist = map.distance(e.pos.x, e.pos.y, anchor.x, anchor.y);
            Some((tier, dist, e.pos.y, e.pos.x, entity.to_bits(), entity))
        })
        .collect();
    ranked.sort_unstable_by_key(|k| (k.0, k.1, k.2, k.3, k.4));
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, _, _, _, _, e)| e)
        .collect()
}

#[cfg(test)]
mod tests;
