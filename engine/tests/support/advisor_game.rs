//! 助言のテストで使う対局の組み立て。

use engine::ai::ai_version::{AiVersion, PlayerAiSettings};
use bevy_ecs::prelude::*;
use engine::components::{
    ActionCompleted, Ammo, CargoCapacity, Faction, Fuel, GridPosition, HasMoved, Health, PlayerId,
    UnitId, UnitStats,
};
use engine::resources::master_data::{MasterDataRegistry, UnitName};
use engine::resources::{GridTopology, Map, Terrain, UnitType};
use engine::session::GameSession;

/// 両軍の AI の版を指定して、ヘックスの対局を始める。
pub fn session(map: &str, seed: u64, p1: AiVersion, p2: AiVersion) -> GameSession {
    let master = MasterDataRegistry::load().expect("マスターデータの読み込みに失敗");
    let mut session = GameSession::new(&master, map, GridTopology::Hex, Some(seed))
        .expect("セッション初期化に失敗");
    let mut settings = PlayerAiSettings::default();
    settings.set_version(PlayerId(1), p1);
    settings.set_version(PlayerId(2), p2);
    session.world_mut().insert_resource(settings);
    session
}

/// 平地だけの 12x12・スクエアの盤面（部隊なし、手番は P1）。
#[allow(dead_code)]
pub fn flat_board() -> (World, Schedule) {
    let master = MasterDataRegistry::load().expect("マスターデータの読み込みに失敗");
    let (mut world, schedule) =
        engine::setup::initialize_world_from_master_data(&master, "map_1")
            .expect("盤面の初期化に失敗");
    let entities: Vec<Entity> = world.query::<Entity>().iter(&world).collect();
    for entity in entities {
        world.despawn(entity);
    }
    world.insert_resource(Map {
        width: 12,
        height: 12,
        tiles: vec![Terrain::Plains; 144],
        topology: GridTopology::Square,
    });
    (world, schedule)
}

/// 満タン・未行動の部隊を置く。
#[allow(dead_code)]
pub fn unit_of(world: &mut World, player: u32, (x, y): (usize, usize), kind: UnitType) -> Entity {
    let stats = world
        .resource::<MasterDataRegistry>()
        .create_unit_stats(&UnitName(kind.as_str().to_owned()))
        .expect("兵種の能力値がない");
    let id = UnitId(uuid::Uuid::from_u128(world.entities().len() as u128 + 1000));
    let mut unit = world.spawn((
        id,
        Faction(PlayerId(player)),
        GridPosition { x, y },
        Fuel {
            current: stats.max_fuel,
            max: stats.max_fuel,
        },
        Ammo {
            ammo1: stats.max_ammo1,
            max_ammo1: stats.max_ammo1,
            ammo2: stats.max_ammo2,
            max_ammo2: stats.max_ammo2,
        },
        Health {
            current: 100,
            max: 100,
        },
        HasMoved(false),
        ActionCompleted(false),
    ));
    if stats.max_cargo > 0 {
        unit.insert(CargoCapacity {
            max: stats.max_cargo,
            loaded: vec![],
        });
    }
    unit.insert(stats).id()
}
