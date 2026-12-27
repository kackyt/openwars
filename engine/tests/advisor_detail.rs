//! 詳しい理由（比べた手と決め手）の検証。

#[path = "support/advisor_game.rs"]
mod advisor_game;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use advisor_game::{active, follow_proposal, play, session};
use engine::advisor::moves::ProposedMove;
use engine::advisor::{ComparedOption, DecidedBy, DetailReason, Proposal};
use engine::ai::ai_version::AiVersion;
use engine::components::PlayerId;
use engine::resources::MatchState;
use engine::session::GameSession;

fn propose(game: &mut GameSession) -> Proposal {
    let (real, advisor) = game.advisor_mut();
    advisor.propose(real).unwrap().clone()
}

/// 手を決めた層ごとの件数。
#[derive(Default, Clone, Copy)]
struct Count {
    total: usize,
    with_detail: usize,
    rules: usize,
    ties: usize,
    only: usize,
}

/// 詳しい理由の付き方の集計。
#[derive(Default)]
struct Coverage {
    layers: BTreeMap<String, Count>,
    relations: BTreeSet<&'static str>,
    /// 不足を示した役割
    needs: BTreeSet<&'static str>,
    /// 決め手になった規則
    rules: BTreeSet<&'static str>,
}

impl Coverage {
    fn count(&self, layer: &str) -> Count {
        self.layers.get(layer).copied().unwrap_or_default()
    }

    /// その層で決めた手が 1 つ以上あり、すべてに詳しい理由が付いたことを確かめる。
    fn assert_complete(&self, layer: &str) {
        let count = self.count(layer);
        assert!(count.total > 0, "{layer} の手がない");
        assert_eq!(count.with_detail, count.total, "{layer}");
    }

    fn add(&mut self, proposal: &Proposal) {
        let reason = &proposal.reason;
        let layer = serde_json::to_value(reason.layer).unwrap();
        let count = self
            .layers
            .entry(layer.as_str().unwrap().to_owned())
            .or_default();
        count.total += 1;
        assert_eq!(reason.detail_recorded, reason.detail.is_some());
        assert_eq!(
            reason.detail_summary == "詳しい理由の記録なし",
            !reason.detail_recorded
        );
        let Some(detail) = &reason.detail else {
            return;
        };
        count.with_detail += 1;
        match detail.decided_by {
            DecidedBy::Rule { rule } => {
                count.rules += 1;
                self.rules.insert(rule);
            }
            DecidedBy::Tie { .. } => count.ties += 1,
            DecidedBy::OnlyOption => count.only += 1,
            DecidedBy::Key { .. } => {}
        }
        self.relations
            .extend(detail.options.iter().map(|option| option.relation));
        self.needs.extend(detail.need.iter().map(|need| need.role));
        assert_consistent(proposal, detail);
    }
}

/// 比較の記録が、V4 が実際に選んだ手と食い違わないことを確かめる。
fn assert_consistent(proposal: &Proposal, detail: &DetailReason) {
    let (first, others) = detail.options.split_first().unwrap();
    assert_eq!(first.relation, "first");
    // 規則で決まった手でなければ、比較で 1 位の手を選んでいる
    if !matches!(detail.decided_by, DecidedBy::Rule { .. }) {
        assert_eq!(first.mv.as_ref(), Some(&proposal.mv), "{detail:#?}");
    }
    for other in others {
        assert!(!loses_to(first, other), "{detail:#?}");
        // 2 体の組は、削る手が同じでも仕上げる手が違えば別の案
        assert_ne!(
            (&other.mv, &other.follow_up),
            (&first.mv, &first.follow_up),
            "{detail:#?}"
        );
    }
    // 決め手の値は、次点と違って読める
    if let DecidedBy::Key { name, .. } = detail.decided_by {
        let shown = |option: &ComparedOption| {
            let key = option.keys.iter().find(|key| key.name == name);
            key.map(|key| (key.text, key.text.is_none().then_some(key.value)))
        };
        assert!(
            others.iter().any(|other| shown(other) != shown(first)),
            "{detail:#?}"
        );
    }
    for option in &detail.options {
        assert!(!option.label.is_empty());
        // 決め手は値の名前で示すので、同じ名前の値を並べない
        let names: BTreeSet<_> = option.keys.iter().map(|key| key.name).collect();
        assert_eq!(names.len(), option.keys.len(), "{option:#?}");
        // 「届かない」などの印の値を、数のまま見せない
        assert!(
            option
                .keys
                .iter()
                .all(|key| key.text.is_some() || key.value.abs() < 1e9),
            "{option:#?}"
        );
        // 内訳があれば、比べた値のどれかと合計が一致する
        let total: i64 = option.parts.iter().map(|part| i64::from(part.value)).sum();
        assert!(
            option.parts.is_empty() || option.keys.iter().any(|key| key.value == total as f64),
            "内訳の合計 {total}: {option:#?}"
        );
    }
}

/// V4 が比べた順に見て、`a` が `b` に負けるか。
fn loses_to(a: &ComparedOption, b: &ComparedOption) -> bool {
    a.keys
        .iter()
        .zip(&b.keys)
        .find(|(a, b)| a.value != b.value)
        .is_some_and(|(a, b)| (a.value < b.value) == (a.better == "higher"))
}

/// 指定ターン上限まで P1 の提案どおりに打ち、条件 `done` が満たされた手番の終わりで打ち切る。
fn check_until(
    map: &str,
    p2: AiVersion,
    max_turns: u32,
    mut done: impl FnMut(&Coverage) -> bool,
) -> Coverage {
    let mut coverage = Coverage::default();
    let mut game = session(map, 1, AiVersion::V4, p2);
    loop {
        let state = game.world().resource::<MatchState>();
        if state.current_turn_number.0 > max_turns || state.game_over.is_some() {
            break;
        }
        if active(&game) != PlayerId(1) {
            game.step_ai();
            continue;
        }
        let current_turn = state.current_turn_number.0;
        while active(&game) == PlayerId(1) {
            if game.world().resource::<MatchState>().game_over.is_some() {
                break;
            }
            coverage.add(&propose(&mut game));
            follow_proposal(&mut game);
        }
        assert!(game.world().resource::<MatchState>().current_turn_number.0 >= current_turn);
        if done(&coverage) {
            break;
        }
    }
    coverage
}

fn check_seed(map: &str, seed: u64, turns: u32) -> Coverage {
    let mut coverage = Coverage::default();
    let mut game = session(map, seed, AiVersion::V4, AiVersion::V4);
    play(&mut game, turns, |game| {
        coverage.add(&propose(game));
        follow_proposal(game)
    });
    coverage
}

fn has_layer(coverage: &Coverage, layer: &str) -> bool {
    coverage.count(layer).total > 0
}

const MAX_DETAIL_TURNS: u32 = 8;

/// 小規模マップの対局。射撃・撃破・占領計画・分隊の手がそろう。
static SMALL: LazyLock<Coverage> = LazyLock::new(|| {
    check_until("map_1", AiVersion::V4, MAX_DETAIL_TURNS, |coverage| {
        has_layer(coverage, "squad_action")
            && coverage.count("squad_action").rules > 0
            && has_layer(coverage, "softening")
            && has_layer(coverage, "capture_plan")
            && has_layer(coverage, "sure_kill")
            && has_layer(coverage, "sure_kill_finish")
            && has_layer(coverage, "production")
            && coverage.relations.contains("other_type")
            && coverage.relations.contains("other_site")
            && coverage.needs.contains("歩兵")
            && coverage.needs.iter().any(|need| need.starts_with("占領"))
    })
});
/// 小規模マップの対局。守る線への入線が多い。
static HELD_LINE: LazyLock<Coverage> = LazyLock::new(|| {
    check_until("map_13", AiVersion::V1, MAX_DETAIL_TURNS, |coverage| {
        has_layer(coverage, "line_entry") && has_layer(coverage, "capture_plan")
    })
});
/// 標準マップの対局。間接部隊の先撃ちと、作戦の購入が多い。
static STANDARD: LazyLock<Coverage> = LazyLock::new(|| {
    check_until("map_52", AiVersion::V1, MAX_DETAIL_TURNS, |coverage| {
        has_layer(coverage, "tactics")
            && coverage.relations.contains("same_unit")
            && coverage.relations.contains("other_unit")
            && has_layer(coverage, "indirect_first")
            && has_layer(coverage, "production")
            && coverage.relations.contains("without_it")
    })
});

#[test]
fn standard_tactics_compare_the_same_unit_and_another_unit() {
    let coverage = &*STANDARD;
    coverage.assert_complete("tactics");
    assert!(coverage.relations.contains("same_unit"));
    assert!(coverage.relations.contains("other_unit"));
}

#[test]
fn small_map_squads_compare_their_moves() {
    let coverage = &*SMALL;
    coverage.assert_complete("squad_action");
    assert!(
        coverage.count("squad_action").rules > 0,
        "規則で上書きされた手がない"
    );
}

#[test]
fn indirect_shots_compare_targets() {
    SMALL.assert_complete("softening");
    STANDARD.assert_complete("indirect_first");
}

#[test]
fn capture_plans_and_kills_compare_assignments() {
    for layer in ["capture_plan", "sure_kill", "sure_kill_finish"] {
        SMALL.assert_complete(layer);
    }
}

#[test]
fn held_line_entries_compare_assignments() {
    HELD_LINE.assert_complete("line_entry");
    HELD_LINE.assert_complete("capture_plan");
}

#[test]
fn small_map_purchases_compare_types_and_sites() {
    SMALL.assert_complete("production");
    assert!(SMALL.relations.contains("other_type"));
    assert!(SMALL.relations.contains("other_site"));
    assert!(SMALL.needs.contains("歩兵"), "{:?}", SMALL.needs);
    assert!(
        SMALL.needs.iter().any(|need| need.starts_with("占領")),
        "{:?}",
        SMALL.needs
    );
}

/// P1 の提案どおりに打ち、`turn` ターン目以降で最初に購入を提案するところまで進める。
fn until_purchase(map: &str, turn: u32) -> (GameSession, Proposal) {
    let mut game = session(map, 1, AiVersion::V4, AiVersion::V1);
    loop {
        if active(&game) != PlayerId(1) {
            game.step_ai();
            continue;
        }
        let proposal = propose(&mut game);
        let now = game.world().resource::<MatchState>().current_turn_number.0;
        if now >= turn && matches!(proposal.mv, ProposedMove::Produce { .. }) {
            return (game, proposal);
        }
        follow_proposal(&mut game);
    }
}

/// 購入は手番の最初にまとめて計画されるが、列から出た 2 件目以降にも比較が付く。
#[test]
fn the_second_purchase_of_a_turn_keeps_its_reason() {
    let (mut game, first) = until_purchase("map_1", 1);
    follow_proposal(&mut game);
    let second = propose(&mut game);
    assert!(matches!(second.mv, ProposedMove::Produce { .. }));
    assert_ne!(first.mv, second.mv);
    for proposal in [first, second] {
        assert_consistent(&proposal, proposal.reason.detail.as_ref().unwrap());
    }
}

/// `turn` ターン目以降の最初の購入の提案を断り、同じ施設で別の兵種を買う。その手番の残りの提案を集める。
fn after_refusing_a_purchase(map: &str, turn: u32) -> Coverage {
    let (mut game, refused) = until_purchase(map, turn);
    let (real, advisor) = game.advisor_mut();
    let own = advisor
        .candidates(real, 10)
        .unwrap()
        .into_iter()
        .map(|candidate| candidate.mv)
        .find(|mv| match (mv, &refused.mv) {
            (
                ProposedMove::Produce { site, unit_type },
                ProposedMove::Produce {
                    site: planned,
                    unit_type: refused,
                },
            ) => site == planned && unit_type != refused,
            _ => false,
        })
        .expect("同じ施設で買える別の兵種がない");
    game.submit(&own.to_commands(PlayerId(1)));
    let mut coverage = Coverage::default();
    while active(&game) == PlayerId(1) {
        coverage.add(&propose(&mut game));
        follow_proposal(&mut game);
    }
    coverage.assert_complete("production");
    coverage
}

/// 提案と違う兵種を自分で買うと、残りの購入は計画し直され、その計画の比較が付く。
#[test]
fn purchases_after_a_manual_one_explain_the_rebuilt_plan() {
    after_refusing_a_purchase("map_1", 3);
}

/// 1 ターン目に立てた計画の続きを、前の手番の計画とは言わない。
#[test]
fn a_plan_of_this_turn_is_not_called_an_earlier_one() {
    let rules = after_refusing_a_purchase("map_28", 1).rules;
    assert!(
        rules.iter().any(|rule| rule.contains("計画の続き")),
        "{rules:?}"
    );
    assert!(
        !rules.iter().any(|rule| rule.contains("前の手番")),
        "{rules:?}"
    );
}

/// 標準マップの主力の購入は、その購入を含まない編成案の最良と比べる。
#[test]
fn standard_purchases_compare_force_packages() {
    STANDARD.assert_complete("production");
    assert!(STANDARD.relations.contains("without_it"));
}

/// 購入の経路が違うどのマップでも、すべての購入に詳しい理由が付く。
#[test]
fn every_purchase_has_a_detail_on_every_kind_of_map() {
    let has_rule =
        |rule: &str, coverage: &Coverage| coverage.rules.iter().any(|text| text.contains(rule));
    let seen = |rule: &str, coverage: &Coverage| {
        assert!(has_rule(rule, coverage), "{rule}: {:?}", coverage.rules);
    };
    std::thread::scope(|scope| {
        // 前線の編成
        scope.spawn(|| {
            check_until("map_20", AiVersion::V1, 6, |c| has_layer(c, "production"))
                .assert_complete("production");
        });
        // 島の作戦
        scope.spawn(|| {
            let islands = check_until("map_3", AiVersion::V1, 6, |c| {
                has_layer(c, "production") && c.needs.contains("歩兵の輸送")
            });
            islands.assert_complete("production");
            assert!(islands.needs.contains("歩兵の輸送"), "{:?}", islands.needs);
        });
        // 空輸
        scope.spawn(|| {
            let airlift = check_until("map_4", AiVersion::V1, 4, |c| {
                has_layer(c, "production") && c.needs.iter().any(|need| need.contains("空輸"))
            });
            airlift.assert_complete("production");
            assert!(
                airlift.needs.iter().any(|need| need.contains("空輸")),
                "{:?}",
                airlift.needs
            );
        });
        // 一本橋
        scope.spawn(|| {
            let bridge = check_until("map_5", AiVersion::V1, 6, |c| {
                has_layer(c, "production") && has_rule("橋を突破する", c)
            });
            bridge.assert_complete("production");
            seen("橋を突破する", &bridge);
        });
        // 撃ち合い
        scope.spawn(|| {
            let duel = check_until("map_29", AiVersion::V1, 8, |c| {
                has_layer(c, "production") && has_rule("対岸と撃ち合う", c)
            });
            duel.assert_complete("production");
            seen("対岸と撃ち合う", &duel);
        });
    });
}

/// 候補を比べる層。ほかの層の手には、詳しい理由が付かない。
const COMPARING_LAYERS: [&str; 10] = [
    "tactics",
    "reassigned",
    "squad_action",
    "indirect_first",
    "softening",
    "sure_kill",
    "sure_kill_finish",
    "capture_plan",
    "line_entry",
    "production",
];

/// 詳しい理由が付いた手の割合を測る。`--release -- --ignored --nocapture` で実行する。
#[test]
#[ignore = "長い対局なので release で実行する"]
fn detail_coverage() {
    // map_37 は、歩兵と装甲車しか渡れない道の専用の購入を見る
    let groups = [
        (
            "標準",
            ["map_3", "map_6", "map_20", "map_37"].as_slice(),
            0.65,
        ),
        ("小規模", ["map_1", "map_2", "map_42"].as_slice(), 0.80),
    ];
    for (name, maps, floor) in groups {
        let games: Vec<Coverage> = std::thread::scope(|scope| {
            let handles: Vec<_> = maps
                .iter()
                .flat_map(|map| [1, 2].map(|seed| (*map, seed)))
                .map(|(map, seed)| scope.spawn(move || check_seed(map, seed, 12)))
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let mut sums = BTreeMap::<&str, Count>::new();
        let mut all = Count::default();
        for (layer, count) in games.iter().flat_map(|game| &game.layers) {
            for sum in [sums.entry(layer).or_default(), &mut all] {
                sum.total += count.total;
                sum.with_detail += count.with_detail;
                sum.rules += count.rules;
                sum.ties += count.ties;
                sum.only += count.only;
            }
        }
        println!("== {name} {maps:?}");
        println!("層 / 手 / 付いた手 / 規則 / 同点 / 候補なし");
        for (layer, c) in sums.iter().chain([(&"計", &all)]) {
            println!(
                "{layer} / {} / {} / {} / {} / {}",
                c.total, c.with_detail, c.rules, c.ties, c.only
            );
        }
        let rules: BTreeSet<_> = games.iter().flat_map(|game| &game.rules).collect();
        println!("規則: {rules:#?}");
        for (layer, count) in &sums {
            let expected = if COMPARING_LAYERS.contains(layer) {
                count.total
            } else {
                0
            };
            assert_eq!(count.with_detail, expected, "{name} {layer}");
        }
        let share = all.with_detail as f64 / all.total as f64;
        println!("詳しい理由が付いた手: {:.1}%", share * 100.0);
        assert!(share >= floor, "{name}: {share}");
    }
}
