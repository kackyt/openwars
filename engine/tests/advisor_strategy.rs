//! 戦略（勝ち筋、取る拠点、守る拠点、生産の計画、前の手番からの変化）の検証。

#[path = "support/advisor_game.rs"]
mod advisor_game;

use std::collections::{BTreeMap, BTreeSet};

use advisor_game::{
    active, flat_board, follow_proposal, play, session, session_of, unit_at, unit_of,
};
use bevy_ecs::prelude::*;
use engine::advisor::moves::{Cell, ProposedMove};
use engine::advisor::{AdvisorError, PurchaseBasis, Region, Strategy};
use engine::ai::ai_version::AiVersion;
use engine::components::{
    ActionCompleted, Faction, GridPosition, HasMoved, Health, PlayerId, Property, Transporting,
    UnitStats,
};
use engine::events::ProduceUnitCommand;
use engine::resources::{GameOverCondition, GameRng, MatchState, Players, Terrain, UnitType};
use engine::session::GameSession;
use engine::session::command::GameCommand;

const P1: PlayerId = PlayerId(1);
const P2: PlayerId = PlayerId(2);

fn v4_game(map: &str, seed: u64) -> GameSession {
    session(map, seed, AiVersion::V4, AiVersion::V4)
}

fn ask(game: &mut GameSession) -> Result<Strategy, AdvisorError> {
    let (real, advisor) = game.advisor_mut();
    advisor.strategy(real).cloned()
}

/// 参謀の地域は現時点の盤面を使い、購入見込みの部隊は含めない。
#[test]
fn regional_power_matches_current_board() {
    let mut game = v4_game("map_1", 2);
    advance_to(&mut game, 5);
    let response = serde_json::to_value(ask(&mut game).unwrap()).unwrap();
    let regions = response["regions"].as_array().expect("地域一覧");
    assert!(!regions.is_empty());
    let mut contact = false;
    for region in regions {
        let cells = region["cells"].as_array().unwrap();
        assert!(cells.contains(&region["at"]));
        let mut power = [0u64; 2];
        for e in game.world().iter_entities() {
            let (Some(pos), Some(faction), Some(stats), Some(hp)) = (
                e.get::<GridPosition>(),
                e.get::<Faction>(),
                e.get::<UnitStats>(),
                e.get::<Health>(),
            ) else {
                continue;
            };
            if cells.contains(&serde_json::json!({"x":pos.x,"y":pos.y})) {
                power[usize::from(faction.0 != P1)] +=
                    u64::from(stats.cost) * u64::from(hp.current) / u64::from(hp.max);
            }
        }
        assert_eq!(region["own"], power[0]);
        assert_eq!(region["enemy"], power[1]);
        contact |= power[0] > 0 && power[1] > 0;
    }
    assert!(contact);
}

/// 最初から出す地域は、両軍がいて、互いに同じ場所の言い換えになっていない。
/// 出さなかった地域のうち両軍がいるものは、出した地域のどれかで代表できる。
#[test]
fn featured_regions_stand_for_every_contested_place() {
    let mut game = v4_game("map_42", 2);
    advance_to(&mut game, 5);
    let regions = ask(&mut game).unwrap().regions;
    let same_place = |a: &Region, b: &Region| a.cells.contains(&b.at) || b.cells.contains(&a.at);
    let (featured, folded): (Vec<_>, Vec<_>) = regions.iter().partition(|r| r.featured);
    // 作戦地域は数十か所が重なり合うので、絞り込めていなければここで分かる
    assert!((1..=8).contains(&featured.len()), "{}", featured.len());
    assert!(folded.len() > featured.len());
    for (i, region) in featured.iter().enumerate() {
        assert!(region.own > 0 && region.enemy > 0);
        assert!(featured[..i].iter().all(|other| !same_place(region, other)));
    }
    for region in folded.iter().filter(|r| r.own > 0 && r.enemy > 0) {
        assert!(featured.iter().any(|other| same_place(region, other)));
    }
    assert!(
        regions
            .windows(2)
            .all(|pair| pair[0].own.min(pair[0].enemy) >= pair[1].own.min(pair[1].enemy))
    );
}

/// 首都どうしが陸でつながっていないマップには、V4 の作戦地域がない。
#[test]
fn maps_without_a_land_route_have_no_regions() {
    let mut game = v4_game("map_37", 2);
    assert_eq!(ask(&mut game).unwrap().regions, []);
}

/// 画面の「買う目的」を空欄にしないために、島の作戦の購入も含め、すべての購入に目的が付く。
/// 戦闘部隊には、戦闘計画が倒そうとしている敵も分かるようにする。
#[test]
fn every_planned_purchase_has_a_purpose() {
    let mut game = v4_game("map_3", 2);
    let mut targeted = false;
    for turn in 1..=7 {
        advance_to(&mut game, turn);
        let strategy = ask(&mut game).unwrap();
        for purchase in strategy.production.value().into_iter().flat_map(|p| &p.now) {
            let purpose = purchase.purpose.as_ref();
            let purpose = purpose.unwrap_or_else(|| panic!("目的がない: {purchase:?}"));
            targeted |= !purpose.targets.is_empty();
        }
    }
    assert!(targeted);
}

fn propose(game: &mut GameSession) -> ProposedMove {
    let (real, advisor) = game.advisor_mut();
    advisor.propose(real).expect("提案がない").mv.clone()
}

fn turn(game: &GameSession) -> u32 {
    game.world().resource::<MatchState>().current_turn_number.0
}

/// `turns` ターン目の P1 の手番の初めまで進める。
fn advance_to(game: &mut GameSession, turns: u32) {
    while turn(game) < turns || active(game) != P1 {
        game.step_ai();
    }
}

/// 戦略を聞いても変わってはいけないもの。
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
    format!(
        "{rows:?} {:?} {} {:?}",
        world.resource::<Players>().0,
        world.resource::<GameRng>().seed,
        world.resource::<MatchState>()
    )
}

/// 戦略を聞き、盤面と食い違わないことと、計画にある拠点とない拠点が混ざらないことを確かめる。
fn check(game: &mut GameSession) -> Strategy {
    let strategy = ask(game).expect("戦略がない");
    let world = game.world();
    let player = active(game);
    let properties: BTreeMap<_, _> = world
        .iter_entities()
        .filter_map(|e| Some((*e.get::<GridPosition>()?, *e.get::<Property>()?)))
        .map(|(at, property)| ((at.x, at.y), property))
        .collect();
    let property = |at: Cell| properties[&(at.x, at.y)];
    let operations: BTreeSet<u64> = strategy
        .operations
        .value()
        .into_iter()
        .flatten()
        .map(|op| op.id)
        .collect();
    let units = |units: &[engine::advisor::AssignedUnit]| {
        for unit in units {
            assert_eq!(world.get::<Faction>(unit.unit.0), Some(&Faction(player)));
            let at = world.get::<GridPosition>(unit.unit.0).unwrap();
            assert_eq!(Cell::from(*at), unit.at);
            let kind = world.get::<UnitStats>(unit.unit.0).unwrap().unit_type;
            assert_eq!(kind, unit.unit_type.0);
        }
    };

    // 取る拠点: 自軍のものでなく、所有者と種類が盤面と一致する
    let mut seen = BTreeSet::new();
    for target in strategy
        .captures
        .value()
        .into_iter()
        .flatten()
        .chain(&strategy.other_captures)
    {
        let found = property(target.at);
        assert_eq!(found.owner_id.map(|owner| owner.0), target.owner);
        assert_ne!(found.owner_id, Some(player), "{target:?}");
        assert_eq!(found.terrain.as_str(), target.terrain);
        assert!(target.operation.is_none_or(|id| operations.contains(&id)));
        assert!(seen.insert((target.at.x, target.at.y)), "重複: {target:?}");
        units(&target.units);
    }
    for at in strategy
        .operations
        .value()
        .into_iter()
        .flatten()
        .flat_map(|op| &op.later_targets)
    {
        assert_ne!(property(*at).owner_id, Some(player));
        assert!(!seen.contains(&(at.x, at.y)), "重複: {at:?}");
    }
    // 計画にない拠点に、V4 の作戦や部隊を付けない
    for target in &strategy.other_captures {
        assert!(
            target.operation.is_none() && target.units.is_empty(),
            "{target:?}"
        );
    }
    for target in &strategy.other_threats {
        assert!(
            target.operation.is_none() && target.units.is_empty(),
            "{target:?}"
        );
    }
    // V4 が占領役を買う目当ての拠点は、計画にある
    for purchase in strategy.production.value().into_iter().flat_map(|p| &p.now) {
        if let Some(purpose) = purchase.purpose.as_ref().filter(|p| p.slot == "占領") {
            assert!(
                !strategy
                    .other_captures
                    .iter()
                    .any(|t| t.at == purpose.anchor),
                "{purchase:?}"
            );
        }
    }
    // 守る拠点: 自軍のもの
    let mut seen = BTreeSet::new();
    for target in strategy
        .defenses
        .value()
        .into_iter()
        .flatten()
        .chain(&strategy.other_threats)
    {
        let found = property(target.at);
        assert_eq!(found.owner_id, Some(player), "{target:?}");
        assert_eq!(found.terrain.as_str(), target.terrain);
        assert!(target.operation.is_none_or(|id| operations.contains(&id)));
        assert!(seen.insert((target.at.x, target.at.y)), "重複: {target:?}");
        units(&target.units);
    }
    strategy
}

fn has<T>(section: &engine::advisor::Planned<T>) -> usize {
    usize::from(section.value().is_some())
}

/// マップごとの確認を並列に行う。
fn for_each_map<T: Copy + Send>(maps: &[(&str, T)], check: impl Fn(&str, T) + Sync) {
    std::thread::scope(|scope| {
        for &(map, argument) in maps {
            let check = &check;
            scope.spawn(move || check(map, argument));
        }
    });
}

/// 標準・小規模・島マップのどれでも、勝ち筋、取る拠点、守る拠点、生産の計画が返る。
#[test]
fn every_kind_of_map_has_a_strategy() {
    for_each_map(
        &[("map_6", false), ("map_1", true), ("map_3", false)],
        |map, small| {
            let mut game = v4_game(map, 1);
            let mut counts = [0; 4];
            let mut asked = 0;
            for now in 3..=8 {
                advance_to(&mut game, now);
                // 手番の初めと、部隊が動き終わった後
                loop {
                    let strategy = check(&mut game);
                    asked += 1;
                    for (count, found) in counts.iter_mut().zip([
                        has(&strategy.victory),
                        has(&strategy.captures),
                        has(&strategy.defenses),
                        has(&strategy.production),
                    ]) {
                        *count += found;
                    }
                    assert_eq!(strategy.hold_line.value().is_some(), small, "{map}");
                    if strategy
                        .production
                        .value()
                        .is_some_and(|p| p.basis == PurchaseBasis::Final)
                    {
                        break;
                    }
                    while !matches!(
                        propose(&mut game),
                        ProposedMove::Produce { .. } | ProposedMove::EndTurn
                    ) {
                        follow_proposal(&mut game);
                    }
                    if propose(&mut game) == ProposedMove::EndTurn {
                        break;
                    }
                }
            }
            let [victory, captures, defenses, production] = counts;
            assert_eq!((victory, captures), (asked, asked), "{map}: {counts:?}");
            assert!(
                defenses > 0 && production * 10 >= asked * 9,
                "{map}: {counts:?} / {asked}"
            );
        },
    );
}

/// 組み立てた盤面で、両軍の占領完了までの手番数が正しい。
#[test]
fn turns_to_capture_are_right_on_a_small_board() {
    let (mut world, _) = flat_board();
    for (x, y, terrain, owner) in [
        (0, 0, Terrain::Capital, Some(P1)),
        (11, 11, Terrain::Capital, Some(P2)),
        (4, 2, Terrain::City, None),
        (1, 6, Terrain::City, Some(P1)),
    ] {
        world.spawn((
            GridPosition { x, y },
            Property::new(
                terrain,
                owner,
                if terrain == Terrain::Capital {
                    400
                } else {
                    200
                },
            ),
        ));
    }
    unit_of(&mut world, 1, (2, 2), UnitType::Infantry);
    unit_of(&mut world, 2, (1, 6), UnitType::Infantry);
    let mut game = session_of(&mut world);
    let strategy = check(&mut game);

    let everything: Vec<_> = strategy
        .captures
        .value()
        .into_iter()
        .flatten()
        .chain(&strategy.other_captures)
        .collect();
    let city = everything
        .iter()
        .find(|target| target.at == Cell { x: 4, y: 2 })
        .expect("中立の都市がない");
    // 2 マス先なので今の手番に占領を始め、次の手番に終える
    assert_eq!(city.own.unwrap().turns, 2);
    assert_eq!(city.own.unwrap().unit, unit_at(&game, (2, 2)));
    let threatened: Vec<_> = strategy
        .defenses
        .value()
        .into_iter()
        .flatten()
        .chain(&strategy.other_threats)
        .collect();
    let city = threatened
        .iter()
        .find(|target| target.at == Cell { x: 1, y: 6 })
        .expect("占領されそうな都市がない");
    assert_eq!(city.enemy.unwrap().turns, 2);
    assert_eq!(city.enemy.unwrap().unit, unit_at(&game, (1, 6)));
    assert!(city.income > 0 && !city.production_site);
}

/// 拠点が 1 つもない盤面でも落ちず、「計画なし」と返る。
#[test]
fn a_board_without_properties_has_no_plan() {
    let (mut world, _) = flat_board();
    unit_of(&mut world, 1, (2, 2), UnitType::Infantry);
    unit_of(&mut world, 2, (9, 9), UnitType::Infantry);
    let mut game = session_of(&mut world);
    let strategy = check(&mut game);
    let json = serde_json::to_value(&strategy).unwrap();
    for section in ["captures", "defenses", "production", "hold_line"] {
        assert_eq!(json[section]["status"], "none", "{section}: {json}");
        assert_eq!(json[section]["note"], "計画なし");
    }
    assert_eq!(json["changes"]["note"], "前の手番の計画なし");
}

#[test]
fn a_finished_game_is_refused() {
    let mut game = v4_game("map_1", 1);
    game.world_mut().resource_mut::<MatchState>().game_over = Some(GameOverCondition::Winner(P1));
    assert_eq!(ask(&mut game), Err(AdvisorError::GameOver));
}

/// 変化は、直前の自分の手番にも計画していたときだけ返る。
#[test]
fn changes_need_a_plan_in_the_previous_turn() {
    let mut game = v4_game("map_3", 1);
    let mut changed = 0;
    for (now, known) in [(3, false), (4, true), (5, true), (7, false), (8, true)] {
        advance_to(&mut game, now);
        let strategy = check(&mut game);
        let changes = strategy.changes.value();
        assert_eq!(changes.is_some(), known, "{now} ターン目");
        changed += changes.map_or(0, |c| {
            c.added.len() + c.finished.len() + c.dropped.len() + c.retargeted.len()
        });
        // 続いている作戦は、加わった作戦ではない
        for op in strategy.operations.value().unwrap() {
            let added = changes.is_some_and(|c| {
                c.added
                    .iter()
                    .any(|new| (new.id, new.purpose) == (op.id, op.purpose))
            });
            assert_eq!(op.continued, known && !added, "{op:?}");
        }
    }
    assert!(changed > 0, "作戦が 1 つも変わらなかった");
}

/// 勝利する手番の予定は、毎手番大きく変わるので出さない。
#[test]
fn the_expected_victory_turn_is_not_shown() {
    let mut game = v4_game("map_3", 1);
    advance_to(&mut game, 6);
    let strategy = check(&mut game);
    let operations = strategy.operations.value().unwrap();
    assert!(operations.iter().any(|op| op.turns_to_complete.is_some()));
    for op in operations {
        assert!(op.purpose != "首都の攻略" || op.turns_to_complete.is_none());
    }
    let json = serde_json::to_string(&strategy).unwrap();
    assert!(!json.contains("victory_turn"));
}

/// 毎手で戦略を聞いても、盤面と、両軍のその後の手が変わらない。
#[test]
fn asking_for_the_strategy_changes_nothing() {
    for_each_map(&[("map_1", 6), ("map_3", 4), ("map_6", 4)], |map, turns| {
        let quiet = play(&mut v4_game(map, 1), turns, follow_proposal);
        let asked = play(&mut v4_game(map, 1), turns, |game| {
            let before = board(game.world());
            ask(game).expect("戦略がない");
            assert_eq!(board(game.world()), before);
            follow_proposal(game)
        });
        assert_eq!(asked.p1, quiet.p1, "{map}");
        assert_eq!(asked.p2, quiet.p2, "{map}");
    });
}

/// 自分で 1 つ買った後の見込みは、使った施設を除き、残りの資金に収まる。
#[test]
fn purchases_after_a_manual_purchase_use_the_rest() {
    let mut game = v4_game("map_1", 1);
    advance_to(&mut game, 4);
    // 部隊が動き終わった所まで進め、V4 と違う部隊を自分で買う
    let site = loop {
        match propose(&mut game) {
            ProposedMove::Produce { site, unit_type } => {
                assert_ne!(unit_type.0, UnitType::Mech);
                break site;
            }
            _ => follow_proposal(&mut game),
        };
    };
    game.submit(&[GameCommand::Produce(ProduceUnitCommand {
        target_x: site.x,
        target_y: site.y,
        player_id: P1,
        unit_type: UnitType::Mech,
    })]);
    let funds = game.world().resource::<Players>().0[0].funds;
    let strategy = check(&mut game);
    let production = strategy.production.value().expect("生産の計画がない");
    assert_eq!(production.basis, PurchaseBasis::Final);
    assert!(!production.now.is_empty());
    let mut cost = 0;
    for purchase in &production.now {
        cost += purchase.cost;
        let ProposedMove::Produce { site: at, .. } = purchase.mv else {
            panic!("購入でない手がある: {purchase:?}");
        };
        assert_ne!(at, site);
    }
    assert_eq!(cost + production.funds_left, funds);
}

/// 次の手番以降の予定は、V4 が予定を立てる盤面でだけ返る。
#[test]
fn later_purchases_are_planned_only_where_v4_plans_them() {
    for_each_map(&[("map_3", true), ("map_1", false)], |map, expected| {
        let mut game = v4_game(map, 1);
        let mut planned = 0;
        for now in 3..=8 {
            advance_to(&mut game, now);
            let strategy = check(&mut game);
            let Some(production) = strategy.production.value() else {
                continue;
            };
            if let Some(later) = production.later.value() {
                planned += 1;
                assert!(later.iter().all(|purchase| purchase.turns_ahead > 0));
            }
        }
        assert_eq!(planned > 0, expected, "{map}");
    });
}

/// 購入の見込みの当たり方を測る（`--ignored --nocapture` で実行する）。
///
/// 手番の初めに聞いた見込みと、その手番に V4 が実際に買った部隊を比べる。
#[test]
#[ignore = "9 マップを 2 種ずつ打つ計測"]
fn purchase_forecast_accuracy() {
    const MAPS: [&str; 9] = [
        "map_1", "map_2", "map_3", "map_5", "map_6", "map_20", "map_29", "map_37", "map_42",
    ];
    let results: Vec<_> = std::thread::scope(|scope| {
        let games: Vec<_> = MAPS
            .iter()
            .flat_map(|map| [(*map, 1), (*map, 2)])
            .map(|(map, seed)| scope.spawn(move || (map, seed, forecasts_of(map, seed))))
            .collect();
        games.into_iter().map(|game| game.join().unwrap()).collect()
    });
    let mut total = Forecasts::default();
    println!("map seed | 見込み 実際 | 兵種 施設も");
    for (map, seed, found) in results {
        println!(
            "{map} {seed} | {} {} | {} {}",
            found.forecast, found.bought, found.same_type, found.same_site
        );
        total.forecast += found.forecast;
        total.bought += found.bought;
        total.same_type += found.same_type;
        total.same_site += found.same_site;
    }
    let share = |hits: usize, of: usize| hits as f64 / of as f64;
    println!(
        "合計: 実際の購入のうち当てた割合 兵種 {:.0}%・施設も {:.0}%、見込みのうち当たった割合 兵種 {:.0}%",
        100.0 * share(total.same_type, total.bought),
        100.0 * share(total.same_site, total.bought),
        100.0 * share(total.same_type, total.forecast),
    );
    assert!(share(total.same_type, total.bought) >= 0.80);
}

/// 見込みと実際の購入の数と、一致した数。
#[derive(Default)]
struct Forecasts {
    forecast: usize,
    bought: usize,
    same_type: usize,
    same_site: usize,
}

fn forecasts_of(map: &str, seed: u64) -> Forecasts {
    let mut found = Forecasts::default();
    let mut game = v4_game(map, seed);
    for now in 1..=8 {
        advance_to(&mut game, now);
        let strategy = ask(&mut game).expect("戦略がない");
        let forecast: Vec<_> = strategy
            .production
            .value()
            .into_iter()
            .flat_map(|plan| &plan.now)
            .map(|purchase| purchase.mv.clone())
            .collect();
        let mut bought = Vec::new();
        loop {
            let mv = propose(&mut game);
            follow_proposal(&mut game);
            match mv {
                ProposedMove::Produce { .. } => bought.push(mv),
                ProposedMove::EndTurn => break,
                _ => {}
            }
        }
        found.forecast += forecast.len();
        found.bought += bought.len();
        found.same_site += matches(&forecast, &bought, |a, b| a == b);
        found.same_type += matches(&forecast, &bought, |a, b| {
            matches!((a, b), (
                ProposedMove::Produce { unit_type: a, .. },
                ProposedMove::Produce { unit_type: b, .. },
            ) if a == b)
        });
    }
    found
}

/// `same` で組にできる数。1 つの購入は 1 回しか使わない。
fn matches<T>(left: &[T], right: &[T], same: impl Fn(&T, &T) -> bool) -> usize {
    let mut rest: Vec<_> = right.iter().collect();
    left.iter()
        .filter(|a| {
            let found = rest.iter().position(|b| same(a, b));
            found.map(|index| rest.remove(index)).is_some()
        })
        .count()
}
