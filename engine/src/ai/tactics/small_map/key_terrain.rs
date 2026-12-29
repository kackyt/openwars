//! ゼロベースの要所集中評価。
//!
//! 既存の複雑な局地スコア合算や多数の優先度分岐に依存せず、
//! 1. マップから押さえるべき要所（前線防衛線・前線拠点・砲座）を特定し、
//! 2. マクロの要所確保・維持がミクロの局地戦や被弾回避に負けない明確な優先度階層で
//!
//! 各ユニットの行動（占領・砲撃・前線戦闘・前線確保・前進）を評価する。

use super::*;
use crate::ai::comparison::Part;
use crate::ai::v4::capture_completion::safe_advance;
use crate::ai::v4::hold_line::planner::InitialHoldSites;
use crate::components::EntityId;

/// 砲座とみなす前線都市から前線ラインまでの最小・最大距離。
const BATTERY_MIN_RANGE: u32 = 2;
const BATTERY_MAX_RANGE: u32 = 4;
/// 砲座を維持する最低HP閾値（これ以下は修理・合流を優先）。
const BATTERY_MIN_HOLD_HP: u32 = 30;
/// フォーカス撃破ターゲットへの加点。
const FOCUS_KILL_BONUS: i32 = 4_000;
/// 前線都市の占領実行への追加ボーナス。
const FRONT_CITY_CAPTURE_BONUS: i32 = 500;
/// 航空機の大幅赤字攻撃を抑止する余剰損失閾値。
const AIR_SURPLUS_LOSS_THRESHOLD: i32 = 4_000;
/// 目標への1ターン接近あたりのボーナス。
const TURN_APPROACH_WEIGHT: i32 = 2_000;
/// 目標への距離1マス接近あたりのボーナス。
const DISTANCE_APPROACH_WEIGHT: i32 = 100;
/// 地形防御1%あたりの基本点。
const DEFENSE_BONUS_WEIGHT: i32 = 15;
/// 生産枠不足時に工場上射撃へ課すコスト。
const PRODUCTION_SLOT_PENALTY: i32 = 1_000;

/// マップから導出した要所情報。
struct KeyTerrainContext {
    /// 前線防衛線（森などの有利地形ライン）。
    front_line: HashSet<GridPosition>,
    /// 自陣側最前線の都市群。
    front_cities: HashSet<GridPosition>,
    /// 非生産かつ前線防衛線を射程に収める砲座候補都市。
    battery_sites: HashSet<GridPosition>,
    /// 自陣側とみなす初期拠点・都市集合（前線より自陣側かどうかの判定に使用）。
    home_sites: HashSet<GridPosition>,
    /// 現在味方が占拠していない空きの前線防衛線セル。
    open_front_cells: Vec<GridPosition>,
    /// 現在味方間接ユニットが乗っていない空きの砲座候補都市。
    open_battery_sites: Vec<GridPosition>,
    /// 前線2マス後ろの非生産・通行可能マス集合（砲列ライン全体）。
    battery_line: HashSet<GridPosition>,
    /// 前線2マス後ろの非生産・通行可能マスで味方が乗っていない砲列帯。
    open_battery_line: Vec<GridPosition>,
    /// 前線のうち、空けたら次の敵手番に敵の地上部隊が入れるマス（守る必要のあるマス）。
    /// 前線での待機の優先・空いた前線への接近の判定に使う。
    needed_front: HashSet<GridPosition>,
}

impl KeyTerrainContext {
    /// 現在の盤面から要所情報を構築する。
    fn observe(world: &World, board: &SmallMapBoard) -> Self {
        let tactical = &board.tactical;
        let player_id = tactical.player_id;
        let front_line: HashSet<GridPosition> = world
            .get_resource::<InitialHoldSites>()
            .and_then(|sites| sites.line(tactical))
            .map(|line| line.cells.iter().copied().collect())
            .unwrap_or_default();
        let front_cities = crate::ai::squad::planning_policy::home_front_cities(
            world,
            player_id,
            &tactical.map,
            &tactical.registry,
        );
        let home_sites = world
            .get_resource::<InitialHoldSites>()
            .and_then(|sites| sites.line(tactical).map(|line| line.home.clone()))
            .unwrap_or_default();

        let battery_sites: HashSet<GridPosition> = front_cities
            .iter()
            .copied()
            .filter(|pos| {
                let is_dedicated_production =
                    tactical.map.get_terrain(pos.x, pos.y).is_some_and(|t| {
                        matches!(t, Terrain::Factory | Terrain::Airport | Terrain::Port)
                    });
                let is_usable_city = !is_dedicated_production
                    && (!board.own_production.contains((pos.x, pos.y))
                        || (!board.own_production.gridlocked
                            && board.own_production.free_slots >= 2));
                is_usable_city
                    && (front_line.is_empty()
                        || front_line.iter().any(|front| {
                            let dist = tactical.map.distance(pos.x, pos.y, front.x, front.y);
                            (BATTERY_MIN_RANGE..=BATTERY_MAX_RANGE).contains(&dist)
                        }))
            })
            .collect();

        // 守る必要のある前線のマス（空けたら敵が入れるマス）
        let needed_front = {
            let cells = front_line.iter().copied().collect::<Vec<_>>();
            crate::ai::v4::capture_completion::line_need::needed_cells(world, player_id, &cells)
        };
        let mut open_front_cells: Vec<GridPosition> = front_line
            .iter()
            .copied()
            .filter(|pos| needed_front.contains(pos))
            .filter(|pos| {
                !tactical
                    .occupancy
                    .get(&(pos.x, pos.y))
                    .is_some_and(|occ| occ.player_id == player_id)
            })
            .collect();
        open_front_cells.sort_by_key(|p| (p.x, p.y));

        let mut open_battery_sites: Vec<GridPosition> = battery_sites
            .iter()
            .copied()
            .filter(|pos| {
                !tactical
                    .occupancy
                    .get(&(pos.x, pos.y))
                    .is_some_and(|occ| occ.player_id == player_id)
            })
            .collect();
        open_battery_sites.sort_by_key(|p| (p.x, p.y));

        let mut ctx = Self {
            front_line,
            front_cities,
            battery_sites,
            home_sites,
            open_front_cells,
            open_battery_sites,
            battery_line: HashSet::default(),
            open_battery_line: Vec::new(),
            needed_front,
        };

        if !ctx.front_line.is_empty() {
            let allow_surplus_factory_battery = !board.own_production.gridlocked
                && board.own_production.free_slots > board.own_production.demand_slots;
            let mut battery_line = HashSet::default();
            let mut open_battery_line = Vec::new();
            for y in 0..tactical.map.height {
                for x in 0..tactical.map.width {
                    let pos = GridPosition { x, y };
                    let is_prod = board.own_production.contains((x, y));
                    if (is_prod && !allow_surplus_factory_battery)
                        || !ctx.is_behind_front(&tactical.map, pos)
                    {
                        continue;
                    }
                    let min_dist = ctx
                        .front_line
                        .iter()
                        .map(|f| tactical.map.distance(x, y, f.x, f.y))
                        .min()
                        .unwrap_or(u32::MAX);
                    if min_dist == BATTERY_MIN_RANGE
                        && tactical
                            .map
                            .get_terrain(x, y)
                            .is_some_and(|t| !matches!(t, Terrain::Sea | Terrain::River))
                    {
                        battery_line.insert(pos);
                        if !tactical
                            .occupancy
                            .get(&(x, y))
                            .is_some_and(|occ| occ.player_id == player_id)
                        {
                            open_battery_line.push(pos);
                        }
                    }
                }
            }
            open_battery_line.sort_by_key(|p| (p.x, p.y));
            ctx.battery_line = battery_line;
            ctx.open_battery_line = open_battery_line;
        }

        ctx
    }

    /// 指定座標が前線防衛線より自陣側（後方または前線都市上）にあるか判定する。
    fn is_behind_front(&self, map: &crate::resources::Map, pos: GridPosition) -> bool {
        if self.front_cities.contains(&pos) || self.home_sites.contains(&pos) {
            return true;
        }
        if self.home_sites.is_empty() || self.front_line.is_empty() {
            return false;
        }
        let Some(nearest_front) = self
            .front_line
            .iter()
            .copied()
            .min_by_key(|front| map.distance(pos.x, pos.y, front.x, front.y))
        else {
            return false;
        };
        let dist_pos = self
            .home_sites
            .iter()
            .map(|h| map.distance(h.x, h.y, pos.x, pos.y))
            .min()
            .unwrap_or(u32::MAX);
        let dist_front = self
            .home_sites
            .iter()
            .map(|h| map.distance(h.x, h.y, nearest_front.x, nearest_front.y))
            .min()
            .unwrap_or(u32::MAX);
        dist_pos < dist_front
    }
}

/// ゼロベースの要所集中評価で全ユニットの行動候補を評価する。
pub(super) fn evaluate_actions(
    world: &World,
    board: &SmallMapBoard,
    movable_units: Vec<Entity>,
    distances: &mut ApproachDistances,
) -> Vec<EvaluatedAction> {
    let context = KeyTerrainContext::observe(world, board);
    let observed_units: Vec<SmallMapUnit> = movable_units
        .into_iter()
        .filter_map(|entity| SmallMapUnit::observe(world, board, entity, distances))
        .collect();

    let focus_targets = collect_focus_kill_targets(world, board, &observed_units);
    let relay_units = collect_relay_capture_units(board, &context, &observed_units, distances);
    let has_waiting_indirect = observed_units.iter().any(|u| {
        u.state.stats.min_range > 1
            && u.candidate_tiles.len() > 1
            && !u.state.combat_ineffective
            && !context.battery_sites.contains(&u.state.position)
            && !context.battery_line.contains(&u.state.position)
    });

    observed_units
        .into_iter()
        .filter_map(|unit| {
            let entity = unit.state.entity;
            let origin = unit.state.position;
            let mut best = evaluate_unit(
                world,
                board,
                &context,
                &focus_targets,
                &relay_units,
                has_waiting_indirect,
                &unit,
                distances,
            );
            let top = best.take_top();
            let rule = best.rule();
            let (rank, command) = best.into_inner()?;
            Some(EvaluatedAction {
                entity,
                origin,
                command,
                rank,
                movement: None,
                top,
                rule,
            })
        })
        .collect()
}

/// 占領中の歩兵が今ターン前線へ届き、かつ後続の歩兵が1ターンでその都市を引き継げる場合にリレー対象とする。
fn collect_relay_capture_units(
    board: &SmallMapBoard,
    context: &KeyTerrainContext,
    units: &[SmallMapUnit],
    distances: &mut ApproachDistances,
) -> HashSet<Entity> {
    let mut relays = HashSet::default();
    if context.open_front_cells.is_empty() {
        return relays;
    }
    let reaches_open_front = |u: &SmallMapUnit| {
        u.candidate_tiles.iter().any(|&(cx, cy)| {
            context
                .open_front_cells
                .contains(&GridPosition { x: cx, y: cy })
        })
    };

    for unit in units {
        let state = &unit.state;
        if !state.stats.can_capture || state.combat_ineffective {
            continue;
        }
        let pos = state.position;
        let can_capture_here = board
            .tactical
            .action_targets
            .action_targets_at(state.entity, &state.stats, pos, false)
            .can_capture;
        if !can_capture_here {
            continue;
        }
        // 生産施設は1ターン遅らせないようリレー対象から外す。
        let is_prod = board
            .tactical
            .map
            .get_terrain(pos.x, pos.y)
            .is_some_and(|t| matches!(t, Terrain::Factory | Terrain::Airport | Terrain::Port));
        if is_prod || !reaches_open_front(unit) {
            continue;
        }
        let has_successor = units.iter().any(|other| {
            if other.state.entity == state.entity
                || !other.state.stats.can_capture
                || other.state.combat_ineffective
                || reaches_open_front(other)
            {
                return false;
            }
            let other_capturing_here = board
                .tactical
                .action_targets
                .action_targets_at(
                    other.state.entity,
                    &other.state.stats,
                    other.state.position,
                    false,
                )
                .can_capture;
            !other_capturing_here
                && distances
                    .turns(&other.state.stats, other.state.position, pos, 0)
                    .turns
                    <= 1
        });
        if has_successor {
            relays.insert(state.entity);
        }
    }
    relays
}

/// 今ターン中に複数ユニットの合算火力で撃破できる敵集合を求める。
fn collect_focus_kill_targets(
    world: &World,
    board: &SmallMapBoard,
    units: &[SmallMapUnit],
) -> HashSet<Entity> {
    let mut max_damage_by_enemy: HashMap<Entity, Vec<(Entity, u32)>> = HashMap::default();
    for unit in units {
        let mut best_for_unit: HashMap<Entity, u32> = HashMap::default();
        for &(x, y) in &unit.candidate_tiles {
            let pos = GridPosition { x, y };
            let is_moved = pos != unit.state.position;
            let actions = board.tactical.action_targets.action_targets_at(
                unit.state.entity,
                &unit.state.stats,
                pos,
                is_moved,
            );
            for target in actions.attackable_targets {
                let Some(exchange) = crate::ai::pruning::evaluate_attack_exchange(
                    world,
                    unit.state.entity,
                    target,
                    pos,
                    &board.tactical.damage_chart,
                ) else {
                    continue;
                };
                best_for_unit
                    .entry(target)
                    .and_modify(|dmg| *dmg = (*dmg).max(exchange.expected_damage))
                    .or_insert(exchange.expected_damage);
            }
        }
        for (target, dmg) in best_for_unit {
            if dmg > 0 {
                max_damage_by_enemy
                    .entry(target)
                    .or_default()
                    .push((unit.state.entity, dmg));
            }
        }
    }

    let mut focus = HashSet::default();
    for (target, attackers) in max_damage_by_enemy {
        if attackers.len() >= 2
            && let Some(health) = world.get::<Health>(target)
        {
            let total: u32 = attackers.iter().map(|(_, dmg)| *dmg).sum();
            if total >= health.current {
                focus.insert(target);
            }
        }
    }
    focus
}

/// 点数の内訳。
fn parts<const N: usize>(items: [(&'static str, i32); N]) -> Vec<Part> {
    items
        .into_iter()
        .map(|(name, value)| Part { name, value })
        .collect()
}

/// 1ユニットの全ての合法移動先・行動を評価し、最良の1手を選ぶ。
#[allow(clippy::too_many_arguments)]
fn evaluate_unit(
    world: &World,
    board: &SmallMapBoard,
    context: &KeyTerrainContext,
    focus_targets: &HashSet<Entity>,
    relay_units: &HashSet<Entity>,
    has_waiting_indirect: bool,
    unit: &SmallMapUnit,
    distances: &mut ApproachDistances,
) -> BestAction {
    let mut best = BestAction::default();
    let tactical = &board.tactical;
    let state = &unit.state;

    // その場で手番を終えると帰投に必要な燃料が足りない機体は、着陸できるなら
    // 生産枠を空けておく通常の待機制限に優先して、今手番に帰投する。
    if state.stats.movement_type == crate::resources::MovementType::Air
        && !board.preserves_return_fuel(state, (state.position.x, state.position.y))
        && let Some(airport) = tactical
            .properties
            .iter()
            .filter(|(_, terrain, owner)| {
                *terrain == Terrain::Airport && *owner == Some(tactical.player_id)
            })
            .map(|&(pos, ..)| pos)
            .filter(|pos| {
                unit.candidate_tiles.contains(&(pos.x, pos.y))
                    && tactical
                        .action_targets
                        .action_targets_at(state.entity, &state.stats, *pos, true)
                        .can_wait
            })
            .min_by_key(|pos| {
                (
                    tactical
                        .map
                        .distance(state.position.x, state.position.y, pos.x, pos.y),
                    pos.y,
                    pos.x,
                )
            })
    {
        best.replace(
            (ActionPriority::Normal, 0),
            AiCommand::Wait {
                target_pos: airport,
            },
            OverrideRule::FuelReturn,
        );
        return best;
    }

    let vpt_top = top_two_vpt_enemies(world, board, unit);
    // 各ユニットが目指す基本の接近目標を決定する。
    let approach_goal = resolve_approach_goal(board, context, unit, distances, vpt_top);
    let starts_on_battery_non_indirect = state.stats.min_range <= 1
        && !state.combat_ineffective
        && has_waiting_indirect
        && (context.battery_sites.contains(&state.position)
            || context.battery_line.contains(&state.position))
        && !tactical
            .action_targets
            .action_targets_at(state.entity, &state.stats, state.position, false)
            .can_capture;

    // 診断: `OPENWARS_TRACE_INDIRECT=1` のとき、間接部隊の「その場射撃の最良」と「選んだ手」を stderr に出す
    let trace_indirect = state.stats.min_range > 1
        && std::env::var("OPENWARS_TRACE_INDIRECT").is_ok_and(|v| v == "1");
    let mut stationary_fire = BestAction::default();
    // 診断: `OPENWARS_TRACE_KEY_TERRAIN=1` のとき、直接攻撃の部隊について、前線より先（自陣側でも
    // 前線上でもないマス）での最良の待機・前進を別に記録する（行動は変えない）
    let trace_advance = state.stats.min_range <= 1
        && std::env::var("OPENWARS_TRACE_KEY_TERRAIN").is_ok_and(|v| v == "1");
    let mut beyond_front = BestAction::default();
    // 安全な前進: 前線より先でないマス（自陣側か前線上）での最良の待機
    let safe_advance_on = state.stats.movement_type != crate::resources::MovementType::Air;
    let mut rear_wait = BestAction::default();

    for &(x, y) in &unit.candidate_tiles {
        let pos = GridPosition { x, y };
        let is_stationary = pos == state.position;
        let actions = tactical.action_targets.action_targets_at(
            state.entity,
            &state.stats,
            pos,
            !is_stationary,
        );
        let relieves_gridlock = board.own_production.gridlocked
            && unit.starts_on_own_production
            && !state.combat_ineffective
            && !board.own_production.contains((x, y));
        let relieves_battery_site = starts_on_battery_non_indirect
            && !context.battery_sites.contains(&pos)
            && !context.battery_line.contains(&pos);
        let defense_bonus = unit_terrain_defense_bonus(tactical, pos, state.stats.movement_type);
        let on_front_line = context.front_line.contains(&pos);
        let on_battery = state.stats.min_range > 1
            && (context.battery_sites.contains(&pos)
                || is_active_supply_battery_at(tactical, state, pos));
        let on_own_production = board.own_production.contains((x, y));

        // 1. 占領実行（CaptureExecution）
        if actions.can_capture {
            let priority = if relieves_gridlock {
                ActionPriority::ProductionSiteRelief
            } else if is_stationary && relay_units.contains(&state.entity) {
                // 後続が引き継げるため、前線へ押し出して1ターン短縮する。
                ActionPriority::CaptureAdvance
            } else {
                ActionPriority::CaptureExecution
            };
            let front_bonus = if context.front_cities.contains(&pos) {
                FRONT_CITY_CAPTURE_BONUS
            } else {
                0
            };
            best.offer_with(
                (priority, CAPTURE_SCORE + front_bonus),
                || AiCommand::Capture { target_pos: pos },
                || parts([("占領の加点", CAPTURE_SCORE), ("前線の都市", front_bonus)]),
            );
        }

        // 2. 攻撃評価
        for &target in &actions.attackable_targets {
            evaluate_attack_candidate(
                world,
                board,
                context,
                focus_targets,
                unit,
                pos,
                target,
                defense_bonus,
                on_front_line,
                on_battery,
                on_own_production,
                relieves_gridlock,
                vpt_top,
                &mut best,
            );
            // 診断: 間接部隊がその場から撃てる最良の射撃を別に記録する（既定オフ）
            if trace_indirect && is_stationary {
                evaluate_attack_candidate(
                    world,
                    board,
                    context,
                    focus_targets,
                    unit,
                    pos,
                    target,
                    defense_bonus,
                    on_front_line,
                    on_battery,
                    on_own_production,
                    relieves_gridlock,
                    vpt_top,
                    &mut stationary_fire,
                );
            }
        }

        // 3. 合流評価（前線上での合流は前線保持と同格に扱う）
        for &target in &actions.mergeable_targets {
            let Some((merge_score, _)) = assess_merge(world, state, unit.campaign.as_ref(), target)
            else {
                continue;
            };
            let priority = if relieves_gridlock {
                ActionPriority::ProductionSiteRelief
            } else if on_front_line {
                ActionPriority::FavorableLocalTarget
            } else {
                ActionPriority::TacticalMerge
            };
            best.offer_with(
                (priority, merge_score),
                || AiCommand::Merge {
                    target_pos: pos,
                    target_entity: target,
                },
                || parts([("合流の価値", merge_score)]),
            );
        }

        if trace_advance && !on_front_line && !context.is_behind_front(&tactical.map, pos) {
            evaluate_wait_candidate(
                board,
                context,
                unit,
                pos,
                is_stationary,
                actions.can_wait,
                defense_bonus,
                on_front_line,
                on_battery,
                on_own_production,
                relieves_gridlock,
                relieves_battery_site,
                approach_goal,
                distances,
                &mut beyond_front,
            );
        }

        if safe_advance_on && (on_front_line || context.is_behind_front(&tactical.map, pos)) {
            evaluate_wait_candidate(
                board,
                context,
                unit,
                pos,
                is_stationary,
                actions.can_wait,
                defense_bonus,
                context.needed_front.contains(&pos),
                on_battery,
                on_own_production,
                relieves_gridlock,
                relieves_battery_site,
                approach_goal,
                distances,
                &mut rear_wait,
            );
        }

        // 4. 待機・前進・要所保持の評価（前線での待機を優先するのは守る必要のあるマスだけ）
        let holds_front = context.needed_front.contains(&pos);
        evaluate_wait_candidate(
            board,
            context,
            unit,
            pos,
            is_stationary,
            actions.can_wait,
            defense_bonus,
            holds_front,
            on_battery,
            on_own_production,
            relieves_gridlock,
            relieves_battery_site,
            approach_goal,
            distances,
            &mut best,
        );
    }

    // 攻撃も占領もせず待機を選んだ元気な直接攻撃の部隊は、次の手番に占領できる前のマスのうち
    // 次の敵手番に倒されないマスがあれば、そこへ出る（全体の押し上げの局面は使わず、部隊ごとに決める）
    if safe_advance_on {
        safe_advance(world, board, context, unit, rear_wait, &mut best);
    }

    // 待機を選んだ元気な直接攻撃の部隊は、次の敵手番に地上の敵が自軍の拠点の隣へ入れる空きマスがあれば、
    // 倒されない限りそこを塞ぐ
    plug_entry_tile(world, board, context, unit, &mut best);

    // 目標へ近づくだけの航空部隊は、次の手番にその目標を撃てるマス（または多ターン迂回マス）を選ぶ
    air_strike_approach_tile(world, board, unit, approach_goal, &mut best);

    if trace_advance {
        eprintln!(
            "TRACE_KEY_TERRAIN {}",
            serde_json::json!({
                "turn": world.get_resource::<crate::resources::MatchState>().map(|m| m.current_turn_number.0),
                "unit_type": state.stats.unit_type.as_str(),
                "pos": [state.position.x, state.position.y],
                "hp": state.hp,
                "open_front_cells": context.open_front_cells.len(),
                "own": tactical.occupancy.values().filter(|occ| occ.player_id == tactical.player_id).count(),
                "enemies": tactical.enemies.len(),
                "goal": approach_goal.map(|g| [g.x, g.y]),
                "chosen_rank": best.rank().map(|r| format!("{r:?}")),
                "chosen": best.command().map(|c| format!("{c:?}")),
                "beyond_front_rank": beyond_front.rank().map(|r| format!("{r:?}")),
                "beyond_front": beyond_front.command().map(|c| format!("{c:?}")),
            })
        );
    }

    if trace_indirect {
        eprintln!(
            "TRACE_INDIRECT {}",
            serde_json::json!({
                "turn": world.get_resource::<crate::resources::MatchState>().map(|m| m.current_turn_number.0),
                "unit": state.entity.id_bits(),
                "unit_type": state.stats.unit_type.as_str(),
                "pos": [state.position.x, state.position.y],
                "hp": state.hp,
                "chosen_rank": best.rank().map(|r| format!("{r:?}")),
                "chosen": best.command().map(|c| format!("{c:?}")),
                "stationary_fire_rank": stationary_fire.rank().map(|r| format!("{r:?}")),
                "stationary_fire": stationary_fire.command().map(|c| format!("{c:?}")),
            })
        );
    }

    best
}

/// その部隊が敵 `enemy` に、距離 `distance` から損害を与えられるか（乱数の上乗せなし）。
fn can_hit(
    tactical: &TacticalBoard,
    state: &UnitState,
    enemy: &crate::ai::threat::EnemyThreatInfo,
    distance: u32,
) -> bool {
    let Ok(stats) = tactical
        .registry
        .create_unit_stats(&crate::resources::master_data::UnitName(
            enemy.unit_type.as_str().to_owned(),
        ))
    else {
        return false;
    };
    crate::systems::combat::get_expected_damage(
        &state.stats,
        state.hp,
        state.ammo,
        &stats,
        0,
        distance,
        &tactical.registry,
        &tactical.damage_chart,
        false,
    ) > 0
}

/// 安全な航空アプローチ用の敵脅威情報（実到達マスク付き）。
struct AirStrikeThreat<'a> {
    enemy: &'a crate::ai::threat::EnemyThreatInfo,
    stats: crate::components::UnitStats,
    /// 直接攻撃の敵（`min_range <= 1`）が次ターンに到達できるマスの集合。間接攻撃は `None`。
    reach: Option<std::collections::BTreeSet<(usize, usize)>>,
}

/// 航空部隊（`state`）が座標 `(x, y)` で次の敵手番に受けうる総ダメージと損失価値を計算する。
/// 直接攻撃の敵は実到達（`reach`）で脅威を判定し、撃墜時（`damage >= hp`）は機体価格全額を損失とする。
fn eval_air_strike_risk(
    map: &crate::resources::Map,
    registry: &crate::resources::master_data::MasterDataRegistry,
    damage_chart: &crate::resources::DamageChart,
    state: &UnitState,
    threats: &[AirStrikeThreat<'_>],
    (x, y): (usize, usize),
) -> (u32, u64) {
    let damage = threats
        .iter()
        .map(|threat| {
            let enemy = threat.enemy;
            let d = map.distance(x, y, enemy.position.x, enemy.position.y);
            let reaches = if enemy.min_range > 1 {
                (enemy.min_range..=enemy.max_range).contains(&d)
            } else {
                let Some(reach) = threat.reach.as_ref() else {
                    return 0;
                };
                map.get_adjacent(x, y)
                    .into_iter()
                    .any(|adj| adj == (enemy.position.x, enemy.position.y) || reach.contains(&adj))
            };
            if !reaches {
                return 0;
            }
            crate::systems::combat::get_expected_damage(
                &threat.stats,
                enemy.hp,
                enemy.ammo,
                &state.stats,
                0,
                if enemy.min_range > 1 { d } else { 1 },
                registry,
                damage_chart,
                false,
            )
        })
        .sum::<u32>();
    let loss = if damage >= state.hp {
        u64::from(state.stats.cost)
    } else {
        u64::from(state.stats.cost) * u64::from(damage.min(state.hp)) / 100
    };
    (damage.min(state.hp), loss)
}

/// 敵一覧から航空部隊に対する脅威リストを構築する。基礎ダメージが正の直接攻撃敵のみ実到達を計算する。
#[allow(clippy::too_many_arguments)]
fn build_air_strike_threats<'a>(
    map: &crate::resources::Map,
    registry: &crate::resources::master_data::MasterDataRegistry,
    damage_chart: &crate::resources::DamageChart,
    occupancy: &HashMap<(usize, usize), OccupantInfo>,
    player: PlayerId,
    state: &UnitState,
    enemies: &'a [crate::ai::threat::EnemyThreatInfo],
) -> Vec<AirStrikeThreat<'a>> {
    let fallback_enemy_player = PlayerId(if player.0 == 1 { 2 } else { 1 });
    enemies
        .iter()
        .filter(|enemy| enemy.hp > 0)
        .filter_map(|enemy| {
            let stats = registry
                .create_unit_stats(&crate::resources::master_data::UnitName(
                    enemy.unit_type.as_str().to_owned(),
                ))
                .ok()?;
            let d_kind = if enemy.min_range > 1 {
                enemy.min_range
            } else {
                1
            };
            let potential = crate::systems::combat::get_expected_damage(
                &stats,
                enemy.hp,
                enemy.ammo,
                &state.stats,
                0,
                d_kind,
                registry,
                damage_chart,
                false,
            );
            if potential == 0 {
                return None;
            }
            let reach = if enemy.min_range <= 1 {
                let enemy_owner = occupancy
                    .get(&(enemy.position.x, enemy.position.y))
                    .map_or(fallback_enemy_player, |occ| occ.player_id);
                Some(calculate_reachable_tiles(
                    map,
                    occupancy,
                    (enemy.position.x, enemy.position.y),
                    stats.movement_type,
                    enemy.max_movement,
                    stats.max_fuel,
                    enemy_owner,
                    enemy.unit_type,
                    registry,
                ))
            } else {
                None
            };
            Some(AirStrikeThreat {
                enemy,
                stats,
                reach,
            })
        })
        .collect()
}

/// 目標へ近づくだけの待機を選んだ航空部隊（直接攻撃）は、今手番に目標の隣へ動けるならそこから撃つ
/// （次の敵手番に受けうる損害の価値が最小のマスから。それが与える価値を上回るなら撃たない）。撃たなければ、
/// 待機先を「次の手番にその目標の隣の空きマスへ
/// 実際に動ける（今の盤面の ZOC・占有で求める）マス」から、受けうる損害の価値が小さい順（同じなら目標に
/// 近い順）に選ぶ。損害は、間接攻撃の敵は今の位置からの射程、直接攻撃の敵は「移動力＋1」以内で、基礎ダメージ。
///
/// 根拠（人間戦 T10〜T13）: 人間の爆撃機は (3,4) → 海側の (0,9) → 敵の後ろの (4,12) と回り込み、T11 から
/// 砲台・重自走砲を撃ち続けた。V4 は目標の砲台 (4,11) へ直線距離で近い (3,8)（敵の前線の隣）へ出て、
/// 次の手番も ZOC で止まり、砲台に届くのは T12〜T13（T10 の人間の盤面から V4 が T14 まで指す 12 seed）。
fn air_strike_approach_tile(
    world: &World,
    board: &SmallMapBoard,
    unit: &SmallMapUnit,
    approach_goal: Option<GridPosition>,
    best: &mut BestAction,
) {
    let state = &unit.state;
    if state.stats.movement_type != crate::resources::MovementType::Air
        || state.stats.min_range > 1
        || state.stats.can_capture
        || state.combat_ineffective
    {
        return;
    }
    let (Some(goal), Some((rank, AiCommand::Wait { target_pos }))) =
        (approach_goal, best.rank().zip(best.command().cloned()))
    else {
        return;
    };
    let tactical = &board.tactical;
    let map = &tactical.map;
    let player = tactical.player_id;
    // 目標は敵のいるマス
    if !tactical.enemies.iter().any(|enemy| enemy.position == goal) {
        return;
    }
    let origin = (state.position.x, state.position.y);
    // 目標の隣の空きマス（攻撃する位置）
    let strike_tiles = map
        .get_adjacent(goal.x, goal.y)
        .into_iter()
        .filter(|cell| *cell == origin || !tactical.occupancy.contains_key(cell))
        .collect::<Vec<_>>();
    if strike_tiles.is_empty() {
        return;
    }
    // 自分が元の位置からいなくなった盤面の占有（次の手番の移動に使う）
    let mut occupancy = tactical.occupancy.clone();
    occupancy.remove(&origin);
    let reach = |from: (usize, usize)| {
        calculate_reachable_tiles(
            map,
            &occupancy,
            from,
            state.stats.movement_type,
            state.stats.max_movement,
            state.fuel,
            player,
            state.stats.unit_type,
            &tactical.registry,
        )
    };
    let threats = build_air_strike_threats(
        map,
        &tactical.registry,
        &tactical.damage_chart,
        &tactical.occupancy,
        player,
        state,
        &tactical.enemies,
    );
    let eval_risk = |cell: (usize, usize)| -> (u32, u64) {
        eval_air_strike_risk(
            map,
            &tactical.registry,
            &tactical.damage_chart,
            state,
            &threats,
            cell,
        )
    };
    let loss_at = |cell: (usize, usize)| -> u64 { eval_risk(cell).1 };
    let target = world.iter_entities().find(|e| {
        e.get::<GridPosition>() == Some(&goal)
            && e.get::<crate::components::Faction>()
                .is_some_and(|f| f.0 != player)
            && e.get::<crate::components::Health>()
                .is_some_and(|h| h.current > 0)
    });
    let dealt = target
        .and_then(|t| {
            let stats = t.get::<crate::components::UnitStats>()?;
            let hp = t.get::<crate::components::Health>()?.current;
            let defense = map.get_terrain(goal.x, goal.y).map_or(0, |terrain| {
                tactical.registry.get_terrain_defense_bonus(terrain)
            });
            let damage = crate::systems::combat::get_expected_damage(
                &state.stats,
                state.hp,
                state.ammo,
                stats,
                defense,
                1,
                &tactical.registry,
                &tactical.damage_chart,
                false,
            );
            Some(u64::from(stats.cost) * u64::from(damage.min(hp)) / 100)
        })
        .unwrap_or(0);
    // 今手番に目標の隣へ動けるなら、そこから撃つ（進軍の経路で移動候補が絞られた部隊も、目標は撃てる）。
    // 受けうる損害の価値が最小のマスから撃ち、それが与える価値を上回る（または撃墜される）なら撃たない
    // 独自に到達圏を探索する経路も、この手番の射点と待機先には帰投燃料を確保する。
    let mut now = reach(origin);
    now.retain(|&tile| board.preserves_return_fuel(state, tile));
    let strike_now = strike_tiles
        .iter()
        .copied()
        .filter(|tile| now.contains(tile))
        .min_by_key(|&(x, y)| (loss_at((x, y)), y, x));
    if let (Some((x, y)), Some(target)) = (strike_now, target) {
        let (dmg, loss) = eval_risk((x, y));
        if dmg < state.hp && dealt >= loss {
            best.replace(
                rank,
                AiCommand::Attack {
                    target_pos: GridPosition { x, y },
                    target_entity: target.id(),
                },
                OverrideRule::StrikeFromSafestTile,
            );
            return;
        }
    }
    // 近づく: 次の手番に目標を撃てるマスのうち、受けうる損害の価値が最小のマス（同じなら目標に近い順）。
    // 待機先で撃墜されず、かつ「待機先損失 + 次ターン最小射点損失 <= 与損害価値」のみ許可する。
    let strikes_next_turn_min_loss = |cell: (usize, usize)| -> Option<u64> {
        let next = reach(cell);
        strike_tiles
            .iter()
            .filter(|tile| next.contains(tile))
            .map(|&tile| loss_at(tile))
            .min()
    };
    let mut waitable = now
        .iter()
        .copied()
        .filter(|cell| *cell == origin || !tactical.occupancy.contains_key(cell))
        .filter(|&(x, y)| {
            tactical
                .action_targets
                .action_targets_at(
                    state.entity,
                    &state.stats,
                    GridPosition { x, y },
                    (x, y) != origin,
                )
                .can_wait
        })
        .collect::<Vec<_>>();
    waitable.sort_unstable();
    let mut candidates = waitable
        .iter()
        .copied()
        .filter_map(|cell| {
            let min_strike_loss = strikes_next_turn_min_loss(cell)?;
            let (dmg, wait_loss) = eval_risk(cell);
            if dmg >= state.hp || wait_loss + min_strike_loss > dealt {
                return None;
            }
            Some((
                wait_loss,
                map.distance(cell.0, cell.1, goal.x, goal.y),
                cell,
            ))
        })
        .collect::<Vec<_>>();
    candidates.sort_by_key(|&(loss, d, (x, y))| (loss, d, y, x));
    let current = (target_pos.x, target_pos.y);
    let current_ok = strikes_next_turn_min_loss(current).is_some_and(|min_strike_loss| {
        let (dmg, wait_loss) = eval_risk(current);
        dmg < state.hp && wait_loss + min_strike_loss <= dealt
    });
    if let Some(&(loss, _, (x, y))) = candidates.first()
        && (!current_ok || loss < loss_at(current))
    {
        best.replace(
            rank,
            AiCommand::Wait {
                target_pos: GridPosition { x, y },
            },
            OverrideRule::SafeApproach,
        );
        return;
    }

    // 1ターン先で目標に届かないとき、2ターン先到達圏(ring1)や非 ZOC 安全マスへの多ターン迂回を選ぶ。
    if candidates.is_empty()
        && !current_ok
        && let Some((x, y)) = pick_multi_turn_air_detour(
            map,
            &occupancy,
            player,
            state,
            &strike_tiles,
            &waitable,
            current,
            dealt,
            &reach,
            &eval_risk,
        )
    {
        best.replace(
            rank,
            AiCommand::Wait {
                target_pos: GridPosition { x, y },
            },
            OverrideRule::AirDetour,
        );
    }
}

/// 1 ターン先で目標を撃てないときの多ターン迂回先を選ぶ（2 ターン先到達圏 `ring1` 優先、
/// 次いで敵 ZOC に掛からない安全マスを優先して目標側へ近づける）。
#[allow(clippy::too_many_arguments)]
fn pick_multi_turn_air_detour(
    map: &crate::resources::Map,
    occupancy: &HashMap<(usize, usize), OccupantInfo>,
    player: PlayerId,
    state: &UnitState,
    strike_tiles: &[(usize, usize)],
    waitable: &[(usize, usize)],
    current: (usize, usize),
    dealt: u64,
    reach: &impl Fn((usize, usize)) -> std::collections::BTreeSet<(usize, usize)>,
    eval_risk: &impl Fn((usize, usize)) -> (u32, u64),
) -> Option<(usize, usize)> {
    let min_strike_loss_at = |cell: (usize, usize)| -> Option<u64> {
        let next = reach(cell);
        strike_tiles
            .iter()
            .filter(|tile| next.contains(tile))
            .map(|&tile| eval_risk(tile).1)
            .min()
    };
    let mut ring1 = Vec::new();
    for y in 0..map.height {
        for x in 0..map.width {
            let cell = (x, y);
            if occupancy.contains_key(&cell) {
                continue;
            }
            if !strike_tiles
                .iter()
                .any(|&(sx, sy)| map.distance(x, y, sx, sy) <= state.stats.max_movement)
            {
                continue;
            }
            let Some(min_strike_loss) = min_strike_loss_at(cell) else {
                continue;
            };
            let (dmg, wait_loss) = eval_risk(cell);
            if dmg < state.hp && wait_loss + min_strike_loss <= dealt {
                ring1.push(cell);
            }
        }
    }
    let min_dist_to = |cell: (usize, usize), targets: &[(usize, usize)]| -> u32 {
        targets
            .iter()
            .map(|&(tx, ty)| map.distance(cell.0, cell.1, tx, ty))
            .min()
            .unwrap_or(u32::MAX)
    };
    let safe_waitable = waitable
        .iter()
        .copied()
        .filter(|&cell| {
            let (dmg, loss) = eval_risk(cell);
            dmg < state.hp && loss <= dealt
        })
        .collect::<Vec<_>>();

    // ステップ A: 2ターン先到達圏 (ring1) へ次ターンで確実に入れるマス
    if !ring1.is_empty() {
        let mut eta2 = safe_waitable
            .iter()
            .copied()
            .filter(|&cell| {
                let next = reach(cell);
                ring1.iter().any(|r| next.contains(r))
            })
            .map(|cell| {
                let (_, loss) = eval_risk(cell);
                (loss, min_dist_to(cell, &ring1), cell.1, cell.0, cell)
            })
            .collect::<Vec<_>>();
        eta2.sort_unstable();
        if let Some(&(_, _, _, _, chosen)) = eta2.first()
            && chosen != current
        {
            return Some(chosen);
        }
    }

    // ステップ B: 3ターン以上かかる場合、敵 ZOC に掛からない安全な外周マスを優先して近づく
    let targets = if ring1.is_empty() {
        strike_tiles
    } else {
        ring1.as_slice()
    };
    let zoc_key = |cell: (usize, usize)| {
        let in_zoc = crate::systems::movement::is_enemy_zoc(map, occupancy, player, cell.0, cell.1);
        let (_, loss) = eval_risk(cell);
        (in_zoc, loss, min_dist_to(cell, targets), cell.1, cell.0)
    };
    let best_fallback = safe_waitable.into_iter().min_by_key(|&c| zoc_key(c))?;
    let (cur_dmg, cur_loss) = eval_risk(current);
    let current_unsafe = cur_dmg >= state.hp || cur_loss > dealt;
    if best_fallback != current && (current_unsafe || zoc_key(best_fallback) < zoc_key(current)) {
        Some(best_fallback)
    } else {
        None
    }
}

/// 侵入口を塞ぐ: 攻撃も占領もせず待機を選んだ元気な直接攻撃の地上部隊（守る必要のある前線のマスで待つ
/// 部隊と、強制保持の部隊は除く。占領に向かう部隊は、選んだ待機のマスより占領先から遠いマスは塞がない）は、
/// 次の敵手番に地上の敵が止まれる「自軍の拠点の隣の空きマス」（侵入口）のうち、その部隊が今手番に待機でき、置いても次の敵手番に倒されないマスがあれば、そこで待機する。
/// 複数あれば、届く敵の多いマスを先にする。自軍の生産施設の上は塞がない（生産の枠を空けておく）。
///
/// 根拠（人間の購入列を強制した通し対局 12 局、T7〜T13）: 森の奥（y≤6）へ新たに入った敵のうち、
/// 森の敵の隣の空いた y=6 のマスへ入ったのが 37 件で、そのうち 28 件は、そのマスへ届く HP61 以上の歩兵が
/// その手番に待機で終わっていた（多くは1つ後ろの行）。人間戦 T6 では人間が後ろの (9,3) の歩兵で (9,6) を
/// 塞ぎ、V4 は (9,3) で待機した。V4 の手番に同じ塞ぎを強制すると、敵手番の後の y≤6 の敵は 12 seed 平均で
/// 0.92 → 0.00、敵手番に失った自軍は 3.67 → 3.00（人間の命令の再生は 2.92）。座標・手番・調整定数は使わない。
fn plug_entry_tile(
    world: &World,
    board: &SmallMapBoard,
    context: &KeyTerrainContext,
    unit: &SmallMapUnit,
    best: &mut BestAction,
) {
    let state = &unit.state;
    if state.stats.movement_type == crate::resources::MovementType::Air
        || state.stats.min_range > 1
        || state.combat_ineffective
        || unit.is_forced_hold
    {
        return;
    }
    let Some((rank, AiCommand::Wait { target_pos })) = best.rank().zip(best.command().cloned())
    else {
        return;
    };
    let holds_needed = context.needed_front.contains(&target_pos);
    if holds_needed {
        return;
    }
    let tactical = &board.tactical;
    let map = &tactical.map;
    let player = tactical.player_id;
    let own_sites = tactical
        .properties
        .iter()
        .filter(|(_, _, owner)| *owner == Some(player))
        .map(|(pos, ..)| (pos.x, pos.y))
        .collect::<HashSet<_>>();
    let stops = safe_advance::ground_enemy_stops(world, player);
    // 移動できるマス全体から探す（進軍の経路で候補が1マスに絞られた部隊も、塞ぐマスへは動ける）
    let origin = (state.position.x, state.position.y);
    let reachable = calculate_reachable_tiles(
        map,
        &tactical.occupancy,
        origin,
        state.stats.movement_type,
        state.stats.max_movement,
        state.fuel,
        player,
        state.stats.unit_type,
        &tactical.registry,
    )
    .into_iter()
    .filter(|cell| *cell == origin || !tactical.occupancy.contains_key(cell))
    .filter(|&(x, y)| {
        tactical
            .action_targets
            .action_targets_at(
                state.entity,
                &state.stats,
                GridPosition { x, y },
                (x, y) != origin,
            )
            .can_wait
    });
    let plug = PlugEntry {
        map,
        own_sites: &own_sites,
        is_own_production: &|cell| board.own_production.contains(cell),
        stops: &stops,
    };
    let candidates = plug.candidates(
        reachable,
        (target_pos.x, target_pos.y),
        unit.capture_contract.map(|contract| contract.target),
    );
    if let Some((x, y)) = candidates
        .into_iter()
        .find(|&(x, y)| safe_advance::survives(world, player, state.entity, GridPosition { x, y }))
    {
        best.replace(
            rank,
            AiCommand::Wait {
                target_pos: GridPosition { x, y },
            },
            OverrideRule::PlugEntry,
        );
    }
}

/// 侵入口の判定（[`plug_entry_tile`] の盤面の事実だけを使う部分）。
struct PlugEntry<'a> {
    map: &'a crate::resources::Map,
    /// 自軍の拠点のマス
    own_sites: &'a HashSet<(usize, usize)>,
    is_own_production: &'a dyn Fn((usize, usize)) -> bool,
    /// 次の敵手番に地上の敵が止まれる空きマスと、届く敵の数
    stops: &'a HashMap<(usize, usize), u32>,
}

impl PlugEntry<'_> {
    /// 侵入口なら届く敵の数、そうでなければ 0。侵入口: 敵が止まれる、自軍の拠点の隣の空きマス
    /// （自軍の生産施設の上は除く）。
    fn enemies_at(&self, cell: (usize, usize)) -> u32 {
        if (self.is_own_production)(cell)
            || !self
                .map
                .get_adjacent(cell.0, cell.1)
                .iter()
                .any(|next| self.own_sites.contains(next))
        {
            return 0;
        }
        self.stops.get(&cell).copied().unwrap_or(0)
    }

    /// 待機先 `wait` の代わりに塞ぐマスの候補（届く敵の多い順、同数なら位置の順）。`wait` がすでに
    /// 侵入口なら空。占領先 `capture_goal` がある部隊は、`wait` より占領先から遠いマスを候補にしない。
    fn candidates(
        &self,
        tiles: impl IntoIterator<Item = (usize, usize)>,
        wait: (usize, usize),
        capture_goal: Option<GridPosition>,
    ) -> Vec<(usize, usize)> {
        if self.enemies_at(wait) > 0 {
            return Vec::new();
        }
        let keeps_capture_pace = |cell: (usize, usize)| {
            capture_goal.is_none_or(|goal| {
                self.map.distance(cell.0, cell.1, goal.x, goal.y)
                    <= self.map.distance(wait.0, wait.1, goal.x, goal.y)
            })
        };
        let mut candidates = tiles
            .into_iter()
            .map(|cell| (self.enemies_at(cell), cell))
            .filter(|&(enemies, cell)| enemies > 0 && keeps_capture_pace(cell))
            .collect::<Vec<_>>();
        candidates.sort_by_key(|&(enemies, (x, y))| (std::cmp::Reverse(enemies), y, x));
        candidates.into_iter().map(|(_, cell)| cell).collect()
    }
}

/// 安全な前進。最良の手が待機（守る必要のある前線のマス以外）になった
/// 元気な部隊（航空部隊を除く）は、次の手番に占領・攻撃できる前のマスのうち、次の敵手番に倒されない
/// 最初のマスへ待機先を替える。優先度と評価値は元の待機のまま。
/// - 直接攻撃の部隊: 前線より先で、占領できる拠点の上か隣（占領できる部隊だけ）か、攻撃できる敵の隣へ
///   次の手番に届くマス。拠点や敵に近い順、地形防御の高い順に試す。
/// - 間接部隊: 次の手番に動かずに撃てる敵が射程に入るマス（射程に入る敵の多い順、地形防御の高い順）。
///   今の待機先ですでに敵が射程に入るなら動かさない。
///
/// 安全な前のマスがなく、最良の待機が前線より先の倒されるマスなら、前線上か自陣側での最良の待機
/// （`rear_wait`）に替える（人間は倒されるマスへ待機で出ない）。
fn safe_advance(
    world: &World,
    board: &SmallMapBoard,
    context: &KeyTerrainContext,
    unit: &SmallMapUnit,
    rear_wait: BestAction,
    best: &mut BestAction,
) {
    let state = &unit.state;
    if state.stats.movement_type == crate::resources::MovementType::Air || state.combat_ineffective
    {
        return;
    }
    let Some((rank, AiCommand::Wait { target_pos })) = best.rank().zip(best.command().cloned())
    else {
        return;
    };
    let holds_needed = context.needed_front.contains(&target_pos);
    if holds_needed {
        return;
    }
    let tactical = &board.tactical;
    let player = tactical.player_id;
    let map = &tactical.map;
    let indirect = state.stats.min_range > 1;
    // 攻撃できる敵（直接攻撃は隣から、間接攻撃は最小射程から）
    let targets = tactical
        .enemies
        .iter()
        .filter(|enemy| {
            can_hit(
                tactical,
                state,
                enemy,
                if indirect { state.stats.min_range } else { 1 },
            )
        })
        .map(|enemy| enemy.position)
        .collect::<Vec<_>>();
    let in_range = |pos: GridPosition| {
        targets
            .iter()
            .filter(|t| {
                (state.stats.min_range..=state.stats.max_range)
                    .contains(&map.distance(pos.x, pos.y, t.x, t.y))
            })
            .count()
    };
    // 占領できる拠点（自軍の所有でない、占領できる部隊だけ）
    let capturable = if state.stats.can_capture {
        tactical
            .properties
            .iter()
            .filter(|(_, _, owner)| *owner != Some(player))
            .map(|(pos, ..)| *pos)
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let nearest = |pos: GridPosition, cells: &[GridPosition]| {
        cells
            .iter()
            .map(|c| map.distance(pos.x, pos.y, c.x, c.y))
            .min()
            .unwrap_or(u32::MAX)
    };
    // 間接攻撃の前進先に敵の生産拠点を含める: 敵の空いた生産拠点には次の敵手番に部隊が
    // 出うるので、そこを射程に入れるマスも前進先にする（今いる敵の射程を優先する）
    let sites = if indirect {
        safe_advance::free_enemy_sites(world, player)
    } else {
        Vec::new()
    };
    let sites_in_range = |pos: GridPosition| {
        sites
            .iter()
            .filter(|site| {
                (state.stats.min_range..=state.stats.max_range)
                    .contains(&map.distance(pos.x, pos.y, site.x, site.y))
            })
            .count()
    };
    if indirect && in_range(target_pos) + sites_in_range(target_pos) > 0 {
        return;
    }
    let mut candidates = unit
        .candidate_tiles
        .iter()
        .map(|&(x, y)| GridPosition { x, y })
        .filter(|&pos| {
            pos != state.position
                && !board.own_production.contains((pos.x, pos.y))
                && tactical
                    .action_targets
                    .action_targets_at(state.entity, &state.stats, pos, true)
                    .can_wait
        })
        .filter_map(|pos| {
            let defense = std::cmp::Reverse(terrain_defense_bonus(tactical, pos));
            if indirect {
                let (enemies, sites) = (in_range(pos) as u32, sites_in_range(pos) as u32);
                (enemies + sites > 0)
                    .then_some((((u32::MAX - enemies, u32::MAX - sites), defense), pos))
            } else {
                if context.front_line.contains(&pos) || context.is_behind_front(map, pos) {
                    return None;
                }
                let to_property = nearest(pos, &capturable);
                let to_enemy = nearest(pos, &targets);
                let objective = to_property <= 1 || to_enemy <= state.stats.max_movement + 1;
                objective.then_some((((to_property.min(to_enemy), 0), defense), pos))
            }
        })
        .collect::<Vec<_>>();
    // 同じ評価のマスは、敵の首都に近い（前の）マスを先にする。
    // 前へ出るのは次の手番に敵へ届くためで、行の小さい順（後ろのマス）で決めると前進の目的に反する
    let capitals = tactical
        .properties
        .iter()
        .filter(|(_, terrain, owner)| {
            *terrain == crate::resources::Terrain::Capital && owner.is_some_and(|o| o != player)
        })
        .map(|(position, ..)| *position)
        .collect::<Vec<_>>();
    let front = |pos: GridPosition| -> u32 {
        capitals
            .iter()
            .map(|capital| map.distance(pos.x, pos.y, capital.x, capital.y))
            .min()
            .unwrap_or(0)
    };
    candidates.sort_by_key(|&((key, defense), pos)| (key, defense, front(pos), pos.y, pos.x));
    let survives = |tile: GridPosition| safe_advance::survives(world, player, state.entity, tile);
    if let Some((_, tile)) = candidates.into_iter().find(|&(_, tile)| survives(tile)) {
        best.replace(
            rank,
            AiCommand::Wait { target_pos: tile },
            OverrideRule::SafeAdvance,
        );
        return;
    }
    // 安全な前のマスがない: 前線より先の倒されるマスへは出ない
    let forward =
        !context.front_line.contains(&target_pos) && !context.is_behind_front(map, target_pos);
    if forward
        && !survives(target_pos)
        && let Some((rear_rank, command)) = rear_wait.into_inner()
    {
        best.replace(rear_rank, command, OverrideRule::StayBehindFront);
    }
}

/// 直接攻撃の非占領ユニット `state` について、
/// 敵ごとの「（期待与損害価値 − 期待反撃価値）÷ 到達ターン数」を計算し、上位 2 件 `(GridPosition, vpt)` を返す。
fn top_two_vpt_enemies(
    world: &World,
    board: &SmallMapBoard,
    unit: &SmallMapUnit,
) -> [(Option<GridPosition>, u64); 2] {
    let tactical = &board.tactical;
    let state = &unit.state;
    if state.stats.can_capture || state.stats.min_range > 1 {
        return [(None, 0), (None, 0)];
    }
    const MEAN_BONUS: u32 = 5;
    const DEFAULT_MAX_HP: u32 = 100;
    let a_max_hp = world
        .get::<crate::components::Health>(state.entity)
        .map_or(DEFAULT_MAX_HP, |h| h.max)
        .max(1);
    let is_air = state.stats.movement_type == crate::resources::MovementType::Air;
    let origin = (state.position.x, state.position.y);
    let mut top = [(None, 0_u64), (None, 0_u64)];
    for enemy in &tactical.enemies {
        if enemy.hp == 0 {
            continue;
        }
        let attackable_this_turn = unit.candidate_tiles.iter().any(|&(x, y)| {
            ((x, y) == origin || !tactical.occupancy.contains_key(&(x, y)))
                && tactical
                    .map
                    .distance(x, y, enemy.position.x, enemy.position.y)
                    == 1
        });
        let turns = if attackable_this_turn {
            1
        } else if is_air && state.stats.max_movement > 0 {
            // 今手番に攻撃できない敵（ZOCや経路封鎖を含む）は、距離が近くても最短2ターン先として扱う。
            let d = tactical.map.distance(
                state.position.x,
                state.position.y,
                enemy.position.x,
                enemy.position.y,
            );
            d.saturating_sub(1)
                .div_ceil(state.stats.max_movement)
                .max(2)
        } else {
            // 地上ユニットは今手番（1ターン）で実際に攻撃できる敵だけを高価値比較に使う。
            continue;
        };
        let Ok(e_stats) =
            tactical
                .registry
                .create_unit_stats(&crate::resources::master_data::UnitName(
                    enemy.unit_type.as_str().to_owned(),
                ))
        else {
            continue;
        };
        let defense = tactical
            .map
            .get_terrain(enemy.position.x, enemy.position.y)
            .map_or(0, |t| tactical.registry.get_terrain_defense_bonus(t));
        let base_dmg = crate::systems::combat::get_expected_damage(
            &state.stats,
            state.hp,
            state.ammo,
            &e_stats,
            defense,
            1,
            &tactical.registry,
            &tactical.damage_chart,
            false,
        );
        if base_dmg == 0 {
            continue;
        }
        let dealt = u64::from(e_stats.cost) * u64::from((base_dmg + MEAN_BONUS).min(enemy.hp))
            / u64::from(DEFAULT_MAX_HP);
        let counter_val = if e_stats.min_range <= 1 && e_stats.max_range >= 1 {
            let c_base = crate::systems::combat::get_expected_damage(
                &e_stats,
                enemy.hp,
                enemy.ammo,
                &state.stats,
                0,
                1,
                &tactical.registry,
                &tactical.damage_chart,
                true,
            );
            if c_base > 0 {
                u64::from(state.stats.cost) * u64::from((c_base + MEAN_BONUS).min(state.hp))
                    / u64::from(a_max_hp)
            } else {
                0
            }
        } else {
            0
        };
        let vpt = dealt.saturating_sub(counter_val) / u64::from(turns);
        if vpt > top[0].1 {
            top[1] = top[0];
            top[0] = (Some(enemy.position), vpt);
        } else if vpt > top[1].1 {
            top[1] = (Some(enemy.position), vpt);
        }
    }
    top
}

/// ユニットが今ターン非戦闘時に近づくべき目標座標を決定する。
fn resolve_approach_goal(
    board: &SmallMapBoard,
    context: &KeyTerrainContext,
    unit: &SmallMapUnit,
    distances: &mut ApproachDistances,
    vpt_top: [(Option<GridPosition>, u64); 2],
) -> Option<GridPosition> {
    let state = &unit.state;
    // 損耗ユニットは最寄り修理拠点へ向かう。
    if state.combat_ineffective && !unit.repair_sites.is_empty() {
        return unit
            .repair_sites
            .iter()
            .copied()
            .min_by_key(|&pos| distances.turns(&state.stats, state.position, pos, 0));
    }
    // 占領契約がある場合はその目標へ向かう。
    if let Some(contract) = unit.capture_contract {
        return Some(contract.target);
    }
    // 間接ユニットは砲座都市→砲列ライン(前線2マス後ろ)へ展開する。
    if state.stats.min_range > 1 {
        if !context.open_battery_sites.is_empty() {
            return context
                .open_battery_sites
                .iter()
                .copied()
                .min_by_key(|&pos| distances.turns(&state.stats, state.position, pos, 0));
        }
        if !context.open_battery_line.is_empty() {
            return context
                .open_battery_line
                .iter()
                .copied()
                .min_by_key(|&pos| distances.turns(&state.stats, state.position, pos, 0));
        }
        return context
            .front_line
            .iter()
            .copied()
            .min_by_key(|&pos| distances.turns(&state.stats, state.position, pos, 0));
    }
    // 歩兵・直接ユニットは通常時は空いている前線ライン、前線がほぼ埋まっていて近くに空きがない場合は最寄り敵へ向かう。
    let front_line_solid = !context.front_line.is_empty() && context.open_front_cells.len() <= 2;
    let has_nearby_open_front = context.open_front_cells.iter().any(|&p| {
        board
            .tactical
            .map
            .distance(state.position.x, state.position.y, p.x, p.y)
            <= 2
    });
    if state.stats.can_capture
        && !context.open_front_cells.is_empty()
        && (!front_line_solid || has_nearby_open_front)
    {
        return context
            .open_front_cells
            .iter()
            .copied()
            .min_by_key(|&pos| distances.turns(&state.stats, state.position, pos, 0));
    }
    if let Some(pos) = vpt_top[0].0 {
        return Some(pos);
    }
    board
        .tactical
        .enemies
        .iter()
        // 安全な前進: その部隊が損害を与えられない敵は目標にしない
        .filter(|enemy| can_hit(&board.tactical, state, enemy, state.stats.min_range.max(1)))
        .map(|enemy| enemy.position)
        .min_by_key(|&pos| {
            board
                .tactical
                .map
                .distance(state.position.x, state.position.y, pos.x, pos.y)
        })
}

/// 攻撃候補の評価。マクロ（要所上・砲座・自陣防衛）をミクロの局地攻撃より上位に置く。
#[allow(clippy::too_many_arguments)]
fn evaluate_attack_candidate(
    world: &World,
    board: &SmallMapBoard,
    context: &KeyTerrainContext,
    focus_targets: &HashSet<Entity>,
    unit: &SmallMapUnit,
    pos: GridPosition,
    target: Entity,
    defense_bonus: u32,
    on_front_line: bool,
    on_battery: bool,
    on_own_production: bool,
    relieves_gridlock: bool,
    vpt_top: [(Option<GridPosition>, u64); 2],
    best: &mut BestAction,
) {
    let tactical = &board.tactical;
    let state = &unit.state;
    let Some(exchange) = crate::ai::pruning::evaluate_attack_exchange(
        world,
        state.entity,
        target,
        pos,
        &tactical.damage_chart,
    ) else {
        return;
    };
    let Some(attack) = assess_attack(world, tactical, state, target, &exchange) else {
        return;
    };

    let is_survivable_lethal =
        attack.expected_damage >= attack.target_hp && exchange.expected_counter_damage < state.hp;
    let post_counter_hp = state.hp.saturating_sub(exchange.expected_counter_damage);

    let post_attack_loss = if state.stats.movement_type == crate::resources::MovementType::Air {
        air_post_attack_expected_loss_value(
            tactical,
            state,
            pos,
            post_counter_hp,
            defense_bonus,
            attack.target_position,
            attack.expected_damage,
        )
    } else if state.stats.min_range <= 1 {
        crate::ai::threat::post_attack_expected_loss_value(
            &tactical.map,
            (pos.x, pos.y),
            state.stats.unit_type,
            state.stats.cost,
            post_counter_hp,
            defense_bonus,
            attack.target_position,
            attack.expected_damage,
            &tactical.enemies,
            &tactical.damage_chart,
            &tactical.registry,
        )
    } else {
        0
    };

    // 航空機の大幅赤字特攻は抑止する。
    if state.stats.movement_type == crate::resources::MovementType::Air
        && post_attack_loss > (exchange.damage_value_dealt as i32).saturating_mul(2)
        && post_attack_loss - (exchange.damage_value_dealt as i32) >= AIR_SURPLUS_LOSS_THRESHOLD
    {
        return;
    }

    let enemy_behind_front = context.is_behind_front(&tactical.map, attack.target_position);
    let enemy_on_front_line = context.front_line.contains(&attack.target_position);
    let favorable = exchange.is_favorable_matchup();

    // 歩兵が平地等で反撃死・大損するだけの非致死・不利交換は無謀なので除外する（自陣防衛は除く）。
    if state.stats.can_capture
        && !enemy_behind_front
        && !on_front_line
        && !favorable
        && !is_survivable_lethal
    {
        return;
    }
    // 陣地線の外で殴る歩兵は、倒しきれるか、
    // 与える損害の価値が攻撃後に敵手番で受ける損害の見込みを上回るときだけ攻撃する。
    // 倒しきれずに平地へ取り残された歩兵は次の敵手番に倒されやすい。
    if state.stats.can_capture
        && !enemy_behind_front
        && !on_front_line
        && !is_survivable_lethal
        && (exchange.damage_value_dealt as i32) <= post_attack_loss
    {
        return;
    }

    let front_line_solid = !context.front_line.is_empty() && context.open_front_cells.len() <= 2;
    let supported_beyond_front = front_line_solid
        && !context.is_behind_front(&tactical.map, pos)
        && !on_front_line
        && tactical.occupancy.iter().any(|(&(ox, oy), occ)| {
            occ.player_id == tactical.player_id
                && (ox, oy) != (state.position.x, state.position.y)
                && tactical.map.distance(pos.x, pos.y, ox, oy) == 1
        });

    let priority = if relieves_gridlock {
        ActionPriority::ProductionSiteRelief
    } else if state.stats.min_range > 1 {
        // 間接ユニット: 射程に応じた理想砲座帯（前線1〜2マス後ろ）では最優先射撃。
        // 届かない後方からの低価値射撃は、理想砲座帯への前進を優先させる。
        let min_dist_to_front = context
            .front_line
            .iter()
            .map(|f| tactical.map.distance(pos.x, pos.y, f.x, f.y))
            .min()
            .unwrap_or(u32::MAX);
        let max_ideal_dist = state.stats.max_range.saturating_sub(2).clamp(1, 2);
        let in_ideal_battery_band = on_battery
            || (context.is_behind_front(&tactical.map, pos)
                && (1..=max_ideal_dist).contains(&min_dist_to_front));
        if in_ideal_battery_band
            || exchange.damage_value_dealt >= 4_000
            || (is_survivable_lethal && (enemy_behind_front || enemy_on_front_line))
        {
            if on_battery || pos == state.position {
                ActionPriority::AssaultSupportFire
            } else {
                ActionPriority::AssaultStrike
            }
        } else if min_dist_to_front > BATTERY_MIN_RANGE {
            // y=3,4等の砲列帯より後方からは、高価値目標・前線緊急排除でない限り砲列ラインへの前進(RouteAdvance)を優先する。
            ActionPriority::Normal
        } else {
            ActionPriority::FavorableLocalTarget
        }
    } else if enemy_behind_front
        && (favorable || is_survivable_lethal || attack.expected_damage >= 35)
    {
        // 前線より自陣側に侵入した敵は優先排除する。
        ActionPriority::AssaultSupportFire
    } else if on_front_line && (favorable || is_survivable_lethal) {
        // 前線防衛線（森など）上からの攻撃。
        ActionPriority::AssaultStrike
    } else if supported_beyond_front
        && ((!state.stats.can_capture
            && exchange.expected_counter_damage < state.hp
            && (is_survivable_lethal
                || (favorable && (exchange.damage_value_dealt as i32) * 2 >= post_attack_loss)))
            || ((favorable || is_survivable_lethal)
                && (exchange.damage_value_dealt as i32) > post_attack_loss))
    {
        // 黒字のみ前線一歩先へ押し出す。
        ActionPriority::FavorableStrategicTarget
    } else if enemy_on_front_line && is_survivable_lethal {
        // 前線ライン上の敵を仕留め切るトドメ。
        ActionPriority::FavorableStrategicTarget
    } else if favorable || is_survivable_lethal {
        // 通常の有利・致死攻撃（後続の届かない歩兵や直接ユニット）。
        ActionPriority::StrategicTargetFallback
    } else if on_front_line && exchange.expected_counter_damage < state.hp {
        // 前線上での反撃死しない削り攻撃。
        ActionPriority::StrategicTargetFallback
    } else {
        return;
    };

    // 非占領の直接攻撃ユニットが、自陣防衛以外の安い敵へ攻撃するとき、
    // 別の敵に対する1ターンあたりの正味期待交換価値の方が高ければ、確定撃破の無条件引き上げを止め、
    // 高価値目標への削りや前進（`RouteAdvance`）より下げる。
    let dominated_by_higher_vpt = !state.stats.can_capture
        && state.stats.min_range <= 1
        && (!enemy_behind_front
            || crate::ai::v4::capture_completion::air_vpt_in_territory(&state.stats))
        && {
            let best_other = if vpt_top[0].0 == Some(attack.target_position) {
                vpt_top[1].1
            } else {
                vpt_top[0].1
            };
            let this_net = u64::from(
                exchange
                    .damage_value_dealt
                    .saturating_sub(exchange.counter_value_received),
            );
            best_other > this_net
        };

    // 倒しきれる攻撃は、移動・待機や削りの攻撃より先に行う。
    // 倒しきる攻撃は反撃を受けず、倒した敵は次の手番に攻撃も占領もできない（削っただけの敵は拠点で回復する）。
    let priority = if dominated_by_higher_vpt {
        ActionPriority::Normal
    } else if is_survivable_lethal {
        priority.max(ActionPriority::AssaultSupportFire)
    } else {
        priority
    };

    let focus_bonus = if focus_targets.contains(&target) {
        FOCUS_KILL_BONUS
    } else {
        0
    };
    let slot_penalty = if on_own_production
        && unit.can_end_turn_off_production
        && board
            .own_production
            .free_slots
            .saturating_sub(usize::from(!unit.starts_on_own_production))
            < board.own_production.demand_slots
    {
        PRODUCTION_SLOT_PENALTY
    } else {
        0
    };
    let loss_penalty = if on_battery { 0 } else { post_attack_loss / 2 };
    let dealt = exchange.damage_value_dealt as i32;
    let countered = exchange.counter_value_received as i32;
    let terrain = (defense_bonus as i32) * DEFENSE_BONUS_WEIGHT;
    let score = dealt - countered - loss_penalty + focus_bonus + terrain - slot_penalty;

    best.offer_with(
        (priority, score),
        || AiCommand::Attack {
            target_pos: pos,
            target_entity: target,
        },
        || {
            parts([
                ("与える損害", dealt),
                ("受ける反撃", -countered),
                ("攻撃の後に受ける損害", -loss_penalty),
                ("味方と一緒に倒せる敵", focus_bonus),
                ("地形", terrain),
                ("生産施設をふさぐ減点", -slot_penalty),
            ])
        },
    );
}

/// 待機・前進・要所保持候補の評価。
#[allow(clippy::too_many_arguments)]
fn evaluate_wait_candidate(
    board: &SmallMapBoard,
    context: &KeyTerrainContext,
    unit: &SmallMapUnit,
    pos: GridPosition,
    is_stationary: bool,
    can_wait: bool,
    defense_bonus: u32,
    on_front_line: bool,
    on_battery: bool,
    on_own_production: bool,
    relieves_gridlock: bool,
    relieves_battery_site: bool,
    approach_goal: Option<GridPosition>,
    distances: &mut ApproachDistances,
    best: &mut BestAction,
) {
    if !can_wait {
        return;
    }
    let tactical = &board.tactical;
    let state = &unit.state;

    let needs_production_slot = board.own_production.gridlocked
        || board
            .own_production
            .free_slots
            .saturating_sub(usize::from(!unit.starts_on_own_production))
            < board.own_production.demand_slots;
    let min_dist_to_front = context
        .front_line
        .iter()
        .map(|f| tactical.map.distance(pos.x, pos.y, f.x, f.y))
        .min()
        .unwrap_or(u32::MAX);
    let front_line_solid = !context.front_line.is_empty() && context.open_front_cells.len() <= 2;

    // 砲座（都市優先、次点で前線2マス後ろの砲列帯、壁完成時は1マス後ろも含む）を維持すべき間接ユニットか。
    let max_ideal_dist = state.stats.max_range.saturating_sub(2).clamp(1, 2);
    let in_dynamic_battery_band = context.is_behind_front(&tactical.map, pos)
        && (1..=max_ideal_dist).contains(&min_dist_to_front)
        && (min_dist_to_front >= BATTERY_MIN_RANGE || front_line_solid);
    let indirect_uses_surplus_factory_battery = state.stats.min_range > 1
        && (on_battery || in_dynamic_battery_band)
        && !needs_production_slot;

    // 健全なユニットは生産口を塞がない（ただし生産枠に余裕がある砲列帯の間接ユニットは除く）。
    // 生産の枠が足りないときは、損耗したユニットも修理のために生産口を塞がない
    // （生産口 1 つで 1 手番に、修理なら HP 数十、生産なら新しい部隊 1 体。map_42 では地上部隊を修理できる
    // 拠点（首都・都市・工場）はすべて生産施設で、人間は損耗した部隊を合流させ、生産施設には下げなかった）
    let healthy_blocks_production = (!state.combat_ineffective || needs_production_slot)
        && on_own_production
        && !indirect_uses_surplus_factory_battery
        && (unit.has_non_production_wait_destination || !unit.starts_on_own_production);
    if healthy_blocks_production {
        return;
    }
    // 何か買える資金があるなら、自軍の生産施設へ移動して待機しない（そこで待機してもその手番の役に立たず、
    // 手番の最後の生産の枠を1つ消す。人間戦 T4〜T13 の人間の待機 64 回のうち、生産施設へ移って待機した手は
    // 0 回）。すでに施設の上にいる部隊がその場で待つ・撃つのは従来どおり
    if on_own_production && !is_stationary && board.own_production.can_buy {
        return;
    }

    let nearest_enemy_dist = tactical
        .enemy_positions()
        .map(|enemy| tactical.map.distance(enemy.x, enemy.y, pos.x, pos.y))
        .min()
        .unwrap_or(u32::MAX);

    let holds_battery = state.stats.min_range > 1
        && !state.combat_ineffective
        && state.hp > BATTERY_MIN_HOLD_HP
        && (!on_own_production || indirect_uses_surplus_factory_battery)
        && nearest_enemy_dist >= state.stats.min_range
        && (on_battery || in_dynamic_battery_band);

    let advances_capture = unit.capture_contract.is_some_and(|contract| {
        pos == contract.target
            || distances.turns(&state.stats, pos, contract.target, 0) < contract.turns_before
    });
    let capture_is_front_city = unit
        .capture_contract
        .is_some_and(|contract| context.front_cities.contains(&contract.target));

    let priority = if relieves_gridlock {
        ActionPriority::ProductionSiteRelief
    } else if relieves_battery_site {
        // 後方に待機中の間接ユニットがいる場合、非間接ユニットは砲座を譲る。
        ActionPriority::FavorableStrategicTarget
    } else if holds_battery {
        // 間接ユニットが前線拠点（砲座・砲列帯）を押さえて維持する。
        ActionPriority::FavorableStrategicTarget
    } else if advances_capture && capture_is_front_city {
        // 前線都市の占領前進は森の待機より優先する。
        ActionPriority::FavorableStrategicTarget
    } else if on_front_line && !state.combat_ineffective && state.stats.min_range <= 1 {
        // 前線防衛線（森など）の確保・維持を優先する。
        ActionPriority::FavorableLocalTarget
    } else if advances_capture {
        ActionPriority::CaptureAdvance
    } else if !is_stationary && approach_goal.is_some() {
        ActionPriority::RouteAdvance
    } else {
        ActionPriority::Normal
    };

    let terrain = if state.stats.min_range > 1 && !holds_battery {
        0
    } else {
        (defense_bonus as i32) * DEFENSE_BONUS_WEIGHT
    };
    // 都市砲座を平地・森の砲列帯より優先して確保する。
    let battery = if holds_battery && on_battery {
        1_000
    } else {
        0
    };
    let (mut remaining_turns, mut remaining_distance) = (0, 0);
    if let Some(goal) = approach_goal {
        let turns = distances.turns(&state.stats, pos, goal, 0);
        let dist = tactical.map.distance(pos.x, pos.y, goal.x, goal.y);
        let dist_weight = if state.stats.min_range > 1 {
            300
        } else {
            DISTANCE_APPROACH_WEIGHT
        };
        remaining_turns = (turns.turns as i32) * TURN_APPROACH_WEIGHT;
        remaining_distance = (dist as i32) * dist_weight;
    }
    let safe_indirect_behind_wall = state.stats.min_range > 1
        && front_line_solid
        && context.is_behind_front(&tactical.map, pos)
        && min_dist_to_front >= 1
        && nearest_enemy_dist >= state.stats.min_range;

    // 砲座維持・壁越しの安全砲撃帯以外の間接・航空ユニットは、通常の露出リスクを評価する。
    let exposure = if !holds_battery
        && !safe_indirect_behind_wall
        && (state.stats.min_range > 1
            || state.stats.movement_type == crate::resources::MovementType::Air)
    {
        crate::ai::threat::exposure_penalty(
            &tactical.map,
            (pos.x, pos.y),
            state.stats.unit_type,
            state.stats.cost,
            state.hp,
            state.stats.min_range,
            defense_bonus,
            &tactical.enemies,
            &tactical.damage_chart,
            &tactical.registry,
        )
    } else if state.stats.min_range <= 1
        && !context.is_behind_front(&tactical.map, pos)
        && !on_front_line
    {
        // 露出リスクは半減に留める。
        crate::ai::threat::exposure_penalty(
            &tactical.map,
            (pos.x, pos.y),
            state.stats.unit_type,
            state.stats.cost,
            state.hp,
            state.stats.min_range,
            defense_bonus,
            &tactical.enemies,
            &tactical.damage_chart,
            &tactical.registry,
        ) / 2
    } else {
        0
    };
    let score = terrain + battery - remaining_turns - remaining_distance - exposure;

    best.offer_with(
        (priority, score),
        || AiCommand::Wait { target_pos: pos },
        || {
            parts([
                ("地形", terrain),
                ("都市から撃てる位置", battery),
                ("目標までの手番", -remaining_turns),
                ("目標までの距離", -remaining_distance),
                ("敵の射程に入る危険", -exposure),
            ])
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::{GridTopology, Map, Terrain};

    /// 侵入口は「敵が止まれる、自軍の拠点の隣の空きマス」で、生産施設の上は除き、届く敵の多い順。
    /// 待機先がすでに侵入口なら替えない。占領に向かう部隊は占領先から遠ざかるマスを塞がない。
    #[test]
    fn plug_entry_picks_enemy_reachable_tiles_next_to_own_sites() {
        let map = Map::new(10, 10, Terrain::Plains, GridTopology::Square);
        // 自軍の拠点: (2,5) と (6,5)（(6,5) は生産施設ではないが、(6,6) を生産施設として扱う）
        let own_sites = [(2, 5), (6, 5)].into_iter().collect::<HashSet<_>>();
        let production = [(6, 6)].into_iter().collect::<HashSet<_>>();
        let is_own_production = |cell: (usize, usize)| production.contains(&cell);
        // 敵が止まれるマスと届く敵の数
        let stops = [((2, 6), 1), ((6, 6), 3), ((6, 4), 2), ((8, 8), 4)]
            .into_iter()
            .collect::<HashMap<_, _>>();
        let plug = PlugEntry {
            map: &map,
            own_sites: &own_sites,
            is_own_production: &is_own_production,
            stops: &stops,
        };
        assert_eq!(
            plug.enemies_at((8, 8)),
            0,
            "拠点の隣でないマスは侵入口でない"
        );
        assert_eq!(plug.enemies_at((6, 6)), 0, "生産施設の上は塞がない");
        assert_eq!(
            plug.enemies_at((3, 5)),
            0,
            "敵が止まれないマスは侵入口でない"
        );
        let tiles = [(2, 6), (6, 6), (6, 4), (8, 8), (3, 5)];
        assert_eq!(
            plug.candidates(tiles, (0, 0), None),
            vec![(6, 4), (2, 6)],
            "届く敵の多い順"
        );
        assert!(
            plug.candidates(tiles, (2, 6), None).is_empty(),
            "待機先がすでに侵入口なら替えない"
        );
        // 占領先 (2,9): 待機先 (2,8) より遠い (2,6)・(6,4) は塞がない
        assert!(
            plug.candidates(tiles, (2, 8), Some(GridPosition { x: 2, y: 9 }))
                .is_empty()
        );
        // 占領先 (2,7): 待機先 (2,9) より近い (2,6) は塞ぎ、遠い (6,4) は塞がない
        assert_eq!(
            plug.candidates(tiles, (2, 9), Some(GridPosition { x: 2, y: 7 })),
            vec![(2, 6)]
        );
    }

    #[test]
    fn is_behind_front_identifies_home_side_and_front_cities_without_hardcoding() {
        let mut map = Map::new(11, 15, Terrain::Plains, GridTopology::Hex);
        for x in 1..=9 {
            map.set_terrain(x, 7, Terrain::Forest).unwrap();
        }
        let context = KeyTerrainContext {
            front_line: (1..=9).map(|x| GridPosition { x, y: 7 }).collect(),
            front_cities: [GridPosition { x: 5, y: 5 }].into_iter().collect(),
            battery_sites: HashSet::default(),
            home_sites: [GridPosition { x: 5, y: 3 }].into_iter().collect(),
            open_front_cells: Vec::new(),
            open_battery_sites: Vec::new(),
            battery_line: HashSet::default(),
            open_battery_line: Vec::new(),
            needed_front: HashSet::default(),
        };
        assert!(context.is_behind_front(&map, GridPosition { x: 5, y: 5 }));
        assert!(context.is_behind_front(&map, GridPosition { x: 5, y: 6 }));
        assert!(!context.is_behind_front(&map, GridPosition { x: 5, y: 7 }));
        assert!(!context.is_behind_front(&map, GridPosition { x: 5, y: 8 }));
    }

    #[test]
    fn priority_hierarchy_places_key_terrain_above_local_micro_actions() {
        // 砲座射撃・自陣侵入敵排除 > 前線ライン上からの攻撃 > 砲座維持 > 前線ライン保持 > 局地攻撃
        assert!(ActionPriority::AssaultSupportFire > ActionPriority::AssaultStrike);
        assert!(ActionPriority::AssaultStrike > ActionPriority::FavorableStrategicTarget);
        assert!(ActionPriority::FavorableStrategicTarget > ActionPriority::FavorableLocalTarget);
        assert!(ActionPriority::FavorableLocalTarget > ActionPriority::StrategicTargetFallback);
        assert!(ActionPriority::StrategicTargetFallback > ActionPriority::RouteAdvance);
    }

    fn make_bomber_state(hp: u32) -> UnitState {
        let registry = crate::resources::master_data::MasterDataRegistry::load().unwrap();
        let stats = registry
            .create_unit_stats(&crate::resources::master_data::UnitName(
                crate::resources::UnitType::Bomber.as_str().to_owned(),
            ))
            .unwrap();
        UnitState {
            entity: Entity::PLACEHOLDER,
            position: GridPosition { x: 1, y: 1 },
            hp,
            ammo: (stats.max_ammo1, stats.max_ammo2),
            fuel: stats.max_fuel,
            stats,
            combat_ineffective: false,
            threat_nearby: false,
        }
    }

    /// 地上対空戦車が届かない海上マスを damage = 0 と正しく評価できること。
    #[test]
    fn air_strike_safe_approach_prefers_sea_tile_unreachable_by_ground_aa() {
        use crate::resources::{DamageChart, UnitType};
        let mut map = Map::new(10, 10, Terrain::Plains, GridTopology::Square);
        for x in 0..=2 {
            for y in 0..10 {
                map.set_terrain(x, y, Terrain::Sea).unwrap();
            }
        }
        let registry = crate::resources::master_data::MasterDataRegistry::load().unwrap();
        let damage_chart = DamageChart::new();
        let bomber = make_bomber_state(100);
        // 対空戦車 (6,5) は移動力6なので、直線距離 d=6 <= 7 の (0,5) を従来版は脅威ありと誤判定する。
        // 実到達では x<=2 が海のため (3,5) で止まり、(0,5) には隣接できない。
        let aa = crate::ai::threat::EnemyThreatInfo {
            position: GridPosition { x: 6, y: 5 },
            unit_type: UnitType::AntiAir,
            strategic_value: 8_000,
            hp: 100,
            min_range: 1,
            max_range: 1,
            max_movement: 6,
            ammo: (10, 10),
        };
        let mut occupancy = HashMap::default();
        occupancy.insert(
            (6, 5),
            OccupantInfo {
                player_id: PlayerId(1),
                is_transport: false,
                unit_type: UnitType::AntiAir,
                loadable_types: Vec::new(),
                free_slots: 0,
            },
        );
        let enemies = [aa];
        let safe_threats = build_air_strike_threats(
            &map,
            &registry,
            &damage_chart,
            &occupancy,
            PlayerId(2),
            &bomber,
            &enemies,
        );
        // 実到達を使うため海上 (0,5) の脅威は 0 になる
        let (dmg_safe, loss_safe) = eval_air_strike_risk(
            &map,
            &registry,
            &damage_chart,
            &bomber,
            &safe_threats,
            (0, 5),
        );
        assert_eq!(dmg_safe, 0);
        assert_eq!(loss_safe, 0);
    }

    /// 撃墜確定（damage >= hp）のときは機体価格全額が損失になり、2手収支チェックで弾かれること。
    #[test]
    fn air_strike_safe_approach_rejects_lethal_loss_value() {
        use crate::resources::{DamageChart, UnitType};
        let map = Map::new(10, 10, Terrain::Plains, GridTopology::Square);
        let registry = crate::resources::master_data::MasterDataRegistry::load().unwrap();
        let damage_chart = DamageChart::new();
        let bomber = make_bomber_state(50);
        let aa = crate::ai::threat::EnemyThreatInfo {
            position: GridPosition { x: 5, y: 5 },
            unit_type: UnitType::AntiAir,
            strategic_value: 8_000,
            hp: 100,
            min_range: 1,
            max_range: 1,
            max_movement: 6,
            ammo: (10, 10),
        };
        let mut occupancy = HashMap::default();
        occupancy.insert(
            (5, 5),
            OccupantInfo {
                player_id: PlayerId(1),
                is_transport: false,
                unit_type: UnitType::AntiAir,
                loadable_types: Vec::new(),
                free_slots: 0,
            },
        );
        let enemies = [aa];
        let safe_threats = build_air_strike_threats(
            &map,
            &registry,
            &damage_chart,
            &occupancy,
            PlayerId(2),
            &bomber,
            &enemies,
        );
        let (dmg, loss) = eval_air_strike_risk(
            &map,
            &registry,
            &damage_chart,
            &bomber,
            &safe_threats,
            (5, 4),
        );
        assert_eq!(dmg, 50);
        // HP50 でも撃墜時は機体価格全額 22,000 が損失として計上される
        assert_eq!(loss, u64::from(bomber.stats.cost));
    }

    /// 1 ターン先で目標を撃てないとき、多ターン迂回が敵 ZOC を避けて 2 ターン先到達圏へ入れる安全マスを選ぶこと。
    #[test]
    fn air_strike_multi_turn_approach_picks_safe_detour_when_one_turn_unavailable() {
        use crate::resources::{DamageChart, UnitType};
        let mut map = Map::new(10, 12, Terrain::Plains, GridTopology::Square);
        for y in 0..12 {
            map.set_terrain(0, y, Terrain::Sea).unwrap();
        }
        let registry = crate::resources::master_data::MasterDataRegistry::load().unwrap();
        let damage_chart = DamageChart::new();
        let bomber = make_bomber_state(100);
        // 目標 (4,11) の隣 (4,10) へ、(3,2) からは距離 9 で 1 ターン先(最大移動力6)では届かない。
        // 敵歩兵を (3,6) に置き、正面 (3,5) に ZOC を張る。海側 (0,5) は ZOC 外かつ 2 ターン先到達圏に入る。
        let mut occupancy = HashMap::default();
        occupancy.insert(
            (3, 6),
            OccupantInfo {
                player_id: PlayerId(1),
                is_transport: false,
                unit_type: UnitType::Infantry,
                loadable_types: Vec::new(),
                free_slots: 0,
            },
        );
        let enemies = [crate::ai::threat::EnemyThreatInfo {
            position: GridPosition { x: 3, y: 6 },
            unit_type: UnitType::Infantry,
            strategic_value: 1_000,
            hp: 100,
            min_range: 1,
            max_range: 1,
            max_movement: 3,
            ammo: (10, 10),
        }];
        let threats = build_air_strike_threats(
            &map,
            &registry,
            &damage_chart,
            &occupancy,
            PlayerId(2),
            &bomber,
            &enemies,
        );
        let reach = |from: (usize, usize)| {
            calculate_reachable_tiles(
                &map,
                &occupancy,
                from,
                bomber.stats.movement_type,
                bomber.stats.max_movement,
                bomber.fuel,
                PlayerId(2),
                bomber.stats.unit_type,
                &registry,
            )
        };
        let eval_risk = |cell: (usize, usize)| {
            eval_air_strike_risk(&map, &registry, &damage_chart, &bomber, &threats, cell)
        };
        let waitable = reach((3, 2))
            .into_iter()
            .filter(|c| !occupancy.contains_key(c))
            .collect::<Vec<_>>();
        let chosen = pick_multi_turn_air_detour(
            &map,
            &occupancy,
            PlayerId(2),
            &bomber,
            &[(4, 10)],
            &waitable,
            (3, 5), // 元は敵ZOC隣 (3,5) で停止
            20_000,
            &reach,
            &eval_risk,
        )
        .expect("安全な多ターン迂回先が選ばれるべき");
        // 敵歩兵から離れた安全マス（損害0）が選ばれる
        assert_eq!(eval_risk(chosen).0, 0);
    }
}
