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
use crate::collections::HashMap;
use crate::components::{Ammo, Health, PlayerId};
use crate::resources::{DamageChart, Map, master_data::MasterDataRegistry};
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

    /// HP `hp` の敵を、直接攻撃の部隊で乱数が最小でも倒しきるときの正味の価値（最良の案）。
    fn net_direct_kill(&self, foe: &UnitView, hp: u32) -> u64 {
        if hp == 0 {
            return 0;
        }
        let kill = self.value(foe, hp);
        let options = self
            .directs
            .iter()
            .filter_map(|(unit, reach)| {
                let damage = self.base(unit, foe);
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

/// 間接部隊の撃ち手と標的のうち、価値が最大の組（価値 0 の射撃は撃たない）。
pub(super) fn best_shot(
    world: &World,
    player: PlayerId,
    all: &[UnitView],
    directs: &[(&UnitView, BTreeSet<Cell>)],
    occupied: &HashMap<Cell, crate::systems::movement::OccupantInfo>,
    kills_first: bool,
) -> Option<(Entity, crate::components::GridPosition, Entity, u64)> {
    let valuer = Valuer::new(world, directs, occupied)?;
    let chart = valuer.chart;
    let mut best: Option<((bool, u64), Entity, crate::components::GridPosition, Entity)> = None;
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
            let dealt = valuer.value(foe, exchange.expected_damage.min(foe.hp));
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
            let enables_kill = kills_first && (minimum >= foe.hp || after > 0) && before == 0;
            let rank = (enables_kill, value);
            let key = (rank, std::cmp::Reverse(shooter.entity.to_bits()));
            if value > 0
                && best
                    .as_ref()
                    .is_none_or(|(r, s, ..)| key > (*r, std::cmp::Reverse(s.to_bits())))
            {
                best = Some((rank, shooter.entity, shooter.position, foe.entity));
            }
        }
    }
    best.map(|((_, value), shooter, position, foe)| (shooter, position, foe, value))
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
        best_shot(world, PlayerId(1), &all, &directs, &occupied, kills_first)
            .map(|(_, _, target, value)| (target, value))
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
}
