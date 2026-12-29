//! 診断（`OPENWARS_ACTION_LOG=1`、既定では無効）: AI が発行した部隊の命令を、1件ずつ stderr へ
//! `ACTION {json}` の1行で出す。部隊・兵種・命令前の位置とHP・命令・どの層の命令か（`via`）を含む。
//!
//! 通常の戦術（tactics/v2）が選んだ手なら、その優先度・score・任務・分隊の目標も添える
//! （v2 が選んだ直後に [`note_tactics_choice`] で控え、発行時に同じ部隊なら付ける）。
//! AI の候補・順位・score は変えない。

use crate::ai::command::AiCommand;
use crate::ai::decision_record::{self, DecisionLayer};
use crate::ai::tactics::scoring::ActionPriority;
use crate::components::EntityId;
use crate::components::{Faction, GridPosition, Health, UnitStats};
use crate::resources::MatchState;
use bevy_ecs::prelude::*;
use serde_json::{Value, json};
use std::cell::RefCell;

thread_local! {
    // 通常の戦術が最後に選んだ手（部隊と、その判断の内訳）
    static LAST_CHOICE: RefCell<Option<(Entity, Value)>> = const { RefCell::new(None) };
    // 命令を出す層の名前（発行の直前に控える。先撃ち・運搬など）
    static LAYER: RefCell<Option<(Entity, DecisionLayer)>> = const { RefCell::new(None) };
}

/// これから発行する `entity` の命令を決めた層を控える（[`record`] が `layer` として添える）。
/// 判断の記録（[`decision_record`]）にも同じ層を渡す。
pub(crate) fn note_layer(entity: Entity, layer: DecisionLayer) {
    decision_record::note_layer(entity, layer);
    if enabled() {
        LAYER.with(|last| *last.borrow_mut() = Some((entity, layer)));
    }
}

/// 診断が有効か。
pub(crate) fn enabled() -> bool {
    std::env::var("OPENWARS_ACTION_LOG").is_ok_and(|value| value == "1")
}

/// 通常の戦術が選んだ手の内訳を控える（発行時に [`record`] が添える）。
/// 優先度と点数は判断の記録（[`decision_record`]）にも渡す。
/// `mission` と `squad_target` を引く `context` は、診断が有効なときだけ呼ぶ。
pub(crate) fn note_tactics_choice(
    entity: Entity,
    priority: ActionPriority,
    score: i32,
    context: impl FnOnce() -> (String, Option<[usize; 2]>),
) {
    decision_record::note_tactics(entity, priority, score);
    if enabled() {
        let (mission, squad_target) = context();
        let detail = json!({
            "priority": format!("{priority:?}"),
            "score": score,
            "mission": mission,
            "squad_target": squad_target,
        });
        LAST_CHOICE.with(|last| *last.borrow_mut() = Some((entity, detail)));
    }
}

/// 発行する命令を1行で出す。`via` は命令を出した経路（unit / transport など）。
pub(crate) fn record(world: &World, entity: Entity, via: &str, command: &AiCommand) {
    if !enabled() {
        return;
    }
    // 控えた内訳は、同じ部隊の命令のときだけ使い、使ったら捨てる
    let tactics = LAST_CHOICE.with(|last| {
        let mut last = last.borrow_mut();
        match last.as_ref() {
            Some((chosen, _)) if *chosen == entity => last.take().map(|(_, detail)| detail),
            _ => None,
        }
    });
    let layer = LAYER.with(|last| {
        let mut last = last.borrow_mut();
        match last.as_ref() {
            Some((noted, _)) if *noted == entity => last.take().map(|(_, layer)| layer),
            _ => None,
        }
    });
    let turn = world
        .get_resource::<MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    let line = json!({
        "turn": turn,
        "player": world.get::<Faction>(entity).map(|faction| faction.0.0),
        "unit": entity.id_bits(),
        "type": world.get::<UnitStats>(entity).map(|stats| stats.unit_type.as_str()),
        "at": world.get::<GridPosition>(entity).map(|position| [position.x, position.y]),
        "hp": world.get::<Health>(entity).map(|health| health.current),
        "via": via,
        "layer": layer
            .map(DecisionLayer::log_name)
            .or(tactics.as_ref().map(|_| "tactics")),
        "command": format!("{command:?}"),
        "tactics": tactics,
    });
    eprintln!("ACTION {line}");
}
