//! 診断専用。選択済み命令と手番開始時の全機を別々に記録し、無命令の機体も追跡する。
use super::assessment::Assessment;
use super::*;
use crate::ai::{AiVersion, command::AiCommand, resolve_player_ai_version};
use crate::components::EntityId;
use crate::components::{Faction, PlayerId, UnitStats};
use crate::resources::MatchState;
use bevy_ecs::world::{World, WorldId};
use serde_json::{Value, json};
use std::{cell::Cell as Slot, sync::OnceLock};

pub(super) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("OPENWARS_TRACE_AIR_RETURN").as_deref() == Ok("1"))
}

fn turn(world: &World) -> u32 {
    world.resource::<MatchState>().current_turn_number.0
}

pub(super) fn aircraft(board: &PlayerBoard) -> impl Iterator<Item = Entity> + '_ {
    board
        .units
        .iter()
        .filter(|u| {
            u.owner == board.player
                && u.stats.movement_type == MovementType::Air
                && u.is_deployed()
                && u.health != Some(0)
        })
        .map(|u| u.entity)
}

pub(super) fn current(b: &ReturnBoard) -> Option<Flight> {
    let p = b.plane;
    Some(Flight {
        id: p.entity,
        pos: (p.position.x, p.position.y),
        fuel: p.fuel?,
        spent: p.action_completed.unwrap_or(false),
    })
}

pub(super) fn write(world: &World, player: PlayerId, mut row: Value) {
    row["turn"] = turn(world).into();
    row["player"] = player.0.into();
    eprintln!("AIR_RETURN {row}");
}

pub(crate) fn trace_start(world: &mut World, player: PlayerId) {
    if !enabled() {
        return;
    }
    // 1命令ごとに手番入口を通るが、AI状態にはフラグを追加しない。
    thread_local! {static LAST:Slot<Option<(WorldId,PlayerId,u32)>>=const {Slot::new(None)};}
    let key = Some((world.id(), player, turn(world)));
    if LAST.with(|slot| slot.replace(key) == key) {
        return;
    }
    let board = PlayerBoard::observe(world, player);
    write(world, player, json!({"kind":"Turn"}));
    for id in aircraft(&board) {
        if let Some(b) = ReturnBoard::new(&board, id)
            && let Some(f) = current(&b)
        {
            write(
                world,
                player,
                json!({"kind":"Start","unit":id.id_bits(),"before":f,"now":estimate(&b,f),"blocked":b.blocked}),
            );
        }
    }
}

pub(crate) fn trace_command(world: &mut World, entity: Entity, command: &AiCommand) {
    if !enabled() {
        return;
    }
    let Some(&Faction(player)) = world.get::<Faction>(entity) else {
        return;
    };
    if resolve_player_ai_version(world, player) != AiVersion::V4 {
        return;
    }
    let air = |id| {
        world
            .get::<UnitStats>(id)
            .is_some_and(|s| s.movement_type == MovementType::Air)
    };
    if !air(entity)
        && !matches!(command,AiCommand::Load{transport_entity,..} if air(*transport_entity))
    {
        return;
    }
    let board = PlayerBoard::observe(world, player);
    if let Some(row) = command_row(world, &board, entity, command) {
        write(world, player, row);
    }
}

pub(super) fn command_row(
    world: &World,
    board: &PlayerBoard,
    entity: Entity,
    command: &AiCommand,
) -> Option<Value> {
    assessment::assess(world, board, entity, command).map(|a| row(&a))
}

/// 見積りを診断の1行へ変換する。
pub(super) fn row(a: &Assessment) -> Value {
    let reason = match (&a.now, &a.next) {
        (_, Ok(_)) => "Continue",
        (_, Err(Failure::Occupied)) => "Coordinate",
        (Ok(_), Err(_)) => "LoseReturn",
        _ => "AlreadyUnavailable",
    };
    json!({"kind":a.kind,"unit":a.id.id_bits(),"before":a.before,"after":a.after,"now":a.now,"next":a.next,"reason":reason,"blocked":a.blocked})
}
