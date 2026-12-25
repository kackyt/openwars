//! 対局への命令を 1 つの列挙型にまとめ、盤面へ送る・読む・捨てる。

use bevy_ecs::prelude::*;

use crate::events::{
    AttackUnitCommand, CapturePropertyCommand, LoadUnitCommand, MergeUnitCommand, MoveUnitCommand,
    NextPhaseCommand, ProduceUnitCommand, SupplyUnitCommand, UndoMoveCommand, UnloadUnitCommand,
    WaitUnitCommand,
};

/// 対局への命令。中身は `events` の同名のイベントをそのまま包む。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameCommand {
    Move(MoveUnitCommand),
    Attack(AttackUnitCommand),
    Capture(CapturePropertyCommand),
    Merge(MergeUnitCommand),
    Produce(ProduceUnitCommand),
    Wait(WaitUnitCommand),
    Supply(SupplyUnitCommand),
    Load(LoadUnitCommand),
    Unload(UnloadUnitCommand),
    NextPhase,
    UndoMove,
}

/// 命令を盤面のイベントキューへ送る。実行はスケジュールを回したとき。
pub fn send_commands(world: &mut World, commands: &[GameCommand]) {
    for command in commands {
        match command {
            GameCommand::Move(c) => world.send_event(c.clone()).is_some(),
            GameCommand::Attack(c) => world.send_event(c.clone()).is_some(),
            GameCommand::Capture(c) => world.send_event(c.clone()).is_some(),
            GameCommand::Merge(c) => world.send_event(c.clone()).is_some(),
            GameCommand::Produce(c) => world.send_event(c.clone()).is_some(),
            GameCommand::Wait(c) => world.send_event(c.clone()).is_some(),
            GameCommand::Supply(c) => world.send_event(c.clone()).is_some(),
            GameCommand::Load(c) => world.send_event(c.clone()).is_some(),
            GameCommand::Unload(c) => world.send_event(c.clone()).is_some(),
            GameCommand::NextPhase => world.send_event(NextPhaseCommand).is_some(),
            GameCommand::UndoMove => world.send_event(UndoMoveCommand).is_some(),
        };
    }
}

/// 送られていて、まだ実行していない命令を返す。並びは命令の種類ごと。
pub fn pending_commands(world: &World) -> Vec<GameCommand> {
    let mut commands = Vec::new();
    collect(world, GameCommand::Move, &mut commands);
    collect(world, GameCommand::Attack, &mut commands);
    collect(world, GameCommand::Capture, &mut commands);
    collect(world, GameCommand::Merge, &mut commands);
    collect(world, GameCommand::Produce, &mut commands);
    collect(world, GameCommand::Wait, &mut commands);
    collect(world, GameCommand::Supply, &mut commands);
    collect(world, GameCommand::Load, &mut commands);
    collect(world, GameCommand::Unload, &mut commands);
    collect(
        world,
        |_: NextPhaseCommand| GameCommand::NextPhase,
        &mut commands,
    );
    collect(
        world,
        |_: UndoMoveCommand| GameCommand::UndoMove,
        &mut commands,
    );
    commands
}

/// まだ実行していない命令を、実行せずに捨てる。
pub fn discard_pending_commands(world: &mut World) {
    clear::<MoveUnitCommand>(world);
    clear::<AttackUnitCommand>(world);
    clear::<CapturePropertyCommand>(world);
    clear::<MergeUnitCommand>(world);
    clear::<ProduceUnitCommand>(world);
    clear::<WaitUnitCommand>(world);
    clear::<SupplyUnitCommand>(world);
    clear::<LoadUnitCommand>(world);
    clear::<UnloadUnitCommand>(world);
    clear::<NextPhaseCommand>(world);
    clear::<UndoMoveCommand>(world);
}

/// 1 種類の命令キューの中身を `GameCommand` にして積む。
fn collect<E: Event + Clone>(
    world: &World,
    wrap: impl Fn(E) -> GameCommand,
    commands: &mut Vec<GameCommand>,
) {
    if let Some(events) = world.get_resource::<Events<E>>() {
        commands.extend(events.iter_current_update_events().cloned().map(wrap));
    }
}

/// 1 種類の命令キューを空にする。
fn clear<E: Event>(world: &mut World) {
    if let Some(mut events) = world.get_resource_mut::<Events<E>>() {
        events.clear();
    }
}
