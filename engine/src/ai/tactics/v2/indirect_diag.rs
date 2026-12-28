//! 診断（`OPENWARS_INDIRECT_CHOICE_DIAG=1`、既定では無効）: 間接部隊の標的選びの内訳を出す。
//!
//! 行動選択の1回ごとに、間接部隊がその場から撃てる各標的の扱い（優先度・score、または外した理由）を
//! 集めておき、選ばれた1手が間接部隊のものなら、その部隊の内訳を stderr へ1行で出す。
//! 間接部隊は移動した手番に撃てないため、その場のマスの候補だけを集める。
//! AIの候補・順位・scoreは変えない。

use crate::ai::command::AiCommand;
use crate::ai::tactics::scoring::Rank;
use crate::collections::HashMap;
use crate::components::EntityId;
use crate::components::{GridPosition, Health, UnitStats};
use crate::resources::MatchState;
use bevy_ecs::prelude::*;
use serde_json::{Value, json};
use std::cell::RefCell;

thread_local! {
    // 行動選択1回ぶんの、部隊ごとの標的の内訳
    static OFFERS: RefCell<HashMap<Entity, Vec<Value>>> = RefCell::new(HashMap::default());
}

/// 診断が有効か。
pub(super) fn enabled() -> bool {
    std::env::var("OPENWARS_INDIRECT_CHOICE_DIAG").is_ok_and(|value| value == "1")
}

/// 行動選択の始めに、前回の内訳を捨てる。
pub(super) fn begin() {
    if enabled() {
        OFFERS.with(|offers| offers.borrow_mut().clear());
    }
}

/// 標的1つの扱いを記録する。`outcome` は採用なら (優先度, score)、外したなら理由。
pub(super) fn record(
    world: &World,
    unit: Entity,
    target: Entity,
    outcome: Result<Rank, &str>,
    damage: Option<u32>,
) {
    if !enabled() {
        return;
    }
    let kind = world
        .get::<UnitStats>(target)
        .map_or("?", |stats| stats.unit_type.as_str());
    let hp = world.get::<Health>(target).map(|health| health.current);
    let at = world
        .get::<GridPosition>(target)
        .map(|position| [position.x, position.y]);
    let entry = match outcome {
        Ok((priority, score)) => json!({
            "target": target.id_bits(), "type": kind, "hp": hp, "at": at, "damage": damage,
            "priority": format!("{priority:?}"), "score": score,
        }),
        Err(reason) => json!({
            "target": target.id_bits(), "type": kind, "hp": hp, "at": at, "damage": damage,
            "rejected": reason,
        }),
    };
    OFFERS.with(|offers| offers.borrow_mut().entry(unit).or_default().push(entry));
}

/// 選ばれた1手が間接部隊のものなら、その部隊の標的の内訳と選んだ手を出す。
pub(super) fn report(world: &World, chosen: Option<(Rank, Entity, &AiCommand)>) {
    if !enabled() {
        return;
    }
    let Some(((priority, score), entity, command)) = chosen else {
        return;
    };
    let Some(stats) = world.get::<UnitStats>(entity) else {
        return;
    };
    if stats.min_range <= 1 {
        return;
    }
    let offers = OFFERS.with(|offers| offers.borrow().get(&entity).cloned().unwrap_or_default());
    let position = world.get::<GridPosition>(entity).copied();
    let (kind, target) = match command {
        AiCommand::Attack { target_entity, .. } => ("Attack", Some(target_entity.id_bits())),
        AiCommand::Wait { target_pos } => {
            if Some(*target_pos) == position {
                ("Stay", None)
            } else {
                ("Move", None)
            }
        }
        _ => ("Other", None),
    };
    eprintln!(
        "INDIRECT-CHOICE {}",
        json!({
            "turn": world.get_resource::<MatchState>().map(|m| m.current_turn_number.0),
            "unit": entity.id_bits(),
            "unit_type": stats.unit_type.as_str(),
            "hp": world.get::<Health>(entity).map(|health| health.current),
            "at": position.map(|p| [p.x, p.y]),
            "chosen": kind,
            "chosen_target": target,
            "chosen_priority": format!("{priority:?}"),
            "chosen_score": score,
            "offers": offers,
        })
    );
}
