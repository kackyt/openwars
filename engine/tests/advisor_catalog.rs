//! 兵種の性能と相性の問い合わせ。

#[path = "support/advisor_game.rs"]
mod advisor_game;

use advisor_game::flat_board;
use engine::advisor::unit_catalog_json;
use serde_json::{Value, json};

fn ask(request: &str) -> Value {
    let (world, _) = flat_board();
    serde_json::from_str(&unit_catalog_json(&world, request)).expect("JSON でない")
}

#[test]
fn a_transport_lists_what_it_carries() {
    let answer = ask(r#"{"types": ["transporthelicopter"]}"#);
    let unit = &answer["units"][0];
    assert_eq!(unit["type"], "transporthelicopter");
    assert_eq!(unit["name"], "輸送ヘリ");
    assert_eq!(unit["cost"], 4000);
    assert_eq!(unit["movement"], 7);
    assert_eq!(unit["daily_fuel"], 2);
    assert_eq!(unit["can_capture"], false);
    assert_eq!(unit["cargo"]["capacity"], 2);
    assert!(
        unit["cargo"]["types"]
            .as_array()
            .unwrap()
            .contains(&json!("infantry"))
    );
}

#[test]
fn damage_is_given_only_against_the_requested_units() {
    let answer = ask(r#"{"types": ["rockets", "infantry"], "against": ["infantry", "fighter"]}"#);
    let rockets = &answer["units"][0];
    assert_eq!(rockets["range"], json!([2, 3]));
    assert_eq!(rockets["indirect"], true);
    // 撃てない相手は含めない
    assert_eq!(rockets["damage"], json!({ "infantry": 87 }));
    let infantry = &answer["units"][1];
    assert_eq!(infantry["can_capture"], true);
    assert_eq!(infantry["indirect"], false);
    assert_eq!(infantry["cargo"], Value::Null);
}

#[test]
fn unknown_or_broken_requests_are_refused() {
    for request in [r#"{"types": ["ufo"]}"#, "{", r#"{"types": []}"#] {
        assert_eq!(
            ask(request)["error"]["code"],
            "invalid_request",
            "{request}"
        );
    }
}
