//! 試験（`OPENWARS_V4_INDIRECT_VALUE=1`、既定オフ）: 間接部隊の1発を、その射撃が生む価値で選ぶ。
//!
//! 1発の価値 = 削る敵の価値 + ( 撃った後に直接攻撃で倒す正味の価値 − 撃たない場合の正味の価値 )
//!
//! - 正味の価値は、直接攻撃の部隊（単独または削り役＋仕上げ役の2体）で乱数が最小でも倒しきれるとき、
//!   「撃破する敵の価格×HP − 直接攻撃の部隊が受ける反撃の価値」。倒しきれないか、損が上回るなら 0。
//! - このエンジンでは撃破する攻撃にも反撃がある（反撃は攻撃前の敵HPで計算される）。間接部隊が先に
//!   削ると、後の直接攻撃が受ける反撃も小さくなる。直接攻撃で足りる敵でも、損耗が大きければ撃つ価値がある。
//! - 撃破できるかは乱数の上乗せなしの基礎ダメージ、価値（与ダメージ・反撃）は乱数の期待値（+5）で見積もる。
//! - 直接攻撃の部隊の別の使い道（その部隊が他の敵へ向かう価値）はまだ入れていない。
//! - 座標・手番・調整定数は使わない。

use super::UnitView;
use crate::collections::{HashMap, HashSet};
use crate::components::{Ammo, GridPosition, Health, PlayerId, Property};
use crate::resources::{
    DamageChart, Map, MatchState, Players, Terrain, TurnNumber, UNIT_TYPE_MAP,
    master_data::{MasterDataRegistry, UnitName},
};
use crate::systems::combat::get_expected_damage;
use bevy_ecs::prelude::*;
use std::collections::BTreeSet;

type Cell = (usize, usize);

pub(crate) fn enabled() -> bool {
    std::env::var("OPENWARS_V4_INDIRECT_VALUE").as_deref() == Ok("1")
}

/// 試験（`OPENWARS_V4_INDIRECT_KILLS_FIRST=1`）: この1発でこの手番の撃破が成立するかを、価値より先に比べる。
/// 削っただけの敵は修理して戻るが、撃破した敵は行動そのものがなくなる。
pub(crate) fn kills_first() -> bool {
    std::env::var("OPENWARS_V4_INDIRECT_KILLS_FIRST").as_deref() == Ok("1")
}

/// 試験（`OPENWARS_V4_INDIRECT_KILLS_EXPECTED=1`）: [`kills_first`] の「この1発で撃破が成立するか」のうち、
/// 「撃った後に倒しきれるか」を期待値（+5）でも認める。「撃たなければ倒せない」は従来どおり確定
/// （乱数が最小）で判定する。1発の価値の式は変えない。
///
/// 「撃たなければ倒せない」まで期待値にすると、直接攻撃の部隊2体で期待値なら倒せる敵への射撃が
/// 成立から外れる（人間戦 T12 で、ロケットが (8,7) の歩兵を撃たなくなり、その奥の爆撃機が残った）。
///
/// 最小で判定すると、乱数次第でほぼ仕上がる射撃（例: 重自走砲の最小81でロケットが HP19 残り、
/// 歩兵の基礎15では最小で届かないが、期待値では 86 と 20 で仕上がる）を「成立しない」とみなし、
/// 価値の小さい確定の撃破を選んでしまう。
pub(crate) fn kills_expected() -> bool {
    std::env::var("OPENWARS_V4_INDIRECT_KILLS_EXPECTED").as_deref() == Ok("1")
}

/// 試験（`OPENWARS_V4_PRODUCTION_FACILITY_RELIEF=1`）: 生産需要に対して空き施設が不足しているとき、
/// 撃破が成立せず生産コストより価値の低い間接射撃を見送って安全な非生産マスへ退去する。
pub(crate) fn production_facility_relief_enabled() -> bool {
    std::env::var("OPENWARS_V4_PRODUCTION_FACILITY_RELIEF").as_deref() == Ok("1")
}

/// 試験（`OPENWARS_V4_INDIRECT_PAIR_KILL=1`）: 間接部隊2体の最小ダメージ合計で確定撃破できる敵を、
/// 両砲の他標的の機会費用合計を上回るときだけ組として選び、2発目を予約する。
pub(crate) fn pair_kill_enabled() -> bool {
    std::env::var("OPENWARS_V4_INDIRECT_PAIR_KILL").as_deref() == Ok("1")
}

/// 試験（`OPENWARS_V4_INDIRECT_THREAT=1`）: 1発の価値に、撃つ敵が次の敵手番に自軍へ与えられる損害の減り分を足し、
/// 「撃破が成立する射撃を先に選ぶ」順位（[`kills_first`]）の代わりに、この価値だけで撃ち手と標的を選ぶ。
///
/// 損害は、敵が今の位置から 1 手番で届く自軍の部隊（直接攻撃は移動して隣に入れるマス、間接攻撃は今の位置からの射程）
/// への、乱数の期待値（+5）での最大の損害の価値（価格×HP）。敵の実際の動きは予想しない。
/// 減り分は、撃つ前の HP での損害から、撃った後の HP（倒しきれるなら 0）での損害を引いた値。
pub(crate) fn threat_enabled() -> bool {
    std::env::var("OPENWARS_V4_INDIRECT_THREAT").as_deref() == Ok("1")
}

/// 2砲確定撃破の1発目が撃たれた後に、同じ手番で2発目を撃つ予約。
#[derive(Resource)]
pub(crate) struct PendingIndirectFinish {
    pub(crate) player: PlayerId,
    pub(crate) turn: TurnNumber,
    pub(crate) shooter: Entity,
    pub(crate) position: GridPosition,
    pub(crate) target: Entity,
}

/// 予約された2砲目の射撃を実盤面で確認して実行する。
pub(crate) fn continue_indirect_finish(
    world: &mut World,
    player: PlayerId,
    skip: &HashSet<Entity>,
) -> Option<(Entity, crate::ai::command::AiCommand)> {
    if !pair_kill_enabled() {
        return None;
    }
    let pending = world.remove_resource::<PendingIndirectFinish>()?;
    if pending.player != player
        || pending.turn != world.resource::<MatchState>().current_turn_number
    {
        return None;
    }
    let map = world.get_resource::<Map>()?;
    let all = super::units(world, skip);
    let shooter = all
        .iter()
        .find(|u| u.entity == pending.shooter && u.available && u.position == pending.position)?;
    let target = all.iter().find(|u| u.entity == pending.target)?;
    let d = map.distance(
        shooter.position.x,
        shooter.position.y,
        target.position.x,
        target.position.y,
    );
    if !(shooter.stats.min_range..=shooter.stats.max_range).contains(&d) {
        return None;
    }
    let minimum = indirect_base(world, shooter, target);
    if minimum < target.hp {
        return None;
    }
    Some((
        shooter.entity,
        crate::ai::command::AiCommand::Attack {
            target_pos: pending.position,
            target_entity: pending.target,
        },
    ))
}

/// 乱数の期待値（上乗せ 0〜10 の平均）。既存の `evaluate_attack_exchange` と同じ見積もり。
const MEAN_BONUS: u32 = 5;

pub(crate) struct Valuer<'a> {
    world: &'a World,
    map: &'a Map,
    registry: &'a MasterDataRegistry,
    chart: &'a DamageChart,
    /// 直接攻撃の部隊と、使える射点（届く空いた隣接マス、または今いるマス）を探すための到達マス。
    directs: &'a [(&'a UnitView, BTreeSet<Cell>)],
    occupied: &'a HashMap<Cell, crate::systems::movement::OccupantInfo>,
}

impl<'a> Valuer<'a> {
    pub(super) fn new(
        world: &'a World,
        directs: &'a [(&'a UnitView, BTreeSet<Cell>)],
        occupied: &'a HashMap<Cell, crate::systems::movement::OccupantInfo>,
    ) -> Option<Self> {
        Some(Self {
            world,
            map: world.get_resource::<Map>()?,
            registry: world.get_resource::<MasterDataRegistry>()?,
            chart: world.get_resource::<DamageChart>()?,
            directs,
            occupied,
        })
    }

    fn defense(&self, (x, y): Cell) -> u32 {
        self.map.get_terrain(x, y).map_or(0, |terrain| {
            self.registry.get_terrain_defense_bonus(terrain)
        })
    }

    fn max_hp(&self, unit: &UnitView) -> u32 {
        self.world
            .get::<Health>(unit.entity)
            .map_or(100, |health| health.max)
            .max(1)
    }

    /// HP `hp` の部隊 `unit` の価値（価格×HP/最大HP）。
    pub(super) fn value(&self, unit: &UnitView, hp: u32) -> u64 {
        u64::from(unit.stats.cost) * u64::from(hp) / u64::from(self.max_hp(unit))
    }

    /// 直接攻撃の基礎ダメージ（乱数の上乗せなし）。
    fn base(&self, attacker: &UnitView, foe: &UnitView) -> u32 {
        get_expected_damage(
            &attacker.stats,
            attacker.hp,
            (u32::MAX, u32::MAX),
            &foe.stats,
            self.defense((foe.position.x, foe.position.y)),
            1,
            self.registry,
            self.chart,
            false,
        )
    }

    /// HP `foe_hp` の敵から、射点 `tile` にいる `attacker` が受ける反撃の価値（期待値）。
    pub(super) fn counter_value(
        &self,
        foe: &UnitView,
        foe_hp: u32,
        attacker: &UnitView,
        tile: Cell,
    ) -> u64 {
        if foe_hp == 0 {
            return 0;
        }
        let ammo = self
            .world
            .get::<Ammo>(foe.entity)
            .map_or((0, 0), |ammo| (ammo.ammo1, ammo.ammo2));
        let damage = get_expected_damage(
            &foe.stats,
            foe_hp,
            ammo,
            &attacker.stats,
            self.defense(tile),
            1,
            self.registry,
            self.chart,
            true,
        );
        if damage == 0 {
            return 0;
        }
        self.value(attacker, (damage + MEAN_BONUS).min(attacker.hp))
    }

    /// `attacker` が `foe` を撃てる射点のうち、防御の高いマス（`except` は除く）。
    fn tile(
        &self,
        attacker: &UnitView,
        reach: &BTreeSet<Cell>,
        foe: &UnitView,
        except: Option<Cell>,
    ) -> Option<Cell> {
        let own = (attacker.position.x, attacker.position.y);
        self.map
            .get_adjacent(foe.position.x, foe.position.y)
            .into_iter()
            .filter(|&tile| Some(tile) != except)
            .filter(|&tile| {
                tile == own || (reach.contains(&tile) && !self.occupied.contains_key(&tile))
            })
            .max_by_key(|&(x, y)| (self.defense((x, y)), std::cmp::Reverse((y, x))))
    }

    /// HP `hp` の敵 `foe` が、次の敵手番に今の位置から届く自軍（`player`）の部隊へ与えられる最大の損害の価値。
    /// 直接攻撃の敵は `reach`（移動できるマス）から隣に入れる部隊、間接攻撃の敵は今の位置から射程内の部隊を狙える。
    fn threat(&self, foe: &UnitView, hp: u32, reach: &BTreeSet<Cell>, own: &[&UnitView]) -> u64 {
        if hp == 0 {
            return 0;
        }
        let ammo = self
            .world
            .get::<Ammo>(foe.entity)
            .map_or((0, 0), |ammo| (ammo.ammo1, ammo.ammo2));
        let foe_cell = (foe.position.x, foe.position.y);
        own.iter()
            .filter_map(|unit| {
                let distance = self.map.distance(
                    foe.position.x,
                    foe.position.y,
                    unit.position.x,
                    unit.position.y,
                );
                let in_reach = if foe.stats.min_range > 1 {
                    // 間接攻撃は移動した後には撃てないので、今の位置からの射程だけ
                    (foe.stats.min_range..=foe.stats.max_range).contains(&distance)
                } else {
                    self.map
                        .get_adjacent(unit.position.x, unit.position.y)
                        .into_iter()
                        .any(|tile| {
                            tile == foe_cell
                                || (reach.contains(&tile) && !self.occupied.contains_key(&tile))
                        })
                };
                if !in_reach {
                    return None;
                }
                let damage = get_expected_damage(
                    &foe.stats,
                    hp,
                    ammo,
                    &unit.stats,
                    self.defense((unit.position.x, unit.position.y)),
                    if foe.stats.min_range > 1 { distance } else { 1 },
                    self.registry,
                    self.chart,
                    false,
                );
                (damage > 0).then(|| self.value(unit, (damage + MEAN_BONUS).min(unit.hp)))
            })
            .max()
            .unwrap_or(0)
    }

    /// HP `hp` の敵を、直接攻撃の部隊で乱数が最小でも倒しきるときの正味の価値（最良の案）。
    fn net_direct_kill(&self, foe: &UnitView, hp: u32) -> u64 {
        self.net_direct_kill_with(foe, hp, 0)
    }

    /// [`Self::net_direct_kill`] の、ダメージに乱数の上乗せ `bonus` を足して倒しきれるかを見る版
    /// （`bonus` = 0 なら確定、[`MEAN_BONUS`] なら期待値）。
    fn net_direct_kill_with(&self, foe: &UnitView, hp: u32, bonus: u32) -> u64 {
        if hp == 0 {
            return 0;
        }
        let kill = self.value(foe, hp);
        let options = self
            .directs
            .iter()
            .filter_map(|(unit, reach)| {
                let damage = self.base(unit, foe);
                let damage = if damage > 0 { damage + bonus } else { 0 };
                let tile = self.tile(unit, reach, foe, None)?;
                (damage > 0).then_some((*unit, reach, damage, tile))
            })
            .collect::<Vec<_>>();
        let mut best = 0_u64;
        for &(unit, _, damage, tile) in &options {
            if damage >= hp {
                let cost = self.counter_value(foe, hp, unit, tile);
                best = best.max(kill.saturating_sub(cost));
            }
        }
        for &(chip, _, chip_damage, chip_tile) in &options {
            if chip_damage >= hp {
                continue;
            }
            // 削った後の残りHPは乱数が最小の場合（仕上げ役が受ける反撃は最も大きく見積もる）
            let left = hp - chip_damage;
            for &(finisher, reach, finish_damage, _) in &options {
                if finisher.entity == chip.entity || finish_damage < left {
                    continue;
                }
                let Some(finish_tile) = self.tile(finisher, reach, foe, Some(chip_tile)) else {
                    continue;
                };
                let cost = self.counter_value(foe, hp, chip, chip_tile)
                    + self.counter_value(foe, left, finisher, finish_tile);
                best = best.max(kill.saturating_sub(cost));
            }
        }
        best
    }
}

/// `shooter` がその場から `foe` を撃つときの基礎ダメージ（乱数の上乗せなし）。
pub(super) fn indirect_base(world: &World, shooter: &UnitView, foe: &UnitView) -> u32 {
    let (Some(map), Some(registry), Some(chart)) = (
        world.get_resource::<Map>(),
        world.get_resource::<MasterDataRegistry>(),
        world.get_resource::<DamageChart>(),
    ) else {
        return 0;
    };
    let ammo = world
        .get::<Ammo>(shooter.entity)
        .map_or((0, 0), |ammo| (ammo.ammo1, ammo.ammo2));
    let defense = map
        .get_terrain(foe.position.x, foe.position.y)
        .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain));
    get_expected_damage(
        &shooter.stats,
        shooter.hp,
        ammo,
        &foe.stats,
        defense,
        map.distance(
            shooter.position.x,
            shooter.position.y,
            foe.position.x,
            foe.position.y,
        ),
        registry,
        chart,
        false,
    )
}

/// 選択された間接射撃の詳細。
pub(super) struct ShotChoice {
    pub(super) shooter: Entity,
    pub(super) position: GridPosition,
    pub(super) target: Entity,
    pub(super) enables_kill: bool,
    pub(super) value: u64,
    pub(super) partner: Option<(Entity, GridPosition)>,
}

/// 間接部隊の撃ち手と標的のうち、価値が最大の組（価値 0 の射撃は撃たない）。
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn best_shot(
    world: &World,
    player: PlayerId,
    all: &[UnitView],
    directs: &[(&UnitView, BTreeSet<Cell>)],
    occupied: &HashMap<Cell, crate::systems::movement::OccupantInfo>,
    kills_first: bool,
    kills_expected: bool,
) -> Option<(Entity, crate::components::GridPosition, Entity, u64)> {
    best_shot_detail(
        world,
        player,
        all,
        directs,
        occupied,
        kills_first,
        kills_expected,
    )
    .map(|c| (c.shooter, c.position, c.target, c.value))
}

/// 2砲の最小ダメージ合計で確定撃破できる敵について、両砲の他標的の機会費用合計を上回るときだけ
/// `enables_kill = true` に昇格させ、相方の `(Entity, GridPosition)` を返す。
/// 陣地線上の敵への単発撃破を持つ砲は引き抜かない。
fn promote_pair_kills(
    candidates: &mut [Shot<'_>],
    minimums: &HashMap<(Entity, Entity), u32>,
    direct_before: &HashMap<Entity, u64>,
    valuer: &Valuer<'_>,
    line_cells: &HashSet<GridPosition>,
) -> HashMap<(Entity, Entity), (Entity, GridPosition)> {
    let original = candidates.to_vec();
    let has_line_solo_kill = |unit: Entity| {
        original
            .iter()
            .any(|((ek, _), s, f)| s.entity == unit && *ek && line_cells.contains(&f.position))
    };
    /// 単発撃破を2つ取るときと2砲で1体倒すときの頭数差を反映する機会費用倍率。
    const SOLO_KILL_OPPORTUNITY_FACTOR: u64 = 2;
    let best_other = |unit: Entity, foe: Entity| {
        original
            .iter()
            .filter(|(_, s, f)| s.entity == unit && f.entity != foe)
            .map(|((ek, val), ..)| {
                if *ek {
                    val.saturating_mul(SOLO_KILL_OPPORTUNITY_FACTOR)
                } else {
                    *val
                }
            })
            .max()
            .unwrap_or(0)
    };
    let mut partners = HashMap::default();
    for (rank, shooter, foe) in candidates.iter_mut() {
        if rank.0
            || direct_before.get(&foe.entity).copied().unwrap_or(0) > 0
            || has_line_solo_kill(shooter.entity)
        {
            continue;
        }
        let first = minimums
            .get(&(shooter.entity, foe.entity))
            .copied()
            .unwrap_or(0);
        if first == 0 || first >= foe.hp {
            continue;
        }
        let alt_shooter = best_other(shooter.entity, foe.entity);
        let best_partner = original
            .iter()
            .filter(|(_, p, t)| {
                p.entity != shooter.entity
                    && t.entity == foe.entity
                    && !has_line_solo_kill(p.entity)
            })
            .filter(|(_, p, _)| {
                first.saturating_add(minimums.get(&(p.entity, foe.entity)).copied().unwrap_or(0))
                    >= foe.hp
            })
            .filter_map(|(_, p, _)| {
                let alt_partner = best_other(p.entity, foe.entity);
                let net = valuer
                    .value(foe, foe.hp)
                    .saturating_sub(alt_shooter.saturating_add(alt_partner));
                (net > 0).then_some((net, p.entity, p.position))
            })
            .max_by_key(|(net, e, pos)| (*net, std::cmp::Reverse((pos.y, pos.x, e.to_bits()))));
        if let Some((net, partner_entity, partner_pos)) = best_partner {
            *rank = (true, net);
            partners.insert((shooter.entity, foe.entity), (partner_entity, partner_pos));
        }
    }
    partners
}

/// 間接部隊の最良射撃と、撃破成立フラグ・価値を返す。
pub(super) fn best_shot_detail(
    world: &World,
    player: PlayerId,
    all: &[UnitView],
    directs: &[(&UnitView, BTreeSet<Cell>)],
    occupied: &HashMap<Cell, crate::systems::movement::OccupantInfo>,
    kills_first: bool,
    kills_expected: bool,
) -> Option<ShotChoice> {
    let valuer = Valuer::new(world, directs, occupied)?;
    let chart = valuer.chart;
    let mut candidates: Vec<Shot> = Vec::new();
    let mut minimums = HashMap::<(Entity, Entity), u32>::default();
    // 敵ごとの「撃たない場合」の正味の価値は撃ち手によらないので1回だけ求める
    let mut without = HashMap::<Entity, u64>::default();
    // 試験: 敵ごとの移動できるマスと、撃つ前の HP での脅威（撃ち手によらないので1回だけ求める）
    let threat = threat_enabled();
    let own: Vec<&UnitView> = all.iter().filter(|u| u.owner == player).collect();
    let mut threats = HashMap::<Entity, (BTreeSet<Cell>, u64)>::default();
    for shooter in all
        .iter()
        .filter(|u| u.owner == player && u.available && u.stats.min_range > 1)
    {
        for foe in all.iter().filter(|u| u.owner != player) {
            let distance = valuer.map.distance(
                shooter.position.x,
                shooter.position.y,
                foe.position.x,
                foe.position.y,
            );
            if distance < shooter.stats.min_range || distance > shooter.stats.max_range {
                continue;
            }
            let Some(exchange) = crate::ai::pruning::evaluate_attack_exchange(
                world,
                shooter.entity,
                foe.entity,
                shooter.position,
                chart,
            ) else {
                continue;
            };
            if exchange.expected_damage == 0 {
                continue;
            }
            let minimum = indirect_base(world, shooter, foe);
            if minimum > 0 {
                minimums.insert((shooter.entity, foe.entity), minimum);
            }
            let dealt = valuer.value(foe, exchange.expected_damage.min(foe.hp));
            let before = *without
                .entry(foe.entity)
                .or_insert_with(|| valuer.net_direct_kill(foe, foe.hp));
            let after = valuer.net_direct_kill(foe, foe.hp.saturating_sub(minimum));
            let mut value = (dealt + after).saturating_sub(before);
            // 試験: 撃つ敵が次の敵手番に自軍へ与えられる損害の減り分を足す
            let threat_cut = if threat {
                let (reach, full) = threats.entry(foe.entity).or_insert_with(|| {
                    let reach = if foe.stats.min_range > 1 {
                        BTreeSet::new()
                    } else {
                        super::reachable(valuer.map, valuer.registry, valuer.occupied, foe)
                    };
                    let full = valuer.threat(foe, foe.hp, &reach, &own);
                    (reach, full)
                });
                let full = *full;
                // この1発（と後の直接攻撃）で倒しきれるなら脅威はなくなる
                let left = if minimum >= foe.hp || after > 0 {
                    0
                } else {
                    foe.hp.saturating_sub(exchange.expected_damage)
                };
                full.saturating_sub(valuer.threat(foe, left, reach, &own))
            } else {
                0
            };
            value += threat_cut;
            trace(
                shooter,
                foe,
                exchange.expected_damage,
                minimum,
                dealt,
                before,
                after,
                value,
            );
            // 撃破が成立する: 乱数が最小でも1発で倒すか、撃った後に直接攻撃で倒しきれる（撃たなければ倒せない）
            let enables_kill = kills_first
                && before == 0
                && (minimum >= foe.hp
                    || after > 0
                    // 試験: 撃った後は期待値で倒しきれれば成立とみなす
                    || (kills_expected && {
                        let shot = exchange.expected_damage;
                        shot >= foe.hp
                            || valuer.net_direct_kill_with(
                                foe,
                                foe.hp.saturating_sub(shot),
                                MEAN_BONUS,
                            ) > 0
                    }));
            // 試験: 脅威を足すときは、撃破の成立を先に比べず価値だけで選ぶ（撃破の有無は退去の判定にだけ使う）
            let rank = (enables_kill && !threat, value);
            if value > 0 {
                candidates.push((rank, shooter, foe));
            }
        }
    }
    let partners = if kills_first && pair_kill_enabled() {
        let line_cells: HashSet<GridPosition> =
            super::line_cells(world, player).into_iter().collect();
        promote_pair_kills(&mut candidates, &minimums, &without, &valuer, &line_cells)
    } else {
        HashMap::default()
    };
    if super::meaningful_ties() {
        return break_ties(&candidates).map(|((enables_kill, value), shooter, foe)| ShotChoice {
            shooter: shooter.entity,
            position: shooter.position,
            target: foe.entity,
            enables_kill,
            value,
            partner: partners.get(&(shooter.entity, foe.entity)).copied(),
        });
    }
    candidates
        .iter()
        .enumerate()
        .max_by_key(|(index, (rank, shooter, _))| {
            (
                *rank,
                std::cmp::Reverse(shooter.entity.to_bits()),
                std::cmp::Reverse(*index),
            )
        })
        .map(|(_, ((enables_kill, value), shooter, foe))| ShotChoice {
            shooter: shooter.entity,
            position: shooter.position,
            target: foe.entity,
            enables_kill: *enables_kill,
            value: *value,
            partner: partners.get(&(shooter.entity, foe.entity)).copied(),
        })
}

/// 生産施設上の間接部隊について、撃破が成立せず（`!enables_kill`）かつ今の空き施設だけでは
/// 買えない生産需要をこの施設が空くことで満たせる（かつ射撃価値 < その生産コスト）なら、
/// 安全な非生産マスへの退去先を返す。
pub(super) fn vacate_for_production_if_needed(
    world: &World,
    player: PlayerId,
    choice: &ShotChoice,
    all: &[UnitView],
    occupied: &HashMap<Cell, crate::systems::movement::OccupantInfo>,
) -> Option<GridPosition> {
    if choice.enables_kill {
        return None;
    }
    let shooter = all.iter().find(|unit| unit.entity == choice.shooter)?;
    let map = world.get_resource::<Map>()?;
    let registry = world.get_resource::<MasterDataRegistry>()?;
    let position = shooter.position;
    let site = world.iter_entities().find_map(|entity| {
        (entity.get::<GridPosition>() == Some(&position))
            .then(|| entity.get::<Property>())
            .flatten()
    })?;
    if site.owner_id != Some(player) || !registry.is_production_facility(site.terrain.as_str()) {
        return None;
    }
    let capitals = world
        .iter_entities()
        .filter_map(|entity| {
            let property = entity.get::<Property>()?;
            (property.owner_id == Some(player) && property.terrain == Terrain::Capital)
                .then_some(entity.get::<GridPosition>().copied())
                .flatten()
        })
        .collect::<Vec<_>>();
    if !crate::systems::production::is_within_production_range(
        &capitals,
        position.x,
        position.y,
        map.topology,
    ) {
        return None;
    }

    // 自軍の生産可能な空き施設一覧
    let free_sites: Vec<(GridPosition, Terrain)> = world
        .iter_entities()
        .filter_map(|entity| {
            let property = entity.get::<Property>()?;
            let cell = *entity.get::<GridPosition>()?;
            (property.owner_id == Some(player)
                && registry.is_production_facility(property.terrain.as_str())
                && crate::systems::production::is_within_production_range(
                    &capitals,
                    cell.x,
                    cell.y,
                    map.topology,
                )
                && !occupied.contains_key(&(cell.x, cell.y)))
            .then_some((cell, property.terrain))
        })
        .collect();

    let needed_cost = if let Some(planned) =
        crate::ai::v4::forced_production::planned_purchases_preview(world, player)
    {
        // 強制購入予定がある場合: 現在の空き施設だけで割り当てて買えない予定があり、
        // かつ shooter の施設で生産できるものが残っていればその最大コストを返す。
        let mut used = vec![false; free_sites.len()];
        let mut unfilled_max_cost = 0_u32;
        for (req_pos, unit_type, cost) in planned {
            let mut candidates: Vec<usize> = (0..free_sites.len())
                .filter(|&i| {
                    !used[i] && registry.can_produce_unit(free_sites[i].1.as_str(), unit_type)
                })
                .collect();
            candidates.sort_by_key(|&i| {
                let p = free_sites[i].0;
                (map.distance(p.x, p.y, req_pos.x, req_pos.y), p.y, p.x)
            });
            if let Some(&chosen) = candidates.first() {
                used[chosen] = true;
            } else if registry.can_produce_unit(site.terrain.as_str(), unit_type) {
                unfilled_max_cost = unfilled_max_cost.max(cost);
            }
        }
        if unfilled_max_cost == 0 {
            return None;
        }
        unfilled_max_cost
    } else {
        // 通常 V4 生産: この施設で買える最安ユニットの資金があり、同種空き施設数が需要未満か
        let (kind, cost) = UNIT_TYPE_MAP
            .iter()
            .filter(|(kind, _)| registry.can_produce_unit(site.terrain.as_str(), *kind))
            .filter_map(|(kind, name)| {
                registry
                    .create_unit_stats(&UnitName((*name).to_owned()))
                    .ok()
                    .map(|stats| (*kind, stats.cost))
            })
            .min_by_key(|(_, cost)| *cost)?;
        let funds = world
            .get_resource::<Players>()?
            .0
            .iter()
            .find(|p| p.id == player)?
            .funds;
        if funds < cost || cost == 0 {
            return None;
        }
        let matching_free = free_sites
            .iter()
            .filter(|(_, terrain)| registry.can_produce_unit(terrain.as_str(), kind))
            .count();
        let demand = (funds / cost) as usize;
        if matching_free >= demand {
            return None;
        }
        cost
    };

    if choice.value >= u64::from(needed_cost) {
        return None;
    }

    let enemy_capitals: Vec<GridPosition> = world
        .iter_entities()
        .filter_map(|entity| {
            let property = entity.get::<Property>()?;
            (property.owner_id.is_some_and(|owner| owner != player)
                && property.terrain == Terrain::Capital)
                .then_some(entity.get::<GridPosition>().copied())
                .flatten()
        })
        .collect();

    super::reachable(map, registry, occupied, shooter)
        .into_iter()
        .filter(|&(x, y)| {
            (x, y) != (position.x, position.y)
                && !occupied.contains_key(&(x, y))
                && !super::is_own_production(world, registry, player, x, y)
        })
        .filter_map(|(x, y)| {
            let cell = GridPosition { x, y };
            super::safe_advance::survives(world, player, choice.shooter, cell).then_some(cell)
        })
        .max_by_key(|cell| {
            let targets = all
                .iter()
                .filter(|foe| foe.owner != player)
                .filter(|foe| {
                    let d = map.distance(cell.x, cell.y, foe.position.x, foe.position.y);
                    (shooter.stats.min_range..=shooter.stats.max_range).contains(&d)
                })
                .count();
            let defense = map
                .get_terrain(cell.x, cell.y)
                .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain));
            let to_cap = enemy_capitals
                .iter()
                .map(|cap| map.distance(cell.x, cell.y, cap.x, cap.y))
                .min()
                .unwrap_or(0);
            (
                targets,
                defense,
                std::cmp::Reverse(to_cap),
                std::cmp::Reverse((cell.y, cell.x)),
            )
        })
}

/// 射撃の候補（順位、撃ち手、標的）。
type Shot<'a> = ((bool, u64), &'a UnitView, &'a UnitView);

/// 試験（`OPENWARS_V4_MEANINGFUL_TIES=1`）: 順位が最大の射撃のうち、同点を意味のある基準で選ぶ。
/// 1. 撃ち手の機会費用が小さい: その撃ち手がほかの敵を撃った場合の最良の順位が低い（ほかに撃つ先の
///    ない撃ち手を先に使い、ほかでも役に立つ撃ち手を残す）。
/// 2. 標的の取り合いが少ない: その敵を撃てるほかの撃ち手が少ない（今撃たないと撃てなくなる敵を先に）。
/// 3. それでも同点なら位置（撃ち手、標的の順。Entity の番号にはよらない）。
fn break_ties<'a>(candidates: &[Shot<'a>]) -> Option<Shot<'a>> {
    let top = candidates.iter().map(|(rank, ..)| *rank).max()?;
    candidates
        .iter()
        .filter(|(rank, ..)| *rank == top)
        .min_by_key(|(_, shooter, foe)| {
            let opportunity = candidates
                .iter()
                .filter(|(_, s, f)| s.entity == shooter.entity && f.entity != foe.entity)
                .map(|(rank, ..)| *rank)
                .max();
            let others = candidates
                .iter()
                .filter(|(_, s, f)| f.entity == foe.entity && s.entity != shooter.entity)
                .map(|(_, s, _)| s.entity)
                .collect::<HashSet<_>>()
                .len();
            (
                opportunity,
                others,
                shooter.tie_rank(true),
                foe.tie_rank(true),
            )
        })
        .copied()
}

#[allow(clippy::too_many_arguments)]
fn trace(
    shooter: &UnitView,
    foe: &UnitView,
    expected: u32,
    minimum: u32,
    dealt: u64,
    before: u64,
    after: u64,
    value: u64,
) {
    if std::env::var_os("OPENWARS_TRACE_INDIRECT_VALUE").is_some() {
        eprintln!(
            "TRACE_INDIRECT_VALUE {}",
            serde_json::json!({
                "shooter": [shooter.position.x, shooter.position.y],
                "target": [foe.position.x, foe.position.y],
                "target_hp": foe.hp,
                "expected": expected,
                "minimum": minimum,
                "dealt": dealt,
                "direct_net_before": before,
                "direct_net_after": after,
                "value": value,
            })
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::v4::capture_completion::{occupancy, units};
    use crate::collections::HashSet;
    use crate::components::{
        ActionCompleted, Faction, Fuel, GridPosition, HasMoved, UnitId, UnitStats,
    };
    use crate::resources::master_data::UnitName;
    use crate::resources::{GridTopology, Terrain, UnitType};

    /// 平地だけの 12x12 の盤面（部隊なし）。
    fn fixture() -> World {
        let master = MasterDataRegistry::load().unwrap();
        let (mut world, _) =
            crate::setup::initialize_world_from_master_data(&master, "map_1").unwrap();
        let entities: Vec<Entity> = world.query::<Entity>().iter(&world).collect();
        for entity in entities {
            world.despawn(entity);
        }
        world.insert_resource(Map {
            width: 12,
            height: 12,
            tiles: vec![Terrain::Plains; 144],
            topology: GridTopology::Square,
        });
        world
    }

    fn unit(world: &mut World, player: u32, kind: UnitType, (x, y): Cell, hp: u32) -> Entity {
        let stats = world
            .resource::<MasterDataRegistry>()
            .create_unit_stats(&UnitName(kind.as_str().to_owned()))
            .unwrap();
        let id = UnitId(uuid::Uuid::from_u128(world.entities().len() as u128 + 1000));
        world
            .spawn((
                id,
                Faction(PlayerId(player)),
                GridPosition { x, y },
                Fuel {
                    current: stats.max_fuel,
                    max: stats.max_fuel,
                },
                Ammo {
                    ammo1: stats.max_ammo1,
                    max_ammo1: stats.max_ammo1,
                    ammo2: stats.max_ammo2,
                    max_ammo2: stats.max_ammo2,
                },
                stats,
                Health {
                    current: hp,
                    max: 100,
                },
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id()
    }

    fn shoot(world: &World, kills_first: bool) -> Option<(Entity, u64)> {
        shoot_with(world, kills_first, false)
    }

    fn shoot_with(world: &World, kills_first: bool, kills_expected: bool) -> Option<(Entity, u64)> {
        let all = units(world, &HashSet::default());
        let occupied = occupancy(all.iter());
        let reach = |u: &UnitView| {
            super::super::reachable(
                world.resource::<Map>(),
                world.resource::<MasterDataRegistry>(),
                &occupied,
                u,
            )
        };
        let directs = all
            .iter()
            .filter(|u| u.owner == PlayerId(1) && u.stats.min_range <= 1 && u.stats.max_range >= 1)
            .map(|u| (u, reach(u)))
            .collect::<Vec<_>>();
        best_shot(
            world,
            PlayerId(1),
            &all,
            &directs,
            &occupied,
            kills_first,
            kills_expected,
        )
        .map(|(_, _, target, value)| (target, value))
    }

    /// 敵の脅威: 1 手番で隣に入れる自軍の部隊への損害の価値。届かなければ 0、HP が減れば小さくなる。
    #[test]
    fn threat_counts_reachable_allies_and_shrinks_with_hp() {
        let mut world = fixture();
        let ally = unit(&mut world, 1, UnitType::Infantry, (2, 2), 100);
        let near = unit(&mut world, 2, UnitType::Recon, (5, 2), 100);
        let far = unit(&mut world, 2, UnitType::Infantry, (11, 11), 100);
        let all = units(&world, &HashSet::default());
        let find = |e: Entity| all.iter().find(|u| u.entity == e).unwrap();
        let occupied = occupancy(all.iter());
        let valuer = Valuer::new(&world, &[], &occupied).unwrap();
        let own = vec![find(ally)];
        let reach = |e: Entity| {
            super::super::reachable(
                world.resource::<Map>(),
                world.resource::<MasterDataRegistry>(),
                &occupied,
                find(e),
            )
        };
        let full = valuer.threat(find(near), 100, &reach(near), &own);
        let weak = valuer.threat(find(near), 20, &reach(near), &own);
        assert!(full > 0, "装甲車は歩兵の隣に入れる");
        assert!(weak < full, "HP が減ると損害も減る");
        assert_eq!(valuer.threat(find(near), 0, &reach(near), &own), 0);
        assert_eq!(
            valuer.threat(find(far), 100, &reach(far), &own),
            0,
            "届かない"
        );
    }

    /// 撃破を先に比べると、高価な敵を倒さずに削るより、この1発で倒せる敵を撃つ。
    /// 価値だけで比べると、高価な敵への削りを選ぶ。
    #[test]
    fn kills_first_prefers_a_kill_over_a_larger_chip() {
        let mut world = fixture();
        let rocket = unit(&mut world, 1, UnitType::Rockets, (0, 0), 100);
        let range = world.get::<UnitStats>(rocket).unwrap().min_range as usize;
        let tank = unit(&mut world, 2, UnitType::HeavySpGun, (range, 0), 100);
        let infantry = unit(&mut world, 2, UnitType::Infantry, (0, range), 100);
        // 乱数が最小でも1発で倒せる HP にする
        let all = units(&world, &HashSet::default());
        let find = |e: Entity| all.iter().find(|u| u.entity == e).unwrap();
        let minimum = indirect_base(&world, find(rocket), find(infantry));
        assert!(minimum > 0);
        world.get_mut::<Health>(infantry).unwrap().current = minimum;

        assert_eq!(shoot(&world, true).map(|(t, _)| t), Some(infantry));
        assert_eq!(shoot(&world, false).map(|(t, _)| t), Some(tank));
    }

    /// 直接攻撃で倒しきれる敵にも、先に削ると仕上げ役が受ける反撃が減る分の価値がある。
    #[test]
    fn softening_a_directly_killable_foe_is_worth_the_counter_it_saves() {
        let mut world = fixture();
        let rocket = unit(&mut world, 1, UnitType::Rockets, (0, 0), 100);
        let range = world.get::<UnitStats>(rocket).unwrap().min_range as usize;
        let foe = unit(&mut world, 2, UnitType::Infantry, (range, 0), 100);
        let finisher = unit(&mut world, 1, UnitType::Infantry, (range + 1, 0), 100);
        // 直接攻撃の歩兵1体で乱数が最小でも倒しきれる HP にする
        let all = units(&world, &HashSet::default());
        let find = |e: Entity| all.iter().find(|u| u.entity == e).unwrap();
        let occupied = occupancy(all.iter());
        let valuer = Valuer::new(&world, &[], &occupied).unwrap();
        let hp = valuer.base(find(finisher), find(foe));
        world.get_mut::<Health>(foe).unwrap().current = hp;

        let all = units(&world, &HashSet::default());
        let find = |e: Entity| all.iter().find(|u| u.entity == e).unwrap();
        let occupied = occupancy(all.iter());
        let valuer = Valuer::new(&world, &[], &occupied).unwrap();
        let tile = (range + 1, 0);
        let minimum = indirect_base(&world, find(rocket), find(foe)).min(hp);
        let saved = valuer.counter_value(find(foe), hp, find(finisher), tile)
            - valuer.counter_value(find(foe), hp - minimum, find(finisher), tile);
        assert!(saved > 0, "先に削ると反撃が減る");
        let (target, value) = shoot(&world, true).expect("撃つ価値がある");
        assert_eq!(target, foe);
        assert!(value > 0);
    }

    /// 撃った後の仕上げが期待値なら届く高価な敵（乱数が最小だと1足りない）と、1発で確定撃破できる
    /// 安い敵。確定だけで判定すると安い敵を撃ち、期待値も認めると高価な敵を撃つ。
    /// どちらも、撃たなければ直接攻撃だけでは確定で倒せない。
    #[test]
    fn expected_follow_up_kill_counts_as_a_kill() {
        let mut world = fixture();
        let shooter = unit(&mut world, 1, UnitType::Rockets, (0, 0), 100);
        let range = world.get::<UnitStats>(shooter).unwrap().min_range as usize;
        let costly = unit(&mut world, 2, UnitType::Rockets, (range, 0), 100);
        let finisher = unit(&mut world, 1, UnitType::Infantry, (range + 1, 0), 100);
        let cheap = unit(&mut world, 2, UnitType::Infantry, (0, range), 100);
        let all = units(&world, &HashSet::default());
        let find = |e: Entity| all.iter().find(|u| u.entity == e).unwrap();
        let occupied = occupancy(all.iter());
        let valuer = Valuer::new(&world, &[], &occupied).unwrap();
        let shot = indirect_base(&world, find(shooter), find(costly));
        let finish = valuer.base(find(finisher), find(costly));
        assert!(shot > 0 && finish > 0 && finish < 100);
        // 最小の合計より1多い HP（期待値の合計 = 最小 + 10 なら届く）
        let hp = (shot + finish + 1).min(100);
        assert!(hp > shot + finish && hp <= shot + finish + 2 * MEAN_BONUS);
        world.get_mut::<Health>(costly).unwrap().current = hp;
        let cheap_shot = indirect_base(&world, find(shooter), find(cheap));
        world.get_mut::<Health>(cheap).unwrap().current = cheap_shot;

        assert_eq!(shoot_with(&world, true, false).map(|(t, _)| t), Some(cheap));
        assert_eq!(shoot_with(&world, true, true).map(|(t, _)| t), Some(costly));
    }
    /// 同点の決着（`OPENWARS_V4_MEANINGFUL_TIES`）のための盤面: ロケット2台と敵3体。`swap` なら部隊を
    /// 作る順を入れ替える（部隊の番号が逆になる）。
    fn tie_board(swap: bool) -> (World, [Entity; 5]) {
        let mut world = fixture();
        let spawn = |world: &mut World, which: usize| match which {
            0 => unit(world, 1, UnitType::Rockets, (0, 0), 100),
            1 => unit(world, 1, UnitType::Rockets, (6, 6), 100),
            2 => unit(world, 2, UnitType::Infantry, (3, 0), 100),
            3 => unit(world, 2, UnitType::Infantry, (3, 6), 100),
            _ => unit(world, 2, UnitType::Infantry, (9, 6), 100),
        };
        let order = if swap {
            [4, 3, 2, 1, 0]
        } else {
            [0, 1, 2, 3, 4]
        };
        let mut made = [Entity::PLACEHOLDER; 5];
        for which in order {
            made[which] = spawn(&mut world, which);
        }
        (world, made)
    }

    /// 同点なら、ほかに撃つ先のない撃ち手を使う（機会費用）。部隊の番号にはよらない。
    #[test]
    fn ties_use_the_shooter_without_other_targets() {
        for swap in [false, true] {
            let (world, [s1, s2, a, b, _]) = tie_board(swap);
            let all = units(&world, &HashSet::default());
            let view = |e: Entity| all.iter().find(|u| u.entity == e).unwrap();
            // s1 は a と b（b は少し低い順位）を撃てる。s2 は a だけ
            let candidates = vec![
                ((true, 10), view(s1), view(a)),
                ((true, 10), view(s2), view(a)),
                ((true, 9), view(s1), view(b)),
            ];
            let (_, shooter, foe) = break_ties(&candidates).unwrap();
            assert_eq!((shooter.entity, foe.entity), (s2, a), "swap={swap}");
        }
    }

    /// 撃ち手の機会費用が同じなら、ほかの撃ち手が撃てない敵を先に撃つ（取り合いの少ない標的）。
    #[test]
    fn ties_shoot_the_target_no_one_else_can_reach() {
        for swap in [false, true] {
            let (world, [s1, s2, a, b, c]) = tie_board(swap);
            let all = units(&world, &HashSet::default());
            let view = |e: Entity| all.iter().find(|u| u.entity == e).unwrap();
            // s1 は a と b、s2 は a と c を同じ順位で撃てる。a は2台で取り合い、b と c は1台だけ
            let candidates = vec![
                ((true, 10), view(s1), view(a)),
                ((true, 10), view(s1), view(b)),
                ((true, 10), view(s2), view(a)),
                ((true, 10), view(s2), view(c)),
            ];
            let (_, _, foe) = break_ties(&candidates).unwrap();
            assert_ne!(foe.entity, a, "swap={swap}");
        }
    }

    /// 機会費用も取り合いも同じなら、位置の順（部隊の番号にはよらない）。
    #[test]
    fn remaining_ties_follow_position_not_entity_order() {
        let mut chosen = Vec::new();
        for swap in [false, true] {
            let (world, [s1, s2, a, ..]) = tie_board(swap);
            let all = units(&world, &HashSet::default());
            let view = |e: Entity| all.iter().find(|u| u.entity == e).unwrap();
            let candidates = vec![
                ((true, 10), view(s1), view(a)),
                ((true, 10), view(s2), view(a)),
            ];
            let (_, shooter, _) = break_ties(&candidates).unwrap();
            chosen.push(*world.get::<GridPosition>(shooter.entity).unwrap());
        }
        assert_eq!(chosen[0], chosen[1]);
        assert_eq!(chosen[0], GridPosition { x: 0, y: 0 });
    }

    /// 生産施設上の間接部隊は、空き枠不足かつ撃破不成立かつ低価値なら安全な非生産マスへ退去し、
    /// 空き枠十分・撃破成立・安全な退去先なしなら射撃を維持する。
    #[test]
    fn production_relief_vacates_only_when_slot_short_non_lethal_and_safe() {
        use crate::components::Property;
        let mut world = fixture();
        world.spawn((
            GridPosition { x: 0, y: 0 },
            Property::new(Terrain::Capital, Some(PlayerId(1)), 400),
        ));
        world.spawn((
            GridPosition { x: 1, y: 0 },
            Property::new(Terrain::Factory, Some(PlayerId(1)), 200),
        ));
        let gun = unit(&mut world, 1, UnitType::Rockets, (1, 0), 100);
        let foe = unit(&mut world, 2, UnitType::Infantry, (4, 0), 100);
        world
            .resource_mut::<Players>()
            .0
            .iter_mut()
            .find(|p| p.id == PlayerId(1))
            .unwrap()
            .funds = 2_000;
        let all = units(&world, &HashSet::default());
        let occupied = occupancy(all.iter());

        // 空き枠不足・非撃破・低価値 -> 非生産マスへ退去
        let choice = ShotChoice {
            shooter: gun,
            position: GridPosition { x: 1, y: 0 },
            target: foe,
            enables_kill: false,
            value: 500,
            partner: None,
        };
        let dest = vacate_for_production_if_needed(&world, PlayerId(1), &choice, &all, &occupied);
        assert!(dest.is_some());
        assert_ne!(dest.unwrap(), GridPosition { x: 1, y: 0 });
        assert_ne!(dest.unwrap(), GridPosition { x: 0, y: 0 });

        // 撃破が成立するなら退去しない
        let lethal_choice = ShotChoice {
            enables_kill: true,
            ..choice
        };
        assert!(
            vacate_for_production_if_needed(&world, PlayerId(1), &lethal_choice, &all, &occupied)
                .is_none()
        );

        // 別にもう1つ空き工場があれば退去しない（資金2000 ÷ 最安1000 = 需要2、空き1+1=2? いや首都(0,0)でも歩兵を買えるので (0,0) も空き生産施設に含まれる。
        // ここでは首都が (0,0) で空きだが、Capital は最安コスト1000の歩兵を買えるので空き1、需要2で上は不足していた。
        // もう1つ工場 (0,1) を追加すると空き2 >= 需要2 となり退去不要になる）
        world.spawn((
            GridPosition { x: 0, y: 1 },
            Property::new(Terrain::Factory, Some(PlayerId(1)), 200),
        ));
        assert!(
            vacate_for_production_if_needed(&world, PlayerId(1), &choice, &all, &occupied)
                .is_none()
        );
    }

    /// 2砲確定撃破は両砲の他標的の機会費用合計を上回るときだけ昇格し、
    /// 陣地線上の敵への単発撃破を持つ砲は引き抜かない。
    #[test]
    fn pair_kill_checks_combined_opportunity_cost_and_solo_kills() {
        let mut world = fixture();
        let first = unit(&mut world, 1, UnitType::HeavySpGun, (0, 0), 100);
        let second = unit(&mut world, 1, UnitType::HeavySpGun, (1, 0), 100);
        let costly = unit(&mut world, 2, UnitType::Recon, (3, 2), 100);
        let other = unit(&mut world, 2, UnitType::Infantry, (0, 3), 100);
        let all = units(&world, &HashSet::default());
        let view = |entity| all.iter().find(|u| u.entity == entity).unwrap();
        let occupied = occupancy(all.iter());
        let valuer = Valuer::new(&world, &[], &occupied).unwrap();
        let mut minimums = HashMap::default();
        minimums.insert((first, costly), 81);
        minimums.insert((second, costly), 81);
        let empty_line = HashSet::default();

        // 両砲にそれぞれ 2500 の代替削りがあると、合計 5000 >= Recon価値 4000 なので昇格しない
        let mut shots = vec![
            ((false, 3_600), view(first), view(costly)),
            ((false, 3_600), view(second), view(costly)),
            ((false, 2_500), view(first), view(other)),
            ((false, 2_500), view(second), view(other)),
        ];
        let partners = promote_pair_kills(
            &mut shots,
            &minimums,
            &HashMap::default(),
            &valuer,
            &empty_line,
        );
        assert!(partners.is_empty());

        // 単発撃破（enables_kill = true, 価値 1500）が両砲にあると、2倍の機会費用 (3000 + 3000) >= 4000 で昇格しない
        let mut shots = vec![
            ((false, 3_600), view(first), view(costly)),
            ((false, 3_600), view(second), view(costly)),
            ((true, 1_500), view(first), view(other)),
            ((true, 1_500), view(second), view(other)),
        ];
        let partners = promote_pair_kills(
            &mut shots,
            &minimums,
            &HashMap::default(),
            &valuer,
            &empty_line,
        );
        assert!(partners.is_empty());

        // 代替が陣地線外かつ各 600（2倍で合計 2400 < 4000）なら、単発撃破より高価な2砲撃破が選ばれる
        let mut shots = vec![
            ((false, 3_600), view(first), view(costly)),
            ((false, 3_600), view(second), view(costly)),
            ((true, 600), view(first), view(other)),
            ((true, 600), view(second), view(other)),
        ];
        let partners = promote_pair_kills(
            &mut shots,
            &minimums,
            &HashMap::default(),
            &valuer,
            &empty_line,
        );
        assert_eq!(partners.get(&(first, costly)).map(|p| p.0), Some(second));

        // other が陣地線上にあり単発撃破できるなら、引き抜かない
        let line = HashSet::from_iter([GridPosition { x: 0, y: 3 }]);
        let mut shots = vec![
            ((false, 3_600), view(first), view(costly)),
            ((false, 3_600), view(second), view(costly)),
            ((true, 600), view(first), view(other)),
            ((true, 600), view(second), view(other)),
        ];
        let partners =
            promote_pair_kills(&mut shots, &minimums, &HashMap::default(), &valuer, &line);
        assert!(partners.is_empty());
    }
}
