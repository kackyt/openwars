//! 助言のテストで使う対局の組み立て。

use bevy_ecs::prelude::*;
use engine::advisor::moves::{ProposedMove, UnitKey, validate};
use engine::ai::ai_version::{AiVersion, PlayerAiSettings};
use engine::components::{
    ActionCompleted, Ammo, CargoCapacity, Faction, Fuel, GridPosition, HasMoved, Health, PlayerId,
    Transporting, UnitId, UnitStats,
};
use engine::resources::master_data::{MasterDataRegistry, UnitName};
use engine::resources::{GridTopology, Map, MatchState, Terrain, UnitType};
use engine::serialize::export_save_data;
use engine::session::GameSession;
use engine::session::command::{GameCommand, discard_pending_commands, pending_commands};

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
    let (mut world, schedule) = engine::setup::initialize_world_from_master_data(&master, "map_1")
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

/// 手番の軍。
#[allow(dead_code)]
pub fn active(session: &GameSession) -> PlayerId {
    engine::session::active_player(session.world()).expect("手番の軍がない")
}

/// 手番の軍の AI を 1 手進め、対局側が受け付けた命令を返す（受け付けない命令は空にする）。
#[allow(dead_code)]
pub fn step_ai_recorded(session: &mut GameSession) -> Vec<GameCommand> {
    let player = active(session);
    engine::ai::execute_ai_turn(session.world_mut(), player);
    let commands = pending_commands(session.world());
    // 実行は submit に任せる
    discard_pending_commands(session.world_mut());
    let accepted = ProposedMove::from_commands(&commands)
        .is_some_and(|mv| validate(session.world_mut(), &mv).is_ok());
    session.submit(&commands);
    if accepted { commands } else { Vec::new() }
}

/// 提案を実行し、その命令を返す。
#[allow(dead_code)]
pub fn follow_proposal(session: &mut GameSession) -> Vec<GameCommand> {
    let player = active(session);
    let (real, advisor) = session.advisor_mut();
    let commands = advisor
        .propose(real)
        .expect("提案がない")
        .mv
        .to_commands(player);
    session.submit(&commands);
    commands
}

/// 両軍が実行した命令（空の手は除く）。
#[derive(Default)]
#[allow(dead_code)]
pub struct Played {
    pub p1: Vec<Vec<GameCommand>>,
    pub p2: Vec<Vec<GameCommand>>,
}

/// 指定ターンの終わりか決着まで打つ。P1 の手は `p1` で決め、P2 は対局設定の AI が打つ。
#[allow(dead_code)]
pub fn play(
    session: &mut GameSession,
    turns: u32,
    mut p1: impl FnMut(&mut GameSession) -> Vec<GameCommand>,
) -> Played {
    let mut played = Played::default();
    for _ in 0..20_000 {
        let state = session.world().resource::<MatchState>();
        if state.current_turn_number.0 > turns || state.game_over.is_some() {
            return played;
        }
        let first = active(session) == PlayerId(1);
        let commands = if first {
            p1(session)
        } else {
            step_ai_recorded(session)
        };
        if !commands.is_empty() {
            let side = if first {
                &mut played.p1
            } else {
                &mut played.p2
            };
            side.push(commands);
        }
    }
    panic!("手数の上限を超過");
}

/// 行動済みの部隊と搭載中の部隊の両方が盤上にあるか。
#[allow(dead_code)]
pub fn has_acted_and_loaded_units(game: &GameSession) -> bool {
    let mut units = game.world().iter_entities();
    let acted = units.any(|e| e.get::<ActionCompleted>().is_some_and(|done| done.0));
    let loaded = game
        .world()
        .iter_entities()
        .any(|e| e.contains::<Transporting>());
    acted && loaded
}

const LOADED_MID_TURN_MAX_TURN: u32 = 4;

/// map_3 を 4 ターン目以内の途中（行動済みの部隊と搭載中の部隊がある所）で書き出し、読み込んだ対局。
#[allow(dead_code)]
pub fn loaded_mid_turn() -> GameSession {
    let turn = |game: &GameSession| game.world().resource::<MatchState>().current_turn_number.0;
    let mut game = session("map_3", 1, AiVersion::V4, AiVersion::V1);
    let mut steps = 0;
    while !has_acted_and_loaded_units(&game) {
        assert!(steps < 3000, "目的の盤面にならなかった");
        game.step_ai();
        steps += 1;
    }
    assert!(turn(&game) <= LOADED_MID_TURN_MAX_TURN);
    let master = MasterDataRegistry::load().expect("マスターデータの読み込みに失敗");
    let save = export_save_data(game.world_mut(), "map_3").expect("書き出しに失敗");
    GameSession::from_save(&save, &master).expect("読み込みに失敗")
}

/// 組み立てた盤面から対局を始める。部隊の番号は変わるので、`unit_at` で引き直す。
#[allow(dead_code)]
pub fn session_of(world: &mut World) -> GameSession {
    let master = MasterDataRegistry::load().expect("マスターデータの読み込みに失敗");
    let save = export_save_data(world, "map_1").expect("書き出しに失敗");
    GameSession::from_save(&save, &master).expect("読み込みに失敗")
}

/// マスにいる部隊。
#[allow(dead_code)]
pub fn unit_at(game: &GameSession, (x, y): (usize, usize)) -> UnitKey {
    game.world()
        .iter_entities()
        .find(|e| e.contains::<UnitStats>() && e.get() == Some(&GridPosition { x, y }))
        .map(|e| UnitKey(e.id()))
        .expect("部隊がいない")
}
