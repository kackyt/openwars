use crate::components::{
    ActionCompleted, Ammo, CargoCapacity, Faction, Fuel, GridPosition, HasMoved, Health, PlayerId,
    Property, Transporting, UnitId, UnitStats,
};
use crate::events::*;
use crate::resources::board_entities::{BoardEntities, spawn_on_board};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::*;
use crate::systems::*;
use bevy_ecs::prelude::*;

/// エンジンの World と Schedule を初期化し、必要なリソースやイベントを登録します。
pub fn create_world() -> (World, Schedule) {
    let mut world = World::new();
    let mut schedule = Schedule::default();
    // 部隊と拠点の番号は、ほかの Entity や Resource より先に確保する
    BoardEntities::reserve(&mut world);
    register_board_archetypes(&mut world);

    // Register resources
    world.init_resource::<crate::ai::runtime::state::AiActionCooldown>();
    world.init_resource::<crate::ai::runtime::production_queue::AiProductionCooldown>();
    world.init_resource::<crate::ai::PlayerAiSettings>();
    world.init_resource::<crate::ai::v4::deployment::V4DeploymentRegistry>();
    world.init_resource::<crate::ai::v4::logistics_plan::V4LogisticsPlanRegistry>();
    world.init_resource::<crate::ai::v4::plan_contract::PlanContractRegistry>();
    world.init_resource::<crate::ai::v4::plan_revision::V4RollingPlanRegistry>();
    world.init_resource::<crate::ai::v4::victory_roadmap::VictoryRoadmapRegistry>();
    world.init_resource::<CombatLedger>();

    // Register events
    world.init_resource::<Messages<ProduceUnitCommand>>();
    world.init_resource::<ProductionDiagnostic>();
    world.init_resource::<crate::resources::LandingLog>();
    world.init_resource::<Messages<MoveUnitCommand>>();
    world.init_resource::<Messages<AttackUnitCommand>>();
    world.init_resource::<Messages<CapturePropertyCommand>>();
    world.init_resource::<Messages<MergeUnitCommand>>();
    world.init_resource::<Messages<SupplyUnitCommand>>();
    world.init_resource::<Messages<LoadUnitCommand>>();
    world.init_resource::<Messages<UnloadUnitCommand>>();
    world.init_resource::<Messages<WaitUnitCommand>>();
    world.init_resource::<Messages<NextPhaseCommand>>();
    world.init_resource::<Messages<UndoMoveCommand>>();

    world.init_resource::<Messages<UnitMovedEvent>>();
    world.init_resource::<Messages<UnitAttackedEvent>>();
    world.init_resource::<Messages<UnitDestroyedEvent>>();
    world.init_resource::<Messages<UnitMergedEvent>>();
    world.init_resource::<Messages<PropertyCapturedEvent>>();
    world.init_resource::<Messages<PropertyCaptureProgressedEvent>>();
    world.init_resource::<Messages<GamePhaseChangedEvent>>();
    world.init_resource::<Messages<GameOverEvent>>();
    world.init_resource::<Messages<UnitProducedEvent>>();
    world.init_resource::<Messages<UnitSuppliedEvent>>();
    world.init_resource::<Messages<UnitLoadedEvent>>();
    world.init_resource::<Messages<UnitUnloadedEvent>>();
    world.init_resource::<Messages<UnitWaitedEvent>>();
    world.init_resource::<Messages<AiActionEvaluatedEvent>>();

    // Add main game systems
    add_main_game_systems(&mut schedule);

    // Add event update system to be run at the end of each frame
    schedule.add_systems(update_all_events.after(crate::systems::GameSystemSet));
    // ON/OFFで登録される診断Resourceを変えず、ゲームの判断には参照させない。
    world.init_resource::<crate::ai::wait_probe::WaitProbe>();

    (world, schedule)
}

/// 部隊と拠点が取りうる部品の組（archetype）を、すべて先に作る。
///
/// クエリが部隊を調べる順番は archetype の番号で決まり、V4 の生産にはその順番で結果が変わる所が
/// ある。`bevy_ecs` は Resource にも archetype の番号を使うので、盤面に部隊が出てから作ると、
/// Resource を入れた時期によって順番が変わる。最初に作っておけば、セーブから復元した盤面でも、
/// 助言が写した盤面でも、同じ順番になる。
fn register_board_archetypes(world: &mut World) {
    let at = GridPosition { x: 0, y: 0 };
    let mut blank = world.spawn((at, Property::new(Terrain::Plains, None, 0)));
    // 必須の部品に、付かないことがある 4 種類の部品を組み合わせた 16 通り
    for parts in 0..16_u8 {
        blank.clear();
        blank.insert((
            UnitId(uuid::Uuid::nil()),
            Faction(PlayerId(0)),
            at,
            Health { current: 0, max: 0 },
            UnitStats::default(),
            HasMoved(false),
            ActionCompleted(false),
        ));
        if parts & 1 != 0 {
            blank.insert(Fuel { current: 0, max: 0 });
        }
        if parts & 2 != 0 {
            blank.insert(Ammo {
                ammo1: 0,
                max_ammo1: 0,
                ammo2: 0,
                max_ammo2: 0,
            });
        }
        if parts & 4 != 0 {
            blank.insert(CargoCapacity {
                max: 0,
                loaded: Vec::new(),
            });
        }
        if parts & 8 != 0 {
            blank.insert(Transporting(Entity::PLACEHOLDER));
        }
    }
    blank.despawn();
}

/// 全イベントバッファをフレーム末尾で回転させるシステム。
/// 手動で Schedule を実行する場合、各ターンの末尾でこれを呼び出す必要があります。
pub fn update_all_events(world: &mut World) {
    world
        .resource_mut::<Messages<ProduceUnitCommand>>()
        .update();
    world.resource_mut::<Messages<MoveUnitCommand>>().update();
    world.resource_mut::<Messages<AttackUnitCommand>>().update();
    world
        .resource_mut::<Messages<CapturePropertyCommand>>()
        .update();
    world.resource_mut::<Messages<MergeUnitCommand>>().update();
    world.resource_mut::<Messages<SupplyUnitCommand>>().update();
    world.resource_mut::<Messages<LoadUnitCommand>>().update();
    world.resource_mut::<Messages<UnloadUnitCommand>>().update();
    world.resource_mut::<Messages<WaitUnitCommand>>().update();
    world.resource_mut::<Messages<NextPhaseCommand>>().update();
    world.resource_mut::<Messages<UndoMoveCommand>>().update();

    world.resource_mut::<Messages<UnitMovedEvent>>().update();
    world.resource_mut::<Messages<UnitAttackedEvent>>().update();
    world
        .resource_mut::<Messages<UnitDestroyedEvent>>()
        .update();
    world.resource_mut::<Messages<UnitMergedEvent>>().update();
    world
        .resource_mut::<Messages<PropertyCapturedEvent>>()
        .update();
    world
        .resource_mut::<Messages<PropertyCaptureProgressedEvent>>()
        .update();
    world
        .resource_mut::<Messages<GamePhaseChangedEvent>>()
        .update();
    world.resource_mut::<Messages<GameOverEvent>>().update();
    world.resource_mut::<Messages<UnitProducedEvent>>().update();
    world.resource_mut::<Messages<UnitSuppliedEvent>>().update();
    world.resource_mut::<Messages<UnitLoadedEvent>>().update();
    world.resource_mut::<Messages<UnitUnloadedEvent>>().update();
    world.resource_mut::<Messages<UnitWaitedEvent>>().update();
    world
        .resource_mut::<Messages<AiActionEvaluatedEvent>>()
        .update();
}

/// マスターデータの設定中に発生するエラー。
#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error("Map '{0}' not found")]
    MapNotFound(String),
    #[error("Weapon '{0}' not found")]
    WeaponNotFound(String),
    #[error("Unit type for '{0}' not found")]
    UnitTypeNotFound(String),
    #[error("Master data error: {0}")]
    MasterData(String),
}

/// マスターデータからワールドを完全に初期化します（グリッドはスクエア）。
pub fn initialize_world_from_master_data(
    master_data: &MasterDataRegistry,
    map_name: &str,
) -> Result<(World, Schedule), SetupError> {
    initialize_world_from_master_data_with_topology(master_data, map_name, GridTopology::Square)
}

/// マスターデータからワールドを完全に初期化します。
/// グリッドのトポロジー（スクエア/ヘックス）を指定できます。
pub fn initialize_world_from_master_data_with_topology(
    master_data: &MasterDataRegistry,
    map_name: &str,
    topology: GridTopology,
) -> Result<(World, Schedule), SetupError> {
    let (mut world, schedule) = create_world();

    // 1. DamageChart & UnitRegistry の構築
    let mut damage_chart = DamageChart::new();
    for (unit_name, unit_record) in &master_data.units {
        let att_type = master_data
            .unit_type_for_name(&unit_name.0)
            .map_err(|e| SetupError::UnitTypeNotFound(format!("{:?}", e)))?;

        if let Some(w1_name) = &unit_record.weapon1 {
            let weapon = master_data
                .weapons
                .get(&crate::resources::master_data::UnitName(w1_name.clone()))
                .ok_or_else(|| SetupError::WeaponNotFound(w1_name.clone()))?;
            for (def_name, dmg) in &weapon.damages {
                let def_type = master_data
                    .unit_type_for_name(def_name)
                    .map_err(|e| SetupError::UnitTypeNotFound(format!("{:?}", e)))?;
                damage_chart.insert_damage(att_type, def_type, *dmg);
            }
        }
        if let Some(w2_name) = &unit_record.weapon2 {
            let weapon = master_data
                .weapons
                .get(&crate::resources::master_data::UnitName(w2_name.clone()))
                .ok_or_else(|| SetupError::WeaponNotFound(w2_name.clone()))?;
            for (def_name, dmg) in &weapon.damages {
                let def_type = master_data
                    .unit_type_for_name(def_name)
                    .map_err(|e| SetupError::UnitTypeNotFound(format!("{:?}", e)))?;
                damage_chart.insert_secondary_damage(att_type, def_type, *dmg);
            }
        }
    }
    world.insert_resource(damage_chart);

    let mut unit_registry_map = crate::collections::HashMap::default();
    for name in master_data.units.keys() {
        let stats = master_data
            .create_unit_stats(name)
            .map_err(|e| SetupError::MasterData(format!("{:?}", e)))?;
        unit_registry_map.insert(stats.unit_type, stats);
    }
    world.insert_resource(UnitRegistry(unit_registry_map));
    world.insert_resource(GameRng::default());

    // 2. マップとプレイヤーの構築
    let map_data = master_data
        .get_map(map_name)
        .ok_or_else(|| SetupError::MapNotFound(map_name.to_string()))?;

    let mut ecs_map = Map::new(map_data.width, map_data.height, Terrain::Plains, topology);
    let mut players_set = crate::collections::HashSet::default();

    for y in 0..map_data.height {
        for x in 0..map_data.width {
            if let Some(cell) = map_data.get_cell(x, y) {
                let terrain = master_data
                    .terrain_from_id(cell.terrain_id)
                    .map_err(|e| SetupError::MasterData(format!("{:?}", e)))?;
                let _ = ecs_map.set_terrain(x, y, terrain);

                if cell.player_id != 0 {
                    players_set.insert(cell.player_id);
                }

                let durability = master_data.landscape_durability(terrain.as_str());
                if durability > 0 {
                    let owner = if cell.player_id == 0 {
                        None
                    } else {
                        Some(PlayerId(cell.player_id))
                    };
                    spawn_on_board(
                        &mut world,
                        (
                            GridPosition { x, y },
                            Property::new(terrain, owner, durability),
                        ),
                    );
                }
            }
        }
    }
    let island_map = crate::ai::islands::IslandMap::analyze(&ecs_map);
    world.insert_resource(ecs_map);
    world.insert_resource(island_map);
    // 陣地線は占領後の所有ではなく、初期生産拠点を端点にする。
    let initial_hold_sites = crate::ai::v4::hold_line::planner::InitialHoldSites::observe(&world);
    world.insert_resource(initial_hold_sites);

    let mut player_list = vec![];
    // P1, P2 は最低限保証
    players_set.insert(1);
    players_set.insert(2);

    for &pid in &players_set {
        let p = Player::new(pid, format!("Player {}", pid));
        player_list.push(p);
    }
    player_list.sort_by_key(|p| p.id.0);

    let player_count = player_list.len();
    world.insert_resource(Players(player_list));
    world.insert_resource(MatchState {
        current_turn_number: TurnNumber(0),
        active_player_index: PlayerIndex(player_count - 1),
        current_phase: Phase::EndTurn,
        game_over: None,
    });
    world.insert_resource(master_data.clone());

    // 最初（Turn 1, P1）のターン開始処理（資金付与・補給など）を直接実行します。
    crate::systems::turn_management::advance_next_phase(&mut world);

    Ok((world, schedule))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_world_initializes_player_ai_settings() {
        let (world, _schedule) = create_world();

        assert!(world.contains_resource::<crate::ai::PlayerAiSettings>());
        assert_eq!(
            crate::ai::resolve_player_ai_version(&world, PlayerId(1)),
            crate::ai::AiVersion::V3
        );
    }
}
