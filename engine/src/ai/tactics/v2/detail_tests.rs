//! 通常の戦術が比べた手の記録の検証。

use super::probe_tests::{pos, spawn, world};
use super::*;
use crate::ai::comparison::{Comparison, Subject, TOTAL_SCORE, Verdict};
use crate::ai::decision_record::{DecisionLayer, capture, note_layer};
use crate::resources::{Map, Terrain, UnitType};

/// 1 手決めたときの、選んだ手と比較の記録。
fn decide(world: &mut World) -> ((Entity, AiCommand), Comparison) {
    let _path = crate::ai::code_path::enter(crate::ai::code_path::CodePath::MainCompatible);
    let (chosen, record) = capture(|| {
        let chosen = decide_action(world, PlayerId(1), &HashSet::default()).unwrap();
        note_layer(chosen.0, DecisionLayer::Tactics);
        chosen
    });
    (chosen, record.comparison.expect("比較の記録がない"))
}

/// 海に囲まれて動けず、攻撃する相手もいない部隊には、その場の待機しかない。
#[test]
fn a_lone_unit_with_one_tile_has_no_other_option() {
    let mut world = world(false);
    let mut map = world.remove_resource::<Map>().unwrap();
    for (x, y) in [(1, 0), (0, 1)] {
        map.set_terrain(x, y, Terrain::Sea).unwrap();
    }
    world.insert_resource(map);
    spawn(&mut world, PlayerId(1), UnitType::Infantry, pos(0, 0));
    let ((unit, command), comparison) = decide(&mut world);
    assert_eq!(comparison.verdict(), Verdict::OnlyOption);
    assert_eq!(comparison.first.subject, Subject::Unit(unit, command));
}

/// 内訳は、位置の点と行動の加減点に分かれ、合計が総合点になる。
#[test]
fn the_parts_add_up_to_the_total_score() {
    let mut world = world(false);
    spawn(&mut world, PlayerId(1), UnitType::Infantry, pos(3, 2));
    spawn(&mut world, PlayerId(1), UnitType::Tank, pos(6, 2));
    spawn(&mut world, PlayerId(2), UnitType::Infantry, pos(8, 2));
    let (_, comparison) = decide(&mut world);
    assert_eq!(comparison.others.len(), 2);
    for choice in std::iter::once(&comparison.first).chain(comparison.others.iter().map(|o| &o.1)) {
        let total: i32 = choice.parts.iter().map(|part| part.value).sum();
        let score = choice.keys.last().unwrap();
        assert_eq!((score.name, score.value), (TOTAL_SCORE, f64::from(total)));
    }
    let action = |choice: &crate::ai::comparison::Choice| {
        choice
            .parts
            .iter()
            .find(|part| part.name == "行動の加減点")
            .unwrap()
            .value
    };
    assert!(action(&comparison.first) > 0);
}
