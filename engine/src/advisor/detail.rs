//! V4 が比べた値の記録（[`Comparison`]）から、詳しい理由（なぜほかの手よりよいか）を組み立てる。

use bevy_ecs::prelude::World;
use serde::{Serialize, Serializer};

use super::moves::{Cell, ProposedMove, UnitTypeKey};
use crate::ai::comparison::{
    Better, Choice, Comparison, Key, Relation, Subject, TOTAL_SCORE, Verdict,
};

/// なぜほかの手よりよいと判断したか。
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct DetailReason {
    /// 比べた手。1 番目が V4 の比較で 1 位の手で、規則で決まったのでなければ選んだ手
    pub options: Vec<ComparedOption>,
    pub decided_by: DecidedBy,
    /// 購入が埋める役割の不足
    pub need: Option<NeedReason>,
}

/// 比べた手 1 つ。
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct ComparedOption {
    /// 1 位の手は `first`。次点は、1 位の手との関係
    pub relation: &'static str,
    pub label: String,
    /// 何も買わない案と、購入を後に回す案なら None
    #[serde(rename = "move")]
    pub mv: Option<ProposedMove>,
    /// 組で行う後の手の表記
    pub follow_up: Option<String>,
    /// 比べた値。V4 が比べた順
    pub keys: Vec<ComparedKey>,
    /// 最後の値の内訳。0 の項目は含めない
    pub parts: Vec<ScorePart>,
}

/// 比べた値 1 つ。
#[derive(Clone, PartialEq, Debug, Serialize)]
pub struct ComparedKey {
    pub name: &'static str,
    #[serde(serialize_with = "plain_number")]
    pub value: f64,
    /// よい向き（`higher` か `lower`）
    pub better: &'static str,
    /// 数でなく言葉で示す値
    pub text: Option<&'static str>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct ScorePart {
    pub name: &'static str,
    pub value: i32,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct NeedReason {
    pub role: &'static str,
    pub missing: u32,
    /// 占領の需要を算出した購入だけに付く。ほかの購入の JSON は変えない。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture: Option<CaptureDemand>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct CaptureDemand {
    /// 需要を数えた範囲。購入した部隊の行き先を指定するものではない。
    pub targets: Vec<Cell>,
    /// 購入時に割り当てられた占領先。割り当てがなければ代表地点で補わない。
    pub mission_target: Option<Cell>,
    pub committed: u32,
    pub requested: u32,
    pub effective: u32,
    pub filled_before: u32,
}

/// 決め手。
#[derive(Clone, PartialEq, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DecidedBy {
    /// ほかに候補がない
    OnlyOption,
    /// 次点と初めて差が付いた値
    Key {
        name: &'static str,
        #[serde(serialize_with = "plain_number")]
        chosen: f64,
        #[serde(serialize_with = "plain_number")]
        runner_up: f64,
    },
    /// 次点とすべて同じ値だったときの選び方
    Tie { rule: &'static str },
    /// 比較でなく、規則で決めた
    Rule { rule: &'static str },
}

/// 整数は小数点を付けずに書く。
fn plain_number<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    if value.fract() == 0.0 {
        serializer.serialize_i64(*value as i64)
    } else {
        serializer.serialize_f64(*value)
    }
}

/// 比較の記録を出力の形にする。手の表記は、手を決めた直後の盤面で作る。
pub(super) fn describe(world: &World, comparison: &Comparison) -> DetailReason {
    let first = option(world, "first", &comparison.first);
    let others = comparison
        .others
        .iter()
        .map(|(relation, choice)| option(world, relation_name(*relation), choice));
    DetailReason {
        options: std::iter::once(first).chain(others).collect(),
        decided_by: match comparison.verdict() {
            Verdict::OnlyOption => DecidedBy::OnlyOption,
            Verdict::Key { key, other } => {
                let (chosen, runner_up) = rivals(comparison, key, other);
                DecidedBy::Key {
                    name: chosen.name,
                    chosen: chosen.value,
                    runner_up: runner_up.value,
                }
            }
            Verdict::Tie => DecidedBy::Tie {
                rule: comparison.tie,
            },
            Verdict::Rule(rule) => DecidedBy::Rule { rule },
        },
        need: comparison.need.as_ref().map(|need| NeedReason {
            role: need.role,
            missing: need.missing,
            capture: need.capture.as_ref().map(|basis| CaptureDemand {
                targets: basis.targets.iter().copied().map(Cell::from).collect(),
                mission_target: basis.mission_target.map(Cell::from),
                committed: basis.committed,
                requested: basis.requested,
                effective: basis.effective,
                filled_before: basis.filled_before,
            }),
        }),
    }
}

/// 決め手を述べる 1 文。
pub(super) fn sentence(comparison: Option<&Comparison>) -> String {
    let Some(comparison) = comparison else {
        return "詳しい理由の記録なし".to_owned();
    };
    match comparison.verdict() {
        Verdict::OnlyOption => "ほかに候補なし".to_owned(),
        Verdict::Key { key, other } => {
            let (chosen, runner_up) = rivals(comparison, key, other);
            if chosen.name == TOTAL_SCORE {
                let margin = chosen.value - runner_up.value;
                return format!("次点との{TOTAL_SCORE}の差は {margin} です");
            }
            let main = main_difference(&comparison.first, &comparison.others[other].1, key)
                .map(|part| format!("。主な差は「{part}」です"))
                .unwrap_or_default();
            format!(
                "{}が決め手です（{}、次点は {}）{main}",
                chosen.name,
                value_text(chosen),
                value_text(runner_up)
            )
        }
        Verdict::Tie => format!("次点と同じ評価です。{}", comparison.tie),
        Verdict::Rule(rule) => rule.to_owned(),
    }
}

/// `key` 番目の値に内訳があるとき、1 位の手が次点に最も差を付けた内訳。
fn main_difference(first: &Choice, other: &Choice, key: usize) -> Option<&'static str> {
    let explains = |choice: &Choice| {
        let key = &choice.keys[key];
        // 言葉で示す値（優先度など）は、内訳の合計ではない
        !choice.parts.is_empty() && key.text.is_none() && {
            let total: i64 = choice.parts.iter().map(|part| i64::from(part.value)).sum();
            key.value == total as f64
        }
    };
    if !explains(first) || !explains(other) {
        return None;
    }
    // 攻撃と待機のように、候補によって内訳の項目は違う。片方にしかない項目は、もう片方を 0 とみなす
    let value = |choice: &Choice, name: &str| {
        let part = choice.parts.iter().find(|part| part.name == name);
        part.map_or(0, |part| i64::from(part.value))
    };
    first
        .parts
        .iter()
        .chain(&other.parts)
        .map(|part| part.name)
        .max_by_key(|name| value(first, name) - value(other, name))
}

/// 差が付いた値の、1 位の手と次点の分。
fn rivals(comparison: &Comparison, key: usize, other: usize) -> (&Key, &Key) {
    (
        &comparison.first.keys[key],
        &comparison.others[other].1.keys[key],
    )
}

fn value_text(key: &Key) -> String {
    match key.text {
        Some(text) => text.to_owned(),
        None if key.value.fract() == 0.0 => key.value.to_string(),
        None => format!("{:.2}", key.value),
    }
}

fn relation_name(relation: Relation) -> &'static str {
    match relation {
        Relation::SameUnit => "same_unit",
        Relation::OtherUnit => "other_unit",
        Relation::OtherType => "other_type",
        Relation::OtherSite => "other_site",
        Relation::WithoutIt => "without_it",
    }
}

fn option(world: &World, relation: &'static str, choice: &Choice) -> ComparedOption {
    let mv = match &choice.subject {
        Subject::Unit(unit, command) => Some(ProposedMove::from_ai(*unit, command)),
        Subject::Purchase(site, unit_type) => Some(ProposedMove::Produce {
            site: Cell::from(*site),
            unit_type: UnitTypeKey(*unit_type),
        }),
        Subject::NoPurchase(_) | Subject::Postponed(..) => None,
    };
    let label = match (&mv, &choice.subject) {
        (None, Subject::NoPurchase(site)) => format!("({},{}) では買わない", site.x, site.y),
        (None, Subject::Postponed(site, unit_type)) => format!(
            "({},{}) での{}の生産を、次の手番以降に回す",
            site.x,
            site.y,
            unit_type.as_str()
        ),
        (mv, _) => mv.as_ref().map(|mv| mv.label(world)).unwrap_or_default(),
    };
    ComparedOption {
        relation,
        label,
        mv,
        follow_up: choice
            .follow_up
            .as_ref()
            .map(|(unit, command)| ProposedMove::from_ai(*unit, command).label(world)),
        keys: choice
            .keys
            .iter()
            .map(|key| ComparedKey {
                name: key.name,
                value: key.value,
                better: match key.better {
                    Better::Higher => "higher",
                    Better::Lower => "lower",
                },
                text: key.text,
            })
            .collect(),
        parts: choice
            .parts
            .iter()
            .filter(|part| part.value != 0)
            .map(|part| ScorePart {
                name: part.name,
                value: part.value,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::comparison::{Need, Part};
    use crate::components::GridPosition;
    use crate::resources::UnitType;
    use serde_json::json;

    const SITE: GridPosition = GridPosition { x: 3, y: 4 };

    fn choice(priority: (i32, &'static str), score: i32) -> Choice {
        Choice::new(
            Subject::Purchase(SITE, UnitType::Infantry),
            vec![
                Key::higher("優先度", priority.0).with_text(priority.1),
                Key::higher("総合点", score),
            ],
        )
    }

    fn comparison(first: Choice, others: Vec<Choice>) -> Comparison {
        Comparison {
            first,
            others: others
                .into_iter()
                .map(|other| (Relation::OtherType, other))
                .collect(),
            tie: "先に調べた手を選びます",
            rule: None,
            need: None,
        }
    }

    /// 内訳の合計が最後の値になる候補。
    fn with_parts(priority: i32, parts: &[(&'static str, i32)]) -> Choice {
        let score: i32 = parts.iter().map(|(_, value)| value).sum();
        Choice {
            parts: parts
                .iter()
                .map(|&(name, value)| Part { name, value })
                .collect(),
            ..Choice::new(
                Subject::Purchase(SITE, UnitType::Infantry),
                vec![
                    Key::higher("優先度", priority).with_text("通常"),
                    Key::higher("価値", score),
                ],
            )
        }
    }

    /// 攻撃と待機のように内訳の項目が違う候補は、並び順でなく項目の名前で比べる。
    #[test]
    fn the_main_difference_matches_parts_by_name() {
        let attack = with_parts(0, &[("与える損害", 50), ("地形", 10)]);
        let wait = with_parts(0, &[("地形", 30), ("敵の射程に入る危険", -20)]);
        assert_eq!(main_difference(&attack, &wait, 1), Some("与える損害"));
        // 次点だけにある減点も、差の理由になる
        let safe = with_parts(0, &[("地形", 10)]);
        let exposed = with_parts(0, &[("地形", 10), ("敵の射程に入る危険", -40)]);
        assert_eq!(
            main_difference(&safe, &exposed, 1),
            Some("敵の射程に入る危険")
        );
    }

    /// 優先度のように言葉で示す値は、内訳の合計とたまたま同じ数でも、内訳で説明しない。
    #[test]
    fn a_worded_value_is_not_explained_by_parts() {
        let high = with_parts(3, &[("地形", 3)]);
        let low = with_parts(1, &[("地形", 1)]);
        assert_eq!(main_difference(&high, &low, 0), None);
    }

    const CAPTURE: (i32, &str) = (9, "担当の拠点を占領します");
    const NORMAL: (i32, &str) = (0, "通常");

    #[test]
    fn sentences_state_what_decided_the_move() {
        let of = |first, others| sentence(Some(&comparison(first, others)));
        assert_eq!(
            of(choice(NORMAL, 9120), vec![choice(NORMAL, 9000)]),
            "次点との総合点の差は 120 です"
        );
        assert_eq!(
            of(choice(CAPTURE, 10), vec![choice(NORMAL, 9000)]),
            "優先度が決め手です（担当の拠点を占領します、次点は 通常）"
        );
        assert_eq!(
            of(choice(NORMAL, 10), vec![choice(NORMAL, 10)]),
            "次点と同じ評価です。先に調べた手を選びます"
        );
        // 値に内訳があれば、最も差を付けた項目も述べる
        let shot = |[softened, follow_up]: [i32; 2]| Choice {
            parts: vec![
                Part {
                    name: "削る価値",
                    value: softened,
                },
                Part {
                    name: "後の直接攻撃の得",
                    value: follow_up,
                },
            ],
            ..Choice::new(
                Subject::Purchase(SITE, UnitType::Infantry),
                vec![Key::higher("1 発の価値", softened + follow_up)],
            )
        };
        assert_eq!(
            of(shot([50, 40]), vec![shot([60, 10])]),
            "1 発の価値が決め手です（90、次点は 70）。主な差は「後の直接攻撃の得」です"
        );
        assert_eq!(of(choice(NORMAL, 10), vec![]), "ほかに候補なし");
        assert_eq!(sentence(None), "詳しい理由の記録なし");
        let arrival = |turns: u32| {
            Choice::new(
                Subject::NoPurchase(SITE),
                vec![Key::lower("着くまでの手番", turns)],
            )
        };
        assert_eq!(
            of(arrival(2), vec![arrival(3)]),
            "着くまでの手番が決め手です（2、次点は 3）"
        );
        let ruled = Comparison::ruled(Subject::NoPurchase(SITE), "決まった順に買います");
        assert_eq!(sentence(Some(&ruled)), "決まった順に買います");
    }

    #[test]
    fn whole_numbers_are_written_without_a_fraction() {
        let key = |value| ComparedKey {
            name: "総合点",
            value,
            better: "higher",
            text: None,
        };
        assert_eq!(
            serde_json::to_value(key(120.0)).unwrap()["value"],
            json!(120)
        );
        assert_eq!(serde_json::to_value(key(0.5)).unwrap()["value"], json!(0.5));
    }

    #[test]
    fn a_postponed_purchase_names_the_unit() {
        let postponed = Choice::new(Subject::Postponed(SITE, UnitType::Tank), vec![]);
        let shown = option(&World::new(), "without_it", &postponed);
        assert_eq!(shown.label, "(3,4) での軽戦車の生産を、次の手番以降に回す");
        assert_eq!(shown.mv, None);
    }

    /// 1 番目が比較で 1 位の手、その後に次点が続く。買わない案には手がない。
    #[test]
    fn options_follow_the_comparison() {
        let mut compared = comparison(choice(NORMAL, 9120), vec![choice(NORMAL, 9000)]);
        compared.others.push((
            Relation::WithoutIt,
            Choice::new(
                Subject::NoPurchase(SITE),
                vec![Key::higher("優先度", NORMAL.0), Key::higher("総合点", 8000)],
            ),
        ));
        compared.need = Some(Need::new("占領", 3));
        let detail = serde_json::to_value(describe(&World::new(), &compared)).unwrap();
        let options = detail["options"].as_array().unwrap();
        let relations: Vec<_> = options.iter().map(|o| o["relation"].clone()).collect();
        assert_eq!(relations, ["first", "other_type", "without_it"]);
        assert_eq!(options[0]["move"]["kind"], "produce");
        assert!(options[2]["move"].is_null());
        assert_eq!(options[2]["label"], "(3,4) では買わない");
        assert_eq!(
            detail["decided_by"],
            json!({"kind": "key", "name": "総合点", "chosen": 9120, "runner_up": 9000})
        );
        assert_eq!(detail["need"], json!({"role": "占領", "missing": 3}));
    }
}
