//! V2/V3と通常経路V4の行動選択。
//!
//! 行動可能な全unitの全移動先について、移動先そのものの価値（位置取り・目標への接近）を
//! 求め、その上で占領・攻撃・待機・合流の候補を評価して最良の1手を選ぶ。
//! 評価は (優先度, score) の辞書式比較で、同点は先に評価した候補を残す。

use super::approach::{ApproachDistances, nearest_approach_bonus, with_turn_distances};
use super::board::{SquadRoles, TacticalBoard, movable_units_and_occupancy};
use super::scoring::{
    BestAction, BestUnitAction, CAPTURE_SCORE, FOREIGN_PRODUCTION_BLOCK_PENALTY, assess_attack,
    assess_merge, attack_serves_campaign, blocks_own_production, capture_or_hunt_score,
    direct_threat_terrain_score, empty_transport_return_score, reference_point_approach_score,
    reference_reach, repair_site_at, solo_enemy_approach_score, squad_target_approach_score,
    squad_target_path_approach_score, stranded_infantry_score, unit_terrain_defense_bonus,
    v3_positioning_score, v3_positioning_score_accepting_exposure, wait_recovery_score,
};
use super::unit::UnitState;
use crate::ai::command::AiCommand;
use crate::ai::tactics::blockade::{BlockadeTile, EnemyProductionBlockade};
use crate::ai::tactics::campaign::CampaignActionContext;
use crate::ai::tactics::campaign::campaign_action_context;
use crate::ai::tactics::campaign::campaign_mission_allows_capture;
use crate::ai::tactics::campaign::campaign_position_is_on_target_island;
use crate::ai::tactics::candidates::air_move_preserves_return_fuel;
use crate::ai::tactics::scoring::ActionPriority;

use crate::ai::squad::{MissionType, SquadManager};
use crate::ai::wait_probe::{Offer, ProbeCall, ScoreParts, UnitProbe};
use crate::collections::HashSet;
use crate::components::{GridPosition, PlayerId};
use crate::systems::action::TacticalActionTargets;
use crate::systems::movement::calculate_reachable_tiles;
use bevy_ecs::prelude::*;
use serde_json::json;

mod assault_capture;
mod assault_support;
#[cfg(test)]
mod assault_tests;
#[cfg(test)]
mod capture_blockade_tests;
#[cfg(test)]
mod detour_tests;
mod indirect_diag;
#[cfg(test)]
mod probe_tests;
#[cfg(test)]
mod reference_point_tests;
#[cfg(test)]
mod sweep_tests;
#[cfg(test)]
mod terrain_tests;

/// 行動可能な全unitから最良の1手を選び、評価内訳をEventで通知する。
pub(crate) fn decide_action(
    world: &mut World,
    player_id: PlayerId,
    skip_entities: &HashSet<Entity>,
) -> Option<(Entity, AiCommand)> {
    let (movable_units, occupancy) =
        movable_units_and_occupancy(world, player_id, skip_entities, None);
    if movable_units.is_empty() {
        return None;
    }
    indirect_diag::begin();
    let squads = SquadRoles::from_manager(
        world
            .get_resource::<SquadManager>()
            .cloned()
            .unwrap_or_default(),
    );
    let board = TacticalBoard::observe(world, player_id, occupancy, squads);
    let ai_version = crate::ai::resolve_player_ai_version(world, player_id);
    // 敵生産口の占位（V4）。V2/V3は基準線として挙動を変えない。
    let blockade = ai_version
        .uses_enemy_production_blockade()
        .then(|| EnemyProductionBlockade::observe(&board));
    // 占領の実行（敵首都・割当物件）を前面の戦闘より優先する（V4）。
    let executes_capture = ai_version == crate::ai::ai_version::AiVersion::V4;
    // 敵首都への攻勢（GO）中なら、その目標の敵首都（V4）。
    let assault_objective = executes_capture
        .then(|| crate::ai::assault_decision::assault_objective(world, player_id))
        .flatten();
    // 前衛と間接火力で同じ突破対象を共有する。命令を適用するたびに選び直す。
    let assault_target = assault_objective
        .and_then(|objective| assault_support::select_target(world, &board, objective));
    // 掃討の局面か（V4）。
    let sweeping =
        executes_capture && crate::ai::v4::capital_route::force_demand::sweeping(world, player_id);
    let mut probe_call = ProbeCall::start(world, player_id);
    let best = with_turn_distances(world, &board, |world, distances| {
        let mut best = BestUnitAction::default();
        // 行動済みも含め、元の占領担当を予約して未担当の歩兵だけを分担する。
        let mut capture_claims = HashSet::default();
        if assault_objective.is_some() {
            for entity in world.iter_entities() {
                if entity
                    .get::<crate::components::Faction>()
                    .is_some_and(|f| f.0 == player_id)
                    && entity
                        .get::<crate::components::UnitStats>()
                        .is_some_and(|s| s.can_capture)
                    && let Some(state) = UnitState::observe(world, &board, entity.id())
                    && let Some(target) = assault_capture::retained_target(&board, &state)
                {
                    capture_claims.insert(target);
                }
            }
        }
        for entity in movable_units {
            let Some(mut unit) = UnitTactics::observe(world, &board, entity, assault_objective)
            else {
                if std::env::var_os("OPENWARS_TACTIC_DEBUG").is_some() {
                    eprintln!("TACTIC P{:?} {:?} skipped(observe)", player_id, entity);
                }
                continue;
            };
            assault_capture::assign_unclaimed(
                &board,
                &mut unit,
                blockade.as_ref(),
                &mut capture_claims,
                distances,
            );
            unit.assault_target = assault_target.map(|(target, _)| target);
            // 掃討の局面では、攻めの任務の部隊は敵の砲の射程の手前で止まらない。
            if sweeping && board.squads.mission(entity) == Some(&MissionType::Attack) {
                unit.accepts_exposure = true;
            }
            if unit.assault_objective.is_some()
                && unit.state.stats.min_range > 1
                && let Some((_, position)) = assault_target
            {
                unit.squad_target = Some(position);
            }
            if std::env::var_os("OPENWARS_TACTIC_DEBUG").is_some() {
                eprintln!(
                    "TACTIC P{:?} {:?} {:?} at=({},{}) target={:?} solo={} hold={} mission={:?} campaign_target={:?}",
                    player_id.0,
                    entity,
                    unit.state.stats.unit_type,
                    unit.state.position.x,
                    unit.state.position.y,
                    unit.squad_target,
                    unit.is_solo,
                    unit.campaign.as_ref().is_some_and(|c| c.holds_position()),
                    board.squads.mission(entity),
                    unit.campaign.as_ref().and_then(|c| c.target),
                );
            }
            let mut probe = probe_call
                .as_ref()
                .map(|call| call.unit(entity, unit.state.stats.unit_type));
            if let Some(trace) = probe.as_mut()
                && trace.detailed
            {
                trace.context = crate::ai::wait_probe::unit_context(
                    world,
                    &board,
                    &unit.state,
                    unit.squad_target,
                    unit.campaign.as_ref(),
                    unit.deployment_target,
                    unit.is_solo,
                );
            }
            best.offer(
                entity,
                best_action_for_unit(
                    world,
                    &board,
                    &unit,
                    blockade.as_ref(),
                    executes_capture,
                    distances,
                    probe.as_mut(),
                ),
            );
            if let (Some(call), Some(trace)) = (probe_call.as_mut(), probe) {
                call.add_unit(entity, trace);
            }
        }
        best
    });
    if let (Some(call), Some((rank, entity, command))) = (probe_call, best.evaluated_choice()) {
        call.finish(world, entity, command, rank);
    }
    indirect_diag::report(world, best.evaluated_choice());
    if crate::ai::runtime::action_log::enabled()
        && let Some(((priority, score), entity, _)) = best.evaluated_choice()
    {
        // 診断: 選んだ手の優先度・score・任務・分隊の目標を、発行時の行動ログに添える
        crate::ai::runtime::action_log::note_tactics_choice(
            entity,
            serde_json::json!({
                "priority": format!("{priority:?}"),
                "score": score,
                "mission": format!("{:?}", board.squads.mission(entity)),
                "squad_target": board.squads.target(entity).map(|target| [target.x, target.y]),
            }),
        );
    }
    if std::env::var_os("OPENWARS_PRIORITY_DIAG").is_some()
        && let Some((rank, entity, command)) = best.evaluated_choice()
    {
        // 選ばれた行動の優先度・任務・兵種・命令の種類を記録する診断（既定では無効）。
        let kind = world
            .get::<crate::components::UnitStats>(entity)
            .map_or("?", |stats| stats.unit_type.as_str());
        let command_text = format!("{command:?}");
        let command_kind = command_text.split([' ', '{', '(']).next().unwrap_or("?");
        // 分隊の目標から敵首都までの距離（目標が敵首都方面を向いているかの確認）。
        let enemy_capital = world
            .iter_entities()
            .filter_map(|e| {
                let property = e.get::<crate::components::Property>()?;
                (property.terrain == crate::resources::Terrain::Capital
                    && property.owner_id.is_some_and(|owner| owner != player_id))
                .then(|| e.get::<GridPosition>().copied())
                .flatten()
            })
            .min_by_key(|position| (position.y, position.x));
        let target_to_capital = board.squads.target(entity).zip(enemy_capital).map_or(
            "-".to_owned(),
            |(target, capital)| {
                board
                    .map
                    .distance(target.x, target.y, capital.x, capital.y)
                    .to_string()
            },
        );
        eprintln!(
            "PRIO P{:?} priority={:?} mission={:?} type={} cmd={} tgt_to_cap={}",
            player_id,
            rank.0,
            board.squads.mission(entity),
            kind,
            command_kind,
            target_to_capital
        );
    }
    best.choose(world, &board)
}

/// 行動選択で使う1体のunitの事実。
struct UnitTactics {
    state: UnitState,
    /// V4の配備で指定された攻撃目標。
    deployment_target: Option<Entity>,
    /// V4のcampaign所属（作戦島・任務・目標）。
    campaign: Option<CampaignActionContext>,
    squad_target: Option<GridPosition>,
    has_offensive_mission: bool,
    /// Squad目標を持たない単独行動。
    is_solo: bool,
    /// 攻勢（GO）中の戦闘部隊が共有する敵首都。HPでは解除しない。
    assault_objective: Option<GridPosition>,
    /// 前衛と間接火力が共有する突破対象。
    assault_target: Option<Entity>,
    /// 敵の間接攻撃の射程へ踏み込むことを許すか（攻勢（GO）中、または掃討の局面で攻めの任務）。
    accepts_exposure: bool,
}

impl UnitTactics {
    /// 必要な状態が欠けているunit、またはcampaign所属に具体Squadが無いunit
    /// （作戦再構築へ戻す）は、この手番の候補にしない。
    fn observe(
        world: &World,
        board: &TacticalBoard,
        entity: Entity,
        assault_objective: Option<GridPosition>,
    ) -> Option<Self> {
        let state = UnitState::observe(world, board, entity)?;
        // 被弾後も攻勢目標を維持する。間接兵器も支援役として参加する。
        // 弾薬・射撃可否は合法手の生成とダメージ評価で確認する。
        let assault_objective = assault_objective.filter(|_| state.stats.max_range > 0);
        let deployment_target = world
            .get_resource::<crate::ai::v4::deployment::V4DeploymentRegistry>()
            .and_then(|registry| registry.attack_target(entity));
        let campaign =
            campaign_action_context(world, board.player_id, entity, &board.squads.manager).ok()?;
        // 歩兵は占領中の物件と元の割当を維持する。首都への上書きは戦闘担当だけ。
        let squad_target = if assault_objective.is_some() && state.stats.can_capture {
            assault_capture::retained_target(board, &state)
        } else {
            assault_objective.or(board.squads.target(entity))
        };
        let has_offensive_mission = assault_objective.is_some()
            || board.squads.mission(entity).is_some_and(|mission| {
                matches!(
                    mission,
                    MissionType::Attack | MissionType::Capture | MissionType::Transport
                )
            });
        let is_solo = assault_objective.is_none()
            && (board.squads.is_solo_fallback(entity) || squad_target.is_none());
        // 近くに敵の間接部隊がいれば、占領の担当でない直接部隊はそれを目標にして、
        // 被弾を受け入れて急いで近づく（間接部隊は最小射程より内側を撃てない）。
        let rush = rush_indirect_target(board, &state, campaign.as_ref());
        let (squad_target, is_solo, accepts_exposure) = match rush {
            Some(target) => (Some(target), false, true),
            None => (squad_target, is_solo, assault_objective.is_some()),
        };
        Some(Self {
            state,
            deployment_target,
            campaign,
            squad_target,
            has_offensive_mission: has_offensive_mission || rush.is_some(),
            is_solo,
            assault_objective,
            assault_target: None,
            accepts_exposure,
        })
    }

    /// campaignの非占領unitは、Squad目標を集合・戦闘の参照点として扱う。
    /// 占領unitは実際に施設へ入る必要があるので、目標マスそのものを目指す。
    fn treats_target_as_reference(&self) -> bool {
        self.campaign.is_some() && !self.state.stats.can_capture
    }

    /// 移動先候補。護衛・集結待ちのSquadは、現在位置での攻撃・占領・待機だけを残す。
    fn candidate_tiles(&self, board: &TacticalBoard) -> std::collections::BTreeSet<(usize, usize)> {
        let unit = &self.state;
        // 攻勢中は、護衛・集結待ちで留まらない。
        if self.assault_objective.is_none()
            && self
                .campaign
                .as_ref()
                .is_some_and(|context| context.holds_position())
        {
            return std::iter::once((unit.position.x, unit.position.y)).collect();
        }
        calculate_reachable_tiles(
            &board.map,
            &board.occupancy,
            (unit.position.x, unit.position.y),
            unit.stats.movement_type,
            unit.stats.max_movement,
            unit.fuel,
            board.player_id,
            unit.stats.unit_type,
            &board.registry,
        )
    }
}

/// 敵の間接部隊へ急いで近づいて叩くか（`OPENWARS_RUSH_INDIRECT`）。
/// 戦域計画（`OPENWARS_THEATER_*`）と組み合わせたときに map_20 で決着が早まることを確かめている。
/// 単独では決着が遅れたので、既定では無効。
fn rush_indirect_enabled() -> bool {
    std::env::var_os("OPENWARS_RUSH_INDIRECT").is_some()
}

/// 敵の間接部隊を目標にして近づく範囲（マス）。
const RUSH_INDIRECT_RADIUS: u32 = 10;

/// 敵の間接部隊の最小射程より内側（撃たれないマス）に立つ価値。
const RUSH_DEAD_ZONE_BONUS: i32 = 4000;

/// 急いで近づく対象の部隊か（直接攻撃できる部隊で、占領の担当・輸送専用・間接部隊・航空を除く）。
fn is_rushing_unit(state: &UnitState, campaign: Option<&CampaignActionContext>) -> bool {
    state.stats.min_range <= 1
        && state.stats.max_range >= 1
        && state.stats.movement_type != crate::resources::MovementType::Air
        && !crate::ai::v4::rolling_plan::is_non_combat_transport(&state.stats)
        && !campaign.is_some_and(|context| context.mission_type == MissionType::Capture)
}

/// `from` から範囲内で最も近い敵の間接部隊の位置（同じ距離なら座標順）。
fn nearest_enemy_indirect(board: &TacticalBoard, from: GridPosition) -> Option<GridPosition> {
    board
        .enemies
        .iter()
        .filter(|enemy| enemy.min_range > 1)
        .map(|enemy| {
            (
                board
                    .map
                    .distance(from.x, from.y, enemy.position.x, enemy.position.y),
                enemy.position,
            )
        })
        .filter(|(distance, _)| *distance <= RUSH_INDIRECT_RADIUS)
        .min_by_key(|(distance, at)| (*distance, at.y, at.x))
        .map(|(_, at)| at)
}

/// `position` が、どれかの敵の間接部隊の最小射程より内側（その部隊が撃てないマス）か。
fn in_indirect_dead_zone(board: &TacticalBoard, position: GridPosition) -> bool {
    board.enemies.iter().any(|enemy| {
        enemy.min_range > 1
            && board
                .map
                .distance(position.x, position.y, enemy.position.x, enemy.position.y)
                < enemy.min_range
    })
}

/// 急いで近づく先: 有効なときだけ、対象の部隊から最も近い敵の間接部隊。
fn rush_indirect_target(
    board: &TacticalBoard,
    state: &UnitState,
    campaign: Option<&CampaignActionContext>,
) -> Option<GridPosition> {
    if !rush_indirect_enabled() || !is_rushing_unit(state, campaign) {
        return None;
    }
    nearest_enemy_indirect(board, state.position)
}

/// 敵の間接部隊の最小射程より内側に立つ加点（有効なときの、急いで近づく部隊だけ）。
fn rush_dead_zone_score(board: &TacticalBoard, unit: &UnitTactics, position: GridPosition) -> i32 {
    if !rush_indirect_enabled() || !is_rushing_unit(&unit.state, unit.campaign.as_ref()) {
        return 0;
    }
    if in_indirect_dead_zone(board, position) {
        RUSH_DEAD_ZONE_BONUS
    } else {
        0
    }
}

/// 1つの移動先の事実。
struct TileCandidate {
    position: GridPosition,
    is_stationary: bool,
    actions: TacticalActionTargets,
    /// 移動先そのものの価値（位置取り・目標への接近）。各行動のscoreの土台になる。
    base_score: i32,
    /// 実際の加算中に記録した内訳。プローブ詳細OFFでは構築しない。
    score_parts: Option<ScoreParts>,
    /// 移動先が敵生産口なら、その占位の事実。
    blockade: BlockadeTile,
}

/// 1体のunitの全移動先・全行動のうち最良の (優先度, score) と命令。
#[allow(clippy::too_many_arguments)]
fn best_action_for_unit(
    world: &World,
    board: &TacticalBoard,
    unit: &UnitTactics,
    blockade: Option<&EnemyProductionBlockade>,
    executes_capture: bool,
    distances: &mut ApproachDistances,
    mut probe: Option<&mut UnitProbe>,
) -> BestAction {
    let state = &unit.state;
    let mut best = BestAction::default();
    let mut tiles = unit.candidate_tiles(board);
    vacate_reserved_gun_sites(world, board, &mut tiles, probe.as_deref_mut());
    if unit.treats_target_as_reference() {
        // 敵の生産口は、占領役の予約より占位（補充の遮断）を優先して候補に残す。
        // 予約で外すと、占領役が着くまで敵が空いた生産口で補充を続ける。
        let blockade_sites = blockade.map(|blockade| &blockade.sites);
        vacate_reserved_capture_sites(
            world,
            board,
            &mut tiles,
            blockade_sites,
            probe.as_deref_mut(),
        );
    }
    if let Some(trace) = probe.as_deref_mut() {
        trace.tiles(tiles.len());
        if unit
            .campaign
            .as_ref()
            .is_some_and(|context| context.holds_position())
        {
            trace.reject(
                "candidate_generation_departure_restricted",
                state.position,
                || {
                    json!({
                "departure_authorized":false,"generated_current_tile_only":true,
                "underlying_departure_reason":"not_persisted"})
                },
            );
        }
    }
    for (x, y) in tiles {
        let position = GridPosition { x, y };
        if !air_move_preserves_return_fuel(
            &board.map,
            &board.properties,
            board.player_id,
            &state.stats,
            state.position,
            position,
            state.fuel,
        ) {
            if let Some(trace) = probe.as_deref_mut() {
                trace.reject("air_return_fuel", position, || json!({"fuel":state.fuel}));
            }
            continue;
        }
        let is_stationary = position == state.position;
        let actions = board.action_targets.action_targets_at_observed(
            state.entity,
            &state.stats,
            position,
            !is_stationary,
            probe.as_deref_mut(),
        );
        let detailed = probe.as_ref().is_some_and(|p| p.detailed);
        let (mut base_score, score_parts) =
            tile_score(world, board, unit, position, distances, detailed);
        let mut tile_blockade = blockade
            .map(|blockade| {
                blockade.assess(
                    board,
                    state,
                    position,
                    unit_terrain_defense_bonus(board, position, state.stats.movement_type),
                )
            })
            .unwrap_or_default();
        // GO中の直接部隊は、敵生産口の占位でも被弾を許容する。
        if unit.assault_objective.is_some()
            && state.stats.min_range <= 1
            && blockade.is_some_and(|blockade| blockade.sites.contains(&position))
        {
            tile_blockade.holds_site = true;
        }
        // 占位を続けられる敵生産口は、止められる補充の価値だけ位置の価値を上げる。
        if tile_blockade.holds_site {
            base_score += tile_blockade.site_value as i32;
        }
        let tile = TileCandidate {
            position,
            is_stationary,
            actions,
            base_score,
            score_parts,
            blockade: tile_blockade,
        };
        consider_capture(
            world,
            board,
            unit,
            &tile,
            executes_capture,
            &mut best,
            probe.as_deref_mut(),
        );
        consider_attacks(world, board, unit, &tile, &mut best, probe.as_deref_mut());
        consider_wait(
            board,
            unit,
            &tile,
            distances,
            executes_capture,
            &mut best,
            probe.as_deref_mut(),
        );
        consider_merges(world, unit, &tile, &mut best, probe.as_deref_mut());
    }
    best
}

/// 砲台の輸送車が予約した砲台の置き場（降ろすマスと止まるマス）を移動先から外す（V4、
/// `OPENWARS_FERRY_FOOT_PLAN`）。置き場に立っている部隊は、ほかへ動いて置き場を空ける。
/// 他に行き先が無いときは外さない（その場に残る）。
fn vacate_reserved_gun_sites(
    world: &World,
    board: &TacticalBoard,
    tiles: &mut std::collections::BTreeSet<(usize, usize)>,
    mut probe: Option<&mut UnitProbe>,
) {
    let reserved = crate::ai::v4::artillery_ferry::reserved_gun_sites(world, board.player_id);
    if reserved.is_empty() || tiles.iter().all(|tile| reserved.contains(tile)) {
        return;
    }
    for (x, y) in reserved {
        if tiles.remove(&(x, y))
            && let Some(trace) = probe.as_deref_mut()
        {
            trace.reject("tile_reserved_for_gun_site", GridPosition { x, y }, || {
                json!({})
            });
        }
    }
}

/// 非占領unitが、友軍の占領予定の未所有施設を踏んで占領を物理的に塞がないようにする。
/// 小規模経路の同じ規則（`small_map.rs` の候補生成）と同じ予約判定を使う。
/// 他に行き先が無い（燃料切れ等）ときは塞いだまま残し、退避済みとは扱わない。
fn vacate_reserved_capture_sites(
    world: &World,
    board: &TacticalBoard,
    tiles: &mut std::collections::BTreeSet<(usize, usize)>,
    blockade_sites: Option<&HashSet<GridPosition>>,
    mut probe: Option<&mut UnitProbe>,
) {
    let reserved = tiles
        .iter()
        .copied()
        .filter(|&(x, y)| {
            let position = GridPosition { x, y };
            !blockade_sites.is_some_and(|sites| sites.contains(&position))
                && board
                    .properties
                    .iter()
                    .any(|(site, _, owner)| *site == position && *owner != Some(board.player_id))
                && crate::ai::v4::capital_route::tactical::is_capture_target_reserved(
                    world,
                    board.player_id,
                    position,
                )
        })
        .collect::<Vec<_>>();
    if reserved.is_empty() || reserved.len() == tiles.len() {
        return;
    }
    for (x, y) in reserved {
        tiles.remove(&(x, y));
        if let Some(trace) = probe.as_deref_mut() {
            trace.reject("tile_reserved_for_capture", GridPosition { x, y }, || {
                json!({})
            });
        }
    }
}

/// 移動先そのものの価値: 地形・脅威に基づく位置取りと、任務・状態に応じた目標への接近。
fn tile_score(
    world: &World,
    board: &TacticalBoard,
    unit: &UnitTactics,
    position: GridPosition,
    distances: &mut ApproachDistances,
    detailed: bool,
) -> (i32, Option<ScoreParts>) {
    let state = &unit.state;
    let defense_bonus = unit_terrain_defense_bonus(board, position, state.stats.movement_type);
    let terrain = defense_bonus as i32 * 10;
    let mut score = terrain;
    const INDIRECT_CORRIDOR_TILE_PENALTY: i32 = 40;
    // 間接ユニットが狭路の道路・橋上に留まって後続の直接部隊を塞がないよう、
    // 同条件なら脇の地形へ退避させる軽微なペナルティを課す。
    if state.stats.min_range > 1
        && matches!(
            board.map.get_terrain(position.x, position.y),
            Some(crate::resources::Terrain::Road | crate::resources::Terrain::Bridge)
        )
    {
        score -= INDIRECT_CORRIDOR_TILE_PENALTY;
    }
    let positioning = if board.uses_v3_tactics {
        // 攻勢中の直接攻撃unitは、敵の脅威圏への露出を理由に前進を止めない。
        let positioning = if unit.accepts_exposure && state.stats.min_range <= 1 {
            v3_positioning_score_accepting_exposure(board, state, position, defense_bonus)
        } else {
            v3_positioning_score(board, state, position, defense_bonus)
        };
        positioning + direct_threat_terrain_score(board, state, position, defense_bonus)
    } else {
        0
    };
    score += positioning;
    score += rush_dead_zone_score(board, unit, position);
    let mut squad_approach = 0;
    if !unit.is_solo
        && let Some(target) = unit.squad_target
    {
        squad_approach = if unit.assault_objective.is_some() && state.stats.min_range <= 1 {
            let turns = distances.turns(&state.stats, position, target, 0);
            super::approach::path_approach_bonus(
                turns,
                super::approach::manhattan(position, target),
                state.stats.max_movement,
            )
        } else if board.approaches_squad_target_by_path {
            // V4は参照点・目標地点のどちらも、射程に捉えるまでの実経路で接近を比べる。
            squad_target_path_approach_score(state, position, target, distances)
        } else if unit.treats_target_as_reference() {
            reference_point_approach_score(state, position, target, distances)
        } else {
            squad_target_approach_score(state, position, target, distances)
        };
        score += squad_approach;
    }
    let mut solo_approach = 0;
    // 加算と関数呼出の順番は診断前の評価と同じに保つ。
    if unit.is_solo {
        if state.combat_ineffective {
            let nearest = distances.nearest(
                &state.stats,
                position,
                board.own_repair_sites(&state.stats),
                0,
            );
            solo_approach = nearest_approach_bonus(nearest, state.stats.max_movement);
            score += solo_approach;
        } else if !state.stats.can_capture {
            solo_approach = solo_enemy_approach_score(board, state, position, distances);
            score += solo_approach;
        }
    }
    let transport_return = empty_transport_return_score(world, board, state, position, distances);
    score += transport_return;
    let stranded = stranded_infantry_score(world, board, state, position, distances);
    score += stranded;
    let capture_or_hunt =
        capture_or_hunt_score(world, board, state, unit.is_solo, position, distances);
    score += capture_or_hunt;
    let parts = detailed.then_some(ScoreParts {
        terrain,
        positioning,
        squad_approach,
        solo_approach,
        transport_return,
        stranded,
        capture_or_hunt,
    });
    (score, parts)
}

/// offerへ渡す値だけを観測し、遅延command生成クロージャは再実行しない。
fn observe_offer(
    probe: Option<&mut UnitProbe>,
    unit: &UnitTactics,
    tile: &TileCandidate,
    kind: &'static str,
    target: Option<Entity>,
    rank: super::scoring::Rank,
    bonus: i32,
) {
    if let Some(trace) = probe {
        trace.offer(Offer {
            unit: unit.state.entity,
            kind,
            position: tile.position,
            target,
            rank,
            parts: tile.score_parts,
            action_bonus: bonus,
        });
    }
}

/// 占領。campaign所属unitは、占領を許す任務で作戦島の上にいる場合だけ占領する。
fn consider_capture(
    world: &World,
    board: &TacticalBoard,
    unit: &UnitTactics,
    tile: &TileCandidate,
    executes_capture: bool,
    best: &mut BestAction,
    mut probe: Option<&mut UnitProbe>,
) {
    if !tile.actions.can_capture {
        return;
    }
    // 敵首都の占領は勝敗を決めるため、任務にかかわらず最優先で実行する。
    let is_enemy_capital = executes_capture
        && board.properties.iter().any(|(site, terrain, owner)| {
            *site == tile.position
                && *terrain == crate::resources::Terrain::Capital
                && owner.is_some_and(|owner| owner != board.player_id)
        });
    let go_capture = unit.assault_objective.is_some() && unit.state.stats.can_capture;
    let outside_campaign = !is_enemy_capital
        && !go_capture
        && unit.campaign.as_ref().is_some_and(|context| {
            !campaign_mission_allows_capture(&context.mission_type)
                || !campaign_position_is_on_target_island(world, context, tile.position)
        });
    if outside_campaign {
        if let Some(trace) = probe.as_deref_mut() {
            trace.reject("capture_campaign_constraint", tile.position, || json!({}));
        }
        return;
    }
    // 占領任務の割当物件そのものの占領も、前面の戦闘より優先する（小規模マップと同じ）。
    let executes_assigned_capture = executes_capture
        && unit.squad_target == Some(tile.position)
        && (go_capture
            || unit
                .campaign
                .as_ref()
                .is_some_and(|context| context.mission_type == MissionType::Capture));
    let priority = if is_enemy_capital || executes_assigned_capture {
        ActionPriority::CaptureExecution
    } else {
        ActionPriority::Normal
    };
    observe_offer(
        probe,
        unit,
        tile,
        "Capture",
        None,
        (priority, tile.base_score + CAPTURE_SCORE),
        CAPTURE_SCORE,
    );
    best.offer((priority, tile.base_score + CAPTURE_SCORE), || {
        AiCommand::Capture {
            target_pos: tile.position,
        }
    });
}

/// 攻撃。交換予測で期待damageが0の標的、作戦上の必要がない不利交換は候補にしない。
fn consider_attacks(
    world: &World,
    board: &TacticalBoard,
    unit: &UnitTactics,
    tile: &TileCandidate,
    best: &mut BestAction,
    mut probe: Option<&mut UnitProbe>,
) {
    // 診断: 間接部隊がその場から撃つ候補の扱いを記録する（既定では無効）
    let diag = indirect_diag::enabled() && unit.state.stats.min_range > 1 && tile.is_stationary;
    let note =
        |target: Entity, outcome: Result<crate::ai::tactics::scoring::Rank, &str>, damage| {
            if diag {
                indirect_diag::record(world, unit.state.entity, target, outcome, damage);
            }
        };
    for target in tile.actions.attackable_targets.iter().copied() {
        if !assault_capture::needs_attack(world, board, unit, target) {
            note(target, Err("needs_attack"), None);
            continue;
        }
        // 攻勢中のunitは作戦の標的に限らず、盤面の敵を攻撃できる。
        if unit.assault_objective.is_none()
            && !attack_serves_campaign(
                world,
                unit.campaign.as_ref(),
                unit.deployment_target,
                target,
            )
        {
            note(target, Err("campaign_constraint"), None);
            if let Some(trace) = probe.as_deref_mut() {
                trace.reject(
                    "attack_campaign_constraint",
                    tile.position,
                    || json!({"target_id":target.to_bits()}),
                );
            }
            continue;
        }
        let Some(exchange) = crate::ai::pruning::evaluate_attack_exchange(
            world,
            unit.state.entity,
            target,
            tile.position,
            &board.damage_chart,
        ) else {
            note(target, Err("exchange_unavailable"), None);
            if let Some(trace) = probe.as_deref_mut() {
                trace.reject(
                    "attack_exchange_unavailable",
                    tile.position,
                    || json!({"target_id":target.to_bits()}),
                );
            }
            continue;
        };
        let Some(attack) = assess_attack(world, board, &unit.state, target, &exchange) else {
            note(
                target,
                Err("assessment_rejected"),
                Some(exchange.expected_damage),
            );
            if let Some(trace) = probe.as_deref_mut() {
                trace.reject("attack_assessment_rejected",tile.position,||json!({"target_id":target.to_bits(),"damage":exchange.expected_damage,"counter_damage":exchange.expected_counter_damage}));
            }
            continue;
        };
        let Some(priority) = attack_priority(
            board,
            unit,
            target,
            world.get::<GridPosition>(target).copied(),
            exchange.is_favorable_matchup(),
        )
        .map(|priority| {
            if tile.blockade.holds_site {
                priority.max(ActionPriority::EnemyProductionBlockade)
            } else {
                priority
            }
        }) else {
            note(
                target,
                Err("priority_rejected"),
                Some(exchange.expected_damage),
            );
            if let Some(trace) = probe.as_deref_mut() {
                trace.reject("attack_priority_rejected",tile.position,||json!({"target_id":target.to_bits(),"damage":exchange.expected_damage,"counter_damage":exchange.expected_counter_damage,"favorable":exchange.is_favorable_matchup()}));
            }
            continue;
        };
        let attack_score = attack.score;
        note(
            target,
            Ok((priority, tile.base_score + attack_score)),
            Some(exchange.expected_damage),
        );
        observe_offer(
            probe.as_deref_mut(),
            unit,
            tile,
            "Attack",
            Some(target),
            (priority, tile.base_score + attack_score),
            attack_score,
        );
        best.offer((priority, tile.base_score + attack_score), || {
            AiCommand::Attack {
                target_pos: tile.position,
                target_entity: target,
            }
        });
    }
}

/// 攻撃の優先度。V4はEntity単位の配備目標、V2/V3は攻勢Squad自体を戦略上の必要性とする。
/// 上陸cargoはSquad再編の境界でCapture・Transport・Attackのいずれにもなり得るため、
/// その差で必要攻撃を非決定的に枝刈りしてはならない。作戦上の必要性がない不利交換はNone。
fn attack_priority(
    board: &TacticalBoard,
    unit: &UnitTactics,
    target: Entity,
    target_position: Option<GridPosition>,
    favorable_matchup: bool,
) -> Option<ActionPriority> {
    if unit.assault_objective.is_some()
        && (unit.assault_target == Some(target)
            || target_position.is_some_and(|position| is_assault_target(board, unit, position)))
    {
        return Some(if unit.state.stats.min_range > 1 {
            ActionPriority::AssaultSupportFire
        } else {
            ActionPriority::AssaultStrike
        });
    }
    let is_strategic_target = target_position
        .is_some_and(|position| is_assault_target(board, unit, position))
        || unit
            .deployment_target
            .map_or(unit.has_offensive_mission, |deployment| {
                deployment == target
            });
    let has_strategic_mission = unit.deployment_target.is_some() || unit.has_offensive_mission;
    match (is_strategic_target, favorable_matchup) {
        (true, true) => Some(ActionPriority::FavorableStrategicTarget),
        (false, true) if has_strategic_mission => Some(ActionPriority::FavorableLocalTarget),
        // 生産・集結を終えて実行段階の作戦Entityは、他に有利な敵がいない場合だけ
        // 不利交換も受容する。ROIだけで戦略を停止しない。
        (true, false) => Some(ActionPriority::StrategicTargetFallback),
        (false, false) => None,
        (false, true) => Some(ActionPriority::Normal),
    }
}

/// 攻勢中の作戦対象: 敵の間接兵器と、敵首都の生産圏にいる敵。
fn is_assault_target(board: &TacticalBoard, unit: &UnitTactics, position: GridPosition) -> bool {
    let Some(objective) = unit.assault_objective else {
        return false;
    };
    board.enemies.iter().any(|enemy| {
        enemy.position == position
            && (enemy.min_range > 1
                || board
                    .map
                    .distance(objective.x, objective.y, position.x, position.y)
                    <= crate::systems::production::PRODUCTION_RANGE as u32)
    })
}

/// 待機。campaign所属unitは、作戦目標から（経路長で）遠ざかる移動で待機しない。
/// 非占領unitは参照点に働ける距離の内側なら、射点・前衛・明け渡しのための位置替えを許す。
fn consider_wait(
    board: &TacticalBoard,
    unit: &UnitTactics,
    tile: &TileCandidate,
    distances: &mut ApproachDistances,
    keeps_foreign_production_open: bool,
    best: &mut BestAction,
    mut probe: Option<&mut UnitProbe>,
) {
    if !tile.actions.can_wait {
        if let Some(trace) = probe.as_deref_mut() {
            trace.reject("wait_tile_not_eligible", tile.position, || json!({}));
        }
        return;
    }
    let state = &unit.state;
    let repair_site = repair_site_at(board, state, tile.position);
    let mut recovery = wait_recovery_score(state, repair_site);
    // 回復できない生産施設（地上部隊にとっての港・空港）も、居座れば艦船・航空機の生産を
    // 物理的に塞ぐ（V4）。作戦目標への接近点に負けないよう、新たに入って待機する移動は
    // 候補から外し、既に居る場合も回復拠点の封鎖と同じだけ減点する。
    if keeps_foreign_production_open
        && repair_site.is_none()
        && blocks_own_production(board, tile.position)
    {
        if !tile.is_stationary {
            if let Some(trace) = probe.as_deref_mut() {
                trace.reject(
                    "wait_blocks_foreign_production",
                    tile.position,
                    || json!({}),
                );
            }
            return;
        }
        recovery += FOREIGN_PRODUCTION_BLOCK_PENALTY;
    }
    let mut score = tile.base_score + recovery;
    let holds_blockade = tile.blockade.holds_site;
    // 敵生産口から始めた健全なunitが、占位を続けられない場所で待機するなら、
    // 手放す占位の価値の2倍を減点する（小規模マップと同じ）。
    if !holds_blockade && tile.blockade.starts_on_site && !state.combat_ineffective {
        score -= tile.blockade.site_value as i32 * 2;
    }
    let mut comparison = None;
    let moves_away_from_campaign = unit.campaign.as_ref().is_some_and(|context| {
        if tile.is_stationary || repair_site.is_some() && state.combat_ineffective || holds_blockade
        {
            return false;
        }
        // 攻勢中は、作戦の目標ではなく敵首都から遠ざかるかで判定する。
        let target = if unit.assault_objective.is_some() && state.stats.can_capture {
            unit.squad_target
        } else {
            unit.assault_objective.or(context.target)
        };
        target.is_none_or(|target| {
            // 参照点の周囲で働ける範囲までは「離れた」と扱わない。範囲外への後退は従来どおり拒否。
            let range = if unit.treats_target_as_reference() {
                reference_reach(&state.stats)
            } else {
                0
            };
            let progress = distances.target_progress(
                &state.stats,
                state.position,
                tile.position,
                target,
                range,
            );
            comparison = Some((target, progress));
            progress.moves_away()
        })
    });
    if moves_away_from_campaign {
        if let Some(trace) = probe.as_deref_mut() {
            let reason = if comparison.is_some() {
                "wait_move_away_from_campaign"
            } else {
                "wait_move_no_campaign_target"
            };
            trace.reject(reason,tile.position,||json!({
                "target":comparison.map(|(t,_)|[t.x,t.y]),
                "current_grid_distance":comparison.map(|(_,p)|p.current_grid),
                "candidate_grid_distance":comparison.map(|(_,p)|p.candidate_grid),
                "current_path_mp":comparison.and_then(|(_,p)|p.current_path_mp),
                "candidate_path_mp":comparison.and_then(|(_,p)|p.candidate_path_mp),
                "is_stationary":tile.is_stationary,"repair_exception":repair_site.is_some() && state.combat_ineffective}));
        }
        return;
    }
    let advances_capture = unit.assault_objective.is_some()
        && state.stats.can_capture
        && unit.squad_target.is_some_and(|target| {
            tile.position == target
                || distances.turns(&state.stats, tile.position, target, 0)
                    < distances.turns(&state.stats, state.position, target, 0)
        });
    let priority = if holds_blockade {
        ActionPriority::EnemyProductionBlockade
    } else if advances_capture {
        ActionPriority::CaptureAdvance
    } else {
        ActionPriority::Normal
    };
    observe_offer(probe, unit, tile, "Wait", None, (priority, score), recovery);
    best.offer((priority, score), || AiCommand::Wait {
        target_pos: tile.position,
    });
}

/// 合流。campaign所属unitは同じ作戦の味方とだけ合流する。
fn consider_merges(
    world: &World,
    unit: &UnitTactics,
    tile: &TileCandidate,
    best: &mut BestAction,
    mut probe: Option<&mut UnitProbe>,
) {
    for target in tile.actions.mergeable_targets.iter().copied() {
        let Some((merge_score, _)) =
            assess_merge(world, &unit.state, unit.campaign.as_ref(), target)
        else {
            if let Some(trace) = probe.as_deref_mut() {
                trace.reject(
                    "merge_assessment_rejected",
                    tile.position,
                    || json!({"target_id":target.to_bits()}),
                );
            }
            continue;
        };
        observe_offer(
            probe.as_deref_mut(),
            unit,
            tile,
            "Merge",
            Some(target),
            (ActionPriority::Normal, tile.base_score + merge_score),
            merge_score,
        );
        best.offer(
            (ActionPriority::Normal, tile.base_score + merge_score),
            || AiCommand::Merge {
                target_pos: tile.position,
                target_entity: target,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::probe_tests::{pos, spawn, world};
    use super::*;
    use crate::resources::{Map, Terrain, UnitType};

    #[test]
    fn indirect_unit_tile_score_prefers_offroad_over_road_or_bridge() {
        let mut world = world(false);
        let mut map = world.remove_resource::<Map>().unwrap();
        map.set_terrain(2, 1, Terrain::Road).unwrap();
        map.set_terrain(3, 1, Terrain::Bridge).unwrap();
        world.insert_resource(map);

        let gun = spawn(&mut world, PlayerId(1), UnitType::Rockets, pos(2, 1));
        let (_, occupancy) =
            movable_units_and_occupancy(&mut world, PlayerId(1), &HashSet::default(), None);
        let squads = SquadRoles::from_manager(SquadManager::default());
        let board = TacticalBoard::observe(&mut world, PlayerId(1), occupancy, squads);
        let unit = UnitTactics::observe(&world, &board, gun, None).unwrap();
        // 敵都市(3,2)から同距離(2)の Road(2,1) と Plains(2,3)、および Bridge(3,1) を比べる。
        let (road_score, bridge_score, plain_score) =
            with_turn_distances(&mut world, &board, |w, distances| {
                let (road, _) = tile_score(w, &board, &unit, pos(2, 1), distances, false);
                let (bridge, _) = tile_score(w, &board, &unit, pos(3, 1), distances, false);
                let (plain, _) = tile_score(w, &board, &unit, pos(2, 3), distances, false);
                (road, bridge, plain)
            });

        assert!(
            plain_score > road_score && plain_score > bridge_score,
            "間接ユニットは道路・橋の上より平地を高く評価するべき (plain={plain_score}, road={road_score}, bridge={bridge_score})"
        );
    }

    /// 急いで近づく先は範囲内で最も近い敵の間接部隊で、最小射程より内側だけが撃たれないマスになる。
    #[test]
    fn rush_targets_nearest_enemy_indirect_and_its_dead_zone() {
        let mut world = world(false);
        let infantry = spawn(&mut world, PlayerId(1), UnitType::Infantry, pos(1, 1));
        let own_gun = spawn(&mut world, PlayerId(1), UnitType::Artillery, pos(1, 3));
        spawn(&mut world, PlayerId(2), UnitType::Artillery, pos(8, 1));
        spawn(&mut world, PlayerId(2), UnitType::Artillery, pos(5, 1));
        let (_, occupancy) =
            movable_units_and_occupancy(&mut world, PlayerId(1), &HashSet::default(), None);
        let squads = SquadRoles::from_manager(SquadManager::default());
        let board = TacticalBoard::observe(&mut world, PlayerId(1), occupancy, squads);

        let infantry = UnitTactics::observe(&world, &board, infantry, None).unwrap();
        let own_gun = UnitTactics::observe(&world, &board, own_gun, None).unwrap();
        // 直接部隊は対象、自軍の間接部隊は対象外。
        assert!(is_rushing_unit(&infantry.state, None));
        assert!(!is_rushing_unit(&own_gun.state, None));
        // 範囲（10マス）内で最も近い (5,1) を目標にする。(24,4) からはどちらも範囲外。
        assert_eq!(nearest_enemy_indirect(&board, pos(1, 1)), Some(pos(5, 1)));
        assert_eq!(nearest_enemy_indirect(&board, pos(24, 4)), None);
        // (5,1) の最小射程より1マス内側は撃たれず、最小射程ちょうどの距離は撃たれる。
        let min_range = board
            .enemies
            .iter()
            .find(|enemy| enemy.position == pos(5, 1))
            .unwrap()
            .min_range as usize;
        assert!(min_range > 1 && min_range <= 4);
        assert!(in_indirect_dead_zone(&board, pos(5 - (min_range - 1), 1)));
        assert!(!in_indirect_dead_zone(&board, pos(5 - min_range, 1)));
    }
}
