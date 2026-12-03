//! 試験スイッチ `OPENWARS_V4_FRONT_FIRST`（既定オフ）: 占領の段の後を「前線の手当てを先にする」6 段で決める。
//!
//! 人間（map_42 の P2）の生産直前の盤面での購入から言語化した優先順（handoff §24）。
//! 上の段から順に資金と空き施設を割り当て、買えない段は飛ばし、残った資金は次の手番へ残す。
//! 1. 長射程の対空: 自軍の対空部隊が届いていない敵の航空部隊がいれば 1 両。
//! 2. 長射程の砲: 自軍の間接・対地航空が届いていない敵の直接の車両がいれば 1 両。
//! 3. 対歩兵の砲: 敵の歩兵が自軍の歩兵より多ければ 1 両。
//! 4. 歩兵: 線・敵の歩兵・これまでの最大の頭数まで補充する。
//! 5. 前線の補強: 自軍に直接攻撃の車両が 1 両もなければ、買える中で最も高い車両を 1 両。
//! 6. 対地航空: 敵の砲（対空以外の間接部隊）の数が自軍の対地航空より多ければ 1 機。
//!
//! 兵種名は使わず、射程・対空/対装甲の打撃力・移動タイプから選ぶ。

use super::{
    AllocationContext, PurchaseOrder, ThreatContext, WeaponProfileTable, can_hit_armor,
    can_hit_ground, foot_shortfall, is_aa_specialized, is_ground_fac, is_immobile_unit,
    is_mobile_ground_combat, is_non_combat_transport, max_base_damage, nearest_open_property_or,
};
use super::{UnifiedBoardExtras, deployment};
use crate::ai::production::commit::PurchasePurpose;
use crate::ai::v4::PlannedDeployment;
use crate::ai::v4::operation::SlotKind;
use crate::components::{GridPosition, UnitStats};
use crate::resources::{DamageChart, MovementType, Terrain, UnitType};

/// 試験スイッチ `OPENWARS_V4_FRONT_FIRST` が立っているか。
pub(in crate::ai::v4) fn front_first_enabled() -> bool {
    std::env::var_os("OPENWARS_V4_FRONT_FIRST").is_some()
}

/// 対地の航空部隊（輸送・対空特化を除く）か。
fn is_air_striker(chart: &DamageChart, stats: &UnitStats) -> bool {
    stats.movement_type == MovementType::Air
        && can_hit_ground(chart, stats.unit_type)
        && !is_aa_specialized(chart, stats.unit_type)
        && !is_non_combat_transport(chart, stats)
}

/// 敵の砲（対空特化以外で地上を撃てる間接部隊）か。
fn is_ground_gun(chart: &DamageChart, profiles: &WeaponProfileTable, stats: &UnitStats) -> bool {
    profiles.is_indirect(stats.unit_type)
        && can_hit_ground(chart, stats.unit_type)
        && !is_aa_specialized(chart, stats.unit_type)
}

/// 自軍の部隊 `u` が、今いる位置から（間接は動かずに、直接・航空は 1 手番の移動のあとに）`target` を撃てるか。
/// 地形・遮蔽は見ない距離だけの近似。
fn reaches_now(
    scan: &crate::ai::v4::BoardScan,
    profiles: &WeaponProfileTable,
    stats: &UnitStats,
    from: GridPosition,
    target: GridPosition,
) -> bool {
    let d = scan.map.distance(from.x, from.y, target.x, target.y);
    if profiles.is_indirect(stats.unit_type) {
        d >= stats.min_range && d <= stats.max_range
    } else {
        d <= stats.max_movement + stats.max_range.max(1)
    }
}

/// 1 段ぶんの購入: 作れる空き施設のうち、`anchor` に最も近いものへ `stats` を 1 両割り当てる。
/// 資金か施設が足りなければ何もせず false を返す。
fn buy_one(
    alloc: &mut AllocationContext<'_>,
    free_facilities: &[(GridPosition, Terrain)],
    profiles: &WeaponProfileTable,
    stats: &UnitStats,
    anchor: GridPosition,
) -> bool {
    let scan = alloc.scan;
    if stats.cost == 0 || stats.cost > alloc.rem_funds {
        return false;
    }
    let Some(fac) = free_facilities
        .iter()
        .filter(|(pos, terrain)| {
            !alloc.used_facs.contains(pos) && scan.can_produce(*terrain, stats.unit_type)
        })
        .map(|(pos, _)| *pos)
        .min_by_key(|pos| {
            (
                scan.map.distance(pos.x, pos.y, anchor.x, anchor.y),
                pos.y,
                pos.x,
            )
        })
    else {
        return false;
    };
    let dep = PlannedDeployment {
        anchor,
        staging_anchor: anchor,
        posture: deployment::DeploymentPosture::Execute,
        slot_kind: SlotKind::Combat,
        priority_enemies: Vec::new(),
        threat_horizon: 4,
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
        },
        profiles,
    );
    true
}

/// この手番に買った部隊のうち、条件を満たす兵種の数。
fn bought_count(
    alloc: &AllocationContext<'_>,
    available_types: &[(UnitType, &UnitStats)],
    pred: impl Fn(&UnitStats) -> bool,
) -> usize {
    alloc
        .commands
        .iter()
        .filter(|p| {
            available_types
                .iter()
                .find(|(ut, _)| *ut == p.command.unit_type)
                .is_some_and(|(_, s)| pred(s))
        })
        .count()
}

/// 前線を先に手当てする 6 段の割り当て（占領の段の後に、対空・間接・直接の段の代わりに呼ぶ）。
pub(super) fn allocate_front_first_phase(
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
    // 前線の目安: 自軍の地上部隊に最も近い敵の位置（購入した部隊の向かう先）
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
                        .unwrap_or(u32::MAX)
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
    // 地上工場で作れる兵種か（空港・港だけで作れる兵種を地上の段で選ばないため）
    let ground_producible = |ut: UnitType| -> bool {
        free_facilities.iter().any(|(_, terrain)| {
            is_ground_fac(*terrain, &scan.master_data) && scan.can_produce(*terrain, ut)
        })
    };
    let producible = |ut: UnitType| -> bool {
        free_facilities
            .iter()
            .any(|(_, terrain)| scan.can_produce(*terrain, ut))
    };

    // 1. 長射程の対空: 自軍の対空部隊が届いていない敵の航空部隊
    let uncovered_air = threat_ctx.enemies.iter().find(|e| {
        e.is_air
            && profiles.has_any_weapon(e.stats.unit_type)
            && !scan.my_units.iter().any(|u| {
                is_aa_specialized(chart, u.stats.unit_type)
                    && reaches_now(scan, profiles, &u.stats, u.pos, e.pos0)
            })
    });
    if let Some(e) = uncovered_air
        && let Some(&(_, stats)) = available_types
            .iter()
            .filter(|(ut, s)| {
                is_aa_specialized(chart, *ut)
                    && s.movement_type != MovementType::Air
                    && !is_immobile_unit(s)
                    && ground_producible(*ut)
            })
            .max_by_key(|(ut, s)| (s.max_range, std::cmp::Reverse(s.cost), ut.as_str()))
    {
        buy_one(alloc, free_facilities, profiles, stats, e.pos0);
    }

    // 2. 長射程の砲: 自軍の間接・対地航空が今届いていない敵の直接の車両（歩兵・航空・間接以外）
    let uncovered_vehicle = threat_ctx.enemies.iter().find(|e| {
        !e.is_air
            && !e.is_indirect
            && e.stats.movement_type != MovementType::Infantry
            && !is_non_combat_transport(chart, &e.stats)
            && !scan.my_units.iter().any(|u| {
                ((profiles.is_indirect(u.stats.unit_type)
                    && can_hit_armor(chart, u.stats.unit_type))
                    || is_air_striker(chart, &u.stats))
                    && reaches_now(scan, profiles, &u.stats, u.pos, e.pos0)
            })
    });
    if let Some(e) = uncovered_vehicle
        && let Some(&(_, stats)) = available_types
            .iter()
            .filter(|(ut, s)| {
                profiles.is_indirect(*ut)
                    && can_hit_armor(chart, *ut)
                    && !is_aa_specialized(chart, *ut)
                    && !is_immobile_unit(s)
                    && ground_producible(*ut)
            })
            .max_by_key(|(ut, s)| (s.max_range, std::cmp::Reverse(s.cost), ut.as_str()))
    {
        buy_one(alloc, free_facilities, profiles, stats, e.pos0);
    }

    // 3. 対歩兵の砲: 敵の歩兵が自軍の歩兵（この手番の購入前）より多ければ 1 両
    let enemy_foot: Vec<UnitType> = scan
        .enemy_units
        .iter()
        .filter(|e| e.stats.movement_type == MovementType::Infantry)
        .map(|e| e.stats.unit_type)
        .collect();
    let own_foot = scan
        .my_units
        .iter()
        .filter(|u| u.stats.movement_type == MovementType::Infantry)
        .count();
    if enemy_foot.len() > own_foot
        && let Some(&(_, stats)) = available_types
            .iter()
            .filter(|(ut, s)| {
                profiles.is_indirect(*ut)
                    && can_hit_ground(chart, *ut)
                    && !is_aa_specialized(chart, *ut)
                    && !is_immobile_unit(s)
                    && ground_producible(*ut)
            })
            // 盤面の敵の歩兵への基礎ダメージの合計が最も大きい砲（同じなら安いほう）
            .max_by_key(|(ut, s)| {
                let dmg: u32 = enemy_foot
                    .iter()
                    .map(|&ft| max_base_damage(chart, *ut, ft))
                    .sum();
                (dmg, std::cmp::Reverse(s.cost), ut.as_str())
            })
    {
        buy_one(alloc, free_facilities, profiles, stats, front_anchor(None));
    }

    // 4. 歩兵: 線・敵の歩兵・これまでの最大の頭数まで補充する
    if let Some(&(_, foot)) = available_types
        .iter()
        .filter(|(ut, s)| s.movement_type == MovementType::Infantry && producible(*ut))
        .min_by_key(|(ut, s)| (s.cost, ut.as_str()))
    {
        let need = foot_shortfall(alloc, extras, available_types);
        let anchor = front_anchor(None);
        for _ in 0..need {
            if !buy_one(alloc, free_facilities, profiles, foot, anchor) {
                break;
            }
        }
    }

    // 5. 前線の補強: 自軍に直接攻撃の車両が 1 両もなければ、買える中で最も高い車両を 1 両
    let has_vehicle = scan
        .my_units
        .iter()
        .any(|u| is_mobile_ground_combat(chart, profiles, &u.stats))
        || bought_count(alloc, available_types, |s| {
            is_mobile_ground_combat(chart, profiles, s)
        }) > 0;
    if !has_vehicle
        && let Some(&(_, stats)) = available_types
            .iter()
            .filter(|(ut, s)| {
                is_mobile_ground_combat(chart, profiles, s)
                    && !is_aa_specialized(chart, *ut)
                    && s.cost <= alloc.rem_funds
                    && ground_producible(*ut)
            })
            .max_by_key(|(ut, s)| (s.cost, ut.as_str()))
    {
        buy_one(alloc, free_facilities, profiles, stats, front_anchor(None));
    }

    // 6. 対地航空: 敵の砲の数が自軍の対地航空より多ければ 1 機（砲への基礎ダメージが最も大きい機種）
    let enemy_guns: Vec<&super::super::threats::ObservedEnemy> = threat_ctx
        .enemies
        .iter()
        .filter(|e| is_ground_gun(chart, profiles, &e.stats))
        .collect();
    let own_strikers = scan
        .my_units
        .iter()
        .filter(|u| is_air_striker(chart, &u.stats))
        .count()
        + bought_count(alloc, available_types, |s| is_air_striker(chart, s));
    if enemy_guns.len() > own_strikers
        && let Some(&(_, stats)) = available_types
            .iter()
            .filter(|(ut, s)| is_air_striker(chart, s) && producible(*ut))
            .max_by_key(|(ut, s)| {
                let dmg: u32 = enemy_guns
                    .iter()
                    .map(|e| max_base_damage(chart, *ut, e.stats.unit_type))
                    .sum();
                (dmg, std::cmp::Reverse(s.cost), ut.as_str())
            })
    {
        let anchor = enemy_guns[0].pos0;
        buy_one(alloc, free_facilities, profiles, stats, anchor);
    }
}
