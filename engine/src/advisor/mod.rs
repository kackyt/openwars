//! 人間の手番への助言。
//!
//! 対局と同じ命令を受け取る控えの盤面を持ち、助言はその上で作る。
//! 対局側の World を受け取る関数は `&World` だけにして、対局を変更しない。

mod mirror;
pub mod moves;

use bevy_ecs::prelude::World;
use serde::{Deserialize, Serialize};

use crate::resources::GridTopology;
use crate::resources::master_data::MasterDataRegistry;
use crate::serialize::SaveError;
use crate::session::command::GameCommand;
use crate::setup::SetupError;
use mirror::Mirror;
use moves::IllegalMove;

/// 盤面の版。命令を実行するたびに 1 進む。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct BoardVersion(pub u64);

/// 助言の問い合わせに応えられない理由。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AdvisorError {
    #[error("盤面が変わりました。もう一度聞いてください")]
    StaleBoard {
        requested: BoardVersion,
        current: BoardVersion,
    },
    #[error("対局が終わっています")]
    GameOver,
    #[error("助言用の盤面が対局とずれました")]
    OutOfSync,
    #[error("知らない手です")]
    UnknownMove,
    #[error("提案できる手が見つかりません")]
    NoProposal,
    #[error("{0}")]
    IllegalMove(IllegalMove),
}

impl From<IllegalMove> for AdvisorError {
    fn from(reason: IllegalMove) -> Self {
        Self::IllegalMove(reason)
    }
}

/// 助言を行う側。控えの盤面と盤面の版を持つ。
pub struct Advisor {
    mirror: Mirror,
    version: BoardVersion,
}

impl Advisor {
    /// 始めたばかりの対局 `real` に合わせて作る。
    pub fn for_new_game(
        real: &World,
        master: &MasterDataRegistry,
        map_name: &str,
        topology: GridTopology,
    ) -> Result<Self, SetupError> {
        Mirror::for_new_game(real, master, map_name, topology).map(Self::with_mirror)
    }

    /// 対局を復元したセーブデータから作る。
    pub fn from_save(save: &str, master: &MasterDataRegistry) -> Result<Self, SaveError> {
        Mirror::from_save(save, master).map(Self::with_mirror)
    }

    fn with_mirror(mirror: Mirror) -> Self {
        Self {
            mirror,
            version: BoardVersion(0),
        }
    }

    /// 対局側で実行した命令を控えの盤面にも適用し、版を 1 つ進める。
    pub fn observe(&mut self, commands: &[GameCommand]) {
        self.mirror.apply(commands);
        self.version.0 += 1;
    }

    /// 現在の盤面の版。
    pub fn version(&self) -> BoardVersion {
        self.version
    }

    /// 控えの盤面が対局と一致することを確かめる。
    pub fn check_sync(&self, real: &World) -> Result<(), AdvisorError> {
        if self.mirror.matches(real) {
            Ok(())
        } else {
            Err(AdvisorError::OutOfSync)
        }
    }
}
