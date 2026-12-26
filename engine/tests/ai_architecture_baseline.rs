use bevy_ecs::prelude::*;
use engine::ai::ai_version::*;
use engine::ai::execute_ai_turn;
use engine::ai::strategy_profile::{V4StrategyProfile, profile_for};
use engine::components::*;
use engine::resources::master_data::*;
use engine::resources::*;

const INFANTRY_START_POS: GridPosition = GridPosition { x: 4, y: 5 };
const TARGET_CITY_POS: GridPosition = GridPosition { x: 6, y: 5 };

// 共通のテストセットアップ
fn setup_test_world(map_name: &str) -> (World, Schedule, Entity) {
    let master_data = MasterDataRegistry::load().expect("Failed to load master data");

    // 既存のセットアップ関数でワールド全体を初期化
    let (mut world, schedule) =
        engine::setup::initialize_world_from_master_data(&master_data, map_name)
            .expect("Failed to initialize world");

    // 既存のユニットとプロパティをすべて削除して、クリーンな環境にする
    let entities: Vec<Entity> = world.query::<Entity>().iter(&world).collect();
    for e in entities {
        if world.get::<GridPosition>(e).is_some() || world.get::<Property>(e).is_some() {
            world.despawn(e);
        }
    }

    // 共通のテストシナリオを配置
    let p1 = PlayerId(1);
    world.spawn((
        GridPosition { x: 5, y: 5 },
        Property::new(Terrain::Capital, Some(p1), 100),
    ));
    world.spawn((
        TARGET_CITY_POS,
        Property::new(Terrain::City, None, 100), // 占領可能物件
    ));
    let infantry = world
        .spawn((
            Faction(p1),
            HasMoved(false),
            ActionCompleted(false),
            UnitStats {
                unit_type: UnitType::Infantry,
                cost: 1000,
                max_movement: 3,
                movement_type: MovementType::Infantry,
                max_fuel: 99,
                max_ammo1: 10,
                ammo1_cost: 0,
                max_ammo2: 0,
                ammo2_cost: 0,
                min_range: 1,
                max_range: 1,
                daily_fuel_consumption: 0,
                can_capture: true,
                can_supply: false,
                max_cargo: 0,
                loadable_unit_types: vec![],
            },
            INFANTRY_START_POS,
            Health {
                current: 100,
                max: 100,
            },
            Fuel {
                current: 99,
                max: 99,
            },
            Ammo {
                ammo1: 10,
                ammo2: 0,
                max_ammo1: 10,
                max_ammo2: 0,
            },
        ))
        .id();

    (world, schedule, infantry)
}

#[test]
fn test_standard_v4_ai_behavior() {
    let p1 = PlayerId(1);
    let (mut world, mut schedule, infantry) = setup_test_world("map_6");

    // AIバージョンをV4に設定
    let mut ai_settings = PlayerAiSettings::default();
    ai_settings.set_version(p1, AiVersion::V4);
    world.insert_resource(ai_settings);
    assert_eq!(profile_for(&mut world, p1), V4StrategyProfile::Standard);

    // 最初のAIステップを実行して盤面へ反映する。
    assert!(execute_ai_turn(&mut world, p1).is_some());
    schedule.run(&mut world);

    // 文字列一致ではなく、歩兵が中立都市へ移動して占領を完了（または耐久度を減少）したことで検証する。
    assert_eq!(
        world.get::<ActionCompleted>(infantry),
        Some(&ActionCompleted(true))
    );
    assert_eq!(world.get::<GridPosition>(infantry), Some(&TARGET_CITY_POS));
    let city = world
        .query::<(&GridPosition, &Property)>()
        .iter(&world)
        .find_map(|(pos, prop)| (*pos == TARGET_CITY_POS).then_some(prop))
        .expect("目標都市が存在すること");
    assert_eq!(
        city.owner_id,
        Some(p1),
        "耐久度100の都市がP1に占領されること"
    );
}

#[test]
fn test_small_map_v4_ai_behavior() {
    let p1 = PlayerId(1);
    let (mut world, mut schedule, infantry) = setup_test_world("map_1");

    // AIバージョンをV4に設定
    let mut ai_settings = PlayerAiSettings::default();
    ai_settings.set_version(p1, AiVersion::V4);
    world.insert_resource(ai_settings);
    assert_eq!(
        profile_for(&mut world, p1),
        V4StrategyProfile::SmallMapExpansion
    );

    let initial_distance = world.resource::<Map>().distance(
        INFANTRY_START_POS.x,
        INFANTRY_START_POS.y,
        TARGET_CITY_POS.x,
        TARGET_CITY_POS.y,
    );

    // 最初のAIステップを実行して盤面へ反映する。
    assert!(execute_ai_turn(&mut world, p1).is_some());
    schedule.run(&mut world);

    // 特定の待機マス座標ではなく、初期位置から中立都市へ前進したことを検証する。
    assert_eq!(
        world.get::<ActionCompleted>(infantry),
        Some(&ActionCompleted(true))
    );
    let moved_pos = *world
        .get::<GridPosition>(infantry)
        .expect("歩兵の座標が存在すること");
    assert_ne!(
        moved_pos, INFANTRY_START_POS,
        "歩兵が初期位置から移動すること"
    );
    let new_distance = world.resource::<Map>().distance(
        moved_pos.x,
        moved_pos.y,
        TARGET_CITY_POS.x,
        TARGET_CITY_POS.y,
    );
    assert!(
        new_distance < initial_distance,
        "中立都市までの距離が縮まること (初期: {initial_distance}, 移動後: {new_distance}, 位置: {moved_pos:?})"
    );
}

#[test]
fn standard_v4_does_not_fill_idle_factories_with_unplanned_reinforcements() {
    let master_data = MasterDataRegistry::load().expect("マスターデータの読み込みに失敗");
    let (mut world, _) = engine::setup::initialize_world_from_master_data(&master_data, "map_6")
        .expect("ワールド初期化に失敗");
    let player = PlayerId(1);
    let mut settings = PlayerAiSettings::default();
    settings.set_version(player, AiVersion::V4);
    world.insert_resource(settings);
    assert_eq!(profile_for(&mut world, player), V4StrategyProfile::Standard);

    // 標準マップでは空き工場を埋めるだけの動員で、将来の戦闘編成資金を使わない。
    assert!(execute_ai_turn(&mut world, player).is_some());
    let diagnostics = world.resource::<engine::ai::v4::trace::ProductionTraceDiagnostics>();
    let trace = diagnostics
        .by_player
        .get(&player)
        .expect("標準V4の生産計画");
    assert!(!trace.steps.is_empty());
    assert!(trace.steps.iter().all(|step| {
        !matches!(
            step.decision,
            engine::ai::v4::trace::ProductionDecision::ProducedImmediateReinforcement { .. }
        )
    }));
}
