//! V4 の手を実行せずに提案として取り出すことの検証。

#[path = "support/advisor_game.rs"]
mod advisor_game;

use advisor_game::{active, follow_proposal, loaded_mid_turn, play, session, step_ai_recorded};
use bevy_ecs::prelude::*;
use engine::advisor::moves::{Cell, ProposedMove, UnitKey, validate};
use engine::advisor::{AdvisorError, Proposal};
use engine::ai::ai_version::{AiVersion, PlayerAiSettings};
use engine::components::{
    ActionCompleted, Faction, GridPosition, HasMoved, Health, PlayerId, Property, Transporting,
    UnitStats,
};
use engine::events::MoveUnitCommand;
use engine::resources::{GameRng, MatchState, Players};
use engine::session::GameSession;
use engine::session::command::GameCommand;
use engine::systems::movement::reachable_tiles_for;

const P1: PlayerId = PlayerId(1);
const P2: PlayerId = PlayerId(2);

fn propose(game: &mut GameSession) -> Result<Proposal, AdvisorError> {
    let (real, advisor) = game.advisor_mut();
    advisor.propose(real).cloned()
}

/// `turns` ターン目の P1 の手番の初めまで、対局設定の AI で進める。
fn advance_to(game: &mut GameSession, turns: u32) {
    while game.world().resource::<MatchState>().current_turn_number.0 < turns || active(game) != P1
    {
        game.step_ai();
    }
}

/// 提案が動かしてはいけないものすべて。
fn board(world: &World) -> String {
    let mut rows: Vec<_> = world
        .iter_entities()
        .filter(|e| e.contains::<GridPosition>())
        .map(|e| {
            format!(
                "{:?} {:?} {:?} {:?} {:?} {:?} {:?}",
                e.id(),
                e.get::<GridPosition>(),
                e.get::<Health>(),
                e.get::<Property>(),
                e.get::<HasMoved>(),
                e.get::<ActionCompleted>(),
                e.get::<Transporting>(),
            )
        })
        .collect();
    rows.sort();
    let state = world.resource::<MatchState>();
    format!(
        "{rows:?} {:?} {} {state:?}",
        world.resource::<Players>().0,
        world.resource::<GameRng>().seed
    )
}

/// 提案が今の対局の盤面で合法で、行動済みの部隊を動かさないことを確かめる。
fn assert_playable(game: &mut GameSession, mv: &ProposedMove) {
    assert_eq!(validate(game.world_mut(), mv), Ok(()), "{mv:?}");
    if let Some(unit) = mv.actor() {
        assert!(!game.world().get::<ActionCompleted>(unit).unwrap().0);
    }
}

const SMALL_MAP_PROPOSAL_TURNS: u32 = 4;
const SMALL_MAP_MIN_MOVES: usize = 30;
const ENEMY_INVARIANCE_TURNS: u32 = 3;
const SHARED_MAP_1_TURN: u32 = 3;

/// map_1（P1=V4, P2=V1）の 3 ターン目開始時のセーブデータを 1 度だけ作って共有する。
fn map_1_turn_3() -> GameSession {
    static SAVE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        let mut game = session("map_1", 1, AiVersion::V4, AiVersion::V1);
        advance_to(&mut game, SHARED_MAP_1_TURN);
        engine::serialize::export_save_data(game.world_mut(), "map_1")
            .expect("map_1 の書き出しに失敗")
    });
    let master = engine::resources::master_data::MasterDataRegistry::load()
        .expect("マスターデータの読み込みに失敗");
    GameSession::from_save(&SAVE, &master).expect("map_1 の読み込みに失敗")
}

#[test]
fn asking_repeatedly_changes_nothing_and_gives_the_same_answer() {
    let mut game = map_1_turn_3();
    let before = board(game.world());
    let first = propose(&mut game).unwrap();
    for _ in 0..2 {
        let again = propose(&mut game).unwrap();
        assert_eq!(
            (again.mv, again.reason),
            (first.mv.clone(), first.reason.clone())
        );
    }
    assert_eq!(board(game.world()), before);
    let (real, advisor) = game.advisor_mut();
    assert_eq!(advisor.check_sync(real), Ok(()));
}

/// 同じマスに 2 部隊が重なっているか。
fn has_stacked_units(world: &World) -> bool {
    let mut seen = std::collections::HashSet::new();
    world
        .iter_entities()
        .filter(|e| e.contains::<UnitStats>() && !e.contains::<Transporting>())
        .filter_map(|e| e.get::<GridPosition>().map(|p| (p.x, p.y)))
        .any(|at| !seen.insert(at))
}

/// 提案どおりに打った手順が、V4 に任せた手順と同じになることを確かめる。
fn assert_proposals_equal_v4(map: &str, turns: u32, least_moves: usize) {
    let new = || session(map, 1, AiVersion::V4, AiVersion::V1);
    let (v4, advised) = std::thread::scope(|scope| {
        let v4_handle = scope.spawn(|| play(&mut new(), turns, step_ai_recorded));
        let advised_handle = scope.spawn(|| play(&mut new(), turns, follow_proposal));
        (v4_handle.join().unwrap(), advised_handle.join().unwrap())
    });
    assert!(
        v4.p1.len() >= least_moves,
        "{map}: 比べた手が少ない: {}",
        v4.p1.len()
    );
    assert_eq!(advised.p1, v4.p1);
}

/// V4 は、合流も搭載もしないのに味方のいるマスへ入る手を出さない。
///
/// そのまま占領すると部隊が重なり、待機すると対局側が取り消すので、部隊が動けずに手番を終える。
#[test]
fn v4_never_stops_on_a_friendly_unit() {
    std::thread::scope(|scope| {
        // 修正前に、占領の入れ替え（map_1）と輸送（map_33・map_34）でこの手を出していた対局
        for (map, p2, seed, turns) in [
            ("map_1", AiVersion::V1, 1, 6),
            ("map_33", AiVersion::V200, 2, 6),
            ("map_34", AiVersion::V4, 1, 6),
        ] {
            scope.spawn(move || {
                let mut game = session(map, seed, AiVersion::V4, p2);
                play(&mut game, turns, |game| {
                    // 規則に反する命令なら空になる
                    let commands = step_ai_recorded(game);
                    assert!(!commands.is_empty(), "{map}: 命令が拒否された");
                    assert!(!has_stacked_units(game.world()), "{map}: {commands:?}");
                    commands
                });
            });
        }
    });
}

#[test]
fn accepting_every_proposal_equals_v4_on_a_small_map() {
    assert_proposals_equal_v4("map_1", SMALL_MAP_PROPOSAL_TURNS, SMALL_MAP_MIN_MOVES);
}

#[test]
fn accepting_every_proposal_equals_v4_on_a_standard_map() {
    assert_proposals_equal_v4("map_6", 2, 10);
}

#[test]
fn accepting_every_proposal_equals_v4_on_an_island_map() {
    assert_proposals_equal_v4("map_3", 2, 10);
}

#[test]
fn accepting_every_proposal_equals_v4_on_a_single_bridge_map() {
    assert_proposals_equal_v4("map_5", 3, 10);
}

/// P1 の命令列を固定し、毎手助言を聞く対局と聞かない対局で、敵の手が同じことを確かめる。
fn assert_advice_does_not_change_the_enemy(map: &str, turns: u32, p1_script_ai: AiVersion) {
    let new = || session(map, 1, p1_script_ai, AiVersion::V4);
    let script = play(&mut new(), turns, step_ai_recorded).p1;
    let replay = |ask: bool| {
        let mut moves = script.iter();
        play(&mut new(), turns, |game| {
            if ask {
                let _ = propose(game);
            }
            // 台本は手番終了で終わるので、足りなくなることはない
            let commands = moves.next().expect("台本が足りない").clone();
            game.submit(&commands);
            commands
        })
    };
    let (with_advice, without_advice) = std::thread::scope(|scope| {
        let with_handle = scope.spawn(|| replay(true));
        let without_handle = scope.spawn(|| replay(false));
        (with_handle.join().unwrap(), without_handle.join().unwrap())
    });
    assert!(!with_advice.p2.is_empty());
    assert_eq!(with_advice.p2, without_advice.p2);
}

#[test]
fn asking_for_advice_never_changes_the_enemy() {
    // 台本生成に V1 を使うことで P1 側のコストを省きつつ、敵（P2=V4）の不変性を検証する
    assert_advice_does_not_change_the_enemy("map_1", ENEMY_INVARIANCE_TURNS, AiVersion::V1);
}

/// 計画の書き込みが漏れると食い違いが出る、長い対局。`--release -- --ignored` で実行する。
#[test]
#[ignore = "長い対局なので release で実行する"]
fn long_games_keep_the_enemy_unchanged() {
    std::thread::scope(|scope| {
        for map in ["map_3", "map_6"] {
            scope.spawn(move || assert_advice_does_not_change_the_enemy(map, 16, AiVersion::V4));
        }
    });
}

#[test]
fn proposals_after_manual_moves_are_legal_and_skip_acted_units() {
    let mut game = map_1_turn_3();
    let mut manual = 0;
    for _ in 0..5 {
        let proposal = propose(&mut game).unwrap();
        assert_playable(&mut game, &proposal.mv);
        let Some(mv) = different_wait(&mut game, &proposal.mv) else {
            break;
        };
        game.submit(&mv.to_commands(P1));
        manual += 1;
    }
    assert!(manual >= 3, "手で動かした部隊が少ない: {manual}");
    // 残りは提案に従い、手番の終わりまで合法な手が続く
    while active(&game) == P1 {
        let proposal = propose(&mut game).unwrap();
        assert_playable(&mut game, &proposal.mv);
        game.submit(&proposal.mv.to_commands(P1));
    }
}

/// 未行動の自軍部隊 1 つを、提案と違うマスで待機させる手。
fn different_wait(game: &mut GameSession, proposed: &ProposedMove) -> Option<ProposedMove> {
    let mut ready: Vec<_> = game
        .world()
        .iter_entities()
        .filter(|e| e.contains::<UnitStats>() && !e.contains::<Transporting>())
        .filter(|e| e.get::<Faction>().is_some_and(|f| f.0 == P1))
        .filter(|e| e.get::<ActionCompleted>().is_some_and(|a| !a.0))
        .map(|e| e.id())
        .collect();
    ready.sort_unstable();
    ready.into_iter().find_map(|unit| {
        let tiles = reachable_tiles_for(game.world_mut(), unit);
        tiles.into_iter().find_map(|(x, y)| {
            let mv = ProposedMove::Wait {
                unit: UnitKey(unit),
                to: Cell { x, y },
            };
            (mv != *proposed && validate(game.world_mut(), &mv).is_ok()).then_some(mv)
        })
    })
}

/// 動かしただけで行動を決めていない部隊には、手を提案しない。
#[test]
fn a_unit_moved_but_undecided_is_not_moved_again() {
    let mut game = map_1_turn_3();
    let proposal = propose(&mut game).unwrap();
    let Some(ProposedMove::Wait { unit, to }) = different_wait(&mut game, &proposal.mv) else {
        panic!("動かせる部隊がない");
    };
    game.submit(&[GameCommand::Move(MoveUnitCommand {
        unit_entity: unit.0,
        target_x: to.x,
        target_y: to.y,
    })]);
    assert!(game.world().get::<HasMoved>(unit.0).unwrap().0);
    assert!(!game.world().get::<ActionCompleted>(unit.0).unwrap().0);
    while active(&game) == P1 {
        let proposal = propose(&mut game).unwrap();
        assert_playable(&mut game, &proposal.mv);
        assert_ne!(proposal.mv.actor(), Some(unit.0));
        game.submit(&proposal.mv.to_commands(P1));
    }
}

#[test]
fn advice_works_right_after_loading_mid_turn() {
    let mut game = loaded_mid_turn();
    let player = active(&game);
    while active(&game) == player {
        let proposal = propose(&mut game).unwrap();
        assert_playable(&mut game, &proposal.mv);
        game.submit(&proposal.mv.to_commands(player));
    }
}

#[test]
fn advice_uses_v4_without_touching_the_match_settings() {
    let mut game = session("map_1", 1, AiVersion::V1, AiVersion::V2);
    let proposal = propose(&mut game).unwrap();
    let settings = game.world().resource::<PlayerAiSettings>();
    assert_eq!(settings.get_version(P1), AiVersion::V1);
    assert_eq!(settings.get_version(P2), AiVersion::V2);
    // 同じ盤面で V4 が打つ手と一致する
    let mut v4 = session("map_1", 1, AiVersion::V4, AiVersion::V2);
    assert_eq!(proposal.mv.to_commands(P1), step_ai_recorded(&mut v4));
}

#[test]
fn first_turn_without_units_proposes_production() {
    let mut game = session("map_1", 1, AiVersion::V4, AiVersion::V4);
    let proposal = propose(&mut game).unwrap();
    assert!(matches!(proposal.mv, ProposedMove::Produce { .. }));
}

#[test]
fn finished_game_reports_game_over() {
    let mut game = session("map_1", 1, AiVersion::V4, AiVersion::V4);
    game.world_mut().resource_mut::<MatchState>().game_over =
        Some(engine::resources::GameOverCondition::Winner(P1));
    assert_eq!(propose(&mut game).err(), Some(AdvisorError::GameOver));
}

#[test]
fn a_board_out_of_sync_gets_no_advice() {
    let mut game = session("map_1", 1, AiVersion::V4, AiVersion::V4);
    game.world_mut().resource_mut::<Players>().0[0].funds += 1;
    assert_eq!(propose(&mut game).err(), Some(AdvisorError::OutOfSync));
}

const EXPLAIN_CASES: [(&str, u32); 2] = [("map_1", 3), ("map_6", 2)];

#[test]
fn every_proposal_explains_itself() {
    let results: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = EXPLAIN_CASES
            .iter()
            .map(|&(map, turns)| {
                scope.spawn(move || {
                    let mut continued = false;
                    let mut production = false;
                    let mut game = session(map, 1, AiVersion::V4, AiVersion::V1);
                    play(&mut game, turns, |game| {
                        let reason = propose(game).unwrap().reason;
                        assert!(reason.recorded, "{map}: {reason:?}");
                        assert!(!reason.summary.is_empty());
                        let turn = game.world().resource::<MatchState>().current_turn_number.0;
                        if let Some(operation) = &reason.operation {
                            // 1 ターン目の作戦は、前の手番からの続きではない
                            assert!(turn > 1 || !operation.continued);
                            continued |= operation.continued;
                        }
                        production |= reason.production.is_some();
                        follow_proposal(game)
                    });
                    (continued, production)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert!(
        results.iter().any(|&(continued, _)| continued),
        "前の手番から続く作戦の手がない"
    );
    assert!(
        results.iter().any(|&(_, production)| production),
        "作戦と役割の付いた生産がない"
    );
}
