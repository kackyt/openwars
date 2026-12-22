//! 命令の前後で帰投の可否がどう変わるか。診断と命令の差し替えで同じ見積りを使う。
use super::*;
use crate::ai::command::AiCommand;
use bevy_ecs::world::World;

/// 1命令の前後の帰投見積り。
pub(super) struct Assessment {
    pub(super) id: Entity,
    pub(super) kind: &'static str,
    pub(super) before: Flight,
    pub(super) after: Flight,
    /// 命令を実行せず、今すぐ帰る場合。
    pub(super) now: ReturnEstimate,
    /// 命令を実行した後に帰る場合。
    pub(super) next: ReturnEstimate,
    /// 命令前に、占有または満載で使えない帰投先があったか。
    pub(super) blocked: bool,
}

/// 命令を実行した場合の帰投見積り。盤面は変更しない。
/// 帰投の対象にならない命令や、実行できない移動では `None`。
pub(super) fn assess(
    world: &World,
    board: &PlayerBoard,
    entity: Entity,
    command: &AiCommand,
) -> Option<Assessment> {
    use AiCommand::*;
    let (id, kind, target) = match command {
        Drop {
            transport_target_pos,
            ..
        } => (entity, "Drop", transport_target_pos),
        Load {
            transport_entity,
            target_pos,
        } if shadow::aircraft(board).any(|e| e == *transport_entity) => {
            (*transport_entity, "Board", target_pos)
        }
        Load { target_pos, .. } => (entity, "Load", target_pos),
        Attack { target_pos, .. } => (entity, "Attack", target_pos),
        Wait { target_pos } => (entity, "Wait", target_pos),
        // 合流元は消滅するので帰投対象にしない。
        Merge { .. } | Capture { .. } | Supply { .. } => return None,
    };
    let mut b = ReturnBoard::new(board, id)?;
    let mut before = shadow::current(&b)?;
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
    Some(Assessment {
        id,
        kind,
        before,
        after,
        now,
        next,
        blocked,
    })
}
