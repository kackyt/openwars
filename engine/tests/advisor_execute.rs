//! 手の実行と、JSON の窓口の検証。

#[path = "support/advisor_game.rs"]
mod advisor_game;

use advisor_game::{active, follow_proposal, play, session};
use engine::advisor::moves::{IllegalMove, ProposedMove};
use engine::advisor::{AdvisorError, BoardVersion, DEFAULT_CANDIDATES, MoveInput, MoveRequest};
use engine::ai::ai_version::AiVersion;
use engine::components::{GridPosition, PlayerId, UnitStats};
use engine::session::GameSession;
use serde_json::{Value, json};

fn map_1() -> GameSession {
    session("map_1", 1, AiVersion::V4, AiVersion::V1)
}

fn version(game: &mut GameSession) -> BoardVersion {
    game.advisor_mut().1.version()
}

/// 部隊の ID と位置。
fn units(game: &GameSession) -> Vec<(u64, usize, usize)> {
    let mut units: Vec<_> = game
        .world()
        .iter_entities()
        .filter(|e| e.contains::<UnitStats>())
        .map(|e| {
            let at = e.get::<GridPosition>().unwrap();
            (e.id().to_bits(), at.x, at.y)
        })
        .collect();
    units.sort_unstable();
    units
}

fn first_candidate(game: &mut GameSession) -> MoveInput {
    let (real, advisor) = game.advisor_mut();
    let first = advisor.candidates(real, 1).unwrap().remove(0);
    MoveInput::Id {
        move_id: first.move_id,
    }
}

fn parse(answer: &str) -> Value {
    serde_json::from_str(answer).unwrap()
}

#[test]
fn production_explains_capture_demand_before_the_purchase() {
    // 実際の生産局面を WASM と同じ JSON 窓口に通し、配分後の値との混同を防ぐ。
    let master = engine::resources::master_data::MasterDataRegistry::load().unwrap();
    let save =
        include_str!("../../docs/07-project-management/plans/advisor-sidebar-34/scenes/07.sav");
    let mut game = GameSession::from_save(save.trim(), &master).unwrap();
    let (world, advisor) = game.advisor_mut();
    let answer = parse(&advisor.candidates_json(world, 1));
    let reason = &answer["candidates"][0]["reason"];
    let need = &reason["detail"]["need"];
    assert_eq!(need["role"], "占領", "{answer}");
    assert_eq!(need["missing"], 1);
    let capture = &need["capture"];
    assert_eq!(capture["targets"], json!([{"x": 17, "y": 16}]), "{need}");
    // 対象が一つでも、行き先の指示がなければ未指定のまま返す。
    assert_eq!(capture.get("mission_target"), Some(&Value::Null));
    assert_eq!(capture["committed"], 0);
    assert_eq!(capture["requested"], 1);
    assert_eq!(capture["effective"], 1);
    assert_eq!(capture["filled_before"], 0);
}

#[test]
fn an_old_version_is_refused_and_nothing_moves() {
    let mut game = map_1();
    let old = version(&mut game);
    let first = first_candidate(&mut game);
    game.execute_move(&first, old).unwrap();
    let before = units(&game);
    let current = version(&mut game);
    let stale = Err(AdvisorError::StaleBoard {
        requested: old,
        current,
    });
    assert_eq!(game.execute_move(&first, old), stale);
    // 手そのものを指定しても、版が古ければ断る
    let end_turn = MoveInput::Direct(ProposedMove::EndTurn);
    assert_eq!(game.execute_move(&end_turn, old), stale);
    // 版だけ新しくしても、番号は前の版のものなので断る
    assert_eq!(game.execute_move(&first, current), stale);
    assert_eq!(units(&game), before);
    assert_eq!(version(&mut game), current);
}

#[test]
fn a_players_own_compared_move_can_be_executed() {
    let mut game = map_1();
    // P1 の部隊に手番が回るまで進める
    let own = loop {
        if active(&game) == PlayerId(1) {
            let (real, advisor) = game.advisor_mut();
            let actor = advisor.propose(real).unwrap().mv.actor();
            if let Some(unit) = actor {
                break unit;
            }
        }
        game.step_ai();
    };
    let reachable = engine::systems::movement::reachable_tiles_for(game.world_mut(), own);
    let mut executed = false;
    for (x, y) in reachable {
        let request = json!([{ "kind": "wait", "unit": own.to_bits().to_string(), "to": { "x": x, "y": y } }]);
        let (real, advisor) = game.advisor_mut();
        let compared = parse(&advisor.compare_json(real, &request.to_string()));
        let id = &compared["moves"][0]["move_id"];
        if id.is_null() {
            continue;
        }
        let request =
            json!({ "move": { "move_id": id }, "board_version": compared["board_version"] });
        let request = MoveRequest::parse(&request.to_string()).unwrap();
        game.execute_move(&request.mv, request.board_version)
            .unwrap();
        assert!(units(&game).contains(&(own.to_bits(), x, y)));
        executed = true;
        break;
    }
    assert!(executed);
}

#[test]
fn an_illegal_move_is_refused_and_nothing_moves() {
    let mut game = map_1();
    let current = version(&mut game);
    let wait: MoveInput = serde_json::from_value(
        json!({ "kind": "wait", "unit": "4294967999", "to": { "x": 0, "y": 0 } }),
    )
    .unwrap();
    assert_eq!(
        game.execute_move(&wait, current),
        Err(AdvisorError::IllegalMove(IllegalMove::UnknownUnit))
    );
    assert_eq!(version(&mut game), current);
}

const EXECUTE_CHECK_TURNS: u32 = 3;
const EXECUTE_MIN_MOVES: usize = 15;

#[test]
fn executing_the_first_candidate_continues_v4s_plan() {
    let (expected, actual) = std::thread::scope(|scope| {
        let expected_handle =
            scope.spawn(|| play(&mut map_1(), EXECUTE_CHECK_TURNS, follow_proposal));
        let actual_handle = scope.spawn(|| {
            play(&mut map_1(), EXECUTE_CHECK_TURNS, |game| {
                let (real, advisor) = game.advisor_mut();
                let first = advisor
                    .candidates(real, DEFAULT_CANDIDATES)
                    .unwrap()
                    .remove(0);
                let commands = first.mv.to_commands(PlayerId(1));
                let current = version(game);
                let input = MoveInput::Id {
                    move_id: first.move_id,
                };
                game.execute_move(&input, current).unwrap();
                commands
            })
        });
        (
            expected_handle.join().unwrap(),
            actual_handle.join().unwrap(),
        )
    });
    assert!(expected.p1.len() >= EXECUTE_MIN_MOVES);
    assert_eq!(actual.p1, expected.p1);
    assert_eq!(actual.p2, expected.p2);
}

#[test]
fn malformed_requests_return_an_error_object() {
    let mut game = map_1();
    let compared = [
        ("{", "invalid_request"),
        ("[]", "invalid_request"),
        ("[{}]", "invalid_request"),
        (
            r#"[{"kind":"wait","unit":"abc","to":{"x":0,"y":0}}]"#,
            "invalid_request",
        ),
        (
            r#"[{"kind":"wait","unit":"1","to":{"x":-1,"y":0}}]"#,
            "invalid_request",
        ),
        (r#"[{"move_id":"0:99"}]"#, "unknown_move"),
        (r#"[{"move_id":"壊れた番号"}]"#, "unknown_move"),
        (r#"[{"move_id":"7:0"}]"#, "stale_board"),
    ];
    for (moves, code) in compared {
        let (real, advisor) = game.advisor_mut();
        let answer = parse(&advisor.compare_json(real, moves));
        assert_eq!(answer["error"]["code"], code, "{moves}");
        assert_eq!(answer["error"]["board_version"], 0);
        assert!(answer["error"]["message"].is_string());
    }
    for request in ["{", "[]", "{}", r#"{"move":{"kind":"end_turn"}}"#] {
        let error = MoveRequest::parse(request).unwrap_err();
        let answer = parse(&game.advisor_mut().1.execution_json(Err(error)));
        assert_eq!(answer["error"]["code"], "invalid_request", "{request}");
    }
    assert_eq!(version(&mut game), BoardVersion(0));
}

/// 答えの形。画面と LLM が読む名前なので、変えるときは両方を直す。
#[test]
fn answers_have_the_documented_shape() {
    let mut game = map_1();
    let (real, advisor) = game.advisor_mut();
    let analysis = parse(&advisor.analysis_json(real));
    assert_eq!(analysis["board_version"], 0);
    assert_eq!(
        analysis["analysis"]["assumptions"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let candidates = parse(&advisor.candidates_json(real, 3));
    let first = &candidates["candidates"][0];
    assert_eq!(first["move"]["kind"], "produce");
    assert_eq!(first["move_id"], "0:0");
    assert!(first["reason"]["summary"].is_string());
    assert!(first["facts"].is_object());
    let current = version(&mut game);
    let outcome = game.execute_move(&MoveInput::Direct(ProposedMove::EndTurn), current);
    let answer = parse(&game.advisor_mut().1.execution_json(outcome));
    assert_eq!(answer, json!({ "board_version": 1, "destroyed": [] }));
}
