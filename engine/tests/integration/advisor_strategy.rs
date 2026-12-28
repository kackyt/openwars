//! 戦略（勝ち筋、取る拠点、守る拠点、生産の計画、前の手番からの変化）の検証。

use std::collections::{BTreeMap, BTreeSet};

use crate::advisor_game::{
    active, flat_board, follow_proposal, play, session, session_of, unit_at, unit_of,
};
use bevy_ecs::prelude::*;
use engine::advisor::moves::{Cell, ProposedMove, validate};
use engine::advisor::{AdvisorError, AttackAdvice, PurchaseBasis, Region, Strategy};
use engine::ai::ai_version::AiVersion;
use engine::components::{
    ActionCompleted, Ammo, Faction, GridPosition, HasMoved, Health, PlayerId, Property,
    Transporting, UnitStats,
};
use engine::events::ProduceUnitCommand;
use engine::resources::master_data::{MasterDataRegistry, UnitName};
use engine::resources::{
    DamageChart, GameOverCondition, GameRng, MatchState, Players, Terrain, UnitType,
};
use engine::session::GameSession;
use engine::session::command::GameCommand;
use engine::systems::combat;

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
    for target in strategy.captures.value().into_iter().flatten() {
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
    // 部隊の行き先は、拠点の一覧に出さないものも含めて、すべて分かる
    for (at, unit) in strategy
        .captures
        .value()
        .into_iter()
        .flatten()
        .flat_map(|t| t.units.iter().map(move |unit| (t.at, unit.unit)))
    {
        assert!(
            strategy
                .assignments
                .iter()
                .any(|a| a.at == at && a.unit == unit)
        );
    }
    // 守る拠点: 自軍のもの
    let mut seen = BTreeSet::new();
    for target in strategy.defenses.value().into_iter().flatten() {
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

const STRATEGY_FIRST_TURN: u32 = 3;
/// 最低でも複数ターン観測するための下限ターン。
const STRATEGY_MIN_END_TURN: u32 = 4;
const STRATEGY_MAX_TURN: u32 = 6;
const INVARIANCE_MAPS: [(&str, u32); 2] = [("map_1", 3), ("map_3", 3)];
const CHANGES_CHECK_TURNS: [(u32, bool); 4] = [(2, false), (3, true), (5, false), (6, true)];
const MANUAL_PURCHASE_CHECK_TURN: u32 = 3;

/// マップごとの戦略観測結果。複数テストで重複対局を避けるために共有する。
struct MapStrategyLog {
    asked: usize,
    victory: usize,
    captures: usize,
    defenses: usize,
    production: usize,
    saw_final: bool,
    saw_later_purchase: bool,
    saw_operation_turns_to_complete: bool,
}

fn collect_strategy_log(
    map: &str,
    small: bool,
    p2: AiVersion,
    require_defenses: bool,
    require_later_and_eta: bool,
) -> MapStrategyLog {
    let mut game = session(map, 1, AiVersion::V4, p2);
    let mut asked = 0;
    let mut victory = 0;
    let mut captures = 0;
    let mut defenses = 0;
    let mut production = 0;
    let mut saw_final = false;
    let mut saw_later_purchase = false;
    let mut saw_operation_turns_to_complete = false;
    for now in STRATEGY_FIRST_TURN..=STRATEGY_MAX_TURN {
        advance_to(&mut game, now);
        // Final 未観測または防衛観測必須で未観測の間は移動完了後（Final）も確認し、条件達成後に早期終了する
        let check_final = !saw_final || (require_defenses && defenses == 0);
        loop {
            let strategy = check(&mut game);
            asked += 1;
            victory += has(&strategy.victory);
            captures += has(&strategy.captures);
            defenses += has(&strategy.defenses);
            production += has(&strategy.production);
            assert_eq!(strategy.hold_line.value().is_some(), small, "{map}");
            if let Some(operations) = strategy.operations.value() {
                saw_operation_turns_to_complete |=
                    operations.iter().any(|op| op.turns_to_complete.is_some());
                for op in operations {
                    assert!(
                        op.purpose != "首都の攻略" || op.turns_to_complete.is_none(),
                        "{map}: {op:?}"
                    );
                }
            }
            let json = serde_json::to_string(&strategy).unwrap();
            assert!(!json.contains("victory_turn"), "{map}");
            let is_final = strategy
                .production
                .value()
                .is_some_and(|p| p.basis == PurchaseBasis::Final);
            if is_final {
                saw_final = true;
            }
            if let Some(prod) = strategy.production.value()
                && let Some(later) = prod.later.value()
            {
                saw_later_purchase = true;
                assert!(later.iter().all(|purchase| purchase.turns_ahead > 0));
            }
            if !check_final || is_final {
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
        if now >= STRATEGY_MIN_END_TURN
            && (!require_defenses || defenses > 0)
            && saw_final
            && (!require_later_and_eta || (saw_later_purchase && saw_operation_turns_to_complete))
        {
            break;
        }
    }
    MapStrategyLog {
        asked,
        victory,
        captures,
        defenses,
        production,
        saw_final,
        saw_later_purchase,
        saw_operation_turns_to_complete,
    }
}

static MAP_1_STRATEGY: std::sync::LazyLock<MapStrategyLog> =
    std::sync::LazyLock::new(|| collect_strategy_log("map_1", true, AiVersion::V1, true, false));
static MAP_3_STRATEGY: std::sync::LazyLock<MapStrategyLog> =
    std::sync::LazyLock::new(|| collect_strategy_log("map_3", false, AiVersion::V4, false, true));
/// 標準マップ代表は map_6（21 行・接敵が遅い）の代わりに advisor_detail でも使う map_52（18 行）を採用する。
/// 防衛対象は接敵までターンがかかるため専用テストで局面を直接構築して検証する。
static MAP_52_STRATEGY: std::sync::LazyLock<MapStrategyLog> =
    std::sync::LazyLock::new(|| collect_strategy_log("map_52", false, AiVersion::V1, false, false));

/// 標準・小規模・島マップのどれでも、勝ち筋、取る拠点、守る拠点、生産の計画が返る。
#[test]
fn every_kind_of_map_has_a_strategy() {
    std::thread::scope(|scope| {
        for (map, log, require_defenses) in [
            ("map_52", &MAP_52_STRATEGY, false),
            ("map_1", &MAP_1_STRATEGY, true),
            // 敵の占領役が来ていない島マップでは、守る拠点は挙がらない
            ("map_3", &MAP_3_STRATEGY, false),
        ] {
            scope.spawn(move || {
                let log = &**log;
                assert_eq!((log.victory, log.captures), (log.asked, log.asked), "{map}");
                assert!(log.saw_final, "{map}: Final 時点の戦略を観測していない");
                assert!(
                    log.production * 10 >= log.asked * 9 && (!require_defenses || log.defenses > 0),
                    "{map}: defenses={} production={} asked={}",
                    log.defenses,
                    log.production,
                    log.asked
                );
            });
        }
    });
}

/// 標準マップ（map_52）で自軍拠点が脅かされている局面を直接構築し、防衛計画が返ることを確かめる。
#[test]
fn standard_map_lists_defenses_when_an_owned_property_is_threatened() {
    let mut game = session("map_52", 1, AiVersion::V4, AiVersion::V1);
    let world = game.world_mut();
    let capital = world
        .iter_entities()
        .find_map(|e| {
            let property = e.get::<Property>()?;
            (property.owner_id == Some(P1) && property.terrain == Terrain::Capital)
                .then_some(())
                .and_then(|()| e.get::<GridPosition>().copied())
        })
        .expect("P1 の首都がない");
    let map = world.resource::<engine::resources::Map>();
    let threatened = world
        .iter_entities()
        .filter_map(|e| {
            let property = e.get::<Property>()?;
            (property.owner_id == Some(P1)
                && matches!(property.terrain, Terrain::City | Terrain::Factory))
            .then_some(())
            .and_then(|()| e.get::<GridPosition>().copied())
        })
        .min_by_key(|at| (map.distance(capital.x, capital.y, at.x, at.y), at.y, at.x))
        .expect("P1 の都市または工場がない");
    let tank_pos = map
        .get_adjacent(threatened.x, threatened.y)
        .into_iter()
        .find(|&(x, y)| {
            (x, y) != (threatened.x, threatened.y)
                && map.get_terrain(x, y).is_some_and(|t| {
                    matches!(
                        t,
                        Terrain::Plains
                            | Terrain::Road
                            | Terrain::Forest
                            | Terrain::City
                            | Terrain::Factory
                    )
                })
        })
        .expect("隣接する陸地マスがない");
    unit_of(world, 2, (threatened.x, threatened.y), UnitType::Infantry);
    unit_of(world, 1, tank_pos, UnitType::Tank);

    let save = engine::serialize::export_save_data(world, "map_52").expect("書き出しに失敗");
    let master = engine::resources::master_data::MasterDataRegistry::load()
        .expect("マスターデータの読み込みに失敗");
    let mut game = GameSession::from_save(&save, &master).expect("読み込みに失敗");

    let strategy = check(&mut game);
    assert!(
        strategy.hold_line.value().is_none(),
        "標準マップの経路であること"
    );
    let defenses = strategy
        .defenses
        .value()
        .expect("自軍拠点が脅かされていれば防衛対象が返る");
    assert!(
        defenses.iter().any(|d| d.at == threatened.into()),
        "脅かされた拠点が defenses に含まれる: {defenses:?}"
    );
}

/// マップを埋め尽くさないように、V4 が部隊を向かわせている中から特に重要な拠点だけを挙げ、
/// 取る（取られる）と何が変わるかを必ず添える。
#[test]
fn only_a_few_important_properties_are_listed_with_their_stakes() {
    let mut game = session("map_42", 2, AiVersion::V4, AiVersion::V4);
    let (mut captures, mut defenses) = (0, 0);
    for turn in 3..=5 {
        advance_to(&mut game, turn);
        let strategy = check(&mut game);
        let enemies: BTreeMap<_, _> = game
            .world()
            .iter_entities()
            .filter(|e| {
                e.get::<Faction>().is_some_and(|f| f.0 != P1) && !e.contains::<Transporting>()
            })
            .filter_map(|e| Some((*e.get::<GridPosition>()?, e.get::<UnitStats>()?.unit_type)))
            .map(|(at, kind)| ((at.x, at.y), kind))
            .collect();
        let taking = strategy.captures.value().map_or(&[][..], Vec::as_slice);
        assert!(taking.len() <= 3, "{taking:?}");
        for target in taking {
            // 敵が乗っていても重要なら挙げ、先に倒す相手を伝える
            let defender = enemies.get(&(target.at.x, target.at.y));
            let held_by = target.held_by.as_ref().map(|unit| &unit.unit_type.0);
            assert_eq!(held_by, defender, "{target:?}");
        }
        let holding = strategy.defenses.value().map_or(&[][..], Vec::as_slice);
        assert!(holding.len() <= 3, "{holding:?}");
        assert!(holding.iter().all(|t| t.attackers > 0));
        // 収入の増減や首都の勝ち負けのように、ルールから分かることは理由に書かない
        let reasons = taking.iter().flat_map(|t| &t.reasons);
        for reason in reasons.chain(holding.iter().flat_map(|t| &t.reasons)) {
            assert!(
                !["収入", "勝ち", "負け"]
                    .iter()
                    .any(|word| reason.contains(word)),
                "{reason}"
            );
        }
        captures += taking.len();
        defenses += holding.len();
    }
    assert!(captures > 0 && defenses > 0, "{captures} {defenses}");
}

/// 収入が同じでも、作れる部隊が増える拠点を先に挙げ、増えるものを理由に書く。
#[test]
fn properties_that_unlock_new_units_come_first() {
    let (mut world, _) = flat_board();
    for (x, y, terrain, owner, points) in [
        (1, 1, Terrain::Capital, Some(P1), 400),
        (11, 11, Terrain::Capital, Some(P2), 400),
        (3, 2, Terrain::Airport, None, 300),
        (6, 5, Terrain::Airport, None, 300),
        (5, 1, Terrain::City, None, 200),
    ] {
        world.spawn((GridPosition { x, y }, Property::new(terrain, owner, points)));
    }
    for at in [(2, 2), (5, 4), (4, 1)] {
        unit_of(&mut world, 1, at, UnitType::Infantry);
    }
    let strategy = check(&mut session_of(&mut world));
    let captures = strategy.captures.value().expect("取る拠点がない");
    let first = &captures[0];
    assert_eq!(first.at, Cell { x: 3, y: 2 }, "{captures:#?}");
    let reasons = first.reasons.join("・");
    assert!(reasons.contains("航空機を作れるようになる"), "{reasons}");
    let far = captures.iter().find(|t| t.at == Cell { x: 6, y: 5 });
    if let Some(far) = far {
        // 首都から離れた空港では部隊を作れないので、書くことがない
        assert!(far.reasons.is_empty(), "{far:?}");
    }
}

/// 敵が乗っている拠点も、重要なら外さない。敵に取らせない価値も数える。
#[test]
fn an_important_property_is_listed_even_if_an_enemy_holds_it() {
    let (mut world, _) = flat_board();
    for (x, y, terrain, owner, points) in [
        (0, 0, Terrain::Capital, Some(P1), 400),
        (9, 5, Terrain::Capital, Some(P2), 400),
        (7, 5, Terrain::Airport, None, 300),
        (4, 1, Terrain::City, None, 200),
    ] {
        world.spawn((GridPosition { x, y }, Property::new(terrain, owner, points)));
    }
    unit_of(&mut world, 1, (4, 0), UnitType::Infantry);
    unit_of(&mut world, 1, (5, 5), UnitType::Infantry);
    unit_of(&mut world, 2, (7, 5), UnitType::Infantry);
    let strategy = check(&mut session_of(&mut world));
    let captures = strategy.captures.value().expect("取る拠点がない");
    let airport = captures.iter().find(|t| t.at == Cell { x: 7, y: 5 });
    let airport = airport.unwrap_or_else(|| panic!("空港がない: {captures:#?}"));
    assert_eq!(
        airport.held_by.as_ref().unwrap().unit_type.0,
        UnitType::Infantry
    );
    let first = &airport.reasons[0];
    assert!(first.contains("敵に航空機を作らせない"), "{first}");
}

/// 敵の占領役が何体いても、道をふさがれている拠点は守る拠点に挙げない。
#[test]
fn a_property_behind_a_closed_road_is_not_threatened() {
    let threatened = |blocked: bool| {
        let (mut world, _) = flat_board();
        // 縦の海で左右を分け、(6,5) だけを通れるようにする
        for y in (0..12).filter(|y| *y != 5) {
            let mut map = world.resource_mut::<engine::resources::Map>();
            map.set_terrain(6, y, Terrain::Sea).unwrap();
        }
        for (x, y, terrain, owner) in [
            (0, 0, Terrain::Capital, Some(P1)),
            (11, 11, Terrain::Capital, Some(P2)),
            (4, 5, Terrain::City, Some(P1)),
        ] {
            let points = if terrain == Terrain::Capital {
                400
            } else {
                200
            };
            world.spawn((GridPosition { x, y }, Property::new(terrain, owner, points)));
        }
        unit_of(&mut world, 2, (8, 5), UnitType::Infantry);
        if blocked {
            unit_of(&mut world, 1, (6, 5), UnitType::Tank);
        }
        let strategy = check(&mut session_of(&mut world));
        let defenses = strategy.defenses.value().cloned().unwrap_or_default();
        defenses.iter().any(|t| t.at == Cell { x: 4, y: 5 })
    };
    assert!(threatened(false));
    assert!(!threatened(true));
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

    let everything: Vec<_> = strategy.captures.value().into_iter().flatten().collect();
    let city = everything
        .iter()
        .find(|target| target.at == Cell { x: 4, y: 2 })
        .expect("中立の都市がない");
    // 2 マス先なので今の手番に占領を始め、次の手番に終える
    assert_eq!(city.own.unwrap().turns, 2);
    assert_eq!(city.own.unwrap().unit, unit_at(&game, (2, 2)));
    let threatened: Vec<_> = strategy.defenses.value().into_iter().flatten().collect();
    let city = threatened
        .iter()
        .find(|target| target.at == Cell { x: 1, y: 6 })
        .expect("占領されそうな都市がない");
    assert_eq!(city.enemy.turns, 2);
    assert_eq!(city.enemy.unit, unit_at(&game, (1, 6)));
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
    let mut game = session("map_3", 1, AiVersion::V4, AiVersion::V1);
    let mut changed = 0;
    for (now, known) in CHANGES_CHECK_TURNS {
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
    assert!(MAP_3_STRATEGY.saw_operation_turns_to_complete);
}

/// 手番開始時・1体行動後・最初の生産提案時の3点で戦略を聞いても、盤面と両軍の手が変わらない。
#[test]
fn asking_for_the_strategy_changes_nothing() {
    std::thread::scope(|scope| {
        for &(map, turns) in &INVARIANCE_MAPS {
            scope.spawn(move || {
                let (quiet, asked) = std::thread::scope(|inner| {
                    let quiet_handle =
                        inner.spawn(|| play(&mut v4_game(map, 1), turns, follow_proposal));
                    let asked_handle = inner.spawn(|| {
                        let mut last_turn = 0;
                        let mut moved_in_turn = 0usize;
                        let mut asked_start = false;
                        let mut asked_mid = false;
                        let mut asked_final = false;
                        play(&mut v4_game(map, 1), turns, |game| {
                            let now = turn(game);
                            if now != last_turn {
                                last_turn = now;
                                moved_in_turn = 0;
                                asked_start = false;
                                asked_mid = false;
                                asked_final = false;
                            }
                            let is_produce = matches!(propose(game), ProposedMove::Produce { .. });
                            let should_ask = if !asked_start {
                                asked_start = true;
                                true
                            } else if !is_produce && moved_in_turn == 1 && !asked_mid {
                                asked_mid = true;
                                true
                            } else if is_produce && !asked_final {
                                asked_final = true;
                                true
                            } else {
                                false
                            };
                            if should_ask {
                                let before = board(game.world());
                                ask(game).expect("戦略がない");
                                assert_eq!(board(game.world()), before);
                            }
                            if !is_produce {
                                moved_in_turn += 1;
                            }
                            follow_proposal(game)
                        })
                    });
                    (quiet_handle.join().unwrap(), asked_handle.join().unwrap())
                });
                assert_eq!(asked.p1, quiet.p1, "{map}");
                assert_eq!(asked.p2, quiet.p2, "{map}");
            });
        }
    });
}

/// 自分で 1 つ買った後の見込みは、使った施設を除き、残りの資金に収まる。
#[test]
fn purchases_after_a_manual_purchase_use_the_rest() {
    let mut game = session("map_1", 1, AiVersion::V4, AiVersion::V1);
    advance_to(&mut game, MANUAL_PURCHASE_CHECK_TURN);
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
    assert!(MAP_3_STRATEGY.saw_later_purchase, "map_3");
    assert!(!MAP_1_STRATEGY.saw_later_purchase, "map_1");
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

/// 進路全体の不足と、橋に実際にいる部隊数を混同しない。
#[test]
fn route_advice_uses_both_bridges_and_current_forces() {
    let master = engine::resources::master_data::MasterDataRegistry::load().unwrap();
    for save in [
        include_str!(
            "../../../docs/07-project-management/plans/advisor-sidebar-34/scenes/map20-turn4.sav"
        ),
        include_str!(
            "../../../docs/07-project-management/plans/advisor-sidebar-34/scenes/map20-turn8.sav"
        ),
    ] {
        let mut game = GameSession::from_save(save.trim(), &master).unwrap();
        let strategy = ask(&mut game).unwrap();
        let routes = &strategy.routes;
        assert_eq!(routes.len(), 2);
        assert_eq!(routes[0].at, Cell { x: 18, y: 6 });
        assert_eq!(routes[1].at, Cell { x: 8, y: 18 });
        for route in routes {
            assert_eq!(route.landmark, "橋");
            assert_eq!(route.radius, 3);
        }
        assert_eq!(routes[0].enemy_units, 0);
        assert!(routes[0].highest_demand);
        assert!(routes[0].reinforce_for.is_none());
        assert!(routes[1].short_of_force && routes[1].best_capture_opportunity);
        assert_eq!(routes[1].own_units, 0);
        assert_eq!(routes[0].local_balance, "自軍優勢");
        if game.world().resource::<MatchState>().current_turn_number.0 == 8 {
            assert_eq!((routes[0].own_units, routes[1].enemy_units), (14, 11));
            assert_eq!(routes[1].reinforce_for, Some("自軍側で敵の進出を止める"));
            assert_eq!(routes[1].local_balance, "敵軍優勢");
        } else {
            assert_eq!((routes[0].own_units, routes[1].enemy_units), (5, 0));
            assert_eq!(
                routes[1].reinforce_for,
                Some("手薄な進路に増援し、拠点攻略に備える")
            );
        }
        assert_eq!(ask(&mut game).unwrap().routes, *routes);
    }
}

#[test]
fn route_advice_does_not_invent_a_second_front() {
    let mut game = v4_game("map_1", 1);
    assert!(ask(&mut game).unwrap().routes.is_empty());
    let mut mountains = v4_game("map_6", 1);
    let routes = ask(&mut mountains).unwrap().routes;
    assert_eq!(routes.len(), 2);
    assert!(routes.iter().all(|route| route.landmark == "進路の要所"));
}

/// 攻める場所を試す、首都だけを置いた平地。
fn attack_board() -> World {
    let (mut world, _) = flat_board();
    for (x, y, owner) in [(0, 0, P1), (11, 11, P2)] {
        let capital = Property::new(Terrain::Capital, Some(owner), 400);
        world.spawn((GridPosition { x, y }, capital));
    }
    world
}

/// 攻撃が届く敵のうち、いちばん減らせる所を 1 か所だけ答える。
#[test]
fn the_place_to_attack_is_where_most_damage_is_done() {
    let mut world = attack_board();
    world.spawn((
        GridPosition { x: 8, y: 3 },
        Property::new(Terrain::City, Some(P2), 200),
    ));
    // 右上では戦車 2 両が自走砲に、左下では歩兵 1 部隊が歩兵に届く
    unit_of(&mut world, 1, (5, 1), UnitType::Tank);
    unit_of(&mut world, 1, (5, 3), UnitType::Tank);
    unit_of(&mut world, 2, (8, 2), UnitType::Artillery);
    unit_of(&mut world, 1, (1, 9), UnitType::Infantry);
    unit_of(&mut world, 2, (3, 9), UnitType::Infantry);
    let mut game = session_of(&mut world);
    let strategy = check(&mut game);
    let plan = strategy.attack.strike().expect("攻める場所がない");
    assert_eq!(plan.at, Cell { x: 8, y: 2 });
    let landmark = plan.landmark.expect("目印の拠点がない");
    assert_eq!(
        (landmark.at, landmark.terrain),
        (Cell { x: 8, y: 3 }, "都市")
    );
    assert_eq!(plan.prize.as_ref().unwrap().at, Cell { x: 8, y: 3 });
    let target = unit_at(&game, (8, 2));
    assert!(plan.targets.iter().any(|t| t.unit == target));
    assert!(plan.strikes.iter().all(|strike| strike.target == target));
    assert!(plan.dealt > 0 && plan.enemy > 0);
}

/// 戦車 2 両で攻撃できる位置に、敵の戦車を 1 両置く。戻り値は、自軍の後の戦車と敵の戦車。
fn two_tanks_on_one(world: &mut World) -> (Entity, Entity) {
    unit_of(world, 1, (5, 1), UnitType::Tank);
    let second = unit_of(world, 1, (5, 3), UnitType::Tank);
    (second, unit_of(world, 2, (8, 2), UnitType::Tank))
}

/// 平地で隣り合う戦車どうしの、ダメージの期待値。ゲームの計算に乱数の期待値の 5 を足す。
/// 撃てる武器がなければ 0。
fn tank_hit(world: &World, hp: u32, (ammo1, ammo2): (u32, u32), counter: bool) -> u32 {
    let master = world.resource::<MasterDataRegistry>();
    let stats = tank_stats(world);
    combat::get_detailed_expected_damage(
        &stats,
        hp,
        (ammo1, ammo2),
        &stats,
        master.get_terrain_defense_bonus(Terrain::Plains),
        1,
        master,
        world.resource::<DamageChart>(),
        counter,
    )
    .map_or(0, |(damage, _)| damage + 5)
}

fn tank_stats(world: &World) -> UnitStats {
    world
        .resource::<MasterDataRegistry>()
        .create_unit_stats(&UnitName(UnitType::Tank.as_str().to_owned()))
        .unwrap()
}

/// 先に削った敵の反撃は、敵の残り HP で計算し直してから、受ける部隊の HP で頭打ちにする。
/// 傷ついた部隊は、敵を半分まで削った後でも、反撃で全滅しうる。
#[test]
fn a_damaged_attacker_can_still_lose_everything_to_a_weakened_target() {
    const LEFT: u32 = 10;
    let mut world = attack_board();
    let (damaged, _) = two_tanks_on_one(&mut world);
    world.get_mut::<Health>(damaged).unwrap().current = LEFT;

    let stats = tank_stats(&world);
    let full = (stats.max_ammo1, stats.max_ammo2);
    let left = 100 - tank_hit(&world, 100, full, false);
    assert!(
        left > 0 && tank_hit(&world, left, full, true) >= LEFT,
        "敵の残り HP {left}"
    );
    let expected = stats.cost * tank_hit(&world, 100, full, true) / 100 + stats.cost * LEFT / 100;

    let strategy = check(&mut session_of(&mut world));
    let plan = strategy.attack.strike().expect("攻める場所がない");
    assert_eq!(plan.strikes.len(), 2, "{plan:?}");
    assert_eq!(plan.received, expected, "{plan:?}");
}

/// 反撃のたびに敵の弾は減る。主武器の弾が切れたら副武器で、それもなければ反撃できない。
#[test]
fn a_target_that_runs_out_of_ammo_stops_striking_back() {
    let mut received = Vec::new();
    for ammo2 in [0, 1] {
        let mut world = attack_board();
        let (_, target) = two_tanks_on_one(&mut world);
        let mut ammo = world.get_mut::<Ammo>(target).unwrap();
        (ammo.ammo1, ammo.ammo2) = (1, ammo2);

        let stats = tank_stats(&world);
        let full = (stats.max_ammo1, stats.max_ammo2);
        let left = 100 - tank_hit(&world, 100, full, false);
        let first = tank_hit(&world, 100, (1, ammo2), true);
        let second = tank_hit(&world, left, (0, ammo2), true);
        assert!(first > 0 && second < tank_hit(&world, left, (1, ammo2), true));

        let strategy = check(&mut session_of(&mut world));
        let plan = strategy.attack.strike().expect("攻める場所がない");
        assert_eq!(plan.strikes.len(), 2, "{plan:?}");
        assert_eq!(
            plan.received,
            stats.cost * first / 100 + stats.cost * second / 100,
            "副武器の残弾 {ammo2}: {plan:?}"
        );
        received.push(second);
    }
    assert!(received[0] == 0 && received[1] > 0, "{received:?}");
}

/// 挙げた攻撃は、どれもそのまま実行できる。
#[test]
fn every_listed_strike_is_legal() {
    for map in ["map_1", "map_42"] {
        let mut game = v4_game(map, 1);
        advance_to(&mut game, 6);
        let strategy = ask(&mut game).unwrap();
        let plan = strategy.attack.strike().expect("攻める場所がない").clone();
        let mut units = BTreeSet::new();
        let mut cells = BTreeSet::new();
        for strike in &plan.strikes {
            let mv = ProposedMove::Attack {
                unit: strike.unit,
                to: strike.to,
                target: strike.target,
            };
            validate(game.world_mut(), &mv).unwrap_or_else(|e| panic!("{map}: {mv:?}: {e}"));
            // 1 部隊は 1 回だけ攻撃し、同じマスには 1 部隊しか止まらない
            assert!(units.insert(strike.unit.0));
            assert!(cells.insert((strike.to.x, strike.to.y)));
        }
    }
}

/// 攻撃が届く敵がいなければ次に向かう拠点を、動ける部隊がいなければ終わったことを答える。
#[test]
fn without_a_reachable_enemy_the_next_base_is_shown() {
    let board = |city: bool, acted: bool| {
        let mut world = attack_board();
        if city {
            world.spawn((
                GridPosition { x: 4, y: 2 },
                Property::new(Terrain::City, None, 200),
            ));
        }
        let infantry = unit_of(&mut world, 1, (1, 1), UnitType::Infantry);
        unit_of(&mut world, 2, (10, 10), UnitType::Infantry);
        world.get_mut::<ActionCompleted>(infantry).unwrap().0 = acted;
        let strategy = check(&mut session_of(&mut world));
        // 敵の首都は取れば勝ちだと誰でも知っているので、取る拠点の一覧にも挙げない
        let enemy_capital = Cell { x: 11, y: 11 };
        let captures = strategy.captures.value().map_or(&[][..], Vec::as_slice);
        assert!(
            captures.iter().all(|t| t.at != enemy_capital),
            "{captures:?}"
        );
        strategy.attack
    };
    let AttackAdvice::Advance { value: Some(next) } = board(true, false) else {
        panic!("次に向かう拠点がない");
    };
    assert_eq!(next.at, Cell { x: 4, y: 2 });
    // 残りが敵の首都だけなら、無理に首都を勧めない
    let nowhere = AttackAdvice::Advance { value: None };
    assert_eq!(board(false, false), nowhere);
    assert_eq!(board(true, true), AttackAdvice::Done);
}
