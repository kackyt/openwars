//! 限られた補給拠点の割当・競合解消・手番内予約保持（Must 3）。
//!
//! 設計書 3.3 に従い、個体ごとの先着順ではなく、全候補を比較してから割り当てる:
//! 1. 実行可能性（自軍所有・適合・到達可能・給油後に効果あり・撃破圏外・空き）
//! 2. 回避できる損害（代替不能な役割欠落・重要閉塞 ＞ 代替可能な増援遅延）
//! 3. 同程度の損害なら、今を逃すと手段がなくなる部隊 ＞ 代替拠点なし ＞ 復帰遅延小 ＞ 安定ID・座標順
//! 4. 拠点×到着手番に1部隊。確定済みの予約スロットは同手番内の別部隊へ二重割当しない。

use super::Cell;
use super::demand::{BaseCandidate, RefuelNeedKind, UnitRefuelEvaluation};
use crate::collections::{HashMap, HashSet};
use crate::components::EntityId;
use bevy_ecs::prelude::Entity;
use serde::Serialize;

/// 同手番内で保持する確定済みの仮予約。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RefuelReservation {
    pub unit_id: u64,
    pub base_cell: Cell,
    pub arrival_turn_offset: u32,
    pub need_kind: RefuelNeedKind,
    pub avoidable_damage: u32,
}

impl RefuelReservation {
    pub(crate) fn slot(&self) -> (Cell, u32) {
        (self.base_cell, self.arrival_turn_offset)
    }
}

/// 割当の勝者エントリ。
#[derive(Debug, Clone, Serialize)]
pub(crate) struct RefuelAllocation {
    pub unit_id: u64,
    pub unit_type: String,
    pub need_kind: RefuelNeedKind,
    pub base_cell: Cell,
    pub est_arrival_turn_offset: u32,
    pub avoidable_damage: u32,
    pub last_chance_now: bool,
    pub alt_base_count: usize,
    pub mission_return_turns: Option<u32>,
    pub reason: String,
}

/// 割当から落選したエントリ。
#[derive(Debug, Clone, Serialize)]
pub(crate) struct RefuelRejection {
    pub unit_id: u64,
    pub unit_type: String,
    pub need_kind: RefuelNeedKind,
    pub avoidable_damage: u32,
    pub wanted_bases: Vec<Cell>,
    pub reason: String,
}

/// 同重要度帯での振り替え記録（🟡5）。
#[derive(Debug, Clone, Serialize)]
pub(crate) struct RefuelSwap {
    pub incomer_unit_id: u64,
    pub displaced_unit_id: u64,
    pub from_base: Cell,
    pub to_base: Cell,
    pub arrival_turn_offset: u32,
}

/// 競合解消の結果。
#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct AllocationPlan {
    pub winners: Vec<RefuelAllocation>,
    pub rejected: Vec<RefuelRejection>,
    pub swapped: Vec<RefuelSwap>,
}

/// 1部隊が割当で優先されるキー（小さいほど優先）。
fn priority_key(
    eval: &UnitRefuelEvaluation,
    feasible_count: usize,
) -> (std::cmp::Reverse<u32>, bool, usize, u32, u64) {
    let best_return = eval
        .base_candidates
        .iter()
        .filter(|b| b.feasible_for_need(eval.need_kind))
        .filter_map(|b| b.mission_return_turns.map(|turns| turns.0))
        .min()
        .unwrap_or(u32::MAX);
    (
        std::cmp::Reverse(eval.avoidable_damage),
        !eval.last_chance_now,
        feasible_count,
        best_return,
        eval.entity.id_bits(),
    )
}

/// 既存予約なしでの割当（単体テスト用）。
#[cfg(test)]
pub(crate) fn allocate_refuel_bases(evals: &[UnitRefuelEvaluation]) -> AllocationPlan {
    let empty = HashMap::default();
    allocate_refuel_bases_with_existing(evals, &empty)
}

/// 確定済みの既存予約 `existing` を保持したまま、未予約の候補だけを割り当てる。
///
/// 行動済みになった部隊は `evals` から外れても、`existing` に入っている限り
/// その `(拠点セル, 到着手番オフセット)` スロットは他部隊へ二重割当されない。
pub(crate) fn allocate_refuel_bases_with_existing(
    evals: &[UnitRefuelEvaluation],
    existing: &HashMap<Entity, RefuelReservation>,
) -> AllocationPlan {
    // すでに確定済みのスロットを保護セットとして登録。
    let mut locked_slots: HashSet<(Cell, u32)> = HashSet::default();
    for res in existing.values() {
        locked_slots.insert(res.slot());
    }

    let mut candidates: Vec<(&UnitRefuelEvaluation, Vec<&BaseCandidate>)> = evals
        .iter()
        .filter(|e| e.need_kind.is_some() && !existing.contains_key(&e.entity))
        .map(|e| {
            let mut bases: Vec<&BaseCandidate> = e
                .base_candidates
                .iter()
                .filter(|b| b.feasible_for_need(e.need_kind))
                .collect();
            bases.sort_by_key(|b| {
                (
                    b.mission_return_turns.map_or(u32::MAX, |turns| turns.0),
                    b.est_turns.map_or(u32::MAX, |turns| turns.0),
                    b.fuel_cost.map_or(u32::MAX, |fuel| fuel.0),
                    b.cell,
                )
            });
            (e, bases)
        })
        .collect();

    // 列挙順不変のため、決定的な優先度順でソート。
    candidates.sort_by_key(|(e, bases)| priority_key(e, bases.len()));

    let mut slot_owner: HashMap<(Cell, u32), usize> = HashMap::default();
    let mut assigned_base: HashMap<usize, (Cell, u32, Option<u32>)> = HashMap::default();
    let mut swapped: Vec<RefuelSwap> = Vec::new();

    for idx in 0..candidates.len() {
        let mut visited_slots: HashSet<(Cell, u32)> = HashSet::default();
        let current_damage = candidates[idx].0.avoidable_damage;
        let _ = try_augment(
            idx,
            current_damage,
            &candidates,
            &locked_slots,
            &mut slot_owner,
            &mut assigned_base,
            &mut visited_slots,
            &mut swapped,
        );
    }

    let mut winners = Vec::new();
    let mut rejected = Vec::new();
    for (idx, (eval, bases)) in candidates.iter().enumerate() {
        let need_kind = eval.need_kind.expect("filtered to Some");
        if let Some(&(base_cell, arrival, return_turns)) = assigned_base.get(&idx) {
            winners.push(RefuelAllocation {
                unit_id: eval.entity.id_bits(),
                unit_type: eval.unit_type.clone(),
                need_kind,
                base_cell,
                est_arrival_turn_offset: arrival,
                avoidable_damage: eval.avoidable_damage,
                last_chance_now: eval.last_chance_now,
                alt_base_count: bases.len(),
                mission_return_turns: return_turns,
                reason: "allocated".to_owned(),
            });
        } else {
            let wanted: Vec<Cell> = bases.iter().map(|b| b.cell).collect();
            let reason = if bases.is_empty() {
                "no_feasible_base".to_owned()
            } else {
                "outprioritized_for_slot".to_owned()
            };
            rejected.push(RefuelRejection {
                unit_id: eval.entity.id_bits(),
                unit_type: eval.unit_type.clone(),
                need_kind,
                avoidable_damage: eval.avoidable_damage,
                wanted_bases: wanted,
                reason,
            });
        }
    }

    winners.sort_by_key(|w| {
        (
            std::cmp::Reverse(w.avoidable_damage),
            !w.last_chance_now,
            w.unit_id,
        )
    });
    rejected.sort_by_key(|r| (std::cmp::Reverse(r.avoidable_damage), r.unit_id));

    AllocationPlan {
        winners,
        rejected,
        swapped,
    }
}

/// 同じ重要度帯の範囲で代替スロットへ譲り、可能な限り多くの同等部隊を割り当てる。
/// `locked_slots`（既確定予約）は絶対に奪わない。
#[allow(clippy::too_many_arguments)]
fn try_augment(
    idx: usize,
    min_damage: u32,
    candidates: &[(&UnitRefuelEvaluation, Vec<&BaseCandidate>)],
    locked_slots: &HashSet<(Cell, u32)>,
    slot_owner: &mut HashMap<(Cell, u32), usize>,
    assigned_base: &mut HashMap<usize, (Cell, u32, Option<u32>)>,
    visited_slots: &mut HashSet<(Cell, u32)>,
    swapped: &mut Vec<RefuelSwap>,
) -> bool {
    let (_, ref bases) = candidates[idx];
    for base in bases {
        let arrival = base.est_turns.map_or(0, |turns| turns.0);
        let slot = (base.cell, arrival);
        if locked_slots.contains(&slot) || !visited_slots.insert(slot) {
            continue;
        }
        match slot_owner.get(&slot).copied() {
            None => {
                slot_owner.insert(slot, idx);
                assigned_base.insert(
                    idx,
                    (
                        base.cell,
                        arrival,
                        base.mission_return_turns.map(|turns| turns.0),
                    ),
                );
                return true;
            }
            Some(existing_idx) => {
                if candidates[existing_idx].0.avoidable_damage == min_damage {
                    let prev_assigned = assigned_base.get(&existing_idx).copied();
                    let swap_checkpoint = swapped.len();
                    if try_augment(
                        existing_idx,
                        min_damage,
                        candidates,
                        locked_slots,
                        slot_owner,
                        assigned_base,
                        visited_slots,
                        swapped,
                    ) {
                        let new_assigned = assigned_base.get(&existing_idx).copied();
                        if let (Some((from_base, _, _)), Some((to_base, _, _))) =
                            (prev_assigned, new_assigned)
                            && from_base != to_base
                        {
                            swapped.push(RefuelSwap {
                                incomer_unit_id: candidates[idx].0.entity.id_bits(),
                                displaced_unit_id: candidates[existing_idx].0.entity.id_bits(),
                                from_base,
                                to_base,
                                arrival_turn_offset: arrival,
                            });
                        }
                        slot_owner.insert(slot, idx);
                        assigned_base.insert(
                            idx,
                            (
                                base.cell,
                                arrival,
                                base.mission_return_turns.map(|turns| turns.0),
                            ),
                        );
                        return true;
                    } else {
                        swapped.truncate(swap_checkpoint);
                    }
                }
            }
        }
    }
    false
}
