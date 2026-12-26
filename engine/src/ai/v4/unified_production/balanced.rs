//! 統合生産のバランス型戦闘配分:
//! 森の維持（歩兵頭数・空き工場活用）と高火力専門兵器（対空ミサイル・爆撃機・ロケット・重自走砲）
//! および目的別資金繰り（必要額だけを残して残余を前線へ回す）を両立する生産配分。
//!
//! 兵種名・座標・手番のハードコードは行わず、射程・移動力・移動タイプ・基礎ダメージ・コストなど
//! マスターデータと盤面状態から導出する属性のみで判断する。

use super::{
    AllocationContext, PurchaseOrder, ThreatContext, WeaponProfileTable, can_hit_ground,
    enemy_can_reach_own_side_next_turn, is_aa_specialized, is_ground_direct, is_ground_fac,
    is_immobile_unit, is_mobile_ground_combat, is_non_combat_transport, max_base_damage,
    nearest_open_property_or,
};
use super::{UnifiedBoardExtras, deployment};
use crate::ai::comparison::{Choice, Comparison, Key, Need, Rivals, Subject};
use crate::ai::decision_record::recording;
use crate::ai::production::commit::PurchasePurpose;
use crate::ai::v4::PlannedDeployment;
use crate::ai::v4::operation::SlotKind;
use crate::components::{GridPosition, UnitStats};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{DamageChart, MovementType, Terrain, UnitType};

/// 対軽戦車基礎ダメージがこれ以上の機動間接砲を対装甲間接（重・軽自走砲級）とみなす。
const ANTI_ARMOR_INDIRECT_MIN_TANK_DMG: u32 = 50;

/// 対軽歩兵基礎ダメージがこれ以上の機動間接砲を対歩兵間接（ロケット級）とみなす。
const ANTI_INFANTRY_INDIRECT_MIN_DMG: u32 = 60;

/// 間接砲 1 門あたりに必要な自軍地上前衛の最低体数（前衛なき間接偏重を防ぐ）。
const MIN_GROUND_DIRECT_PER_INDIRECT: usize = 3;

/// 対空特化ユニットの目標上限数。
const MAX_AA_SPECIALIZED_UNITS: usize = 3;

/// 対地航空ユニット（爆撃機級）の目標上限数。
const MAX_AIR_STRIKERS: usize = 2;

/// 対装甲間接砲（重・軽自走砲級）の目標上限数。
const MAX_ANTI_ARMOR_INDIRECT: usize = 2;

/// 対歩兵間接砲（ロケット級）の目標上限数。
const MAX_ANTI_INFANTRY_INDIRECT: usize = 6;

/// 対歩兵間接砲 1 門を配分する敵歩兵の目安数（切り上げ）。
const ENEMY_FOOT_PER_ANTI_INFANTRY_INDIRECT: usize = 3;

/// 対装甲間接砲 1 門を配分する敵装甲車両・間接脅威の目安数（切り上げ）。
const ENEMY_ARMOR_PER_ANTI_ARMOR_INDIRECT: usize = 3;

/// 陣地線の要保持マス 1 つあたりに必要な最低歩兵数の倍率。
const CRITICAL_LINE_FOOT_MULTIPLIER: usize = 2;

/// 最低防衛ラインで参照する敵歩兵数・過去最大歩兵数の上限。
const CRITICAL_FOOT_ENEMY_CAP: usize = 20;

/// ステップ 1 で歩兵確保後に専門枠用へ残す地上生産口数。
const RESERVE_SPECIALTY_GROUND_FACS: usize = 2;

/// 専門枠用の生産口確保を発動する最小の空き地上生産口数。
const MIN_FREE_GROUND_FOR_RESERVE: usize = 3;

/// 空き地上生産口が 2 つだけの小規模マップでも 1 口を専門枠用に残す閾値。
const MIN_FREE_GROUND_FOR_SINGLE_RESERVE: usize = 2;

/// 小規模マップでステップ 1 が専門枠用に残す地上生産口数。
const RESERVE_SINGLE_SPECIALTY_FAC: usize = 1;

/// 1 ターンに生産できる対歩兵間接砲の上限数。
const MAX_ANTI_INFANTRY_INDIRECT_PER_TURN: usize = 2;

/// 1 ターンに余剰予算で購入できる地上機動直接車両の上限数。
const MAX_SURPLUS_MOBILE_VEHICLES_PER_TURN: usize = 2;

/// 次ターン収入を見積もる際の 1 所有拠点あたりの基準収入。
const ESTIMATED_INCOME_PER_PROPERTY: u32 = 1000;

/// 予約対象購入と並行して次ターンに残したい最低歩兵生産口数の緩衝。
const MIN_RESERVE_BUFFER_FOOT_COUNT: u32 = 4;

/// 高装甲車両（中戦車・重戦車級）とみなす対軽戦車基礎ダメージ下限。
const HIGH_ARMOR_VEHICLE_MIN_TANK_DMG: u32 = 50;

/// 余剰主力戦車として優先投入する高機動車両の最小移動力。
const HIGH_MOBILITY_ARMOR_MIN_MOVE: u32 = 5;

/// 軽機動車両を購入する前に揃えておく最低地上直接部隊数の下限。
const MIN_SURPLUS_GROUND_DIRECT_BASE: usize = 6;

/// 長射程の敵砲兵とみなす最小の最大射程。
const HEAVY_GUN_MIN_RANGE: u32 = 4;

/// バランス生産で設定する展開計画の既定脅威ホライズン（ターン数）。
const DEFAULT_THREAT_HORIZON: u32 = 4;

/// 対空特化ユニット 1 基を配分する敵戦闘航空機数の目安（切り上げ）。
const ENEMY_AIR_PER_AA_SPECIALIZED: usize = 2;

/// 対地航空枠（爆撃機級）を 1 機投入する通常の敵砲兵最小機数。
const MIN_ENEMY_GUNS_FOR_AIR_STRIKER: usize = 2;

/// 対歩兵間接砲の価格効率を比較する際のスケーリング係数（ダメージ / 1000G 換算用）。
const COST_EFFICIENCY_SCALE: u32 = 1000;

/// 対地航空部隊（輸送専用・対空特化を除く）か判定する。
fn is_air_striker(chart: &DamageChart, stats: &UnitStats) -> bool {
    stats.movement_type == MovementType::Air
        && can_hit_ground(chart, stats.unit_type)
        && !is_aa_specialized(chart, stats.unit_type)
        && !is_non_combat_transport(chart, stats)
}

/// 地上を攻撃できる対地間接砲（対空特化および海・空ユニットを除く）か判定する。
fn is_ground_gun(chart: &DamageChart, profiles: &WeaponProfileTable, stats: &UnitStats) -> bool {
    profiles.is_indirect(stats.unit_type)
        && can_hit_ground(chart, stats.unit_type)
        && !is_aa_specialized(chart, stats.unit_type)
        && !matches!(stats.movement_type, MovementType::Air | MovementType::Ship)
}

/// 既存の自軍ユニットと今ターン既に計画した生産分の合計体数を述語で数える。
fn count_my_and_bought(
    alloc: &AllocationContext<'_>,
    available_types: &[(UnitType, &UnitStats)],
    pred: impl Fn(&UnitStats) -> bool,
) -> usize {
    let existing = alloc
        .scan
        .my_units
        .iter()
        .filter(|u| pred(&u.stats))
        .count();
    let bought = alloc
        .commands
        .iter()
        .filter(|p| {
            available_types
                .iter()
                .find(|(ut, _)| *ut == p.command.unit_type)
                .is_some_and(|(_, s)| pred(s))
        })
        .count();
    existing + bought
}

/// 空いている地上生産施設（`is_ground_fac` を満たす未使用施設）の残数を数える。
fn count_free_ground_facs(
    alloc: &AllocationContext<'_>,
    free_facilities: &[(GridPosition, Terrain)],
) -> usize {
    free_facilities
        .iter()
        .filter(|(pos, terrain)| {
            !alloc.used_facs.contains(pos) && is_ground_fac(*terrain, &alloc.scan.master_data)
        })
        .count()
}

/// 指定した兵種を生産できる未使用の空き施設が 1 つ以上存在するか判定する。
fn has_free_facility_for(
    alloc: &AllocationContext<'_>,
    free_facilities: &[(GridPosition, Terrain)],
    master: &MasterDataRegistry,
    ut: UnitType,
    ground_only: bool,
) -> bool {
    free_facilities.iter().any(|(pos, terrain)| {
        !alloc.used_facs.contains(pos)
            && (!ground_only || is_ground_fac(*terrain, master))
            && alloc.scan.can_produce(*terrain, ut)
    })
}

/// 買う兵種と、それを選んだときに比べた兵種。
struct Pick<'a> {
    stats: &'a UnitStats,
    /// 比べた兵種ごとの値（記録中だけ）
    types: Vec<(UnitType, Vec<Key>)>,
    need: Option<Need>,
}

impl<'a> Pick<'a> {
    /// `candidates` から `stats` を選んだ。`keys` は、選ぶときに比べた値を比べた順に返す。
    fn new(
        candidates: &[(UnitType, &UnitStats)],
        stats: &'a UnitStats,
        need: Option<Need>,
        keys: impl Fn(UnitType, &UnitStats) -> Vec<Key>,
    ) -> Self {
        let types = if recording() {
            candidates
                .iter()
                .map(|&(ut, s)| (ut, keys(ut, s)))
                .collect()
        } else {
            Vec::new()
        };
        Self { stats, types, need }
    }

    /// 施設 `site` で買うと決めたときの比較の記録。施設は、前線に近いものを選ぶ。
    fn comparison(
        &self,
        sites_of: impl Fn(UnitType) -> Vec<GridPosition>,
        distance: impl Fn(GridPosition) -> u32,
        site: GridPosition,
    ) -> Option<Comparison> {
        let mut rivals = Rivals::begin();
        for (unit_type, keys) in &self.types {
            for at in sites_of(*unit_type) {
                rivals.offer(|| {
                    let mut keys = keys.clone();
                    keys.push(Key::lower("施設から前線までの距離", distance(at)));
                    Choice::new(Subject::Purchase(at, *unit_type), keys)
                });
            }
        }
        rivals.purchase(
            site,
            self.stats.unit_type,
            "兵種の名前と、施設の位置の順に選びます",
            self.need,
        )
    }
}

/// 埋める役割の不足。目標に足りていれば None。
fn shortage(role: &'static str, target: usize, own: usize) -> Option<Need> {
    let missing = target.saturating_sub(own) as u32;
    (missing > 0).then_some(Need { role, missing })
}

/// 指定した兵種を、空き施設の中で `anchor` に最も近い施設から 1 体購入する。
/// 固定砲台などの不動ユニットや資金不足時は購入せず `false` を返す。
fn buy_one_facility(
    alloc: &mut AllocationContext<'_>,
    free_facilities: &[(GridPosition, Terrain)],
    profiles: &WeaponProfileTable,
    pick: &Pick<'_>,
    anchor: GridPosition,
    ground_only: bool,
) -> bool {
    let scan = alloc.scan;
    let stats = pick.stats;
    if is_immobile_unit(stats) || stats.cost == 0 || stats.cost > alloc.rem_funds {
        return false;
    }
    let sites_of = |unit_type: UnitType| -> Vec<GridPosition> {
        free_facilities
            .iter()
            .filter(|(pos, terrain)| {
                !alloc.used_facs.contains(pos)
                    && (!ground_only || is_ground_fac(*terrain, &scan.master_data))
                    && scan.can_produce(*terrain, unit_type)
            })
            .map(|(pos, _)| *pos)
            .collect()
    };
    let distance = |pos: GridPosition| scan.map.distance(pos.x, pos.y, anchor.x, anchor.y);
    let Some(fac) = sites_of(stats.unit_type)
        .into_iter()
        .min_by_key(|pos| (distance(*pos), pos.y, pos.x))
    else {
        return false;
    };
    let why = pick.comparison(sites_of, distance, fac);
    let dep = PlannedDeployment {
        anchor,
        staging_anchor: anchor,
        posture: deployment::DeploymentPosture::Execute,
        slot_kind: SlotKind::Combat,
        priority_enemies: Vec::new(),
        threat_horizon: DEFAULT_THREAT_HORIZON,
        forecast: deployment::DeploymentForecast::default(),
        plan_step: None,
        operation_binding: None,
    };
    alloc.record_purchase(
        PurchaseOrder {
            fac,
            stats,
            role: SlotKind::Combat,
            purpose: PurchasePurpose::ImmediateReinforcement,
            op_anchor: anchor,
            deployment: Some(dep),
            capture_intent: None,
            why,
        },
        profiles,
    );
    true
}

/// 現在残っている空き地上施設から生産できる最安の歩兵（不動でないもの）を取得する。
fn cheapest_foot_on_free_ground<'a>(
    alloc: &AllocationContext<'_>,
    free_facilities: &[(GridPosition, Terrain)],
    available_types: &[(UnitType, &'a UnitStats)],
) -> Option<Pick<'a>> {
    let candidates: Vec<_> = available_types
        .iter()
        .filter(|&&(ut, s)| {
            s.movement_type == MovementType::Infantry
                && !is_immobile_unit(s)
                && s.cost > 0
                && has_free_facility_for(alloc, free_facilities, &alloc.scan.master_data, ut, true)
        })
        .copied()
        .collect();
    let (_, stats) = *candidates
        .iter()
        .min_by_key(|(ut, s)| (s.cost, ut.as_str()))?;
    Some(Pick::new(&candidates, stats, None, |_, s| {
        vec![Key::lower("費用", s.cost)]
    }))
}

/// 占領フェーズ後のバランス型戦闘生産配分。
pub(super) fn allocate_balanced_combat_phase(
    alloc: &mut AllocationContext<'_>,
    extras: &UnifiedBoardExtras,
    free_facilities: &[(GridPosition, Terrain)],
    available_types: &[(UnitType, &UnitStats)],
    profiles: &WeaponProfileTable,
    threat_ctx: &ThreatContext,
) {
    let scan = alloc.scan;
    let chart = &scan.damage_chart;
    let map = &scan.map;

    // Step 0: 敵ユニットも敵物件もなければ戦闘生産を行わない。
    if scan.enemy_units.is_empty() && extras.enemy_properties.is_empty() {
        return;
    }
    // 接敵前（敵の次ターン1T到達圏が自軍/拠点に届かず、維持すべき線もない）かつ
    // 未所有物件が残っている盤面では、Phase 1 の占領歩兵だけを出し資金を温存する。
    let in_contact = enemy_can_reach_own_side_next_turn(scan, extras, threat_ctx)
        || extras.needed_line_cells > 0;
    if !in_contact && !scan.open_properties.is_empty() {
        return;
    }

    // 展開目標の基本座標（自軍地上部隊に最も近い非航空敵、いなければ最寄り未所有物件）。
    let front_anchor = |target: Option<GridPosition>| -> GridPosition {
        target.unwrap_or_else(|| {
            threat_ctx
                .enemies
                .iter()
                .filter(|e| !e.is_air)
                .map(|e| e.pos_proj)
                .min_by_key(|p| {
                    scan.my_units
                        .iter()
                        .map(|u| map.distance(u.pos.x, u.pos.y, p.x, p.y))
                        .min()
                        .unwrap_or_else(|| {
                            free_facilities
                                .iter()
                                .map(|(fp, _)| map.distance(fp.x, fp.y, p.x, p.y))
                                .min()
                                .unwrap_or(u32::MAX)
                        })
                })
                .unwrap_or_else(|| {
                    nearest_open_property_or(
                        scan,
                        free_facilities
                            .first()
                            .map_or(GridPosition { x: 0, y: 0 }, |f| f.0),
                    )
                })
        })
    };

    // 地上施設で生産可能な最安歩兵のコスト（空き工場が尽きた後も貯金緩衝の算出に使う）。
    let cheapest_foot_any_ground_cost = available_types
        .iter()
        .filter(|&&(ut, s)| {
            s.movement_type == MovementType::Infantry
                && !is_immobile_unit(s)
                && s.cost > 0
                && scan.production_facilities.iter().any(|&(_, terrain)| {
                    is_ground_fac(terrain, &scan.master_data) && scan.can_produce(terrain, ut)
                })
        })
        .min_by_key(|(ut, s)| (s.cost, ut.as_str()))
        .map(|&(_, s)| s.cost)
        .unwrap_or(0);

    // 敵の歩兵・戦闘航空・対地間接・直接装甲車両を盤面から集計する。
    let enemy_foot: Vec<UnitType> = scan
        .enemy_units
        .iter()
        .filter(|e| e.stats.movement_type == MovementType::Infantry)
        .map(|e| e.stats.unit_type)
        .collect();
    let enemy_combat_air: Vec<&super::super::threats::ObservedEnemy> = threat_ctx
        .enemies
        .iter()
        .filter(|e| {
            e.is_air
                && e.stats.max_cargo == 0
                && profiles.has_any_weapon(e.stats.unit_type)
                && e.hp > 0
        })
        .collect();
    let enemy_guns: Vec<&super::super::threats::ObservedEnemy> = threat_ctx
        .enemies
        .iter()
        .filter(|e| is_ground_gun(chart, profiles, &e.stats))
        .collect();
    let enemy_heavy_guns: Vec<&super::super::threats::ObservedEnemy> = enemy_guns
        .iter()
        .copied()
        .filter(|e| e.stats.max_range >= HEAVY_GUN_MIN_RANGE || is_immobile_unit(&e.stats))
        .collect();
    let enemy_armor: Vec<&super::super::threats::ObservedEnemy> = threat_ctx
        .enemies
        .iter()
        .filter(|e| {
            !e.is_air
                && !e.is_indirect
                && e.stats.movement_type != MovementType::Infantry
                && !is_non_combat_transport(chart, &e.stats)
        })
        .collect();

    // -------------------------------------------------------------------------
    // Step 1: 最低防衛ラインの歩兵確保（専門火力枠に資金を吸い尽くされる前に頭数を守る）
    // -------------------------------------------------------------------------
    if let Some(mut foot) = cheapest_foot_on_free_ground(alloc, free_facilities, available_types) {
        let critical_foot_target = extras
            .needed_line_cells
            .saturating_mul(CRITICAL_LINE_FOOT_MULTIPLIER)
            .max(enemy_foot.len().min(CRITICAL_FOOT_ENEMY_CAP))
            .max(extras.foot_peak.min(CRITICAL_FOOT_ENEMY_CAP));
        let free_ground = count_free_ground_facs(alloc, free_facilities);
        let own_foot = count_my_and_bought(alloc, available_types, |s| {
            s.movement_type == MovementType::Infantry
        });
        // 空き地上工場が2つの小規模マップでも専門車両枠を1工場残す。
        // 空き地上工場が1つしかないときは、歩兵が既に1体以上いればStep 2専門枠・Step 4-a主力戦車用に残す。
        let step1_fac_cap = if free_ground >= MIN_FREE_GROUND_FOR_RESERVE {
            free_ground - RESERVE_SPECIALTY_GROUND_FACS
        } else if free_ground >= MIN_FREE_GROUND_FOR_SINGLE_RESERVE {
            free_ground - RESERVE_SINGLE_SPECIALTY_FAC
        } else if own_foot == 0 {
            free_ground
        } else {
            0
        };
        let need_foot = critical_foot_target
            .saturating_sub(own_foot)
            .min(step1_fac_cap);
        let anchor = front_anchor(None);
        for bought in 0..need_foot {
            foot.need = shortage("歩兵", critical_foot_target, own_foot + bought);
            if !buy_one_facility(alloc, free_facilities, profiles, &foot, anchor, true) {
                break;
            }
        }
    }

    // -------------------------------------------------------------------------
    // Step 2: 専門火力枠の購入と、資金不足で繰り越す最優先枠の記録
    // -------------------------------------------------------------------------
    let est_next_income =
        (extras.friendly_properties.len() as u32).saturating_mul(ESTIMATED_INCOME_PER_PROPERTY);
    let foot_buf = cheapest_foot_any_ground_cost.saturating_mul(MIN_RESERVE_BUFFER_FOOT_COUNT);
    let calc_save_needed = |deferred: Option<u32>| -> u32 {
        deferred.map_or(0, |c| {
            c.saturating_add(foot_buf).saturating_sub(est_next_income)
        })
    };

    let mut wanted_deferred_cost: Option<u32> = None;

    // (2-a) 長射程対空枠（敵戦闘航空の半数切り上げ・最大 MAX_AA_SPECIALIZED_UNITS）
    if !enemy_combat_air.is_empty() {
        let target_aa = enemy_combat_air
            .len()
            .div_ceil(ENEMY_AIR_PER_AA_SPECIALIZED)
            .min(MAX_AA_SPECIALIZED_UNITS);
        let own_aa_spec = count_my_and_bought(alloc, available_types, |s| {
            is_aa_specialized(chart, s.unit_type) && s.movement_type != MovementType::Air
        });
        let candidates: Vec<_> = available_types
            .iter()
            .filter(|&&(ut, s)| {
                !is_immobile_unit(s)
                    && is_aa_specialized(chart, ut)
                    && s.movement_type != MovementType::Air
                    && s.cost > 0
                    && has_free_facility_for(alloc, free_facilities, &scan.master_data, ut, true)
            })
            .copied()
            .collect();
        if own_aa_spec < target_aa
            && let Some(&(_, stats)) = candidates
                .iter()
                .max_by_key(|(ut, s)| (s.max_range, std::cmp::Reverse(s.cost), ut.as_str()))
        {
            let need = shortage("対空", target_aa, own_aa_spec);
            let pick = Pick::new(&candidates, stats, need, |_, s| {
                vec![Key::higher("射程", s.max_range), Key::lower("費用", s.cost)]
            });
            let nearest_air_pos = enemy_combat_air
                .iter()
                .min_by_key(|e| {
                    let d = scan
                        .my_units
                        .iter()
                        .map(|u| map.distance(u.pos.x, u.pos.y, e.pos0.x, e.pos0.y))
                        .min()
                        .unwrap_or_else(|| {
                            free_facilities
                                .iter()
                                .map(|(fp, _)| map.distance(fp.x, fp.y, e.pos0.x, e.pos0.y))
                                .min()
                                .unwrap_or(u32::MAX)
                        });
                    (d, e.pos0.y, e.pos0.x)
                })
                .map(|e| e.pos0);
            if stats.cost <= alloc.rem_funds {
                buy_one_facility(
                    alloc,
                    free_facilities,
                    profiles,
                    &pick,
                    front_anchor(nearest_air_pos),
                    true,
                );
            } else {
                wanted_deferred_cost = Some(stats.cost);
            }
        }
    }

    // (2-b) 対砲兵の対地航空枠（爆撃機など。生産可能な空港等がある場合のみ検討）
    let target_strikers = if !enemy_heavy_guns.is_empty() {
        enemy_heavy_guns.len().min(MAX_AIR_STRIKERS)
    } else if enemy_guns.len() >= MIN_ENEMY_GUNS_FOR_AIR_STRIKER {
        1
    } else {
        0
    };
    if target_strikers > 0 {
        let own_air_strikers =
            count_my_and_bought(alloc, available_types, |s| is_air_striker(chart, s));
        let candidates: Vec<_> = available_types
            .iter()
            .filter(|&&(ut, s)| {
                is_air_striker(chart, s)
                    && s.cost > 0
                    && has_free_facility_for(alloc, free_facilities, &scan.master_data, ut, false)
            })
            .copied()
            .collect();
        let gun_damage = |ut: UnitType| -> u32 {
            enemy_guns
                .iter()
                .map(|e| max_base_damage(chart, ut, e.stats.unit_type))
                .sum()
        };
        if own_air_strikers < target_strikers
            && let Some(&(_, stats)) = candidates
                .iter()
                .max_by_key(|(ut, s)| (gun_damage(*ut), std::cmp::Reverse(s.cost), ut.as_str()))
        {
            let need = shortage("敵の砲を倒す航空機", target_strikers, own_air_strikers);
            let pick = Pick::new(&candidates, stats, need, |ut, s| {
                vec![
                    Key::higher("敵の砲へのダメージの合計", gun_damage(ut)),
                    Key::lower("費用", s.cost),
                ]
            });
            let best_gun_pos = enemy_guns
                .iter()
                .max_by_key(|e| {
                    let d = free_facilities
                        .iter()
                        .map(|(fp, _)| map.distance(fp.x, fp.y, e.pos0.x, e.pos0.y))
                        .min()
                        .unwrap_or(u32::MAX);
                    (
                        e.stats.cost,
                        std::cmp::Reverse(d),
                        std::cmp::Reverse(e.pos0.y),
                        std::cmp::Reverse(e.pos0.x),
                    )
                })
                .map(|e| e.pos0);
            if let Some(deferred) = wanted_deferred_cost {
                let save_needed = calc_save_needed(Some(deferred));
                if alloc.rem_funds.saturating_sub(stats.cost) >= save_needed {
                    buy_one_facility(
                        alloc,
                        free_facilities,
                        profiles,
                        &pick,
                        front_anchor(best_gun_pos),
                        false,
                    );
                }
            } else if stats.cost <= alloc.rem_funds {
                buy_one_facility(
                    alloc,
                    free_facilities,
                    profiles,
                    &pick,
                    front_anchor(best_gun_pos),
                    false,
                );
            } else {
                wanted_deferred_cost = Some(stats.cost);
            }
        }
    }

    // (2-c) 対歩兵機動間接枠（ロケットランチャー等、1ターン最大 MAX_ANTI_INFANTRY_INDIRECT_PER_TURN 門）
    let target_anti_inf = if enemy_foot.is_empty() {
        0
    } else {
        enemy_foot
            .len()
            .div_ceil(ENEMY_FOOT_PER_ANTI_INFANTRY_INDIRECT)
            .min(MAX_ANTI_INFANTRY_INDIRECT)
    };
    if target_anti_inf > 0 {
        for _ in 0..MAX_ANTI_INFANTRY_INDIRECT_PER_TURN {
            let own_anti_inf = count_my_and_bought(alloc, available_types, |s| {
                is_ground_gun(chart, profiles, s)
                    && !is_immobile_unit(s)
                    && max_base_damage(chart, s.unit_type, UnitType::Infantry)
                        >= ANTI_INFANTRY_INDIRECT_MIN_DMG
            });
            let own_ground_direct =
                count_my_and_bought(alloc, available_types, |s| is_ground_direct(profiles, s));
            let own_ground_indirect = count_my_and_bought(alloc, available_types, |s| {
                is_ground_gun(chart, profiles, s)
            });
            if own_anti_inf >= target_anti_inf
                || own_ground_direct < (own_ground_indirect + 1) * MIN_GROUND_DIRECT_PER_INDIRECT
            {
                break;
            }
            let candidates: Vec<_> = available_types
                .iter()
                .filter(|&&(ut, s)| {
                    !is_immobile_unit(s)
                        && is_ground_gun(chart, profiles, s)
                        && max_base_damage(chart, ut, UnitType::Infantry)
                            >= ANTI_INFANTRY_INDIRECT_MIN_DMG
                        && s.cost > 0
                        && has_free_facility_for(
                            alloc,
                            free_facilities,
                            &scan.master_data,
                            ut,
                            true,
                        )
                })
                .copied()
                .collect();
            // 費用あたりのダメージと、ダメージの合計
            let foot_damage = |ut: UnitType, s: &UnitStats| -> (u32, u32) {
                let total: u32 = enemy_foot
                    .iter()
                    .map(|&ft| max_base_damage(chart, ut, ft))
                    .sum();
                let efficiency = total.saturating_mul(COST_EFFICIENCY_SCALE) / s.cost.max(1);
                (efficiency, total)
            };
            let Some(&(_, stats)) = candidates.iter().max_by_key(|(ut, s)| {
                (foot_damage(*ut, s), std::cmp::Reverse(s.cost), ut.as_str())
            }) else {
                break;
            };
            let need = shortage("歩兵を撃つ間接部隊", target_anti_inf, own_anti_inf);
            let pick = Pick::new(&candidates, stats, need, |ut, s| {
                let (efficiency, total) = foot_damage(ut, s);
                vec![
                    Key::higher("費用あたりのダメージ", efficiency),
                    Key::higher("敵の歩兵へのダメージの合計", total),
                    Key::lower("費用", s.cost),
                ]
            });

            if let Some(deferred) = wanted_deferred_cost {
                let save_needed = calc_save_needed(Some(deferred));
                if alloc.rem_funds.saturating_sub(stats.cost) >= save_needed {
                    if !buy_one_facility(
                        alloc,
                        free_facilities,
                        profiles,
                        &pick,
                        front_anchor(None),
                        true,
                    ) {
                        break;
                    }
                } else {
                    break;
                }
            } else if stats.cost <= alloc.rem_funds {
                if !buy_one_facility(
                    alloc,
                    free_facilities,
                    profiles,
                    &pick,
                    front_anchor(None),
                    true,
                ) {
                    break;
                }
            } else {
                wanted_deferred_cost = Some(stats.cost);
                break;
            }
        }
    }

    // (2-d) 対装甲長射程間接枠（重自走砲・軽自走砲等）
    let armored_threat_cnt = enemy_armor.len() + enemy_guns.len();
    let target_anti_armor = if armored_threat_cnt == 0 {
        0
    } else {
        armored_threat_cnt
            .div_ceil(ENEMY_ARMOR_PER_ANTI_ARMOR_INDIRECT)
            .min(MAX_ANTI_ARMOR_INDIRECT)
    };
    if target_anti_armor > 0 {
        let own_anti_armor = count_my_and_bought(alloc, available_types, |s| {
            is_ground_gun(chart, profiles, s)
                && !is_immobile_unit(s)
                && max_base_damage(chart, s.unit_type, UnitType::Tank)
                    >= ANTI_ARMOR_INDIRECT_MIN_TANK_DMG
        });
        let own_ground_direct =
            count_my_and_bought(alloc, available_types, |s| is_ground_direct(profiles, s));
        let own_ground_indirect = count_my_and_bought(alloc, available_types, |s| {
            is_ground_gun(chart, profiles, s)
        });
        let candidates: Vec<_> = available_types
            .iter()
            .filter(|&&(ut, s)| {
                !is_immobile_unit(s)
                    && is_ground_gun(chart, profiles, s)
                    && max_base_damage(chart, ut, UnitType::Tank)
                        >= ANTI_ARMOR_INDIRECT_MIN_TANK_DMG
                    && s.cost > 0
                    && has_free_facility_for(alloc, free_facilities, &scan.master_data, ut, true)
            })
            .copied()
            .collect();
        if own_anti_armor < target_anti_armor
            && own_ground_direct >= (own_ground_indirect + 1) * MIN_GROUND_DIRECT_PER_INDIRECT
            && let Some(&(_, stats)) = candidates.iter().max_by_key(|(ut, s)| {
                (
                    s.max_range,
                    max_base_damage(chart, *ut, UnitType::Tank),
                    std::cmp::Reverse(s.cost),
                    ut.as_str(),
                )
            })
        {
            let need = shortage("戦車を撃つ間接部隊", target_anti_armor, own_anti_armor);
            let pick = Pick::new(&candidates, stats, need, |ut, s| {
                vec![
                    Key::higher("射程", s.max_range),
                    Key::higher(
                        "戦車へのダメージ",
                        max_base_damage(chart, ut, UnitType::Tank),
                    ),
                    Key::lower("費用", s.cost),
                ]
            });
            let armor_anchor = enemy_armor
                .first()
                .or_else(|| enemy_guns.first())
                .map(|e| e.pos_proj);
            if let Some(deferred) = wanted_deferred_cost {
                let save_needed = calc_save_needed(Some(deferred));
                if alloc.rem_funds.saturating_sub(stats.cost) >= save_needed {
                    buy_one_facility(
                        alloc,
                        free_facilities,
                        profiles,
                        &pick,
                        front_anchor(armor_anchor),
                        true,
                    );
                }
            } else if stats.cost <= alloc.rem_funds {
                buy_one_facility(
                    alloc,
                    free_facilities,
                    profiles,
                    &pick,
                    front_anchor(armor_anchor),
                    true,
                );
            } else {
                wanted_deferred_cost = Some(stats.cost);
            }
        }
    }

    // -------------------------------------------------------------------------
    // Step 3: 次ターン用の目的別貯金額を確定する
    // -------------------------------------------------------------------------
    let save_needed = calc_save_needed(wanted_deferred_cost);

    // -------------------------------------------------------------------------
    // Step 4: 余剰予算・空き地上工場での前線強化（機動直接車両 + 追加歩兵）
    // -------------------------------------------------------------------------
    // (4-a) 機動直接車両（最大 MAX_SURPLUS_MOBILE_VEHICLES_PER_TURN 両）
    // 敵の歩兵大量生産や過大な2倍係数で資金死蔵が起きないよう、
    // 軽機動車両の解禁基準は陣地線需要1倍と最低地上直接部隊数の最大値とし、
    // 高機動主力戦車は歩兵が1体以上いて予算が許す限り購入を許す。
    let min_surplus_ground_direct = extras.needed_line_cells.max(MIN_SURPLUS_GROUND_DIRECT_BASE);
    let mut bought_surplus_heavy_armor = 0_usize;
    for _ in 0..MAX_SURPLUS_MOBILE_VEHICLES_PER_TURN {
        let free_ground = count_free_ground_facs(alloc, free_facilities);
        if free_ground == 0 {
            break;
        }
        let own_foot = count_my_and_bought(alloc, available_types, |s| {
            s.movement_type == MovementType::Infantry
        });
        let foot_producible_now =
            cheapest_foot_on_free_ground(alloc, free_facilities, available_types).is_some();
        let own_ground_direct =
            count_my_and_bought(alloc, available_types, |s| is_ground_direct(profiles, s));
        let rem_foot_reserve =
            cheapest_foot_any_ground_cost.saturating_mul(free_ground.saturating_sub(1) as u32);
        let veh_budget = alloc
            .rem_funds
            .saturating_sub(save_needed)
            .saturating_sub(rem_foot_reserve);
        if veh_budget == 0 {
            break;
        }
        let heavy_armor_choice = if bought_surplus_heavy_armor == 0 && own_foot > 0 {
            let candidates: Vec<_> = available_types
                .iter()
                .filter(|&&(ut, s)| {
                    !is_immobile_unit(s)
                        && is_mobile_ground_combat(chart, profiles, s)
                        && !is_aa_specialized(chart, ut)
                        && max_base_damage(chart, ut, UnitType::Tank)
                            >= HIGH_ARMOR_VEHICLE_MIN_TANK_DMG
                        && s.max_movement >= HIGH_MOBILITY_ARMOR_MIN_MOVE
                        && s.cost > 0
                        && s.cost <= veh_budget
                        && has_free_facility_for(
                            alloc,
                            free_facilities,
                            &scan.master_data,
                            ut,
                            true,
                        )
                })
                .copied()
                .collect();
            let tank_damage = |ut: UnitType| max_base_damage(chart, ut, UnitType::Tank);
            candidates
                .iter()
                .max_by_key(|(ut, s)| (tank_damage(*ut), s.cost, ut.as_str()))
                .map(|&(_, stats)| {
                    Pick::new(&candidates, stats, None, |ut, s| {
                        vec![
                            Key::higher("戦車へのダメージ", tank_damage(ut)),
                            Key::higher("費用（高い方を選ぶ）", s.cost),
                        ]
                    })
                })
        } else {
            None
        };
        let is_heavy_armor = heavy_armor_choice.is_some();
        let vehicle = heavy_armor_choice.or_else(|| {
            if own_ground_direct < min_surplus_ground_direct && foot_producible_now {
                return None;
            }
            let candidates: Vec<_> = available_types
                .iter()
                .filter(|&&(ut, s)| {
                    !is_immobile_unit(s)
                        && is_mobile_ground_combat(chart, profiles, s)
                        && !is_aa_specialized(chart, ut)
                        && s.cost > 0
                        && s.cost <= veh_budget
                        && has_free_facility_for(
                            alloc,
                            free_facilities,
                            &scan.master_data,
                            ut,
                            true,
                        )
                })
                .copied()
                .collect();
            candidates
                .iter()
                .max_by_key(|(ut, s)| (s.max_movement, std::cmp::Reverse(s.cost), ut.as_str()))
                .map(|&(_, stats)| {
                    Pick::new(&candidates, stats, None, |_, s| {
                        vec![
                            Key::higher("移動力", s.max_movement),
                            Key::lower("費用", s.cost),
                        ]
                    })
                })
        });
        let Some(pick) = vehicle else {
            break;
        };
        if !buy_one_facility(
            alloc,
            free_facilities,
            profiles,
            &pick,
            front_anchor(None),
            true,
        ) {
            break;
        }
        if is_heavy_armor {
            bought_surplus_heavy_armor += 1;
        }
    }

    // (4-b) 残り空き地上工場へ貯金保護のうえで最安歩兵を補充する
    while let Some(foot) = cheapest_foot_on_free_ground(alloc, free_facilities, available_types) {
        if alloc.rem_funds < save_needed.saturating_add(foot.stats.cost) {
            break;
        }
        if !buy_one_facility(
            alloc,
            free_facilities,
            profiles,
            &foot,
            front_anchor(None),
            true,
        ) {
            break;
        }
    }
}
