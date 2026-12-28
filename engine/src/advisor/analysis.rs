//! 盤面分析。手番の軍から見た今の形勢、次の敵手番の危険、この手番の好機をまとめる。
//!
//! 手番全体のおすすめとは別に、危険な部隊が退避できるマスも調べる。

use std::cmp::Reverse;

use bevy_ecs::prelude::*;
use serde::Serialize;

use super::compare::MoveList;
use super::facts::{CombatFacts, HpChange, KillChance, capture_facts, combat_facts, facts};
use super::moves::{Cell, ProposedMove, UnitKey, validate};
use super::{BoardVersion, MoveId};
use crate::ai::eval::{BoardMetrics, compute_objective_metrics, evaluate_board_with_metrics};
use crate::ai::v4::home_defense::threatened_properties;
use crate::ai::v4::threat_forecast::{after_relocations, forecast};
use crate::collections::{HashMap, HashSet};
use crate::components::{
    ActionCompleted, Faction, GridPosition, HasMoved, Health, PlayerId, Property, Transporting,
    UnitStats,
};
use crate::resources::{CombatLedger, Map, Players};
use crate::session::active_player;
use crate::systems::{combat, movement};

/// 占領される危険のある拠点として挙げる、占領完了までの手番数の上限。
const CAPTURE_HORIZON: u32 = 5;

/// 予測と評価点の前提。画面と LLM の両方に伝える。
const ASSUMPTIONS: [&str; 3] = [
    "危険は、今の盤面のまま手番を終えた場合の予測です",
    "敵 1 部隊の攻撃は、1 手番に 1 回として割り当てています",
    "V4 の評価点は勝率ではありません",
];

/// 1 つの軍の形勢。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct SideStanding {
    pub player: u32,
    /// 1 手番の収入
    pub income: i32,
    pub properties: i32,
    /// 部隊の費用 × HP の合計（G）。搭載中の部隊も含む
    pub army_value: u32,
    /// 支配しているマスの数
    pub zoc_area: i32,
    /// 開始からの与損害と被損害（G）
    pub value_dealt: i64,
    pub value_received: i64,
}

/// 次の敵手番に攻撃が届く自軍部隊。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct UnitThreatView {
    pub unit: UnitKey,
    pub at: Cell,
    pub attackers: Vec<UnitKey>,
    /// この部隊だけを狙った場合に、倒すのに必要な最小の敵の数。全員でも倒せなければ None
    pub attackers_to_kill: Option<u32>,
    /// 一番痛い 1 発を受けたときの HP
    pub hardest_hit: HpChange,
    /// 敵を全軍に割り当てたとき、倒されそうか
    pub predicted_loss: bool,
}

/// 次の敵手番に攻撃が届くマスと、届く敵の数。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
pub struct ThreatCell {
    pub x: usize,
    pub y: usize,
    pub attackers: u32,
}

/// 占領されそうな自軍の拠点。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct PropertyThreatView {
    pub at: Cell,
    pub terrain: &'static str,
    /// いちばん早く占領を終える敵
    pub by: UnitKey,
    /// 占領完了までの手番数。次の敵手番を 1 と数える
    pub turns: u32,
}

/// この手番に撃破しうる攻撃か、できる占領。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Opportunity {
    #[serde(rename = "move")]
    pub mv: ProposedMove,
    pub label: String,
    /// 撃破の見込み。占領は None
    pub kill: Option<KillChance>,
}

/// 単独で移動して待機すると、次の敵手番の攻撃が届かなくなる手。
#[derive(Clone, Debug, Serialize)]
pub struct Retreat {
    pub move_id: MoveId,
    #[serde(rename = "move")]
    pub mv: ProposedMove,
    pub label: String,
}

/// 手番の軍から見た盤面の分析。
#[derive(Clone, Debug, Serialize)]
pub struct BoardAnalysis {
    pub own: SideStanding,
    pub enemy: SideStanding,
    /// V4 の評価点と内訳。勝率ではない
    pub v4_score: BoardMetrics,
    /// 危険の大きい順
    pub unit_threats: Vec<UnitThreatView>,
    pub retreats: Vec<Retreat>,
    /// 全退避先に移った配置で新たに倒されそうな味方。移動経路の組み合わせは未検証。
    pub new_losses_after_retreats: Vec<UnitKey>,
    pub threat_cells: Vec<ThreatCell>,
    pub property_threats: Vec<PropertyThreatView>,
    /// 敵ごとに、いちばんよい攻撃
    pub kills: Vec<Opportunity>,
    /// 拠点ごとに、いちばん早く終わる占領
    pub captures: Vec<Opportunity>,
    pub assumptions: Vec<&'static str>,
}

/// 控えの盤面を分析する。手番の軍と相手がいなければ None。
pub(super) fn analyze(
    world: &mut World,
    moves: &mut MoveList,
    version: BoardVersion,
) -> Option<BoardAnalysis> {
    let own = active_player(world)?;
    let enemy = world
        .get_resource::<Players>()?
        .0
        .iter()
        .map(|player| player.id)
        .find(|id| *id != own)?;
    let threats = forecast(world, own, None);
    let mut unit_threats: Vec<_> = threats
        .units
        .into_iter()
        .filter_map(|threat| {
            let at = *world.get::<GridPosition>(threat.unit)?;
            let hp = world.get::<Health>(threat.unit)?.current;
            let cost = world.get::<UnitStats>(threat.unit)?.cost;
            let view = UnitThreatView {
                unit: UnitKey(threat.unit),
                at: at.into(),
                attackers: threat.attackers.into_iter().map(UnitKey).collect(),
                attackers_to_kill: threat.attackers_to_kill,
                hardest_hit: HpChange::after_hit(hp, Some(threat.hardest_hit)),
                predicted_loss: threat.predicted_loss,
            };
            Some((cost, view))
        })
        .collect();
    unit_threats.sort_by_key(|(cost, view)| {
        (
            !view.predicted_loss,
            view.attackers_to_kill.unwrap_or(u32::MAX),
            Reverse(*cost),
            (view.at.y, view.at.x),
        )
    });
    let unit_threats: Vec<_> = unit_threats.into_iter().map(|(_, view)| view).collect();
    let (retreats, new_losses_after_retreats) =
        retreats(world, own, &unit_threats, &threats.cells, moves, version);
    let (kills, captures) = opportunities(world, own);
    Some(BoardAnalysis {
        own: standing(world, own),
        enemy: standing(world, enemy),
        v4_score: evaluate_board_with_metrics(world, own, None),
        unit_threats,
        retreats,
        new_losses_after_retreats,
        threat_cells: threats
            .cells
            .into_iter()
            .map(|(at, attackers)| ThreatCell {
                x: at.x,
                y: at.y,
                attackers,
            })
            .collect(),
        property_threats: property_threats(world, own),
        kills,
        captures,
        assumptions: ASSUMPTIONS.to_vec(),
    })
}

/// 現在の攻撃範囲外にある移動先を、選択肢の少ない部隊から割り当てる。
/// 個別の手に加え、退避後の配置でも攻撃が届かないことを確かめる。
fn retreats(
    world: &mut World,
    own: PlayerId,
    threats: &[UnitThreatView],
    cells: &[(GridPosition, u32)],
    moves: &mut MoveList,
    version: BoardVersion,
) -> (Vec<Retreat>, Vec<UnitKey>) {
    let mut unavailable: HashSet<_> = cells.iter().map(|(at, _)| (at.x, at.y)).collect();
    unavailable.extend(
        world
            .query_filtered::<&GridPosition, (With<Faction>, Without<Transporting>)>()
            .iter(world)
            .map(|at| (at.x, at.y)),
    );
    let mut choices = Vec::new();
    for threat in threats.iter().filter(|t| t.predicted_loss) {
        let unit = threat.unit.0;
        if world.get::<ActionCompleted>(unit).is_none_or(|done| done.0) {
            continue;
        }
        let mut tiles: Vec<_> = movement::reachable_tiles_for(world, unit)
            .into_iter()
            .filter(|at| !unavailable.contains(at))
            .collect();
        let map = world.resource::<Map>();
        let from = threat.at;
        tiles.sort_unstable_by_key(|&(x, y)| (map.distance(from.x, from.y, x, y), y, x));
        choices.push((threat.unit, tiles));
    }
    choices.sort_by_key(|(_, tiles)| tiles.len());
    let mut positions = HashMap::default();
    // 一度危険と分かった移動先は再利用しない。各マスの調査は部隊ごとに 1 回まで。
    let mut choices: Vec<_> = choices
        .into_iter()
        .map(|(unit, tiles)| (unit, tiles.into_iter()))
        .collect();
    loop {
        for (unit, tiles) in &mut choices {
            if positions.contains_key(&unit.0) {
                continue;
            }
            for (x, y) in tiles {
                if unavailable.contains(&(x, y)) {
                    continue;
                }
                let mv = ProposedMove::Wait {
                    unit: *unit,
                    to: Cell { x, y },
                };
                if facts(world, &mv)
                    .ok()
                    .and_then(|f| f.exposure)
                    .is_some_and(|e| e.attackers == 0)
                {
                    unavailable.insert((x, y));
                    positions.insert(unit.0, GridPosition { x, y });
                    break;
                }
            }
        }
        if positions.is_empty() {
            return (vec![], vec![]);
        }
        let risks = after_relocations(world, own, &positions);
        let before = positions.len();
        for (unit, _) in &risks {
            positions.remove(unit);
        }
        if positions.len() != before {
            continue;
        }
        let new_losses = risks
            .into_iter()
            .filter(|(unit, lost)| {
                *lost
                    && !threats
                        .iter()
                        .any(|t| t.unit.0 == *unit && t.predicted_loss)
            })
            .map(|(unit, _)| UnitKey(unit))
            .collect();
        let result = choices
            .into_iter()
            .filter_map(|(unit, _)| {
                let to = Cell::from(*positions.get(&unit.0)?);
                let mv = ProposedMove::Wait { unit, to };
                Some(Retreat {
                    move_id: moves.id_of(version, &mv),
                    label: mv.label(world),
                    mv,
                })
            })
            .collect();
        return (result, new_losses);
    }
}

fn standing(world: &mut World, player: PlayerId) -> SideStanding {
    let metrics = compute_objective_metrics(world, player);
    let army_value = world
        .query::<(&Faction, &UnitStats, &Health)>()
        .iter(world)
        .filter(|(faction, ..)| faction.0 == player)
        .map(|(_, stats, health)| stats.cost * health.current / 100)
        .sum();
    let ledger = world
        .get_resource::<CombatLedger>()
        .and_then(|ledger| ledger.records.get(&player));
    SideStanding {
        player: player.0,
        income: metrics.income_per_turn,
        properties: metrics.owned_properties,
        army_value,
        zoc_area: metrics.zoc_area,
        value_dealt: ledger.map_or(0, |record| record.value_dealt),
        value_received: ledger.map_or(0, |record| record.value_received),
    }
}

fn property_threats(world: &World, own: PlayerId) -> Vec<PropertyThreatView> {
    let terrains: HashMap<GridPosition, &'static str> = world
        .iter_entities()
        .filter_map(|e| {
            Some((
                *e.get::<GridPosition>()?,
                e.get::<Property>()?.terrain.as_str(),
            ))
        })
        .collect();
    let mut views: Vec<PropertyThreatView> = Vec::new();
    for threat in threatened_properties(world, own) {
        let at = Cell::from(threat.property);
        // 早い順に並んでいるので、同じ拠点に来る敵は最初の 1 体で代表させる
        if threat.turns > CAPTURE_HORIZON || views.iter().any(|view| view.at == at) {
            continue;
        }
        let Some(terrain) = terrains.get(&threat.property) else {
            continue;
        };
        views.push(PropertyThreatView {
            at,
            terrain,
            by: UnitKey(threat.enemy),
            turns: threat.turns,
        });
    }
    views
}

/// 動ける部隊と、この手番に止まれるマス。
#[derive(Clone, Copy)]
pub(super) struct Stop {
    pub(super) unit: Entity,
    pub(super) at: GridPosition,
    /// 動かずにここにいるか。間接攻撃は、動いた手番には撃てない
    pub(super) still: bool,
}

/// 行動していない部隊が止まれるマスを、すべて挙げる。部隊の位置（行・列）の順。盤面は変えない。
pub(super) fn stops(world: &mut World, own: PlayerId) -> Vec<Stop> {
    // 部隊のいるマス。自分のいるマスのほかには止まれない
    let occupied: HashSet<(usize, usize)> = world
        .query_filtered::<&GridPosition, (With<Faction>, Without<Transporting>)>()
        .iter(world)
        .map(|at| (at.x, at.y))
        .collect();
    let mut units: Vec<(GridPosition, Entity)> = world
        .query_filtered::<
            (Entity, &GridPosition, &Faction, &ActionCompleted),
            (With<UnitStats>, Without<Transporting>),
        >()
        .iter(world)
        .filter(|(_, _, faction, done)| faction.0 == own && !done.0)
        .map(|(entity, at, ..)| (*at, entity))
        .collect();
    // 同じよさの手は、部隊の位置（行・列）が先のものを選ぶ
    units.sort_unstable_by_key(|(at, _)| (at.y, at.x));

    let mut stops = Vec::new();
    for (from, unit) in units {
        let has_moved = world.get::<HasMoved>(unit).is_some_and(|m| m.0);
        for (x, y) in movement::reachable_tiles_for(world, unit) {
            let at = GridPosition { x, y };
            if at == from || !occupied.contains(&(x, y)) {
                stops.push(Stop {
                    unit,
                    at,
                    still: !has_moved && at == from,
                });
            }
        }
    }
    stops
}

/// この手番に撃破しうる攻撃（敵ごとに 1 手）と、できる占領（拠点ごとに 1 手）。
fn opportunities(world: &mut World, own: PlayerId) -> (Vec<Opportunity>, Vec<Opportunity>) {
    let capturable: HashSet<(usize, usize)> = world
        .query::<(&GridPosition, &Property)>()
        .iter(world)
        .filter(|(_, p)| p.owner_id != Some(own) && p.max_capture_points > 0)
        .map(|(at, _)| (at.x, at.y))
        .collect();

    let mut kills: HashMap<Entity, (KillKey, ProposedMove)> = HashMap::default();
    let mut captures: HashMap<(usize, usize), (u32, ProposedMove)> = HashMap::default();
    for Stop { unit, at, still } in stops(world, own) {
        let to = Cell::from(at);
        for target in combat::get_attackable_targets_at(world, unit, at, still) {
            let Some(combat) = combat_facts(world, unit, to, target) else {
                continue;
            };
            if combat.kill == KillChance::Impossible {
                continue;
            }
            let key = kill_key(&combat);
            if kills.get(&target).is_none_or(|(best, _)| key > *best) {
                let mv = ProposedMove::Attack {
                    unit: UnitKey(unit),
                    to,
                    target: UnitKey(target),
                };
                kills.insert(target, (key, mv));
            }
        }
        let can_capture = world
            .get::<UnitStats>(unit)
            .is_some_and(|stats| stats.can_capture);
        if can_capture
            && capturable.contains(&(at.x, at.y))
            && let Some(capture) = capture_facts(world, unit, to)
        {
            let turns = capture.turns_to_complete;
            if captures
                .get(&(at.y, at.x))
                .is_none_or(|(best, _)| turns < *best)
            {
                let unit = UnitKey(unit);
                captures.insert((at.y, at.x), (turns, ProposedMove::Capture { unit, to }));
            }
        }
    }

    let mut kills: Vec<_> = kills
        .into_iter()
        .map(|(target, (key, mv))| {
            let at = world.get::<GridPosition>(target).map(|p| (p.y, p.x));
            ((Reverse(key), at), mv, key.0)
        })
        .collect();
    kills.sort_unstable_by_key(|(order, ..)| *order);
    let mut captures: Vec<_> = captures
        .into_iter()
        .map(|(at, (turns, mv))| ((turns, at), mv))
        .collect();
    captures.sort_unstable_by_key(|(order, _)| *order);

    let mut describe = |mv: ProposedMove, kill: Option<KillChance>| {
        validate(world, &mv).ok()?;
        Some(Opportunity {
            label: mv.label(world),
            mv,
            kill,
        })
    };
    let kills = kills
        .into_iter()
        .filter_map(|(_, mv, certain)| {
            let chance = if certain {
                KillChance::Certain
            } else {
                KillChance::Possible
            };
            describe(mv, Some(chance))
        })
        .collect();
    let captures = captures
        .into_iter()
        .filter_map(|(_, mv)| describe(mv, None))
        .collect();
    (kills, captures)
}

/// 攻撃のよさ（確定撃破か、与える損害、受ける損害の少なさ）。
type KillKey = (bool, u32, Reverse<u32>);

fn kill_key(combat: &CombatFacts) -> KillKey {
    (
        combat.kill == KillChance::Certain,
        combat.dealt_value,
        Reverse(combat.received_value),
    )
}
