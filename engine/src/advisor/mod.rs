//! 人間の手番への助言。
//!
//! 対局と同じ命令を受け取る控えの盤面を持ち、助言はその上で作る。
//! 対局側の World を受け取る関数は `&World` だけにして、対局を変更しない。

mod analysis;
mod candidates;
mod catalog;
mod compare;
mod detail;
mod facts;
mod json;
mod mirror;
pub mod moves;
mod proposal;
mod reason;
mod strategy;
mod trial;

use bevy_ecs::prelude::World;
use serde::{Deserialize, Serialize};

use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{GridTopology, MatchState};
use crate::serialize::SaveError;
use crate::session::active_player;
use crate::session::command::GameCommand;
use crate::setup::SetupError;
use candidates::Alternatives;
use compare::MoveList;
use mirror::Mirror;
use moves::IllegalMove;
use proposal::Planner;

pub use analysis::{
    BoardAnalysis, Opportunity, PropertyThreatView, Retreat, SideStanding, ThreatCell,
    UnitThreatView,
};
pub use candidates::{Candidate, DEFAULT_CANDIDATES, MAX_CANDIDATES};
pub use catalog::unit_catalog_json;
pub use compare::{ComparedMove, MoveId, MoveInput};
pub use detail::{
    CaptureDemand, ComparedKey, ComparedOption, DecidedBy, DetailReason, NeedReason, ScorePart,
};
pub use facts::{
    CaptureFacts, CombatFacts, CounterStatus, Exposure, HpChange, HpValue, KillChance, MoveFacts,
    ProductionFacts,
};
pub use json::MoveRequest;
pub use proposal::Proposal;
pub use reason::{DecisionReason, MissionReason, OperationReason, ProductionReason};
pub use strategy::{
    AssignedForce, AssignedUnit, Assignment, AttackAdvice, AttackPlan, AttackTarget, CaptureTarget,
    CaptureTime, DefenseTarget, HoldLineView, Holder, Landmark, LaterPurchase, OperationRef,
    OperationView, PlanChanges, Planned, Prize, ProductionPlan, Purchase, Region, Retargeted,
    RouteView, Saving, Shortfall, Strategy, Strike, UnfilledNeed, VictoryPlan,
};
pub use trial::PurchaseBasis;

/// 盤面の版。命令を実行するたびに 1 進む。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct BoardVersion(pub u64);

/// 助言の問い合わせに応えられない理由。
#[derive(Clone, Debug, thiserror::Error, PartialEq, Eq)]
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
    #[error("依頼の形が正しくありません: {0}")]
    InvalidRequest(String),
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
    planner: Planner,
    moves: MoveList,
    /// 今の版の、提案のほかに勧められる手
    alternatives: Option<Alternatives>,
    analysis: Option<BoardAnalysis>,
    strategy: Option<Strategy>,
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
            planner: Planner::default(),
            moves: MoveList::default(),
            alternatives: None,
            analysis: None,
            strategy: None,
        }
    }

    /// 対局側で実行した命令を控えの盤面にも適用し、版を 1 つ進める。
    pub fn observe(&mut self, commands: &[GameCommand]) {
        self.planner.observe(commands);
        self.mirror.apply(commands);
        self.moves.clear();
        self.alternatives = None;
        self.analysis = None;
        self.strategy = None;
        self.version.0 += 1;
    }

    /// 現在の盤面の版。
    pub fn version(&self) -> BoardVersion {
        self.version
    }

    /// V4 が次に打つ手を、実行せずに理由つきで返す。同じ版の間は同じ答えを返す。
    ///
    /// 計画は、聞かれた手番にだけ控えの盤面で立てる。
    pub fn propose(&mut self, real: &World) -> Result<&Proposal, AdvisorError> {
        self.ensure_playable(real)?;
        self.planner.propose(self.mirror.world_mut())
    }

    /// 手番の軍から見た今の盤面の分析。同じ版の間は同じ答えを返す。
    pub fn analyze(&mut self, real: &World) -> Result<&BoardAnalysis, AdvisorError> {
        self.ensure_playable(real)?;
        if self.analysis.is_none() {
            self.analysis =
                analysis::analyze(self.mirror.world_mut(), &mut self.moves, self.version);
        }
        self.analysis.as_ref().ok_or(AdvisorError::NoProposal)
    }

    /// V4 がこの手番に立てている、数手番先までの方針。同じ版の間は同じ答えを返す。
    ///
    /// 購入の見込みは使い捨ての盤面で求めるので、控えの盤面と、その後の提案は変わらない。
    pub fn strategy(&mut self, real: &World) -> Result<&Strategy, AdvisorError> {
        self.ensure_playable(real)?;
        if self.strategy.is_none() {
            let world = self.mirror.world_mut();
            let player = active_player(world).ok_or(AdvisorError::NoProposal)?;
            // 計画は、次の 1 手を考えるときに立つ
            let next = self.planner.propose(world)?.mv.clone();
            let previous = self.planner.previous_operations(player);
            self.strategy = Some(strategy::build(world, player, &next, previous));
        }
        self.strategy.as_ref().ok_or(AdvisorError::NoProposal)
    }

    /// 上位の候補を、事実を添えて返す。1 番目は [`Self::propose`] の手。`limit` は 1〜10 に丸める。
    pub fn candidates(
        &mut self,
        real: &World,
        limit: usize,
    ) -> Result<Vec<Candidate>, AdvisorError> {
        self.ensure_playable(real)?;
        let proposal = self.planner.propose(self.mirror.world_mut())?.clone();
        let ranked = self.alternatives(&proposal).candidates(&proposal, limit);
        let world = self.mirror.world_mut();
        ranked
            .into_iter()
            .map(|ranked| ranked.describe(world, &mut self.moves, self.version))
            .collect()
    }

    /// 1〜4 手を、事実を並べて比べる。5 手目以降は見ない。
    pub fn compare(
        &mut self,
        real: &World,
        moves: &[MoveInput],
    ) -> Result<Vec<ComparedMove>, AdvisorError> {
        self.ensure_playable(real)?;
        let moves = moves
            .iter()
            .take(compare::MAX_COMPARED)
            .map(|input| self.moves.resolve(input, self.version))
            .collect::<Result<Vec<_>, _>>()?;
        // 順位は、既定の件数の候補一覧のもの。提案できる手がなければ付けない
        let listed = match self.planner.propose(self.mirror.world_mut()) {
            Ok(proposal) => {
                let proposal = proposal.clone();
                self.alternatives(&proposal)
                    .candidates(&proposal, DEFAULT_CANDIDATES)
            }
            Err(_) => Vec::new(),
        };
        let world = self.mirror.world_mut();
        Ok(moves
            .into_iter()
            .map(|mv| {
                let rank = listed.iter().find(|c| c.mv == mv).map(|c| c.rank);
                self.moves.compare(world, self.version, mv, rank)
            })
            .collect())
    }

    /// 実行を頼まれた手を確かめ、対局へ送る命令を返す。盤面は変えない。
    /// `version` が今の版と違えば、手を見ずに断る。
    pub fn commands_for(
        &mut self,
        real: &World,
        input: &MoveInput,
        version: BoardVersion,
    ) -> Result<Vec<GameCommand>, AdvisorError> {
        if version != self.version {
            return Err(AdvisorError::StaleBoard {
                requested: version,
                current: self.version,
            });
        }
        self.ensure_playable(real)?;
        let mv = self.moves.resolve(input, version)?;
        let world = self.mirror.world_mut();
        moves::validate(world, &mv)?;
        let player = active_player(world).ok_or(AdvisorError::OutOfSync)?;
        Ok(mv.to_commands(player))
    }

    /// 控えの盤面。
    #[cfg(test)]
    fn board(&mut self) -> &World {
        self.mirror.world_mut()
    }

    /// 提案のほかに勧められる手。同じ版の間は使い回す。
    fn alternatives(&mut self, proposal: &Proposal) -> &Alternatives {
        let world = self.mirror.world_mut();
        self.alternatives
            .get_or_insert_with(|| Alternatives::collect(world, proposal))
    }

    /// 問い合わせに応えられる状態か。
    fn ensure_playable(&self, real: &World) -> Result<(), AdvisorError> {
        if real
            .get_resource::<MatchState>()
            .is_some_and(|state| state.game_over.is_some())
        {
            return Err(AdvisorError::GameOver);
        }
        self.check_sync(real)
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
