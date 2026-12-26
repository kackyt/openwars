//! 手の番号と、手の比較。

use bevy_ecs::prelude::World;
use serde::{Deserialize, Serialize};

use super::facts::{MoveFacts, facts};
use super::moves::{IllegalMove, ProposedMove};
use super::{AdvisorError, BoardVersion};

/// 一度に比べる手の上限。
pub(super) const MAX_COMPARED: usize = 4;

/// 答えに含めた手の番号。「版:番号」の形で、その版の間だけ使える。
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct MoveId(pub String);

/// 比べる手。前の答えの番号か、手そのもの。
#[derive(Clone, PartialEq, Eq, Debug, Deserialize)]
#[serde(untagged)]
pub enum MoveInput {
    Id { move_id: MoveId },
    Direct(ProposedMove),
}

/// 比べた 1 手。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct ComparedMove {
    /// 合法な手だけに付ける
    pub move_id: Option<MoveId>,
    pub label: String,
    pub facts: Option<MoveFacts>,
    pub illegal: Option<IllegalMove>,
    /// 候補一覧での順位。一覧にない手は None
    pub candidate_rank: Option<u32>,
}

/// 今の版で番号を付けた手。
#[derive(Default)]
pub(super) struct MoveList(Vec<ProposedMove>);

impl MoveList {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    /// 手に番号を付ける。同じ版の同じ手は、いつも同じ番号になる。
    pub(super) fn id_of(&mut self, version: BoardVersion, mv: &ProposedMove) -> MoveId {
        let number = self.0.iter().position(|m| m == mv).unwrap_or_else(|| {
            self.0.push(mv.clone());
            self.0.len() - 1
        });
        MoveId(format!("{}:{number}", version.0))
    }

    /// 番号を手に戻す。前の版の番号は `StaleBoard`、知らない番号は `UnknownMove`。
    pub(super) fn find(
        &self,
        id: &MoveId,
        current: BoardVersion,
    ) -> Result<ProposedMove, AdvisorError> {
        let (version, number) = id.0.split_once(':').ok_or(AdvisorError::UnknownMove)?;
        let requested = version
            .parse()
            .map(BoardVersion)
            .map_err(|_| AdvisorError::UnknownMove)?;
        if requested != current {
            return Err(AdvisorError::StaleBoard { requested, current });
        }
        number
            .parse::<usize>()
            .ok()
            .and_then(|number| self.0.get(number))
            .cloned()
            .ok_or(AdvisorError::UnknownMove)
    }

    pub(super) fn resolve(
        &self,
        input: &MoveInput,
        current: BoardVersion,
    ) -> Result<ProposedMove, AdvisorError> {
        match input {
            MoveInput::Id { move_id } => self.find(move_id, current),
            MoveInput::Direct(mv) => Ok(mv.clone()),
        }
    }

    /// 1 手の事実を求める。合法でなければ、その理由を返す。
    pub(super) fn compare(
        &mut self,
        world: &mut World,
        version: BoardVersion,
        mv: ProposedMove,
        candidate_rank: Option<u32>,
    ) -> ComparedMove {
        let label = mv.label(world);
        let (move_id, facts, illegal) = match facts(world, &mv) {
            Ok(facts) => (Some(self.id_of(version, &mv)), Some(facts), None),
            Err(reason) => (None, None, Some(reason)),
        };
        ComparedMove {
            move_id,
            label,
            facts,
            illegal,
            candidate_rank,
        }
    }
}
