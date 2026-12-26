//! 取る拠点、守る拠点、陣地線。

use std::collections::BTreeSet;

use bevy_ecs::prelude::*;
use serde::Serialize;

use super::super::moves::{Cell, UnitKey, UnitTypeKey};
use super::Plan;
use crate::ai::squad::{MissionType, Squad, SquadManager};
use crate::ai::v4::operation::{OperationKind, SlotKind};
use crate::ai::v4::property_control::{CaptureForecast, Capturers, capture_forecasts};
use crate::ai::v4::trace::{ProductionPlanTrace, ProductionTraceDiagnostics};
use crate::ai::v4::victory_roadmap::StrategicPurpose;
use crate::ai::v4::{capture_completion, home_defense};
use crate::components::{GridPosition, Property, UnitStats};
use crate::resources::Map;
use crate::resources::Terrain;
use crate::resources::master_data::MasterDataRegistry;
use crate::systems::production::is_within_production_range;

/// 占領完了までの手番数を求める上限。これより先は「まだ取れない」とする。
const HORIZON: u32 = 10;
/// 計画にない拠点を、有力または危険として挙げる手番数の上限。盤面分析の危険と同じにする。
const NEAR: u32 = 5;

/// 取る拠点。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct CaptureTarget {
    pub at: Cell,
    pub terrain: &'static str,
    /// 今の持ち主。中立なら None
    pub owner: Option<u32>,
    /// 受け持つ作戦の番号
    pub operation: Option<u64>,
    /// 取ると何がよいか。ルールから言えることだけ
    pub reasons: Vec<&'static str>,
    /// 1 手番の収入
    pub income: u32,
    /// V4 が向かわせている部隊
    pub units: Vec<AssignedUnit>,
    /// 自軍がいちばん早く占領を終える見込み。10 手番以内に取れなければ None
    pub own: Option<CaptureTime>,
    /// 中立の拠点で、敵がいちばん早く占領を終える見込み
    pub enemy: Option<CaptureTime>,
}

/// 守る拠点。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct DefenseTarget {
    pub at: Cell,
    pub terrain: &'static str,
    pub operation: Option<u64>,
    pub units: Vec<AssignedUnit>,
    /// 敵がいちばん早く占領を終える見込み。10 手番以内に取られなければ None
    pub enemy: Option<CaptureTime>,
    /// 失うと減る、1 手番の収入
    pub income: u32,
    /// 失うと、部隊を作れる施設が 1 つ減るか
    pub production_site: bool,
}

/// 占領を終えるまでの手番数と、その部隊。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct CaptureTime {
    pub turns: u32,
    pub unit: UnitKey,
}

/// 拠点へ向かわせている部隊。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct AssignedUnit {
    pub unit: UnitKey,
    pub unit_type: UnitTypeKey,
    pub at: Cell,
    pub role: &'static str,
}

/// 部隊で敵を止める線。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct HoldLineView {
    pub cells: Vec<Cell>,
    /// 空けると、次の敵の手番に敵の地上部隊が入れるマス
    pub needed: Vec<Cell>,
}

/// 取る拠点と守る拠点。それぞれ、計画にあるものとないものに分ける。
pub(super) struct Targets {
    pub captures: Vec<CaptureTarget>,
    pub other_captures: Vec<CaptureTarget>,
    pub defenses: Vec<DefenseTarget>,
    pub other_threats: Vec<DefenseTarget>,
}

/// `produced` は、この手番の生産の判断を終えた盤面。生産が目当てにしている拠点を読む。
pub(super) fn find(plan: &Plan, produced: &World) -> Targets {
    let times = CaptureTimes::observe(plan);
    let sites = ProductionRange::observe(plan);
    let production = produced
        .get_resource::<ProductionTraceDiagnostics>()
        .and_then(|traces| traces.plan_for_turn(plan.player, plan.turn));
    let aimed = aimed_captures(plan, &times, production);
    // 作戦の目標だが今は狙っていない拠点は `later_targets` に出るので、計画にない拠点ではない
    let planned: BTreeSet<_> = aimed
        .iter()
        .chain(
            plan.operations
                .iter()
                .flat_map(|op| &op.objective_properties),
        )
        .map(|at| (at.y, at.x))
        .collect();
    let defended = defended(plan, &times, production);

    let capture = |at: GridPosition| capture_target(plan, &times, &sites, at);
    let defense = |at: GridPosition| defense_target(plan, &times, &sites, at);
    Targets {
        captures: aimed.iter().filter_map(|at| capture(*at)).collect(),
        other_captures: times
            .own
            .iter()
            .filter(|own| own.turns <= NEAR && !planned.contains(&(own.property.y, own.property.x)))
            .filter(|own| {
                let enemy = times.enemy_at(own.property);
                enemy.is_none_or(|enemy| own.turns <= enemy.turns)
            })
            .filter_map(|own| capture(own.property))
            .map(|target| CaptureTarget {
                operation: None,
                ..target
            })
            .collect(),
        defenses: defended.iter().filter_map(|at| defense(*at)).collect(),
        other_threats: times
            .enemy
            .iter()
            .filter(|enemy| enemy.turns <= NEAR && !defended.contains(&enemy.property))
            .filter_map(|enemy| defense(enemy.property))
            .map(|target| DefenseTarget {
                operation: None,
                ..target
            })
            .collect(),
    }
}

/// 両軍の占領完了の見込み。どちらも早い順。
struct CaptureTimes {
    own: Vec<CaptureForecast>,
    enemy: Vec<CaptureForecast>,
}

impl CaptureTimes {
    fn observe(plan: &Plan) -> Self {
        let player = plan.player;
        Self {
            own: capture_forecasts(
                plan.world,
                Capturers::Active(player),
                |_, property| property.owner_id != Some(player),
                HORIZON,
            ),
            // 敵が自分の拠点を取ることはないので、中立と自軍の拠点だけを見る
            enemy: capture_forecasts(
                plan.world,
                Capturers::EnemiesOf(player),
                |_, property| property.owner_id.is_none_or(|owner| owner == player),
                HORIZON,
            ),
        }
    }

    fn own_at(&self, at: GridPosition) -> Option<&CaptureForecast> {
        self.own.iter().find(|forecast| forecast.property == at)
    }

    fn enemy_at(&self, at: GridPosition) -> Option<&CaptureForecast> {
        self.enemy.iter().find(|forecast| forecast.property == at)
    }
}

impl From<&CaptureForecast> for CaptureTime {
    fn from(forecast: &CaptureForecast) -> Self {
        Self {
            turns: forecast.turns,
            unit: UnitKey(forecast.unit),
        }
    }
}

/// 部隊を作れる施設の範囲。首都から決まった距離の施設でだけ部隊を作れる。
struct ProductionRange {
    own_capitals: Vec<GridPosition>,
    enemy_capitals: Vec<GridPosition>,
}

impl ProductionRange {
    fn observe(plan: &Plan) -> Self {
        let capitals = |own: bool| {
            plan.properties
                .iter()
                .filter(|(_, property)| {
                    property.terrain == Terrain::Capital
                        && property
                            .owner_id
                            .is_some_and(|owner| (owner == plan.player) == own)
                })
                .map(|((y, x), _)| GridPosition { x: *x, y: *y })
                .collect()
        };
        Self {
            own_capitals: capitals(true),
            enemy_capitals: capitals(false),
        }
    }

    /// `capitals` の軍が持てば、部隊を作れる施設か。
    fn covers(
        plan: &Plan,
        capitals: &[GridPosition],
        at: GridPosition,
        property: &Property,
    ) -> bool {
        plan.world
            .resource::<MasterDataRegistry>()
            .is_production_facility(property.terrain.as_str())
            && is_within_production_range(
                capitals,
                at.x,
                at.y,
                plan.world.resource::<Map>().topology,
            )
    }
}

fn income(plan: &Plan, property: &Property) -> u32 {
    plan.world
        .resource::<MasterDataRegistry>()
        .landscape_income(property.terrain.as_str())
}

/// この手番に狙う拠点。島ごとの作戦の目標（V4 の優先順）、分隊だけが向かっている拠点
/// （自軍が早く取れる順）、生産だけが目当てにしている拠点、敵の首都の順。
fn aimed_captures(
    plan: &Plan,
    times: &CaptureTimes,
    production: Option<&ProductionPlanTrace>,
) -> Vec<GridPosition> {
    let mut aimed: Vec<GridPosition> = Vec::new();
    let mut aim = |at: GridPosition| {
        if plan.can_be_taken(at) && !aimed.contains(&at) {
            aimed.push(at);
        }
    };
    if let Some(portfolio) = plan.portfolio {
        for assignment in portfolio
            .defenses
            .iter()
            .chain(&portfolio.active_offensives)
        {
            aim(assignment.target_position);
            assignment
                .capture_target_positions
                .iter()
                .for_each(|at| aim(*at));
        }
    }
    let mut by_squads: Vec<_> = squads(plan)
        .filter(|squad| members(squad).next().is_some())
        .filter_map(|squad| squad.plan.target)
        .map(|at| (times.own_at(at).map_or(u32::MAX, |own| own.turns), at))
        .collect();
    by_squads.sort_unstable_by_key(|(turns, at)| (*turns, at.y, at.x));
    by_squads.into_iter().for_each(|(_, at)| aim(at));
    if let Some(production) = production {
        // 占領役の購入は、向かわせる拠点を代表の地点に持つ
        production
            .steps
            .iter()
            .filter(|step| step.slot_kind == SlotKind::Capture)
            .for_each(|step| aim(step.operation_anchor));
        production
            .operations
            .iter()
            .flat_map(|op| &op.objectives)
            .for_each(|at| aim(*at));
    }
    if let Some(capital) = plan.roadmap.and_then(|roadmap| roadmap.enemy_capital) {
        aim(capital);
    }
    aimed
}

/// V4 が守ろうとしている自軍の拠点。敵が早く占領を終えられる順。
fn defended(
    plan: &Plan,
    times: &CaptureTimes,
    production: Option<&ProductionPlanTrace>,
) -> Vec<GridPosition> {
    let mut defended: Vec<GridPosition> = Vec::new();
    // 本拠防衛の割り当てと、戦う分隊の目標
    defended.extend(
        home_defense::assignments(plan.world, plan.player)
            .into_iter()
            .map(|(at, _)| at),
    );
    defended.extend(
        squads(plan)
            .filter(|squad| fights(squad))
            .filter(|squad| members(squad).next().is_some())
            .filter_map(|squad| squad.plan.target),
    );
    // 生産の計画の、防衛の作戦の目標
    if let Some(production) = production {
        defended.extend(
            production
                .operations
                .iter()
                .filter(|op| op.kind == OperationKind::Defense)
                .flat_map(|op| op.objectives.iter().copied()),
        );
    }
    // 島の防衛の作戦は、代表の地点を 1 つ持つだけなので、その島で敵が占領に来る拠点に直す
    for op in &plan.operations {
        if op.purpose != StrategicPurpose::DefendIsland {
            continue;
        }
        let on_island: Vec<_> = plan
            .properties
            .keys()
            .map(|(y, x)| GridPosition { x: *x, y: *y })
            .filter(|at| plan.owns(*at) && plan.island_of(*at) == Some(op.island_id))
            .collect();
        let threatened: Vec<_> = on_island
            .iter()
            .copied()
            .filter(|at| times.enemy_at(*at).is_some())
            .collect();
        if threatened.is_empty() {
            let map = plan.world.resource::<Map>();
            let anchor = op.tactical_anchor;
            defended.extend(
                on_island
                    .into_iter()
                    .min_by_key(|at| (map.distance(anchor.x, anchor.y, at.x, at.y), at.y, at.x)),
            );
        } else {
            defended.extend(threatened);
        }
    }
    defended.retain(|at| plan.owns(*at));
    defended.sort_unstable_by_key(|at| {
        let turns = times.enemy_at(*at).map_or(u32::MAX, |enemy| enemy.turns);
        (turns, at.y, at.x)
    });
    defended.dedup();
    defended
}

fn capture_target(
    plan: &Plan,
    times: &CaptureTimes,
    sites: &ProductionRange,
    at: GridPosition,
) -> Option<CaptureTarget> {
    let property = plan.property(at)?;
    let income = income(plan, property);
    let enemy_owned = property.owner_id.is_some();
    let mut reasons = Vec::new();
    if enemy_owned && property.terrain == Terrain::Capital {
        reasons.push("占領すると勝ちになります");
    }
    if ProductionRange::covers(plan, &sites.own_capitals, at, property) {
        reasons.push("部隊を作れる施設が増えます");
    }
    if enemy_owned && ProductionRange::covers(plan, &sites.enemy_capitals, at, property) {
        reasons.push("敵が部隊を作れる施設を減らします");
    }
    if income > 0 {
        reasons.push(if enemy_owned {
            "自軍の収入が増え、敵の収入が減ります"
        } else {
            "収入が増えます"
        });
    }
    Some(CaptureTarget {
        at: at.into(),
        terrain: property.terrain.as_str(),
        owner: property.owner_id.map(|owner| owner.0),
        operation: plan.operation_at(at).map(|op| op.id.0),
        reasons,
        income,
        units: assigned_units(plan, at, |_| true),
        own: times.own_at(at).map(CaptureTime::from),
        enemy: times.enemy_at(at).map(CaptureTime::from),
    })
}

fn defense_target(
    plan: &Plan,
    times: &CaptureTimes,
    sites: &ProductionRange,
    at: GridPosition,
) -> Option<DefenseTarget> {
    // 敵の見込みには中立の拠点も含まれるので、自軍の拠点だけを通す
    let property = plan.property(at).filter(|_| plan.owns(at))?;
    Some(DefenseTarget {
        at: at.into(),
        terrain: property.terrain.as_str(),
        operation: plan.operation_at(at).map(|op| op.id.0),
        // 占領の分隊は、取り終えた拠点を目標に持ったままのことがある
        units: assigned_units(plan, at, fights),
        enemy: times.enemy_at(at).map(CaptureTime::from),
        income: income(plan, property),
        production_site: ProductionRange::covers(plan, &sites.own_capitals, at, property),
    })
}

/// 手番の軍の分隊。
fn squads<'a>(plan: &Plan<'a>) -> impl Iterator<Item = &'a Squad> {
    let player = plan.player;
    plan.world
        .get_resource::<SquadManager>()
        .into_iter()
        .flat_map(|manager| &manager.squads)
        .filter(move |squad| squad.plan.owner_id == Some(player))
}

/// 戦うための分隊か。自軍の拠点を目標に持っていれば、その拠点を守りに行く。
fn fights(squad: &Squad) -> bool {
    matches!(
        squad.plan.mission_type,
        MissionType::Attack | MissionType::Defense
    )
}

/// 分隊の部隊。輸送役と、運ぶ部隊を含む。
fn members(squad: &Squad) -> impl Iterator<Item = Entity> + '_ {
    squad
        .members
        .iter()
        .chain(squad.transport_entity.iter())
        .chain(squad.cargo_entities.iter())
        .copied()
}

/// 拠点へ向かわせている部隊。位置（行・列）の順。
fn assigned_units(
    plan: &Plan,
    target: GridPosition,
    counts: impl Fn(&Squad) -> bool,
) -> Vec<AssignedUnit> {
    let carriers: BTreeSet<_> = squads(plan).filter_map(|s| *s.transport_entity).collect();
    let entities: BTreeSet<Entity> = squads(plan)
        .filter(|squad| squad.plan.target == Some(target) && counts(squad))
        .flat_map(members)
        .chain(
            home_defense::assignments(plan.world, plan.player)
                .into_iter()
                .filter(|(at, _)| *at == target)
                .map(|(_, unit)| unit),
        )
        .collect();
    let mut units: Vec<_> = entities
        .into_iter()
        .filter_map(|entity| {
            let stats = plan.world.get::<UnitStats>(entity)?;
            Some(AssignedUnit {
                unit: UnitKey(entity),
                unit_type: UnitTypeKey(stats.unit_type),
                at: (*plan.world.get::<GridPosition>(entity)?).into(),
                role: if carriers.contains(&entity) {
                    "輸送"
                } else if stats.can_capture {
                    "占領"
                } else {
                    "戦闘"
                },
            })
        })
        .collect();
    units.sort_by_key(|unit| (unit.at.y, unit.at.x));
    units
}

/// V4 が使う陣地線。
pub(super) fn hold_line(plan: &Plan) -> Option<HoldLineView> {
    let (cells, needed) = capture_completion::hold_line(plan.world, plan.player)?;
    let list = |cells: Vec<GridPosition>| cells.into_iter().map(Cell::from).collect();
    Some(HoldLineView {
        cells: list(cells),
        needed: list(needed),
    })
}
