//! 地上戦闘部隊の任務特定、燃料余裕、代替戦力、野戦補給の有効性、閉塞影響の評価。
//!
//! CP0.6 での主な是正:
//! - Must 1: 任務到達可能なら帰還不能（`loses_last_safe_return`）でも `MissionReach` を立てない
//! - Must 2: 移動消費燃料は `shadow.rs` で実経路（`calculate_reachable_tile_costs_and_fuel`）から取得
//! - Must 3: `forward_min_fuel_within_budget`（1 部隊 1 回 BFS）に統合し、敵占有都市を明示除外、
//!   危険・占有拠点を含む下限距離で詳細評価を打ち切らない
//! - Must 4: 閉塞予防は同時点（`fuel <= max_movement`）に限定し、任務損害と閉塞損害を
//!   `max` で合成して代替不能 `1000` の降格（`850` 化）を防ぐ
//! - Must 5: 全軍 `BoardUnit::clone` 廃止、手番内距離場キャッシュの共有
//! - 🟡6・🟡7: `required_role_count` を収容枠 `frontline_capacity` から分離し、復帰手番見積りを整理

use super::fuel_path::{
    FuelPathResult, MovementProfile, compatible_own_resupply_bases, enemy_occupied_cells,
    forward_turn_aware_within_budget, min_adjacent_passable_cost, min_fuel_to_any,
    min_turns_and_fuel_to_any, predicted_cell_after_fuel, reverse_min_fuel_field,
};
use super::{Cell, FuelCost, FuelMargin, TurnCount, is_eligible_ground_combat_unit};
use crate::ai::context::board::{BoardUnit, PlayerBoard};
use crate::ai::squad::{MissionType, SquadManager};
use crate::ai::v4::capital_route::model::{CapitalRouteExecutionPhase, CapitalRoutePathRegistry};
use crate::ai::v4::maritime::threat::ThreatMap;
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, PlayerId, UnitStats};
use crate::resources::{DamageChart, Terrain, UnitType};
use crate::systems::movement::{OccupantInfo, calculate_reachable_tile_costs_and_fuel};
use crate::systems::turn_management::can_resupply_on_terrain;
use bevy_ecs::prelude::{Entity, World};
use serde::Serialize;
use std::cell::OnceCell;

/// 燃料・占有に基づく自走可否の区分（CP0.7 Must 1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) enum MobilityState {
    /// 燃料が完全に0。
    FuelZero,
    /// 燃料は正だが、隣接する全進入可能地形のコストに満たず通常移動できない。
    FuelImmobilizedPositive { min_adj_cost: Option<u32> },
    /// 燃料は足りるが、周囲が占有されていて動けない。
    OccupiedBlocked,
    /// 自走可能。
    Mobile,
}

impl MobilityState {
    pub(crate) fn is_fuel_immobilized(self) -> bool {
        matches!(self, Self::FuelZero | Self::FuelImmobilizedPositive { .. })
    }
}

/// 代替可能性を判定するための機能役割区分（兵種別の固定優先順位ではない）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub(crate) enum TacticalRole {
    /// 占領可能部隊（歩兵系）。
    Capture,
    /// 間接射撃部隊（自走砲・ロケットランチャー）。
    Indirect,
    /// 対空特化部隊（対空戦車・対空ミサイル）。
    AntiAir,
    /// その他の直接戦闘部隊（戦車・装甲車）。
    DirectCombat,
}

impl TacticalRole {
    pub(crate) fn from_stats(stats: &UnitStats) -> Self {
        if stats.can_capture {
            Self::Capture
        } else if stats.min_range > 1 {
            Self::Indirect
        } else if matches!(stats.unit_type, UnitType::AntiAir | UnitType::Missiles) {
            Self::AntiAir
        } else {
            Self::DirectCombat
        }
    }
}

/// 部隊の任務先の根拠。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) enum MissionSource {
    /// 首都攻略DAGの実行区間（`CapitalRouteCommitment`）。
    CapitalRoute { phase: String, objective: String },
    /// 所属 Squad の任務（`SquadManager`）。
    Squad { mission: String },
    /// 敵首都攻勢（GO）中の目標。
    AssaultObjective,
    /// 任務先が特定できない（要給油とはみなさない）。
    Unknown,
}

/// 特定された任務先。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnitMission {
    pub source: MissionSource,
    /// 任務で機能できる地点・地域のセル群。
    pub goals: Vec<Cell>,
    /// 任務の代表座標（ログ用）。
    pub representative: Option<Cell>,
    /// 同一の任務・役割を判定するためのキー（代替戦力評価・距離場キャッシュ用）。
    pub mission_key: Option<String>,
    /// 守備・保持・封鎖の任務か（既に到達していれば退かせない）。
    pub is_hold_role: bool,
    /// 任務の重要性（前衛・占領・攻撃等）。
    pub critical_role: bool,
    /// 当該任務で最低限必要な同一役割の部隊数（代替判定の閾値）。
    pub required_role_count: usize,
}

/// 給油需要の種別。本人の任務到達不足と、後続の閉塞回避は別々に記録する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) enum RefuelNeedKind {
    /// 本人の任務到達に燃料が不足。
    MissionReach,
    /// 停止による後続の閉塞・遅延回避。
    BlockagePrevention,
}

/// 給油不要・見送り理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) enum SkipReason {
    /// 任務が特定できない。
    MissionUnknown,
    /// すでに任務地点・地域に到達している（守備・封鎖・到達済み）。
    AlreadyAtMission,
    /// 給油なしで任務先まで到達可能（余裕 >= 0）。
    MissionReachableWithoutRefuel,
    /// 間に合う野戦補給が具体的に成立している。
    FieldResupplyOnTime,
    /// 到達可能な安全拠点はあるが、どの拠点から満タンにしても任務先に届かない。
    UnreachableEvenFull,
    /// 地形・敵によって任務先への経路自体が存在しない（燃料不足ではない）。
    MissionPathBlocked,
    /// 燃料0で拠点外のため自力移動できない。
    StrandedZeroFuel,
    /// 検討開始境界の外（実行可能拠点から十分遠い）。
    AboveReviewBoundary,
    /// 既に自軍の適合補給拠点上にいる。
    AlreadyOnOwnBase,
    /// 給油なしの回避策（退避停止等）で閉塞を解消できる。
    NonRefuelAvoidanceAvailable,
    /// 選ばれた通常移動だと任務から外れるが、同手番内に給油不要で維持できる代替通常移動がある。
    AlternativeNormalMoveAvailable,
    /// 給油しても安全な適合拠点に到達できない。
    NoSafeReachableBase,
}

/// 野戦補給の実現性評価結果。
#[derive(Debug, Clone, Serialize)]
pub(crate) struct FieldResupplyStatus {
    /// `field_resupply::committed_assignments` に記録があるか。
    pub has_record: bool,
    /// 記録が現在も有効で（輸送車生存・補給可・未拘束）、任務期限前に間に合うか。
    pub is_viable_and_on_time: bool,
    /// 担当輸送車の Entity ID（記録があれば）。
    pub truck_id: Option<u64>,
    /// 到着見込み手番。
    pub est_arrival_turns: Option<u32>,
    /// 判定理由。
    pub reason: String,
}

/// 閉塞評価結果（同時点・味方通過可・停止不可ルールによる局所反実仮想）。
#[derive(Debug, Clone, Default, Serialize)]
pub(crate) struct BlockageAssessment {
    /// 燃料切れが予想される停止マス。
    pub predicted_empty_cell: Option<(usize, usize)>,
    /// そのマスを占有し続けることで、1手番の合法停止先が悪化する後続味方の Entity ID。
    pub affected_allies: Vec<u64>,
    /// 生産口・揚陸先等の重要施設を塞ぐか。
    pub blocks_key_facility: bool,
    /// 敵施設を有効に封鎖中か（利点として考慮）。
    pub blocks_enemy_facility: bool,
    /// 給油なしの合法な退避先で閉塞を解消できるか。
    pub non_refuel_escape_available: bool,
    /// 給油によってのみ同時点の重要な閉塞・遅延を防げるか。
    pub requires_refuel_to_clear: bool,
    /// 燃料0になる前の事前予防検出（1行動以内: `fuel <= max_movement`）か。
    pub is_preemptive: bool,
    /// 判定根拠。
    pub note: String,
}

/// 1部隊についての給油需要評価結果。
#[derive(Debug, Clone)]
pub(crate) struct UnitRefuelEvaluation {
    pub entity: Entity,
    pub unit_type: String,
    pub role: TacticalRole,
    pub required_role_count: usize,
    pub mobility_state: MobilityState,
    pub position: Cell,
    pub fuel: u32,
    pub max_fuel: u32,
    pub max_movement: u32,
    pub hp: u32,
    pub unit_cost: u32,
    pub mission: UnitMission,
    /// 現在地から任務先までの必要燃料（到達可の場合）。
    pub mission_fuel_from_here: Option<FuelCost>,
    /// 現在地から任務先までの燃料余裕（符号保持）。
    pub mission_margin_from_here: Option<FuelMargin>,
    /// 現在地から安全な実行可能自軍補給拠点までの必要燃料。
    pub base_fuel_from_here: Option<FuelCost>,
    /// 検討開始境界（安全・空き・第2区間成立の拠点燃料 + `max_movement`）。
    pub review_boundary: Option<u32>,
    /// この部隊に割り当てられた通常候補終点（影実行では実際の決定先）の評価。
    #[allow(dead_code)]
    pub planned_dest: Option<Cell>,
    /// 実経路の消費燃料（推定不能なら None。直線距離で代用しない）。
    pub planned_step_fuel: Option<u32>,
    #[allow(dead_code)]
    pub mission_margin_after_dest: Option<FuelMargin>,
    #[allow(dead_code)]
    pub base_margin_after_dest: Option<FuelMargin>,
    /// 通常候補で安全な自軍帰還機会を失うか（再検討の契機のみ、給油必須理由ではない）。
    pub loses_last_safe_return: bool,
    /// 移動後の残燃料で正の残燃料自走不能（または燃料0）になるか。
    pub post_move_immobilized: bool,
    /// 選ばれた通常移動で任務から外れるが、同手番内に給油不要で維持できる代替通常移動先。
    pub alternative_normal_dest: Option<Cell>,
    /// 野戦補給の実現性。
    pub field_resupply: FieldResupplyStatus,
    /// 同一任務・同一役割で期限内に任務達成できる代替味方。
    pub replacement_ally_ids: Vec<Entity>,
    /// 閉塞評価。
    pub blockage: BlockageAssessment,
    /// 採用された需要種別（None なら都市枠を要求しない）。
    pub need_kind: Option<RefuelNeedKind>,
    /// 任務到達需要に加えて閉塞リスクも併発しているか。
    pub blockage_contributes: bool,
    /// 需要なし／見送り理由。
    pub skip_reason: Option<SkipReason>,
    /// 優先度用の回避可能損害スコア（`mission_damage.max(blockage_damage)`、二重計上・降格なし）。
    pub avoidable_damage: u32,
    /// 今手番を逃すと安全な自軍補給手段を失うか。
    pub last_chance_now: bool,
    /// 到達可能な安全拠点の候補。
    pub base_candidates: Vec<BaseCandidate>,
}

/// 候補補給拠点の個別評価。
#[derive(Debug, Clone, Serialize)]
pub(crate) struct BaseCandidate {
    pub cell: (usize, usize),
    pub terrain: String,
    pub fuel_cost: Option<u32>,
    pub est_turns: Option<u32>,
    /// 給油後にこの拠点から任務先へ必要な燃料（満タン検証用）。
    pub fuel_to_mission: Option<u32>,
    /// 任務到達目的で採用可能か（第2区間 <= max_fuel 必須）。
    pub feasible_for_mission: bool,
    /// 閉塞解消目的で採用可能か（第2区間不要）。
    pub feasible_for_blockage: bool,
    /// いずれかの目的で採用可能か（互換・ログ表示用）。
    pub feasible: bool,
    /// 除外理由（採用可能なら None）。
    pub reject_reason: Option<String>,
    /// 給油後に任務復帰までの概算手番（到着翌手番補給後すぐ出発）。
    pub mission_return_turns: Option<u32>,
}

impl BaseCandidate {
    pub(crate) fn feasible_for_need(&self, need_kind: Option<RefuelNeedKind>) -> bool {
        match need_kind {
            Some(RefuelNeedKind::MissionReach) => self.feasible_for_mission,
            Some(RefuelNeedKind::BlockagePrevention) => self.feasible_for_blockage,
            None => self.feasible,
        }
    }
}

/// 回避可能損害スコアの基本値（定数化・マジックナンバー禁止）。
const DAMAGE_IRREPLACEABLE_ROLE: u32 = 1000;
const DAMAGE_BLOCKAGE_CRITICAL: u32 = 850;
const DAMAGE_REPLACEABLE_DELAY: u32 = 250;

/// 手番内で共有できる距離場キャッシュ（敵占有ハッシュが変わった動的キャッシュのみ失効）。
#[derive(Default)]
pub(crate) struct MissionFieldCache {
    pub enemy_hash: u64,
    pub(super) base_fields: HashMap<MovementProfile, super::fuel_path::FuelField>,
    base_to_mission_cache: HashMap<BaseToMissionKey, Option<(FuelCost, TurnCount)>>,
    pub dynamic_fields: HashMap<(String, MovementProfile), super::fuel_path::FuelField>,
}

/// 第2区間（拠点→任務先）のターン考慮 Dijkstra 結果キャッシュのキー。
type BaseToMissionKey = (Cell, String, MovementProfile, u32);

/// 同一呼び出し内で共有する評価コンテキストとキャッシュ。
pub(crate) struct RefuelEvalContext<'a> {
    pub board: &'a PlayerBoard,
    pub occupancy: &'a HashMap<Cell, OccupantInfo>,
    external_threat: Option<&'a ThreatMap<'a>>,
    chart: Option<&'a DamageChart>,
    lazy_threat: OnceCell<ThreatMap<'a>>,
    pub player: PlayerId,
    pub squad_manager: Option<&'a SquadManager>,
    pub capital_routes: Option<&'a CapitalRoutePathRegistry>,
    pub assault_objective: Option<GridPosition>,
    pub field_resupply_records: HashMap<Entity, Entity>,
    pub transport_members: HashSet<Entity>,
    pub enemy_cells: HashSet<Cell>,
    /// 呼び出し単位または手番内で再利用する、敵考慮の任務逆方向距離場キャッシュ。
    mission_field_cache: &'a mut MissionFieldCache,
    /// `UnitType` ごとの適合自軍補給拠点リストキャッシュ。
    compatible_bases_cache: HashMap<UnitType, Vec<Cell>>,
    /// 代替通常移動の提案が見つかったとき、その部隊の給油需要を抑えるか。
    /// 旧影実行と実行モードCは抑える。実行モードBは代替を提案しないため抑えない。
    pub(crate) alt_suppresses_need: bool,
    /// 自軍の生産口へ新たに入る給油先・代替先を候補から外すか（実行モードB/Cのみ。旧影実行は外さない）。
    pub(crate) exclude_production_sites: bool,
}

impl<'a> RefuelEvalContext<'a> {
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        world: &'a World,
        board: &'a PlayerBoard,
        occupancy: &'a HashMap<Cell, OccupantInfo>,
        threat: &'a ThreatMap<'a>,
        player: PlayerId,
        field_resupply_records: HashMap<Entity, Entity>,
        mission_field_cache: &'a mut MissionFieldCache,
    ) -> Self {
        Self::build(
            world,
            board,
            occupancy,
            Some(threat),
            None,
            player,
            field_resupply_records,
            mission_field_cache,
        )
    }

    /// 脅威マップを実際に参照されるまで遅延構築するコンストラクタ（shadow 用）。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new_lazy_threat(
        world: &'a World,
        board: &'a PlayerBoard,
        occupancy: &'a HashMap<Cell, OccupantInfo>,
        chart: &'a DamageChart,
        player: PlayerId,
        field_resupply_records: HashMap<Entity, Entity>,
        mission_field_cache: &'a mut MissionFieldCache,
    ) -> Self {
        Self::build(
            world,
            board,
            occupancy,
            None,
            Some(chart),
            player,
            field_resupply_records,
            mission_field_cache,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        world: &'a World,
        board: &'a PlayerBoard,
        occupancy: &'a HashMap<Cell, OccupantInfo>,
        external_threat: Option<&'a ThreatMap<'a>>,
        chart: Option<&'a DamageChart>,
        player: PlayerId,
        field_resupply_records: HashMap<Entity, Entity>,
        mission_field_cache: &'a mut MissionFieldCache,
    ) -> Self {
        let squad_manager = world.get_resource::<SquadManager>();
        let capital_routes = world.get_resource::<CapitalRoutePathRegistry>();
        let assault_objective = crate::ai::assault_decision::assault_objective(world, player);
        let transport_members = super::transport_squad_entities(squad_manager, player);
        let enemy_cells = enemy_occupied_cells(board, player);
        // 敵位置集合が変わっていれば動的距離場キャッシュを失効する。
        let ehash = hash_cells(&enemy_cells);
        if mission_field_cache.enemy_hash != ehash {
            mission_field_cache.enemy_hash = ehash;
            mission_field_cache.dynamic_fields.clear();
            mission_field_cache.base_fields.clear();
            mission_field_cache.base_to_mission_cache.clear();
        }
        Self {
            board,
            occupancy,
            external_threat,
            chart,
            lazy_threat: OnceCell::new(),
            player,
            squad_manager,
            capital_routes,
            assault_objective,
            field_resupply_records,
            transport_members,
            enemy_cells,
            mission_field_cache,
            compatible_bases_cache: HashMap::default(),
            alt_suppresses_need: true,
            exclude_production_sites: false,
        }
    }

    /// 必要時のみ ThreatMap を構築して対象セルの被ダメージ期待値を返す。
    pub(crate) fn threat_damage_hp(&self, unit: &BoardUnit, cell: Cell) -> u32 {
        if let Some(t) = self.external_threat {
            return t.damage_hp(unit, cell);
        }
        let chart = self
            .chart
            .expect("lazy threat requires DamageChart reference");
        let threat = self
            .lazy_threat
            .get_or_init(|| ThreatMap::new(self.board, chart, self.occupancy, self.player));
        threat.damage_hp(unit, cell)
    }

    fn compatible_bases(&mut self, unit: &BoardUnit) -> Vec<Cell> {
        let ut = unit.stats.unit_type;
        if let Some(cached) = self.compatible_bases_cache.get(&ut) {
            return cached.clone();
        }
        let bases = compatible_own_resupply_bases(self.board, unit);
        self.compatible_bases_cache.insert(ut, bases.clone());
        bases
    }

    fn base_distance_field(&mut self, unit: &BoardUnit) -> &super::fuel_path::FuelField {
        let profile = MovementProfile::from_unit(unit);
        if !self.mission_field_cache.base_fields.contains_key(&profile) {
            let bases = self.compatible_bases(unit);
            let field = reverse_min_fuel_field(
                &self.board.map,
                &self.board.registry,
                profile.movement_type,
                profile.max_movement,
                &bases,
                Some(&self.enemy_cells),
            );
            self.mission_field_cache.base_fields.insert(profile, field);
        }
        self.mission_field_cache
            .base_fields
            .get(&profile)
            .expect("inserted right above")
    }

    /// 敵占有を考慮した、特定任務目標集合への逆方向最少燃料距離場（O(V)・手番内キャッシュ）。
    pub(crate) fn mission_distance_field(
        &mut self,
        mission_key: &str,
        goals: &[Cell],
        profile: MovementProfile,
    ) -> &super::fuel_path::FuelField {
        let key = (mission_key.to_owned(), profile);
        if !self.mission_field_cache.dynamic_fields.contains_key(&key) {
            let field = reverse_min_fuel_field(
                &self.board.map,
                &self.board.registry,
                profile.movement_type,
                profile.max_movement,
                goals,
                Some(&self.enemy_cells),
            );
            self.mission_field_cache
                .dynamic_fields
                .insert(key.clone(), field);
        }
        self.mission_field_cache
            .dynamic_fields
            .get(&key)
            .expect("inserted right above")
    }
}

fn hash_cells(cells: &HashSet<Cell>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut sorted: Vec<Cell> = cells.iter().copied().collect();
    sorted.sort_unstable();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    sorted.hash(&mut hasher);
    hasher.finish()
}

/// 1部隊の任務と根拠・必要役割数を解決する。
pub(crate) fn resolve_unit_mission(
    entity: Entity,
    stats: &crate::components::UnitStats,
    player: PlayerId,
    squad_manager: Option<&SquadManager>,
    capital_routes: Option<&CapitalRoutePathRegistry>,
    assault_objective: Option<GridPosition>,
) -> UnitMission {
    // 1. 首都攻略DAG（CapitalRouteCommitment）を最優先で参照。
    if let (Some(manager), Some(registry)) = (squad_manager, capital_routes)
        && let Some(squad) = manager
            .squads
            .iter()
            .find(|s| s.plan.owner_id == Some(player) && s.members.contains(&entity))
        && let Some(commitment) = registry.commitments.get(&squad.id)
        && commitment.player_id == player
    {
        let mut goals = match commitment.phase {
            CapitalRouteExecutionPhase::Hold
            | CapitalRouteExecutionPhase::Stage
            | CapitalRouteExecutionPhase::Supply => {
                vec![(commitment.execution_target.x, commitment.execution_target.y)]
            }
            CapitalRouteExecutionPhase::Advance => {
                if !commitment.capture_targets.is_empty() && stats.can_capture {
                    commitment
                        .capture_targets
                        .iter()
                        .map(|p| (p.x, p.y))
                        .collect()
                } else {
                    vec![(commitment.execution_target.x, commitment.execution_target.y)]
                }
            }
        };
        // 捕捉対象は集合として比較し、同じ実行先でも異なる目標の距離場を混用しない。
        goals.sort_unstable();
        goals.dedup();
        let is_hold_role = commitment.phase == CapitalRouteExecutionPhase::Hold;
        let critical_role =
            commitment.phase == CapitalRouteExecutionPhase::Advance || stats.can_capture;
        // 収容上限（frontline_capacity）は必要数そのものではないため丸めて転用しない。
        // ここでは「当該役割を欠くと成立しない最低枠」として 1 を基本にする。
        return UnitMission {
            source: MissionSource::CapitalRoute {
                phase: format!("{:?}", commitment.phase),
                objective: format!("{:?}", commitment.objective),
            },
            representative: Some((commitment.execution_target.x, commitment.execution_target.y)),
            mission_key: Some(format!(
                "dag:{:?}:{}:{}:{goals:?}",
                commitment.route, commitment.execution_target.x, commitment.execution_target.y
            )),
            goals,
            is_hold_role,
            critical_role,
            required_role_count: 1,
        };
    }

    // 2. 所属 Squad の任務を参照。
    if let Some(manager) = squad_manager
        && let Some(squad) = manager
            .squads
            .iter()
            .find(|s| s.plan.owner_id == Some(player) && s.members.contains(&entity))
    {
        let target = squad.plan.target.map(|p| (p.x, p.y));
        let is_hold_role = matches!(
            squad.plan.mission_type,
            MissionType::Defense | MissionType::Reserve
        );
        let critical_role = matches!(
            squad.plan.mission_type,
            MissionType::Attack | MissionType::Capture
        );
        if let Some(goal) = target {
            return UnitMission {
                source: MissionSource::Squad {
                    mission: format!("{:?}", squad.plan.mission_type),
                },
                goals: vec![goal],
                representative: Some(goal),
                mission_key: Some(format!(
                    "squad:{:?}:{}:{}",
                    squad.plan.mission_type, goal.0, goal.1
                )),
                is_hold_role,
                critical_role,
                required_role_count: 1,
            };
        }
    }

    // 3. 敵首都攻勢（GO）中ならその目標座標。
    if let Some(obj) = assault_objective {
        let goal = (obj.x, obj.y);
        return UnitMission {
            source: MissionSource::AssaultObjective,
            goals: vec![goal],
            representative: Some(goal),
            mission_key: Some(format!("assault:{}:{}", goal.0, goal.1)),
            is_hold_role: false,
            critical_role: true,
            required_role_count: 1,
        };
    }

    UnitMission {
        source: MissionSource::Unknown,
        goals: Vec::new(),
        representative: None,
        mission_key: None,
        is_hold_role: false,
        critical_role: false,
        required_role_count: 1,
    }
}

/// 記録されている野戦補給割当が「現在も有効で期限前に間に合うか」を確認する。
pub(crate) fn evaluate_field_resupply(
    ctx: &RefuelEvalContext<'_>,
    unit: &BoardUnit,
    mission_turns: Option<TurnCount>,
) -> FieldResupplyStatus {
    let truck_opt = ctx
        .field_resupply_records
        .iter()
        .find_map(|(&truck, &target)| (target == unit.entity).then_some(truck));
    let Some(truck_entity) = truck_opt else {
        return FieldResupplyStatus {
            has_record: false,
            is_viable_and_on_time: false,
            truck_id: None,
            est_arrival_turns: None,
            reason: "no_assignment".to_owned(),
        };
    };
    let Some(truck) = ctx
        .board
        .units
        .iter()
        .find(|u| u.entity == truck_entity && u.owner == ctx.player && u.is_deployed())
    else {
        return FieldResupplyStatus {
            has_record: true,
            is_viable_and_on_time: false,
            truck_id: Some(truck_entity.to_bits()),
            est_arrival_turns: None,
            reason: "truck_missing_or_destroyed".to_owned(),
        };
    };
    if truck.health.is_none_or(|hp| hp == 0) || truck.fuel.is_none_or(|f| f == 0) {
        return FieldResupplyStatus {
            has_record: true,
            is_viable_and_on_time: false,
            truck_id: Some(truck_entity.to_bits()),
            est_arrival_turns: None,
            reason: "truck_disabled_or_empty".to_owned(),
        };
    }
    if truck.cargo.is_some_and(|cargo| cargo.loaded > 0) {
        return FieldResupplyStatus {
            has_record: true,
            is_viable_and_on_time: false,
            truck_id: Some(truck_entity.to_bits()),
            est_arrival_turns: None,
            reason: "truck_carrying_cargo".to_owned(),
        };
    }
    let adj_goals: Vec<Cell> = ctx.board.map.get_adjacent(unit.position.x, unit.position.y);
    match min_fuel_to_any(
        &ctx.board.map,
        &ctx.board.registry,
        truck.stats.movement_type,
        truck.stats.max_movement,
        (truck.position.x, truck.position.y),
        &adj_goals,
        Some(&ctx.enemy_cells),
    ) {
        FuelPathResult::Unreachable => FieldResupplyStatus {
            has_record: true,
            is_viable_and_on_time: false,
            truck_id: Some(truck_entity.to_bits()),
            est_arrival_turns: None,
            reason: "truck_path_unreachable".to_owned(),
        },
        FuelPathResult::Reachable {
            fuel, est_turns, ..
        } => {
            let truck_fuel = truck.fuel.unwrap_or(0);
            if fuel.0 > truck_fuel {
                return FieldResupplyStatus {
                    has_record: true,
                    is_viable_and_on_time: false,
                    truck_id: Some(truck_entity.to_bits()),
                    est_arrival_turns: Some(est_turns.0),
                    reason: "truck_insufficient_fuel".to_owned(),
                };
            }
            let on_time = mission_turns.is_some_and(|deadline| est_turns.0 <= deadline.0.max(1));
            FieldResupplyStatus {
                has_record: true,
                is_viable_and_on_time: on_time,
                truck_id: Some(truck_entity.to_bits()),
                est_arrival_turns: Some(est_turns.0),
                reason: if on_time {
                    "viable_on_time".to_owned()
                } else {
                    "arrives_too_late".to_owned()
                },
            }
        }
    }
}

/// 同一任務・同一 `TacticalRole` を期限までに担える代替味方（残燃料十分）を探す。
fn find_replacement_allies(
    ctx: &mut RefuelEvalContext<'_>,
    unit: &BoardUnit,
    role: TacticalRole,
    mission: &UnitMission,
    mission_map: &HashMap<Entity, UnitMission>,
    deadline_turns: Option<TurnCount>,
) -> Vec<Entity> {
    let Some(ref key) = mission.mission_key else {
        return Vec::new();
    };
    let mut candidates: Vec<(Entity, Cell, u32, MovementProfile)> = Vec::new();
    for other in &ctx.board.units {
        if other.entity == unit.entity
            || !is_eligible_ground_combat_unit(other, ctx.player, &ctx.transport_members)
        {
            continue;
        }
        if TacticalRole::from_stats(&other.stats) != role {
            continue;
        }
        let same_mission = mission_map
            .get(&other.entity)
            .and_then(|m| m.mission_key.as_ref())
            == Some(key);
        if !same_mission {
            continue;
        }
        let other_fuel = other.fuel.unwrap_or(0);
        if other_fuel == 0 {
            continue;
        }
        candidates.push((
            other.entity,
            (other.position.x, other.position.y),
            other_fuel,
            MovementProfile::from_unit(other),
        ));
    }

    let mut replacements = Vec::new();
    for (other_entity, other_pos, other_fuel, profile) in candidates {
        // まず逆方向距離場キャッシュで下限足切り（O(1)）。
        let field = ctx.mission_distance_field(key, &mission.goals, profile);
        let Some(&(lb_fuel, _)) = field.get(&other_pos) else {
            continue;
        };
        if lb_fuel.0 > other_fuel {
            continue;
        }
        // 最終判定は手番ごとの使い残しを考慮し、同一経路で燃料予算・手番期限を同時検証。
        if let Some((_, est_turns)) = min_turns_and_fuel_to_any(
            &ctx.board.map,
            &ctx.board.registry,
            profile.movement_type,
            profile.max_movement,
            other_pos,
            &mission.goals,
            other_fuel,
            Some(&ctx.enemy_cells),
        ) && deadline_turns.is_some_and(|d| est_turns.0 <= d.0 + 1)
        {
            replacements.push(other_entity);
        }
    }
    replacements.sort_by_key(|e| e.to_bits());
    replacements
}

/// 停止による閉塞影響を **同時点・味方通過可・停止不可** ルールで局所反実仮想評価する（Must 4）。
///
/// - **同時点のみ優先対象**: 1 行動以内（`fuel <= max_movement`）に燃料切れで停止し得る部隊だけを
///   比較し、数手先の予想停止と現在の後続到達範囲の比較は行わない（`deferred_far_prediction`）。
fn evaluate_blockage(
    ctx: &mut RefuelEvalContext<'_>,
    unit: &BoardUnit,
    planned_dest: Option<Cell>,
    predicted_empty: Option<Cell>,
    is_preemptive: bool,
    mission_map: &HashMap<Entity, UnitMission>,
) -> BlockageAssessment {
    let stop_cell = predicted_empty
        .or(planned_dest)
        .unwrap_or((unit.position.x, unit.position.y));
    let mut assessment = BlockageAssessment {
        predicted_empty_cell: predicted_empty,
        is_preemptive,
        ..Default::default()
    };

    if let Some(prop) = ctx
        .board
        .properties
        .iter()
        .find(|p| (p.position.x, p.position.y) == stop_cell)
    {
        if prop.owner.is_some() && prop.owner != Some(ctx.player) {
            assessment.blocks_enemy_facility = true;
        }
        if prop.owner == Some(ctx.player)
            && matches!(
                prop.terrain,
                Terrain::Factory | Terrain::Port | Terrain::Airport | Terrain::Capital
            )
        {
            assessment.blocks_key_facility = true;
        }
    }

    let Some(empty_cell) = predicted_empty else {
        assessment.note = if assessment.blocks_key_facility {
            "on_own_key_facility_not_empty".to_owned()
        } else {
            "no_same_turn_empty_stop".to_owned()
        };
        return assessment;
    };

    let nearby_allies: Vec<(&BoardUnit, UnitMission)> = ctx
        .board
        .units
        .iter()
        .filter(|ally| {
            ally.entity != unit.entity
                && ally.owner == ctx.player
                && ally.is_deployed()
                && ally.health.is_some_and(|h| h > 0)
                && ctx.board.map.distance(
                    ally.position.x,
                    ally.position.y,
                    empty_cell.0,
                    empty_cell.1,
                ) <= ally.stats.max_movement + 1
        })
        .filter_map(|ally| {
            let am = mission_map.get(&ally.entity)?;
            (!am.goals.is_empty()).then(|| (ally, am.clone()))
        })
        .collect();

    if !nearby_allies.is_empty() {
        let mut occ_without = ctx.occupancy.clone();
        occ_without.remove(&empty_cell);
        let mut occ_with = occ_without.clone();
        occ_with.insert(
            empty_cell,
            OccupantInfo {
                player_id: ctx.player,
                unit_type: unit.stats.unit_type,
                is_transport: false,
                free_slots: 0,
                loadable_types: Vec::new(),
            },
        );

        for (ally, ally_mission) in &nearby_allies {
            let blocks_goal = ally_mission.goals.contains(&empty_cell);
            let start = (ally.position.x, ally.position.y);
            let ally_fuel = ally.fuel.unwrap_or(0);
            let profile = MovementProfile::from_unit(ally);
            let mkey = ally_mission.mission_key.as_deref().unwrap_or("unknown");

            let reach_without = calculate_reachable_tile_costs_and_fuel(
                &ctx.board.map,
                &occ_without,
                start,
                ally.stats.movement_type,
                ally.stats.max_movement,
                ally_fuel,
                ctx.player,
                ally.stats.unit_type,
                &ctx.board.registry,
            );
            if !reach_without.contains_key(&empty_cell) {
                continue;
            }
            let reach_with = calculate_reachable_tile_costs_and_fuel(
                &ctx.board.map,
                &occ_with,
                start,
                ally.stats.movement_type,
                ally.stats.max_movement,
                ally_fuel,
                ctx.player,
                ally.stats.unit_type,
                &ctx.board.registry,
            );
            let mfield = ctx.mission_distance_field(mkey, &ally_mission.goals, profile);
            let best_without = reach_without
                .keys()
                .filter_map(|c| mfield.get(c).map(|(f, _)| f.0))
                .min();
            let best_with = reach_with
                .keys()
                .filter_map(|c| mfield.get(c).map(|(f, _)| f.0))
                .min();
            let delayed = match (best_without, best_with) {
                (Some(_), None) => true,
                (Some(d0), Some(d1)) => d1 > d0,
                _ => blocks_goal,
            };
            if delayed {
                assessment.affected_allies.push(ally.entity.to_bits());
            }
        }
        assessment.affected_allies.sort_unstable();
    }

    if assessment.affected_allies.is_empty() && !assessment.blocks_key_facility {
        assessment.note = "no_downstream_delay".to_owned();
        return assessment;
    }

    let current_fuel = unit.fuel.unwrap_or(0);
    let hp = unit.health.unwrap_or(0);
    if current_fuel > 0 {
        let adj = ctx.board.map.get_adjacent(unit.position.x, unit.position.y);
        let escape_exists = adj.into_iter().any(|cell| {
            if cell == empty_cell || ctx.occupancy.contains_key(&cell) {
                return false;
            }
            let Some(terrain) = ctx.board.map.get_terrain(cell.0, cell.1) else {
                return false;
            };
            if super::fuel_path::passable_step_cost(
                &ctx.board.registry,
                unit.stats.movement_type,
                unit.stats.max_movement,
                terrain,
            )
            .is_none()
            {
                return false;
            }
            ctx.threat_damage_hp(unit, cell) < hp
                && !ctx.board.properties.iter().any(|p| {
                    (p.position.x, p.position.y) == cell
                        && p.owner == Some(ctx.player)
                        && matches!(
                            p.terrain,
                            Terrain::Factory | Terrain::Port | Terrain::Airport
                        )
                })
        });
        assessment.non_refuel_escape_available = escape_exists;
    }

    assessment.requires_refuel_to_clear = (!assessment.affected_allies.is_empty()
        || assessment.blocks_key_facility)
        && !assessment.non_refuel_escape_available;
    assessment.note = if assessment.requires_refuel_to_clear {
        if is_preemptive {
            "preemptive_refuel_needed_to_avoid_blockage".to_owned()
        } else {
            "refuel_needed_to_avoid_blockage".to_owned()
        }
    } else {
        "escape_available_without_refuel".to_owned()
    };
    assessment
}

/// 給油検討対象になり得る未行動の対象地上戦闘部隊を評価する（全軍 clone なし）。
/// `planned_moves`: `Entity -> (dest_cell, Option<actual_step_fuel>)`（推定不能時は `None`）。
pub(crate) fn evaluate_all_ground_units(
    ctx: &mut RefuelEvalContext<'_>,
    planned_moves: &HashMap<Entity, (Cell, Option<u32>)>,
) -> Vec<UnitRefuelEvaluation> {
    // Entity インデックスのみで参照し、BoardUnit の不要な clone を排除する。
    let eligible_indices: Vec<usize> = ctx
        .board
        .units
        .iter()
        .enumerate()
        .filter(|(_, u)| is_eligible_ground_combat_unit(u, ctx.player, &ctx.transport_members))
        .map(|(idx, _)| idx)
        .collect();

    let mut mission_map: HashMap<Entity, UnitMission> = HashMap::default();
    for &idx in &eligible_indices {
        let u = &ctx.board.units[idx];
        let m = resolve_unit_mission(
            u.entity,
            &u.stats,
            ctx.player,
            ctx.squad_manager,
            ctx.capital_routes,
            ctx.assault_objective,
        );
        mission_map.insert(u.entity, m);
    }

    let mut evaluations = Vec::new();
    for idx in eligible_indices {
        let unit_entity = ctx.board.units[idx].entity;
        let is_unacted = ctx.board.units[idx].action_completed == Some(false);
        let is_planned = planned_moves.contains_key(&unit_entity);
        if !is_unacted && !is_planned {
            continue;
        }
        let mission = mission_map
            .get(&unit_entity)
            .expect("mission precomputed")
            .clone();
        let eval = evaluate_single_unit(
            ctx,
            idx,
            &mission,
            &mission_map,
            planned_moves.get(&unit_entity).copied(),
            None,
        );
        evaluations.push(eval);
    }
    evaluations.sort_by_key(|e| e.entity.to_bits());
    evaluations
}

/// 本人1両だけを対象に通常移動後を含む差分評価を行う（全軍再評価を行わない）。
pub(crate) fn evaluate_single_ground_unit(
    ctx: &mut RefuelEvalContext<'_>,
    entity: Entity,
    planned: Option<(Cell, Option<u32>)>,
    reachable_tiles: Option<&std::collections::BTreeMap<Cell, (u32, u32)>>,
) -> Option<UnitRefuelEvaluation> {
    let eligible_indices: Vec<usize> = ctx
        .board
        .units
        .iter()
        .enumerate()
        .filter(|(_, u)| is_eligible_ground_combat_unit(u, ctx.player, &ctx.transport_members))
        .map(|(idx, _)| idx)
        .collect();
    let unit_idx = ctx.board.units.iter().position(|u| u.entity == entity)?;
    if !eligible_indices.contains(&unit_idx) {
        return None;
    }
    let mut mission_map: HashMap<Entity, UnitMission> = HashMap::default();
    for &idx in &eligible_indices {
        let u = &ctx.board.units[idx];
        let m = resolve_unit_mission(
            u.entity,
            &u.stats,
            ctx.player,
            ctx.squad_manager,
            ctx.capital_routes,
            ctx.assault_objective,
        );
        mission_map.insert(u.entity, m);
    }
    let mission = mission_map.get(&entity)?.clone();
    Some(evaluate_single_unit(
        ctx,
        unit_idx,
        &mission,
        &mission_map,
        planned,
        reachable_tiles,
    ))
}

/// 1部隊の給油需要と候補拠点を詳細に評価する。
fn evaluate_single_unit(
    ctx: &mut RefuelEvalContext<'_>,
    unit_idx: usize,
    mission: &UnitMission,
    mission_map: &HashMap<Entity, UnitMission>,
    planned: Option<(Cell, Option<u32>)>,
    reachable_tiles: Option<&std::collections::BTreeMap<Cell, (u32, u32)>>,
) -> UnitRefuelEvaluation {
    let unit = ctx.board.units[unit_idx].clone();
    let pos = (unit.position.x, unit.position.y);
    let fuel = unit.fuel.unwrap_or(0);
    let max_fuel = unit.stats.max_fuel;
    let max_movement = unit.stats.max_movement;
    let hp = unit.health.unwrap_or(0);
    let unit_cost = unit.stats.cost;
    let role = TacticalRole::from_stats(&unit.stats);
    let profile = MovementProfile::from_unit(&unit);
    let (planned_dest, planned_step_fuel) = match planned {
        Some((cell, used)) => (Some(cell), used),
        None => (None, None),
    };

    let already_on_own_base = ctx.board.properties.iter().any(|p| {
        (p.position.x, p.position.y) == pos
            && p.owner == Some(ctx.player)
            && can_resupply_on_terrain(&ctx.board.registry, unit.stats.unit_type, p.terrain)
    });

    // Must 1: 燃料0だけでなく、正の燃料でも隣接全地形コスト未満の自走不能を検出。
    let min_adj_cost = min_adjacent_passable_cost(
        &ctx.board.map,
        &ctx.board.registry,
        profile.movement_type,
        profile.max_movement,
        pos,
    );
    let has_free_passable_adj = ctx
        .board
        .map
        .get_adjacent(pos.0, pos.1)
        .into_iter()
        .any(|c| {
            !ctx.occupancy.contains_key(&c)
                && ctx
                    .board
                    .map
                    .get_terrain(c.0, c.1)
                    .and_then(|t| {
                        super::fuel_path::passable_step_cost(
                            &ctx.board.registry,
                            profile.movement_type,
                            profile.max_movement,
                            t,
                        )
                    })
                    .is_some()
        });
    let mobility_state = if fuel == 0 {
        MobilityState::FuelZero
    } else if min_adj_cost.is_none_or(|c| fuel < c) {
        MobilityState::FuelImmobilizedPositive { min_adj_cost }
    } else if !has_free_passable_adj {
        MobilityState::OccupiedBlocked
    } else {
        MobilityState::Mobile
    };
    let is_fuel_immobilized = mobility_state.is_fuel_immobilized();

    // 逆方向距離場キャッシュで現在地・候補終点から任務先への最少燃料を取得（O(1)）。
    let (mission_fuel_from_here, mission_margin_after_dest) = if let Some(ref mkey) =
        mission.mission_key
        && !mission.goals.is_empty()
    {
        let mfield = ctx.mission_distance_field(mkey, &mission.goals, profile);
        let here = mfield.get(&pos).copied();
        let after = planned.and_then(|(dest, used_opt)| {
            let used = used_opt?;
            mfield
                .get(&dest)
                .map(|(f, _)| FuelMargin(fuel as i32 - used as i32 - f.0 as i32))
        });
        (here.map(|(f, _)| f), after)
    } else {
        (None, None)
    };
    let mission_margin_from_here =
        mission_fuel_from_here.map(|f| FuelMargin(fuel as i32 - f.0 as i32));

    let base_fuel_lb = ctx.base_distance_field(&unit).get(&pos).map(|(f, _)| f.0);
    let base_margin_after_dest = planned.and_then(|(dest, used_opt)| {
        let used = used_opt?;
        ctx.base_distance_field(&unit)
            .get(&dest)
            .map(|(f, _)| FuelMargin(fuel as i32 - used as i32 - f.0 as i32))
    });
    let loses_last_safe_return = base_fuel_lb.is_some_and(|bf| bf <= fuel)
        && base_margin_after_dest.is_some_and(|m| m.0 < 0);

    // 移動先での自走不能（燃料0または正の残燃料で隣接コスト未満）。
    let post_move_immobilized = if let Some((dest, Some(used))) = planned {
        let on_own_base_at_dest = ctx.board.properties.iter().any(|p| {
            (p.position.x, p.position.y) == dest
                && p.owner == Some(ctx.player)
                && can_resupply_on_terrain(&ctx.board.registry, unit.stats.unit_type, p.terrain)
        });
        if on_own_base_at_dest {
            false
        } else {
            let rem = fuel.saturating_sub(used);
            if rem == 0 {
                true
            } else {
                let adj_min = min_adjacent_passable_cost(
                    &ctx.board.map,
                    &ctx.board.registry,
                    profile.movement_type,
                    profile.max_movement,
                    dest,
                );
                adj_min.is_none_or(|c| rem < c)
            }
        }
    } else {
        false
    };

    // 閉塞評価の時間軸合わせ（Must 4）＋正の燃料での自走不能（Must 1）。
    let same_turn_empty_candidate = if is_fuel_immobilized && !already_on_own_base {
        (Some(pos), false)
    } else if let Some((dest, Some(used))) = planned
        && fuel <= used
    {
        (Some(dest), true)
    } else if post_move_immobilized && let Some((dest, _)) = planned {
        (Some(dest), true)
    } else if fuel > 0
        && fuel <= max_movement
        && !already_on_own_base
        && mission_margin_from_here.is_some_and(|m| m.0 < 0)
        && !mission.goals.is_empty()
    {
        let cell = predicted_cell_after_fuel(
            &ctx.board.map,
            &ctx.board.registry,
            profile.movement_type,
            profile.max_movement,
            pos,
            &mission.goals,
            fuel,
            Some(&ctx.enemy_cells),
        );
        (cell, true)
    } else {
        (None, false)
    };

    let blockage = if same_turn_empty_candidate.0.is_some() {
        evaluate_blockage(
            ctx,
            &unit,
            planned_dest,
            same_turn_empty_candidate.0,
            same_turn_empty_candidate.1,
            mission_map,
        )
    } else {
        BlockageAssessment::default()
    };

    // 選ばれた通常移動で任務到達可能→不能に落ちる場合、同手番内に安全・給油不要で維持できる代替通常終点を探す。
    let alternative_normal_dest = if mission_margin_from_here.is_some_and(|m| m.0 >= 0)
        && mission_margin_after_dest.is_some_and(|m| m.0 < 0)
        && let Some(reachable) = reachable_tiles
        && let Some(ref mkey) = mission.mission_key
        && !mission.goals.is_empty()
    {
        // 先に距離場から候補マスごとの必要燃料を抽出して `ctx` の可変借用を解放する。
        let cand_fuels: Vec<(Cell, u32, u32)> = {
            let mfield = ctx.mission_distance_field(mkey, &mission.goals, profile);
            reachable
                .iter()
                .filter_map(|(&cand, &(_mp, used))| {
                    if cand == pos || Some(cand) == planned_dest || used > fuel {
                        return None;
                    }
                    let &(mf, _) = mfield.get(&cand)?;
                    let rem = fuel - used;
                    (rem >= mf.0).then_some((cand, mf.0, rem))
                })
                .collect()
        };
        let mut best: Option<(u32, u32, Cell)> = None;
        for (cand, mf, rem) in cand_fuels {
            if ctx
                .occupancy
                .get(&cand)
                .is_some_and(|occ| occ.player_id != ctx.player || cand != pos)
            {
                continue;
            }
            if ctx.exclude_production_sites
                && super::execution::newly_blocks_production(ctx.board, ctx.player, pos, cand)
            {
                continue;
            }
            if ctx.threat_damage_hp(&unit, cand) >= hp {
                continue;
            }
            let on_own_base_at_cand = ctx.board.properties.iter().any(|p| {
                (p.position.x, p.position.y) == cand
                    && p.owner == Some(ctx.player)
                    && can_resupply_on_terrain(&ctx.board.registry, unit.stats.unit_type, p.terrain)
            });
            let mobile_at_cand = on_own_base_at_cand
                || (rem > 0
                    && min_adjacent_passable_cost(
                        &ctx.board.map,
                        &ctx.board.registry,
                        profile.movement_type,
                        profile.max_movement,
                        cand,
                    )
                    .is_some_and(|c| rem >= c));
            if !mobile_at_cand {
                continue;
            }
            // 任務への進捗を優先し、同距離なら補給枠を空ける。
            let key = (mf, u32::from(on_own_base_at_cand), cand);
            if best.is_none_or(|b| key < b) {
                best = Some(key);
            }
        }
        best.map(|(_, _, c)| c)
    } else {
        None
    };

    // Must 1: 任務に給油なしで届くなら、帰還不能（loses_last_safe_return）でも
    // 閉塞等の別需要がない限り給油候補にしない。
    // 移動前到達可→移動後到達不可で代替通常終点がある場合も、後方都市枠を奪わない。
    let mission_reachable_without_refuel = mission_margin_from_here.is_some_and(|m| m.0 >= 0)
        && (mission_margin_after_dest.is_none_or(|m| m.0 >= 0)
            || (ctx.alt_suppresses_need && alternative_normal_dest.is_some()));

    let needs_detailed_base_eval = !already_on_own_base
        && !is_fuel_immobilized
        && ((blockage.requires_refuel_to_clear)
            || (mission.source != MissionSource::Unknown
                && !(mission.goals.contains(&pos) && mission.is_hold_role)
                && !mission_reachable_without_refuel
                && mission_fuel_from_here.is_some()));

    // Must 2 & 3 & 🟡8: 手番境界込みの単始点順方向探索（1 部隊 1 回）で到達可能な全自軍拠点を取得。
    let mut base_candidates = Vec::new();
    let mut best_safe_base_fuel_mission: Option<u32> = None;
    let mut any_reachable_safe_base = false;
    let mut any_feasible_for_mission = false;
    let mut any_feasible_for_blockage = false;
    if needs_detailed_base_eval {
        let compatible_bases = ctx.compatible_bases(&unit);
        let reachable_map = forward_turn_aware_within_budget(
            &ctx.board.map,
            &ctx.board.registry,
            profile.movement_type,
            profile.max_movement,
            pos,
            fuel,
            &ctx.enemy_cells,
        );
        for base_cell in compatible_bases {
            // 実行側と同じ判定で、生産口へ新たに入る給油先は予約しない（既にその上なら維持）。
            if ctx.exclude_production_sites
                && super::execution::newly_blocks_production(ctx.board, ctx.player, pos, base_cell)
            {
                continue;
            }
            let occ_at_base = ctx.occupancy.get(&base_cell);
            let occupied_by_enemy = occ_at_base.is_some_and(|occ| occ.player_id != ctx.player);
            let occupied_by_ally =
                occ_at_base.is_some_and(|occ| base_cell != pos && occ.player_id == ctx.player);
            let terrain = ctx
                .board
                .map
                .get_terrain(base_cell.0, base_cell.1)
                .map(|t| format!("{t:?}"))
                .unwrap_or_else(|| "Unknown".to_owned());

            if occupied_by_enemy {
                base_candidates.push(BaseCandidate {
                    cell: base_cell,
                    terrain,
                    fuel_cost: None,
                    est_turns: None,
                    fuel_to_mission: None,
                    feasible_for_mission: false,
                    feasible_for_blockage: false,
                    feasible: false,
                    reject_reason: Some("occupied_by_enemy".to_owned()),
                    mission_return_turns: None,
                });
                continue;
            }
            let Some(&(fc, to_base_turns)) = reachable_map.get(&base_cell) else {
                continue;
            };

            // 安全性・味方占有を第2区間探索より先に判定して不要な Dijkstra を避ける。
            if occupied_by_ally {
                any_reachable_safe_base = false;
                base_candidates.push(BaseCandidate {
                    cell: base_cell,
                    terrain,
                    fuel_cost: Some(fc.0),
                    est_turns: Some(to_base_turns.0),
                    fuel_to_mission: None,
                    feasible_for_mission: false,
                    feasible_for_blockage: false,
                    feasible: false,
                    reject_reason: Some("occupied_by_ally".to_owned()),
                    mission_return_turns: None,
                });
                continue;
            }
            if ctx.threat_damage_hp(&unit, base_cell) >= hp {
                base_candidates.push(BaseCandidate {
                    cell: base_cell,
                    terrain,
                    fuel_cost: Some(fc.0),
                    est_turns: Some(to_base_turns.0),
                    fuel_to_mission: None,
                    feasible_for_mission: false,
                    feasible_for_blockage: false,
                    feasible: false,
                    reject_reason: Some("lethal_threat".to_owned()),
                    mission_return_turns: None,
                });
                continue;
            }

            let (fuel_to_mission, mission_from_base_turns) = if let Some(ref mkey) =
                mission.mission_key
                && !mission.goals.is_empty()
            {
                let mfield = ctx.mission_distance_field(mkey, &mission.goals, profile);
                match mfield.get(&base_cell).copied() {
                    Some((lb_f, _)) if lb_f.0 <= max_fuel => {
                        let cache_key = (base_cell, mkey.clone(), profile, max_fuel);
                        let res = if let Some(&cached) = ctx
                            .mission_field_cache
                            .base_to_mission_cache
                            .get(&cache_key)
                        {
                            cached
                        } else {
                            let computed = min_turns_and_fuel_to_any(
                                &ctx.board.map,
                                &ctx.board.registry,
                                profile.movement_type,
                                profile.max_movement,
                                base_cell,
                                &mission.goals,
                                max_fuel,
                                Some(&ctx.enemy_cells),
                            );
                            ctx.mission_field_cache
                                .base_to_mission_cache
                                .insert(cache_key, computed);
                            computed
                        };
                        match res {
                            Some((exact_f, exact_t)) => (Some(exact_f.0), Some(exact_t.0)),
                            None => (Some(lb_f.0), None),
                        }
                    }
                    Some((lb_f, _)) => (Some(lb_f.0), None),
                    None => (None, None),
                }
            } else {
                (None, None)
            };

            any_reachable_safe_base = true;
            let mission_ok = if mission.goals.is_empty() {
                true
            } else {
                matches!(
                    (fuel_to_mission, mission_from_base_turns),
                    (Some(fm), Some(_)) if fm <= max_fuel
                )
            };
            let blockage_ok = blockage.requires_refuel_to_clear;
            let reject_reason = if mission_ok {
                None
            } else if fuel_to_mission.is_none() {
                Some("mission_unreachable_from_base".to_owned())
            } else {
                Some("base_to_mission_exceeds_max_fuel".to_owned())
            };
            let (feasible_for_mission, feasible_for_blockage) = (mission_ok, blockage_ok);

            if feasible_for_mission {
                any_feasible_for_mission = true;
                best_safe_base_fuel_mission =
                    Some(best_safe_base_fuel_mission.map_or(fc.0, |prev| prev.min(fc.0)));
            }
            if feasible_for_blockage {
                any_feasible_for_blockage = true;
            }
            let feasible = feasible_for_mission || feasible_for_blockage;
            let mission_return_turns = if feasible_for_mission {
                mission_from_base_turns.map(|mt| to_base_turns.0.max(1) + mt)
            } else {
                None
            };
            base_candidates.push(BaseCandidate {
                cell: base_cell,
                terrain,
                fuel_cost: Some(fc.0),
                est_turns: Some(to_base_turns.0),
                fuel_to_mission,
                feasible_for_mission,
                feasible_for_blockage,
                feasible,
                reject_reason,
                mission_return_turns,
            });
        }
        base_candidates.sort_by_key(|b| {
            (
                !b.feasible_for_mission,
                !b.feasible_for_blockage,
                b.fuel_cost.unwrap_or(u32::MAX),
                b.cell,
            )
        });
    }

    let review_boundary = best_safe_base_fuel_mission.map(|bf| bf.saturating_add(max_movement));
    let base_fuel_from_here = best_safe_base_fuel_mission.or(base_fuel_lb).map(FuelCost);

    // 詳細評価が必要な部隊にのみ任務までの最短手番を計算する（不要な毎部隊 Dijkstra を削減）。
    let mission_turns_from_here = if needs_detailed_base_eval
        && (any_feasible_for_mission || any_feasible_for_blockage)
        && mission_fuel_from_here.is_some_and(|f| f.0 <= fuel)
        && !mission.goals.is_empty()
    {
        min_turns_and_fuel_to_any(
            &ctx.board.map,
            &ctx.board.registry,
            profile.movement_type,
            profile.max_movement,
            pos,
            &mission.goals,
            fuel,
            Some(&ctx.enemy_cells),
        )
        .map(|(_, t)| t)
    } else {
        None
    };

    // 実行可能拠点から「本人が給油経由で任務に復帰する最短手番」を算出（Must 2）。
    let best_refuel_return_turns: Option<TurnCount> = base_candidates
        .iter()
        .filter(|b| b.feasible_for_mission)
        .filter_map(|b| b.mission_return_turns)
        .min()
        .map(TurnCount);

    // 補給輸送車の期限: 最後に安全に補給を受けられる猶予と、自力給油復帰手番の小さい方。
    let safe_resupply_window: Option<u32> = best_safe_base_fuel_mission
        .map(|bf| (fuel.saturating_sub(bf) / max_movement.max(1)).max(1));
    let field_resupply_deadline: Option<TurnCount> =
        match (safe_resupply_window, best_refuel_return_turns) {
            (Some(w), Some(r)) => Some(TurnCount(w.min(r.0))),
            (Some(w), None) => Some(TurnCount(w)),
            (None, Some(r)) => Some(r),
            (None, None) => None,
        };

    // 代替戦力の期限: 現在燃料で任務に届く場合（閉塞評価等）は直接到着手番、
    // 届かない場合は給油経由の復帰手番を基準にする。期限不明を間に合う扱いにしない。
    let replacement_deadline: Option<TurnCount> =
        mission_turns_from_here.or(best_refuel_return_turns);

    let field_resupply =
        if needs_detailed_base_eval && (any_feasible_for_mission || any_feasible_for_blockage) {
            evaluate_field_resupply(ctx, &unit, field_resupply_deadline)
        } else {
            FieldResupplyStatus {
                has_record: ctx
                    .field_resupply_records
                    .values()
                    .any(|&t| t == unit.entity),
                is_viable_and_on_time: false,
                truck_id: None,
                est_arrival_turns: None,
                reason: "not_needed".to_owned(),
            }
        };

    let replacement_ally_ids = if needs_detailed_base_eval && any_feasible_for_mission {
        find_replacement_allies(ctx, &unit, role, mission, mission_map, replacement_deadline)
    } else {
        Vec::new()
    };

    let last_chance_now = loses_last_safe_return
        || best_safe_base_fuel_mission.is_some_and(|bf| fuel.saturating_sub(bf) < max_movement);

    let mission_needs_refuel = !already_on_own_base
        && !is_fuel_immobilized
        && mission.source != MissionSource::Unknown
        && !(mission.goals.contains(&pos) && mission.is_hold_role)
        && !mission_reachable_without_refuel
        && mission_fuel_from_here.is_some()
        && !field_resupply.is_viable_and_on_time
        && any_feasible_for_mission
        && (review_boundary.is_some_and(|b| fuel <= b) || loses_last_safe_return);
    let blockage_needs_refuel = !already_on_own_base
        && !is_fuel_immobilized
        && blockage.requires_refuel_to_clear
        && any_feasible_for_blockage;

    let mission_damage = if mission_needs_refuel {
        if replacement_ally_ids.len() < mission.required_role_count && mission.critical_role {
            DAMAGE_IRREPLACEABLE_ROLE
        } else {
            DAMAGE_REPLACEABLE_DELAY
        }
    } else {
        0
    };
    let blockage_damage = if blockage_needs_refuel {
        DAMAGE_BLOCKAGE_CRITICAL
    } else {
        0
    };

    let (need_kind, blockage_contributes, skip_reason, avoidable_damage) = if already_on_own_base {
        (None, false, Some(SkipReason::AlreadyOnOwnBase), 0)
    } else if is_fuel_immobilized {
        (None, false, Some(SkipReason::StrandedZeroFuel), 0)
    } else if mission_needs_refuel && blockage_needs_refuel {
        (
            Some(RefuelNeedKind::MissionReach),
            true,
            None,
            mission_damage.max(blockage_damage),
        )
    } else if mission_needs_refuel {
        (
            Some(RefuelNeedKind::MissionReach),
            false,
            None,
            mission_damage,
        )
    } else if blockage_needs_refuel {
        (
            Some(RefuelNeedKind::BlockagePrevention),
            true,
            None,
            blockage_damage,
        )
    } else if mission.source == MissionSource::Unknown {
        (None, false, Some(SkipReason::MissionUnknown), 0)
    } else if mission.goals.contains(&pos) && mission.is_hold_role {
        (None, false, Some(SkipReason::AlreadyAtMission), 0)
    } else if ctx.alt_suppresses_need && alternative_normal_dest.is_some() {
        (
            None,
            false,
            Some(SkipReason::AlternativeNormalMoveAvailable),
            0,
        )
    } else if mission_reachable_without_refuel {
        (
            None,
            false,
            Some(SkipReason::MissionReachableWithoutRefuel),
            0,
        )
    } else if mission_fuel_from_here.is_none() {
        (None, false, Some(SkipReason::MissionPathBlocked), 0)
    } else if field_resupply.is_viable_and_on_time {
        (None, false, Some(SkipReason::FieldResupplyOnTime), 0)
    } else if any_feasible_for_mission && review_boundary.is_some_and(|b| fuel > b) {
        (None, false, Some(SkipReason::AboveReviewBoundary), 0)
    } else if any_reachable_safe_base {
        (None, false, Some(SkipReason::UnreachableEvenFull), 0)
    } else {
        (None, false, Some(SkipReason::NoSafeReachableBase), 0)
    };

    let final_skip = if need_kind.is_none()
        && blockage.non_refuel_escape_available
        && !blockage.affected_allies.is_empty()
    {
        Some(SkipReason::NonRefuelAvoidanceAvailable)
    } else {
        skip_reason
    };

    UnitRefuelEvaluation {
        entity: unit.entity,
        unit_type: unit.stats.unit_type.as_str().to_owned(),
        role,
        required_role_count: mission.required_role_count,
        mobility_state,
        position: pos,
        fuel,
        max_fuel,
        max_movement,
        hp,
        unit_cost,
        mission: mission.clone(),
        mission_fuel_from_here,
        mission_margin_from_here,
        base_fuel_from_here,
        review_boundary,
        planned_dest,
        planned_step_fuel,
        mission_margin_after_dest,
        base_margin_after_dest,
        loses_last_safe_return,
        post_move_immobilized,
        alternative_normal_dest,
        field_resupply,
        replacement_ally_ids,
        blockage,
        need_kind,
        blockage_contributes,
        skip_reason: final_skip,
        avoidable_damage,
        last_chance_now,
        base_candidates,
    }
}
