//! 診断専用。選択済み命令と手番開始時の全機を別々に記録し、無命令の機体も追跡する。
use super::*;
use crate::ai::{AiVersion, command::AiCommand, resolve_player_ai_version};
use crate::components::{Faction, PlayerId, UnitStats};
use crate::resources::MatchState;
use bevy_ecs::world::{World, WorldId};
use serde_json::{Value, json};
use std::{cell::Cell as Slot, sync::OnceLock};

fn enabled() -> bool {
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

fn current(b: &ReturnBoard) -> Option<Flight> {
    let p = b.plane;
    Some(Flight {
        id: p.entity,
        pos: (p.position.x, p.position.y),
        fuel: p.fuel?,
        spent: p.action_completed.unwrap_or(false),
    })
}

fn write(world: &World, player: PlayerId, mut row: Value) {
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
                json!({"kind":"Start","unit":id.to_bits(),"before":f,"now":estimate(&b,f),"blocked":b.blocked}),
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
    use AiCommand::*;
    let (id, kind, target) = match command {
        Drop {
            transport_target_pos,
            ..
        } => (entity, "Drop", transport_target_pos),
        Load {
            transport_entity,
            target_pos,
        } if aircraft(board).any(|e| e == *transport_entity) => {
            (*transport_entity, "Board", target_pos)
        }
        Load { target_pos, .. } => (entity, "Load", target_pos),
        Attack { target_pos, .. } => (entity, "Attack", target_pos),
        Wait { target_pos } => (entity, "Wait", target_pos),
        // 合流元は消滅するので帰投対象にしない。
        Merge { .. } | Capture { .. } | Supply { .. } => return None,
    };
    let mut b = ReturnBoard::new(board, id)?;
    let mut before = current(&b)?;
    // 連続降車中は未完了でも移動済みであり、その手番の帰投はできない。
    before.spent |= world
        .get::<crate::components::HasMoved>(id)
        .is_some_and(|m| m.0);
    let now = estimate(&b, before);
    let blocked = b.blocked;
    if id != entity
        && let Some(rider) = board.units.iter().find(|u| u.entity == entity)
    {
        let from = (rider.position.x, rider.position.y);
        b.occupied.remove(&from);
        if board.properties.iter().any(|p| {
            p.position == rider.position
                && p.owner == Some(board.player)
                && p.terrain == Terrain::Airport
        }) {
            b.sites.push((from, None));
        }
    }
    let pos = (target.x, target.y);
    let cost = if pos == before.pos {
        0
    } else {
        b.moves(before.pos, before.fuel).get(&pos)?.1
    };
    // 搭載時は乗客と輸送機の双方が行動済み。降車後の歩兵は新たな占有者になる。
    let after = Flight {
        id,
        pos,
        fuel: before.fuel.checked_sub(cost)?,
        spent: true,
    };
    if let Drop {
        cargo_drop_pos,
        cargo_entity,
        ..
    } = command
    {
        let cell = (cargo_drop_pos.x, cargo_drop_pos.y);
        if let Some(u) = board.units.iter().find(|u| u.entity == *cargo_entity) {
            b.occupied.insert(
                cell,
                OccupantInfo {
                    player_id: u.owner,
                    unit_type: u.stats.unit_type,
                    is_transport: false,
                    loadable_types: Vec::new(),
                    free_slots: 0,
                },
            );
            b.blocked |= b.sites.iter().any(|s| s.0 == cell);
            b.sites.retain(|s| s.0 != cell);
        }
    }
    let next = estimate(&b, after);
    let reason = match (&now, &next) {
        (_, Ok(_)) => "Continue",
        (_, Err(Failure::Occupied)) => "Coordinate",
        (Ok(_), Err(_)) => "LoseReturn",
        _ => "AlreadyUnavailable",
    };
    Some(
        json!({"kind":kind,"unit":id.to_bits(),"before":before,"after":after,"now":now,"next":next,"reason":reason,"blocked":blocked}),
    )
}
