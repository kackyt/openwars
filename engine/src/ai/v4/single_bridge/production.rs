//! 単一橋マップ用の砲台3門制圧（敵橋頭堡カバー非首都限定）＋序盤軽自走砲カウンター＋高速突破戦車＋ゼロ遅延歩兵補充の生産計画（`rebuild_v11`）。
//!
//! 兵種名はハードコードせず、マスターデータの属性（コスト・移動力・射程・占領可否）と
//! `DamageChart` の基礎ダメージからロールを導出する。
//! - 敵直接戦車がすでに橋上／自陣にいる序盤は、`LightSpGun` 級（6,200G, 射程2..3）を先行させて
//!   `Artillery` #1 の配備を遅らせずに敵初動戦車を無力化する。
//! - 脆い `HeavySpGun` は `fixed_battery` が存在しないマスターデータでのみ代替使用し、
//!   通常は不死身の `Artillery`（最大3門、非首都かつ敵橋頭堡カバー施設優先で進撃路を塞がない）と
//!   純粋 `MdTank` ウェーブに集中投資する。
//! - 突破後（敵島上の直接部隊2両以上）は、次回 `MdTank` 到達ターンを遅らせない厳密な資金計算で
//!   占領歩兵を最大3体まで連続補充し、敵首都占領を完結させる。

use crate::ai::v4::BoardScan;
use crate::ai::v4::operation::SlotKind;
use crate::ai::v4::single_bridge::{
    BridgePurchase, SingleBridgeFront, is_ground_production_terrain,
};
use crate::ai::v4::unified_production::UnifiedBoardExtras;
use crate::collections::HashSet;
use crate::components::{GridPosition, UnitStats};
use crate::resources::{DamageChart, MovementType, Terrain, UnitType};

/// 不動とみなす最大移動力。
const IMMOBILE_MAX_MOVEMENT: u32 = 1;

/// 序盤中立占領フェーズを有効にする最大ターン（中盤の拠点奪還では再発火させない）。
const MAX_OPENING_CAPTURE_TURN: u32 = 5;

/// 序盤に自陣側の中立拠点を占領するために確保する歩兵の最大数。
const MAX_OPENING_CAPTURERS: usize = 4;

/// 1ターンに生産する序盤占領歩兵の上限。
const MAX_OPENING_CAPTURERS_PER_TURN: usize = 2;

/// 突破前／突破後に維持する最小歩兵数。
const MIN_INFANTRY_BEFORE_BREAKTHROUGH: usize = 2;
const MIN_INFANTRY_AFTER_BREAKTHROUGH: usize = 3;

/// 突破後とみなして歩兵維持数を引き上げる敵島上の味方直接戦闘部隊数。
const BREAKTHROUGH_DIRECT_ON_FAR_MIN: usize = 2;

/// 自陣島（脇砲座を除く）に残す最低空きマス数（生産口と機動余白を確保して渋滞を防ぐ）。
const MIN_FREE_NEAR_SIDE_TILES: usize = 2;

/// 不動超長射程砲台を置くために必要な、自陣島の最小所有地上生産施設数と配置後の最小空き施設数。
const MIN_GROUND_FACS_FOR_FIXED_BATTERY: usize = 4;
const MIN_FREE_GROUND_FACS_AFTER_BATTERY: usize = 2;

/// 不動超長射程砲台の目標上限数と要件（最大3門）。
const BASE_FIXED_BATTERIES: usize = 3;
const FIXED_BATTERY_MIN_RANGE: u32 = 2;
const FIXED_BATTERY_MIN_MAX_RANGE: u32 = 6;
const FIXED_BATTERY_MIN_TANK_DMG: u32 = 60;

/// 不動砲台の据付を回避する隣接敵直接部隊の合計予想ダメージ閾値（地形防御適用後）。
/// 軽歩兵(3)・装甲車(3)・軽戦車1両(28)程度は都市の自動回復(+20)と味方砲火で耐えられるため
/// 据付を続行し、中戦車(57)や軽戦車2両(56)級の致死的隣接脅威のみ回避する。
const FIXED_BATTERY_ADJ_THREAT_MAX_DMG: u32 = 40;

/// 序盤対戦車用軽間接（軽自走砲級）の要件（射程2..=3で対戦車基礎ダメージ60以上）。
const ANTI_ARMOR_LIGHT_RANGE_MIN: u32 = 2;
const ANTI_ARMOR_LIGHT_RANGE_MAX: u32 = 3;
const ANTI_ARMOR_LIGHT_MIN_TANK_DMG: u32 = 60;

/// 機動長射程間接（`fixed_battery` が存在しない場合のみの代替）。
const MOBILE_HEAVY_GUN_MIN_RANGE: u32 = 2;
const MOBILE_HEAVY_GUN_MIN_MAX_RANGE: u32 = 4;
const MOBILE_HEAVY_GUN_MIN_TANK_DMG: u32 = 60;
const MOBILE_HEAVY_GUN_FALLBACK_TANK_DMG: u32 = 50;

/// 突破用高速戦車の要件（優先: 移動力5以上かつ対装甲火力40以上）。
const SPEARHEAD_TANK_MIN_MOVE: u32 = 5;
const SPEARHEAD_TANK_MIN_TANK_DMG: u32 = 40;

/// 1ターンに生産する突破戦車ウェーブの上限。
const MAX_SPEARHEAD_WAVE_PER_TURN: usize = 2;

/// 不動砲台の死角（最小射程未満）とみなす橋入口からの距離。
const EMERGENCY_BLIND_SPOT_DIST: u32 = 2;

/// ユニットが地上移動かつ非不動かを判定する。
fn is_mobile_ground(stats: &UnitStats) -> bool {
    stats.max_movement > IMMOBILE_MAX_MOVEMENT
        && !matches!(stats.movement_type, MovementType::Air | MovementType::Ship)
}

/// 極小の自陣でも最初の機動部隊を生産し、その後は渋滞を防ぐ。
fn mobile_capacity_reached(near_mobile: usize, near_cap: usize) -> bool {
    near_mobile > 0 && near_mobile >= near_cap
}

/// ユニットが地上・非海空の不動ユニットかを判定する。
fn is_immobile_ground(stats: &UnitStats) -> bool {
    stats.max_movement <= IMMOBILE_MAX_MOVEMENT
        && !matches!(stats.movement_type, MovementType::Air | MovementType::Ship)
}

/// ダメージチャートから主・副兵装のうち大きい基礎ダメージを返す。
fn max_base_dmg(chart: &DamageChart, attacker: UnitType, defender: UnitType) -> u32 {
    chart.get_base_damage(attacker, defender).unwrap_or(0).max(
        chart
            .get_base_damage_secondary(attacker, defender)
            .unwrap_or(0),
    )
}

/// 兵種ロール判定器。
struct RoleMatchers<'a> {
    chart: &'a DamageChart,
    has_fast_spearhead: bool,
}

impl<'a> RoleMatchers<'a> {
    fn is_foot(&self, s: &UnitStats) -> bool {
        s.can_capture && is_mobile_ground(s) && s.cost > 0
    }

    fn is_fixed_battery(&self, s: &UnitStats) -> bool {
        is_immobile_ground(s)
            && s.min_range >= FIXED_BATTERY_MIN_RANGE
            && s.max_range >= FIXED_BATTERY_MIN_MAX_RANGE
            && max_base_dmg(self.chart, s.unit_type, UnitType::Tank) >= FIXED_BATTERY_MIN_TANK_DMG
            && s.cost > 0
    }

    fn is_anti_armor_light(&self, s: &UnitStats) -> bool {
        is_mobile_ground(s)
            && s.min_range == ANTI_ARMOR_LIGHT_RANGE_MIN
            && s.max_range == ANTI_ARMOR_LIGHT_RANGE_MAX
            && max_base_dmg(self.chart, s.unit_type, UnitType::Tank)
                >= ANTI_ARMOR_LIGHT_MIN_TANK_DMG
            && s.cost > 0
    }

    fn is_mobile_heavy_gun_primary(&self, s: &UnitStats) -> bool {
        is_mobile_ground(s)
            && s.min_range >= MOBILE_HEAVY_GUN_MIN_RANGE
            && s.max_range >= MOBILE_HEAVY_GUN_MIN_MAX_RANGE
            && max_base_dmg(self.chart, s.unit_type, UnitType::Tank)
                >= MOBILE_HEAVY_GUN_MIN_TANK_DMG
            && s.cost > 0
    }

    fn is_mobile_heavy_gun_fallback(&self, s: &UnitStats) -> bool {
        is_mobile_ground(s)
            && s.min_range >= MOBILE_HEAVY_GUN_MIN_RANGE
            && max_base_dmg(self.chart, s.unit_type, UnitType::Tank)
                >= MOBILE_HEAVY_GUN_FALLBACK_TANK_DMG
            && s.cost > 0
    }

    fn is_spearhead_tank(&self, s: &UnitStats) -> bool {
        !s.can_capture
            && s.min_range <= 1
            && is_mobile_ground(s)
            && (!self.has_fast_spearhead || s.max_movement >= SPEARHEAD_TANK_MIN_MOVE)
            && max_base_dmg(self.chart, s.unit_type, UnitType::Tank) >= SPEARHEAD_TANK_MIN_TANK_DMG
            && s.cost > 0
    }
}

impl SingleBridgeFront {
    /// 単一橋マップ用の当ターン購入リストを決定する。
    pub(in crate::ai::v4) fn decide_purchases(
        &self,
        scan: &BoardScan,
        extras: &UnifiedBoardExtras,
        free_facilities: &[(GridPosition, Terrain)],
        available_types: &[(UnitType, &UnitStats)],
        initial_funds: u32,
    ) -> Vec<BridgePurchase> {
        let mut purchases: Vec<BridgePurchase> = Vec::new();
        let mut used_facs: HashSet<GridPosition> = HashSet::default();
        let mut rem_funds = initial_funds;

        if free_facilities.is_empty() {
            return purchases;
        }

        // 渋滞防止キャップ: 脇砲座を除く自陣島の機動ユニット数が上限に達したら機動生産を止める。
        let near_cap = self
            .near_side
            .len()
            .saturating_sub(MIN_FREE_NEAR_SIDE_TILES);
        let mut near_mobile = scan
            .my_units
            .iter()
            .filter(|u| {
                self.near_side.contains(&u.pos)
                    && !self.flank_batteries.contains(&u.pos)
                    && u.stats.max_movement > IMMOBILE_MAX_MOVEMENT
            })
            .count();

        let chart = &scan.damage_chart;
        let master = &scan.master_data;
        let has_fast_spearhead = available_types.iter().any(|(_, s)| {
            !s.can_capture
                && s.min_range <= 1
                && is_mobile_ground(s)
                && s.max_movement >= SPEARHEAD_TANK_MIN_MOVE
                && max_base_dmg(chart, s.unit_type, UnitType::Tank) >= SPEARHEAD_TANK_MIN_TANK_DMG
                && s.cost > 0
        });
        let roles = RoleMatchers {
            chart,
            has_fast_spearhead,
        };

        let foot = available_types
            .iter()
            .filter(|(_, s)| roles.is_foot(s))
            .min_by_key(|(ut, s)| (s.cost, ut.as_str()))
            .map(|(_, s)| *s);
        let fixed_battery = available_types
            .iter()
            .filter(|(_, s)| roles.is_fixed_battery(s))
            .max_by_key(|(ut, s)| {
                (
                    s.max_range,
                    max_base_dmg(chart, *ut, UnitType::Tank),
                    std::cmp::Reverse(s.cost),
                    ut.as_str(),
                )
            })
            .map(|(_, s)| *s);
        let anti_armor_light = available_types
            .iter()
            .filter(|(_, s)| roles.is_anti_armor_light(s))
            .min_by_key(|(ut, s)| {
                (
                    s.cost,
                    std::cmp::Reverse(max_base_dmg(chart, *ut, UnitType::Tank)),
                    ut.as_str(),
                )
            })
            .map(|(_, s)| *s);
        let mobile_heavy_gun = available_types
            .iter()
            .filter(|(_, s)| roles.is_mobile_heavy_gun_primary(s))
            .max_by_key(|(ut, s)| {
                (
                    s.max_range,
                    max_base_dmg(chart, *ut, UnitType::Tank),
                    std::cmp::Reverse(s.cost),
                    ut.as_str(),
                )
            })
            .or_else(|| {
                available_types
                    .iter()
                    .filter(|(_, s)| roles.is_mobile_heavy_gun_fallback(s))
                    .max_by_key(|(ut, s)| {
                        (
                            max_base_dmg(chart, *ut, UnitType::Tank),
                            s.max_range,
                            std::cmp::Reverse(s.cost),
                            ut.as_str(),
                        )
                    })
            })
            .map(|(_, s)| *s);
        let spearhead_tank = available_types
            .iter()
            .filter(|(_, s)| roles.is_spearhead_tank(s))
            .max_by_key(|(ut, s)| {
                (
                    max_base_dmg(chart, *ut, UnitType::Tank),
                    s.max_movement,
                    std::cmp::Reverse(s.cost),
                    ut.as_str(),
                )
            })
            .map(|(_, s)| *s);

        let count_total = |purchases: &[BridgePurchase], pred: &dyn Fn(&UnitStats) -> bool| {
            let existing = scan.my_units.iter().filter(|u| pred(&u.stats)).count();
            let bought = purchases
                .iter()
                .filter(|p| {
                    available_types
                        .iter()
                        .find(|(ut, _)| *ut == p.unit_type)
                        .is_some_and(|(_, s)| pred(s))
                })
                .count();
            existing + bought
        };

        let friendly_direct_on_far = scan
            .my_units
            .iter()
            .filter(|u| {
                self.far_side.contains(&u.pos) && !u.stats.can_capture && u.stats.min_range <= 1
            })
            .count();
        let min_inf = if friendly_direct_on_far >= BREAKTHROUGH_DIRECT_ON_FAR_MIN {
            MIN_INFANTRY_AFTER_BREAKTHROUGH
        } else {
            MIN_INFANTRY_BEFORE_BREAKTHROUGH
        };
        let entry = self.near_entry();

        let pick_mobile_facility = |used_facs: &HashSet<GridPosition>,
                                    stats: &UnitStats,
                                    is_indirect: bool|
         -> Option<GridPosition> {
            let candidates: Vec<GridPosition> = free_facilities
                .iter()
                .filter(|(pos, terrain)| {
                    !used_facs.contains(pos) && scan.can_produce(*terrain, stats.unit_type)
                })
                .map(|(pos, _)| *pos)
                .collect();
            if candidates.is_empty() {
                return None;
            }
            if is_indirect {
                let avoid_front: Vec<GridPosition> = candidates
                    .iter()
                    .copied()
                    .filter(|pos| Some(*pos) != self.front_city)
                    .collect();
                let pool = if avoid_front.is_empty() {
                    &candidates
                } else {
                    &avoid_front
                };
                pool.iter().copied().min_by_key(|pos| {
                    let flank_dist = self
                        .flank_batteries
                        .iter()
                        .map(|b| scan.map.distance(pos.x, pos.y, b.x, b.y))
                        .min()
                        .unwrap_or_else(|| scan.map.distance(pos.x, pos.y, entry.x, entry.y));
                    (flank_dist, pos.y, pos.x)
                })
            } else {
                candidates.into_iter().min_by_key(|pos| {
                    (
                        scan.map.distance(pos.x, pos.y, entry.x, entry.y),
                        pos.y,
                        pos.x,
                    )
                })
            }
        };

        let try_buy_mobile = |stats: &UnitStats,
                              role: SlotKind,
                              anchor: GridPosition,
                              is_indirect: bool,
                              rem_funds: &mut u32,
                              used_facs: &mut HashSet<GridPosition>,
                              purchases: &mut Vec<BridgePurchase>,
                              near_mobile: &mut usize|
         -> bool {
            if mobile_capacity_reached(*near_mobile, near_cap) || *rem_funds < stats.cost {
                return false;
            }
            let Some(fac) = pick_mobile_facility(used_facs, stats, is_indirect) else {
                return false;
            };
            *rem_funds = rem_funds.saturating_sub(stats.cost);
            used_facs.insert(fac);
            if self.near_side.contains(&fac) && !self.flank_batteries.contains(&fac) {
                *near_mobile += 1;
            }
            purchases.push(BridgePurchase {
                fac,
                unit_type: stats.unit_type,
                role,
                anchor,
            });
            true
        };

        let try_zero_delay_infantry =
            |next_cost: u32,
             rem_funds: &mut u32,
             used_facs: &mut HashSet<GridPosition>,
             purchases: &mut Vec<BridgePurchase>,
             near_mobile: &mut usize| {
                let Some(foot_stats) = foot else {
                    return;
                };
                if count_total(purchases, &|s| roles.is_foot(s)) >= min_inf {
                    return;
                }
                if *rem_funds < foot_stats.cost {
                    return;
                }
                let no_delay =
                    if next_cost == 0 || *rem_funds >= next_cost.saturating_add(foot_stats.cost) {
                        true
                    } else if *rem_funds < next_cost && scan.my_income > 0 {
                        let turns_without = next_cost
                            .saturating_sub(*rem_funds)
                            .div_ceil(scan.my_income);
                        let turns_with = next_cost
                            .saturating_sub(rem_funds.saturating_sub(foot_stats.cost))
                            .div_ceil(scan.my_income);
                        turns_with <= turns_without
                    } else {
                        false
                    };
                if no_delay {
                    let _ = try_buy_mobile(
                        foot_stats,
                        SlotKind::Capture,
                        self.enemy_capital,
                        false,
                        rem_funds,
                        used_facs,
                        purchases,
                        near_mobile,
                    );
                }
            };

        // 1. 序盤中立占領フェーズ（ターン上限と中立物件限定の二重ガード）。
        let near_neutral_count = scan
            .neutral_properties
            .iter()
            .filter(|pos| self.near_side.contains(pos))
            .count();
        if scan.current_turn <= MAX_OPENING_CAPTURE_TURN
            && near_neutral_count > 0
            && let Some(foot_stats) = foot
        {
            let own_inf = count_total(&purchases, &|s| roles.is_foot(s));
            let need = MAX_OPENING_CAPTURERS
                .saturating_sub(own_inf)
                .min(MAX_OPENING_CAPTURERS_PER_TURN);
            for _ in 0..need {
                if !try_buy_mobile(
                    foot_stats,
                    SlotKind::Capture,
                    entry,
                    false,
                    &mut rem_funds,
                    &mut used_facs,
                    &mut purchases,
                    &mut near_mobile,
                ) {
                    break;
                }
            }
            if count_total(&purchases, &|s| roles.is_foot(s)) < MAX_OPENING_CAPTURERS {
                return purchases;
            }
        }

        // 1.5 序盤敵戦車ラッシュ迎撃: 砲台も突破戦車も無い状態で敵直接戦闘部隊が
        // すでに橋上または自陣へ侵入しているときは、軽自走砲（6,200G）を即生産して無力化する。
        // T03 で購入しても残資金 4,800G となり T05 の砲台#1 配備を遅らせない。
        let own_fixed_now = count_total(&purchases, &|s| roles.is_fixed_battery(s));
        let own_spearhead_now = count_total(&purchases, &|s| roles.is_spearhead_tank(s));
        let own_light_gun_now = count_total(&purchases, &|s| roles.is_anti_armor_light(s));
        let enemy_direct_on_bridge_or_near = scan.enemy_units.iter().any(|e| {
            !e.stats.can_capture
                && e.stats.min_range <= 1
                && (self.corridor_set.contains(&e.pos) || self.near_side.contains(&e.pos))
        });
        if own_fixed_now == 0
            && own_spearhead_now == 0
            && own_light_gun_now == 0
            && enemy_direct_on_bridge_or_near
            && let Some(light_stats) = anti_armor_light
        {
            if rem_funds >= light_stats.cost
                && !mobile_capacity_reached(near_mobile, near_cap)
                && let Some(fac) =
                    pick_light_gun_facility(self, scan, free_facilities, &used_facs, light_stats)
            {
                purchases.push(BridgePurchase {
                    fac,
                    unit_type: light_stats.unit_type,
                    role: SlotKind::Combat,
                    anchor: entry,
                });
                return purchases;
            }
            try_zero_delay_infantry(
                light_stats.cost,
                &mut rem_funds,
                &mut used_facs,
                &mut purchases,
                &mut near_mobile,
            );
            return purchases;
        }

        // 2. Priority 1: 不動超長射程砲台（通常最大3門、非首都かつ敵橋頭堡カバー施設限定）。
        let existing_batteries = count_total(&purchases, &|s| roles.is_fixed_battery(s));
        let owned_near_ground_facs = extras
            .friendly_properties
            .iter()
            .filter(|(pos, terrain)| {
                self.near_side.contains(pos) && is_ground_production_terrain(master, *terrain)
            })
            .count();
        let kill_zone: Vec<GridPosition> = self
            .corridor
            .iter()
            .chain(self.enemy_bridgehead.iter())
            .copied()
            .collect();
        let free_ground_after_one = |used_facs: &HashSet<GridPosition>| {
            free_facilities
                .iter()
                .filter(|(pos, terrain)| {
                    !used_facs.contains(pos)
                        && self.near_side.contains(pos)
                        && is_ground_production_terrain(master, *terrain)
                })
                .count()
                .saturating_sub(1)
        };

        if owned_near_ground_facs >= MIN_GROUND_FACS_FOR_FIXED_BATTERY
            && let Some(art_stats) = fixed_battery
        {
            if existing_batteries < BASE_FIXED_BATTERIES
                && free_ground_after_one(&used_facs) >= MIN_FREE_GROUND_FACS_AFTER_BATTERY
                && let Some(fac) = pick_fixed_battery_facility(
                    self,
                    scan,
                    free_facilities,
                    &used_facs,
                    art_stats,
                    &kill_zone,
                    existing_batteries,
                )
            {
                if rem_funds < art_stats.cost {
                    try_zero_delay_infantry(
                        art_stats.cost,
                        &mut rem_funds,
                        &mut used_facs,
                        &mut purchases,
                        &mut near_mobile,
                    );
                    return purchases;
                }
                rem_funds = rem_funds.saturating_sub(art_stats.cost);
                used_facs.insert(fac);
                purchases.push(BridgePurchase {
                    fac,
                    unit_type: art_stats.unit_type,
                    role: SlotKind::Combat,
                    anchor: entry,
                });
            }
        } else if fixed_battery.is_none()
            && count_total(&purchases, &|s| {
                roles.is_mobile_heavy_gun_primary(s) || roles.is_mobile_heavy_gun_fallback(s)
            }) == 0
            && let Some(gun_stats) = mobile_heavy_gun
        {
            // 不動砲台が存在しないマスターデータ向けのフォールバック。
            if !try_buy_mobile(
                gun_stats,
                SlotKind::Combat,
                entry,
                true,
                &mut rem_funds,
                &mut used_facs,
                &mut purchases,
                &mut near_mobile,
            ) {
                try_zero_delay_infantry(
                    gun_stats.cost,
                    &mut rem_funds,
                    &mut used_facs,
                    &mut purchases,
                    &mut near_mobile,
                );
                return purchases;
            }
        }

        // 3. Priority 3: 高速突破戦車ウェーブ（1ターン最大2両）。
        let mut bought_tank = 0usize;
        if let Some(tank_stats) = spearhead_tank {
            for _ in 0..MAX_SPEARHEAD_WAVE_PER_TURN {
                if !try_buy_mobile(
                    tank_stats,
                    SlotKind::Combat,
                    self.enemy_capital,
                    false,
                    &mut rem_funds,
                    &mut used_facs,
                    &mut purchases,
                    &mut near_mobile,
                ) {
                    break;
                }
                bought_tank += 1;
            }
        }

        // 4. Priority 4: 余剰資金／貯金ターンでのゼロ遅延歩兵補充。
        // 敵島突破後（直接部隊2両以上）は最大3体まで連続補充し、首都占領を早める。
        let tank_cost = spearhead_tank.map_or(0, |s| s.cost);
        if bought_tank == 0 || count_total(&purchases, &|s| roles.is_foot(s)) < min_inf {
            let max_inf_buys = if friendly_direct_on_far >= BREAKTHROUGH_DIRECT_ON_FAR_MIN {
                MIN_INFANTRY_AFTER_BREAKTHROUGH
            } else {
                1
            };
            for _ in 0..max_inf_buys {
                let before = purchases.len();
                try_zero_delay_infantry(
                    tank_cost,
                    &mut rem_funds,
                    &mut used_facs,
                    &mut purchases,
                    &mut near_mobile,
                );
                if purchases.len() == before {
                    break;
                }
            }
        }

        purchases
    }
}

/// 序盤敵戦車迎撃用の軽自走砲の生産施設を選ぶ。
/// `near_entry()` と `front_city` の両方を射程内に収める施設を最優先し、
/// 同点なら脇砲座カバー数・非首都を優先する。
fn pick_light_gun_facility(
    front: &SingleBridgeFront,
    scan: &BoardScan,
    free_facilities: &[(GridPosition, Terrain)],
    used_facs: &HashSet<GridPosition>,
    light_stats: &UnitStats,
) -> Option<GridPosition> {
    let map = &scan.map;
    let master = &scan.master_data;
    let entry = front.near_entry();
    let in_range = |src: GridPosition, dst: GridPosition| {
        let d = map.distance(src.x, src.y, dst.x, dst.y);
        (light_stats.min_range..=light_stats.max_range).contains(&d)
    };
    let candidates: Vec<(GridPosition, Terrain)> = free_facilities
        .iter()
        .copied()
        .filter(|(pos, terrain)| {
            !used_facs.contains(pos)
                && front.near_side.contains(pos)
                && is_ground_production_terrain(master, *terrain)
                && scan.can_produce(*terrain, light_stats.unit_type)
        })
        .collect();
    candidates
        .into_iter()
        .max_by_key(|(pos, terrain)| {
            let covers_entry = in_range(*pos, entry);
            let covers_front = front.front_city.is_none_or(|fc| in_range(*pos, fc));
            let flank_cov = front
                .flank_batteries
                .iter()
                .filter(|&&b| in_range(*pos, b))
                .count();
            (
                covers_entry && covers_front,
                covers_entry,
                flank_cov,
                u8::from(*terrain != Terrain::Capital),
                std::cmp::Reverse((pos.y, pos.x)),
            )
        })
        .map(|(pos, _)| pos)
}

/// 不動超長射程砲台の据付施設を選ぶ。
///
/// - 自陣島に非首都の地上生産施設が存在する場合は、首都を絶対に塞がない。
/// - 自陣島に敵橋頭堡を射程に収められる非首都施設が存在する盤面（Rule A）では、
///   敵橋頭堡をカバーできる施設だけに絞り、進撃路となる中央施設（例: (8,5)）や
///   後方施設（例: (0,3)）を壁化・浪費しない。
/// - 該当施設が存在しない盤面（Rule B: Square等）では、`front_city` 隣接の非脇・非不動占有マスを
///   最低1つ残して奪還進撃路の壁化を防ぐ。
/// - 緊急死角迎撃は既存砲台がまだ0門のときのみ発動し、いずれも `offensive_kill_zone` を最大化する。
fn pick_fixed_battery_facility(
    front: &SingleBridgeFront,
    scan: &BoardScan,
    free_facilities: &[(GridPosition, Terrain)],
    used_facs: &HashSet<GridPosition>,
    art_stats: &UnitStats,
    kill_zone: &[GridPosition],
    existing_batteries: usize,
) -> Option<GridPosition> {
    let master = &scan.master_data;
    let map = &scan.map;
    let in_range = |src: GridPosition, dst: GridPosition| {
        let d = map.distance(src.x, src.y, dst.x, dst.y);
        (art_stats.min_range..=art_stats.max_range).contains(&d)
    };
    let covers_bridgehead =
        |pos: GridPosition| front.enemy_bridgehead.iter().any(|&bh| in_range(pos, bh));

    let map_has_non_capital_fac = front.near_side.iter().any(|&pos| {
        map.get_terrain(pos.x, pos.y).is_some_and(|t| {
            t != Terrain::Capital
                && is_ground_production_terrain(master, t)
                && scan.can_produce(t, art_stats.unit_type)
        })
    });
    let bridgehead_battery_site_count = front
        .near_side
        .iter()
        .filter(|&&pos| {
            map.get_terrain(pos.x, pos.y).is_some_and(|t| {
                t != Terrain::Capital
                    && is_ground_production_terrain(master, t)
                    && scan.can_produce(t, art_stats.unit_type)
                    && covers_bridgehead(pos)
            })
        })
        .count();
    let strict_bridgehead_sites = bridgehead_battery_site_count >= BASE_FIXED_BATTERIES;

    let offensive_kill_zone: Vec<GridPosition> = front.corridor[front.corridor.len() / 2..]
        .iter()
        .chain(front.enemy_bridgehead.iter())
        .copied()
        .collect();

    let mut covered_by_existing: HashSet<GridPosition> = HashSet::default();
    let mut immobile_positions: HashSet<GridPosition> = HashSet::default();
    for u in &scan.my_units {
        if u.stats.max_movement <= IMMOBILE_MAX_MOVEMENT {
            immobile_positions.insert(u.pos);
            if u.stats.min_range >= FIXED_BATTERY_MIN_RANGE {
                for &kz in kill_zone {
                    let d = map.distance(u.pos.x, u.pos.y, kz.x, kz.y);
                    if (u.stats.min_range..=u.stats.max_range).contains(&d) {
                        covered_by_existing.insert(kz);
                    }
                }
            }
        }
    }

    let score_tile = |pos: GridPosition, terrain: Terrain| {
        let newly_offensive = offensive_kill_zone
            .iter()
            .filter(|&&kz| !covered_by_existing.contains(&kz) && in_range(pos, kz))
            .count();
        let offensive_count = offensive_kill_zone
            .iter()
            .filter(|&&kz| in_range(pos, kz))
            .count();
        let newly_all = kill_zone
            .iter()
            .filter(|&&kz| !covered_by_existing.contains(&kz) && in_range(pos, kz))
            .count();
        let bridgehead = front
            .enemy_bridgehead
            .iter()
            .filter(|&&bh| in_range(pos, bh))
            .count();
        (
            offensive_count,
            newly_offensive,
            newly_all,
            bridgehead,
            u8::from(terrain != Terrain::Capital),
            std::cmp::Reverse((pos.y, pos.x)),
        )
    };

    // Rule B 用: front_city が自軍不動砲台で占められていない間、隣接する進撃路マスを0にしない。
    let keeps_front_city_lane = |candidate: GridPosition| -> bool {
        let Some(fc) = front.front_city else {
            return true;
        };
        if immobile_positions.contains(&fc) || candidate == fc {
            return true;
        }
        map.get_adjacent(fc.x, fc.y).into_iter().any(|(nx, ny)| {
            let adj = GridPosition { x: nx, y: ny };
            front.near_side.contains(&adj)
                && !front.flank_batteries.contains(&adj)
                && adj != candidate
                && !immobile_positions.contains(&adj)
        })
    };

    let entry = front.near_entry();
    let uncontested_near_invader = scan.enemy_units.iter().any(|e| {
        (e.pos == entry || front.near_side.contains(&e.pos))
            && !e.stats.can_capture
            && e.stats.min_range <= 1
            && !scan.my_units.iter().any(|ally| {
                ally.stats.min_range > 1 && {
                    let d = map.distance(ally.pos.x, ally.pos.y, e.pos.x, e.pos.y);
                    (ally.stats.min_range..=ally.stats.max_range).contains(&d)
                }
            })
    });
    let has_own_direct_armor = scan
        .my_units
        .iter()
        .any(|u| !u.stats.can_capture && u.stats.min_range <= 1);
    let would_seal_near_cut = |candidate: GridPosition| -> bool {
        let Some(own_cap) = scan.capital_position else {
            return false;
        };
        if own_cap == candidate || immobile_positions.contains(&own_cap) {
            return false;
        }
        let mut visited: HashSet<GridPosition> = HashSet::default();
        let mut queue = std::collections::VecDeque::new();
        visited.insert(own_cap);
        queue.push_back(own_cap);
        while let Some(cur) = queue.pop_front() {
            if map.distance(cur.x, cur.y, entry.x, entry.y) == 1 {
                return false;
            }
            for (nx, ny) in map.get_adjacent(cur.x, cur.y) {
                let next = GridPosition { x: nx, y: ny };
                if front.near_side.contains(&next)
                    && next != candidate
                    && !immobile_positions.contains(&next)
                    && visited.insert(next)
                {
                    queue.push_back(next);
                }
            }
        }
        true
    };

    let adj_direct_threat = |pos: GridPosition, terrain: Terrain| -> u32 {
        let def_bonus = master.get_terrain_defense_bonus(terrain).min(100);
        scan.enemy_units
            .iter()
            .filter(|e| e.stats.min_range <= 1 && map.distance(pos.x, pos.y, e.pos.x, e.pos.y) == 1)
            .map(|e| {
                let base = max_base_dmg(&scan.damage_chart, e.stats.unit_type, art_stats.unit_type);
                base.saturating_mul(e.hp).saturating_mul(100 - def_bonus) / 10_000
            })
            .sum()
    };

    let candidates: Vec<(GridPosition, Terrain)> = free_facilities
        .iter()
        .copied()
        .filter(|(pos, terrain)| {
            !used_facs.contains(pos)
                && front.near_side.contains(pos)
                && (!map_has_non_capital_fac || *terrain != Terrain::Capital)
                && is_ground_production_terrain(master, *terrain)
                && scan.can_produce(*terrain, art_stats.unit_type)
                && adj_direct_threat(*pos, *terrain) < FIXED_BATTERY_ADJ_THREAT_MAX_DMG
                && keeps_front_city_lane(*pos)
                && !(uncontested_near_invader && !has_own_direct_armor && would_seal_near_cut(*pos))
                && (!strict_bridgehead_sites || covers_bridgehead(*pos))
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }

    // 緊急死角迎撃は既存砲台が0門のときのみ発動し、1門目以降の最適配置を崩さない。
    let emergency_enemy = if existing_batteries == 0 {
        front.front_city.and_then(|fc| {
            scan.enemy_units
                .iter()
                .filter(|e| front.corridor_set.contains(&e.pos) || front.near_side.contains(&e.pos))
                .filter(|e| {
                    !scan.my_units.iter().any(|ally| {
                        ally.stats.min_range > 1 && {
                            let d = map.distance(ally.pos.x, ally.pos.y, e.pos.x, e.pos.y);
                            (ally.stats.min_range..=ally.stats.max_range).contains(&d)
                        }
                    })
                })
                .min_by_key(|e| (map.distance(e.pos.x, e.pos.y, fc.x, fc.y), e.pos.y, e.pos.x))
                .filter(|e| map.distance(e.pos.x, e.pos.y, fc.x, fc.y) <= EMERGENCY_BLIND_SPOT_DIST)
                .map(|e| e.pos)
        })
    } else {
        None
    };

    if let Some(target_enemy) = emergency_enemy {
        let urgent: Vec<(GridPosition, Terrain)> = candidates
            .iter()
            .copied()
            .filter(|(pos, _)| in_range(*pos, target_enemy))
            .collect();
        if !urgent.is_empty() {
            return urgent
                .into_iter()
                .max_by_key(|&(pos, terrain)| score_tile(pos, terrain))
                .map(|(pos, _)| pos);
        }
    }

    candidates
        .into_iter()
        .max_by_key(|&(pos, terrain)| score_tile(pos, terrain))
        .map(|(pos, _)| pos)
}
