//! V4 が手や購入を選ぶときに比べた値の記録（助言の「詳しい理由」に使う）。
//!
//! どの判断も「比べた順に並んだ値の列」（[`Key`] の列）にそろえる。残すのは V4 が実際に比べた値で、
//! 説明のために別の式で計算し直さない。記録するのは助言の提案の間だけで、ふだんの AI では作らない。

use std::cmp::Ordering;

use bevy_ecs::prelude::Entity;

use crate::ai::command::AiCommand;
use crate::components::GridPosition;
use crate::resources::UnitType;

/// 戦術の採点の合計の名前。
pub(crate) const TOTAL_SCORE: &str = "総合点";

/// 値のよい向き。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Better {
    Higher,
    Lower,
}

/// 比べた値 1 つ。V4 が比べた順に並べて使う。
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Key {
    pub name: &'static str,
    pub value: f64,
    pub better: Better,
    /// 優先度のように、数でなく言葉で示す値
    pub text: Option<&'static str>,
}

impl Key {
    /// 大きいほどよい値。
    pub(crate) fn higher(name: &'static str, value: impl Into<f64>) -> Self {
        Self {
            name,
            value: value.into(),
            better: Better::Higher,
            text: None,
        }
    }

    /// 小さいほどよい値。
    pub(crate) fn lower(name: &'static str, value: impl Into<f64>) -> Self {
        Self {
            better: Better::Lower,
            ..Self::higher(name, value)
        }
    }

    pub(crate) fn with_text(self, text: &'static str) -> Self {
        Self {
            text: Some(text),
            ..self
        }
    }

    /// 自分の方がよければ `Greater`。
    fn cmp_better(&self, other: &Self) -> Ordering {
        let order = self.value.total_cmp(&other.value);
        match self.better {
            Better::Higher => order,
            Better::Lower => order.reverse(),
        }
    }
}

/// 先頭の値から順に比べる。`a` の方がよければ `Greater`。
pub(crate) fn compare(a: &[Key], b: &[Key]) -> Ordering {
    a.iter()
        .zip(b)
        .map(|(a, b)| a.cmp_better(b))
        .find(|order| order.is_ne())
        .unwrap_or(Ordering::Equal)
}

/// 総合点などの内訳 1 つ。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Part {
    pub name: &'static str,
    pub value: i32,
}

/// 比べた手か購入。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Subject {
    Unit(Entity, AiCommand),
    Purchase(GridPosition, UnitType),
    /// この手番は、この施設で何も買わない
    NoPurchase(GridPosition),
    /// この施設での購入を、次の手番以降に回す
    Postponed(GridPosition, UnitType),
}

/// 比べた候補 1 つ。
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Choice {
    pub subject: Subject,
    /// 組で行う後の手（削った敵を仕上げる部隊の手など）
    pub follow_up: Option<(Entity, AiCommand)>,
    pub keys: Vec<Key>,
    /// 最後の値の内訳。残していなければ空
    pub parts: Vec<Part>,
}

impl Choice {
    pub(crate) fn new(subject: Subject, keys: Vec<Key>) -> Self {
        Self {
            subject,
            follow_up: None,
            keys,
            parts: Vec::new(),
        }
    }
}

/// 1 位の手から見た次点。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Relation {
    SameUnit,
    OtherUnit,
    OtherType,
    OtherSite,
    /// その購入を含まない案
    WithoutIt,
}

/// 占領枠を選んだ時点の観測値と配分。購入後に変わる充足数をここで固定する。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct CaptureBasis {
    pub targets: Vec<GridPosition>,
    pub mission_target: Option<GridPosition>,
    pub committed: u32,
    pub requested: u32,
    pub effective: u32,
    pub filled_before: u32,
}

/// 購入が埋める役割の不足。
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Need {
    pub role: &'static str,
    pub missing: u32,
    pub capture: Option<Box<CaptureBasis>>,
}

impl Need {
    pub(crate) fn new(role: &'static str, missing: u32) -> Self {
        Self {
            role,
            missing,
            capture: None,
        }
    }
}

/// 1 回の選定で比べた候補。
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Comparison {
    /// 比較で 1 位の候補。`rule` がなければ、これが選んだ手
    pub first: Choice,
    pub others: Vec<(Relation, Choice)>,
    /// すべての値が同じときの選び方
    pub tie: &'static str,
    /// 比較でなく規則で決まったときの、その規則
    pub rule: Option<&'static str>,
    pub need: Option<Need>,
}

/// 何が決め手になったか。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Verdict {
    /// ほかに候補がない
    OnlyOption,
    /// `others[other]` と `key` 番目の値で差が付いた
    Key {
        key: usize,
        other: usize,
    },
    Tie,
    Rule(&'static str),
}

impl Comparison {
    /// 候補を比べずに、規則で決めた手。
    pub(crate) fn ruled(subject: Subject, rule: &'static str) -> Self {
        Self {
            first: Choice::new(subject, Vec::new()),
            others: Vec::new(),
            tie: "",
            rule: Some(rule),
            need: None,
        }
    }

    /// 候補を比べずに、規則で決めた購入。記録中でなければ None。
    pub(crate) fn ruled_purchase(
        site: GridPosition,
        unit_type: UnitType,
        rule: &'static str,
    ) -> Option<Self> {
        crate::ai::decision_record::recording()
            .then(|| Self::ruled(Subject::Purchase(site, unit_type), rule))
    }

    /// 決め手。次点が複数あれば、最も後ろの値まで競った相手との差を返す。
    ///
    /// 購入では「なぜその兵種か」を答えるので、別の兵種を比べていれば、同じ兵種の別の施設との
    /// 差は見ない。
    pub(crate) fn verdict(&self) -> Verdict {
        if let Some(rule) = self.rule {
            return Verdict::Rule(rule);
        }
        let differs = |other: &Choice| {
            self.first
                .keys
                .iter()
                .zip(&other.keys)
                .position(|(a, b)| a.cmp_better(b).is_ne())
        };
        let compares_types = self
            .others
            .iter()
            .any(|(relation, _)| *relation == Relation::OtherType);
        let mut closest = Verdict::OnlyOption;
        for (index, (relation, other)) in self.others.iter().enumerate() {
            if compares_types && *relation == Relation::OtherSite {
                continue;
            }
            let Some(key) = differs(other) else {
                return Verdict::Tie;
            };
            if !matches!(closest, Verdict::Key { key: best, .. } if best >= key) {
                closest = Verdict::Key { key, other: index };
            }
        }
        closest
    }
}

/// 選定の途中で候補を控える。記録中でなければ何もしない。
pub(crate) struct Rivals(Option<Vec<Choice>>);

impl Rivals {
    pub(crate) fn begin() -> Self {
        Self(crate::ai::decision_record::recording().then(Vec::new))
    }

    pub(crate) fn offer(&mut self, choice: impl FnOnce() -> Choice) {
        if let Some(choices) = &mut self.0 {
            choices.push(choice());
        }
    }

    /// 条件に合う候補のうち、最もよいもの。同じ値なら、先に控えた候補。
    fn best(&self, wanted: &dyn Fn(&Choice) -> bool) -> Option<Choice> {
        self.0
            .as_ref()?
            .iter()
            .filter(|choice| wanted(choice))
            .rev()
            .max_by(|a, b| compare(&a.keys, &b.keys))
            .cloned()
    }

    /// 選んだ手を 1 位にし、同じ部隊の別の手と、別の部隊の手の最良を次点にする。
    pub(crate) fn unit_move(
        &self,
        unit: Entity,
        command: &AiCommand,
        follow_up: Option<&(Entity, AiCommand)>,
        tie: &'static str,
    ) -> Option<Comparison> {
        let chosen = Subject::Unit(unit, command.clone());
        let first = self
            .best(&|choice| choice.subject == chosen && choice.follow_up.as_ref() == follow_up)?;
        let is_own =
            |choice: &Choice| matches!(choice.subject, Subject::Unit(own, _) if own == unit);
        // 削る手が同じでも、仕上げる手が違えば別の案
        let is_chosen =
            |choice: &Choice| choice.subject == chosen && choice.follow_up.as_ref() == follow_up;
        let same_unit = self.best(&|choice| is_own(choice) && !is_chosen(choice));
        let other_unit = self.best(&|choice| !is_own(choice));
        Some(Comparison {
            first,
            others: [
                (Relation::SameUnit, same_unit),
                (Relation::OtherUnit, other_unit),
            ]
            .into_iter()
            .filter_map(|(relation, choice)| Some((relation, choice?)))
            .collect(),
            tie,
            rule: None,
            need: None,
        })
    }

    /// 選んだ購入を 1 位にし、別の兵種の最良と、同じ兵種で別の施設の最良を次点にする。
    pub(crate) fn purchase(
        &self,
        site: GridPosition,
        unit_type: UnitType,
        tie: &'static str,
        need: Option<Need>,
    ) -> Option<Comparison> {
        let best = |wanted: &dyn Fn(GridPosition, UnitType) -> bool| {
            self.best(
                &|choice| matches!(choice.subject, Subject::Purchase(at, kind) if wanted(at, kind)),
            )
        };
        let first = best(&|at, kind| at == site && kind == unit_type)?;
        let other_type = best(&|_, kind| kind != unit_type);
        let other_site = best(&|at, kind| at != site && kind == unit_type);
        Some(Comparison {
            first,
            others: [
                (Relation::OtherType, other_type),
                (Relation::OtherSite, other_site),
            ]
            .into_iter()
            .filter_map(|(relation, choice)| Some((relation, choice?)))
            .collect(),
            tie,
            rule: None,
            need,
        })
    }
}

/// 兵種を先に選び、施設を後で選ぶ購入の、兵種を選んだ理由。記録中でなければ空。
pub(crate) struct TypeChoice {
    reason: TypeReason,
    pub need: Option<Need>,
}

enum TypeReason {
    /// 比べた兵種ごとの値
    Compared(Vec<(UnitType, Vec<Key>)>),
    Rule(&'static str),
}

impl TypeChoice {
    /// `candidates` は、選ぶときに比べた兵種と、比べた順に並べた値を返す。記録中でなければ呼ばない。
    pub(crate) fn compared<I>(candidates: impl FnOnce() -> I) -> Self
    where
        I: Iterator<Item = (UnitType, Vec<Key>)>,
    {
        let candidates = if crate::ai::decision_record::recording() {
            candidates().collect()
        } else {
            Vec::new()
        };
        Self {
            reason: TypeReason::Compared(candidates),
            need: None,
        }
    }

    /// 兵種を比べずに、規則で決めた。
    pub(crate) fn ruled(rule: &'static str) -> Self {
        Self {
            reason: TypeReason::Rule(rule),
            need: None,
        }
    }

    pub(crate) fn with_need(self, need: Option<Need>) -> Self {
        Self { need, ..self }
    }

    /// `unit_type` を施設 `site` で買うと決めたときの比較。`sites_of` は、その兵種を作れる
    /// 施設と、施設を選ぶときに比べた値を返す。
    pub(crate) fn at_site(
        &self,
        unit_type: UnitType,
        site: GridPosition,
        sites_of: impl Fn(UnitType) -> Vec<(GridPosition, Option<Key>)>,
    ) -> Option<Comparison> {
        let types = match &self.reason {
            TypeReason::Compared(types) => types,
            TypeReason::Rule(rule) => {
                let need = self.need.clone();
                return Comparison::ruled_purchase(site, unit_type, rule)
                    .map(|ruled| Comparison { need, ..ruled });
            }
        };
        let mut rivals = Rivals::begin();
        for (candidate, keys) in types {
            for (at, site_key) in sites_of(*candidate) {
                rivals.offer(|| {
                    let keys = keys.iter().copied().chain(site_key).collect();
                    Choice::new(Subject::Purchase(at, *candidate), keys)
                });
            }
        }
        rivals.purchase(
            site,
            unit_type,
            "兵種の名前と、施設の位置の順に選びます",
            self.need.clone(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::decision_record::capture;

    const A: GridPosition = GridPosition { x: 1, y: 1 };
    const B: GridPosition = GridPosition { x: 2, y: 2 };

    fn choice(keys: Vec<Key>) -> Choice {
        Choice::new(Subject::Purchase(A, UnitType::Infantry), keys)
    }

    fn comparison(first: Vec<Key>, others: Vec<Vec<Key>>) -> Comparison {
        Comparison {
            first: choice(first),
            others: others
                .into_iter()
                .map(|keys| (Relation::OtherUnit, choice(keys)))
                .collect(),
            tie: "先に調べた手を選びます",
            rule: None,
            need: None,
        }
    }

    fn ranked(priority: i32, score: i32) -> Vec<Key> {
        vec![
            Key::higher("優先度", priority),
            Key::higher("総合点", score),
        ]
    }

    #[test]
    fn the_first_differing_key_decides() {
        let verdict = comparison(ranked(5, 10), vec![ranked(5, 7)]).verdict();
        assert_eq!(verdict, Verdict::Key { key: 1, other: 0 });
    }

    /// 優先度で大きく離れた手より、総合点まで競った手を決め手の相手にする。
    #[test]
    fn the_closest_rival_is_reported() {
        let verdict = comparison(ranked(5, 10), vec![ranked(3, 99), ranked(5, 7)]).verdict();
        assert_eq!(verdict, Verdict::Key { key: 1, other: 1 });
    }

    #[test]
    fn lower_is_better_when_the_key_says_so() {
        let arrival = |turns: u32| vec![Key::lower("着くまでの手番", turns)];
        assert_eq!(compare(&arrival(2), &arrival(3)), Ordering::Greater);
        let verdict = comparison(arrival(2), vec![arrival(3)]).verdict();
        assert_eq!(verdict, Verdict::Key { key: 0, other: 0 });
    }

    /// 購入は、別の施設と同点でも、別の兵種との差を決め手にする（なぜその兵種かを答える）。
    #[test]
    fn a_purchase_is_decided_against_the_other_type_first() {
        let cost = |value: u32| choice(vec![Key::lower("費用", value)]);
        let mut purchase = comparison(vec![Key::lower("費用", 1000)], vec![]);
        purchase.others = vec![
            (Relation::OtherType, cost(2000)),
            (Relation::OtherSite, cost(1000)),
        ];
        assert_eq!(purchase.verdict(), Verdict::Key { key: 0, other: 0 });
        // ほかの兵種を比べていなければ、施設の比較で答える
        purchase.others.remove(0);
        assert_eq!(purchase.verdict(), Verdict::Tie);
    }

    #[test]
    fn equal_keys_are_a_tie_and_no_rivals_is_the_only_option() {
        let tie = comparison(ranked(5, 10), vec![ranked(5, 7), ranked(5, 10)]);
        assert_eq!(tie.verdict(), Verdict::Tie);
        assert_eq!(
            comparison(ranked(5, 10), vec![]).verdict(),
            Verdict::OnlyOption
        );
    }

    #[test]
    fn a_rule_wins_over_the_comparison() {
        let mut ruled = comparison(ranked(5, 10), vec![ranked(5, 7)]);
        ruled.rule = Some("規則");
        assert_eq!(ruled.verdict(), Verdict::Rule("規則"));
        let alone = Comparison::ruled(Subject::NoPurchase(A), "規則");
        assert_eq!(alone.verdict(), Verdict::Rule("規則"));
        assert!(alone.others.is_empty());
    }

    /// 次点は、別の兵種の最良と、同じ兵種で別の施設の最良。
    #[test]
    fn rivals_keep_the_best_other_type_and_the_best_other_site() {
        let offers = [
            (UnitType::Tank, B, 5),
            (UnitType::Infantry, B, 3),
            (UnitType::Tank, A, 4),
            // 同じ施設・兵種でも、目標ごとに何度も候補になる
            (UnitType::Infantry, A, 9),
            (UnitType::Infantry, A, 2),
        ];
        let (chosen, _) = capture(|| {
            let mut rivals = Rivals::begin();
            for (unit_type, site, turns) in offers {
                rivals.offer(|| {
                    Choice::new(
                        Subject::Purchase(site, unit_type),
                        vec![Key::lower("着くまでの手番", turns)],
                    )
                });
            }
            let need = Need::new("占領", 2);
            rivals.purchase(A, UnitType::Infantry, "位置の順に選びます", Some(need))
        });
        let chosen = chosen.unwrap();
        assert_eq!(chosen.first.keys[0].value, 2.0);
        let others: Vec<_> = chosen
            .others
            .iter()
            .map(|(relation, other)| (*relation, other.subject.clone()))
            .collect();
        assert_eq!(
            others,
            [
                (Relation::OtherType, Subject::Purchase(A, UnitType::Tank)),
                (
                    Relation::OtherSite,
                    Subject::Purchase(B, UnitType::Infantry)
                ),
            ]
        );
        assert_eq!(chosen.need.unwrap().missing, 2);
    }

    /// 削る手が同じでも、仕上げる部隊が違えば別の案として比べる。
    #[test]
    fn a_different_finisher_is_a_rival() {
        let act = |x| AiCommand::Wait {
            target_pos: GridPosition { x, y: 0 },
        };
        let [chip, weak, strong] = [1, 2, 3].map(crate::components::entity_from_index);
        let (comparison, _) = capture(|| {
            let mut rivals = Rivals::begin();
            for (finisher, cost) in [(weak, 1000), (strong, 7000)] {
                rivals.offer(|| Choice {
                    follow_up: Some((finisher, act(2))),
                    ..Choice::new(Subject::Unit(chip, act(1)), vec![Key::lower("費用", cost)])
                });
            }
            rivals.unit_move(chip, &act(1), Some(&(weak, act(2))), "位置の順に選びます")
        });
        let comparison = comparison.unwrap();
        assert_eq!(comparison.verdict(), Verdict::Key { key: 0, other: 0 });
        let (relation, other) = &comparison.others[0];
        assert_eq!(*relation, Relation::SameUnit);
        assert_eq!(other.follow_up, Some((strong, act(2))));
    }

    #[test]
    fn nothing_is_kept_outside_capture() {
        let mut rivals = Rivals::begin();
        rivals.offer(|| panic!("記録中でないのに候補を作った"));
        assert_eq!(rivals.purchase(A, UnitType::Infantry, "", None), None);
        TypeChoice::compared(|| -> std::iter::Empty<_> {
            panic!("記録中でないのに候補を作った")
        });
    }
}
