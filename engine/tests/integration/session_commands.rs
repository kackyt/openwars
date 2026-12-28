//! 命令の型と対局セッション（`engine::session`）の検証。

use engine::components::EntityId;
use std::collections::BTreeSet;

use bevy_ecs::prelude::*;
use engine::ai::ai_version::{AiVersion, PlayerAiSettings};
use engine::ai::execute_ai_turn;
use engine::components::*;
use engine::resources::master_data::MasterDataRegistry;
use engine::resources::*;
use engine::session::GameSession;
use engine::session::command::{GameCommand, discard_pending_commands, pending_commands};
use engine::systems::movement::reachable_tiles_for;

const MAP: &str = "map_1";
const SEED: u64 = 1;
/// AI ステップ数の上限（無限ループ検出用）
const MAX_STEPS: usize = 1200;

/// 盤面の比較に使う部隊の行（ID, 位置, HP, 行動済み）。
type UnitRow = (u64, usize, usize, u32, bool);

/// 拠点の行（x, y, 所有者, 占領値）。
type PropertyRow = (usize, usize, Option<u32>, u32);

fn unit_rows(world: &mut World) -> Vec<UnitRow> {
    let mut rows: Vec<UnitRow> = world
        .query::<(Entity, &GridPosition, &Health, &ActionCompleted)>()
        .iter(world)
        .map(|(e, pos, hp, done)| (e.id_bits(), pos.x, pos.y, hp.current, done.0))
        .collect();
    rows.sort_unstable();
    rows
}

/// 拠点（位置, 所有者, 占領値）と各軍の資金。部隊の行と合わせて盤面の一致を見る。
fn economy_rows(world: &mut World) -> (Vec<PropertyRow>, Vec<u32>) {
    let mut properties: Vec<_> = world
        .query::<(&GridPosition, &Property)>()
        .iter(world)
        .map(|(pos, p)| (pos.x, pos.y, p.owner_id.map(|id| id.0), p.capture_points))
        .collect();
    properties.sort_unstable();
    let funds = world
        .resource::<Players>()
        .0
        .iter()
        .map(|p| p.funds)
        .collect();
    (properties, funds)
}

/// 乱数の種と両軍 V4 の設定を盤面に入れる。
fn configure_v4(world: &mut World) {
    world.insert_resource(GameRng::new(SEED));
    let mut settings = PlayerAiSettings::default();
    settings.set_version(PlayerId(1), AiVersion::V4);
    settings.set_version(PlayerId(2), AiVersion::V4);
    world.insert_resource(settings);
}

fn plain_game(master: &MasterDataRegistry) -> (World, Schedule) {
    let (mut world, schedule) = engine::setup::initialize_world_from_master_data_with_topology(
        master,
        MAP,
        GridTopology::Hex,
    )
    .expect("ワールド初期化に失敗");
    configure_v4(&mut world);
    (world, schedule)
}

fn session_game(master: &MasterDataRegistry) -> GameSession {
    let mut session = GameSession::new(master, MAP, GridTopology::Hex, Some(SEED))
        .expect("セッション初期化に失敗");
    configure_v4(session.world_mut());
    session
}

fn active_player(world: &World) -> PlayerId {
    let index = world.resource::<MatchState>().active_player_index.0;
    world.resource::<Players>().0[index].id
}

#[test]
fn discarding_ai_commands_leaves_the_board_unchanged() {
    let master = MasterDataRegistry::load().unwrap();
    let (mut world, mut schedule) = plain_game(&master);

    // 部隊が盤上にあり、部隊を動かす命令が出る手まで進める（空の盤面の比較にしない）
    let mut found = false;
    for _ in 0..MAX_STEPS {
        let player = active_player(&world);
        execute_ai_turn(&mut world, player);
        let moves_unit = pending_commands(&world)
            .iter()
            .any(|c| matches!(c, GameCommand::Move(_)));
        if moves_unit {
            found = true;
            break;
        }
        schedule.run(&mut world);
    }
    assert!(found, "移動命令が一度も出なかった");

    assert!(!pending_commands(&world).is_empty());
    let units_before = unit_rows(&mut world);
    assert!(!units_before.is_empty());
    discard_pending_commands(&mut world);
    schedule.run(&mut world);
    assert!(pending_commands(&world).is_empty());
    assert_eq!(unit_rows(&mut world), units_before);
}

#[test]
fn session_plays_the_same_game_as_the_plain_loop() {
    let master = MasterDataRegistry::load().unwrap();
    let (mut plain, mut schedule) = plain_game(&master);
    // step_ai で進める側と、素のループの命令を submit で流し込む側
    let mut stepped = session_game(&master);
    let mut replayed = session_game(&master);

    let mut command_count = 0;
    for step in 0.. {
        assert!(step < MAX_STEPS, "ステップ上限を超過");
        {
            let state = plain.resource::<MatchState>();
            if state.current_turn_number.0 > 3 || state.game_over.is_some() {
                break;
            }
        }
        let player = active_player(&plain);
        let acted = execute_ai_turn(&mut plain, player).is_some();
        let commands = pending_commands(&plain);
        schedule.run(&mut plain);
        command_count += commands.len();

        assert_eq!(stepped.step_ai().acted, acted, "step {step}");
        replayed.submit(&commands);

        let units = unit_rows(&mut plain);
        let economy = economy_rows(&mut plain);
        for session in [&mut stepped, &mut replayed] {
            assert_eq!(unit_rows(session.world_mut()), units, "step {step}");
            assert_eq!(economy_rows(session.world_mut()), economy, "step {step}");
            assert!(pending_commands(session.world()).is_empty());
        }
    }
    assert!(command_count > 0);
}

#[test]
fn reachable_tiles_of_a_moved_unit_are_its_own_cell() {
    let master = MasterDataRegistry::load().unwrap();
    let mut session = session_game(&master);
    let world = session.world_mut();

    let stats = world.resource::<UnitRegistry>().0[&UnitType::Infantry].clone();
    let start = GridPosition { x: 3, y: 3 };
    let unit = world
        .spawn((
            start,
            Faction(PlayerId(1)),
            Fuel {
                current: stats.max_fuel,
                max: stats.max_fuel,
            },
            HasMoved(false),
            ActionCompleted(false),
            stats,
        ))
        .id();

    let before = reachable_tiles_for(world, unit);
    assert!(before.len() > 1, "移動前は複数マスに届く");
    let &(x, y) = before
        .iter()
        .find(|&&tile| tile != (start.x, start.y))
        .unwrap();

    session.submit(&[GameCommand::Move(engine::events::MoveUnitCommand {
        unit_entity: unit,
        target_x: x,
        target_y: y,
    })]);

    assert_eq!(
        reachable_tiles_for(session.world_mut(), unit),
        BTreeSet::from([(x, y)])
    );
}
