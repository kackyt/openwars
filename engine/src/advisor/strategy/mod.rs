//! 戦略。V4 がこの手番に立てている数手番先までの方針を、拠点ごとの一覧に組み立てる。
//!
//! V4 の計画にあるものと、計画にはないが盤面から言えるもの（`other_…`）を分けて返す。
//! 記録がない項目は、空にせず「計画なし」と返す。

mod attack;
mod operations;
mod purchases;
mod routes;
mod targets;

use std::cmp::Reverse;
use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use serde::Serialize;

use super::moves::{Cell, ProposedMove};
use super::proposal::KnownOperation;
use super::trial::{PurchaseBasis, TrialBoard};
use crate::ai::island_campaign::IslandCampaignPortfolio;
use crate::ai::islands::{IslandId, IslandMap};
use crate::ai::planning::decision::AdoptedTurnPortfolio;
use crate::ai::v4::capital_route::node_operation::area_powers;
use crate::ai::v4::victory_roadmap::{StrategicOperation, VictoryRoadmap, VictoryRoadmapRegistry};
use crate::components::{GridPosition, PlayerId, Property};
use crate::resources::{MatchState, Terrain};

pub use attack::{AttackAdvice, AttackPlan, AttackTarget, Landmark, Prize, Strike};
pub use operations::{
    AssignedForce, OperationRef, OperationView, PlanChanges, Retargeted, Shortfall, VictoryPlan,
};
pub use purchases::{LaterPurchase, ProductionPlan, Purchase, Saving, UnfilledNeed};
pub use routes::RouteView;
pub use targets::{
    AssignedUnit, Assignment, CaptureTarget, CaptureTime, DefenseTarget, HoldLineView, Holder,
};

/// 記録がない項目に付ける言葉。
const NO_PLAN: &str = "計画なし";

/// 前提。画面と LLM の両方に伝える。
const ASSUMPTIONS: [&str; 5] = [
    "V4 の計画は手番ごとに見直されます。手番数は今の見込みです",
    "占領完了までの手番数は、自軍は今の手番、敵は次の敵の手番を 1 と数えます。今の盤面の部隊が動かないものとし、輸送中の部隊は考えていません",
    "captures と defenses は特に重要な拠点だけで、敵の首都は captures に挙げません。V4 が部隊を向かわせているほかの拠点は assignments にあります",
    "attack は、まだ動いていない部隊がこの手番に攻撃できる敵だけを見て、敵をいちばん減らせる 1 か所です。dealt は全員で攻撃したときの見込みで、乱数で変わります。次の敵手番の反撃は考えていません",
    "regions の own と enemy は、at の周辺にいる部隊の費用 × HP の合計です。地域どうしは重なるので足し合わせられません。勝率ではなく、相性、地形、増援は考えていません",
];
const FINAL_PURCHASES: &str =
    "部隊は動き終わっているので、この手番の購入は V4 が実際に選ぶものです";
const ESTIMATED_PURCHASES: &str =
    "この手番の購入は、施設の上の部隊が近くへどくものとした見込みです。部隊が動くと変わります";

/// V4 の計画にある項目。計画がなければ、ないことを `note` で伝える。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Planned<T> {
    Planned { value: T },
    None { note: &'static str },
}

impl<T> Planned<T> {
    fn from_option(value: Option<T>) -> Self {
        value.map_or(Self::None { note: NO_PLAN }, |value| Self::Planned {
            value,
        })
    }

    /// 計画の中身。
    pub fn value(&self) -> Option<&T> {
        match self {
            Self::Planned { value } => Some(value),
            Self::None { .. } => None,
        }
    }
}

impl<T> Planned<Vec<T>> {
    /// 1 つもなければ「計画なし」にする。
    fn from_list(list: Vec<T>) -> Self {
        Self::from_option((!list.is_empty()).then_some(list))
    }
}

/// V4 が局地戦の単位にしている地域と、そこにいる両軍の戦力。
///
/// 地域どうしは重なるので、足し合わせても全体の戦力にはならない。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Region {
    /// 中心の要衝
    pub at: Cell,
    /// 集計した範囲
    pub cells: Vec<Cell>,
    /// 部隊の費用 × HP の合計（G）
    pub own: u64,
    pub enemy: u64,
    /// 両軍がいて、より激しい地域と重ならない。一覧に最初から出す
    pub featured: bool,
}

/// 地域の一覧。両軍のうち少ない方の戦力が大きい順（ぶつかり合いの激しい順）に並べる。
fn regions(board: &World, player: PlayerId) -> Vec<Region> {
    let mut areas = area_powers(board, player);
    areas.sort_unstable_by_key(|a| (Reverse(a.own.min(a.enemy)), a.anchor.y, a.anchor.x));
    let mut result: Vec<Region> = Vec::with_capacity(areas.len());
    for area in areas {
        let at = area.anchor.into();
        let cells: Vec<_> = area.cells.iter().copied().map(Cell::from).collect();
        // 先に選んだ地域と、どちらかが相手の中心を含むなら、同じ場所の言い換えとみなす
        let featured = area.own.min(area.enemy) > 0
            && !result
                .iter()
                .any(|r| r.featured && (r.cells.contains(&at) || cells.contains(&r.at)));
        result.push(Region {
            at,
            cells,
            own: area.own,
            enemy: area.enemy,
            featured,
        });
    }
    result
}

/// 手番の軍の戦略。
#[derive(Clone, PartialEq, Eq, Debug, Serialize)]
pub struct Strategy {
    /// 地域ごとの戦力。首都どうしが陸でつながっていないマップでは空
    pub regions: Vec<Region>,
    /// 首都へ向かう進路が複数ある場合だけ返す。
    pub routes: Vec<RouteView>,
    /// どこを攻めればよいか。1 か所だけ答える
    pub attack: AttackAdvice,
    pub victory: Planned<VictoryPlan>,
    /// 島や前線ごとの作戦。拠点の一覧からは `operation` の番号で引く
    pub operations: Planned<Vec<OperationView>>,
    /// 取ると特に有利になる拠点。V4 が占領役を向かわせている中から、重要な順に 3 か所まで
    pub captures: Planned<Vec<CaptureTarget>>,
    /// 取られると特に不利になる拠点。敵の占領役が次に取りに来るものを、重要な順に 3 か所まで
    pub defenses: Planned<Vec<DefenseTarget>>,
    /// V4 が拠点へ向かわせている部隊。上の一覧に挙げない拠点も含む
    pub assignments: Vec<Assignment>,
    /// 部隊で敵を止める線。小規模マップだけにある
    pub hold_line: Planned<HoldLineView>,
    pub production: Planned<ProductionPlan>,
    /// 前の手番の計画と比べた変化
    pub changes: Planned<PlanChanges>,
    pub assumptions: Vec<&'static str>,
}

/// 組み立てに使う、控えの盤面と V4 の計画。
struct Plan<'a> {
    world: &'a World,
    player: PlayerId,
    turn: u32,
    /// 行・列の順に引ける拠点
    properties: BTreeMap<(usize, usize), Property>,
    roadmap: Option<&'a VictoryRoadmap>,
    /// 有効な作戦。番号の順
    operations: Vec<&'a StrategicOperation>,
    /// この手番に採用した、島ごとの作戦
    portfolio: Option<&'a IslandCampaignPortfolio>,
    islands: Option<&'a IslandMap>,
}

impl<'a> Plan<'a> {
    fn read(world: &'a World, player: PlayerId) -> Self {
        let turn = world.resource::<MatchState>().current_turn_number.0;
        let registry = world.get_resource::<VictoryRoadmapRegistry>();
        Self {
            world,
            player,
            turn,
            properties: world
                .iter_entities()
                .filter_map(|e| Some((*e.get::<GridPosition>()?, *e.get::<Property>()?)))
                .map(|(at, property)| ((at.y, at.x), property))
                .collect(),
            // 前の手番までの記録が残っているだけなら、この手番の計画ではない
            roadmap: registry
                .and_then(|registry| registry.roadmap(player))
                .filter(|roadmap| roadmap.last_observed_turn == turn),
            operations: registry.map_or_else(Vec::new, |registry| {
                let mut operations = registry.operations_for(player);
                operations.retain(|op| op.active && op.last_observed_turn == turn);
                operations
            }),
            portfolio: world
                .get_resource::<AdoptedTurnPortfolio>()
                .and_then(|adopted| adopted.campaign_portfolio(player)),
            islands: world.get_resource::<IslandMap>(),
        }
    }

    fn property(&self, at: GridPosition) -> Option<&Property> {
        self.properties.get(&(at.y, at.x))
    }

    /// 自軍の拠点か。
    fn owns(&self, at: GridPosition) -> bool {
        self.property(at)
            .is_some_and(|property| property.owner_id == Some(self.player))
    }

    /// まだ自軍のものでない、占領できる拠点か。
    fn can_be_taken(&self, at: GridPosition) -> bool {
        self.property(at).is_some_and(|property| {
            property.owner_id != Some(self.player) && property.max_capture_points > 0
        })
    }

    /// 取りに行くよう勧める拠点か。首都は、取れば勝ちだと誰でも知っているので勧めない。
    fn is_worth_naming(&self, at: GridPosition) -> bool {
        self.can_be_taken(at)
            && self
                .property(at)
                .is_some_and(|property| property.terrain != Terrain::Capital)
    }

    fn island_of(&self, at: GridPosition) -> Option<IslandId> {
        self.islands?.get_island_at(&at).map(|island| island.id)
    }

    /// 拠点を受け持つ作戦。目標に挙げている作戦を先に、なければ同じ島の作戦を選ぶ。
    fn operation_at(&self, at: GridPosition) -> Option<&'a StrategicOperation> {
        let aims_at = |op: &&&StrategicOperation| op.objective_properties.contains(&at);
        let island = self.island_of(at);
        self.operations
            .iter()
            .find(aims_at)
            .or_else(|| {
                self.operations
                    .iter()
                    .find(|op| Some(op.island_id) == island)
            })
            .copied()
    }
}

/// 控えの盤面 `board` の計画から組み立てる。`next` は V4 の今の提案、`previous` は直前の
/// 自分の手番に有効だった作戦。
pub(super) fn build(
    board: &World,
    player: PlayerId,
    next: &ProposedMove,
    previous: Option<&[KnownOperation]>,
) -> Strategy {
    let plan = Plan::read(board, player);
    let mut trial = TrialBoard::copy_of(board);
    // 購入の見込みを求めると盤面が進むので、その前に調べる
    let attacks = attack::available(trial.world_mut(), player);
    let (basis, bought) = trial.purchases(player, next);
    let sites = targets::ProductionRange::observe(&plan);
    let targets = targets::find(&plan, &sites, trial.world());
    let mut assumptions = ASSUMPTIONS.to_vec();
    assumptions.push(match basis {
        PurchaseBasis::Final => FINAL_PURCHASES,
        PurchaseBasis::Estimate => ESTIMATED_PURCHASES,
    });
    Strategy {
        regions: regions(board, player),
        routes: routes::views(&plan),
        attack: attack::advise(&plan, &attacks, &sites, &targets.captures),
        victory: Planned::from_option(operations::victory(&plan)),
        operations: Planned::from_list(operations::views(&plan, previous, &targets.captures)),
        captures: Planned::from_list(targets.captures),
        defenses: Planned::from_list(targets.defenses),
        assignments: targets.assignments,
        hold_line: Planned::from_option(targets::hold_line(&plan)),
        production: Planned::from_option(purchases::plan(
            trial.world(),
            player,
            plan.turn,
            basis,
            bought,
        )),
        changes: previous.map_or(
            Planned::None {
                note: "前の手番の計画なし",
            },
            |previous| Planned::Planned {
                value: operations::changes(&plan, previous),
            },
        ),
        assumptions,
    }
}
