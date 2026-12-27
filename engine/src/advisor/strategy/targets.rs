//! 取る拠点、守る拠点、陣地線。

use std::cmp::Reverse;
use std::collections::BTreeSet;

use bevy_ecs::prelude::*;
use serde::Serialize;

use super::super::moves::{Cell, UnitKey, UnitTypeKey};
use super::Plan;
use crate::ai::squad::{MissionType, Squad, SquadManager};
use crate::ai::v4::home_defense::ThreatenedProperty;
use crate::ai::v4::operation::SlotKind;
use crate::ai::v4::property_control::{CaptureForecast, Capturers, capture_forecasts};
use crate::ai::v4::trace::{ProductionPlanTrace, ProductionTraceDiagnostics};
use crate::ai::v4::{capture_completion, home_defense};
use crate::components::{Faction, GridPosition, Property, Transporting, UnitStats};
use crate::resources::Map;
use crate::resources::Terrain;
use crate::resources::master_data::MasterDataRegistry;
use crate::systems::production::is_within_production_range;

/// 占領完了までの手番数を求める上限。これより先は「まだ取れない」とする。
const HORIZON: u32 = 10;
/// 守る拠点として挙げる、占領されるまでの手番数の上限。盤面分析の危険と同じにする。
const NEAR: u32 = 5;
/// 一覧に挙げる拠点の数の上限。V4 は歩兵 1 体ごとに別の拠点を割り当てるので、全部を挙げると
/// マップが埋まり、どれが大事か分からなくなる。
const SHOWN: usize = 3;

/// 取る拠点。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct CaptureTarget {
    pub at: Cell,
    pub terrain: &'static str,
    /// 今の持ち主。中立なら None
    pub owner: Option<u32>,
    /// 受け持つ作戦の番号
    pub operation: Option<u64>,
    /// 取ると何が有利になるか。ルールから言えることだけ
    pub reasons: Vec<String>,
    /// 今この拠点に乗っている敵。占領を始める前に倒す必要がある
    pub held_by: Option<Holder>,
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
    /// 取られると何が不利になるか。ルールから言えることだけ
    pub reasons: Vec<String>,
    pub units: Vec<AssignedUnit>,
    /// いちばん早く占領を終える敵の見込み
    pub enemy: CaptureTime,
    /// 次にこの拠点を取りに来る敵の占領役の数
    pub attackers: usize,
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

/// 拠点に乗っている敵の部隊。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct Holder {
    pub unit: UnitKey,
    pub unit_type: UnitTypeKey,
}

/// 拠点へ向かわせている部隊。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct AssignedUnit {
    pub unit: UnitKey,
    pub unit_type: UnitTypeKey,
    pub at: Cell,
    pub role: &'static str,
}

/// 部隊と、V4 が向かわせている拠点。一覧に挙げない拠点も含む。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Assignment {
    pub unit: UnitKey,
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

/// 特に重要な、取る拠点と守る拠点。
pub(super) struct Targets {
    pub captures: Vec<CaptureTarget>,
    pub defenses: Vec<DefenseTarget>,
    pub assignments: Vec<Assignment>,
}

/// `produced` は、この手番の生産の判断を終えた盤面。生産が目当てにしている拠点を読む。
pub(super) fn find(plan: &Plan, produced: &World) -> Targets {
    let times = CaptureTimes::observe(plan);
    let sites = ProductionRange::observe(plan);
    let production = produced
        .get_resource::<ProductionTraceDiagnostics>()
        .and_then(|traces| traces.plan_for_turn(plan.player, plan.turn));
    Targets {
        captures: key_captures(plan, &times, &sites, production),
        defenses: key_defenses(plan, &sites),
        assignments: assignments(plan),
    }
}

/// 特に重要な、取る拠点。V4 が占領役を向かわせている拠点から選ぶ。
///
/// 順は V4 が占領役を割り当てるときと同じく、敵の生産拠点、自軍の首都の近くの生産拠点を先にする。
/// 残りは収入の差が大きく開く順。同じ重さなら、敵が乗っていない拠点、敵の首都に近い拠点を先にする。
/// V4 は敵が乗っている拠点を、この手番の占領からは外す。だが重要な拠点なら倒してでも取りたいので、
/// ここでは外さず、乗っている敵を添える。
fn key_captures(
    plan: &Plan,
    times: &CaptureTimes,
    sites: &ProductionRange,
    production: Option<&ProductionPlanTrace>,
) -> Vec<CaptureTarget> {
    let sent: BTreeSet<_> = squads(plan)
        .filter(|squad| members(squad).any(|unit| can_capture(plan, unit)))
        .filter_map(|squad| squad.plan.target)
        .filter(|at| plan.can_be_taken(*at))
        .map(|at| (at.y, at.x))
        .collect();
    let mut chosen: Vec<GridPosition> = if sent.is_empty() {
        // まだ占領役がいない。作戦と生産が目当てにしている拠点を、V4 の優先順のまま使う
        aimed_captures(plan, production)
    } else {
        let mut sent: Vec<_> = sent
            .iter()
            .map(|(y, x)| GridPosition { x: *x, y: *y })
            .collect();
        sent.sort_by_cached_key(|at| {
            let rank = Stakes::of(plan, sites, *at).rank();
            let turns = times.own_at(*at).map_or(u32::MAX, |own| own.turns);
            (
                Reverse(rank),
                holder(plan, *at).is_some(),
                sites.distance_to_enemy(plan, *at),
                turns,
                (at.y, at.x),
            )
        });
        sent
    };
    chosen.truncate(SHOWN);
    chosen
        .into_iter()
        .filter_map(|at| capture_target(plan, times, sites, at))
        .collect()
}

/// 特に重要な、守る拠点。V4 が、敵の占領役が次に取りに来ると見ている拠点から選ぶ。
fn key_defenses(plan: &Plan, sites: &ProductionRange) -> Vec<DefenseTarget> {
    let mut found: Vec<(ThreatenedProperty, usize)> = Vec::new();
    for threat in home_defense::threatened_properties(plan.world, plan.player) {
        // 早い順に並んでいるので、最初の 1 体が、いちばん早く占領を終える
        match found
            .iter_mut()
            .find(|(first, _)| first.property == threat.property)
        {
            Some((_, attackers)) => *attackers += 1,
            None => found.push((threat, 1)),
        }
    }
    found.retain(|(threat, _)| threat.turns <= NEAR);
    found.sort_by_key(|(threat, _)| {
        let stakes = Stakes::of(plan, sites, threat.property);
        let at = threat.property;
        (Reverse(stakes.rank()), threat.turns, at.y, at.x)
    });
    found.truncate(SHOWN);
    found
        .into_iter()
        .filter_map(|(threat, attackers)| defense_target(plan, sites, &threat, attackers))
        .collect()
}

/// 拠点に乗っている敵の部隊。
fn holder(plan: &Plan, at: GridPosition) -> Option<Holder> {
    let unit = plan
        .world
        .iter_entities()
        .filter(|unit| !unit.contains::<Transporting>())
        .filter(|unit| unit.get::<GridPosition>() == Some(&at))
        .find(|unit| {
            unit.get::<Faction>()
                .is_some_and(|side| side.0 != plan.player)
        })?;
    Some(Holder {
        unit: UnitKey(unit.id()),
        unit_type: UnitTypeKey(unit.get::<UnitStats>()?.unit_type),
    })
}

fn can_capture(plan: &Plan, unit: Entity) -> bool {
    plan.world
        .get::<UnitStats>(unit)
        .is_some_and(|stats| stats.can_capture)
}

/// V4 が拠点へ向かわせている部隊。部隊の位置（行・列）の順。
fn assignments(plan: &Plan) -> Vec<Assignment> {
    let targets: BTreeSet<_> = squads(plan)
        .filter_map(|squad| squad.plan.target)
        .chain(
            home_defense::assignments(plan.world, plan.player)
                .into_iter()
                .map(|(at, _)| at),
        )
        .filter(|at| plan.property(*at).is_some())
        .map(|at| (at.y, at.x))
        .collect();
    targets
        .into_iter()
        .map(|(y, x)| GridPosition { x, y })
        .flat_map(|at| {
            assigned_units(plan, at, |_| true)
                .into_iter()
                .map(move |unit| Assignment {
                    unit: unit.unit,
                    at: at.into(),
                    role: unit.role,
                })
        })
        .collect()
}

/// 拠点の持ち主が自軍と敵の間で変わると、戦局の何が動くか。
struct Stakes {
    /// 勝敗が決まる
    decides: bool,
    /// 敵が部隊を作れる施設の増減。中立の拠点なら、敵に取られたときに増える分
    enemy_site: Option<SiteChange>,
    /// 自軍が部隊を作れる施設の増減
    own_site: Option<SiteChange>,
    /// 1 手番の収入
    income: u32,
    /// 今の持ち主がいるか。いれば、収入は持ち主の側でも変わる
    owned: bool,
}

/// 部隊を作れる施設が 1 つ増える、または減ること。
struct SiteChange {
    /// 今の数
    count: usize,
    /// これがその軍の最初（最後）の 1 か所になる種類の、作れる部隊
    only_for: Option<&'static str>,
}

impl Stakes {
    fn of(plan: &Plan, sites: &ProductionRange, at: GridPosition) -> Self {
        let property = plan.property(at);
        let owner = property.and_then(|property| property.owner_id);
        Self {
            decides: owner.is_some()
                && property.is_some_and(|property| property.terrain == Terrain::Capital),
            enemy_site: sites.change(plan, false, at),
            own_site: sites.change(plan, true, at),
            income: property.map_or(0, |property| income(plan, property)),
            owned: owner.is_some(),
        }
    }

    /// 大きいほど戦局が大きく動く。V4 が占領役を割り当てる段の順に、敵の生産、自軍の生産、収入。
    fn rank(&self) -> (bool, bool, bool, bool, u32) {
        let unlocks = |site: &Option<SiteChange>| {
            site.as_ref()
                .is_some_and(|change| change.only_for.is_some())
        };
        (
            self.decides,
            unlocks(&self.enemy_site) || unlocks(&self.own_site),
            self.enemy_site.is_some(),
            self.own_site.is_some(),
            self.income * if self.owned { 2 } else { 1 },
        )
    }

    /// 自軍が取ると、何が有利になるか。
    fn gains(&self) -> Vec<String> {
        if self.decides {
            return vec!["占領すると勝ちになります".to_owned()];
        }
        let mut lines = Vec::new();
        if let Some(SiteChange { count, only_for }) = &self.enemy_site {
            lines.push(match (self.owned, only_for) {
                (true, Some(units)) => format!("敵が{units}を作れなくなります"),
                (true, None) => {
                    format!("敵の生産施設が {count} から {} に減ります", count - 1)
                }
                (false, Some(units)) => {
                    format!("敵が{units}を作れるようになるのを防げます")
                }
                (false, None) => "敵の生産施設が増えるのを防げます".to_owned(),
            });
        }
        if let Some(SiteChange { count, only_for }) = &self.own_site {
            lines.push(match only_for {
                Some(units) => format!("{units}を作れるようになります"),
                None => format!("自軍の生産施設が {count} から {} に増えます", count + 1),
            });
        }
        if self.income > 0 {
            lines.push(if self.owned {
                format!(
                    "収入が {0} 増え、敵の収入が {0} 減ります",
                    gold(self.income)
                )
            } else {
                format!("収入が {} 増えます", gold(self.income))
            });
        }
        lines
    }

    /// 敵に取られると、何が不利になるか。
    fn losses(&self) -> Vec<String> {
        if self.decides {
            return vec!["取られると負けになります".to_owned()];
        }
        let mut lines = Vec::new();
        if let Some(SiteChange { count, only_for }) = &self.own_site {
            lines.push(match only_for {
                Some(units) => format!("{units}を作れなくなります"),
                None => format!("自軍の生産施設が {count} から {} に減ります", count - 1),
            });
        }
        if self.enemy_site.is_some() {
            lines.push("敵の生産施設が増えます".to_owned());
        }
        if self.income > 0 {
            lines.push(format!(
                "収入が {0} 減り、敵の収入が {0} 増えます",
                gold(self.income)
            ));
        }
        lines
    }
}

/// 金額を、3 桁ごとに区切って書く。
fn gold(amount: u32) -> String {
    let digits = amount.to_string();
    let mut text = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text + "G"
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

    /// 拠点 `at` が `own` の側のものになる（でなくなる）ときの、その側の施設の増減。
    /// その側の首都から遠く、持っていても部隊を作れなければ None。
    fn change(&self, plan: &Plan, own: bool, at: GridPosition) -> Option<SiteChange> {
        let capitals = if own {
            &self.own_capitals
        } else {
            &self.enemy_capitals
        };
        let terrain = plan
            .property(at)
            .filter(|property| Self::covers(plan, capitals, at, property))?
            .terrain;
        let held: Vec<Terrain> = plan
            .properties
            .iter()
            .filter(|(_, property)| {
                property
                    .owner_id
                    .is_some_and(|owner| (owner == plan.player) == own)
            })
            .filter(|((y, x), property)| {
                Self::covers(plan, capitals, GridPosition { x: *x, y: *y }, property)
            })
            .map(|(_, property)| property.terrain)
            .collect();
        let owned = plan
            .property(at)
            .and_then(|property| property.owner_id)
            .is_some_and(|owner| (owner == plan.player) == own);
        // 今持っていればそれが最後の 1 か所、持っていなければ最初の 1 か所か
        let same = held.iter().filter(|kind| **kind == terrain).count();
        let is_only = same == usize::from(owned);
        Some(SiteChange {
            count: held.len(),
            only_for: match terrain {
                Terrain::Airport if is_only => Some("航空機"),
                Terrain::Port if is_only => Some("艦船"),
                _ => None,
            },
        })
    }

    /// 敵の首都までの距離。首都がなければ 0。
    fn distance_to_enemy(&self, plan: &Plan, at: GridPosition) -> u32 {
        let map = plan.world.resource::<Map>();
        self.enemy_capitals
            .iter()
            .map(|capital| map.distance(at.x, at.y, capital.x, capital.y))
            .min()
            .unwrap_or(0)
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

/// 占領役がいないうちに、作戦と生産が目当てにしている拠点。島ごとの作戦の目標（V4 の優先順）、
/// 生産だけが目当てにしている拠点、敵の首都の順。
fn aimed_captures(plan: &Plan, production: Option<&ProductionPlanTrace>) -> Vec<GridPosition> {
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

fn capture_target(
    plan: &Plan,
    times: &CaptureTimes,
    sites: &ProductionRange,
    at: GridPosition,
) -> Option<CaptureTarget> {
    let property = plan.property(at)?;
    Some(CaptureTarget {
        at: at.into(),
        terrain: property.terrain.as_str(),
        owner: property.owner_id.map(|owner| owner.0),
        operation: plan.operation_at(at).map(|op| op.id.0),
        reasons: Stakes::of(plan, sites, at).gains(),
        held_by: holder(plan, at),
        income: income(plan, property),
        units: assigned_units(plan, at, |_| true),
        own: times.own_at(at).map(CaptureTime::from),
        enemy: times.enemy_at(at).map(CaptureTime::from),
    })
}

fn defense_target(
    plan: &Plan,
    sites: &ProductionRange,
    threat: &ThreatenedProperty,
    attackers: usize,
) -> Option<DefenseTarget> {
    let at = threat.property;
    let property = plan.property(at)?;
    Some(DefenseTarget {
        at: at.into(),
        terrain: property.terrain.as_str(),
        operation: plan.operation_at(at).map(|op| op.id.0),
        reasons: Stakes::of(plan, sites, at).losses(),
        // 占領の分隊は、取り終えた拠点を目標に持ったままのことがある
        units: assigned_units(plan, at, fights),
        enemy: CaptureTime {
            turns: threat.turns,
            unit: UnitKey(threat.enemy),
        },
        attackers,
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

#[cfg(test)]
mod tests {
    use super::gold;

    #[test]
    fn gold_is_grouped_by_three_digits() {
        for (amount, text) in [
            (0, "0G"),
            (500, "500G"),
            (4000, "4,000G"),
            (1234567, "1,234,567G"),
        ] {
            assert_eq!(gold(amount), text);
        }
    }
}
