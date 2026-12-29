//! 対局セッション。盤面とスケジュールを持ち、命令の実行と AI の 1 手を進める。
//! 実行した命令は助言（`advisor`）の控えの盤面にも伝える。

pub mod command;

use bevy_ecs::prelude::*;

use crate::advisor::{Advisor, AdvisorError, BoardVersion, MoveInput};
use crate::components::PlayerId;
use crate::events::{UnitDestroyedEvent, UnitMergedEvent};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{GameRng, GridTopology, MatchState, Players};
use crate::serialize::SaveError;
use crate::setup::SetupError;
use command::{GameCommand, pending_commands, send_commands};

/// 命令を実行した結果。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct StepOutcome {
    /// この実行で撃破された部隊（合流で消えた部隊は含めない）
    pub destroyed: Vec<Entity>,
}

/// AI を 1 手進めた結果。
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AiStep {
    /// AI が行動したか。false なら手番の軍にすることがない
    pub acted: bool,
    pub outcome: StepOutcome,
}

/// 1 局分の盤面とスケジュール。
pub struct GameSession {
    world: World,
    schedule: Schedule,
    advisor: Advisor,
}

impl GameSession {
    /// マップから対局を始める。`seed` が None なら乱数の種は実行のたびに変わる。
    pub fn new(
        master: &MasterDataRegistry,
        map_name: &str,
        topology: GridTopology,
        seed: Option<u64>,
    ) -> Result<Self, SetupError> {
        let (mut world, schedule) = crate::setup::initialize_world_from_master_data_with_topology(
            master, map_name, topology,
        )?;
        if let Some(seed) = seed {
            world.insert_resource(GameRng::new(seed));
        }
        let advisor = Advisor::for_new_game(&world, master, map_name, topology)?;
        Ok(Self {
            world,
            schedule,
            advisor,
        })
    }

    /// セーブデータから対局を復元する。
    pub fn from_save(save: &str, master: &MasterDataRegistry) -> Result<Self, SaveError> {
        let (world, schedule) = crate::serialize::import_save_data(save, master)?;
        let advisor = Advisor::from_save(save, master)?;
        Ok(Self {
            world,
            schedule,
            advisor,
        })
    }

    pub fn world(&self) -> &World {
        &self.world
    }

    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// 対局の盤面（読み取りのみ）と助言を同時に借りる。
    pub fn advisor_mut(&mut self) -> (&World, &mut Advisor) {
        (&self.world, &mut self.advisor)
    }

    /// 命令を送って実行する。
    pub fn submit(&mut self, commands: &[GameCommand]) -> StepOutcome {
        send_commands(&mut self.world, commands);
        let outcome = run_pending(&mut self.world, &mut self.schedule);
        self.advisor.observe(commands);
        outcome
    }

    /// 助言で受け取った手か、プレイヤーが考えた手を実行する。
    /// 版が古いか、合法でなければ、何も動かさずに断る。
    pub fn execute_move(
        &mut self,
        mv: &MoveInput,
        version: BoardVersion,
    ) -> Result<StepOutcome, AdvisorError> {
        let commands = self.advisor.commands_for(&self.world, mv, version)?;
        Ok(self.submit(&commands))
    }

    /// 手番の軍の AI を 1 手進める。
    pub fn step_ai(&mut self) -> AiStep {
        let Some(player) = active_player(&self.world) else {
            return AiStep::default();
        };
        let acted = crate::ai::execute_ai_turn(&mut self.world, player).is_some();
        // 実行すると消えるので、AI が出した命令は実行の前に控える
        let commands = pending_commands(&self.world);
        let outcome = run_pending(&mut self.world, &mut self.schedule);
        self.advisor.observe(&commands);
        AiStep { acted, outcome }
    }
}

/// 送られた命令を実行し、結果を読んでからイベントを回転させる。
/// 対局と控えの盤面は、どちらもこの手順で実行する。助言へは、呼び出し側が `observe` で伝える。
pub fn run_pending(world: &mut World, schedule: &mut Schedule) -> StepOutcome {
    schedule.run(world);
    let outcome = StepOutcome {
        destroyed: destroyed_units(world),
    };
    crate::setup::update_all_events(world);
    outcome
}

/// 手番の軍。`MatchState` の添字ではなく `Players` にある実際の ID を返す。
pub fn active_player(world: &World) -> Option<PlayerId> {
    let index = world.get_resource::<MatchState>()?.active_player_index.0;
    world.get_resource::<Players>()?.0.get(index).map(|p| p.id)
}

/// 撃破イベントのうち、合流で消えた部隊を除いたもの。
fn destroyed_units(world: &World) -> Vec<Entity> {
    let merged: Vec<Entity> = world
        .get_resource::<Messages<UnitMergedEvent>>()
        .map(|events| {
            events
                .get_cursor()
                .read(events)
                .map(|e| e.source_entity)
                .collect()
        })
        .unwrap_or_default();
    world
        .get_resource::<Messages<UnitDestroyedEvent>>()
        .map(|events| {
            events
                .get_cursor()
                .read(events)
                .map(|e| e.entity)
                .filter(|entity| !merged.contains(entity))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_removed_by_merging_are_not_reported_as_destroyed() {
        let (mut world, _) = crate::setup::create_world();
        let merged = world.spawn_empty().id();
        let target = world.spawn_empty().id();
        let destroyed = world.spawn_empty().id();
        world.write_message(UnitMergedEvent {
            source_entity: merged,
            target_entity: target,
            refunded_funds: 0,
        });
        world.write_message(UnitDestroyedEvent { entity: merged });
        world.write_message(UnitDestroyedEvent { entity: destroyed });

        assert_eq!(destroyed_units(&world), vec![destroyed]);
    }
}
