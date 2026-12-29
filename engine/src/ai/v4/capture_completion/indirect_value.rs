//! 間接部隊の1発を、その射撃が生む価値で選ぶ。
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
use crate::ai::command::AiCommand;
use crate::ai::comparison::{Better, Choice, Key, Part, Rivals, Subject};
use crate::ai::decision_record::{note_comparison, recording};
use crate::collections::{HashMap, HashSet};
use crate::components::EntityId;
use crate::components::{Ammo, GridPosition, Health, PlayerId, Property};
use crate::resources::{
    DamageChart, Map, Players, Terrain, UNIT_TYPE_MAP,
    master_data::{MasterDataRegistry, UnitName},
};
use crate::systems::combat::get_expected_damage;
use bevy_ecs::prelude::*;
use std::collections::BTreeSet;

type Cell = (usize, usize);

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

    /// 敵 `foe` の HP を `hp` 減らす（倒すなら残り HP 全部）価値。
    pub(super) fn foe_value(&self, foe: &UnitView, hp: u32) -> u64 {
        self.value(foe, hp)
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
        let kill = self.foe_value(foe, hp);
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

/// 撃ち手と標的の比べ方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShotRanking {
    /// 撃破が成立する射撃を、価値より先に比べる（小規模マップの陣地線）。
    KillsFirst,
    /// 1発の価値だけで比べる。後の直接攻撃で倒しやすくなる分は価値に含まれている。
    ValueOnly,
}

/// 選択された間接射撃の詳細。
pub(super) struct ShotChoice {
    pub(super) shooter: Entity,
    pub(super) position: GridPosition,
    pub(super) target: Entity,
    pub(super) enables_kill: bool,
    pub(super) value: u64,
}

/// 間接部隊の撃ち手と標的のうち、価値が最大の組（価値 0 の射撃は撃たない）。
#[cfg(test)]
pub(super) fn best_shot(
    world: &World,
    player: PlayerId,
    all: &[UnitView],
    directs: &[(&UnitView, BTreeSet<Cell>)],
    occupied: &HashMap<Cell, crate::systems::movement::OccupantInfo>,
) -> Option<(Entity, crate::components::GridPosition, Entity, u64)> {
    best_shot_detail(
        world,
        player,
        all,
        directs,
        occupied,
        ShotRanking::KillsFirst,
    )
    .map(|c| (c.shooter, c.position, c.target, c.value))
}

/// 間接部隊の最良射撃と、撃破成立フラグ・価値を返す。
pub(super) fn best_shot_detail(
    world: &World,
    player: PlayerId,
    all: &[UnitView],
    directs: &[(&UnitView, BTreeSet<Cell>)],
    occupied: &HashMap<Cell, crate::systems::movement::OccupantInfo>,
    ranking: ShotRanking,
) -> Option<ShotChoice> {
    let valuer = Valuer::new(world, directs, occupied)?;
    let chart = valuer.chart;
    let mut candidates: Vec<Shot> = Vec::new();
    // `candidates` と同じ並びの、価値の内訳（記録中だけ）
    let mut worths: Vec<Worth> = Vec::new();
    // 敵ごとの「撃たない場合」の正味の価値は撃ち手によらないので1回だけ求める
    let mut without = HashMap::<Entity, u64>::default();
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
            let dealt = valuer.foe_value(foe, exchange.expected_damage.min(foe.hp));
            let before = *without
                .entry(foe.entity)
                .or_insert_with(|| valuer.net_direct_kill(foe, foe.hp));
            let after = valuer.net_direct_kill(foe, foe.hp.saturating_sub(minimum));
            let value = (dealt + after).saturating_sub(before);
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
            // 削っただけの敵は修理して戻るが、撃破した敵は行動そのものがなくなるので、価値より先に比べる。
            // 撃った後に倒しきれるかは、期待値（+5）でも認める（「撃たなければ倒せない」は確定（乱数が最小）で判定する）。
            // 最小で判定すると、乱数次第でほぼ仕上がる射撃（例: 重自走砲の最小81でロケットが HP19 残り、
            // 歩兵の基礎15では最小で届かないが、期待値では 86 と 20 で仕上がる）を「成立しない」とみなし、
            // 価値の小さい確定の撃破を選んでしまう。
            let enables_kill = before == 0
                && (minimum >= foe.hp || after > 0 || {
                    let shot = exchange.expected_damage;
                    shot >= foe.hp
                        || valuer.net_direct_kill_with(foe, foe.hp.saturating_sub(shot), MEAN_BONUS)
                            > 0
                });
            let rank = (ranking == ShotRanking::KillsFirst && enables_kill, value);
            if value > 0 {
                candidates.push((rank, shooter, foe));
                if recording() {
                    worths.push(Worth {
                        dealt,
                        before,
                        after,
                    });
                }
            }
        }
    }
    let chosen = break_ties(&candidates)?;
    note_shots(&candidates, &worths, chosen, ranking);
    let ((enables_kill, value), shooter, foe) = chosen;
    Some(ShotChoice {
        shooter: shooter.entity,
        position: shooter.position,
        target: foe.entity,
        enables_kill,
        value,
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
    let shooter = all.iter().find(|unit| unit.entity == choice.shooter)?;
    if super::holds_front_battery(world, player, shooter.position, &shooter.stats) {
        return None;
    }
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

    // この施設で買える最安ユニットの資金があり、同種空き施設数が需要未満か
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

    // 生産口を 1 つ空けることで今手番に使える 1 枠あたりの資金価値（機会費用）。
    let slot_value = u64::from((funds / (matching_free as u32 + 1)).max(cost));
    // 他の空き枠があるときは撃破成立を優先する。全生産口が詰まっている（matching_free == 0）
    // ときは、撃破価値が生産機会費用を下回るなら退去して生産不能の詰みを防ぐ。
    if choice.enables_kill && matching_free > 0 {
        return None;
    }
    if choice.value >= slot_value {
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

/// 1 発の価値の内訳。
#[derive(Clone, Copy)]
struct Worth {
    /// 削る敵の価値
    dealt: u64,
    /// 撃たない場合に、直接攻撃で倒す正味の価値
    before: u64,
    /// 撃った後に、直接攻撃で倒す正味の価値
    after: u64,
}

/// 射撃 1 つの、同点の決着に使う値。
fn tie_break(candidates: &[Shot], (_, shooter, foe): Shot) -> (Option<(bool, u64)>, usize) {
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
    (opportunity, others)
}

/// 選んだ射撃と、比べたほかの射撃を記録する。
fn note_shots(candidates: &[Shot], worths: &[Worth], chosen: Shot, ranking: ShotRanking) {
    let subject = |shooter: &UnitView, foe: &UnitView| AiCommand::Attack {
        target_pos: shooter.position,
        target_entity: foe.entity,
    };
    // 期待値での見込みなので、確実に倒せるとは言わない
    let kills = |name, kills: bool| {
        Key::higher(name, i32::from(kills)).with_text(if kills {
            "なる見込み"
        } else {
            "ならないか、撃たなくても倒せる"
        })
    };
    let compares_kills = ranking == ShotRanking::KillsFirst;
    let mut rivals = Rivals::begin();
    for (&shot, worth) in candidates.iter().zip(worths) {
        rivals.offer(|| {
            let ((enables_kill, value), shooter, foe) = shot;
            let (opportunity, others) = tie_break(candidates, shot);
            let (other_kill, other_value) = opportunity.unwrap_or_default();
            let mut keys = Vec::new();
            if compares_kills {
                keys.push(kills("撃てば新しく倒せるようになるか", enables_kill));
            }
            keys.push(Key::higher("1 発の価値", value as f64));
            if compares_kills {
                // ほかでも役に立つ撃ち手を残すので、小さい方がよい
                keys.push(Key {
                    better: Better::Lower,
                    ..kills("ほかの敵を撃てば新しく倒せるようになるか", other_kill)
                });
            }
            keys.push(Key::lower("ほかの敵を撃った場合の価値", other_value as f64));
            keys.push(Key::lower("この敵を撃てるほかの部隊の数", others as f64));
            let part = |name, value| Part { name, value };
            Choice {
                parts: vec![
                    part("削る価値", worth.dealt as i32),
                    part("後の直接攻撃の得（撃った場合）", worth.after as i32),
                    part("後の直接攻撃の得（撃たない場合）", -(worth.before as i32)),
                ],
                ..Choice::new(Subject::Unit(shooter.entity, subject(shooter, foe)), keys)
            }
        });
    }
    let (_, shooter, foe) = chosen;
    if let Some(comparison) = rivals.unit_move(
        shooter.entity,
        &subject(shooter, foe),
        None,
        "位置の順に選びます",
    ) {
        note_comparison(shooter.entity, || comparison);
    }
}

/// 順位が最大の射撃のうち、同点を意味のある基準で選ぶ。
/// 1. 撃ち手の機会費用が小さい: その撃ち手がほかの敵を撃った場合の最良の順位が低い（ほかに撃つ先の
///    ない撃ち手を先に使い、ほかでも役に立つ撃ち手を残す）。
/// 2. 標的の取り合いが少ない: その敵を撃てるほかの撃ち手が少ない（今撃たないと撃てなくなる敵を先に）。
/// 3. それでも同点なら位置（撃ち手、標的の順。Entity の番号にはよらない）。
fn break_ties<'a>(candidates: &[Shot<'a>]) -> Option<Shot<'a>> {
    let top = candidates.iter().map(|(rank, ..)| *rank).max()?;
    candidates
        .iter()
        .filter(|(rank, ..)| *rank == top)
        .min_by_key(|&&shot| {
            let (_, shooter, foe) = shot;
            let (opportunity, others) = tie_break(candidates, shot);
            (opportunity, others, shooter.tie_rank(), foe.tie_rank())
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
                "shooter_type": shooter.stats.unit_type.as_str(),
                "target": [foe.position.x, foe.position.y],
                "target_entity": foe.entity.id_bits(),
                "target_type": foe.stats.unit_type.as_str(),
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
    use crate::ai::comparison::{Comparison, Relation, Verdict};
    use crate::ai::decision_record::{DecisionLayer, capture, note_layer};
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
        let entities: Vec<Entity> = world
            .query_filtered::<Entity, With<crate::components::GridPosition>>()
            .iter(&world)
            .collect();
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
        let id = UnitId(uuid::Uuid::from_u128(
            world.entities().count_spawned() as u128 + 1000,
        ));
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

    fn shoot(world: &World) -> Option<(Entity, u64)> {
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
        best_shot(world, PlayerId(1), &all, &directs, &occupied)
            .map(|(_, _, target, value)| (target, value))
    }

    /// 撃破を先に比べるので、高価な敵を倒さずに削るより、この1発で倒せる敵を撃つ。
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

        assert_ne!(infantry, tank);
        assert_eq!(shoot(&world).map(|(t, _)| t), Some(infantry));
    }

    /// 価値だけで比べる版では、1発で倒せる安い敵より、高価な敵を大きく削る方を撃つ。
    #[test]
    fn value_only_prefers_a_larger_chip_over_a_cheap_kill() {
        let mut world = fixture();
        let rocket = unit(&mut world, 1, UnitType::Rockets, (0, 0), 100);
        let range = world.get::<UnitStats>(rocket).unwrap().min_range as usize;
        let gun = unit(&mut world, 2, UnitType::HeavySpGun, (range, 0), 100);
        let infantry = unit(&mut world, 2, UnitType::Infantry, (0, range), 100);
        let all = units(&world, &HashSet::default());
        let find = |e: Entity| all.iter().find(|u| u.entity == e).unwrap();
        let minimum = indirect_base(&world, find(rocket), find(infantry));
        world.get_mut::<Health>(infantry).unwrap().current = minimum;

        let all = units(&world, &HashSet::default());
        let occupied = occupancy(all.iter());
        let target = |ranking| {
            best_shot_detail(&world, PlayerId(1), &all, &[], &occupied, ranking)
                .map(|choice| choice.target)
        };
        assert_eq!(target(ShotRanking::KillsFirst), Some(infantry));
        assert_eq!(target(ShotRanking::ValueOnly), Some(gun));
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
        let (target, value) = shoot(&world).expect("撃つ価値がある");
        assert_eq!(target, foe);
        assert!(value > 0);
        // 撃たなくても倒せる敵なので、「倒せない」と読める言葉では示さない
        let (_, comparison) = recorded(&world);
        let kill = comparison.first.keys[0];
        assert_eq!(kill.value, 0.0);
        assert_eq!(kill.text, Some("ならないか、撃たなくても倒せる"));
    }

    /// 撃った後の仕上げが期待値なら届く高価な敵（乱数が最小だと1足りない）と、1発で確定撃破できる
    /// 安い敵。期待値も認めるので高価な敵を撃つ。どちらも、撃たなければ直接攻撃だけでは確定で倒せない。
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

        assert_ne!(cheap, costly);
        assert_eq!(shoot(&world).map(|(t, _)| t), Some(costly));
    }
    /// 同点の決着のための盤面: ロケット2台と敵3体。`swap` なら部隊を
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

    /// `decide_indirect_shot` の手と、その比較の記録。
    fn recorded(world: &World) -> ((Entity, AiCommand), Comparison) {
        let (action, record) = capture(|| {
            let action = super::super::decide_indirect_shot(
                world,
                PlayerId(1),
                &HashSet::default(),
                &HashMap::default(),
                ShotRanking::KillsFirst,
            )
            .unwrap();
            note_layer(action.0, DecisionLayer::Softening);
            action
        });
        (action, record.comparison.expect("比較の記録がない"))
    }

    /// 1 発の価値の内訳と、同じ撃ち手の別の標的が残る。
    #[test]
    fn the_recorded_shot_keeps_its_worth_and_the_other_target() {
        let mut world = fixture();
        let gun = unit(&mut world, 1, UnitType::Rockets, (0, 0), 100);
        let range = world.get::<UnitStats>(gun).unwrap().min_range as usize;
        unit(&mut world, 2, UnitType::HeavySpGun, (range, 0), 100);
        unit(&mut world, 2, UnitType::Infantry, (0, range), 100);
        // 撃った後に、隣の味方が仕上げられる
        unit(&mut world, 1, UnitType::Infantry, (1, range), 100);
        let (action, comparison) = recorded(&world);
        assert_eq!(
            comparison.first.subject,
            Subject::Unit(action.0, action.1.clone())
        );
        let worth = |choice: &Choice| choice.parts.iter().map(|p| p.value).sum::<i32>();
        let value = |choice: &Choice| {
            let key = choice.keys.iter().find(|key| key.name == "1 発の価値");
            key.unwrap().value
        };
        assert!(worth(&comparison.first) > 0);
        assert_eq!(
            f64::from(worth(&comparison.first)),
            value(&comparison.first)
        );
        let [(Relation::SameUnit, other)] = comparison.others.as_slice() else {
            panic!("別の標的が残っていない: {comparison:?}");
        };
        assert_eq!(f64::from(worth(other)), value(other));
        assert_ne!(other.subject, comparison.first.subject);
    }

    #[test]
    fn leaving_the_factory_is_reported_as_a_rule() {
        use crate::components::Property;
        let mut world = fixture();
        for (x, terrain) in [(0, Terrain::Capital), (1, Terrain::Factory)] {
            world.spawn((
                GridPosition { x, y: 0 },
                Property::new(terrain, Some(PlayerId(1)), 200),
            ));
        }
        unit(&mut world, 1, UnitType::Rockets, (1, 0), 100);
        unit(&mut world, 2, UnitType::Infantry, (4, 0), 100);
        world
            .resource_mut::<Players>()
            .0
            .iter_mut()
            .find(|p| p.id == PlayerId(1))
            .unwrap()
            .funds = 2_000;
        let (action, comparison) = recorded(&world);
        assert!(matches!(action.1, AiCommand::Wait { .. }));
        assert!(matches!(comparison.verdict(), Verdict::Rule(_)));
        // 撃つ場合の比較は残る
        assert!(matches!(
            comparison.first.subject,
            Subject::Unit(_, AiCommand::Attack { .. })
        ));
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

    #[test]
    fn production_relief_keeps_front_heavy_sp_gun_even_for_a_low_value_shot() {
        let mut world = fixture();
        for (x, terrain) in [(0, Terrain::Capital), (1, Terrain::Factory)] {
            world.spawn((
                GridPosition { x, y: 0 },
                Property::new(terrain, Some(PlayerId(1)), 200),
            ));
        }
        world
            .resource_mut::<Players>()
            .0
            .iter_mut()
            .find(|p| p.id == PlayerId(1))
            .unwrap()
            .funds = 2_000;
        let gun = unit(&mut world, 1, UnitType::HeavySpGun, (1, 0), 100);
        let foe = unit(&mut world, 2, UnitType::Infantry, (4, 0), 100);
        let all = units(&world, &HashSet::default());
        let choice = ShotChoice {
            shooter: gun,
            position: GridPosition { x: 1, y: 0 },
            target: foe,
            enables_kill: false,
            value: 500,
        };
        assert!(
            vacate_for_production_if_needed(
                &world,
                PlayerId(1),
                &choice,
                &all,
                &occupancy(all.iter())
            )
            .is_none()
        );
    }

    /// 移動力のある重自走砲も、動かずに撃てる敵がいれば間接射撃の撃ち手になる（通常経路の
    /// 間接射撃の先撃ち）。隣の味方の歩兵が後から叩く敵を、先に削る。
    #[test]
    fn indirect_shot_uses_a_mobile_heavy_gun_that_has_not_moved() {
        let mut world = fixture();
        let gun = unit(&mut world, 1, UnitType::HeavySpGun, (0, 0), 100);
        let range = world.get::<UnitStats>(gun).unwrap().min_range as usize;
        let foe = unit(&mut world, 2, UnitType::Infantry, (range, 0), 100);
        unit(&mut world, 1, UnitType::Infantry, (range + 1, 0), 100);

        let action = super::super::decide_indirect_shot(
            &world,
            PlayerId(1),
            &HashSet::default(),
            &HashMap::default(),
            ShotRanking::KillsFirst,
        );
        assert!(
            matches!(action, Some((shooter, AiCommand::Attack { target_entity, target_pos }))
                if shooter == gun && target_entity == foe && target_pos == GridPosition { x: 0, y: 0 }),
            "{action:?}"
        );
    }

    /// 動いた後の間接部隊と、`skip` に入れた間接部隊（運搬が運び直す砲台など）は撃たない。
    #[test]
    fn indirect_shot_skips_moved_and_held_shooters() {
        let mut world = fixture();
        let gun = unit(&mut world, 1, UnitType::HeavySpGun, (0, 0), 100);
        let range = world.get::<UnitStats>(gun).unwrap().min_range as usize;
        unit(&mut world, 2, UnitType::Infantry, (range, 0), 100);

        let held = HashSet::from_iter([gun]);
        assert!(
            super::super::decide_indirect_shot(
                &world,
                PlayerId(1),
                &held,
                &HashMap::default(),
                ShotRanking::KillsFirst
            )
            .is_none()
        );
        world.get_mut::<HasMoved>(gun).unwrap().0 = true;
        assert!(
            super::super::decide_indirect_shot(
                &world,
                PlayerId(1),
                &HashSet::default(),
                &HashMap::default(),
                ShotRanking::KillsFirst
            )
            .is_none()
        );
    }

    #[test]
    fn production_relief_scales_slot_value_with_funds_and_breaks_gridlock() {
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
            .funds = 12_000;
        let all = units(&world, &HashSet::default());
        let occupied = occupancy(all.iter());

        // 空き枠 1・資金 12,000G -> 機会費用は 6,000G。value 1,800G（>= 1,000G かつ < 6,000G）なら退去する
        let non_lethal = ShotChoice {
            shooter: gun,
            position: GridPosition { x: 1, y: 0 },
            target: foe,
            enables_kill: false,
            value: 1_800,
        };
        assert!(
            vacate_for_production_if_needed(&world, PlayerId(1), &non_lethal, &all, &occupied)
                .is_some()
        );

        // 首都 (0,0) も味方歩兵で埋まり全詰まり（matching_free == 0）-> 機会費用 12,000G
        unit(&mut world, 1, UnitType::Infantry, (0, 0), 100);
        let all_full = units(&world, &HashSet::default());
        let occupied_full = occupancy(all_full.iter());

        let low_kill = ShotChoice {
            enables_kill: true,
            value: 1_800,
            ..non_lethal
        };
        assert!(
            vacate_for_production_if_needed(
                &world,
                PlayerId(1),
                &low_kill,
                &all_full,
                &occupied_full
            )
            .is_some()
        );

        let high_kill = ShotChoice {
            enables_kill: true,
            value: 15_000,
            ..non_lethal
        };
        assert!(
            vacate_for_production_if_needed(
                &world,
                PlayerId(1),
                &high_kill,
                &all_full,
                &occupied_full
            )
            .is_none()
        );
    }
}
