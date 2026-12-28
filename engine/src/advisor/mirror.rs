//! 控えの盤面。対局と同じ初期化で作り、対局と同じ命令を受け取る 2 つ目の World。
//! V4 の計画はここに持たせるので、対局側の盤面と AI の状態には触れない。

use crate::components::EntityId;
use bevy_ecs::prelude::*;

use crate::ai::ai_version::{AiVersion, PlayerAiSettings};
use crate::components::*;
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{GameRng, GridTopology, MatchState, Players, UnitType};
use crate::serialize::SaveError;
use crate::session::command::{GameCommand, send_commands};
use crate::session::run_pending;
use crate::setup::SetupError;

/// 控えの盤面とそのスケジュール。
pub(super) struct Mirror {
    world: World,
    schedule: Schedule,
}

impl Mirror {
    /// 対局と同じマップから作り、乱数の種を対局側から写す。
    pub(super) fn for_new_game(
        real: &World,
        master: &MasterDataRegistry,
        map_name: &str,
        topology: GridTopology,
    ) -> Result<Self, SetupError> {
        let (mut world, schedule) = crate::setup::initialize_world_from_master_data_with_topology(
            master, map_name, topology,
        )?;
        if let Some(rng) = real.get_resource::<GameRng>() {
            world.insert_resource(GameRng::new(rng.seed));
        }
        Ok(Self::with_advisor_ai(world, schedule))
    }

    /// 対局と同じセーブデータから作る。
    pub(super) fn from_save(save: &str, master: &MasterDataRegistry) -> Result<Self, SaveError> {
        let (world, schedule) = crate::serialize::import_save_data(save, master)?;
        Ok(Self::with_advisor_ai(world, schedule))
    }

    /// 助言は対局の設定に関係なく V4 が行うので、全プレイヤーの AI を V4 にする。
    fn with_advisor_ai(mut world: World, schedule: Schedule) -> Self {
        let mut settings = PlayerAiSettings::default();
        for player in &world.resource::<Players>().0 {
            settings.set_version(player.id, AiVersion::V4);
        }
        world.insert_resource(settings);
        Self { world, schedule }
    }

    /// 控えの盤面。助言の計画と見積もりに使う。
    pub(super) fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// 対局側で実行した命令を、同じ手順で実行する。
    pub(super) fn apply(&mut self, commands: &[GameCommand]) {
        send_commands(&mut self.world, commands);
        run_pending(&mut self.world, &mut self.schedule);
    }

    /// 対局の盤面と一致するか。
    pub(super) fn matches(&self, real: &World) -> bool {
        BoardSnapshot::read(&self.world) == BoardSnapshot::read(real)
    }
}

/// 一致を確かめる対象。AI の Resource は含めない。
#[derive(PartialEq, Eq)]
struct BoardSnapshot {
    units: Vec<UnitRow>,
    properties: Vec<PropertyRow>,
    funds: Vec<(PlayerId, u32)>,
    rng_seed: Option<u64>,
    match_state: Option<MatchState>,
}

/// 部隊 1 つ分の状態。
#[derive(PartialEq, Eq)]
struct UnitRow {
    entity: Entity,
    owner: PlayerId,
    unit_type: UnitType,
    position: Option<GridPosition>,
    hp: Option<Health>,
    fuel: Option<Fuel>,
    ammo: Option<Ammo>,
    has_moved: Option<HasMoved>,
    action_completed: Option<ActionCompleted>,
    transporting: Option<Transporting>,
    loaded: Vec<Entity>,
}

/// 拠点 1 つ分の状態（所有者と占領値を含む）。
#[derive(PartialEq, Eq)]
struct PropertyRow {
    position: (usize, usize),
    property: Property,
}

impl BoardSnapshot {
    fn read(world: &World) -> Self {
        let mut units = Vec::new();
        let mut properties = Vec::new();
        for entity in world.iter_entities() {
            if let (Some(faction), Some(stats)) =
                (entity.get::<Faction>(), entity.get::<UnitStats>())
            {
                units.push(UnitRow {
                    entity: entity.id(),
                    owner: faction.0,
                    unit_type: stats.unit_type,
                    position: entity.get().copied(),
                    hp: entity.get().copied(),
                    fuel: entity.get().copied(),
                    ammo: entity.get().copied(),
                    has_moved: entity.get().copied(),
                    action_completed: entity.get().copied(),
                    transporting: entity.get().copied(),
                    loaded: entity
                        .get::<CargoCapacity>()
                        .map(|cargo| cargo.loaded.clone())
                        .unwrap_or_default(),
                });
            }
            if let (Some(position), Some(property)) =
                (entity.get::<GridPosition>(), entity.get::<Property>())
            {
                properties.push(PropertyRow {
                    position: (position.x, position.y),
                    property: *property,
                });
            }
        }
        // 反復順は World ごとに違ってよいので、並べてから比べる
        units.sort_unstable_by_key(|unit| unit.entity.id_bits());
        properties.sort_unstable_by_key(|row| row.position);

        Self {
            units,
            properties,
            funds: world
                .get_resource::<Players>()
                .map(|players| players.0.iter().map(|p| (p.id, p.funds)).collect())
                .unwrap_or_default(),
            rng_seed: world.get_resource::<GameRng>().map(|rng| rng.seed),
            match_state: world.get_resource::<MatchState>().cloned(),
        }
    }
}
