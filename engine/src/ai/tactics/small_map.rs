//! 小規模マップV4の行動選択。
//!
//! [`super::v2`] と同じく「盤面 → unit → 移動先 → 評価 → 選択」で組み立て、
//! 小規模マップの作戦が要求する契約を加える。
//! - 首都ルートDAG: 進軍役はDAGのセル列に沿って前進し、回復中は通常の回復探索へ戻る
//! - 占領契約: 専任占領役は割当物件へ近づく移動と、その上での占領を優先する
//! - 自軍生産口: 健全なunitは工場上で手番を終えず、全枠閉塞時は1体を押し出す
//! - 敵生産口の占位: 敵の補充依存度に応じて、生存できる占位を評価する
//! - 間接部隊: 前衛の射点へ追随し、その場で撃てるなら移動より射撃を優先する
//!
//! Squad executorが選んだmember集合（`permitted`）だけを採点し、戦略目標を新たに発明しない。

use super::approach::{ApproachDistances, nearest_approach_bonus, with_turn_distances};
use super::board::{SquadRoles, TacticalBoard, movable_units_and_occupancy};
use super::scoring::{
    BestAction, CAPTURE_SCORE, OverrideRule, Rank, RankedCommand, SUPPLY_BATTERY_HOLD_BONUS,
    ScoredCommand, assess_attack, assess_merge, attack_serves_campaign, capture_or_hunt_score,
    empty_transport_return_score, frontline_threat_terrain_score, is_active_supply_battery_at,
    rank_keys, repair_site_at, solo_enemy_approach_score, squad_target_approach_score,
    stranded_infantry_score, terrain_defense_bonus, unit_terrain_defense_bonus,
    v3_positioning_score, wait_recovery_score,
};
use super::unit::UnitState;
use crate::ai::command::AiCommand;
use crate::ai::comparison::{Choice, Comparison, Relation, Subject};
use crate::ai::context::tactical::has_capturable_property_at;
use crate::ai::tactics::blockade::{BlockadeTile, EnemyProductionBlockade};
use crate::ai::tactics::campaign::CampaignActionContext;
use crate::ai::tactics::campaign::campaign_action_context;
use crate::ai::tactics::campaign::campaign_mission_allows_capture;
use crate::ai::tactics::campaign::campaign_position_is_on_target_island;
use crate::ai::tactics::candidates::air_move_preserves_return_fuel;
use crate::ai::tactics::scoring::ActionPriority;
use crate::ai::tactics::small_map::squad_executor::coordinated_support_destination;
use crate::components::EntityId;

use crate::ai::squad::{MissionType, SquadManager};
use crate::ai::strategy_profile::{V4StrategyProfile, current_profile};
use crate::ai::turn_distance::TurnDistance;
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, Health, PlayerId};
use crate::resources::Terrain;
use crate::systems::OccupantInfo;
use crate::systems::action::TacticalActionTargets;
use crate::systems::movement::calculate_reachable_tiles;
use crate::systems::production::is_within_production_range;
use bevy_ecs::prelude::*;
use std::collections::BTreeSet;

/// Squad executorから渡されたmember集合（Noneなら全unit）から最良の1手を選び、
/// 評価内訳をEventで通知する。
#[cfg(test)]
pub(crate) fn decide_action(
    world: &mut World,
    player_id: PlayerId,
    skip_entities: &HashSet<Entity>,
    permitted: Option<&HashSet<Entity>>,
) -> Option<(Entity, AiCommand)> {
    let batch = evaluate_actions(world, player_id, skip_entities, permitted);
    let mut best = None;
    for (index, action) in batch.actions.iter().enumerate() {
        if best.is_none_or(|previous: usize| action.rank > batch.actions[previous].rank) {
            best = Some(index);
        }
    }
    best.map(|index| batch.choose(world, index))
}

/// 未確定の部隊行動。命令は現在の盤面で合法な既存評価の最良手だけを保持する。
struct EvaluatedAction {
    pub entity: Entity,
    pub origin: GridPosition,
    pub command: AiCommand,
    pub rank: Rank,
    pub movement: Option<execution_order::MovementIntent>,
    /// 採点の上位の手。候補一覧を作るときと、判断の記録中だけ入る
    pub top: Vec<ScoredCommand>,
    /// `command` を採点の後で替えた規則
    pub rule: Option<OverrideRule>,
}

impl EvaluatedAction {
    /// 実際に出す手。内訳は、採点のとおりの手にだけある。
    fn choice(&self) -> Choice {
        match self.top.first() {
            Some(first) if self.rule.is_none() => first.choice(self.entity),
            _ => Choice::new(
                Subject::Unit(self.entity, self.command.clone()),
                rank_keys(self.rank),
            ),
        }
    }
}

/// 同じ盤面を使って一度だけ評価した候補群。通知は最終選択時にだけ発行する。
struct EvaluatedActions {
    pub actions: Vec<EvaluatedAction>,
    pub board: TacticalBoard,
}

impl EvaluatedActions {
    /// 動かす部隊を選んだときの比較。`order` は順位の高い順、`selected` は動かす部隊。
    ///
    /// 1 位は、規則で替える前の、順位が最も高い手。順位と違う部隊を動かしたときの規則は `rule`。
    fn comparison(
        &self,
        order: &[usize],
        selected: usize,
        rule: Option<OverrideRule>,
    ) -> Option<Comparison> {
        let leader = &self.actions[*order.first()?];
        let first = match leader.top.first() {
            Some(first) => first.choice(leader.entity),
            None => leader.choice(),
        };
        let same_unit = leader.top.get(1).map(|other| other.choice(leader.entity));
        // 順位と違う部隊を動かしたときは、その部隊の手を次点に示す
        let other_unit = if rule.is_some() {
            Some(selected)
        } else {
            order.get(1).copied()
        };
        Some(Comparison {
            first,
            others: [
                (Relation::SameUnit, same_unit),
                (
                    Relation::OtherUnit,
                    other_unit.map(|index| self.actions[index].choice()),
                ),
            ]
            .into_iter()
            .filter_map(|(relation, choice)| Some((relation, choice?)))
            .collect(),
            tie: "同じ部隊なら先に調べた手、別の部隊なら敵の首都に近い方を選びます",
            rule: rule.or(leader.rule).map(OverrideRule::description),
            need: None,
        })
    }

    #[cfg(test)]
    pub fn choose(self, world: &mut World, index: usize) -> (Entity, AiCommand) {
        let (entity, command, _) = self.choose_ranked(world, index);
        (entity, command)
    }

    /// [`Self::choose`] と同じ選択に、選ばれた手の優先度を添えて返す。
    pub fn choose_ranked(
        mut self,
        world: &mut World,
        index: usize,
    ) -> (Entity, AiCommand, ActionPriority) {
        let action = self.actions.swap_remove(index);
        crate::ai::decision_record::note_tactics(action.entity, action.rank.0, action.rank.1);
        super::scoring::report_evaluated_action(
            world,
            &self.board,
            action.entity,
            &action.command,
            action.rank.1,
        );
        (action.entity, action.command, action.rank.0)
    }
}

/// 手を選ばず、行動可能な全部隊の上位の手を評価だけする（助言の候補一覧に使う）。
pub(crate) fn rank_actions(
    world: &mut World,
    player_id: PlayerId,
    skip_entities: &HashSet<Entity>,
) -> Vec<RankedCommand> {
    evaluate_actions(world, player_id, skip_entities, None)
        .actions
        .into_iter()
        .flat_map(|action| {
            let entity = action.entity;
            // 後段の規則で選ばれた手は、上位の手に入っていないことがある
            std::iter::once(ScoredCommand {
                rank: action.rank,
                command: action.command,
                parts: Vec::new(),
            })
            .chain(action.top)
            .map(move |scored| RankedCommand { entity, scored })
        })
        .collect()
}

/// 既存の兵種別候補・採点・所属を変えずに、各部隊の最良手を集める。
/// 依存先を調べるための再帰的な採点や、未実行候補の評価イベント送信は行わない。
fn evaluate_actions(
    world: &mut World,
    player_id: PlayerId,
    skip_entities: &HashSet<Entity>,
    permitted: Option<&HashSet<Entity>>,
) -> EvaluatedActions {
    let (movable_units, occupancy) =
        movable_units_and_occupancy(world, player_id, skip_entities, permitted);
    let manager = world
        .get_resource::<SquadManager>()
        .cloned()
        .unwrap_or_default();
    let squads = SquadRoles::for_small_map(world, player_id, manager);
    let tactical = TacticalBoard::observe(world, player_id, occupancy, squads);
    let board = SmallMapBoard::observe(world, tactical);
    let actions = with_turn_distances(world, &board.tactical, |world, distances| {
        if board.is_v4 {
            return key_terrain::evaluate_actions(world, &board, movable_units, distances);
        }
        trace_capture_blocks(world, &board, &movable_units, distances);
        movable_units
            .into_iter()
            .filter_map(|entity| {
                let unit = SmallMapUnit::observe(world, &board, entity, distances)?;
                let mut log = AttackLog {
                    enabled: small_map_trace_enabled(world, player_id),
                    lines: Vec::new(),
                };
                let mut best = best_action_for_unit_logged(world, &board, &unit, distances, &mut log);
                if log.enabled {
                    eprintln!(
                        "SMALL_MAP_TRACE unit={entity:?} type={:?} at=({},{}) hp={} fuel={} tiles={:?} chosen={:?} attacks={:?}",
                        unit.state.stats.unit_type,
                        unit.state.position.x,
                        unit.state.position.y,
                        unit.state.hp,
                        unit.state.fuel,
                        unit.candidate_tiles,
                        best.command().map(|command| (command.clone(), best.rank())),
                        log.lines
                    );
                }
                let top = best.take_top();
                let rule = best.rule();
                let (rank, command) = best.into_inner()?;
                let movement = execution_order::MovementIntent::observe(
                    world, &board, &unit, &command, distances,
                );
                Some(EvaluatedAction {
                    entity,
                    origin: unit.state.position,
                    command,
                    rank,
                    movement,
                    top,
                    rule,
                })
            })
            .collect()
    });
    EvaluatedActions {
        actions,
        board: board.tactical,
    }
}

/// 【診断】占領任務の兵が目標へこの手番に届くか、敵に塞がれているかを記録する
/// （`OPENWARS_TRACE_CAPTURE_BLOCK=1` のときだけ。挙動は変えない）。
/// 塞ぐ敵は、1体だけ盤面から外すと届くようになる敵。
fn trace_capture_blocks(
    world: &World,
    board: &SmallMapBoard,
    movable: &[Entity],
    distances: &mut ApproachDistances,
) {
    if std::env::var("OPENWARS_TRACE_CAPTURE_BLOCK").as_deref() != Ok("1") {
        return;
    }
    let tactical = &board.tactical;
    let turn = world
        .get_resource::<crate::resources::MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    let enemies = tactical
        .action_targets
        .units()
        .iter()
        .filter(|unit| unit.faction != tactical.player_id && !unit.is_transporting)
        .collect::<Vec<_>>();
    let reaches = |occupancy: &HashMap<(usize, usize), OccupantInfo>,
                   state: &UnitState,
                   target: GridPosition| {
        calculate_reachable_tiles(
            &tactical.map,
            occupancy,
            (state.position.x, state.position.y),
            state.stats.movement_type,
            state.stats.max_movement,
            state.fuel,
            tactical.player_id,
            state.stats.unit_type,
            &tactical.registry,
        )
        .contains(&(target.x, target.y))
    };
    for &entity in movable {
        let Some(unit) = SmallMapUnit::observe(world, board, entity, distances) else {
            continue;
        };
        if !unit.state.stats.can_capture || !(unit.is_capture_mission || unit.has_capture_target) {
            continue;
        }
        let Some(target) = unit
            .capture_contract
            .map(|contract| contract.target)
            .or(unit.squad_target)
        else {
            continue;
        };
        let state = &unit.state;
        let owner = tactical
            .properties
            .iter()
            .find(|(position, ..)| *position == target)
            .map(|(_, terrain, owner)| (terrain.as_str().to_string(), owner.map(|p| p.0)));
        let occupant = tactical
            .occupancy
            .get(&(target.x, target.y))
            .map(|occupant| occupant.player_id.0);
        let reach_now = reaches(&tactical.occupancy, state, target);
        let mut own_only = tactical.occupancy.clone();
        own_only.retain(|_, occupant| occupant.player_id == tactical.player_id);
        let reach_without_enemies = reaches(&own_only, state, target);
        let blockers = if !reach_now && reach_without_enemies {
            let mut occupancy = tactical.occupancy.clone();
            enemies
                .iter()
                .filter_map(|enemy| {
                    let tile = (enemy.position.x, enemy.position.y);
                    let removed = occupancy.remove(&tile)?;
                    let opens = reaches(&occupancy, state, target);
                    occupancy.insert(tile, removed);
                    opens.then_some((enemy.entity.id_bits(), tile))
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let turns = distances.turns(&state.stats, state.position, target, 0);
        eprintln!(
            "CAPTURE_BLOCK {}",
            serde_json::json!({
                "turn": turn,
                "player": tactical.player_id.0,
                "unit": entity.id_bits(),
                "at": [state.position.x, state.position.y],
                "hp": state.hp,
                "target": [target.x, target.y],
                "target_property": owner,
                "target_occupant": occupant,
                "reach_now": reach_now,
                "reach_without_enemies": reach_without_enemies,
                "blockers": blockers,
                "turns": turns.turns,
            })
        );
    }
}

/// 小規模マップの行動選択で全unitが共有する盤面の事実。
struct SmallMapBoard {
    tactical: TacticalBoard,
    is_v4: bool,
    /// 小規模マップの作戦プロファイル（盤面サイズとは別に、戦略層が採用したもの）。
    uses_small_map_profile: bool,
    own_production: OwnProductionSites,
    /// 敵生産口の占位。V4限定（V3は対戦評価の基準線として挙動を不変に保つ）。
    blockade: Option<EnemyProductionBlockade>,
    /// 修理滞在中（HP100未満）のunitの位置。回復拠点の空きを判定する。
    repairing_units: Vec<(GridPosition, Entity)>,
}

impl SmallMapBoard {
    fn preserves_return_fuel(&self, state: &UnitState, (x, y): (usize, usize)) -> bool {
        air_move_preserves_return_fuel(
            &self.tactical.map,
            &self.tactical.properties,
            self.tactical.player_id,
            &state.stats,
            state.position,
            GridPosition { x, y },
            state.fuel,
        )
    }

    fn observe(world: &World, tactical: TacticalBoard) -> Self {
        let player_id = tactical.player_id;
        let ai_version = crate::ai::resolve_player_ai_version(world, player_id);
        let funds = world
            .get_resource::<crate::resources::Players>()
            .and_then(|players| players.0.iter().find(|p| p.id == player_id))
            .map_or(0, |p| p.funds);
        let own_production = OwnProductionSites::observe(&tactical, funds);
        let blockade = ai_version
            .uses_enemy_production_blockade()
            .then(|| EnemyProductionBlockade::observe(&tactical));
        let repairing_units = world
            .iter_entities()
            .filter_map(|entity| {
                let position = *entity.get::<GridPosition>()?;
                entity
                    .get::<Health>()
                    .is_some_and(|health| health.current < 100)
                    .then_some((position, entity.id()))
            })
            .collect();
        Self {
            is_v4: ai_version == crate::ai::ai_version::AiVersion::V4,
            uses_small_map_profile: current_profile(world, player_id)
                == V4StrategyProfile::SmallMapExpansion,
            tactical,
            own_production,
            blockade,
            repairing_units,
        }
    }

    /// 小規模マップでは前線から1ターン以上離れる後退を戦線崩壊とみなす（合流判断に使う）。
    fn is_small_map(&self) -> bool {
        let map = &self.tactical.map;
        self.uses_small_map_profile || map.width * map.height <= 200
    }
}

/// 自軍首都の生産可能範囲にある自軍生産施設。
struct OwnProductionSites {
    positions: HashSet<(usize, usize)>,
    /// 全生産施設が自軍unitで埋まっている。各行動後に再評価されるこの契約で1体を押し出し、
    /// 最低1つの後続生産口を回復する（1つでも空きがあれば通常の戦術行動を優先する）。
    gridlocked: bool,
    /// 今ターンに空いている生産枠数（自軍生産施設のうち未占有のもの）。
    free_slots: usize,
    /// 今の資金で最も安い部隊を買えるか（生産は手番の最後なので、資金は手番中に変わらない）。
    can_buy: bool,
    /// 今ターンに購入し得る最大ユニット数（所持金 ÷ 最安ユニット価格）。
    /// 「枠が足りないか」を固定の定数ではなく、資金と価格の需給で判定するための値。
    demand_slots: usize,
    /// 現在の所持資金（生産は手番の最後なので、手番中は変わらない）。
    funds: u32,
}

/// ユニットの最安コスト。全兵種の下限であり、資金から購入可能な最大頭数を導く。
const CHEAPEST_UNIT_COST: u32 = 1_000;

impl OwnProductionSites {
    fn observe(board: &TacticalBoard, funds: u32) -> Self {
        let capitals = board
            .properties
            .iter()
            .filter(|(_, terrain, owner)| {
                *owner == Some(board.player_id) && *terrain == Terrain::Capital
            })
            .map(|(position, ..)| *position)
            .collect::<Vec<_>>();
        let positions = board
            .properties
            .iter()
            .filter(|(position, terrain, owner)| {
                *owner == Some(board.player_id)
                    && board.registry.is_production_facility(terrain.as_str())
                    && is_within_production_range(
                        &capitals,
                        position.x,
                        position.y,
                        board.map.topology,
                    )
            })
            .map(|(position, ..)| (position.x, position.y))
            .collect::<HashSet<_>>();
        let free_slots = positions
            .iter()
            .filter(|position| !board.occupancy.contains_key(position))
            .count();
        let gridlocked = !positions.is_empty() && free_slots == 0;
        Self {
            positions,
            gridlocked,
            free_slots,
            demand_slots: (funds / CHEAPEST_UNIT_COST) as usize,
            can_buy: funds >= CHEAPEST_UNIT_COST,
            funds,
        }
    }

    fn contains(&self, tile: (usize, usize)) -> bool {
        self.positions.contains(&tile)
    }

    /// 今手番の資金で買える頭数に対して生産枠が不足しているか。
    /// 固定の枠数ではなく、資金と単価の需給だけで判定する。
    fn is_supply_short(&self) -> bool {
        self.free_slots < self.demand_slots
    }

    /// 自軍生産口を 1 つ塞いだときの今手番の機会費用（資金 ÷ 解放後の空き枠数）。
    /// 解放しても使う余地がなければ 0 を返す。
    fn slot_opportunity_cost(&self, starts_on_own_production: bool) -> i32 {
        let effective_free = self
            .free_slots
            .saturating_sub(usize::from(!starts_on_own_production));
        if effective_free >= self.demand_slots {
            return 0;
        }
        let slots_if_freed = (effective_free + 1) as u32;
        (self.funds / slots_if_freed).max(CHEAPEST_UNIT_COST) as i32
    }
}

/// 首都ルートDAGからこのunitへの指令。
struct RouteOrders {
    /// `Some(None)` はDAGのControl地域に入ったことを表す（地域外の古いSquad目標へ戻さない）。
    tactical_target: Option<Option<GridPosition>>,
    /// DAGセル列上で、この手番に到達できる次の前進先。
    advance_destination: Option<GridPosition>,
}

/// 専任占領役の割当物件と、現在位置からのターン距離。
#[derive(Clone, Copy)]
struct CaptureContract {
    target: GridPosition,
    turns_before: TurnDistance,
}

/// 行動選択で使う1体のunitの事実（小規模マップの契約を含む）。
struct SmallMapUnit {
    state: UnitState,
    /// 生産計画が契約した初撃の標的。
    deployment_target: Option<Entity>,
    campaign: Option<CampaignActionContext>,
    route: RouteOrders,
    squad_target: Option<GridPosition>,
    /// 一般の敵を探す攻勢任務（占領任務は含まない）。
    has_offensive_mission: bool,
    is_capture_mission: bool,
    capture_contract: Option<CaptureContract>,
    /// 味方の退去後にも、通常と同じ移動候補制約を再利用するための事実。
    has_capture_target: bool,
    is_solo: bool,
    holds_front_battery: bool,
    starts_on_own_production: bool,
    candidate_tiles: Vec<(usize, usize)>,
    /// 現在位置以外に、自軍生産口ではないWait先がある。
    has_non_production_wait_destination: bool,
    /// 自軍生産口ではないセルで手番を終えられる（現在位置を含む）。
    can_end_turn_off_production: bool,
    /// 間接部隊が追随すべき前衛の後方射点。
    support_destination: Option<GridPosition>,
    /// 戦闘不能unitが向かえる回復拠点（修理滞在中の味方がいる拠点を除く）。
    repair_sites: Vec<GridPosition>,
    /// 強制保持（または砲座配置）の行軍中。移動途中の占領に横取りされない。
    is_forced_hold: bool,
}

impl SmallMapUnit {
    /// 必要な状態が欠けているunit、またはcampaign所属に具体Squadが無くDAGの実行区間も
    /// 持たないunit（作戦再構築へ戻す）は、この手番の候補にしない。
    fn observe(
        world: &World,
        board: &SmallMapBoard,
        entity: Entity,
        distances: &mut ApproachDistances,
    ) -> Option<Self> {
        let tactical = &board.tactical;
        let player_id = tactical.player_id;
        let state = UnitState::observe(world, tactical, entity)?;
        let deployment_target = world
            .get_resource::<crate::ai::v4::deployment::V4DeploymentRegistry>()
            .and_then(|registry| registry.attack_target(entity));
        let route_tactical_target =
            crate::ai::v4::capital_route::tactical::capital_route_tactical_target(
                world, player_id, entity,
            );
        // 回復中のDAG Entityは、所属をDAGに残したまま通常の回復探索を使う
        // （古いSquad目標を渡すと、修理ではなく横の拠点へ戻る）。
        let recovering = crate::ai::v4::capital_route::tactical::capital_route_is_recovering(
            world, player_id, entity,
        );
        let campaign =
            match campaign_action_context(world, player_id, entity, &tactical.squads.manager) {
                Ok(context) => context,
                // DAGの実行区間を持つEntityは、DAG自身が一意の行動先を持つので落とさない。
                Err(()) if route_tactical_target.is_some() => None,
                Err(()) => return None,
            };
        let small_map_capture_target =
            small_map_capture_target(world, board, &state, route_tactical_target.flatten());

        // 護衛を待つ占領役は、現在位置での攻撃・占領・Waitだけを残し、単独前進しない。
        let waits_for_escort = small_map_capture_target.is_none()
            && campaign.as_ref().is_some_and(|context| {
                context.mission_type == MissionType::Capture && !context.departure_authorized
            });
        let reachable = if waits_for_escort {
            std::iter::once((state.position.x, state.position.y)).collect()
        } else {
            calculate_reachable_tiles(
                &tactical.map,
                &tactical.occupancy,
                (state.position.x, state.position.y),
                state.stats.movement_type,
                state.stats.max_movement,
                state.fuel,
                player_id,
                state.stats.unit_type,
                &tactical.registry,
            )
        };
        let route = RouteOrders {
            tactical_target: route_tactical_target,
            advance_destination:
                crate::ai::v4::capital_route::tactical::capital_route_advance_destination(
                    world, player_id, entity, &reachable,
                ),
        };
        let starts_on_own_production = board
            .own_production
            .contains((state.position.x, state.position.y));
        let holds_front_battery = board.is_v4
            && starts_on_own_production
            && crate::ai::v4::capture_completion::holds_front_battery(
                world,
                player_id,
                state.position,
                &state.stats,
            );
        let mut candidate_tiles = candidate_tiles(
            world,
            board,
            &state,
            &route,
            small_map_capture_target.is_some(),
            starts_on_own_production && !holds_front_battery,
            deployment_target,
            &reachable,
        );
        // 攻撃・待機や生産拠点からの退避を評価する前に、帰投燃料を残さない候補を落とす。
        candidate_tiles.retain(|&tile| board.preserves_return_fuel(&state, tile));
        let (has_non_production_wait_destination, can_end_turn_off_production) =
            production_exits(board, &state, &candidate_tiles);

        let squad_target = if recovering {
            None
        } else {
            route_tactical_target
                .flatten()
                .or(tactical.squads.target(entity))
        };
        let squad_mission = tactical.squads.mission(entity);
        let is_capture_mission = campaign
            .as_ref()
            .is_some_and(|context| context.mission_type == MissionType::Capture)
            || squad_mission == Some(&MissionType::Capture);
        // Captureは面制圧パッケージの後続工程であり、一般の敵を探す攻勢任務ではない。
        // 目標物件を直接塞ぐ敵だけは、攻撃の優先度で戦略標的として扱う。
        let has_offensive_mission = !recovering
            && !is_capture_mission
            && (route_tactical_target.is_some()
                || squad_mission.is_some_and(|mission| {
                    matches!(
                        mission,
                        MissionType::Attack | MissionType::Capture | MissionType::Transport
                    )
                }));
        let capture_contract = is_capture_mission
            .then_some(squad_target)
            .flatten()
            .map(|target| CaptureContract {
                target,
                turns_before: distances.turns(&state.stats, state.position, target, 0),
            });
        let is_solo = recovering
            || (tactical.squads.is_solo_fallback(entity) && route_tactical_target.is_none())
            || squad_target.is_none();
        let support_destination =
            (board.is_v4 && state.stats.min_range > 1 && !state.combat_ineffective)
                .then(|| {
                    // すでに前線を射程に収める有効な補給砲座都市に布陣している間は、
                    // 補給と地形防御30%を捨ててまで非補給タイルへ追随前進しない。
                    if is_active_supply_battery_at(tactical, &state, state.position) {
                        return None;
                    }
                    // 現在位置で既に誰かの敵を射程に収めている、または自軍生産施設から出る際に
                    // 1手で有効な補給砲座都市へ入れるなら、前方の道路への追随移動で上書きしない。
                    let can_reach_supply_battery = candidate_tiles.iter().any(|&(x, y)| {
                        let pos = GridPosition { x, y };
                        pos != state.position
                            && !tactical.occupancy.contains_key(&(x, y))
                            && is_active_supply_battery_at(tactical, &state, pos)
                    });
                    if can_reach_supply_battery {
                        return None;
                    }
                    coordinated_support_destination(
                        world,
                        player_id,
                        entity,
                        &state.stats,
                        state.position,
                        squad_target,
                        &candidate_tiles,
                        &tactical.occupancy,
                        &tactical.squads.manager,
                        &tactical.action_targets,
                        &tactical.map,
                        &tactical.registry,
                        &tactical.damage_chart,
                    )
                })
                .flatten();
        // 生産の枠が足りない手番は、修理先から自軍の生産施設を外す（首都から生産できる距離の外の都市で
        // 修理するか、合流する）
        let spare_production = board.own_production.free_slots < board.own_production.demand_slots;
        let repair_sites = if state.combat_ineffective {
            // 健全な味方なら移動して道を譲れるが、既に他の損耗unitが修理滞在中の拠点は
            // 回復を受け入れられない。
            tactical
                .own_repair_sites(&state.stats)
                .filter(|site| {
                    !board
                        .repairing_units
                        .iter()
                        .any(|(position, other)| position == site && *other != entity)
                })
                .filter(|site| {
                    !(spare_production && board.own_production.contains((site.x, site.y)))
                })
                .collect()
        } else {
            Vec::new()
        };
        Some(Self {
            state,
            deployment_target,
            campaign,
            route,
            squad_target,
            has_offensive_mission,
            is_capture_mission,
            capture_contract,
            has_capture_target: small_map_capture_target.is_some(),
            is_solo,
            holds_front_battery,
            starts_on_own_production,
            candidate_tiles,
            has_non_production_wait_destination,
            can_end_turn_off_production,
            support_destination,
            repair_sites,
            is_forced_hold: false,
        })
    }
}

/// DAG再束縛前でも、RoadmapがCapture Squadへ渡した未所有物件を行動契約として有効にする。
/// Squad目標を捨てて集結待ちへ戻すと、複数の占領レーンを同時に開く小規模マップの初動が失われる。
fn small_map_capture_target(
    world: &World,
    board: &SmallMapBoard,
    unit: &UnitState,
    route_target: Option<GridPosition>,
) -> Option<GridPosition> {
    if !board.uses_small_map_profile || !unit.stats.can_capture {
        return None;
    }
    let player_id = board.tactical.player_id;
    route_target
        .or(board.tactical.squads.target(unit.entity))
        .filter(|target| {
            has_capturable_property_at(world, *target, player_id)
                && crate::ai::v4::capital_route::tactical::capital_route_allows_capture_at(
                    world,
                    player_id,
                    unit.entity,
                    *target,
                )
        })
}

/// 移動先候補（評価順）。同点は先に評価した候補を残すため、順序も契約の一部である。
#[allow(clippy::too_many_arguments)]
fn candidate_tiles(
    world: &World,
    board: &SmallMapBoard,
    unit: &UnitState,
    route: &RouteOrders,
    has_capture_target: bool,
    starts_on_own_production: bool,
    deployment_target: Option<Entity>,
    reachable: &BTreeSet<(usize, usize)>,
) -> Vec<(usize, usize)> {
    let tactical = &board.tactical;
    let origin = (unit.position.x, unit.position.y);
    let mut tiles = if has_capture_target {
        reachable.iter().copied().collect::<Vec<_>>()
    } else if let Some(destination) = route.advance_destination {
        // 進軍役はDAGセル列の次候補と、その場の戦闘・占領だけを比較する。横方向への
        // 通常探索を残すと、橋へ近づくscoreだけで経路から外れる。
        let destination = (destination.x, destination.y);
        let destination_blocked =
            destination == origin || tactical.occupancy.contains_key(&destination);
        if starts_on_own_production && destination_blocked {
            // 工場上でDAGの次マスが塞がっている場合、一本道に縛られて工場上で待機すると
            // 後続の生産を永久に封鎖する。周囲の非生産マスを加えて工場から脱出させる。
            let mut tiles = vec![origin];
            if reachable.contains(&destination) {
                tiles.push(destination);
            }
            tiles.extend(
                reachable
                    .iter()
                    .copied()
                    .filter(|tile| !board.own_production.contains(*tile)),
            );
            tiles.sort_unstable();
            tiles.dedup();
            tiles
        } else {
            [origin, destination]
                .into_iter()
                .filter(|tile| reachable.contains(tile))
                .collect()
        }
    } else {
        reachable
            .iter()
            .copied()
            .filter(|(x, y)| {
                crate::ai::v4::capital_route::tactical::capital_route_allows_tactical_position(
                    world,
                    tactical.player_id,
                    unit.entity,
                    GridPosition { x: *x, y: *y },
                )
                .unwrap_or(true)
            })
            .collect()
    };
    if let Some(advance_dest) = route.advance_destination
        && let Some(window) = crate::ai::v4::capital_route::tactical::capital_route_combat_window(
            world,
            tactical.player_id,
            unit.entity,
        )
    {
        // 前線焦点の近傍にいる敵への攻撃可能セルを、Advance/Stage 双方へ開放する。
        // 無関係な後方・別枝の敵への逸脱は防ぎつつ、狭路での同時攻撃・砲撃参加を可能にする。
        let attack_window = crate::ai::v4::capital_route::model::CAPITAL_ROUTE_REGION_RADIUS
            .saturating_add(unit.stats.max_range);
        let frontline_enemies = tactical
            .action_targets
            .units()
            .iter()
            .filter(|enemy| {
                enemy.faction != tactical.player_id
                    && !enemy.is_transporting
                    && tactical.map.distance(
                        window.focus.x,
                        window.focus.y,
                        enemy.position.x,
                        enemy.position.y,
                    ) <= attack_window
            })
            .map(|enemy| enemy.entity)
            .collect::<HashSet<_>>();
        if !frontline_enemies.is_empty() {
            tiles.extend(reachable.iter().copied().filter(|&(x, y)| {
                tactical
                    .action_targets
                    .action_targets_at(
                        unit.entity,
                        &unit.stats,
                        GridPosition { x, y },
                        (x, y) != origin,
                    )
                    .attackable_targets
                    .iter()
                    .any(|target| frontline_enemies.contains(target))
            }));
        }

        // 前衛（Advance）が一本道で塞がれている場合、前線接触帯では焦点へ近づく（または維持する）
        // 空きセルへの脇展開を許可し、後続が詰まって動けなくなるのを防ぐ。
        let dest = (advance_dest.x, advance_dest.y);
        let destination_blocked = dest == origin || tactical.occupancy.contains_key(&dest);
        let origin_focus_distance =
            tactical
                .map
                .distance(origin.0, origin.1, window.focus.x, window.focus.y);
        let expand_window =
            crate::ai::v4::capital_route::model::CAPITAL_ROUTE_REGION_RADIUS.saturating_add(2);
        if window.is_advance && destination_blocked && origin_focus_distance <= expand_window {
            tiles.extend(reachable.iter().copied().filter(|&(x, y)| {
                !tactical.occupancy.contains_key(&(x, y))
                    && tactical.map.distance(x, y, window.focus.x, window.focus.y)
                        <= origin_focus_distance
            }));
        }
        tiles.sort_unstable();
        tiles.dedup();
    }
    if let Some(planned_target) = deployment_target {
        // 生産計画が具体的な敵Entityとの初撃を契約した場合、DAGの一本道だけで候補を
        // 制限しない。この手番に射撃可能な全セルを加え、複数の快速直接戦闘unitが同じ入口へ
        // 直列化せず、別方向から同じblockerへ集中攻撃できるようにする。
        tiles.extend(reachable.iter().copied().filter(|&(x, y)| {
            tactical
                .action_targets
                .action_targets_at(
                    unit.entity,
                    &unit.stats,
                    GridPosition { x, y },
                    (x, y) != origin,
                )
                .attackable_targets
                .contains(&planned_target)
        }));
        tiles.sort_unstable();
        tiles.dedup();
    }
    if !unit.stats.can_capture {
        // 非占領unitが、友軍の占領予定の未所有物件を踏んで占領を物理的に塞ぐのを防ぐ。
        // 敵の生産マスも例外にしない。占領は補充を止めたうえで収入と生産力を自軍へ移すため
        // 占位の上位互換であり、占位は誰も占領しに行かないマスに対する代替手段である。
        let non_reserved = tiles
            .iter()
            .copied()
            .filter(|&(x, y)| {
                let position = GridPosition { x, y };
                let is_unowned = tactical.properties.iter().any(|(site, _, owner)| {
                    *site == position && *owner != Some(tactical.player_id)
                });
                !is_unowned
                    || !crate::ai::v4::capital_route::tactical::is_capture_target_reserved(
                        world,
                        tactical.player_id,
                        position,
                    )
            })
            .collect::<Vec<_>>();
        if !non_reserved.is_empty() {
            tiles = non_reserved;
        }
    }
    tiles
}

/// 自軍生産口の外で手番を終えられるか: (現在位置以外の非生産Wait先がある,
/// 現在位置を含めて非生産セルで手番を終えられる)。
fn production_exits(
    board: &SmallMapBoard,
    unit: &UnitState,
    tiles: &[(usize, usize)],
) -> (bool, bool) {
    let origin = (unit.position.x, unit.position.y);
    let can_wait_at = |(x, y): (usize, usize)| {
        !board.own_production.contains((x, y))
            && board
                .tactical
                .action_targets
                .action_targets_at(
                    unit.entity,
                    &unit.stats,
                    GridPosition { x, y },
                    (x, y) != origin,
                )
                .can_wait
    };
    let has_non_production_wait_destination = tiles
        .iter()
        .any(|&tile| tile != origin && can_wait_at(tile));
    let can_end_turn_off_production = tiles.iter().any(|&tile| can_wait_at(tile));
    (
        has_non_production_wait_destination,
        can_end_turn_off_production,
    )
}

/// 1つの移動先の事実。
struct TileCandidate {
    position: GridPosition,
    is_stationary: bool,
    actions: TacticalActionTargets,
    /// 移動先そのものの価値（位置取り・目標への接近・占位）。各行動のscoreの土台になる。
    base_score: i32,
    /// 全生産口が閉塞しているとき、工場上の健全なunitが工場外へ出る移動。
    relieves_gridlock: bool,
    /// 占領契約の割当物件へ、実経路上で近づく（または到達する）移動。
    advances_capture: bool,
    /// DAGセル列上の前進（現在セルは前進ではない）。
    is_route_advance: bool,
    blockade: BlockadeTile,
    /// 最寄りの空いた回復拠点までのターン数（戦闘不能unitのみ）。
    nearest_repair_turns: Option<u32>,
}

impl TileCandidate {
    fn observe(
        world: &World,
        board: &SmallMapBoard,
        unit: &SmallMapUnit,
        position: GridPosition,
        distances: &mut ApproachDistances,
    ) -> Self {
        let tactical = &board.tactical;
        let state = &unit.state;
        let is_stationary = position == state.position;
        let actions = tactical.action_targets.action_targets_at(
            state.entity,
            &state.stats,
            position,
            !is_stationary,
        );
        let relieves_gridlock = !unit.holds_front_battery
            && board.own_production.gridlocked
            && unit.starts_on_own_production
            && !state.combat_ineffective
            && !board.own_production.contains((position.x, position.y));
        let advances_capture = unit.capture_contract.is_some_and(|contract| {
            position == contract.target
                || distances.turns(&state.stats, position, contract.target, 0)
                    < contract.turns_before
        });
        let defense_bonus =
            unit_terrain_defense_bonus(tactical, position, state.stats.movement_type);
        let blockade = board
            .blockade
            .as_ref()
            .map(|blockade| blockade.assess(tactical, state, position, defense_bonus))
            .unwrap_or_default();
        let mut tile = Self {
            position,
            is_stationary,
            actions,
            base_score: 0,
            relieves_gridlock,
            advances_capture,
            is_route_advance: !is_stationary && unit.route.advance_destination == Some(position),
            blockade,
            nearest_repair_turns: None,
        };
        tile.base_score = tile.score(world, board, unit, defense_bonus, distances);
        tile
    }

    /// 移動先そのものの価値。小規模マップでは、戦闘不能unitは単独行動か否かによらず
    /// 空いた回復拠点へ向かう。
    fn score(
        &mut self,
        world: &World,
        board: &SmallMapBoard,
        unit: &SmallMapUnit,
        defense_bonus: u32,
        distances: &mut ApproachDistances,
    ) -> i32 {
        let tactical = &board.tactical;
        let state = &unit.state;
        let position = self.position;
        let mut score = defense_bonus as i32 * 10;
        if self.blockade.holds_site {
            score += self.blockade.site_value as i32;
        }
        if tactical.uses_v3_tactics {
            score += v3_positioning_score(tactical, state, position, defense_bonus);
            score += frontline_threat_terrain_score(tactical, state, position, defense_bonus);
        }
        let on_active_supply_battery =
            board.is_v4 && is_active_supply_battery_at(tactical, state, position);
        if on_active_supply_battery {
            score += SUPPLY_BATTERY_HOLD_BONUS;
        }
        // 間接部隊の支援射点: 前衛の目標を射程に収める位置へ加点し、射程外への前進を抑える。
        // 既に前線を射程に収める有効な補給砲座都市にいる場合は、砲座自体も支援射点と同等に扱う。
        if board.is_v4
            && state.stats.min_range > 1
            && let Some(target) = unit.squad_target
        {
            let distance = tactical
                .map
                .distance(target.x, target.y, position.x, position.y);
            if (state.stats.min_range..=state.stats.max_range).contains(&distance)
                || on_active_supply_battery
            {
                score += 5000;
            }
        }
        if !unit.is_solo
            && let Some(target) = unit.squad_target
        {
            // 前線を射程に収める有効な補給砲座都市にいる（またはこのターンに補給砲座都市へ入る）間接部隊は、
            // 奥の目標へ距離を縮めるだけの理由で非補給タイル（道路や平地）を優先しない。
            let can_use_supply_battery = board.is_v4
                && state.stats.min_range > 1
                && (on_active_supply_battery
                    || is_active_supply_battery_at(tactical, state, state.position));
            let approach_pos = if can_use_supply_battery && !on_active_supply_battery {
                state.position
            } else {
                position
            };
            score += squad_target_approach_score(state, approach_pos, target, distances);
        }
        if state.combat_ineffective {
            let nearest =
                distances.nearest(&state.stats, position, unit.repair_sites.iter().copied(), 0);
            self.nearest_repair_turns = nearest.map(|(turns, _)| turns.turns);
            score += nearest_approach_bonus(nearest, state.stats.max_movement);
        } else if unit.is_solo && !state.stats.can_capture {
            score += solo_enemy_approach_score(tactical, state, position, distances);
        }
        score += empty_transport_return_score(world, tactical, state, position, distances);
        score += stranded_infantry_score(world, tactical, state, position, distances);
        score += capture_or_hunt_score(world, tactical, state, unit.is_solo, position, distances);
        score
    }

    /// 全生産口の閉塞を解く移動は、どの行動でも最優先にする。
    fn priority_or_relief(&self, priority: ActionPriority) -> ActionPriority {
        if self.relieves_gridlock {
            ActionPriority::ProductionSiteRelief
        } else {
            priority
        }
    }
}

/// 【診断】攻撃候補の採否を記録する（`OPENWARS_SMALL_MAP_TRACE_TURN` の手番だけ）。
#[derive(Default)]
struct AttackLog {
    enabled: bool,
    lines: Vec<String>,
}

impl AttackLog {
    fn push(&mut self, line: impl FnOnce() -> String) {
        if self.enabled {
            self.lines.push(line());
        }
    }
}

/// 【診断】トレース対象の手番・プレイヤーか。
/// `OPENWARS_SMALL_MAP_TRACE_TURN` は手番番号、または全手番を表す `all`。
fn small_map_trace_enabled(world: &World, player: PlayerId) -> bool {
    let Ok(value) = std::env::var("OPENWARS_SMALL_MAP_TRACE_TURN") else {
        return false;
    };
    let turn = if value == "all" {
        None
    } else {
        let Ok(turn) = value.parse::<u32>() else {
            return false;
        };
        Some(turn)
    };
    let player_ok = std::env::var("OPENWARS_SMALL_MAP_TRACE_PLAYER")
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .is_none_or(|target| target == player.0);
    player_ok
        && turn.is_none_or(|turn| {
            world
                .get_resource::<crate::resources::MatchState>()
                .is_some_and(|state| state.current_turn_number.0 == turn)
        })
}

/// 1体のunitの全移動先・全行動のうち最良の (優先度, score) と命令。`log` には攻撃候補の採否を記録する。
fn best_action_for_unit_logged(
    world: &World,
    board: &SmallMapBoard,
    unit: &SmallMapUnit,
    distances: &mut ApproachDistances,
    log: &mut AttackLog,
) -> BestAction {
    let mut best = BestAction::default();
    // 現在位置から撃てる最良の攻撃。間接unitは移動すると同一手番で射撃できないため、
    // 移動候補との比較に使う。
    let mut best_stationary_attack: Option<(Rank, Entity)> = None;
    for &(x, y) in &unit.candidate_tiles {
        let position = GridPosition { x, y };
        let tile = TileCandidate::observe(world, board, unit, position, distances);
        consider_capture(world, board, unit, &tile, &mut best);
        consider_attacks(
            world,
            board,
            unit,
            &tile,
            &mut best,
            &mut best_stationary_attack,
            log,
        );
        consider_wait(board, unit, &tile, distances, &mut best);
        consider_merges(world, board, unit, &tile, &mut best);
    }
    prefer_fire_in_place(board, unit, best_stationary_attack, &mut best);
    best
}

/// 占領。DAGが許す物件で、campaign所属unitは占領を許す任務で作戦島の上にいる場合だけ。
fn consider_capture(
    world: &World,
    board: &SmallMapBoard,
    unit: &SmallMapUnit,
    tile: &TileCandidate,
    best: &mut BestAction,
) {
    if !tile.actions.can_capture
        || !crate::ai::v4::capital_route::tactical::capital_route_allows_capture_at(
            world,
            board.tactical.player_id,
            unit.state.entity,
            tile.position,
        )
    {
        return;
    }
    let outside_campaign = unit.campaign.as_ref().is_some_and(|context| {
        !campaign_mission_allows_capture(&context.mission_type)
            || !campaign_position_is_on_target_island(world, context, tile.position)
    });
    if outside_campaign {
        return;
    }
    let priority = tile.priority_or_relief(if tile.advances_capture {
        ActionPriority::CaptureExecution
    } else if tile.is_route_advance {
        ActionPriority::RouteAdvance
    } else {
        ActionPriority::Normal
    });
    best.offer((priority, tile.base_score + CAPTURE_SCORE), || {
        AiCommand::Capture {
            target_pos: tile.position,
        }
    });
}

/// 攻撃。工場上の砲撃も合法な候補として残し、射撃と工場の退去を比較できるようにする。
fn consider_attacks(
    world: &World,
    board: &SmallMapBoard,
    unit: &SmallMapUnit,
    tile: &TileCandidate,
    best: &mut BestAction,
    best_stationary_attack: &mut Option<(Rank, Entity)>,
    log: &mut AttackLog,
) {
    for target in tile.actions.attackable_targets.iter().copied() {
        if !attack_serves_campaign(
            world,
            unit.campaign.as_ref(),
            unit.deployment_target,
            target,
        ) {
            log.push(|| format!("{target:?}@{:?}:作戦外", (tile.position.x, tile.position.y)));
            continue;
        }
        let Some(exchange) = crate::ai::pruning::evaluate_attack_exchange(
            world,
            unit.state.entity,
            target,
            tile.position,
            &board.tactical.damage_chart,
        ) else {
            continue;
        };
        let Some(attack) = assess_attack(world, &board.tactical, &unit.state, target, &exchange)
        else {
            continue;
        };
        // 今ターンで撃破し、同時解決の反撃を受けても生存できる攻撃。
        let is_survivable_lethal_strike = attack.expected_damage >= attack.target_hp
            && exchange.expected_counter_damage < unit.state.hp;
        // 攻撃後に残存する周囲の敵（今回の攻撃で削った・撃破した標的自身のHP減算を反映済み）から
        // 次ターンに受ける期待損失額を計算する。
        // 対空戦車や戦車・自走砲を直接叩き潰す攻撃は次ターンの反撃脅威が消える（または高価値与ダメで黒字になる）一方、
        // 無傷の対空戦車・戦闘機・ミサイルの射程内で安価な歩兵を叩いて高価な爆撃機等を失う赤字攻撃を抑止する。
        let post_counter_hp = unit
            .state
            .hp
            .saturating_sub(exchange.expected_counter_damage);
        let attack_def_bonus = unit_terrain_defense_bonus(
            &board.tactical,
            tile.position,
            unit.state.stats.movement_type,
        );
        let post_attack_loss_value = if board.is_v4 && unit.state.stats.min_range <= 1 {
            crate::ai::threat::post_attack_expected_loss_value(
                &board.tactical.map,
                (tile.position.x, tile.position.y),
                unit.state.stats.unit_type,
                unit.state.stats.cost,
                post_counter_hp,
                attack_def_bonus,
                attack.target_position,
                attack.expected_damage,
                &board.tactical.enemies,
                &board.tactical.damage_chart,
                &board.tactical.registry,
            )
        } else {
            0
        };
        if board.is_v4
            && unit.state.stats.movement_type == crate::resources::MovementType::Air
            && post_attack_loss_value > (exchange.damage_value_dealt as i32).saturating_mul(2)
            && post_attack_loss_value - (exchange.damage_value_dealt as i32) >= 4_000
        {
            log.push(|| {
                format!(
                    "{target:?}@{:?}:航空の損失見込み",
                    (tile.position.x, tile.position.y)
                )
            });
            continue;
        }
        let Some(priority) = attack_priority(
            board,
            unit,
            target,
            attack.target_position,
            exchange.is_favorable_matchup(),
            is_survivable_lethal_strike,
        ) else {
            log.push(|| {
                format!(
                    "{target:?}@{:?}:優先度なし(有利={} 任務標的={:?} 攻勢任務={})",
                    (tile.position.x, tile.position.y),
                    exchange.is_favorable_matchup(),
                    unit.deployment_target,
                    unit.has_offensive_mission
                )
            });
            continue;
        };
        let priority = if tile.relieves_gridlock {
            ActionPriority::ProductionSiteRelief
        } else if tile.blockade.holds_site {
            priority.max(ActionPriority::EnemyProductionBlockade)
        } else {
            priority
        };
        let mut attack_score = tile.base_score + attack.score - post_attack_loss_value;
        let on_own_facility = board
            .own_production
            .contains((tile.position.x, tile.position.y));
        if !board.is_v4 && unit.starts_on_own_production && !unit.state.combat_ineffective {
            // 自軍生産施設から手番を開始した健全ユニットの射撃位置選択:
            // 以下の3条件がすべて満たされたとき、施設外への移動射撃を優先して後続の生産枠を空ける。
            // ① 経済的必要性: 今手番の資金に対して空き枠が不足している（is_supply_short）
            // ② 戦術的生存性: 施設外に出ても反撃で撃破されず、価値交換で大損しない
            // ③ 火力の同等性: 施設外でも有効な攻撃が可能（assess_attack を通過済み）
            let survives_and_favorable = exchange.expected_counter_damage < unit.state.hp
                && !exchange.loses_more_value_than_it_deals();
            if board.own_production.is_supply_short() && survives_and_favorable && !on_own_facility
            {
                // 工場の地形防御差（平地との差約150点）を上回る生産枠解放ボーナスを与え、
                // 施設外に出て撃つ選択を優先する。
                attack_score += 500;
            }
        }
        let slot_cost = if !unit.holds_front_battery
            && board.is_v4
            && on_own_facility
            && unit.can_end_turn_off_production
        {
            board
                .own_production
                .slot_opportunity_cost(unit.starts_on_own_production)
        } else {
            0
        };
        let combat_gain = (exchange.damage_value_dealt as i32)
            .saturating_sub(exchange.counter_value_received as i32)
            .saturating_sub(post_attack_loss_value);
        let rank = rank_shot_with_production_cost(
            (priority, attack_score),
            combat_gain,
            slot_cost,
            tile.base_score,
        );
        log.push(|| {
            format!(
                "{target:?}@{:?}:{:?}/{}(与{} 反{} 損失見込み{})",
                (tile.position.x, tile.position.y),
                priority,
                attack_score,
                exchange.damage_value_dealt,
                exchange.expected_counter_damage,
                post_attack_loss_value
            )
        });
        if tile.is_stationary && best_stationary_attack.is_none_or(|(best, _)| rank > best) {
            *best_stationary_attack = Some((rank, target));
        }
        best.offer(rank, || AiCommand::Attack {
            target_pos: tile.position,
            target_entity: target,
        });
    }
}

/// 航空機の攻撃後損失見込みを、実際に対空攻撃ができ、地形・占有・ZOCを踏まえてそのマスへ届く敵だけで見積もる。
fn air_post_attack_expected_loss_value(
    board: &TacticalBoard,
    state: &UnitState,
    tile: GridPosition,
    post_counter_hp: u32,
    tile_def_bonus: u32,
    attacked_target_pos: GridPosition,
    damage_dealt: u32,
) -> i32 {
    if post_counter_hp == 0 {
        return 0;
    }
    let mut occupancy = board.occupancy.clone();
    if state.position != tile
        && let Some(my_occ) = occupancy.remove(&(state.position.x, state.position.y))
    {
        occupancy.insert((tile.x, tile.y), my_occ);
    }
    let mut total_damage = 0;
    for enemy in &board.enemies {
        let mut adjusted = *enemy;
        if adjusted.position == attacked_target_pos {
            adjusted.hp = adjusted.hp.saturating_sub(damage_dealt);
        }
        if adjusted.hp == 0 {
            continue;
        }
        let distance = board
            .map
            .distance(adjusted.position.x, adjusted.position.y, tile.x, tile.y);
        if adjusted.min_range > 1 {
            if distance >= adjusted.min_range && distance <= adjusted.max_range {
                total_damage += crate::ai::threat::shot_damage(
                    &adjusted,
                    state.stats.unit_type,
                    distance,
                    tile_def_bonus,
                    &board.damage_chart,
                    &board.registry,
                );
            }
            continue;
        }
        if distance > adjusted.max_movement + adjusted.max_range {
            continue;
        }
        let firing_distance = distance.saturating_sub(adjusted.max_movement).max(1);
        let dmg = crate::ai::threat::shot_damage(
            &adjusted,
            state.stats.unit_type,
            firing_distance,
            tile_def_bonus,
            &board.damage_chart,
            &board.registry,
        );
        if dmg == 0 {
            continue;
        }
        if enemy_can_reach_air_attack_tile(board, &occupancy, &adjusted, tile) {
            total_damage += dmg;
        }
    }
    crate::ai::threat::expected_loss_value(total_damage, state.stats.cost, post_counter_hp)
}

/// 直接対空ユニットが地形・占有・ZOCを考慮して攻撃対象マスへ射撃できるか。
fn enemy_can_reach_air_attack_tile(
    board: &TacticalBoard,
    occupancy: &HashMap<(usize, usize), crate::systems::movement::OccupantInfo>,
    enemy: &crate::ai::threat::EnemyThreatInfo,
    tile: GridPosition,
) -> bool {
    let origin = (enemy.position.x, enemy.position.y);
    let Some(enemy_occ) = occupancy.get(&origin) else {
        return false;
    };
    let Some(enemy_stats) = board
        .registry
        .get_unit(&crate::resources::master_data::UnitName(
            enemy.unit_type.as_str().to_owned(),
        ))
    else {
        return false;
    };
    let reachable = calculate_reachable_tiles(
        &board.map,
        occupancy,
        origin,
        enemy_stats.movement_type,
        enemy.max_movement,
        u32::MAX,
        enemy_occ.player_id,
        enemy.unit_type,
        &board.registry,
    );
    reachable.into_iter().any(|pos| {
        (pos == origin || !occupancy.contains_key(&pos)) && {
            let d = board.map.distance(pos.0, pos.1, tile.x, tile.y);
            d >= enemy.min_range && d <= enemy.max_range
        }
    })
}

/// 生産枠に見合わない射撃は、攻撃の固定加点・優先度ではなく、
/// その位置の価値と実際の交換利益で退去候補と比較する。
fn rank_shot_with_production_cost(rank: Rank, combat_gain: i32, slot_cost: i32, base: i32) -> Rank {
    if slot_cost == 0 {
        rank
    } else if combat_gain <= slot_cost {
        (
            ActionPriority::Normal,
            base.saturating_add(combat_gain.saturating_sub(slot_cost)),
        )
    } else {
        (rank.0, rank.1.saturating_sub(slot_cost))
    }
}

/// 攻撃の優先度。占領任務では割当物件を直接塞ぐ敵だけが戦略標的になる。
/// 作戦上の必要性がない不利交換はNone。
fn attack_priority(
    board: &SmallMapBoard,
    unit: &SmallMapUnit,
    target: Entity,
    target_position: GridPosition,
    favorable_matchup: bool,
    is_survivable_lethal_strike: bool,
) -> Option<ActionPriority> {
    let blocks_capture_target = unit.is_capture_mission
        && unit
            .capture_contract
            .is_some_and(|contract| contract.target == target_position);
    let is_strategic_target = if unit.is_capture_mission {
        blocks_capture_target
    } else {
        unit.deployment_target
            .map_or(unit.has_offensive_mission, |deployment| {
                deployment == target
            })
    };
    let has_strategic_mission =
        unit.deployment_target.is_some() || unit.has_offensive_mission || blocks_capture_target;
    match (is_strategic_target, favorable_matchup) {
        (true, true) => Some(ActionPriority::FavorableStrategicTarget),
        (false, true) if has_strategic_mission => Some(ActionPriority::FavorableLocalTarget),
        // 実行段階の作戦Entityは、他に有利な敵がいない場合だけ不利交換も受容する。
        (true, false) => Some(ActionPriority::StrategicTargetFallback),
        // 攻勢任務・作戦を抱えるEntityは、生存可能な致死攻撃までは消さない
        // （瀕死の隣接敵をWaitで見逃す事故の防止）。
        (false, false) if board.is_v4 && has_strategic_mission && is_survivable_lethal_strike => {
            Some(ActionPriority::Normal)
        }
        (false, false) => None,
        (false, true) => Some(ActionPriority::Normal),
    }
}

/// 待機。自軍生産口を塞ぐ待機と、campaign目標から（経路長で）遠ざかる待機はしない。
fn consider_wait(
    board: &SmallMapBoard,
    unit: &SmallMapUnit,
    tile: &TileCandidate,
    distances: &mut ApproachDistances,
    best: &mut BestAction,
) {
    if !tile.actions.can_wait {
        return;
    }
    let tactical = &board.tactical;
    let state = &unit.state;
    let occupies_own_production = board
        .own_production
        .contains((tile.position.x, tile.position.y));
    // 工場外で手番を終えられる消耗unitを、回復点という理由だけで工場へ逆走させない。
    // 既に工場上で損耗しているunitは代替回復点が無い場合もあるため、退去は強制しない。
    let enters_production_for_recovery = state.combat_ineffective
        && occupies_own_production
        && !unit.starts_on_own_production
        && unit.can_end_turn_off_production;
    // 健全なunitが行動終了できる非生産セルを持つなら、工場へ入る／残る必要はない。
    // 減点だけではSquad接近点に負けて翌手番の生産枠を失うため、物理的な排他条件にする。
    let healthy_unit_blocks_production = !unit.holds_front_battery
        && !state.combat_ineffective
        && occupies_own_production
        && (unit.has_non_production_wait_destination || !unit.starts_on_own_production);
    if enters_production_for_recovery || healthy_unit_blocks_production {
        return;
    }
    let repair_site = repair_site_at(tactical, state, tile.position);
    let wait_recovery = if board.is_v4
        && state.stats.min_range > 1
        && repair_site == Some(false)
        && is_active_supply_battery_at(tactical, state, tile.position)
    {
        // 前線を射程に収める有効な補給砲座都市では、満タンの間接砲も退去ペナルティ(-2000)を受けない。
        wait_recovery_score(state, repair_site).max(0)
    } else {
        wait_recovery_score(state, repair_site)
    };
    let mut score = tile.base_score + wait_recovery;
    let holds_blockade = tile.blockade.holds_site;
    // 占位の価値は base_score で一度計上済みなので、居座りへ重ねて加点しない。
    // 敵生産口から始めた健全なunitが、占位を続けられない敵生産口で待機する場合は、
    // その占位価値の2倍を減点する（移動先が敵生産口でなければ価値は0）。
    if !holds_blockade && tile.blockade.starts_on_site && !state.combat_ineffective {
        score -= tile.blockade.site_value as i32 * 2;
    }
    let moves_away_from_campaign = unit.campaign.as_ref().is_some_and(|context| {
        if tile.is_stationary
            || (repair_site.is_some() && state.combat_ineffective)
            || holds_blockade
        {
            return false;
        }
        unit.route
            .tactical_target
            .flatten()
            .or(context.target)
            .is_none_or(|target| {
                distances
                    .target_progress(&state.stats, state.position, tile.position, target, 0)
                    .moves_away()
            })
    });
    if moves_away_from_campaign {
        return;
    }
    let priority = tile.priority_or_relief(if tile.advances_capture {
        ActionPriority::CaptureAdvance
    } else if holds_blockade {
        ActionPriority::EnemyProductionBlockade
    } else if tile.is_route_advance {
        ActionPriority::RouteAdvance
    } else if unit.support_destination == Some(tile.position) {
        ActionPriority::SupportAdvance
    } else {
        ActionPriority::Normal
    });
    best.offer((priority, score), || AiCommand::Wait {
        target_pos: tile.position,
    });
}

/// 合流。損耗unitが前線で即時合流すべき局面（TacticalMerge）は都市への帰還より優先する。
fn consider_merges(
    world: &World,
    board: &SmallMapBoard,
    unit: &SmallMapUnit,
    tile: &TileCandidate,
    best: &mut BestAction,
) {
    for target in tile.actions.mergeable_targets.iter().copied() {
        let Some((merge_score, target_health)) =
            assess_merge(world, &unit.state, unit.campaign.as_ref(), target)
        else {
            continue;
        };
        let priority =
            tile.priority_or_relief(if should_tactical_merge(board, unit, tile, target_health) {
                ActionPriority::TacticalMerge
            } else {
                ActionPriority::Normal
            });
        best.offer((priority, tile.base_score + merge_score), || {
            AiCommand::Merge {
                target_pos: tile.position,
                target_entity: target,
            }
        });
    }
}

/// 前線即時合流の判断基準。合流で戦力が実質的に回復し（自身か相手が損耗）、HPの切り捨てが
/// 少ない（合計110以下）うえで、次のいずれかに当たる場合。
/// - 生存: 敵の攻撃到達圏で低HP（40以下）だが、合流すれば耐えられる（60以上）
/// - ZoC維持: 前線（敵の移動圏内）にあり、退去すると戦線が崩壊する
/// - 帰還困難: 空いた回復拠点が遠い（小規模マップは1ターン、広いマップは2ターンを超える）
fn should_tactical_merge(
    board: &SmallMapBoard,
    unit: &SmallMapUnit,
    tile: &TileCandidate,
    target_health: Health,
) -> bool {
    let state = &unit.state;
    let total_hp = state.hp + target_health.current;
    let heals_effectively = state.combat_ineffective || target_health.current < 70;
    if !heals_effectively || total_hp > 110 {
        return false;
    }
    let tactical = &board.tactical;
    let enemy_within = |extra_reach: u32| {
        tactical.enemies.iter().any(|enemy| {
            enemy.hp > 0
                && tactical.map.distance(
                    tile.position.x,
                    tile.position.y,
                    enemy.position.x,
                    enemy.position.y,
                ) <= enemy.max_movement + extra_reach
        })
    };
    let survive_by_merging = enemy_within(1) && state.hp <= 40 && total_hp >= 60;
    let near_threatened_front = enemy_within(0);
    let max_retreat_turns = if board.is_small_map() { 1 } else { 2 };
    let no_fast_repair = tile
        .nearest_repair_turns
        .is_none_or(|turns| turns > max_retreat_turns);
    survive_by_merging || near_threatened_front || no_fast_repair
}

/// 間接unitは移動すると同一手番で射撃できない。現在位置から合法な射撃があるのに前進・待機を
/// 選ぶと射撃機会そのものを失うため、定位置射撃を優先する。ただし自軍生産口の上に立ち、
/// 工場外で手番を終えられるunitには強制しない（射撃と生産口の解放の選択は通常の順位に委ねる）。
fn prefer_fire_in_place(
    board: &SmallMapBoard,
    unit: &SmallMapUnit,
    best_stationary_attack: Option<(Rank, Entity)>,
    best: &mut BestAction,
) {
    let state = &unit.state;
    let fire_in_place_blocks_production = !unit.holds_front_battery
        && unit.starts_on_own_production
        && unit.can_end_turn_off_production;
    let can_relocate_off_factory_to_supply_battery = !unit.holds_front_battery
        && unit.starts_on_own_production
        && unit.can_end_turn_off_production
        && unit.candidate_tiles.iter().any(|&(x, y)| {
            let pos = GridPosition { x, y };
            pos != state.position
                && !board.own_production.contains((x, y))
                && !board.tactical.occupancy.contains_key(&(x, y))
                && is_active_supply_battery_at(&board.tactical, state, pos)
        });
    if !board.is_v4
        || state.stats.min_range <= 1
        || fire_in_place_blocks_production
        || can_relocate_off_factory_to_supply_battery
    {
        return;
    }
    let Some((rank, target)) = best_stationary_attack else {
        return;
    };
    let fires_in_place = matches!(
        best.command(),
        Some(AiCommand::Attack { target_pos, .. }) if *target_pos == state.position
    );
    if !fires_in_place {
        best.replace(
            rank,
            AiCommand::Attack {
                target_pos: state.position,
                target_entity: target,
            },
            OverrideRule::FireInPlace,
        );
    }
}

mod execution_order;
pub(super) mod key_terrain;
pub(crate) mod squad_executor;

#[cfg(test)]
mod hold_tests {
    use super::*;

    // 生産口を塞ぐ弱い射撃は、施設外へ出る通常行動に優先度だけで勝たない。
    #[test]
    fn production_slot_can_outweigh_a_weak_shot() {
        let wait = (ActionPriority::Normal, 100);
        let shot = (ActionPriority::FavorableStrategicTarget, 2500);
        assert!(rank_shot_with_production_cost(shot, 600, 1000, 100) < wait);
    }

    // 強い射撃は禁止しない。生産枠を失わない射撃の評価も変えない。
    #[test]
    fn production_slot_does_not_forbid_a_valuable_shot() {
        let wait = (ActionPriority::Normal, 100);
        let shot = (ActionPriority::FavorableStrategicTarget, 5000);
        assert!(rank_shot_with_production_cost(shot, 3000, 1000, 100) > wait);
        assert_eq!(rank_shot_with_production_cost(shot, 0, 0, 100), shot);
    }

    // 資金に余裕があり空き枠が少ないほど、生産口を塞ぐ機会費用は高くなる。
    #[test]
    fn slot_opportunity_cost_scales_with_funds_and_scarcity() {
        let make = |free_slots: usize, funds: u32| OwnProductionSites {
            positions: HashSet::default(),
            gridlocked: free_slots == 0,
            free_slots,
            can_buy: funds >= CHEAPEST_UNIT_COST,
            demand_slots: (funds / CHEAPEST_UNIT_COST) as usize,
            funds,
        };
        let scarce = make(1, 12_000);
        assert_eq!(scarce.slot_opportunity_cost(true), 6_000);
        let wait = (ActionPriority::Normal, 100);
        let weak_rocket_shot = (ActionPriority::FavorableStrategicTarget, 3_000);
        assert!(
            rank_shot_with_production_cost(
                weak_rocket_shot,
                1_700,
                scarce.slot_opportunity_cost(true),
                100
            ) < wait
        );

        let gridlocked = make(0, 12_000);
        assert_eq!(gridlocked.slot_opportunity_cost(true), 12_000);

        let sufficient = make(4, 3_000);
        assert_eq!(sufficient.slot_opportunity_cost(true), 0);
    }
}
