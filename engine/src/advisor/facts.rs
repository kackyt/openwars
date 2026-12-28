//! 手ごとの事実。ルールから計算でき、どの AI が見ても同じ値になる。
//!
//! 戦闘は `systems::combat` の計算をそのまま使う。撃破する攻撃にも反撃は来て、反撃は攻撃を
//! 受ける前の防御側 HP で決まる。間接攻撃に反撃はない。実際のダメージは基礎ダメージ＋0〜10。
//! 移動先の危険（`Exposure`）だけは、今の盤面のまま手番を終えた場合の見積もり。

use bevy_ecs::prelude::*;
use serde::Serialize;

use super::moves::{Cell, IllegalMove, ProposedMove, validate};
use crate::ai::v4::threat_forecast::{Assumption, AttackedEnemy, forecast_unit};
use crate::components::{Ammo, Damagable, Faction, GridPosition, Health, Property, UnitStats};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{DamageChart, Map, MovementType, Players, UnitRegistry};
use crate::session::active_player;
use crate::systems::combat::{self, AttackProfile};

/// 乱数の上乗せの最大値（`GameRng::next_bonus`）。
const MAX_BONUS: u32 = 10;
/// 期待値に足す上乗せ（`evaluate_attack_exchange` と同じ）。
const EXPECTED_BONUS: u32 = 5;

/// HP。計算に使う値（0〜100）と、画面と同じ表示用の値（0〜10、切り上げ）。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct HpValue {
    pub raw: u32,
    pub display: u32,
}

impl HpValue {
    pub fn new(raw: u32) -> Self {
        let health = Health {
            current: raw,
            max: 100,
        };
        Self {
            raw,
            display: health.get_display_hp(),
        }
    }
}

/// HP の変化。`after_min` は乱数が最も大きいとき、`after_max` は最も小さいときに残る HP。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct HpChange {
    pub before: HpValue,
    pub after_min: HpValue,
    pub after_expected: HpValue,
    pub after_max: HpValue,
}

impl HpChange {
    /// 基礎ダメージを受けたときの変化。攻撃を受けない（`None`）なら変わらない。
    pub(super) fn after_hit(before: u32, base: Option<u32>) -> Self {
        let left = |bonus: u32| {
            HpValue::new(base.map_or(before, |damage| before.saturating_sub(damage + bonus)))
        };
        Self {
            before: HpValue::new(before),
            after_min: left(MAX_BONUS),
            after_expected: left(EXPECTED_BONUS),
            after_max: left(0),
        }
    }

    /// 失う HP の期待値を G に直す。
    fn expected_loss_value(&self, health: Health, cost: u32) -> u32 {
        let lost = self.before.raw - self.after_expected.raw;
        (cost * lost).checked_div(health.max).unwrap_or(0)
    }
}

/// 撃破の見込み。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum KillChance {
    /// 乱数によらず撃破できる
    Certain,
    /// 乱数しだい
    Possible,
    Impossible,
}

/// 反撃の有無と、反撃がない理由。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CounterStatus {
    Received,
    /// 間接攻撃なので反撃がない
    IndirectAttack,
    /// 相手がこの部隊へ反撃できる武器や弾を持たない
    CannotCounter,
}

/// 戦闘の結果。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct CombatFacts {
    pub enemy: HpChange,
    pub own: HpChange,
    pub kill: KillChance,
    pub counter: CounterStatus,
    /// 与える損害の期待値（G）
    pub dealt_value: u32,
    /// 受ける損害の期待値（G）
    pub received_value: u32,
}

/// 占領または拠点の修復の進み。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct CaptureFacts {
    /// 自軍の拠点の修復か
    pub repair: bool,
    pub points_before: u32,
    pub points_after: u32,
    /// 今の HP のまま続けたときに、この手番を含めて終わるまでの手番数
    pub turns_to_complete: u32,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct ProductionFacts {
    pub cost: u32,
    pub funds_after: u32,
}

/// この手を打って手番を終えたときの、次の敵手番の危険の見積もり。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Exposure {
    /// 攻撃が届く敵の数
    pub attackers: u32,
    /// この部隊だけを狙った場合に、倒すのに必要な最小の敵の数。全員でも倒せなければ None
    pub attackers_to_kill: Option<u32>,
    /// 一番痛い 1 発を受けたときの HP。届く敵がいなければ変わらない
    pub hardest_hit: HpChange,
    /// 敵 1 部隊の攻撃を 1 回として全軍に割り当てたとき、倒されそうか
    pub predicted_loss: bool,
}

/// 1 手の事実。その手に関係しない項目は None。
#[derive(Clone, PartialEq, Eq, Default, Debug, Serialize)]
pub struct MoveFacts {
    pub combat: Option<CombatFacts>,
    pub capture: Option<CaptureFacts>,
    pub production: Option<ProductionFacts>,
    /// 移動先の地形の防御効果（%）。航空機は受けない
    pub defense_bonus: Option<u32>,
    /// 合流・搭載する部隊と、反撃で倒れる見込みの部隊は盤上に残らないので None
    pub exposure: Option<Exposure>,
}

/// 手の事実を求める。盤面は変えない。
pub(crate) fn facts(world: &mut World, mv: &ProposedMove) -> Result<MoveFacts, IllegalMove> {
    validate(world, mv)?;
    let world = &*world;
    let (Some(unit), Some(to)) = (mv.actor(), mv.destination()) else {
        return Ok(MoveFacts {
            production: production_facts(world, mv),
            ..Default::default()
        });
    };
    let (combat, attacked) = match mv {
        ProposedMove::Attack { target, .. } => {
            let (combat, attacked, _) =
                exchange(world, unit, to, target.0).ok_or(IllegalMove::OutOfAttackRange)?;
            (Some(combat), Some(attacked))
        }
        _ => (None, None),
    };
    let capture = matches!(mv, ProposedMove::Capture { .. })
        .then(|| capture_facts(world, unit, to))
        .flatten();
    let exposure = match mv {
        ProposedMove::Merge { .. } | ProposedMove::Load { .. } => None,
        _ => {
            let hp = combat.as_ref().map(|c| c.own.after_expected.raw);
            exposure(world, unit, to, hp, attacked)
        }
    };
    Ok(MoveFacts {
        combat,
        capture,
        production: None,
        defense_bonus: world
            .get::<UnitStats>(unit)
            .map(|stats| defense_bonus(world, stats, to)),
        exposure,
    })
}

/// 部隊がマスで受ける地形の防御効果。
fn defense_bonus(world: &World, stats: &UnitStats, at: Cell) -> u32 {
    if stats.movement_type == MovementType::Air {
        return 0;
    }
    terrain_bonus(world, at.position())
}

fn terrain_bonus(world: &World, at: GridPosition) -> u32 {
    let terrain = world
        .get_resource::<Map>()
        .and_then(|map| map.get_terrain(at.x, at.y));
    match (terrain, world.get_resource::<MasterDataRegistry>()) {
        (Some(terrain), Some(master)) => master.get_terrain_defense_bonus(terrain),
        _ => 0,
    }
}

/// 主武器と副武器の残弾。
pub(super) type AmmoLeft = (u32, u32);

/// 武器のスロット（1 か 2）の弾を 1 発減らす。
fn spend((ammo1, ammo2): AmmoLeft, slot: u32) -> AmmoLeft {
    match slot {
        1 => (ammo1.saturating_sub(1), ammo2),
        _ => (ammo1, ammo2.saturating_sub(1)),
    }
}

/// 相手の反撃。相手の HP と残弾が変わったときの損害を、ゲームと同じ式で計算し直すのに使う。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Counter {
    /// 反撃に使う武器のスロットと、その攻撃。使う順で、前の武器の弾が切れたら次を使う
    pub(super) weapons: [Option<(u32, AttackProfile)>; 2],
    /// 反撃を受ける部隊の HP と費用
    pub(super) health: Health,
    pub(super) cost: u32,
}

impl Counter {
    /// 相手の HP と残弾が `enemy_hp`・`ammo` のときの、反撃のダメージ（乱数補正を除く）と、
    /// 反撃した後の残弾。弾切れなどで反撃できなければ None。
    pub(super) fn hit(&self, enemy_hp: u32, ammo: AmmoLeft) -> Option<(u32, AmmoLeft)> {
        let (slot, profile) = self.weapons.iter().flatten().find(|(slot, _)| match slot {
            1 => ammo.0 > 0,
            _ => ammo.1 > 0,
        })?;
        let damage = profile.damage(enemy_hp);
        (damage > 0).then(|| (damage, spend(ammo, *slot)))
    }

    /// 反撃のダメージが `damage` のときに受ける、損害の期待値（G）。
    pub(super) fn received_value(&self, damage: u32) -> u32 {
        HpChange::after_hit(self.health.current, Some(damage))
            .expected_loss_value(self.health, self.cost)
    }
}

/// `unit` が `from` から `target` を攻撃した結果。武器が届かなければ None。
pub(super) fn combat_facts(
    world: &World,
    unit: Entity,
    from: Cell,
    target: Entity,
) -> Option<CombatFacts> {
    exchange(world, unit, from, target).map(|(combat, ..)| combat)
}

/// `combat_facts` に、相手の反撃を添えたもの。反撃がなければ None を添える。
pub(super) fn combat_with_counter(
    world: &World,
    unit: Entity,
    from: Cell,
    target: Entity,
) -> Option<(CombatFacts, Option<Counter>)> {
    exchange(world, unit, from, target).map(|(combat, _, counter)| (combat, counter))
}

/// 戦闘の結果、戦闘後の相手の見込み、相手の反撃。
fn exchange(
    world: &World,
    unit: Entity,
    from: Cell,
    target: Entity,
) -> Option<(CombatFacts, AttackedEnemy, Option<Counter>)> {
    let master = world.get_resource::<MasterDataRegistry>()?;
    let chart = world.get_resource::<DamageChart>()?;
    let side = |entity: Entity| {
        let ammo = world
            .get::<Ammo>(entity)
            .map_or((0, 0), |a| (a.ammo1, a.ammo2));
        Some((
            world.get::<UnitStats>(entity)?,
            *world.get::<Health>(entity)?,
            ammo,
        ))
    };
    let (own_stats, own_hp, own_ammo) = side(unit)?;
    let (enemy_stats, enemy_hp, enemy_ammo) = side(target)?;
    let enemy_at = *world.get::<GridPosition>(target)?;
    let distance = world
        .get_resource::<Map>()?
        .distance(from.x, from.y, enemy_at.x, enemy_at.y);

    let (damage, (_, _, indirect)) = combat::get_detailed_expected_damage(
        own_stats,
        own_hp.current,
        own_ammo,
        enemy_stats,
        terrain_bonus(world, enemy_at),
        distance,
        master,
        chart,
        false,
    )?;
    let weapon = |ammo: AmmoLeft| {
        let (profile, (slot, ..)) = combat::select_attack(
            enemy_stats,
            ammo,
            own_stats,
            terrain_bonus(world, from.position()),
            distance,
            master,
            chart,
            true,
        )?;
        Some((slot, profile))
    };
    let counter = (!indirect)
        .then(|| weapon(enemy_ammo))
        .flatten()
        .map(|first| {
            // 最初に使う武器の弾が切れた後に、使う武器
            let next = weapon(match first.0 {
                1 => (0, enemy_ammo.1),
                _ => (enemy_ammo.0, 0),
            });
            Counter {
                weapons: [Some(first), next],
                health: own_hp,
                cost: own_stats.cost,
            }
        });
    // 反撃は同時に解決されるので、攻撃を受ける前の相手の HP で計算する
    let hit = counter.and_then(|counter| counter.hit(enemy_hp.current, enemy_ammo));
    let counter_damage = hit.map(|(damage, _)| damage);
    let ammo = hit.map_or(enemy_ammo, |(_, ammo)| ammo);

    let enemy = HpChange::after_hit(enemy_hp.current, Some(damage));
    let own = HpChange::after_hit(own_hp.current, counter_damage);
    let attacked = AttackedEnemy {
        unit: target,
        hp: enemy.after_expected.raw,
        ammo,
    };
    let combat = CombatFacts {
        kill: if enemy.after_max.raw == 0 {
            KillChance::Certain
        } else if enemy.after_min.raw == 0 {
            KillChance::Possible
        } else {
            KillChance::Impossible
        },
        counter: match (indirect, counter_damage) {
            (true, _) => CounterStatus::IndirectAttack,
            (false, Some(_)) => CounterStatus::Received,
            (false, None) => CounterStatus::CannotCounter,
        },
        dealt_value: enemy.expected_loss_value(enemy_hp, enemy_stats.cost),
        received_value: own.expected_loss_value(own_hp, own_stats.cost),
        enemy,
        own,
    };
    Some((combat, attacked, counter))
}

/// 占領か修復の進み。`systems::property::capture_property_system` と同じく、表示用 HP × 10 だけ進む。
pub(super) fn capture_facts(world: &World, unit: Entity, at: Cell) -> Option<CaptureFacts> {
    let power = world.get::<Health>(unit)?.get_display_hp() * 10;
    let owner = world.get::<Faction>(unit)?.0;
    let property = world.iter_entities().find_map(|entity| {
        (entity.get::<GridPosition>() == Some(&at.position()))
            .then(|| entity.get::<Property>())
            .flatten()
    })?;
    let points = property.capture_points;
    let repair = property.owner_id == Some(owner);
    let (points_after, remaining) = if repair {
        let max = property.max_capture_points;
        ((points + power).min(max), max.saturating_sub(points))
    } else {
        (points.saturating_sub(power), points)
    };
    Some(CaptureFacts {
        repair,
        points_before: points,
        points_after,
        turns_to_complete: remaining.div_ceil(power.max(1)),
    })
}

fn production_facts(world: &World, mv: &ProposedMove) -> Option<ProductionFacts> {
    let ProposedMove::Produce { unit_type, .. } = mv else {
        return None;
    };
    let player = active_player(world)?;
    let cost = world
        .get_resource::<UnitRegistry>()?
        .get_stats(unit_type.0)?
        .cost;
    let funds = world
        .get_resource::<Players>()?
        .0
        .iter()
        .find(|p| p.id == player)?
        .funds;
    Some(ProductionFacts {
        cost,
        funds_after: funds.saturating_sub(cost),
    })
}

/// 部隊が `to` で手番を終えたときの危険。`hp` は反撃を受けた後の HP、`attacked` は攻撃した相手の戦闘後の見込み。
fn exposure(
    world: &World,
    unit: Entity,
    to: Cell,
    hp: Option<u32>,
    attacked: Option<AttackedEnemy>,
) -> Option<Exposure> {
    let player = world.get::<Faction>(unit)?.0;
    let hp = hp.or_else(|| world.get::<Health>(unit).map(|h| h.current))?;
    if hp == 0 {
        return None;
    }
    let assumption = Assumption {
        unit,
        position: to.position(),
        hp,
        attacked,
    };
    let threat = forecast_unit(world, player, &assumption);
    Some(match threat {
        Some(threat) => Exposure {
            attackers: threat.attackers.len() as u32,
            attackers_to_kill: threat.attackers_to_kill,
            hardest_hit: HpChange::after_hit(hp, Some(threat.hardest_hit)),
            predicted_loss: threat.predicted_loss,
        },
        None => Exposure {
            attackers: 0,
            attackers_to_kill: None,
            hardest_hit: HpChange::after_hit(hp, None),
            predicted_loss: false,
        },
    })
}
