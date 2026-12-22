//! #121: 帰投できなくなる待機だけを、その手番の着陸へ差し替える。
//!
//! 差し替えるのは次をすべて満たすときだけ。それ以外の命令は変えない。
//! - V4の未行動の航空機への `Wait`（移動を伴うものを含む）
//! - 今なら帰投でき、その `Wait` を実行すると帰投できなくなる
//! - 今の手番のうちに、空いている自軍空港へ着陸できる
//!
//! 攻撃・降車は敵の損害や輸送と機体の損失を比べる必要があり、2手番以上かかる帰投は
//! 途中で塞がれて間に合わない例が多いため、どちらも対象にしない。
//! 占有は命令ごとに観測し直すので、同じ空港へ2機を向かわせることはない。
use super::assessment::assess;
use super::*;
use crate::ai::{AiVersion, command::AiCommand, resolve_player_ai_version};
use crate::components::{Faction, GridPosition, UnitStats};
use bevy_ecs::world::World;
use std::sync::OnceLock;

/// 有効か（既定は有効）。比較用に `OPENWARS_AIR_WAIT_RETURN=0` で無効にできる。
fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("OPENWARS_AIR_WAIT_RETURN").as_deref() != Ok("0"))
}

/// 発行直前の命令を受け取り、必要なら着陸の `Wait` に替えて返す。
pub(crate) fn land_instead_of_waiting(
    world: &mut World,
    entity: Entity,
    command: AiCommand,
) -> AiCommand {
    if enabled()
        && let Some(target_pos) = landing_for_wait(world, entity, &command)
    {
        return AiCommand::Wait { target_pos };
    }
    command
}

/// 差し替え先の空港。差し替えないなら `None`。
pub(super) fn landing_for_wait(
    world: &mut World,
    entity: Entity,
    command: &AiCommand,
) -> Option<GridPosition> {
    // 盤面の観測は重いので、対象外の命令を先に除く。
    if !matches!(command, AiCommand::Wait { .. })
        || world.get::<UnitStats>(entity)?.movement_type != MovementType::Air
    {
        return None;
    }
    let player = world.get::<Faction>(entity)?.0;
    if resolve_player_ai_version(world, player) != AiVersion::V4 {
        return None;
    }
    let board = PlayerBoard::observe(world, player);
    let plan = assess(world, &board, entity, command)?;
    // 味方の占有だけが理由（Occupied）なら、退去で解決し得るので帰投不能とは扱わない。
    let loses_return = matches!(
        plan.next,
        Err(Failure::NoRouteWithinFuel | Failure::CrashAtUpdate)
    );
    let landing = plan.now.as_ref().ok()?;
    if plan.before.spent || !loses_return || landing.turns != 1 || landing.carrier.is_some() {
        return None;
    }
    let target = GridPosition {
        x: landing.pos.0,
        y: landing.pos.1,
    };
    if shadow::enabled() {
        let mut row = shadow::row(&plan);
        row["kind"] = "ReplacedWait".into();
        shadow::write(world, player, row);
    }
    Some(target)
}
