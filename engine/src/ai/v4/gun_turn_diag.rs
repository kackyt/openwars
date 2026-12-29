//! 診断（`OPENWARS_GUN_TURN_DIAG=1`、既定では無効）: 降りている砲台が手番の中で撃ったか、撃たなかったなら
//! なぜかを調べるための記録。AIの判断は変えない。
//!
//! - 手番の最初の判断の前に、降りている砲台ごとに、位置・弾・射程（最小〜最大）にいる敵を記録する。
//! - 手番の中で、砲台と砲台を載せた輸送車に出した命令を、出した層（`via`）つきで記録する。
//! - 手番の終わりに、砲台ごとに1行（`GUN-TURN {json}`）を stderr へ出す。手番の初めに射程にいた敵が
//!   手番の終わりに残っているか（同じ位置に生きているか）も添える（自軍の手番の間、敵は動かない）。

use crate::ai::command::AiCommand;
use crate::collections::HashMap;
use crate::components::EntityId;
use crate::components::{
    Ammo, Faction, GridPosition, HasMoved, Health, PlayerId, Transporting, UnitStats,
};
use crate::resources::{DamageChart, Map, MatchState};
use bevy_ecs::prelude::*;
use serde_json::{Value, json};

/// 診断が有効か。
pub(crate) fn enabled() -> bool {
    std::env::var("OPENWARS_GUN_TURN_DIAG").is_ok_and(|value| value == "1")
}

/// 手番の初めの砲台1門の状態。
struct GunStart {
    entity: Entity,
    position: GridPosition,
    ammo: u32,
    moved: bool,
    /// 射程にいた敵（Entity, 兵種, HP, 位置, 基本ダメージ）
    in_range: Vec<(Entity, String, u32, GridPosition, u32)>,
}

/// 手番1回ぶんの記録。
#[derive(Resource)]
pub(crate) struct GunTurnDiag {
    player: PlayerId,
    turn: u32,
    guns: Vec<GunStart>,
    commands: HashMap<Entity, Vec<Value>>,
}

fn current_turn(world: &World) -> u32 {
    world
        .get_resource::<MatchState>()
        .map_or(0, |state| state.current_turn_number.0)
}

/// 手番の最初の判断の前に呼ぶ（同じ手番の2回目以降は何もしない）。
pub(crate) fn begin(world: &mut World, player: PlayerId) {
    if !enabled() {
        return;
    }
    let turn = current_turn(world);
    if world
        .get_resource::<GunTurnDiag>()
        .is_some_and(|diag| diag.player == player && diag.turn == turn)
    {
        return;
    }
    let (Some(map), Some(chart)) = (
        world.get_resource::<Map>(),
        world.get_resource::<DamageChart>(),
    ) else {
        return;
    };
    let mut guns = Vec::new();
    let mut enemies = Vec::new();
    for entity in world.iter_entities() {
        let (Some(stats), Some(faction), Some(position), Some(health)) = (
            entity.get::<UnitStats>(),
            entity.get::<Faction>(),
            entity.get::<GridPosition>(),
            entity.get::<Health>(),
        ) else {
            continue;
        };
        if entity.contains::<Transporting>() || health.current == 0 {
            continue;
        }
        if faction.0 == player {
            if super::artillery_ferry::is_ferried_gun(stats) {
                guns.push((
                    entity.id(),
                    *position,
                    stats.clone(),
                    entity.get::<Ammo>().map_or(0, |ammo| ammo.ammo1),
                    entity.get::<HasMoved>().is_some_and(|moved| moved.0),
                ));
            }
        } else {
            enemies.push((entity.id(), stats.unit_type, health.current, *position));
        }
    }
    let guns = guns
        .into_iter()
        .map(|(entity, position, stats, ammo, moved)| {
            let in_range = enemies
                .iter()
                .filter(|(_, _, _, at)| {
                    let distance = map.distance(position.x, position.y, at.x, at.y);
                    (stats.min_range..=stats.max_range).contains(&distance)
                })
                .map(|(enemy, kind, hp, at)| {
                    let damage = chart
                        .get_base_damage(stats.unit_type, *kind)
                        .unwrap_or_default();
                    (*enemy, kind.as_str().to_owned(), *hp, *at, damage)
                })
                .collect();
            GunStart {
                entity,
                position,
                ammo,
                moved,
                in_range,
            }
        })
        .collect();
    world.insert_resource(GunTurnDiag {
        player,
        turn,
        guns,
        commands: HashMap::default(),
    });
}

/// 部隊に出した命令を記録する（砲台への命令と、砲台を降ろす Drop）。
pub(crate) fn record(world: &mut World, entity: Entity, via: &str, command: &AiCommand) {
    if !enabled() {
        return;
    }
    let target = match command {
        AiCommand::Drop { cargo_entity, .. } => *cargo_entity,
        _ => entity,
    };
    let Some(mut diag) = world.get_resource_mut::<GunTurnDiag>() else {
        return;
    };
    if !diag.guns.iter().any(|gun| gun.entity == target) {
        return;
    }
    diag.commands
        .entry(target)
        .or_default()
        .push(json!({"via": via, "command": format!("{command:?}")}));
}

/// 手番の終わりに、砲台ごとの記録を stderr へ出す。
pub(crate) fn finish(world: &mut World, player: PlayerId) {
    if !enabled() {
        return;
    }
    let Some(diag) = world.remove_resource::<GunTurnDiag>() else {
        return;
    };
    if diag.player != player {
        return;
    }
    for gun in &diag.guns {
        let end_position = world.get::<GridPosition>(gun.entity).copied();
        let carried = world.get::<Transporting>(gun.entity).is_some();
        let alive = world
            .get::<Health>(gun.entity)
            .is_some_and(|health| health.current > 0);
        let in_range = gun
            .in_range
            .iter()
            .map(|(enemy, kind, hp, at, damage)| {
                // 手番の終わりにも同じ位置で生きているか
                let hp_end = world
                    .get::<Health>(*enemy)
                    .filter(|_| world.get::<GridPosition>(*enemy) == Some(at))
                    .map_or(0, |health| health.current);
                json!({"enemy": enemy.id_bits(), "type": kind, "hp": hp, "hp_end": hp_end,
                       "at": [at.x, at.y], "base_damage": damage})
            })
            .collect::<Vec<_>>();
        eprintln!(
            "GUN-TURN {}",
            json!({
                "turn": diag.turn,
                "player": diag.player.0,
                "gun": gun.entity.id_bits(),
                "at": [gun.position.x, gun.position.y],
                "ammo": gun.ammo,
                "moved_at_start": gun.moved,
                "in_range": in_range,
                "commands": diag.commands.get(&gun.entity).cloned().unwrap_or_default(),
                "end_at": end_position.map(|p| [p.x, p.y]),
                "end_carried": carried,
                "end_alive": alive,
            })
        );
    }
}
