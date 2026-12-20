//! #117 影実行（CP0.7）の読み取り専用ログ出力と手番単位給油計画キャッシュ。
//!
//! CP0.7 での主な是正:
//! - Must 1: `GRF_TURN_START` / `GRF_STEP` に `mobility_state` を記録し、正の燃料での自走不能を可視化
//! - Must 3: `TurnRefuelPlan` で同手番の仮予約（`reservations`）を保持。行動済み部隊の予約を消さない
//! - Must 4: **手番開始時に 1 回だけ**計画を作成し、各アクションでは全軍再評価を行わない
//! - Must 5: 残燃料比率（1/2・2/3）による入口フィルタを完全廃止し、他部隊の有無で判定が変わらない
//!
//! **どのモードでも選択命令・乱数・既存 World リソース・AI 状態を一切変更しない。**

use super::allocator::{AllocationPlan, RefuelReservation, allocate_refuel_bases_with_existing};
use super::demand::{
    MissionFieldCache, MobilityState, RefuelEvalContext, SkipReason, UnitRefuelEvaluation,
    evaluate_all_ground_units, evaluate_single_ground_unit,
};
use super::execution::{CommandSource, Policy, Rewrite, plan_wait_rewrite};
use super::fuel_path::MovementProfile;
use super::{
    Cell, is_eligible_ground_combat_stats, is_eligible_ground_combat_unit, transport_squad_entities,
};
use crate::ai::command::AiCommand;
use crate::ai::context::board::PlayerBoard;
use crate::ai::squad::SquadManager;
use crate::ai::v4::field_resupply;
use crate::collections::{HashMap, HashSet};
use crate::components::{Faction, Fuel, GridPosition, Health, PlayerId, Property, UnitStats};
use crate::resources::{DamageChart, MatchState};
use crate::systems::movement::calculate_reachable_tile_costs_and_fuel;
use crate::systems::turn_management::can_resupply_on_terrain;
use bevy_ecs::prelude::{Entity, World};
use serde_json::{Value, json};
use std::cell::{Cell as StdCell, RefCell};
use std::sync::OnceLock;
use std::time::Instant;

/// 影実行の動作モード。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShadowMode {
    Off,
    /// 判断処理のみ実行（JSON 生成・stderr 出力なし）。
    Silent,
    /// 判断処理＋JSON ログ出力。
    Trace,
    /// Gate 1 計測用の軽量ログ（`GRF_TURN_START` と `GRF_GATE1`）のみ出力。全影評価JSONは出さない。
    Gate1,
}

/// 影実行モードを取得する（環境変数は1回だけ読む）。
pub(crate) fn mode() -> ShadowMode {
    static MODE: OnceLock<ShadowMode> = OnceLock::new();
    *MODE.get_or_init(
        || match std::env::var("OPENWARS_TRACE_GROUND_REFUEL").as_deref() {
            Ok("1") => ShadowMode::Trace,
            Ok("silent") => ShadowMode::Silent,
            Ok("gate1") => ShadowMode::Gate1,
            _ => ShadowMode::Off,
        },
    )
}

fn profile_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("OPENWARS_PROFILE_GROUND_REFUEL").is_ok_and(|value| value == "1")
    })
}

#[derive(Default)]
struct TurnProfile {
    calls: u64,
    plan_builds: u64,
    cache_hits: u64,
    post_move_evals: u64,
    revalidated_invalid: u64,
    plan_build_us: u64,
    step_lookup_us: u64,
    post_move_us: u64,
    path_fuel_us: u64,
}

impl TurnProfile {
    fn emit(&self, player_id: u32, turn: u32) {
        if !profile_enabled() || self.calls == 0 {
            return;
        }
        eprintln!(
            "GRF_PROFILE T{turn} P{player_id} calls={} plan_builds={} cache_hits={} post_move_evals={} reval_invalid={} plan_us={} lookup_us={} post_move_us={} path_us={}",
            self.calls,
            self.plan_builds,
            self.cache_hits,
            self.post_move_evals,
            self.revalidated_invalid,
            self.plan_build_us,
            self.step_lookup_us,
            self.post_move_us,
            self.path_fuel_us,
        );
    }
}

/// 手番単位で保持する給油計画と仮予約（World にリソースを挿入しない）。
#[cfg_attr(test, allow(dead_code))]
pub(crate) struct TurnRefuelPlan {
    player_id: u32,
    turn: u32,
    step: u32,
    plan_dirty: bool,
    /// 直前の `Capture` コマンドで所有拠点数が変わったか確認するフラグ。
    check_capture_dirty: bool,
    /// 直近の計画構築時点での自軍所有拠点数。
    owned_property_count: usize,
    /// 手番内の敵占有ハッシュが変わった動的キャッシュのみ失効する任務距離場キャッシュ。
    mission_fields: MissionFieldCache,
    /// 手番開始時（または差分再計画時）の全対象評価結果。
    pub(super) evals_by_entity: HashMap<Entity, UnitRefuelEvaluation>,
    /// 直近の割当結果。
    allocation: AllocationPlan,
    /// 同手番で保持している仮予約（行動済みになっても消さない）。
    pub(crate) reservations: HashMap<Entity, RefuelReservation>,
    // 影実行の代替終点は実盤面に現れないため、手番内で別途確保する。
    pub(super) alternatives: HashMap<Entity, Cell>,
    /// 実行する命令と両立しないため、今手番の給油枠を再取得させない部隊。
    no_today_slot: HashSet<Entity>,
    /// 実行モードと代替提案の扱い。
    pub(super) policy: Policy,
    /// 処理別プロファイル計測値。
    profile: TurnProfile,
}

impl TurnRefuelPlan {
    pub(crate) fn new(player_id: u32, turn: u32) -> Self {
        Self {
            player_id,
            turn,
            step: 0,
            plan_dirty: true,
            check_capture_dirty: false,
            owned_property_count: 0,
            mission_fields: MissionFieldCache::default(),
            evals_by_entity: HashMap::default(),
            allocation: AllocationPlan::default(),
            reservations: HashMap::default(),
            alternatives: HashMap::default(),
            no_today_slot: HashSet::default(),
            policy: Policy::from_env(),
            profile: TurnProfile::default(),
        }
    }

    pub(crate) fn with_policy(mut self, policy: Policy) -> Self {
        self.policy = policy;
        self
    }
}

/// 現在の World 上で指定座標の所有者を軽量取得する。
fn property_owner_at(world: &mut World, cell: Cell) -> Option<PlayerId> {
    world
        .query::<(&GridPosition, &Property)>()
        .iter(world)
        .find(|(pos, _)| (pos.x, pos.y) == cell)
        .and_then(|(_, prop)| prop.owner_id)
}

/// 指定座標が他部隊（自軍・敵軍問わず、ただし `exclude` を除く）に占有されているか軽量確認する。
fn is_cell_occupied_by_other(world: &mut World, cell: Cell, exclude: Entity) -> bool {
    world
        .query::<(Entity, &GridPosition, &Health)>()
        .iter(world)
        .any(|(ent, pos, hp)| ent != exclude && hp.current > 0 && (pos.x, pos.y) == cell)
}

/// 本人予約の失効理由チェック（軽量 ECS 走査）。
fn check_reservation_invalidation(
    world: &mut World,
    player: PlayerId,
    entity: Entity,
    res: &RefuelReservation,
    prev_eval: Option<&UnitRefuelEvaluation>,
) -> Option<&'static str> {
    let cur_fuel = world.get::<Fuel>(entity).map(|f| f.current);
    let cur_max_fuel = world.get::<Fuel>(entity).map(|f| f.max);
    let cur_hp = world.get::<Health>(entity).map(|h| h.current);
    if cur_hp.is_none_or(|hp| hp == 0) {
        return Some("invalidated_unit_destroyed");
    }
    if let (Some(f), Some(mf)) = (cur_fuel, cur_max_fuel) {
        if f >= mf {
            return Some("invalidated_resupplied");
        }
        if prev_eval.is_some_and(|ev| f > ev.fuel) {
            return Some("invalidated_resupplied");
        }
    }
    if property_owner_at(world, res.base_cell) != Some(player) {
        return Some("invalidated_base_lost");
    }
    if is_cell_occupied_by_other(world, res.base_cell, entity) {
        return Some("invalidated_base_occupied");
    }
    None
}

/// 代替移動を先に提案したマスには後から今手番の給油枠も重ねない。
fn allocate_available(plan: &TurnRefuelPlan, evals: &mut [UnitRefuelEvaluation]) -> AllocationPlan {
    // 実行する命令と両立しない部隊には、今手番に入る給油枠を再び割り当てない。
    if !plan.no_today_slot.is_empty() {
        for ev in evals.iter_mut() {
            if plan.no_today_slot.contains(&ev.entity) {
                ev.base_candidates.retain(|b| b.est_turns != Some(1));
            }
        }
    }
    if !plan.alternatives.is_empty() {
        for ev in evals.iter_mut() {
            ev.base_candidates.retain(|b| {
                b.est_turns != Some(1) || !plan.alternatives.values().any(|&c| c == b.cell)
            });
        }
    }
    allocate_refuel_bases_with_existing(evals, &plan.reservations)
}

fn reserve_winners(plan: &mut TurnRefuelPlan, alloc: &AllocationPlan) {
    for w in &alloc.winners {
        plan.reservations.insert(
            Entity::from_bits(w.unit_id),
            RefuelReservation {
                unit_id: w.unit_id,
                base_cell: w.base_cell,
                arrival_turn_offset: w.est_arrival_turn_offset,
                need_kind: w.need_kind,
                avoidable_damage: w.avoidable_damage,
            },
        );
    }
}

/// 失効時のみ、本人とまだ行動できる落選者を現盤面で再評価し、到着枠・優先度を再比較する。
fn local_reallocate_waiting(
    ctx: &mut RefuelEvalContext<'_>,
    old: &[super::allocator::RefuelRejection],
    chosen: Entity,
    evals: &mut Vec<UnitRefuelEvaluation>,
) {
    let mut seen = HashSet::default();
    for rejection in old {
        let entity = Entity::from_bits(rejection.unit_id);
        if entity != chosen
            && seen.insert(entity)
            && ctx
                .board
                .units
                .iter()
                .any(|u| u.entity == entity && u.action_completed == Some(false))
            && let Some(ev) = evaluate_single_ground_unit(ctx, entity, None, None)
        {
            evals.push(ev);
        }
    }
}

/// 消費上限を引いても終点から任務・帰還の両方に届き、隣接移動できる場合だけ省略。
fn safe_after_move(
    fields: &MissionFieldCache,
    mission: &super::demand::UnitMission,
    profile: MovementProfile,
    dest: Cell,
    fuel: u32,
) -> bool {
    let Some(remaining) = fuel.checked_sub(profile.max_movement) else {
        return false;
    };
    let Some(key) = mission.mission_key.as_ref() else {
        return false;
    };
    let mission_cost = fields
        .dynamic_fields
        .get(&(key.clone(), profile))
        .and_then(|f| f.get(&dest));
    let base_cost = fields.base_fields.get(&profile).and_then(|f| f.get(&dest));
    remaining >= profile.max_movement
        && mission_cost.is_some_and(|(f, _)| f.0 <= remaining)
        && base_cost.is_some_and(|(f, _)| f.0 <= remaining)
}

/// 本人の予約再検証と通常移動後の差分評価。命令の書き換えは行わない。
pub(crate) fn revalidate_and_evaluate_chosen(
    world: &mut World,
    player: PlayerId,
    chosen_entity: Entity,
    command: Option<&AiCommand>,
    plan: &mut TurnRefuelPlan,
) -> (&'static str, Option<u32>) {
    let t_post = profile_enabled().then(Instant::now);
    let Some(prev) = plan.evals_by_entity.get(&chosen_entity) else {
        return ("none", None);
    };
    let existing = plan.reservations.get(&chosen_entity);
    let invalid = existing.and_then(|res| {
        check_reservation_invalidation(world, player, chosen_entity, res, Some(prev))
    });
    let stats = world.get::<UnitStats>(chosen_entity);
    let current = stats.map(|stats| {
        super::demand::resolve_unit_mission(
            chosen_entity,
            stats,
            player,
            world.get_resource(),
            world.get_resource(),
            crate::ai::assault_decision::assault_objective(world, player),
        )
    });
    let mission_changed = current.as_ref() != Some(&prev.mission)
        || stats.is_some_and(|s| super::demand::TacticalRole::from_stats(s) != prev.role);
    let pos = world
        .get::<GridPosition>(chosen_entity)
        .map_or(prev.position, |p| (p.x, p.y));
    let dest = command.and_then(command_target_cell).unwrap_or(pos);
    // 実行モードB/Cでは、Wait以外の命令（攻撃・占領等）は今手番に給油先へ入らない。
    // 本人は今手番の給油枠を再取得させず、すでに持つ今手番の枠は解放して他部隊へ回す。
    let non_wait_command = command.is_some_and(|c| !matches!(c, AiCommand::Wait { .. }));
    let rewrites = plan.policy.rewrites();
    let invalid = invalid.or_else(|| {
        (rewrites
            && non_wait_command
            && existing.is_some_and(|r| r.arrival_turn_offset <= 1 && r.base_cell != dest))
        .then_some("released_command_incompatible")
    });
    if rewrites && non_wait_command {
        plan.no_today_slot.insert(chosen_entity);
    }
    let fuel = world
        .get::<Fuel>(chosen_entity)
        .map_or(prev.fuel, |f| f.current);
    let changed = mission_changed || pos != prev.position || fuel != prev.fuel;
    if existing.is_some() && invalid.is_none() && !changed {
        return ("kept", None);
    }
    if existing.is_none()
        && !changed
        && (dest == pos
            || prev.skip_reason == Some(SkipReason::AlreadyOnOwnBase)
            || prev.mobility_state.is_fuel_immobilized()
            || prev.mission.source == super::demand::MissionSource::Unknown
            || stats.is_some_and(|s| {
                safe_after_move(
                    &plan.mission_fields,
                    &prev.mission,
                    MovementProfile {
                        movement_type: s.movement_type,
                        max_movement: s.max_movement,
                    },
                    dest,
                    fuel,
                )
            }))
    {
        return ("none", None);
    }

    let reassign = existing.is_some();
    let mut status = invalid.unwrap_or(if reassign && mission_changed {
        "invalidated_mission_changed"
    } else if reassign {
        "invalidated_unreachable_or_unsafe"
    } else {
        "none"
    });
    if reassign {
        plan.reservations.remove(&chosen_entity);
        plan.allocation
            .winners
            .retain(|w| w.unit_id != chosen_entity.to_bits());
    }
    plan.alternatives.remove(&chosen_entity);
    plan.allocation
        .rejected
        .retain(|r| r.unit_id != chosen_entity.to_bits());
    plan.profile.post_move_evals += 1;
    let board = PlayerBoard::observe(world, player);
    let occupancy = board.occupancy();
    let default_chart = DamageChart::default();
    let chart = world
        .get_resource::<DamageChart>()
        .unwrap_or(&default_chart);
    let unit = board
        .units
        .iter()
        .find(|u| u.entity == chosen_entity && u.action_completed == Some(false));
    let mut reachable = unit.filter(|_| dest != pos).map(|u| {
        calculate_reachable_tile_costs_and_fuel(
            &board.map,
            &occupancy,
            pos,
            u.stats.movement_type,
            u.stats.max_movement,
            fuel,
            player,
            u.stats.unit_type,
            &board.registry,
        )
    });
    let step_fuel_out = if dest == pos {
        Some(0)
    } else {
        reachable
            .as_ref()
            .and_then(|r| r.get(&dest).map(|&(_, f)| f))
    };
    // 位置だけで目的を維持できるのは通常移動のみ。攻撃・占領等の代替成立は推定しない。
    if matches!(command, Some(AiCommand::Wait { .. })) {
        if let Some(tiles) = &mut reachable {
            for res in plan
                .reservations
                .values()
                .filter(|r| r.arrival_turn_offset == 1)
            {
                tiles.remove(&res.base_cell);
            }
            for cell in plan.alternatives.values() {
                tiles.remove(cell);
            }
        }
    } else {
        reachable = None;
    }
    let suppress = plan.policy.alt_suppresses_need;
    let exclude = plan.policy.rewrites();
    let mut ctx = RefuelEvalContext::new_lazy_threat(
        world,
        &board,
        &occupancy,
        chart,
        player,
        field_resupply::committed_assignments(world, player),
        &mut plan.mission_fields,
    );
    ctx.alt_suppresses_need = suppress;
    ctx.exclude_production_sites = exclude;
    let mut evals = Vec::new();
    if unit.is_some()
        && invalid != Some("invalidated_unit_destroyed")
        && let Some(ev) = evaluate_single_ground_unit(
            &mut ctx,
            chosen_entity,
            command.map(|_| (dest, step_fuel_out)),
            reachable.as_ref(),
        )
    {
        if ev.need_kind.is_none()
            && suppress
            && let Some(cell) = ev.alternative_normal_dest
        {
            plan.alternatives.insert(chosen_entity, cell);
            status = "alternative_normal_move";
        }
        evals.push(ev);
    } else {
        plan.evals_by_entity.remove(&chosen_entity);
    }
    if reassign {
        local_reallocate_waiting(
            &mut ctx,
            &plan.allocation.rejected,
            chosen_entity,
            &mut evals,
        );
        plan.allocation.rejected.clear();
    }
    let alloc = allocate_available(plan, &mut evals);
    reserve_winners(plan, &alloc);
    if plan.reservations.contains_key(&chosen_entity) {
        status = if reassign {
            "reallocated"
        } else {
            "created_post_move"
        };
    } else if !reassign && !alloc.rejected.is_empty() {
        status = "rejected_post_move";
    }
    if reassign {
        plan.profile.revalidated_invalid += 1;
    }
    merge_allocation(plan, alloc, evals);

    if let Some(start) = t_post {
        plan.profile.post_move_us += start.elapsed().as_micros() as u64;
    }
    (status, step_fuel_out)
}

/// 割当結果と評価結果を手番計画へ取り込む（予約の登録は呼び出し側で済ませる）。
fn merge_allocation(
    plan: &mut TurnRefuelPlan,
    alloc: AllocationPlan,
    evals: Vec<UnitRefuelEvaluation>,
) {
    plan.allocation.winners.extend(alloc.winners);
    plan.allocation.rejected.extend(alloc.rejected);
    plan.allocation.swapped.extend(alloc.swapped);
    for ev in evals {
        plan.evals_by_entity.insert(ev.entity, ev);
    }
}

/// 実行できない今手番の給油枠を解放し、本人（今手番枠なし）とまだ行動できる落選者だけを再比較する。
pub(super) fn release_today_slot(
    world: &mut World,
    player: PlayerId,
    entity: Entity,
    plan: &mut TurnRefuelPlan,
) {
    plan.reservations.remove(&entity);
    plan.allocation
        .winners
        .retain(|w| w.unit_id != entity.to_bits());
    plan.alternatives.remove(&entity);
    plan.no_today_slot.insert(entity);
    let board = PlayerBoard::observe(world, player);
    let occupancy = board.occupancy();
    let default_chart = DamageChart::default();
    let chart = world
        .get_resource::<DamageChart>()
        .unwrap_or(&default_chart);
    let suppress = plan.policy.alt_suppresses_need;
    let exclude = plan.policy.rewrites();
    let mut ctx = RefuelEvalContext::new_lazy_threat(
        world,
        &board,
        &occupancy,
        chart,
        player,
        field_resupply::committed_assignments(world, player),
        &mut plan.mission_fields,
    );
    ctx.alt_suppresses_need = suppress;
    ctx.exclude_production_sites = exclude;
    let mut evals = Vec::new();
    if board
        .units
        .iter()
        .any(|u| u.entity == entity && u.action_completed == Some(false))
        && let Some(ev) = evaluate_single_ground_unit(&mut ctx, entity, None, None)
    {
        evals.push(ev);
    }
    local_reallocate_waiting(&mut ctx, &plan.allocation.rejected, entity, &mut evals);
    plan.allocation.rejected.clear();
    let alloc = allocate_available(plan, &mut evals);
    reserve_winners(plan, &alloc);
    merge_allocation(plan, alloc, evals);
}

/// 現在の World 上で自軍が所有する拠点数を軽量カウントする。
fn count_owned_properties(world: &mut World, player: PlayerId) -> usize {
    world
        .query::<&Property>()
        .iter(world)
        .filter(|p| p.owner_id == Some(player))
        .count()
}

thread_local! {
    static PLAN: RefCell<Option<TurnRefuelPlan>> = const { RefCell::new(None) };
    /// A + gate1 で手番開始ログを出した (player, turn)。
    static GATE1_LOGGED: StdCell<Option<(u32, u32)>> = const { StdCell::new(None) };
    /// Gate 1: 命令を発行したが、実行後の到着・燃料をまだ記録していない部隊と発行手番。
    static EXECUTED: RefCell<Vec<(Entity, u32)>> = const { RefCell::new(Vec::new()) };
}

/// テスト用: スレッドに残った手番計画と記録待ちを捨てる。
#[cfg(test)]
pub(crate) fn clear_state_for_test() {
    PLAN.with(|slot| *slot.borrow_mut() = None);
    EXECUTED.with(|r| r.borrow_mut().clear());
}

/// テスト用: 手番計画が作られているか。
#[cfg(test)]
pub(crate) fn plan_exists_for_test() -> bool {
    PLAN.with(|slot| slot.borrow().is_some())
}

/// 手番計画が保持している予約（部隊 → 給油先と到着手番オフセット）。
fn reservation_slots(plan: &TurnRefuelPlan) -> HashMap<Entity, (Cell, u32)> {
    plan.reservations
        .iter()
        .map(|(e, r)| (*e, (r.base_cell, r.arrival_turn_offset)))
        .collect()
}

/// Gate 1 の1命令ぶんの記録内容。
struct Gate1Entry<'a> {
    turn: u32,
    player: PlayerId,
    entity: Entity,
    via: &'a str,
    source: CommandSource,
    original: &'a AiCommand,
    executed: &'a AiCommand,
    rewrite: Rewrite,
    status: &'a str,
    slots_before: &'a HashMap<Entity, (Cell, u32)>,
}

/// 予約の差分（`from` にあって `to` に同じ内容で無いもの）をID順のJSON配列にする。
fn slot_diff(from: &HashMap<Entity, (Cell, u32)>, to: &HashMap<Entity, (Cell, u32)>) -> Vec<Value> {
    let mut rows: Vec<(u64, Cell, u32)> = from
        .iter()
        .filter(|(e, slot)| to.get(e) != Some(slot))
        .map(|(e, &(cell, offset))| (e.to_bits(), cell, offset))
        .collect();
    rows.sort_unstable();
    rows.into_iter()
        .map(|(id, cell, offset)| json!({"id": id, "city": [cell.0, cell.1], "arrival": offset}))
        .collect()
}

/// Gate 1 の軽量ログ（A/B/C共通）を1行出力する。全影評価JSONは含めない。
fn emit_gate1(plan: &TurnRefuelPlan, e: &Gate1Entry<'_>) {
    let after = reservation_slots(plan);
    let eval = plan.evals_by_entity.get(&e.entity);
    let change = if e.rewrite.kind != "none" {
        e.rewrite.kind
    } else if e.status == "released_command_incompatible" {
        "released_incompatible"
    } else {
        "none"
    };
    let line = json!({
        "turn": e.turn,
        "player": e.player.0,
        "mode": plan.policy.exec.as_str(),
        "step": plan.step,
        "id": e.entity.to_bits(),
        "type": eval.map(|ev| ev.unit_type.clone()),
        "pos": eval.map(|ev| [ev.position.0, ev.position.1]),
        "fuel": eval.map(|ev| ev.fuel),
        "max_fuel": eval.map(|ev| ev.max_fuel),
        "via": e.via,
        "source": if e.source == CommandSource::Normal { "normal" } else { "protected" },
        "orig_cmd": format!("{:?}", e.original),
        "orig_dest": command_target_cell(e.original).map(|(x, y)| [x, y]),
        "cmd": format!("{:?}", e.executed),
        "dest": command_target_cell(e.executed).map(|(x, y)| [x, y]),
        "change": change,
        "blocked": e.rewrite.blocked,
        "status": e.status,
        "reservation": after.get(&e.entity).map(|&(cell, offset)| json!({
            "city": [cell.0, cell.1],
            "arrival": offset,
            "need": plan.reservations.get(&e.entity).map(|r| r.need_kind),
        })),
        "alternative": plan.alternatives.get(&e.entity).map(|&(x, y)| [x, y]),
        "released": slot_diff(e.slots_before, &after),
        "reallocated": slot_diff(&after, e.slots_before),
        "need_kind": eval.and_then(|ev| ev.need_kind),
        "skip_reason": eval.and_then(|ev| ev.skip_reason),
        "mission_source": eval.map(|ev| ev.mission.source.clone()),
        "mission_goal": eval.and_then(|ev| ev.mission.representative).map(|(x, y)| [x, y]),
    });
    eprintln!("GRF_GATE1 {line}");
}

/// A + gate1 の最小ログ。手番計画を使わず、世界から位置・燃料を読むだけで性能への影響を抑える。
pub(super) fn emit_gate1_minimal(
    world: &mut World,
    player: PlayerId,
    entity: Entity,
    command: &AiCommand,
    via: &str,
    source: CommandSource,
) {
    flush_executed_records(world, ShadowMode::Gate1);
    let turn = current_turn(world);
    let pos = world.get::<GridPosition>(entity).map(|p| [p.x, p.y]);
    let fuel = world.get::<Fuel>(entity).map(|f| (f.current, f.max));
    let line = json!({
        "turn": turn,
        "player": player.0,
        "mode": "A",
        "id": entity.to_bits(),
        "pos": pos,
        "fuel": fuel.map(|f| f.0),
        "max_fuel": fuel.map(|f| f.1),
        "via": via,
        "source": if source == CommandSource::Normal { "normal" } else { "protected" },
        "orig_cmd": format!("{command:?}"),
        "orig_dest": command_target_cell(command).map(|(x, y)| [x, y]),
        "cmd": format!("{command:?}"),
        "dest": command_target_cell(command).map(|(x, y)| [x, y]),
        "change": "none",
    });
    eprintln!("GRF_GATE1 {line}");
    EXECUTED.with(|r| r.borrow_mut().push((entity, turn)));
}

/// Gate 1: 直前に発行した命令の実行後の位置・燃料を記録する（記録機会ごとに現在の盤面から読む）。
fn flush_executed_records(world: &World, m: ShadowMode) {
    if m != ShadowMode::Gate1 {
        return;
    }
    for line in drain_executed(world) {
        eprintln!("GRF_GATE1_POST {line}");
    }
}

/// 記録待ちの部隊について、現在の盤面（実行反映後・翌手番の補給前）から到着位置・燃料を読む。
/// 次のAIステップの冒頭でイベントが反映済みの状態に呼ばれるため、最後の部隊も翌手番の補給前に読める。
pub(super) fn drain_executed(world: &World) -> Vec<Value> {
    let records = EXECUTED.with(|r| std::mem::take(&mut *r.borrow_mut()));
    let now = current_turn(world);
    records
        .into_iter()
        .map(|(entity, turn)| {
            let pos = world.get::<GridPosition>(entity).map(|p| [p.x, p.y]);
            let fuel = world.get::<Fuel>(entity).map(|f| (f.current, f.max));
            json!({
                "turn": turn,
                "at_turn": now,
                // 発行手番と同じ手番内で読めたか（false なら翌手番以降の補給後の値の可能性がある）。
                "same_turn": now == turn,
                "id": entity.to_bits(),
                "pos": pos,
                "fuel": fuel.map(|f| f.0),
                "max_fuel": fuel.map(|f| f.1),
                "acted": world.get::<crate::components::ActionCompleted>(entity).map(|a| a.0),
            })
        })
        .collect()
}

fn current_turn(world: &World) -> u32 {
    world
        .get_resource::<MatchState>()
        .map_or(0, |state| state.current_turn_number.0)
}

/// 手番の給油計画を構築する（残燃料比率フィルタなし、全未行動対象地上部隊を平等に評価）。
pub(crate) fn build_turn_plan(world: &mut World, player: PlayerId, plan: &mut TurnRefuelPlan) {
    let t0 = profile_enabled().then(Instant::now);
    let board = PlayerBoard::observe(world, player);
    let chart = world
        .get_resource::<DamageChart>()
        .cloned()
        .unwrap_or_default();
    let occupancy = board.occupancy();
    let field_records = field_resupply::committed_assignments(world, player);
    plan.owned_property_count = board
        .properties
        .iter()
        .filter(|p| p.owner == Some(player))
        .count();
    plan.check_capture_dirty = false;

    // 既存予約の失効チェック（撃破・所有権喪失・他部隊占有のみ解放。行動済みは維持）。
    plan.reservations.retain(|&entity, res| {
        let alive = board.units.iter().any(|u| {
            u.entity == entity
                && u.owner == player
                && u.is_deployed()
                && u.health.is_some_and(|h| h > 0)
        });
        let owned_base = board
            .properties
            .iter()
            .any(|p| (p.position.x, p.position.y) == res.base_cell && p.owner == Some(player));
        let occupied_by_other = occupancy.get(&res.base_cell).is_some_and(|occ| {
            occ.player_id != player
                || board
                    .units
                    .iter()
                    .find(|u| u.entity == entity)
                    .is_none_or(|u| (u.position.x, u.position.y) != res.base_cell)
        });
        alive && owned_base && !occupied_by_other
    });

    let empty_planned: HashMap<Entity, (Cell, Option<u32>)> = HashMap::default();
    // 所有拠点が変わった再計画では帰還距離を再構築する。
    plan.mission_fields.base_fields.clear();
    let suppress = plan.policy.alt_suppresses_need;
    let exclude = plan.policy.rewrites();
    let mut evals = {
        let mut ctx = RefuelEvalContext::new_lazy_threat(
            world,
            &board,
            &occupancy,
            &chart,
            player,
            field_records,
            &mut plan.mission_fields,
        );
        ctx.alt_suppresses_need = suppress;
        ctx.exclude_production_sites = exclude;
        evaluate_all_ground_units(&mut ctx, &empty_planned)
    };

    let alloc = allocate_available(plan, &mut evals);
    reserve_winners(plan, &alloc);

    plan.evals_by_entity.clear();
    for ev in evals {
        plan.evals_by_entity.insert(ev.entity, ev);
    }
    plan.allocation = alloc;
    plan.plan_dirty = false;
    plan.profile.plan_builds += 1;
    if let Some(start) = t0 {
        plan.profile.plan_build_us += start.elapsed().as_micros() as u64;
    }
}

/// 手番開始時（補給処理後）の盤上・存命・対象地上戦闘部隊の状態を記録する。
pub(crate) fn observe_turn_start(world: &mut World, player: PlayerId) {
    let m = mode();
    let plan_active = Policy::from_env().plan_active(m);
    // A + gate1 は計画を作らず、手番開始ログだけを出す。
    if !plan_active && m != ShadowMode::Gate1 {
        return;
    }
    let turn = current_turn(world);
    flush_executed_records(world, m);
    let already_logged = if plan_active {
        PLAN.with(|slot| {
            let mut guard = slot.borrow_mut();
            if let Some(prev) = guard.as_ref() {
                if prev.player_id == player.0 && prev.turn == turn {
                    return true;
                }
                prev.profile.emit(prev.player_id, prev.turn);
            }
            *guard = Some(TurnRefuelPlan::new(player.0, turn));
            false
        })
    } else {
        GATE1_LOGGED.with(|c| c.replace(Some((player.0, turn))) == Some((player.0, turn)))
    };
    if already_logged || !matches!(m, ShadowMode::Trace | ShadowMode::Gate1) {
        return;
    }

    let board = PlayerBoard::observe(world, player);
    let squad_manager = world.get_resource::<SquadManager>();
    let transport_members = transport_squad_entities(squad_manager, player);
    let mut units_json = Vec::new();
    for unit in &board.units {
        if !is_eligible_ground_combat_unit(unit, player, &transport_members) {
            continue;
        }
        let fuel = unit.fuel.unwrap_or(0);
        let on_own_base = board.properties.iter().any(|p| {
            p.position == unit.position
                && p.owner == Some(player)
                && can_resupply_on_terrain(&board.registry, unit.stats.unit_type, p.terrain)
        });
        let min_adj_cost = super::fuel_path::min_adjacent_passable_cost(
            &board.map,
            &board.registry,
            unit.stats.movement_type,
            unit.stats.max_movement,
            (unit.position.x, unit.position.y),
        );
        let mobility_state = if fuel == 0 {
            MobilityState::FuelZero
        } else if min_adj_cost.is_none_or(|c| fuel < c) {
            MobilityState::FuelImmobilizedPositive { min_adj_cost }
        } else {
            MobilityState::Mobile
        };
        let mission = super::demand::resolve_unit_mission(
            unit.entity,
            &unit.stats,
            player,
            squad_manager,
            world.get_resource(),
            crate::ai::assault_decision::assault_objective(world, player),
        );
        units_json.push(json!({
            "id": unit.entity.to_bits(),
            "type": unit.stats.unit_type.as_str(),
            "pos": [unit.position.x, unit.position.y],
            "hp": unit.health.unwrap_or(0),
            "fuel": fuel,
            "max_fuel": unit.stats.max_fuel,
            "mv": unit.stats.max_movement,
            "on_own_base": on_own_base,
            "min_adj_cost": min_adj_cost,
            "mobility_state": mobility_state,
            "mission_source": mission.source,
            "mission_goal": mission.representative.map(|(x, y)| [x, y]),
            "at_mission": mission.goals.contains(&(unit.position.x, unit.position.y)),
        }));
    }
    let line = json!({
        "turn": turn,
        "player": player.0,
        "mode": super::execution::exec_mode().as_str(),
        "eligible_count": units_json.len(),
        "units": units_json,
    });
    eprintln!("GRF_TURN_START {line}");
}

/// 命令決定直後・発行直前に、手番計画の仮予約を参照して記録する（全軍再評価はしない）。
///
/// 実行モードB/Cでは、発行元が通常行動（[`CommandSource::Normal`]）の `Wait` だけを
/// 給油行動・代替通常移動へ差し替えて返す。それ以外の命令はそのまま返す。
pub(crate) fn observe_decision(
    world: &mut World,
    chosen_entity: Entity,
    command: AiCommand,
    via: &str,
    source: CommandSource,
) -> AiCommand {
    let m = mode();
    let policy = Policy::from_env();
    if !policy.plan_active(m) && m != ShadowMode::Gate1 {
        return command;
    }
    let Some(player) = world.get::<Faction>(chosen_entity).map(|f| f.0) else {
        return command;
    };
    if crate::ai::resolve_player_ai_version(world, player) != crate::ai::ai_version::AiVersion::V4 {
        return command;
    }
    let is_target_command = world
        .get::<UnitStats>(chosen_entity)
        .is_some_and(is_eligible_ground_combat_stats);
    if !is_target_command {
        return command;
    }
    if !policy.plan_active(m) {
        // A + gate1: 予約・差分・割当を一切動かさず、元命令と実行命令（同一）だけを記録する。
        emit_gate1_minimal(world, player, chosen_entity, &command, via, source);
        return command;
    }
    let env = DecisionEnv { policy, shadow: m };
    apply_decision(world, player, chosen_entity, command, via, source, env)
}

/// 命令処理の設定（実行モードと影実行モード）。テストでは環境変数に依らず指定する。
#[derive(Clone, Copy)]
pub(crate) struct DecisionEnv {
    pub policy: Policy,
    pub shadow: ShadowMode,
}

/// 対象部隊の命令に手番計画を適用し、通常Waitなら差し替えた命令を返す。
pub(crate) fn apply_decision(
    world: &mut World,
    player: PlayerId,
    chosen_entity: Entity,
    command: AiCommand,
    via: &str,
    source: CommandSource,
    env: DecisionEnv,
) -> AiCommand {
    let DecisionEnv { policy, shadow: m } = env;
    flush_executed_records(world, m);
    let turn = current_turn(world);
    let is_capture_cmd = matches!(command, AiCommand::Capture { .. });
    let prof_on = profile_enabled();

    // 手番初回（または占領コマンド後）だけ計画を作成し、それ以外はキャッシュを参照する。
    let mut plan = PLAN.with(|slot| {
        let mut guard = slot.borrow_mut();
        match guard.take() {
            Some(p) if p.player_id == player.0 && p.turn == turn => p,
            Some(prev) => {
                prev.profile.emit(prev.player_id, prev.turn);
                TurnRefuelPlan::new(player.0, turn).with_policy(policy)
            }
            None => TurnRefuelPlan::new(player.0, turn).with_policy(policy),
        }
    });

    plan.step += 1;
    plan.profile.calls += 1;
    // 直前の占領コマンドで実際に所有拠点数が変化したときだけ再計画する。
    if !plan.plan_dirty && plan.check_capture_dirty {
        if count_owned_properties(world, player) != plan.owned_property_count {
            plan.plan_dirty = true;
        }
        plan.check_capture_dirty = false;
    }
    if plan.plan_dirty {
        build_turn_plan(world, player, &mut plan);
    } else {
        plan.profile.cache_hits += 1;
    }

    let t_lookup = prof_on.then(Instant::now);
    let planned_dest = command_target_cell(&command);
    if let Some(start) = t_lookup {
        plan.profile.step_lookup_us += start.elapsed().as_micros() as u64;
    }

    // silent / trace 共通で、予約有効性再検証（Must 3）と本人通常移動後差分評価（Must 1）を実行。
    let slots_before = reservation_slots(&plan);
    let (mut reservation_status, post_move_step_fuel) =
        revalidate_and_evaluate_chosen(world, player, chosen_entity, Some(&command), &mut plan);
    // 通常Waitだけを給油行動・代替通常移動へ差し替える。実行直前の盤面で占有・到達・安全性を確認する。
    let rewrite = match &command {
        AiCommand::Wait { target_pos } if policy.rewrites() && source == CommandSource::Normal => {
            plan_wait_rewrite(
                world,
                player,
                chosen_entity,
                (target_pos.x, target_pos.y),
                &mut plan,
            )
        }
        _ => Rewrite::none(),
    };
    // 使わなかった代替通常移動先は残さない（Cで差し替えなかった・保護Wait・無効化など）。
    // 残すと、実行されない終点が他部隊の候補・給油枠を除外してしまう。
    if policy.rewrites() && rewrite.kind != "alt_normal" {
        plan.alternatives.remove(&chosen_entity);
    }
    // 保護された発行元のWaitなど、差し替えずに給油先へ入らない命令は、今手番の給油枠を解放して
    // まだ行動できる落選者へ回す（Wait以外の命令は再検証側で解放済み）。
    if policy.rewrites()
        && rewrite.dest.is_none()
        && let AiCommand::Wait { target_pos } = &command
        && plan.reservations.get(&chosen_entity).is_some_and(|r| {
            r.arrival_turn_offset <= 1 && r.base_cell != (target_pos.x, target_pos.y)
        })
    {
        release_today_slot(world, player, chosen_entity, &mut plan);
        reservation_status = "released_command_incompatible";
    }

    let reservation = plan.reservations.get(&chosen_entity).cloned();
    let eval_opt = plan.evals_by_entity.get(&chosen_entity).cloned();
    let step_num = plan.step;
    let res_count = plan.reservations.len();
    let winners_snapshot = if m == ShadowMode::Trace {
        plan.allocation.winners.clone()
    } else {
        Vec::new()
    };
    let rejected_snapshot = if m == ShadowMode::Trace {
        plan.allocation.rejected.clone()
    } else {
        Vec::new()
    };
    let swapped_snapshot = if m == ShadowMode::Trace {
        plan.allocation.swapped.clone()
    } else {
        Vec::new()
    };

    // 占領で拠点所有権が変わり得る場合、次の手番内アクションで所有数の変化だけ確認する。
    if is_capture_cmd {
        plan.check_capture_dirty = true;
    }

    let final_command = match rewrite.dest {
        Some((x, y)) => AiCommand::Wait {
            target_pos: GridPosition { x, y },
        },
        None => command.clone(),
    };
    if m == ShadowMode::Gate1 {
        // 実行直後の到着位置・燃料は、次の記録機会に現在の盤面から読む。
        EXECUTED.with(|r| r.borrow_mut().push((chosen_entity, turn)));
    }

    // Silent モードでは JSON 生成・stderr 出力せず、判断更新済みの計画を戻して終了する。
    if m == ShadowMode::Silent || m == ShadowMode::Off {
        PLAN.with(|slot| *slot.borrow_mut() = Some(plan));
        return final_command;
    }
    if m == ShadowMode::Gate1 {
        emit_gate1(
            &plan,
            &Gate1Entry {
                turn,
                player,
                entity: chosen_entity,
                via,
                source,
                original: &command,
                executed: &final_command,
                rewrite,
                status: reservation_status,
                slots_before: &slots_before,
            },
        );
        PLAN.with(|slot| *slot.borrow_mut() = Some(plan));
        return final_command;
    }

    // Trace モードでまだ実経路燃料が未計算の場合のみ計算してログ出力する。
    let t_path = prof_on.then(Instant::now);
    let step_fuel: Option<u32> = if post_move_step_fuel.is_some() {
        post_move_step_fuel
    } else if let (Some(dest), Some(ev)) = (planned_dest, eval_opt.as_ref()) {
        if dest == ev.position {
            Some(0)
        } else {
            let board = PlayerBoard::observe(world, player);
            let occupancy = board.occupancy();
            board
                .units
                .iter()
                .find(|u| u.entity == chosen_entity)
                .and_then(|u| {
                    let reachable = calculate_reachable_tile_costs_and_fuel(
                        &board.map,
                        &occupancy,
                        (u.position.x, u.position.y),
                        u.stats.movement_type,
                        u.stats.max_movement,
                        u.fuel.unwrap_or(0),
                        player,
                        u.stats.unit_type,
                        &board.registry,
                    );
                    reachable.get(&dest).map(|&(_, fuel_used)| fuel_used)
                })
        }
    } else {
        None
    };
    if let Some(start) = t_path {
        plan.profile.path_fuel_us += start.elapsed().as_micros() as u64;
    }

    let eligible_count = plan.evals_by_entity.len();
    let mut need_count = 0usize;
    let mut zero_fuel_count = 0usize;
    let mut above_boundary_count = 0usize;
    let mut unknown_mission_count = 0usize;
    let mut reachable_without_refuel_count = 0usize;
    let mut on_base_count = 0usize;
    for ev in plan.evals_by_entity.values() {
        if ev.mobility_state.is_fuel_immobilized()
            && ev.skip_reason != Some(SkipReason::AlreadyOnOwnBase)
        {
            zero_fuel_count += 1;
        }
        if ev.need_kind.is_some() {
            need_count += 1;
        }
        match ev.skip_reason {
            Some(SkipReason::AboveReviewBoundary) => above_boundary_count += 1,
            Some(SkipReason::MissionUnknown) => unknown_mission_count += 1,
            Some(SkipReason::MissionReachableWithoutRefuel) => {
                reachable_without_refuel_count += 1;
            }
            Some(SkipReason::AlreadyOnOwnBase) => on_base_count += 1,
            _ => {}
        }
    }

    let evals_json: Vec<Value> = eval_opt
        .as_ref()
        .map(|ev| vec![eval_to_json(ev, true, step_fuel, reservation.as_ref())])
        .unwrap_or_default();

    let reservation_is_provisional = reservation
        .as_ref()
        .is_some_and(|r| r.arrival_turn_offset > 1);
    let line = json!({
        "turn": turn,
        "player": player.0,
        "step": step_num,
        "chosen_id": chosen_entity.to_bits(),
        "chosen_layer": via,
        "chosen_cmd": format!("{command:?}"),
        "chosen_dest": planned_dest.map(|(x, y)| [x, y]),
        "chosen_step_fuel": step_fuel,
        "post_move_evaluated": post_move_step_fuel.is_some(),
        "chosen_reservation": reservation,
        "reservation_status": reservation_status,
        "reservation_is_provisional": reservation_is_provisional,
        "active_reservations": res_count,
        "summary": {
            "eligible": eligible_count,
            "need_refuel": need_count,
            "fuel_immobilized_off_base": zero_fuel_count,
            "above_boundary": above_boundary_count,
            "unknown_mission": unknown_mission_count,
            "mission_reachable": reachable_without_refuel_count,
            "on_base": on_base_count,
            "winners": winners_snapshot.len(),
            "rejected": rejected_snapshot.len(),
            "swapped": swapped_snapshot.len(),
        },
        "allocation": {
            "winners": winners_snapshot,
            "rejected": rejected_snapshot,
            "swapped": swapped_snapshot,
        },
        "evals": evals_json,
    });
    eprintln!("GRF_STEP {line}");

    PLAN.with(|slot| *slot.borrow_mut() = Some(plan));
    final_command
}

fn command_target_cell(command: &AiCommand) -> Option<Cell> {
    match command {
        AiCommand::Attack { target_pos, .. }
        | AiCommand::Capture { target_pos }
        | AiCommand::Wait { target_pos }
        | AiCommand::Load { target_pos, .. }
        | AiCommand::Supply { target_pos, .. }
        | AiCommand::Merge { target_pos, .. } => Some((target_pos.x, target_pos.y)),
        AiCommand::Drop {
            transport_target_pos,
            ..
        } => Some((transport_target_pos.x, transport_target_pos.y)),
    }
}

fn eval_to_json(
    eval: &UnitRefuelEvaluation,
    is_chosen: bool,
    step_fuel: Option<u32>,
    reservation: Option<&RefuelReservation>,
) -> Value {
    json!({
        "id": eval.entity.to_bits(),
        "type": eval.unit_type,
        "role": eval.role,
        "required_role_count": eval.required_role_count,
        "mobility_state": eval.mobility_state,
        "pos": [eval.position.0, eval.position.1],
        "is_chosen": is_chosen,
        "fuel": eval.fuel,
        "max_fuel": eval.max_fuel,
        "mv": eval.max_movement,
        "hp": eval.hp,
        "cost": eval.unit_cost,
        "mission_source": eval.mission.source,
        "mission_goal": eval.mission.representative.map(|(x, y)| [x, y]),
        "mission_fuel": eval.mission_fuel_from_here.map(|f| f.0),
        "mission_margin": eval.mission_margin_from_here.map(|m| m.0),
        "base_fuel": eval.base_fuel_from_here.map(|f| f.0),
        "review_boundary": eval.review_boundary,
        "planned_step_fuel": step_fuel.or(eval.planned_step_fuel),
        "loses_last_safe_return": eval.loses_last_safe_return,
        "post_move_immobilized": eval.post_move_immobilized,
        "alternative_normal_dest": eval.alternative_normal_dest.map(|(x, y)| [x, y]),
        "field_resupply": eval.field_resupply,
        "replacements": eval.replacement_ally_ids.iter().map(|e| e.to_bits()).collect::<Vec<_>>(),
        "blockage": eval.blockage,
        "need_kind": eval.need_kind,
        "blockage_contributes": eval.blockage_contributes,
        "skip_reason": eval.skip_reason,
        "avoidable_damage": eval.avoidable_damage,
        "last_chance_now": eval.last_chance_now,
        "reservation": reservation,
        "bases": eval.base_candidates.iter().take(5).collect::<Vec<_>>(),
    })
}
