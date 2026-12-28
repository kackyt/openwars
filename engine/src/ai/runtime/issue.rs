//! AIが決定した [`AiCommand`] をゲームエンジンの各種コマンドイベントへ変換して発行する。
use crate::ai::command::AiCommand;
use crate::events::{AttackUnitCommand, CapturePropertyCommand, MoveUnitCommand, WaitUnitCommand};
use bevy_ecs::prelude::*;

pub fn execute_ai_command(world: &mut World, unit_entity: Entity, command: AiCommand) {
    // 評価だけでなく、実際の発行口でWaitの診断を確定する。
    crate::ai::wait_probe::issued(world, unit_entity, &command);
    // 命令発行時点で作戦stepを登録し、結果Eventが届くまで進捗扱いしない。
    // Roadmapへ未所属のV1〜V3 Entityでは何も記録されない。
    crate::ai::v4::victory_roadmap::record_operation_command(world, unit_entity, &command);
    match command {
        AiCommand::Attack {
            target_pos,
            target_entity,
        } => {
            if let Some(mut evs) = world.get_resource_mut::<Messages<MoveUnitCommand>>() {
                evs.write(MoveUnitCommand {
                    unit_entity,
                    target_x: target_pos.x,
                    target_y: target_pos.y,
                });
            }
            if let Some(mut evs) = world.get_resource_mut::<Messages<AttackUnitCommand>>() {
                evs.write(AttackUnitCommand {
                    attacker_entity: unit_entity,
                    defender_entity: target_entity,
                });
            }
        }
        AiCommand::Capture { target_pos } => {
            if let Some(mut evs) = world.get_resource_mut::<Messages<MoveUnitCommand>>() {
                evs.write(MoveUnitCommand {
                    unit_entity,
                    target_x: target_pos.x,
                    target_y: target_pos.y,
                });
            }
            if let Some(mut evs) = world.get_resource_mut::<Messages<CapturePropertyCommand>>() {
                evs.write(CapturePropertyCommand { unit_entity });
            }
        }
        AiCommand::Wait { target_pos } => {
            if let Some(mut evs) = world.get_resource_mut::<Messages<MoveUnitCommand>>() {
                evs.write(MoveUnitCommand {
                    unit_entity,
                    target_x: target_pos.x,
                    target_y: target_pos.y,
                });
            }
            if let Some(mut evs) = world.get_resource_mut::<Messages<WaitUnitCommand>>() {
                evs.write(WaitUnitCommand { unit_entity });
            }
        }
        AiCommand::Merge {
            target_pos,
            target_entity,
        } => {
            if let Some(mut evs) = world.get_resource_mut::<Messages<MoveUnitCommand>>() {
                evs.write(MoveUnitCommand {
                    unit_entity,
                    target_x: target_pos.x,
                    target_y: target_pos.y,
                });
            }
            if let Some(mut evs) =
                world.get_resource_mut::<Messages<crate::events::MergeUnitCommand>>()
            {
                evs.write(crate::events::MergeUnitCommand {
                    source_entity: unit_entity,
                    target_entity,
                });
            }
        }
        AiCommand::Load {
            target_pos,
            transport_entity,
        } => {
            if let Some(mut evs) = world.get_resource_mut::<Messages<MoveUnitCommand>>() {
                evs.write(MoveUnitCommand {
                    unit_entity,
                    target_x: target_pos.x,
                    target_y: target_pos.y,
                });
            }
            if let Some(mut evs) =
                world.get_resource_mut::<Messages<crate::events::LoadUnitCommand>>()
            {
                evs.write(crate::events::LoadUnitCommand {
                    unit_entity,
                    transport_entity,
                });
            }
        }
        AiCommand::Drop {
            transport_target_pos,
            cargo_drop_pos,
            cargo_entity,
        } => {
            if let Some(mut evs) = world.get_resource_mut::<Messages<MoveUnitCommand>>() {
                evs.write(MoveUnitCommand {
                    unit_entity,
                    target_x: transport_target_pos.x,
                    target_y: transport_target_pos.y,
                });
            }
            if let Some(mut evs) =
                world.get_resource_mut::<Messages<crate::events::UnloadUnitCommand>>()
            {
                evs.write(crate::events::UnloadUnitCommand {
                    transport_entity: unit_entity,
                    cargo_entity,
                    target_x: cargo_drop_pos.x,
                    target_y: cargo_drop_pos.y,
                });
            }
        }
        AiCommand::Supply {
            target_pos,
            target_entity,
        } => {
            if let Some(mut evs) = world.get_resource_mut::<Messages<MoveUnitCommand>>() {
                evs.write(MoveUnitCommand {
                    unit_entity,
                    target_x: target_pos.x,
                    target_y: target_pos.y,
                });
            }
            if let Some(mut evs) =
                world.get_resource_mut::<Messages<crate::events::SupplyUnitCommand>>()
            {
                evs.write(crate::events::SupplyUnitCommand {
                    supplier_entity: unit_entity,
                    target_entity,
                });
            }
        }
    }
}
