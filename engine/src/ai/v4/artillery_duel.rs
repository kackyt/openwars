//! 撃ち合いだけで決着する盤面（[`field::DuelField`]）の専用判断。
//!
//! どの部隊も対岸へ渡れず、敵の首都を占領できない。勝つには、対岸の敵を間接攻撃で全滅させる
//! しかない。この盤面では、ふつうの作戦（首都への進軍・前線の押し上げ・揚陸）がどれも成り立たず、
//! 汎用の生産は「本拠から出られない地上部隊」として砲台の購入を取り消してしまう。そこで、
//! 中立拠点の占領だけを通常の判断に任せ、次の5つをここで決める。
//!
//! - 射撃（[`fire`]）: 撃てる間接部隊の1発を、敵が失う価値の大きい順に撃つ。
//! - 位置取り（[`post`]）: 撃つより前へ出る方が得な間接部隊を、補給を受けられる拠点をたどって
//!   射撃位置へ動かす。
//! - 補給（[`supply`]）: 拠点の外で弾と燃料の尽きる砲台へ、補給輸送車で補給する。
//! - 退避（[`aside`]）: 占領を終えた占領役を退かせ、射撃位置と生産拠点を空ける。
//! - 購入（[`purchase`]）: 占領役をそろえたら、最も遠くから撃てる間接部隊へ資金を集める。
//!
//! 間接攻撃には反撃が無いので、損得は与える損害だけで比べられる。損害は、マスターデータの
//! 生産費×HPと、占領の遅れで敵が失う収入という、どちらも資金の単位で測る。

mod aside;
mod field;
mod fire;
mod post;
mod purchase;
mod supply;

use crate::ai::command::AiCommand;
use crate::ai::context::board::{BoardUnit, PlayerBoard};
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, PlayerId, Property, UnitStats};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{DamageChart, Map, MovementType, Terrain, UnitRegistry};
use crate::systems::combat::get_expected_damage;
use bevy_ecs::prelude::*;
use field::{Cell, DuelField};

pub(crate) use purchase::next_purchase;

/// 乱数の上乗せ（0〜10）の平均。`evaluate_attack_exchange` と同じ見積もり。
const MEAN_BONUS: u32 = 5;

fn position(cell: Cell) -> GridPosition {
    GridPosition {
        x: cell.0,
        y: cell.1,
    }
}

/// `cell` へ動いて手番を終える命令。
fn move_to(unit: &Gun, cell: Cell) -> (Entity, AiCommand) {
    (
        unit.entity,
        AiCommand::Wait {
            target_pos: position(cell),
        },
    )
}

/// 撃ち合いの盤面の、1手を決めるのに使う事実。
struct Duel {
    board: PlayerBoard,
    field: DuelField,
    chart: DamageChart,
    units: UnitRegistry,
    player: PlayerId,
    /// 占領の残り耐久。
    capture_points: HashMap<Cell, u32>,
}

/// 撃たれる側の部隊。
#[derive(Debug, Clone)]
struct Foe {
    entity: Option<Entity>,
    cell: Cell,
    stats: UnitStats,
    hp: u32,
}

impl Foe {
    /// 同じ部隊の、HPが満ちた姿。
    fn at_full_hp(&self) -> Self {
        Self {
            hp: 100,
            ..self.clone()
        }
    }
}

/// 撃つ側の部隊。
#[derive(Debug, Clone)]
struct Gun {
    entity: Entity,
    cell: Cell,
    stats: UnitStats,
    hp: u32,
    ammo: (u32, u32),
    fuel: u32,
    /// この手番にまだ動いていないか。
    ready: bool,
}

/// 間接攻撃だけができる部隊か。
fn is_gun(stats: &UnitStats) -> bool {
    stats.min_range > 1
}

fn cell_of(unit: &BoardUnit) -> Cell {
    (unit.position.x, unit.position.y)
}

impl Duel {
    /// 撃ち合いの盤面なら、判断に使う事実を集める。
    fn observe(world: &mut World, player: PlayerId) -> Option<Self> {
        // 盤面を写し取る前に、地形と首都の位置だけで対象外の盤面を外す。
        let capitals: Vec<(PlayerId, GridPosition)> = world
            .query::<(&GridPosition, &Property)>()
            .iter(world)
            .filter(|(_, property)| property.terrain == Terrain::Capital)
            .filter_map(|(position, property)| Some((property.owner_id?, *position)))
            .collect();
        let field = DuelField::observe(
            world.get_resource::<Map>()?,
            world.get_resource::<MasterDataRegistry>()?,
            &capitals,
            player,
        )?;
        let units = world.get_resource::<UnitRegistry>()?.clone();
        let chart = world.get_resource::<DamageChart>()?.clone();
        let board = PlayerBoard::observe(world, player);
        // 航空機や艦船が居れば、対岸へ運ぶ手段がある。
        if board.units.iter().any(|unit| {
            matches!(
                unit.stats.movement_type,
                MovementType::Air | MovementType::Ship
            )
        }) {
            return None;
        }
        let capture_points = world
            .query::<(&GridPosition, &Property)>()
            .iter(world)
            .map(|(position, property)| ((position.x, position.y), property.capture_points))
            .collect();
        Some(Self {
            board,
            field,
            chart,
            units,
            player,
            capture_points,
        })
    }

    fn deployed(&self) -> impl Iterator<Item = &BoardUnit> {
        self.board
            .units
            .iter()
            .filter(|unit| unit.is_deployed() && unit.health.is_some_and(|hp| hp > 0))
    }

    /// 盤上の敵。座標順。
    fn foes(&self) -> Vec<Foe> {
        let mut foes: Vec<Foe> = self
            .deployed()
            .filter(|unit| unit.owner != self.player)
            .map(|unit| Foe {
                entity: Some(unit.entity),
                cell: cell_of(unit),
                stats: unit.stats.clone(),
                hp: unit.health.unwrap_or(0),
            })
            .collect();
        foes.sort_by_key(|foe| (foe.cell.1, foe.cell.0));
        foes
    }

    /// 自軍の間接部隊。座標順。
    fn guns(&self, acted: &HashSet<Entity>) -> Vec<Gun> {
        self.own_units(acted, is_gun)
    }

    fn own_units(&self, acted: &HashSet<Entity>, wanted: impl Fn(&UnitStats) -> bool) -> Vec<Gun> {
        let mut found: Vec<Gun> = self
            .deployed()
            .filter(|unit| unit.owner == self.player && wanted(&unit.stats))
            .map(|unit| Gun {
                entity: unit.entity,
                cell: cell_of(unit),
                hp: unit.health.unwrap_or(0),
                ammo: unit.ammo.unwrap_or((0, 0)),
                fuel: unit.fuel.unwrap_or(0),
                ready: !unit.action_completed.unwrap_or(false) && !acted.contains(&unit.entity),
                stats: unit.stats.clone(),
            })
            .collect();
        found.sort_by_key(|unit| (unit.cell.1, unit.cell.0));
        found
    }

    fn distance(&self, a: Cell, b: Cell) -> u32 {
        self.board.map.distance(a.0, a.1, b.0, b.1)
    }

    fn defense(&self, cell: Cell) -> u32 {
        self.board
            .map
            .get_terrain(cell.0, cell.1)
            .map_or(0, |t| self.board.registry.get_terrain_defense_bonus(t))
    }

    /// `from` から撃ったときに減らせるHPの見積もり（乱数の平均を含む）。届かなければ0。
    fn hit(&self, stats: &UnitStats, hp: u32, ammo: (u32, u32), from: Cell, foe: &Foe) -> u32 {
        let base = get_expected_damage(
            stats,
            hp,
            ammo,
            &foe.stats,
            self.defense(foe.cell),
            self.distance(from, foe.cell),
            &self.board.registry,
            &self.chart,
            false,
        );
        if base == 0 {
            0
        } else {
            (base + MEAN_BONUS).min(foe.hp)
        }
    }

    /// 今のセルに居る敵 `foe` が、`cell` に居るHPの満ちた自軍の `stats` を撃ったときに減らすHP。
    fn incoming(&self, foe: &Foe, stats: &UnitStats, cell: Cell) -> u32 {
        let target = Foe {
            entity: None,
            cell,
            stats: stats.clone(),
            hp: 100,
        };
        let ammo = (foe.stats.max_ammo1, foe.stats.max_ammo2);
        self.hit(&foe.stats, foe.hp, ammo, foe.cell, &target)
    }

    /// 敵のHPを `damage` 減らしたときに、敵が失う価値（生産費×HPと、占領の遅れで失う収入）。
    fn loss(&self, foe: &Foe, damage: u32) -> u64 {
        let damage = damage.min(foe.hp);
        u64::from(foe.stats.cost) * u64::from(damage) / 100 + self.denied_income(foe, damage)
    }

    /// 占領中の敵を削って完了を遅らせた分の収入。占領力はHPに等しい。
    ///
    /// 倒すか大きく遅らせても、敵は代わりの占領役を作って送り込むので、その到着までで頭打ちにする。
    fn denied_income(&self, foe: &Foe, damage: u32) -> u64 {
        if !foe.stats.can_capture || foe.hp == 0 {
            return 0;
        }
        let owner = self.enemy();
        let Some(property) = self.board.properties.iter().find(|property| {
            (property.position.x, property.position.y) == foe.cell && property.owner != owner
        }) else {
            return 0;
        };
        let points = self.capture_points.get(&foe.cell).copied().unwrap_or(0);
        let replacement = self
            .production_sites(false)
            .into_iter()
            .map(|site| {
                1 + self
                    .distance(site, foe.cell)
                    .div_ceil(foe.stats.max_movement.max(1))
            })
            .min()
            .unwrap_or(0)
            + points.div_ceil(100);
        let turns = |hp: u32| {
            if hp == 0 {
                replacement
            } else {
                points.div_ceil(hp).min(replacement)
            }
        };
        let delay = turns(foe.hp - damage).saturating_sub(turns(foe.hp));
        let income = self
            .board
            .registry
            .landscape_income(property.terrain.as_str());
        u64::from(income) * u64::from(delay)
    }

    fn enemy(&self) -> Option<PlayerId> {
        self.board
            .properties
            .iter()
            .filter_map(|property| property.owner)
            .find(|owner| *owner != self.player)
    }

    /// 部隊を作れる拠点のセル。`mine` なら自軍、そうでなければ敵のもの。座標順。
    fn production_sites(&self, mine: bool) -> Vec<Cell> {
        let mut sites: Vec<Cell> = self
            .board
            .properties
            .iter()
            .filter(|property| {
                property.owner.is_some_and(|o| (o == self.player) == mine)
                    && self.board.is_producing(property)
            })
            .map(|property| (property.position.x, property.position.y))
            .collect();
        sites.sort_by_key(|site| (site.1, site.0));
        sites
    }

    /// 手番の始めに補給を受けられる、自軍の拠点のセルか。
    fn supplies(&self, cell: Cell) -> bool {
        self.board.properties.iter().any(|property| {
            property.owner == Some(self.player)
                && (property.position.x, property.position.y) == cell
        })
    }

    /// 1手番の収入。
    fn income(&self, mine: bool) -> u64 {
        self.board
            .properties
            .iter()
            .filter(|property| property.owner.is_some_and(|o| (o == self.player) == mine))
            .map(|property| {
                u64::from(
                    self.board
                        .registry
                        .landscape_income(property.terrain.as_str()),
                )
            })
            .sum()
    }
}

/// 間接部隊の判断。
pub(crate) enum DuelDecision {
    Act(Entity, AiCommand),
    /// この手番はもう動かさない間接部隊。撃ち合いの盤面でなければ空。
    Hold(HashSet<Entity>),
}

/// 撃ち合いの盤面で、間接部隊の次の1手を決める。占領役などは通常の判断が動かす。
pub(crate) fn decide_action(
    world: &mut World,
    player: PlayerId,
    acted: &HashSet<Entity>,
) -> DuelDecision {
    let Some(duel) = Duel::observe(world, player) else {
        return DuelDecision::Hold(HashSet::default());
    };
    let guns = duel.guns(acted);
    let trucks = duel.trucks(acted);
    // 占領する拠点が残っている間は、占領役を通常の判断に任せる。
    let idle = if duel.open_properties().is_empty() {
        duel.own_units(acted, |stats| stats.can_capture)
    } else {
        Vec::new()
    };
    let units = || guns.iter().chain(&trucks).chain(&idle);
    if units().any(|unit| unit.ready) {
        let foes = duel.foes();
        // 全滅させられる手番は、ほかの何よりも先に撃ちきる。
        let action = fire::finish(&duel, &guns, &foes)
            .or_else(|| aside::decide(&duel, &idle, &foes))
            .or_else(|| supply::decide(&duel, &trucks, &guns, &foes))
            .or_else(|| post::decide(&duel, &guns, &foes))
            .or_else(|| fire::decide(&duel, &guns, &foes))
            .or_else(|| supply::stand_by(&duel, &trucks, &guns, &foes));
        if let Some((entity, command)) = action {
            return DuelDecision::Act(entity, command);
        }
    }
    DuelDecision::Hold(units().map(|unit| unit.entity).collect())
}

#[cfg(test)]
mod tests;
