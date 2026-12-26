//! 助言の答えと依頼の JSON。WASM と MCP はどちらもこの形を使う。
//!
//! 答えには必ず盤面の版を付ける。失敗したときは、答えの代わりに `error` を返す。

use bevy_ecs::prelude::World;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::compare::MoveInput;
use super::moves::UnitKey;
use super::{Advisor, AdvisorError, BoardVersion};
use crate::session::StepOutcome;

/// 手の実行の依頼。
#[derive(Clone, PartialEq, Eq, Debug, Deserialize)]
pub struct MoveRequest {
    #[serde(rename = "move")]
    pub mv: MoveInput,
    /// この手を選んだときの盤面の版
    pub board_version: BoardVersion,
}

impl MoveRequest {
    pub fn parse(text: &str) -> Result<Self, AdvisorError> {
        serde_json::from_str(text).map_err(|e| AdvisorError::InvalidRequest(e.to_string()))
    }
}

impl AdvisorError {
    /// 失敗の種類を表す、変わらない名前。
    fn code(&self) -> &'static str {
        match self {
            Self::StaleBoard { .. } => "stale_board",
            Self::GameOver => "game_over",
            Self::OutOfSync => "out_of_sync",
            Self::UnknownMove => "unknown_move",
            Self::NoProposal => "no_proposal",
            Self::IllegalMove(_) => "illegal_move",
            Self::InvalidRequest(_) => "invalid_request",
        }
    }
}

impl Advisor {
    /// [`Self::analyze`] の答え。
    pub fn analysis_json(&mut self, real: &World) -> String {
        let version = self.version();
        answer(version, "analysis", self.analyze(real))
    }

    /// [`Self::strategy`] の答え。
    pub fn strategy_json(&mut self, real: &World) -> String {
        let version = self.version();
        answer(version, "strategy", self.strategy(real))
    }

    /// [`Self::candidates`] の答え。
    pub fn candidates_json(&mut self, real: &World, limit: usize) -> String {
        answer(self.version(), "candidates", self.candidates(real, limit))
    }

    /// 手の配列を [`Self::compare`] で比べた答え。
    pub fn compare_json(&mut self, real: &World, moves_json: &str) -> String {
        let compared = serde_json::from_str::<Vec<MoveInput>>(moves_json)
            .map_err(|e| AdvisorError::InvalidRequest(e.to_string()))
            .and_then(|moves| {
                if moves.is_empty() {
                    return Err(AdvisorError::InvalidRequest("比べる手がありません".into()));
                }
                self.compare(real, &moves)
            });
        answer(self.version(), "moves", compared)
    }

    /// 手を実行した結果。版は実行した後のもの。
    pub fn execution_json(&self, outcome: Result<StepOutcome, AdvisorError>) -> String {
        let destroyed = outcome.map(|outcome| -> Vec<UnitKey> {
            outcome.destroyed.into_iter().map(UnitKey).collect()
        });
        answer(self.version(), "destroyed", destroyed)
    }
}

/// 成功なら `{"board_version": 版, key: 値}`、失敗なら `{"error": …}`。
fn answer(
    version: BoardVersion,
    key: &str,
    result: Result<impl Serialize, AdvisorError>,
) -> String {
    let answer: Value = match result {
        Ok(value) => json!({ "board_version": version, key: value }),
        Err(error) => json!({
            "error": {
                "code": error.code(),
                "message": error.to_string(),
                "board_version": version,
            }
        }),
    };
    answer.to_string()
}
