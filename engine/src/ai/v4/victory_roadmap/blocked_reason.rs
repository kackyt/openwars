//! 作戦を進められない理由。
//!
//! 診断ログには [`std::fmt::Display`] の英文を残し、助言には [`BlockedReason::description`] を使う。

use std::fmt;

/// 作戦を進められない理由。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockedReason {
    /// 首都を攻める日程がまだない
    NoCapitalSchedule,
    /// 首都を攻める編成はあるが、敵を倒しきる手番が決まらない
    CapitalPlanForming,
    /// 目標の島に残る敵を倒しきる見込みがない
    EnemiesRemain { count: usize },
    /// 占領を担当できる部隊がない
    NoCapturer,
    /// 担当のどの部隊も着けない拠点がある
    UnreachableObjective,
    /// 担当の部隊を運ぶ手はずが整わない。中身は診断ログ用の詳細
    NoTransport(String),
    /// 出した命令が、予定どおりに終わらなかった。中身は診断ログ用の詳細
    StepFailed(String),
    /// 担当の部隊が、目標の島の外へ出た。中身は診断ログ用の詳細
    LeftIsland(String),
    /// 見積もりに要る盤面の情報がない。中身は足りない情報の名前
    MissingData(&'static str),
}

impl fmt::Display for BlockedReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCapitalSchedule => {
                f.write_str("no executable capital assault schedule has been selected")
            }
            Self::CapitalPlanForming => {
                f.write_str("capital combat plan is forming but has no executable suppression turn")
            }
            Self::EnemiesRemain { count } => write!(
                f,
                "{count} local enemies remain but no executable suppression forecast exists"
            ),
            Self::NoCapturer => f.write_str("no assigned capture Entity can execute the operation"),
            Self::UnreachableObjective => {
                f.write_str("an objective property is unreachable by every assigned capturer")
            }
            Self::NoTransport(detail) | Self::StepFailed(detail) | Self::LeftIsland(detail) => {
                f.write_str(detail)
            }
            Self::MissingData(name) => write!(f, "{name} missing"),
        }
    }
}

impl BlockedReason {
    /// 利用者に示す説明。
    pub fn description(&self) -> String {
        match self {
            Self::NoCapitalSchedule => "敵の首都を攻める日程が、まだ立っていません".to_owned(),
            Self::CapitalPlanForming => {
                "首都を攻める部隊を編成中で、敵を倒しきる見込みがまだ立っていません".to_owned()
            }
            Self::EnemiesRemain { count } => {
                format!("目標の島に敵が {count} 部隊いて、倒しきる見込みがまだ立っていません")
            }
            Self::NoCapturer => "占領を担当できる部隊がいません".to_owned(),
            Self::UnreachableObjective => "担当の部隊では着けない拠点が残っています".to_owned(),
            Self::NoTransport(_) => "担当の部隊を運ぶ手はずが整っていません".to_owned(),
            Self::StepFailed(_) => "前に出した命令が、予定どおりに終わりませんでした".to_owned(),
            Self::LeftIsland(_) => "担当の部隊が、目標の島の外へ出ました".to_owned(),
            Self::MissingData(_) => "見積もりに要る盤面の情報がありません".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 診断ログの英文は、列挙型にする前と同じままにする。
    #[test]
    fn blocked_reasons_keep_the_logged_text() {
        for (reason, text) in [
            (
                BlockedReason::NoCapitalSchedule,
                "no executable capital assault schedule has been selected",
            ),
            (
                BlockedReason::CapitalPlanForming,
                "capital combat plan is forming but has no executable suppression turn",
            ),
            (
                BlockedReason::EnemiesRemain { count: 3 },
                "3 local enemies remain but no executable suppression forecast exists",
            ),
            (
                BlockedReason::NoCapturer,
                "no assigned capture Entity can execute the operation",
            ),
            (
                BlockedReason::UnreachableObjective,
                "an objective property is unreachable by every assigned capturer",
            ),
            (
                BlockedReason::NoTransport("capture Entity 7 has no transport".to_owned()),
                "capture Entity 7 has no transport",
            ),
            (
                BlockedReason::MissingData("map resource"),
                "map resource missing",
            ),
        ] {
            assert_eq!(reason.to_string(), text);
            // 英文の詳細を、利用者向けの説明に混ぜない
            let description = reason.description();
            assert!(
                !description.chars().any(|c| c.is_ascii_alphabetic()),
                "{description}"
            );
        }
    }
}
