//! 控えの盤面（`engine::advisor`）が対局と一致し続けることの検証。

#[path = "support/advisor_game.rs"]
mod advisor_game;

use advisor_game::{has_acted_and_loaded_units, loaded_mid_turn, session};
use engine::advisor::{AdvisorError, BoardVersion};
use engine::ai::ai_version::AiVersion;
use engine::components::Health;
use engine::resources::{MatchState, PlayerIndex, Players};
use engine::session::GameSession;
use engine::session::command::GameCommand;

/// AI ステップ数の上限（無限ループ検出用）
const MAX_STEPS: usize = 3000;

fn turn(game: &GameSession) -> u32 {
    game.world().resource::<MatchState>().current_turn_number.0
}

fn version(game: &mut GameSession) -> BoardVersion {
    game.advisor_mut().1.version()
}

fn sync(game: &mut GameSession) -> Result<(), AdvisorError> {
    let (real, advisor) = game.advisor_mut();
    advisor.check_sync(real)
}

const MIRROR_CASES: [(&str, u32); 2] = [("map_1", 4), ("map_3", 3)];

#[test]
fn mirror_follows_every_step_of_ai_games() {
    std::thread::scope(|scope| {
        for (map, turns) in MIRROR_CASES {
            scope.spawn(move || {
                let mut game = session(map, 1, AiVersion::V4, AiVersion::V1);
                assert_eq!(sync(&mut game), Ok(()), "{map} 開始直後");
                for step in 0.. {
                    if turn(&game) > turns {
                        break;
                    }
                    assert!(step < MAX_STEPS, "{map}: ステップ上限を超過");
                    game.step_ai();
                    assert_eq!(sync(&mut game), Ok(()), "{map} step {step}");
                }
            });
        }
    });
}

#[test]
fn mirror_follows_a_game_loaded_in_the_middle_of_a_turn() {
    let mut loaded = loaded_mid_turn();
    assert!(has_acted_and_loaded_units(&loaded));
    assert_eq!(sync(&mut loaded), Ok(()));

    // 読み込み直後の手番が終わるまで、毎手で一致する
    let player = loaded.world().resource::<MatchState>().active_player_index;
    for step in 0.. {
        if loaded.world().resource::<MatchState>().active_player_index != player {
            break;
        }
        assert!(step < MAX_STEPS, "手番が終わらない");
        loaded.step_ai();
        assert_eq!(sync(&mut loaded), Ok(()), "step {step}");
    }
}

#[test]
fn a_board_changed_behind_the_session_is_reported() {
    let mut game = session("map_1", 1, AiVersion::V4, AiVersion::V4);

    // 資金を直接変える
    game.world_mut().resource_mut::<Players>().0[0].funds += 1;
    assert_eq!(sync(&mut game), Err(AdvisorError::OutOfSync));
    game.world_mut().resource_mut::<Players>().0[0].funds -= 1;
    assert_eq!(sync(&mut game), Ok(()));

    // 部隊が出るまで進めて、HP を直接変える
    let mut steps = 0;
    let unit = loop {
        let found = game
            .world()
            .iter_entities()
            .find(|e| e.contains::<Health>())
            .map(|e| e.id());
        if let Some(unit) = found {
            break unit;
        }
        assert!(steps < MAX_STEPS, "部隊が生産されなかった");
        game.step_ai();
        steps += 1;
    };
    assert_eq!(sync(&mut game), Ok(()));
    game.world_mut().get_mut::<Health>(unit).unwrap().current -= 1;
    assert_eq!(sync(&mut game), Err(AdvisorError::OutOfSync));
}

#[test]
fn version_advances_once_per_submitted_step() {
    let mut game = session("map_1", 1, AiVersion::V4, AiVersion::V4);
    assert_eq!(version(&mut game), BoardVersion(0));

    game.step_ai();
    assert_eq!(version(&mut game), BoardVersion(1));

    game.submit(&[GameCommand::NextPhase]);
    assert_eq!(version(&mut game), BoardVersion(2));

    // 手番の軍がなく何も実行しなかった step は、版を進めない
    game.world_mut()
        .resource_mut::<MatchState>()
        .active_player_index = PlayerIndex(99);
    game.step_ai();
    assert_eq!(version(&mut game), BoardVersion(2));
}
