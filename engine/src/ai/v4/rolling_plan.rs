//! 島作戦の残敵排除を、金額ではなく実行可能な行動列として比較する純粋計画器。
//!
//! このモジュールは盤面を直接読まず、呼び出し側が作ったsnapshotだけを受け取る。
//! 既存戦力と複数ターンの生産候補を混ぜ、悲観側ダメージで残敵を排除できる
//! パッケージだけを費用・完了ターン・損耗で比較する。

use crate::ai::comparison::{Choice, Comparison, Key, Relation, Subject};
use crate::ai::decision_record::recording;
use crate::ai::v4::artillery_ferry::is_ferried_gun;
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, UnitStats};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{DamageChart, Map, MovementType, Terrain, UnitType};
use crate::systems::combat::calculate_damage_formula;
use bevy_ecs::prelude::Entity;
use std::collections::BTreeSet;
use std::sync::Arc;

#[cfg(test)]
mod shared_frontage_tests;

// 1施設手番ごとの候補を順に展開するため、同手番に複数施設を使う混成案が
// beamから落ちない幅を確保する。候補全体の直積を走査する旧方式には戻さない。
pub(crate) const SEARCH_BEAM_WIDTH: usize = 64;
pub(crate) const DEFAULT_SEARCH_TURNS: u32 = 12;

#[derive(Debug, Clone)]
pub(crate) struct FriendlyPlanUnit {
    pub stats: UnitStats,
    pub position: GridPosition,
    pub hp: u32,
    /// 0は既存unit、1以上は生産完了後に行動可能になる相対ターン。
    pub available_turn: u32,
    /// 地形連結と武装の両方を満たし、実際に交戦できる敵index。
    pub engageable_enemy_indices: Vec<usize>,
    /// 既に実Entityとなった占領担当を生存させる期限。同じEntityを別の
    /// `protected_units`へ複製せず、この一体の攻撃・HP・生存を共有する。
    pub protection_completion_turn: Option<u32>,
}

#[derive(Debug, Clone)]
pub(crate) struct EnemyPlanUnit {
    pub entity: Option<Entity>,
    pub stats: UnitStats,
    pub position: GridPosition,
    pub hp: u32,
    pub defense_bonus: u32,
    /// 0は現在盤面の敵。1以上は敵施設から前線へ到着する悲観scenarioの増援。
    pub available_turn: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PlannedPurchase {
    pub facility: GridPosition,
    pub unit_type: UnitType,
    /// 0なら今手番、1以上なら将来手番の生産予定。
    pub build_turn: u32,
    pub cost: u32,
}

/// 1施設を1手番に1回だけ使えるという生産ルールを表す値オブジェクト。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ProductionSlot {
    facility: GridPosition,
    build_turn: u32,
}

impl From<PlannedPurchase> for ProductionSlot {
    fn from(purchase: PlannedPurchase) -> Self {
        Self {
            facility: purchase.facility,
            build_turn: purchase.build_turn,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ProductionPlanOption {
    pub purchase: PlannedPurchase,
    pub stats: UnitStats,
    /// 生産地点から実際に交戦できる敵index。
    pub engageable_enemy_indices: Vec<usize>,
    /// Someなら、指定物件の戦闘・占領を一体の時系列契約として引き受ける。
    /// 生産時点で戦闘役と占領専任役へ分断せず、物件を塞ぐ敵が残る間は攻撃し、
    /// 排除後に占領行動へ移る。
    pub capture_target: Option<GridPosition>,
    /// 占領役候補が指定物件へ到着する実経路turn。
    pub capture_arrival_turn: Option<u32>,
    /// 占領役候補が指定物件を占領完了する実経路turn。
    pub capture_completion_turn: Option<u32>,
    /// 対象物件の現在耐久値。戦闘でHPが減った場合の占領回数も実値から再計算する。
    pub capture_durability: Option<u32>,
    /// 対象物件への進入を妨げる観測済み敵。排除前は同じunitが攻撃役を兼ねる。
    pub capture_blocking_enemy_index: Option<usize>,
}

#[derive(Debug, Clone)]
pub(crate) struct RollingPlanInput {
    pub map: Arc<Map>,
    pub master_data: Arc<MasterDataRegistry>,
    pub damage_chart: Arc<DamageChart>,
    /// 初手専用の役割下限を後続手番へ漏らさないための、実際のゲーム手番。
    pub current_turn: u32,
    /// ターン入口で固定した戦略パイプラインから渡す初手方針。
    pub opening_policy: OpeningProductionPolicy,
    pub existing_units: Vec<FriendlyPlanUnit>,
    /// 戦闘部隊とは別に、占領完了まで生存させる必要がある実在の占領兵。
    pub protected_units: Vec<FriendlyPlanUnit>,
    pub enemies: Vec<EnemyPlanUnit>,
    pub production_options: Vec<ProductionPlanOption>,
    /// 生産候補ごと・敵ごとの、実地形と射程を通した最早攻撃turn。
    /// 空なら従来の格子距離見積りへフォールバックする（単体テスト用）。
    pub production_attack_projections: Vec<Vec<Option<ProductionAttackProjection>>>,
    /// 期限付きInterdictで、初撃と残HPを判定する敵index。
    /// Noneの通常戦では全敵を従来どおり評価する。
    pub deadline_target_index: Option<usize>,
    /// 物件ごとに別Entityへ初撃を入れる必要がある `(敵index, 最終turn)` 契約。
    pub interdiction_deadlines: Vec<(usize, u32)>,
    pub current_funds: u32,
    pub income_per_turn: u32,
    /// 観測可能な盤面イベントから導出した硬い期限。なければNone。
    pub hard_deadline: Option<u32>,
    /// 実在するcampaign cargoと輸送phaseから予測した占領完了turn。未編成ならNone。
    pub capture_completion_turn: Option<u32>,
    /// 占領予定時点に必要な生存占領兵数。未所有の作戦対象施設数から導く。
    pub required_capture_survivors: usize,
    /// 標準経路のCaptureで、拠点を取って保持できたかを判定する手番。
    /// Someなら、敵の全滅ではなく「占領役が生き残り、この手番に局地の戦力で敵を
    /// 上回っている」ことを作戦の成立条件にする。Noneなら従来どおり全滅を求める。
    pub hold_window: Option<u32>,
    /// `enemies` と同じ添字で、保持期限までに作戦地点へ届き保持を争う敵か。
    /// `hold_window` がNoneなら空。
    pub hold_contestants: Vec<bool>,
    /// 前の手番の計画が資金を残して今手番に予定した購入。探索はこれを買った状態から始める。
    pub committed_purchases: Vec<PlannedPurchase>,
    /// 自力でほとんど動けない砲台を運ぶ輸送部隊（補給輸送車）の能力。Someなら、砲台は
    /// この輸送部隊で射撃位置まで運ばれる前提で接近・補給を見積もる（標準経路）。
    pub artillery_carrier: Option<UnitStats>,
    /// 砲台を積んでいない既存の補給輸送車の数。これを超えて買う砲台は、輸送車も
    /// 同じ手番に別の施設で生産するため、施設を2つ使う（[`carrier_companion_slot`]）。
    pub spare_artillery_carriers: usize,
    /// 補給輸送車を今手番に生産できる空き施設（他の作戦が今手番に使う施設を除く）。
    pub carrier_facilities_now: Vec<GridPosition>,
    /// 補給輸送車を次の手番以降に生産できる施設。
    pub carrier_facilities_later: Vec<GridPosition>,
    /// 自軍が所有する都市（砲台の優先据え付け・補給修理候補）。
    pub owned_cities: Vec<GridPosition>,
    /// 位置の価値を見積もるか（標準経路）。前衛が隘路を塞いでいる間は敵の地上直接攻撃が
    /// 後ろの砲台へ届かず、運ぶ砲台は作戦地点を射程に収める自軍側陣地へ据える。
    pub positional: bool,
    /// 作戦地点。位置の価値を見積もるとき、運ぶ砲台はこの地点を射程に収める陣地へ据える。
    pub deploy_anchor: Option<GridPosition>,
    /// 拠点防衛作戦か。trueなら砲台は陣地に留まって敵の接近を待ち受け、false（攻勢）なら
    /// 進軍途上の敵を射程に捉えた段階での早期降車砲撃も併用する。
    pub defensive_emplacement: bool,
    /// 戦力節約で守る作戦か。主戦場へ資金を回すため、保持できる案のうち損耗込みの総費用が最小の案を選ぶ。
    /// 使える資金は配分案で割り振った互角分に絞られている。
    pub economy_of_force: bool,
    /// 占領が1ターン遅れる機会損失。実行可能案同士の比較にだけ用いる。
    pub delay_cost_per_turn: u32,
    /// 作戦規模ごとのbeam幅。局地作戦は毎手番再評価するため、首都本隊より小さくできる。
    pub search_beam_width: usize,
    /// 物件レースでは「期限内に全滅」が常態として成立しない。その fallback では
    /// 総ダメージより「早い最初の一撃」と「安い編成」を優先して快速の妨害を選ぶ。
    pub prioritize_deadline_interdiction: bool,
    /// 物件制御では今手番の全合法な占領・戦闘役組合せを枝刈りなしで比較する。
    pub exact_property_control: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TargetForecast {
    pub entity: Option<Entity>,
    pub unit_type: UnitType,
    pub available_turn: u32,
    pub initial_hp: u32,
    pub remaining_hp: u32,
    pub destroyed_turn: Option<u32>,
}

/// 作戦の各手番で、前線へ入る敵HPと実際に除去できるHPを比較する予測。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CampaignTurnForecast {
    pub turn: u32,
    pub enemy_arrival_hp: u32,
    pub enemy_hp_removed: u32,
    pub friendly_hp_lost: u32,
    pub attack_count: u32,
}

#[derive(Debug, Clone)]
pub(crate) struct ForcePackagePlan {
    pub purchases: Vec<PlannedPurchase>,
    pub capture_purchases: Vec<PlannedCapturePurchase>,
    pub combat_purchases: Vec<PlannedCombatPurchase>,
    pub target_forecasts: Vec<TargetForecast>,
    pub turn_forecasts: Vec<CampaignTurnForecast>,
    pub feasible: bool,
    pub first_attack_turn: Option<u32>,
    /// 観測済みの敵一体へ、その手番に行動可能な戦闘役を集中すれば撃破できる最早turn。
    /// 物件戦では総撃破数ではなく、後続占領役が通る最初の突破口を開ける時刻として使う。
    pub front_breakthrough_turn: Option<u32>,
    /// 物件制御の対象Entityへ最初に攻撃できるturn。
    pub deadline_target_first_attack_turn: Option<u32>,
    /// 敵indexごとの最初の合法攻撃turn。複数物件の同時妨害判定に用いる。
    pub target_first_attack_turns: Vec<Option<u32>>,
    pub elimination_turn: Option<u32>,
    pub occupation_turn: Option<u32>,
    pub production_cost: u32,
    pub expected_loss: u32,
    /// 次の自軍手番に生産施設上から攻撃して、その施設を空けない購入数。
    /// 未成立作戦では、火力だけでなく失う次回生産slotも比較する。
    pub blocked_next_turn_production_slots: usize,
    /// 今手番の直接部隊が実シミュレーションで担当した、敵別のユニークな射点数。
    /// 同じ敵・同じ射点へ向かう複数unitは一つと数え、渋滞の比較に使う。
    pub direct_fire_lane_count: usize,
    /// 生存している敵直接部隊へ、相性と接敵時刻を満たす直接担当を一体ずつ
    /// 割り当てられなかった数。砲撃で直接戦線を置換しないために使う。
    #[allow(dead_code)]
    pub direct_front_shortfall: usize,
    /// 敵直接部隊ごとに、直接部隊だけで担当割当てしても削り切れないHP。
    /// 添字は `target_forecasts` と一致し、間接火力で直接戦線の穴を隠さない比較に使う。
    #[allow(dead_code)]
    pub direct_enemy_remaining_hp: Vec<u32>,
    /// 直接部隊が各敵へ与えた実ダメージ。敵種を問わず、砲撃の標的重複判定に使う。
    pub direct_damage_by_target: Vec<u32>,
    /// 既存の間接部隊が各敵へ与えた実ダメージ。今回の砲の標的重複を判定する。
    pub existing_indirect_damage_by_target: Vec<u32>,
    /// 今回生産した間接部隊が各敵へ与えた実ダメージ。上の既存火力との差分で限界効用を測る。
    pub produced_indirect_damage_by_target: Vec<u32>,
    /// 敵排除時点に残る、戦闘可能な友軍のHP比例コスト。Expected増援の後に
    /// 前線を保持できるかを測るため、購入額だけでなく実損耗後の価値を使う。
    pub surviving_combat_value: u32,
    /// 仮想Expected増援の総価値から導いた、排除後に残したい最低戦闘価値。
    pub required_overmatch_value: u32,
    /// Expectedを排除した後も次波へ備える最低価値を満たすか。
    pub overmatch_ready: bool,
    /// 占領工程へ接続済みで、敵行動シミュレーションの保護対象にした兵数。
    pub protected_unit_count: usize,
    /// 占領予定時点まで生存すると予測した保護対象兵数。
    pub protected_survivor_count: usize,
    /// hard deadlineまでに目標へ到着・占領完了でき、かつ生存すると予測した新規占領役数。
    pub deadline_capture_survivor_count: usize,
    /// 未所有の作戦対象施設を占領するため、予定時点に必要な生存兵数。
    pub required_capture_survivor_count: usize,
    pub candidates_considered: usize,
    /// 同一生産slot内で相性・価格ともに支配された候補を探索前に除外した数。
    pub candidates_pruned: usize,
    pub search_truncated: bool,
    /// この手番の購入ごとの、その購入を含まない最良の案との比較（判断の記録中に探した案だけ）
    pub why: Vec<(PlannedPurchase, Comparison)>,
}

/// 前の計画から続く購入を示す規則。計画は、この手番に立てたものを続けることもある。
pub(crate) const CONTINUED_PLAN: &str = "先に立てた編成の計画の続きです";
/// 探索の後で前倒しした購入を示す規則。
const PULLED_FORWARD: &str = "後で買う予定の部隊を、資金が足りるので早めます";
/// 探索の後で足した購入を示す規則。
const FILLS_IDLE_SITE: &str = "空いている施設で、前線の部隊を足します";

/// 永続化した生産列を現在盤面へ載せ直せない理由。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FixedPackageError {
    /// 施設喪失・兵種制約・到達性変化により、予定していた生産slotが消えた。
    ProductionSlotUnavailable,
    /// 同じ施設・同じ手番を複数の生産へ割り当てている。
    DuplicateProductionSlot,
    /// 予定手番までの所持金と収入では購入列を実行できない。
    FundingUnavailable,
}

impl ForcePackagePlan {
    pub(crate) fn current_purchases(&self) -> impl Iterator<Item = PlannedPurchase> + '_ {
        self.purchases
            .iter()
            .copied()
            .filter(|purchase| purchase.build_turn == 0)
    }

    fn remaining_hp(&self) -> u32 {
        self.target_forecasts
            .iter()
            .map(|target| target.remaining_hp)
            .sum()
    }

    fn completion_for_ordering(&self) -> u32 {
        self.occupation_turn
            .or(self.elimination_turn)
            .unwrap_or(u32::MAX)
    }

    fn utility_cost(&self, delay_cost_per_turn: u32) -> u64 {
        u64::from(self.production_cost)
            + u64::from(self.expected_loss)
            + u64::from(self.completion_for_ordering())
                .saturating_mul(u64::from(delay_cost_per_turn))
    }
}

/// 友軍の標的走査で使うキャッシュ効率重視の 16 バイトエントリ。
#[derive(Debug, Clone, Copy)]
struct TargetEntry {
    min_turn: u32,
    enemy_index: u16,
    group_id: u16,
    /// `u16::MAX` は射撃枠上限なしを意味する。
    firing_slots: u16,
    base_damage: u16,
    incoming_damage: u16,
    defense_bonus: u16,
}

/// 敵からの反撃・攻撃走査で使うキャッシュ効率重視の 12 バイトエントリ。
#[derive(Debug, Clone, Copy)]
struct EnemyTargetEntry {
    min_turn: u32,
    unit_index: u16,
    /// 間接攻撃ユニットの最大射程（直接攻撃ユニットは 0）。
    indirect_max_range: u16,
    base_damage: u16,
}

/// 敵ユニットのホットループ用不変メタデータ。
#[derive(Debug, Clone, Copy)]
struct EnemyMeta {
    available_turn: u32,
    /// 前衛が成立しているときに狙えない間接砲の最小最大射程（0 は遮蔽なし）。
    shielded_min_max_range: u16,
}

#[derive(Debug, Clone)]
struct SimFriendly {
    stats: UnitStats,
    hp: u32,
    initial_hp: u32,
    available_turn: u32,
    attacks_left: u32,
    /// 友軍から各敵へ攻撃するときの不変条件。敵indexと同じ添字で参照する。
    attack_profiles: Arc<[Option<FriendlyAttackProfile>]>,
    /// 各敵がこの友軍を攻撃するときの不変条件。敵indexと同じ添字で参照する。
    enemy_attack_profiles: Arc<[Option<EnemyAttackProfile>]>,
    /// 攻撃できる敵indexを、標的選択の静的な優先順（被反撃damageの大きい順、
    /// 占領・輸送・その他の順、index順）に並べたもの。
    target_order: Arc<[usize]>,
    /// 探索ホットループ用のコンパクトな標的列（`target_order` と同順）。
    targets: Box<[TargetEntry]>,
    /// 最初に敵へ攻撃できる最小ターン（`targets` が空なら `u32::MAX`）。
    min_attack_turn: u32,
    /// `attack_profiles` 上の最小 `ready_turn`（`surviving_friendly_value` 用）。
    min_raw_ready_turn: u32,
    /// 間接攻撃ユニットの最大射程（直接攻撃ユニットは 0）。
    indirect_max_range: u16,
    /// 敵から最初に攻撃を受け得る最小ターン（なければ `u32::MAX`）。
    min_enemy_contact_turn: u32,
    /// 敵indexごとのコンパクトな被攻撃表 `(base_damage, contact_turn)`（`base_damage == 0` は攻撃不可）。
    enemy_attack_compact: Box<[(u16, u32)]>,
    /// 事前計算済みの最大基礎damage（前線の並び順用）。
    front_strength: u32,
    /// 事前計算済みの区分フラグ・レーンID。
    is_indirect: bool,
    is_ground_direct: bool,
    lane_ground_direct: bool,
    lane_id: Option<u16>,
    /// 生産候補だけが持つ購入identity。既存戦力はNone。
    purchase: Option<PlannedPurchase>,
    /// 生産時に割り当てた物件契約。戦闘と占領を別unitとして二重計上しない。
    capture_contract: Option<SimCaptureContract>,
    protection_completion_turn: Option<u32>,
    survived_protection_completion: Option<bool>,
}

#[derive(Debug, Clone, Copy)]
struct FriendlyAttackProfile {
    base_damage: u32,
    incoming_damage: u32,
    ready_turn: u32,
    firing_position: Option<GridPosition>,
    requires_movement: bool,
    /// 同じ手番にこの敵を直接攻撃できるunit数の上限（敵の周りの到達可能な空きマス数）。
    /// `None` は上限なし（間接攻撃、または地形を見ない従来モデル）。
    firing_slots: Option<u32>,
}

#[derive(Debug, Clone, Copy)]
struct EnemyAttackProfile {
    base_damage: u32,
    contact_turn: u32,
}

#[derive(Debug, Clone)]
struct SimEnemy {
    source: EnemyPlanUnit,
    hp: u32,
    destroyed_turn: Option<u32>,
    attacks_left: u32,
}

#[derive(Debug, Clone, Default)]
struct SearchState {
    option_indices: Vec<usize>,
    /// 購入と、運ぶ砲台に付ける補給輸送車が使う施設枠。
    used_slots: HashSet<ProductionSlot>,
    used_capture_targets: HashSet<GridPosition>,
    cost: u32,
    /// 購入した運ぶ砲台の数（既存の空き輸送車を先に割り当てる）。
    ferried_guns: usize,
}

impl SearchState {
    /// 同じ生産枠で購入できるかを clone 無しで検証し、必要な補給輸送車枠と新費用を返す。
    fn check_affordable_purchase(
        &self,
        input: &RollingPlanInput,
        option_index: usize,
        slot: ProductionSlot,
    ) -> Option<(Option<ProductionSlot>, u32)> {
        let option = &input.production_options[option_index];
        let next_cost = self.cost.saturating_add(option.purchase.cost);
        let available_by_build_turn = input.current_funds.saturating_add(
            input
                .income_per_turn
                .saturating_mul(option.purchase.build_turn),
        );
        if next_cost > available_by_build_turn {
            return None;
        }
        let companion = if needs_new_carrier(input, &option.stats, self.ferried_guns) {
            // 輸送車も同じ手番に別の施設で生産する。空き施設が無ければこの砲台は買えない。
            let facilities = if slot.build_turn == 0 {
                &input.carrier_facilities_now
            } else {
                &input.carrier_facilities_later
            };
            let found = facilities
                .iter()
                .map(|&facility| ProductionSlot {
                    facility,
                    build_turn: slot.build_turn,
                })
                .filter(|cand| *cand != slot && !self.used_slots.contains(cand))
                .min_by_key(|cand| (cand.facility.y, cand.facility.x))?;
            Some(found)
        } else {
            None
        };
        Some((companion, next_cost))
    }

    /// 事前検証済みの購入を適用した子状態を返す。
    fn apply_checked_purchase(
        &self,
        input: &RollingPlanInput,
        option_index: usize,
        slot: ProductionSlot,
        companion: Option<ProductionSlot>,
        next_cost: u32,
    ) -> Self {
        let option = &input.production_options[option_index];
        let mut child = self.clone();
        child.used_slots.insert(slot);
        if let Some(companion_slot) = companion {
            child.used_slots.insert(companion_slot);
        }
        if is_ferried_purchase(input, &option.stats) {
            child.ferried_guns += 1;
        }
        child.option_indices.push(option_index);
        child.cost = next_cost;
        child
    }

    /// 同じ生産枠で購入できる子状態を作る。占領対象の適格条件や登録はモデル側が
    /// 判断し、この共通処理は累積費用・生産turnまでの資金と購入列だけを扱う。
    fn with_affordable_purchase(
        &self,
        input: &RollingPlanInput,
        option_index: usize,
        slot: ProductionSlot,
    ) -> Option<Self> {
        let (companion, next_cost) = self.check_affordable_purchase(input, option_index, slot)?;
        Some(self.apply_checked_purchase(input, option_index, slot, companion, next_cost))
    }
}

/// 補給輸送車で運ぶ前提で計画する砲台か（標準経路で輸送車が生産可能な場合）。
fn is_ferried_purchase(input: &RollingPlanInput, stats: &UnitStats) -> bool {
    input.artillery_carrier.is_some() && is_ferried_gun(stats)
}

/// この砲台に新しい補給輸送車が要るか。既に買った運ぶ砲台の数が、空いている既存の
/// 輸送車の数に達していれば、新しい輸送車を同じ手番に生産する。
fn needs_new_carrier(input: &RollingPlanInput, stats: &UnitStats, ferried_guns: usize) -> bool {
    is_ferried_purchase(input, stats) && ferried_guns >= input.spare_artillery_carriers
}

/// 運ぶ砲台に付ける補給輸送車を生産する施設枠。同じ手番に輸送車を生産できる未使用の
/// 施設を座標順に1つ選ぶ。輸送車は作戦の生産候補に限らず、空いているどの施設でも作れる。
/// 施設は1手番に1体しか生産できないので、輸送車の枠を数えないと計画は砲台を実際の
/// 2倍作れると見積もり、輸送車に施設を取られた砲台が施設の無い予約として資金を拘束し続ける。
fn carrier_companion_slot(
    input: &RollingPlanInput,
    used_slots: &HashSet<ProductionSlot>,
    build_turn: u32,
) -> Option<ProductionSlot> {
    let facilities = if build_turn == 0 {
        &input.carrier_facilities_now
    } else {
        &input.carrier_facilities_later
    };
    facilities
        .iter()
        .map(|&facility| ProductionSlot {
            facility,
            build_turn,
        })
        .filter(|slot| !used_slots.contains(slot))
        .min_by_key(|slot| (slot.facility.y, slot.facility.x))
}

/// 購入列が使う施設枠（運ぶ砲台に付ける補給輸送車の枠を含む）。生産の早い順に
/// 輸送車の枠を割り当て、施設が足りなければNone。
fn slots_with_carriers(
    input: &RollingPlanInput,
    purchases: &[PlannedPurchase],
) -> Option<HashSet<ProductionSlot>> {
    let mut used_slots = purchases
        .iter()
        .copied()
        .map(ProductionSlot::from)
        .collect::<HashSet<_>>();
    if used_slots.len() != purchases.len() {
        return None;
    }
    let mut ordered = purchases.to_vec();
    ordered.sort_unstable_by_key(|purchase| {
        (
            purchase.build_turn,
            purchase.facility.y,
            purchase.facility.x,
        )
    });
    let mut ferried_guns = 0;
    for purchase in ordered {
        let Some(option) = input
            .production_options
            .iter()
            .find(|option| option.purchase == purchase)
        else {
            continue;
        };
        if needs_new_carrier(input, &option.stats, ferried_guns) {
            let companion = carrier_companion_slot(input, &used_slots, purchase.build_turn)?;
            used_slots.insert(companion);
        }
        if is_ferried_purchase(input, &option.stats) {
            ferried_guns += 1;
        }
    }
    Some(used_slots)
}

/// 施設・生産turnごとに候補をまとめ、同じ枠の兵種indexは入力順で保持する。
/// 支配関係による候補除外と枠の処理順の確定は呼出し側に残す。
fn group_production_options_by_slot(
    input: &RollingPlanInput,
) -> HashMap<ProductionSlot, Vec<usize>> {
    let mut options_by_slot: HashMap<ProductionSlot, Vec<usize>> = HashMap::default();
    for (index, option) in input.production_options.iter().enumerate() {
        options_by_slot
            .entry(option.purchase.into())
            .or_default()
            .push(index);
    }
    options_by_slot
}

/// 1回のRolling Plan入力で不変な交戦関係を全beam候補から共有する。
struct SimulationCatalog {
    existing_units: Vec<SimFriendly>,
    protected_units: Vec<SimFriendly>,
    production_units: Vec<SimFriendly>,
    enemies: Vec<SimEnemy>,
    /// 敵ごとのホットループ用メタデータ（`enemies` と同添字）。
    enemy_meta: Box<[EnemyMeta]>,
    /// 敵indexごとに、その敵が攻撃できる既存unitを基礎damageの大きい順に並べたもの。
    existing_by_enemy_damage: Vec<Box<[EnemyTargetEntry]>>,
    /// 敵indexごとに、その敵が攻撃できる保護対象unitを基礎damageの大きい順に並べたもの。
    protected_by_enemy_damage: Vec<Box<[EnemyTargetEntry]>>,
    /// 1turnに攻撃できる友軍数の上限（前線の幅と間接砲の射撃位置）。`None` は上限なし。
    frontage: Option<BattleFrontage>,
    /// `FiringLane` ごとの連番IDと上限幅（`CombatRun` のゼロアロケーション集計用）。
    lane_ids: HashMap<FiringLane, u16>,
    lane_widths: Vec<u32>,
    /// 運搬砲台を運ぶ補給輸送車の移動種別。
    carrier_movement_type: Option<MovementType>,
    /// 前衛が後ろの間接砲を敵の直接攻撃から守るか。
    positional: bool,
}

impl SimulationCatalog {
    fn init_lane_metadata(&mut self) {
        self.lane_ids.clear();
        self.lane_widths.clear();
        if let Some(frontage) = &self.frontage {
            for (&lane, &width) in &frontage.widths {
                let id = u16::try_from(self.lane_widths.len()).unwrap_or(u16::MAX);
                if id != u16::MAX {
                    self.lane_ids.insert(lane, id);
                    self.lane_widths.push(width);
                }
            }
        }
        let lane_ids = &self.lane_ids;
        let carrier_mt = self.carrier_movement_type;
        let enemies_ref = &self.enemies;
        let assign = |unit: &mut SimFriendly| {
            let lane = FiringLane::with_carrier(&unit.stats, carrier_mt);
            unit.is_indirect = lane.indirect_range.is_some();
            unit.is_ground_direct = unit.stats.min_range <= 1
                && unit.stats.max_cargo == 0
                && !matches!(
                    unit.stats.movement_type,
                    MovementType::Air | MovementType::Ship
                );
            unit.lane_ground_direct = !unit.is_indirect
                && !matches!(
                    unit.stats.movement_type,
                    MovementType::Air | MovementType::Ship
                );
            unit.front_strength = front_strength(unit);
            unit.lane_id = lane_ids.get(&lane).copied();
            populate_compact_friendly_fields(unit, enemies_ref);
        };
        for u in &mut self.existing_units {
            assign(u);
        }
        for u in &mut self.protected_units {
            assign(u);
        }
        for u in &mut self.production_units {
            assign(u);
        }
    }

    fn assign_unit_lane(&self, unit: &mut SimFriendly) {
        let lane = FiringLane::with_carrier(&unit.stats, self.carrier_movement_type);
        unit.is_indirect = lane.indirect_range.is_some();
        unit.is_ground_direct = unit.stats.min_range <= 1
            && unit.stats.max_cargo == 0
            && !matches!(
                unit.stats.movement_type,
                MovementType::Air | MovementType::Ship
            );
        unit.lane_ground_direct = !unit.is_indirect
            && !matches!(
                unit.stats.movement_type,
                MovementType::Air | MovementType::Ship
            );
        unit.front_strength = front_strength(unit);
        unit.lane_id = self.lane_ids.get(&lane).copied();
        populate_compact_friendly_fields(unit, &self.enemies);
    }
}

impl SimulationCatalog {
    fn new(input: &RollingPlanInput) -> Self {
        // 小規模マップのV4は extended 側の実装を使う。
        if crate::ai::code_path::is_extended() {
            return Self::new_extended(input);
        }
        // 同じ施設・兵種の生産案は生産turnだけが違う。交戦条件の表は1回だけ作り、
        // 行動可能turnだけを生産案ごとに当てはめる。
        let mut templates: HashMap<(GridPosition, UnitType), EngagementTemplate> =
            HashMap::default();
        let mut approach_cache =
            (!crate::ai::code_path::is_extended()).then(|| ApproachCache::new(input));
        #[cfg(not(target_arch = "wasm32"))]
        let trace_timing = std::env::var_os("OPENWARS_TRACE_PROD_TIMING").is_some();
        #[cfg(not(target_arch = "wasm32"))]
        let frontage_started = std::time::Instant::now();
        let frontage = battle_frontage(input);
        #[cfg(not(target_arch = "wasm32"))]
        let frontage_us = frontage_started.elapsed().as_micros() as u64;
        #[cfg(not(target_arch = "wasm32"))]
        let templates_started = std::time::Instant::now();
        let mut catalog = Self::new_with_production_initializer(
            input,
            approach_cache.as_mut(),
            |_, option, cache| {
                let key = (option.purchase.facility, option.purchase.unit_type);
                let available_turn = option.purchase.build_turn.saturating_add(1);
                match templates.get(&key) {
                    Some(template) if template.matches(option) => {
                        template.instantiate(available_turn, 100, true, None)
                    }
                    _ => {
                        let template = EngagementTemplate::build(
                            input,
                            &option.stats,
                            option.purchase.facility,
                            &option.engageable_enemy_indices,
                            cache,
                        );
                        let simulated = template.instantiate(available_turn, 100, true, None);
                        templates.insert(key, template);
                        simulated
                    }
                }
            },
        );
        #[cfg(not(target_arch = "wasm32"))]
        if trace_timing {
            eprintln!(
                "PROD_CATALOG frontage_us={} templates_us={} unique_templates={} opts={} existing={} enemies={}",
                frontage_us,
                templates_started.elapsed().as_micros(),
                templates.len(),
                input.production_options.len(),
                input.existing_units.len(),
                input.enemies.len()
            );
        }
        catalog.frontage = frontage;
        catalog.positional = input.positional;
        catalog.carrier_movement_type = input
            .artillery_carrier
            .as_ref()
            .map(|carrier| carrier.movement_type);
        catalog.init_lane_metadata();
        catalog
    }

    /// 通常モデルを土台に、既存・保護・敵の初期化と入力順を共有する。
    /// 生産unitにだけモデル固有の初期化を適用し、購入契約や実経路projectionは
    /// この共通構築器へ持ち込まない。indexはprojection行との対応に使う。
    fn new_with_production_initializer(
        input: &RollingPlanInput,
        mut approach_cache: Option<&mut ApproachCache>,
        mut initialize_production: impl FnMut(
            usize,
            &ProductionPlanOption,
            Option<&mut ApproachCache>,
        ) -> SimFriendly,
    ) -> Self {
        let existing_units = input
            .existing_units
            .iter()
            .map(|source| sim_friendly(input, source, true, approach_cache.as_deref_mut()))
            .collect::<Vec<_>>();
        let protected_units = input
            .protected_units
            .iter()
            .map(|source| sim_friendly(input, source, false, approach_cache.as_deref_mut()))
            .collect();
        let production_units = input
            .production_options
            .iter()
            .enumerate()
            .map(|(index, option)| {
                initialize_production(index, option, approach_cache.as_deref_mut())
            })
            .collect();
        let enemies = input
            .enemies
            .iter()
            .cloned()
            .map(|source| SimEnemy {
                hp: source.hp,
                attacks_left: source
                    .stats
                    .max_ammo1
                    .saturating_add(source.stats.max_ammo2)
                    .max(1),
                source,
                destroyed_turn: None,
            })
            .collect::<Vec<_>>();
        let mut existing_units: Vec<SimFriendly> = existing_units;
        let mut protected_units: Vec<SimFriendly> = protected_units;
        let mut production_units: Vec<SimFriendly> = production_units;
        for u in &mut existing_units {
            populate_compact_friendly_fields(u, &enemies);
        }
        for u in &mut protected_units {
            populate_compact_friendly_fields(u, &enemies);
        }
        for u in &mut production_units {
            populate_compact_friendly_fields(u, &enemies);
        }
        let enemy_meta = build_enemy_meta(&enemies);
        let existing_by_enemy_damage = units_by_enemy_damage(&existing_units, &enemies);
        let protected_by_enemy_damage = units_by_enemy_damage(&protected_units, &enemies);
        Self {
            existing_units,
            protected_units,
            production_units,
            enemies,
            enemy_meta,
            existing_by_enemy_damage,
            protected_by_enemy_damage,
            frontage: None,
            lane_ids: HashMap::default(),
            lane_widths: Vec::new(),
            carrier_movement_type: None,
            positional: false,
        }
    }
}

/// 敵メタデータ（出現ターン・遮蔽しきい値）を事前構築する。
fn build_enemy_meta(enemies: &[SimEnemy]) -> Box<[EnemyMeta]> {
    enemies
        .iter()
        .map(|enemy| {
            let shielded_min_max_range =
                if matches!(enemy.source.stats.movement_type, MovementType::Air) {
                    0
                } else if enemy.source.stats.min_range <= 1 {
                    2
                } else {
                    enemy
                        .source
                        .stats
                        .max_range
                        .saturating_add(1)
                        .min(u16::MAX as u32) as u16
                };
            EnemyMeta {
                available_turn: enemy.source.available_turn,
                shielded_min_max_range,
            }
        })
        .collect()
}

/// `SimFriendly` のホットループ用コンパクト表（`targets` / `enemy_attack_compact`）を構築する。
fn populate_compact_friendly_fields(unit: &mut SimFriendly, enemies: &[SimEnemy]) {
    unit.indirect_max_range = if unit.stats.min_range > 1 {
        unit.stats.max_range.min(u16::MAX as u32) as u16
    } else {
        0
    };
    unit.min_raw_ready_turn = unit
        .attack_profiles
        .iter()
        .flatten()
        .map(|p| p.ready_turn)
        .min()
        .unwrap_or(u32::MAX);
    let mut targets = Vec::with_capacity(unit.target_order.len());
    let mut prev_group: Option<(u32, u8)> = None;
    let mut group_id = 0_u16;
    let mut min_attack_turn = u32::MAX;
    for &index in unit.target_order.iter() {
        let Some(profile) = unit.attack_profiles[index] else {
            continue;
        };
        let enemy = &enemies[index];
        let group = (profile.incoming_damage, strategic_rank(&enemy.source.stats));
        if let Some(prev) = prev_group
            && prev != group
        {
            group_id = group_id.saturating_add(1);
        }
        prev_group = Some(group);
        let min_turn = enemy.source.available_turn.max(profile.ready_turn);
        if min_turn < min_attack_turn {
            min_attack_turn = min_turn;
        }
        targets.push(TargetEntry {
            min_turn,
            enemy_index: index.min(u16::MAX as usize) as u16,
            group_id,
            firing_slots: profile
                .firing_slots
                .map_or(u16::MAX, |s| s.min(u16::MAX as u32 - 1) as u16),
            base_damage: profile.base_damage.min(u16::MAX as u32) as u16,
            incoming_damage: profile.incoming_damage.min(u16::MAX as u32) as u16,
            defense_bonus: enemy.source.defense_bonus.min(u16::MAX as u32) as u16,
        });
    }
    unit.targets = targets.into_boxed_slice();
    unit.min_attack_turn = min_attack_turn;

    let mut min_enemy_contact_turn = u32::MAX;
    let compact: Box<[(u16, u32)]> = unit
        .enemy_attack_profiles
        .iter()
        .map(|opt| match opt {
            Some(profile) if profile.base_damage > 0 => {
                let effective_turn = unit.available_turn.max(profile.contact_turn);
                if effective_turn < min_enemy_contact_turn {
                    min_enemy_contact_turn = effective_turn;
                }
                (
                    profile.base_damage.min(u16::MAX as u32) as u16,
                    profile.contact_turn,
                )
            }
            _ => (0, u32::MAX),
        })
        .collect();
    unit.enemy_attack_compact = compact;
    unit.min_enemy_contact_turn = min_enemy_contact_turn;
}

fn units_by_enemy_damage(
    units: &[SimFriendly],
    enemies: &[SimEnemy],
) -> Vec<Box<[EnemyTargetEntry]>> {
    (0..enemies.len())
        .map(|enemy_index| {
            let mut order = units
                .iter()
                .enumerate()
                .filter_map(|(index, unit)| {
                    unit.enemy_attack_profiles[enemy_index].map(|profile| {
                        let indirect_max_range = if unit.stats.min_range > 1 {
                            unit.stats.max_range.min(u16::MAX as u32) as u16
                        } else {
                            0
                        };
                        (
                            std::cmp::Reverse(profile.base_damage),
                            index,
                            EnemyTargetEntry {
                                min_turn: unit.available_turn.max(profile.contact_turn),
                                unit_index: index.min(u16::MAX as usize) as u16,
                                indirect_max_range,
                                base_damage: profile.base_damage.min(u16::MAX as u32) as u16,
                            },
                        )
                    })
                })
                .collect::<Vec<_>>();
            order.sort_unstable_by_key(|&(rev_dmg, idx, _)| (rev_dmg, idx));
            order
                .into_iter()
                .map(|(_, _, entry)| entry)
                .collect::<Vec<_>>()
                .into_boxed_slice()
        })
        .collect()
}

/// 現在観測した敵を排除できる混成パッケージを探索する。
/// 前の手番の計画が今手番に予定した購入を、買えるものだけ買った探索の起点。
fn committed_root(input: &RollingPlanInput) -> SearchState {
    let mut root = SearchState::default();
    for purchase in &input.committed_purchases {
        let slot = ProductionSlot::from(*purchase);
        if root.used_slots.contains(&slot) {
            continue;
        }
        let Some(index) = input
            .production_options
            .iter()
            .position(|option| option.purchase == *purchase)
        else {
            continue;
        };
        if let Some(child) = root.with_affordable_purchase(input, index, slot) {
            root = child;
        }
    }
    root
}

/// 運ぶ砲台を据える陣地と、そこへ据えて撃てるようになるまでの手番数。
///
/// 作戦地点（`deploy_anchor`）の上に砲台を置くと最小射程の内側に入って撃てず被弾するため、
/// 作戦地点を射程（`min_range..=max_range`）に収める自軍側の到達可能マスを選ぶ。
/// 敵に塞がれない経路で最も早く据えられ、自軍都市（修復・補給）で、より後方の安全な位置を優先する。
fn emplacement_site(
    input: &RollingPlanInput,
    carrier: &UnitStats,
    gun: &UnitStats,
    origin: GridPosition,
    approach: &ApproachMap,
    cache: &ApproachCache,
) -> Option<(GridPosition, u32)> {
    let anchor = input.deploy_anchor?;
    let placeable = |position: GridPosition| {
        !approach.is_blocked(position)
            && input
                .map
                .get_terrain(position.x, position.y)
                .is_some_and(|terrain| {
                    cache.terrain_costs[gun.movement_type.as_index()][terrain.as_index()].is_some()
                })
    };
    let movement = carrier.max_movement.max(1);
    let ferry_to = |site: GridPosition| -> Option<(bool, u32)> {
        if site == origin && placeable(site) {
            return Some((false, 0));
        }
        let mut min_blocked = u32::MAX;
        let mut min_unblocked = u32::MAX;
        for (x, y) in input.map.adjacent_tiles(site.x, site.y) {
            let stop = GridPosition { x, y };
            if approach.is_blocked(stop) {
                continue;
            }
            if let Some(cost) = approach.cost_at(stop)
                && cost < min_blocked
            {
                min_blocked = cost;
            }
            if let Some(cost) = approach.unblocked_cost_at(stop)
                && cost < min_unblocked
            {
                min_unblocked = cost;
            }
        }
        if min_blocked != u32::MAX {
            let travel = min_blocked.div_ceil(movement);
            return Some((false, travel.max(1)));
        }
        if min_unblocked != u32::MAX {
            let travel = min_unblocked.div_ceil(movement).saturating_add(1);
            return Some((true, travel.max(1)));
        }
        None
    };

    let min_range = gun.min_range.max(1);
    let max_range = gun.max_range.max(min_range);
    let best_in_range = cells_within(&input.map, anchor, max_range)
        .filter(|(cell, distance)| *distance >= min_range && placeable(*cell))
        .filter_map(|(cell, distance)| {
            let (blocked_fallback, ferry) = ferry_to(cell)?;
            let is_city = cache.is_owned_city(cell);
            Some((
                (
                    blocked_fallback,
                    ferry,
                    !is_city,
                    std::cmp::Reverse(distance),
                    cell.y,
                    cell.x,
                ),
                cell,
                ferry,
            ))
        })
        .min_by_key(|(key, ..)| *key);
    if let Some((_, site, ferry)) = best_in_range {
        return Some((site, ferry));
    }

    // 射程帯に置けるマスが無い極小盤面のみ、作戦地点の近傍へフォールバックする。
    let fallback_site = if placeable(anchor) {
        Some(anchor)
    } else {
        cells_within(&input.map, anchor, 2)
            .filter(|(cell, _)| placeable(*cell))
            .min_by_key(|(cell, distance)| (*distance, cell.y, cell.x))
            .map(|(cell, _)| cell)
    }?;
    let (_, ferry) = ferry_to(fallback_site)?;
    Some((fallback_site, ferry))
}

/// 砲台を運ぶ輸送部隊。運ばれる砲台でなければNone。
fn ferry_carrier<'a>(input: &'a RollingPlanInput, stats: &UnitStats) -> Option<&'a UnitStats> {
    if crate::ai::code_path::is_extended() || !is_ferried_gun(stats) {
        return None;
    }
    input
        .artillery_carrier
        .as_ref()
        .filter(|carrier| carrier.loadable_unit_types.contains(&stats.unit_type))
}

fn plan_search_turns(input: &RollingPlanInput) -> u32 {
    input.hard_deadline.unwrap_or(DEFAULT_SEARCH_TURNS).max(1)
}

/// `SimulationCatalog` を 1 回の `choose_rolling_plan` 内で共有・遅延構築するためのラッパ。
/// `evaluate_fixed_package` が `reusable` で終了するときは必要な購入候補だけ構築し、
/// 探索 (`plan_force_package`) や `left_shift_purchases` が同じ `ApproachCache` /
/// `BattleFrontage` を使い回せるようにする。
impl SimulationCatalog {
    fn new_lazy(input: &RollingPlanInput) -> (Self, Option<ApproachCache>, Vec<bool>) {
        if crate::ai::code_path::is_extended() {
            let built = Self::new_extended(input);
            let flags = vec![true; built.production_units.len()];
            return (built, None, flags);
        }
        let frontage = battle_frontage(input);
        let mut approach_cache = ApproachCache::new(input);
        let existing_units = input
            .existing_units
            .iter()
            .map(|source| sim_friendly(input, source, true, Some(&mut approach_cache)))
            .collect::<Vec<_>>();
        let protected_units: Vec<SimFriendly> = input
            .protected_units
            .iter()
            .map(|source| sim_friendly(input, source, false, Some(&mut approach_cache)))
            .collect();
        let enemies = input
            .enemies
            .iter()
            .cloned()
            .map(|source| SimEnemy {
                hp: source.hp,
                attacks_left: source
                    .stats
                    .max_ammo1
                    .saturating_add(source.stats.max_ammo2)
                    .max(1),
                source,
                destroyed_turn: None,
            })
            .collect::<Vec<_>>();
        let enemy_meta = build_enemy_meta(&enemies);
        let existing_by_enemy_damage = units_by_enemy_damage(&existing_units, &enemies);
        let protected_by_enemy_damage = units_by_enemy_damage(&protected_units, &enemies);
        let placeholder_count = input.production_options.len();
        let placeholder = SimFriendly {
            purchase: None,
            capture_contract: None,
            protection_completion_turn: None,
            survived_protection_completion: None,
            stats: input.production_options.first().map_or_else(
                || UnitStats {
                    unit_type: UnitType::Infantry,
                    cost: 0,
                    max_movement: 0,
                    movement_type: MovementType::Infantry,
                    max_fuel: 0,
                    daily_fuel_consumption: 0,
                    max_ammo1: 0,
                    max_ammo2: 0,
                    min_range: 1,
                    max_range: 1,
                    max_cargo: 0,
                    can_capture: false,
                    loadable_unit_types: Vec::new(),
                    ammo1_cost: 0,
                    ammo2_cost: 0,
                    can_supply: false,
                },
                |o| o.stats.clone(),
            ),
            hp: 0,
            initial_hp: 0,
            available_turn: 0,
            attacks_left: 0,
            attack_profiles: Arc::from([]),
            enemy_attack_profiles: Arc::from([]),
            target_order: Arc::from([]),
            targets: Box::new([]),
            min_attack_turn: u32::MAX,
            min_raw_ready_turn: u32::MAX,
            indirect_max_range: 0,
            min_enemy_contact_turn: u32::MAX,
            enemy_attack_compact: Box::new([]),
            front_strength: 0,
            is_indirect: false,
            is_ground_direct: false,
            lane_ground_direct: false,
            lane_id: None,
        };
        let production_units = vec![placeholder; placeholder_count];
        let ready = vec![false; placeholder_count];
        let mut catalog = Self {
            existing_units,
            protected_units,
            production_units,
            enemies,
            enemy_meta,
            existing_by_enemy_damage,
            protected_by_enemy_damage,
            frontage,
            lane_ids: HashMap::default(),
            lane_widths: Vec::new(),
            carrier_movement_type: input
                .artillery_carrier
                .as_ref()
                .map(|carrier| carrier.movement_type),
            positional: input.positional,
        };
        catalog.init_lane_metadata();
        (catalog, Some(approach_cache), ready)
    }

    fn ensure_production_indices(
        &mut self,
        input: &RollingPlanInput,
        approach_cache: &mut ApproachCache,
        templates: &mut HashMap<(GridPosition, UnitType), EngagementTemplate>,
        ready: &mut [bool],
        indices: &[usize],
    ) {
        for &index in indices {
            if ready[index] {
                continue;
            }
            let option = &input.production_options[index];
            let key = (option.purchase.facility, option.purchase.unit_type);
            let available_turn = option.purchase.build_turn.saturating_add(1);
            let mut simulated = match templates.get(&key) {
                Some(template) if template.matches(option) => {
                    template.instantiate(available_turn, 100, true, None)
                }
                _ => {
                    let template = EngagementTemplate::build(
                        input,
                        &option.stats,
                        option.purchase.facility,
                        &option.engageable_enemy_indices,
                        Some(approach_cache),
                    );
                    let simulated = template.instantiate(available_turn, 100, true, None);
                    templates.insert(key, template);
                    simulated
                }
            };
            self.assign_unit_lane(&mut simulated);
            self.production_units[index] = simulated;
            ready[index] = true;
        }
    }

    fn ensure_all_production(
        &mut self,
        input: &RollingPlanInput,
        approach_cache: &mut ApproachCache,
        templates: &mut HashMap<(GridPosition, UnitType), EngagementTemplate>,
        ready: &mut [bool],
    ) {
        for (index, option) in input.production_options.iter().enumerate() {
            if ready[index] {
                continue;
            }
            let key = (option.purchase.facility, option.purchase.unit_type);
            let available_turn = option.purchase.build_turn.saturating_add(1);
            let mut simulated = match templates.get(&key) {
                Some(template) if template.matches(option) => {
                    template.instantiate(available_turn, 100, true, None)
                }
                _ => {
                    let template = EngagementTemplate::build(
                        input,
                        &option.stats,
                        option.purchase.facility,
                        &option.engageable_enemy_indices,
                        Some(approach_cache),
                    );
                    let simulated = template.instantiate(available_turn, 100, true, None);
                    templates.insert(key, template);
                    simulated
                }
            };
            self.assign_unit_lane(&mut simulated);
            self.production_units[index] = simulated;
            ready[index] = true;
        }
    }
}

/// 同一 `RollingPlanInput` で `evaluate_fixed_package` と `plan_force_package` が
/// `SimulationCatalog` / `ApproachCache` / `BattleFrontage` / `templates` を共有するセッション。
pub(crate) struct RollingPlanSession {
    catalog: SimulationCatalog,
    approach_cache: Option<ApproachCache>,
    templates: HashMap<(GridPosition, UnitType), EngagementTemplate>,
    ready: Vec<bool>,
}

impl RollingPlanSession {
    pub(crate) fn new(input: &RollingPlanInput) -> Self {
        let (catalog, approach_cache, ready) = SimulationCatalog::new_lazy(input);
        Self {
            catalog,
            approach_cache,
            templates: HashMap::default(),
            ready,
        }
    }

    pub(crate) fn evaluate_fixed_package(
        &mut self,
        input: &RollingPlanInput,
        purchases: &[PlannedPurchase],
    ) -> Result<ForcePackagePlan, FixedPackageError> {
        let shifted = left_shift_purchases(input, purchases);
        let scheduled = if slots_with_carriers(input, &shifted).is_some() {
            shifted
        } else {
            purchases.to_vec()
        };
        let Some(carrier_slots) = slots_with_carriers(input, &scheduled) else {
            return Err(FixedPackageError::ProductionSlotUnavailable);
        };
        let mut indexed = scheduled
            .iter()
            .map(|purchase| {
                input
                    .production_options
                    .iter()
                    .position(|option| option.purchase == *purchase)
                    .map(|index| (purchase.build_turn, index))
                    .ok_or(FixedPackageError::ProductionSlotUnavailable)
            })
            .collect::<Result<Vec<_>, _>>()?;
        indexed.sort_unstable_by_key(|(build_turn, _)| *build_turn);

        let mut state = SearchState::default();
        for (build_turn, option_index) in indexed {
            let option = &input.production_options[option_index];
            let slot = ProductionSlot {
                facility: option.purchase.facility,
                build_turn,
            };
            if !state.used_slots.insert(slot) {
                return Err(FixedPackageError::DuplicateProductionSlot);
            }
            state.cost = state.cost.saturating_add(option.purchase.cost);
            let available = input
                .current_funds
                .saturating_add(input.income_per_turn.saturating_mul(build_turn));
            if state.cost > available {
                return Err(FixedPackageError::FundingUnavailable);
            }
            state.option_indices.push(option_index);
        }
        state.used_slots = carrier_slots;

        if let Some(cache) = self.approach_cache.as_mut() {
            self.catalog.ensure_production_indices(
                input,
                cache,
                &mut self.templates,
                &mut self.ready,
                &state.option_indices,
            );
        }
        let search_turns = plan_search_turns(input);
        Ok(simulate_state_with_catalog(
            input,
            &self.catalog,
            &state,
            search_turns,
        ))
    }

    pub(crate) fn plan_force_package(
        &mut self,
        input: &RollingPlanInput,
    ) -> Option<ForcePackagePlan> {
        if crate::ai::code_path::is_extended() {
            return force_package::plan_force_package(input);
        }
        if let Some(cache) = self.approach_cache.as_mut() {
            self.catalog
                .ensure_all_production(input, cache, &mut self.templates, &mut self.ready);
        }
        plan_force_package_with_catalog(input, &self.catalog)
    }
}

pub(crate) fn plan_force_package(input: &RollingPlanInput) -> Option<ForcePackagePlan> {
    // 小規模マップのV4は extended 側の実装を使う。
    if crate::ai::code_path::is_extended() {
        return force_package::plan_force_package(input);
    }
    let catalog = SimulationCatalog::new(input);
    plan_force_package_with_catalog(input, &catalog)
}

fn plan_force_package_with_catalog(
    input: &RollingPlanInput,
    catalog: &SimulationCatalog,
) -> Option<ForcePackagePlan> {
    #[cfg(not(target_arch = "wasm32"))]
    let trace_timing = std::env::var_os("OPENWARS_TRACE_PROD_TIMING").is_some();
    #[cfg(not(target_arch = "wasm32"))]
    let catalog_us = 0_u64;
    if input.enemies.is_empty() {
        let search_turns = input
            .hard_deadline
            .or(input.capture_completion_turn)
            .unwrap_or(1)
            .max(1);
        let mut plan =
            simulate_state_with_catalog(input, catalog, &SearchState::default(), search_turns);
        plan.candidates_considered = 1;
        return Some(plan);
    }

    let search_turns = plan_search_turns(input);
    if input.production_options.is_empty() {
        // 空き生産枠が無い手番でも、既存編成だけで任務を継続できるかは評価する。
        // ここでNoneにすると永続Planの実行・予実監視まで途切れてしまう。
        let mut plan =
            simulate_state_with_catalog(input, catalog, &SearchState::default(), search_turns);
        plan.candidates_considered = 1;
        return Some(plan);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let beam_started = std::time::Instant::now();
    let root = committed_root(input);
    let root_run = CombatRun::start(catalog, &root);
    let mut root_scratch = CombatScratch::for_catalog(catalog);
    let root_score = {
        let mut finished = root_run.clone();
        finished.advance_to_with_scratch(input, search_turns, &mut root_scratch, false);
        finished.to_score(input, root.cost)
    };
    let mut frontier: Vec<(SearchState, CombatRun<'_>, PlanScore)> =
        vec![(root, root_run, root_score)];
    // 探索中はスカラー値の PlanScore と SearchState だけを比較し、
    // 最後に選ばれた勝者 1 件だけフルの ForcePackagePlan を構築する。
    let mut best_within_deadline: Option<(PlanScore, SearchState)> = None;
    let mut best_feasible: Option<(PlanScore, SearchState)> = None;
    let mut best_effort: Option<(PlanScore, SearchState)> = None;
    let mut best_hold: Option<(PlanScore, SearchState)> = None;
    let holds_objective = input.hold_window.is_some();
    // 判断の記録: 購入ごとの、それを買わない最良の案
    let mut runner_ups = recording().then(|| RunnerUps::new(input));
    let mut considered = 0_usize;
    let mut truncated = false;

    // 実在するfacility-turnを1枠ずつ処理する。同じ枠の全兵種を深さごとに
    // 再展開すると、首都攻略のような長い購入列で同じ組合せを大量に作る。
    // 「作らない」または「この枠で1兵種を作る」を一度だけ分岐すれば、探索対象を
    // 減らさずにゲームルールの1施設1生産へ一致させられる。
    let options_by_slot = group_production_options_by_slot(input);
    let mut slots = options_by_slot.into_iter().collect::<Vec<_>>();
    slots.sort_unstable_by_key(|(slot, _)| (slot.build_turn, slot.facility.y, slot.facility.x));

    for (slot, option_indices) in slots {
        // この枠の生産unitは生産turnの翌turnから交戦する。それまでの交戦は親案と同じなので、
        // 親案を生産turnまで進めた途中状態から子案を再開する。
        let resume_turn = slot.build_turn.min(search_turns);
        let mut candidates: Vec<BeamCandidate> = Vec::with_capacity(frontier.len() * 2);
        for (parent_idx, (state, run, _)) in frontier.iter_mut().enumerate() {
            run.advance_to_with_scratch(input, resume_turn, &mut root_scratch, false);
            if state.used_slots.contains(&slot) {
                // 約束した購入で埋まっている枠には、別の購入を重ねない。
                // skip 枝は親と同一なのでスコアを再計算せず再利用する。
                candidates.push(BeamCandidate::Skip { parent_idx });
                continue;
            }
            // この枠を使わない案も残す（親スコアを再利用）。
            candidates.push(BeamCandidate::Skip { parent_idx });
            for option_index in &option_indices {
                if let Some((companion, cost)) =
                    state.check_affordable_purchase(input, *option_index, slot)
                {
                    candidates.push(BeamCandidate::Buy {
                        parent_idx,
                        option_index: *option_index,
                        companion,
                        cost,
                    });
                }
            }
        }

        // 同じbeam層の各状態はsnapshotだけを読む独立計算である。nativeではワーカーごとの
        // 再利用バッファで並列評価し、結果は入力順へ戻してから最良案を逐次更新するため、
        // 同点時の選択は完全に不変。
        let frontier_ref = &frontier;
        let scores = crate::ai::deterministic_parallel::map_ordered_with_init(
            candidates.clone(),
            || {
                (
                    CombatRun::empty(catalog),
                    CombatScratch::for_catalog(catalog),
                )
            },
            |(finished, scratch), cand| match cand {
                BeamCandidate::Skip { parent_idx } => frontier_ref[parent_idx].2,
                BeamCandidate::Buy {
                    parent_idx,
                    option_index,
                    cost,
                    ..
                } => {
                    let unit = &catalog.production_units[option_index];
                    let parent_run = &frontier_ref[parent_idx].1;
                    let parent_score = frontier_ref[parent_idx].2;
                    // 探索期間内に交戦も被弾も遮蔽も占領も起きず、かつ保持価値にも寄与しない
                    // 購入案はシミュレーション結果を親から変えないため、再計算を省略する。
                    let no_hold_value = input
                        .hold_window
                        .is_none_or(|w| unit.available_turn > w || unit.min_raw_ready_turn > w);
                    let inert = !unit.stats.can_capture
                        && no_hold_value
                        && (unit.available_turn > search_turns
                            || (unit.min_attack_turn > search_turns
                                && unit.min_enemy_contact_turn > search_turns
                                && !unit.is_ground_direct)
                            || parent_run.finished);
                    if inert {
                        PlanScore {
                            production_cost: cost,
                            ..parent_score
                        }
                    } else {
                        finished.clone_from_run(parent_run);
                        finished.add_production(option_index);
                        finished.advance_to_with_scratch(input, search_turns, scratch, false);
                        finished.to_score(input, cost)
                    }
                }
            },
        );

        let materialize = |cand: BeamCandidate| -> SearchState {
            match cand {
                BeamCandidate::Skip { parent_idx } => frontier[parent_idx].0.clone(),
                BeamCandidate::Buy {
                    parent_idx,
                    option_index,
                    companion,
                    cost,
                } => frontier[parent_idx].0.apply_checked_purchase(
                    input,
                    option_index,
                    slot,
                    companion,
                    cost,
                ),
            }
        };

        for (cand, &score) in candidates.iter().copied().zip(scores.iter()) {
            considered = considered.saturating_add(1);
            if score.feasible && holds_objective && input.economy_of_force {
                // 戦力節約の守りは、保持できる最も安い案を選び、残りを主戦場へ回す。
                update_cheapest_score_lazy(&mut best_hold, score, || materialize(cand));
            } else if score.feasible && holds_objective {
                // 保持できる案同士は、最も安い案ではなく前線全体を最も削る案を選ぶ。
                // 局地の最小限の購入で残りの資金と施設を遊ばせないためである。
                update_best_hold_score_lazy(&mut best_hold, score, || materialize(cand));
            } else if score.feasible {
                update_best_feasible_score_lazy(
                    &mut best_feasible,
                    score,
                    input.delay_cost_per_turn,
                    || materialize(cand),
                );
                if input.hard_deadline.is_some_and(|deadline| {
                    score.elimination_turn.is_some_and(|turn| turn <= deadline)
                }) {
                    update_best_feasible_score_lazy(
                        &mut best_within_deadline,
                        score,
                        input.delay_cost_per_turn,
                        || materialize(cand),
                    );
                }
            }
            update_best_effort_score_lazy(&mut best_effort, score, || materialize(cand));
            if let Some(runner_ups) = &mut runner_ups {
                runner_ups.offer(input, score, || materialize(cand));
            }
        }

        let beam_width = input.search_beam_width.clamp(1, SEARCH_BEAM_WIDTH);
        let mut survivor_indices: Vec<usize> = (0..candidates.len()).collect();
        if survivor_indices.len() > beam_width {
            truncated = true;
            // 安定ソートで同点時の入力順を保持する。
            survivor_indices.sort_by_key(|&idx| {
                let score = scores[idx];
                (
                    holds_objective && !score.feasible,
                    score.remaining_hp,
                    score.expected_loss,
                    score.completion_for_ordering(),
                    score.production_cost,
                )
            });
            survivor_indices.truncate(beam_width);
        }
        let mut next_frontier = Vec::with_capacity(survivor_indices.len());
        for idx in survivor_indices {
            let cand = candidates[idx];
            let score = scores[idx];
            match cand {
                BeamCandidate::Skip { parent_idx } => {
                    next_frontier.push((
                        frontier[parent_idx].0.clone(),
                        frontier[parent_idx].1.clone(),
                        score,
                    ));
                }
                BeamCandidate::Buy {
                    parent_idx,
                    option_index,
                    companion,
                    cost,
                } => {
                    let child_state = frontier[parent_idx].0.apply_checked_purchase(
                        input,
                        option_index,
                        slot,
                        companion,
                        cost,
                    );
                    let child_run = frontier[parent_idx].1.with_purchase(option_index);
                    next_frontier.push((child_state, child_run, score));
                }
            }
        }
        frontier = next_frontier;
        if frontier.is_empty() {
            break;
        }
    }

    let (winner_score, winner_state) = best_within_deadline
        .or(best_hold)
        .or(best_feasible)
        .or(best_effort)?;
    let mut selected = simulate_state_with_catalog(input, catalog, &winner_state, search_turns);
    if !selected.feasible {
        // 実行不能な将来列のために現在の空き施設と現金を寝かせない。今出せる
        // 直接戦闘要員を前線screenとして加え、資金が競合する最も遅い予定から
        // 次revisionへ送り返す。実行可能案の高価な必須counter予約には触れない。
        selected = fill_best_effort_current_screen(input, catalog, selected, search_turns);
    }
    #[cfg(not(target_arch = "wasm32"))]
    let beam_us = beam_started.elapsed().as_micros() as u64;
    #[cfg(not(target_arch = "wasm32"))]
    let ls_started = std::time::Instant::now();
    // 同じ施設・同じ兵種を後の手番に置く理由がなく、資金も足りるなら最早枠へ寄せる。
    // beam探索では将来収入で複数機を買う枝が残りやすいため、編成を変えずに
    // 生産だけを前倒しして「計画はあるのに今手番の施設が遊ぶ」状態を除く。
    let shifted_purchases = left_shift_purchases(input, &selected.purchases);
    if shifted_purchases != selected.purchases
        && slots_with_carriers(input, &shifted_purchases).is_some()
        && let Ok(mut shifted) =
            evaluate_fixed_package_with_catalog(input, catalog, &shifted_purchases)
    {
        shifted.candidates_considered = considered;
        shifted.search_truncated = truncated;
        selected = shifted;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if trace_timing {
        eprintln!(
            "PROD_RP_DETAIL catalog_us={} beam_us={} ls_us={} opts={} enemies={} cands={}",
            catalog_us,
            beam_us,
            ls_started.elapsed().as_micros(),
            input.production_options.len(),
            input.enemies.len(),
            considered
        );
    }
    selected.candidates_considered = considered;
    selected.search_truncated = truncated;
    if let Some(runner_ups) = runner_ups {
        let winner = (winner_score, &winner_state);
        selected.why = runner_ups.explain(input, winner, &selected.purchases);
    }
    Some(selected)
}

/// best-effort案の未使用current slotを、即時投入できる直接戦闘unitで埋める。
fn fill_best_effort_current_screen(
    input: &RollingPlanInput,
    catalog: &SimulationCatalog,
    selected: ForcePackagePlan,
    search_turns: u32,
) -> ForcePackagePlan {
    let mut purchases = selected.purchases.clone();
    // 運ぶ砲台に付ける補給輸送車の施設も使用済みとして扱う。
    let Some(initial_slots) = slots_with_carriers(input, &purchases) else {
        return selected;
    };
    let mut used_current_facilities = initial_slots
        .iter()
        .filter(|slot| slot.build_turn == 0)
        .map(|slot| slot.facility)
        .collect::<HashSet<_>>();
    let mut current_cost = purchases
        .iter()
        .filter(|purchase| purchase.build_turn == 0)
        .map(|purchase| purchase.cost)
        .fold(0_u32, u32::saturating_add);
    let current_budget = input.current_funds;
    let mut facilities = input
        .production_options
        .iter()
        .filter(|option| option.purchase.build_turn == 0)
        .map(|option| option.purchase.facility)
        .collect::<Vec<_>>();
    facilities.sort_unstable_by_key(|facility| (facility.y, facility.x));
    facilities.dedup();

    for facility in facilities {
        if used_current_facilities.contains(&facility) {
            continue;
        }
        let affordable = current_budget.saturating_sub(current_cost);
        let candidate = input
            .production_options
            .iter()
            .filter(|option| {
                option.purchase.build_turn == 0
                    && option.purchase.facility == facility
                    && option.purchase.cost <= affordable
                    && option.stats.min_range <= 1
                    && !option.engageable_enemy_indices.is_empty()
            })
            .max_by_key(|option| {
                let outgoing = option
                    .engageable_enemy_indices
                    .iter()
                    .map(|index| {
                        best_damage(
                            &input.damage_chart,
                            option.stats.unit_type,
                            input.enemies[*index].stats.unit_type,
                        )
                    })
                    .max()
                    .unwrap_or_default();
                let incoming = input
                    .enemies
                    .iter()
                    .map(|enemy| {
                        best_damage(
                            &input.damage_chart,
                            enemy.stats.unit_type,
                            option.stats.unit_type,
                        )
                    })
                    .max()
                    .unwrap_or_default();
                let exchange = outgoing.saturating_mul(100) / incoming.saturating_add(1);
                (
                    exchange,
                    outgoing,
                    std::cmp::Reverse(incoming),
                    std::cmp::Reverse(option.purchase.cost),
                )
            });
        let Some(candidate) = candidate else {
            continue;
        };
        // 計画が将来の手番に予定した購入（資金を貯めて買う中戦車・重戦車など）の資金を、
        // 今手番の安い穴埋めで食いつぶさない。予定を残したまま払える穴埋めだけを加える。
        let mut with_candidate = purchases.clone();
        with_candidate.push(candidate.purchase);
        if !funding_suffices(input, &with_candidate)
            || slots_with_carriers(input, &with_candidate).is_none()
        {
            continue;
        }
        purchases = with_candidate;
        used_current_facilities.insert(facility);
        current_cost = current_cost.saturating_add(candidate.purchase.cost);
    }

    // 穴埋めは将来の予定の資金を残す範囲に限ったため、ここで予定を外すことはない。
    // 元の計画自体が払えない場合に限り、最遠の予定から外す。
    while !funding_suffices(input, &purchases) {
        let Some((index, _)) = purchases
            .iter()
            .enumerate()
            .filter(|(_, purchase)| purchase.build_turn > 0)
            .max_by_key(|(_, purchase)| purchase.build_turn)
        else {
            return selected;
        };
        purchases.remove(index);
    }

    let mut indexed = Vec::with_capacity(purchases.len());
    for purchase in &purchases {
        let Some(index) = input
            .production_options
            .iter()
            .position(|option| option.purchase == *purchase)
        else {
            return selected;
        };
        indexed.push(index);
    }
    let Some(used_slots) = slots_with_carriers(input, &purchases) else {
        return selected;
    };
    let ferried_guns = indexed
        .iter()
        .filter(|index| is_ferried_purchase(input, &input.production_options[**index].stats))
        .count();
    let state = SearchState {
        used_capture_targets: HashSet::default(),
        option_indices: indexed,
        used_slots,
        cost: purchases
            .iter()
            .map(|purchase| purchase.cost)
            .fold(0_u32, u32::saturating_add),
        ferried_guns,
    };
    let mut augmented = simulate_state_with_catalog(input, catalog, &state, search_turns);
    augmented.candidates_considered = selected.candidates_considered;
    augmented.search_truncated = selected.search_truncated;
    augmented
}

fn update_best_effort(best: &mut Option<ForcePackagePlan>, candidate: &ForcePackagePlan) {
    let candidate_key = (
        candidate.remaining_hp(),
        candidate.expected_loss,
        candidate.first_attack_turn.unwrap_or(u32::MAX),
        candidate.production_cost,
    );
    if best.as_ref().is_none_or(|current| {
        candidate_key
            < (
                current.remaining_hp(),
                current.expected_loss,
                current.first_attack_turn.unwrap_or(u32::MAX),
                current.production_cost,
            )
    }) {
        *best = Some(candidate.clone());
    }
}

/// 選ばれた編成を変えず、各購入を最も早い実行可能枠へ移す。
///
/// 候補は作戦地点へ交戦可能な施設・兵種だけに絞り込み済みなので、新たに確保した
/// 生産施設も利用する。仮置きするたび全手番の累積資金を確認し、将来収入の先食いは
/// 許さない。
fn left_shift_purchases(
    input: &RollingPlanInput,
    purchases: &[PlannedPurchase],
) -> Vec<PlannedPurchase> {
    let mut ordered = purchases.to_vec();
    ordered.sort_unstable_by_key(|purchase| {
        (
            purchase.build_turn,
            purchase.facility.y,
            purchase.facility.x,
        )
    });

    let mut shifted = Vec::with_capacity(ordered.len());
    let mut used_slots = HashSet::default();
    // まだ処理していない購入の元予定枠は先に確保する。前倒し先がその枠を奪うと、
    // 後続購入が元へ戻ったときに同一施設・同一手番の重複が発生する。
    let mut reserved_original_slots = ordered
        .iter()
        .copied()
        .map(ProductionSlot::from)
        .collect::<HashSet<_>>();
    for purchase in ordered {
        let original_slot = ProductionSlot::from(purchase);
        reserved_original_slots.remove(&original_slot);
        let mut candidates = input
            .production_options
            .iter()
            .map(|option| option.purchase)
            .filter(|candidate| {
                candidate.unit_type == purchase.unit_type
                    && candidate.build_turn <= purchase.build_turn
            })
            .collect::<Vec<_>>();
        candidates.sort_unstable_by_key(|candidate| {
            (
                candidate.build_turn,
                candidate.facility != purchase.facility,
                candidate.facility.y,
                candidate.facility.x,
            )
        });

        let replacement = candidates.into_iter().find(|candidate| {
            let slot = ProductionSlot::from(*candidate);
            if used_slots.contains(&slot) || reserved_original_slots.contains(&slot) {
                return false;
            }
            let mut tentative = shifted.clone();
            tentative.push(*candidate);
            funding_suffices(input, &tentative)
        });
        let selected = replacement.unwrap_or(purchase);
        used_slots.insert(ProductionSlot::from(selected));
        shifted.push(selected);
    }
    shifted.sort_unstable_by_key(|purchase| {
        (
            purchase.build_turn,
            purchase.facility.y,
            purchase.facility.x,
        )
    });
    shifted
}

fn funding_suffices(input: &RollingPlanInput, purchases: &[PlannedPurchase]) -> bool {
    let last_turn = purchases
        .iter()
        .map(|purchase| purchase.build_turn)
        .max()
        .unwrap_or(0);
    (0..=last_turn).all(|turn| {
        let required: u32 = purchases
            .iter()
            .filter(|purchase| purchase.build_turn <= turn)
            .map(|purchase| purchase.cost)
            .sum();
        let available = input
            .current_funds
            .saturating_add(input.income_per_turn.saturating_mul(turn));
        required <= available
    })
}

/// 前revisionの未実行購入列を、現在盤面の生産候補と資金へ載せ直して再評価する。
///
/// 新しい最適案を探す関数とは分離し、現行案を候補集合から消さずに比較できるようにする。
/// ここで失敗した計画だけが「実行不能」として撤回候補になる。
fn evaluate_fixed_package_with_catalog(
    input: &RollingPlanInput,
    catalog: &SimulationCatalog,
    purchases: &[PlannedPurchase],
) -> Result<ForcePackagePlan, FixedPackageError> {
    let Some(carrier_slots) = slots_with_carriers(input, purchases) else {
        return Err(FixedPackageError::ProductionSlotUnavailable);
    };
    let mut indexed = purchases
        .iter()
        .map(|purchase| {
            input
                .production_options
                .iter()
                .position(|option| option.purchase == *purchase)
                .map(|index| (purchase.build_turn, index))
                .ok_or(FixedPackageError::ProductionSlotUnavailable)
        })
        .collect::<Result<Vec<_>, _>>()?;
    indexed.sort_unstable_by_key(|(build_turn, _)| *build_turn);

    let mut state = SearchState::default();
    for (build_turn, option_index) in indexed {
        let option = &input.production_options[option_index];
        let slot = ProductionSlot {
            facility: option.purchase.facility,
            build_turn,
        };
        if !state.used_slots.insert(slot) {
            return Err(FixedPackageError::DuplicateProductionSlot);
        }
        state.cost = state.cost.saturating_add(option.purchase.cost);
        let available = input
            .current_funds
            .saturating_add(input.income_per_turn.saturating_mul(build_turn));
        if state.cost > available {
            return Err(FixedPackageError::FundingUnavailable);
        }
        state.option_indices.push(option_index);
    }
    state.used_slots = carrier_slots;

    let search_turns = plan_search_turns(input);
    Ok(simulate_state_with_catalog(
        input,
        catalog,
        &state,
        search_turns,
    ))
}

pub(crate) fn evaluate_fixed_package(
    input: &RollingPlanInput,
    purchases: &[PlannedPurchase],
) -> Result<ForcePackagePlan, FixedPackageError> {
    let mut session = RollingPlanSession::new(input);
    session.evaluate_fixed_package(input, purchases)
}

#[cfg(test)]
fn simulate_state(
    input: &RollingPlanInput,
    state: &SearchState,
    search_turns: u32,
) -> ForcePackagePlan {
    let catalog = SimulationCatalog::new(input);
    simulate_state_with_catalog(input, &catalog, state, search_turns)
}

fn simulate_state_with_catalog(
    input: &RollingPlanInput,
    catalog: &SimulationCatalog,
    state: &SearchState,
    search_turns: u32,
) -> ForcePackagePlan {
    // 小規模マップのV4は extended 側の実装を使う。
    if crate::ai::code_path::is_extended() {
        return combat_capture_simulation::simulate_state_with_catalog(
            input,
            catalog,
            state,
            search_turns,
        );
    }
    let mut run = CombatRun::start(catalog, state);
    run.advance_to(input, search_turns);
    trace_hold_assessment(input, &run, state);
    run.into_plan(input, state)
}

/// 固定購入案の保持判定について、実際に加算する敵味方と金額だけを診断する。
fn trace_hold_assessment(input: &RollingPlanInput, run: &CombatRun<'_>, state: &SearchState) {
    if !input.defensive_emplacement || std::env::var_os("OPENWARS_HOLD_VALUE_TRACE").is_none() {
        return;
    }
    if std::env::var("OPENWARS_HOLD_VALUE_TRACE").as_deref() == Ok("single")
        && state.option_indices.len() != 1
    {
        return;
    }
    let Some(window) = input.hold_window else {
        return;
    };
    eprintln!(
        "HOLD_ASSESSMENT {}",
        serde_json::json!({
            "anchor": input.deploy_anchor.map(|p| [p.x, p.y]),
            "funds": input.current_funds, "window": window, "simulated_through": run.completed_turns,
            "friendly_value": run.surviving_friendly_value(window),
            "enemy_value": run.surviving_enemy_value(input, window),
            "holds": run.holds_objective(input, window),
            "ground_chokepoint_width":run.catalog.frontage.as_ref().map(|f|f.ground_chokepoint_width),
            "screen_at_simulation_end":run.living_ground_direct_count(run.completed_turns),
            "purchases": state.option_indices.iter().map(|&i| {
                let p = input.production_options[i].purchase;
                serde_json::json!({"unit": p.unit_type.as_str(), "facility": [p.facility.x,p.facility.y], "turn":p.build_turn})
            }).collect::<Vec<_>>(),
            "friendly": (0..run.friendly_states.len()).map(|i| {
                let unit = run.friendly(i); let hp = run.friendly_states[i].hp;
                let counted = unit.available_turn <= window && unit.attack_profiles.iter().flatten().any(|p| p.ready_turn <= window);
                serde_json::json!({"unit":unit.stats.unit_type.as_str(), "hp":hp, "cost":unit.stats.cost, "counted":counted,
                "available_turn":unit.available_turn,
                "earliest_attack":unit.attack_profiles.iter().flatten().map(|p|p.ready_turn).min(),
                "shots":unit.attacks_left.saturating_sub(run.friendly_states[i].attacks_left),
                "earliest_live_target_attack":unit.attack_profiles.iter().enumerate()
                    .filter(|(j,_)| run.enemy_states[*j].hp > 0)
                    .filter_map(|(_,p)|p.as_ref().map(|p|p.ready_turn)).min(),
                "lane_width":run.catalog.frontage.as_ref().and_then(|f|f.width(&FiringLane::with_carrier(&unit.stats,run.catalog.carrier_movement_type)))})
            }).collect::<Vec<_>>(),
            "enemy": run.catalog.enemies.iter().zip(&run.enemy_states).enumerate().map(|(i,(unit, state))| {
                let counted = unit.source.available_turn <= window && input.hold_contestants.get(i).copied().unwrap_or(true);
                serde_json::json!({"unit":unit.source.stats.unit_type.as_str(), "position":[unit.source.position.x,unit.source.position.y], "hp":state.hp, "cost":unit.source.stats.cost, "counted":counted})
            }).collect::<Vec<_>>(),
        })
    );
}

/// 1購入案の交戦シミュレーションの途中状態。
///
/// 交戦条件（兵種・射程・接触turn）は探索中不変なので `SimulationCatalog` を参照し、
/// 1候補ごとに変わるHP・残弾・撃破turnと経過turnだけを持つ。生産unitは生産turnの
/// 翌turnまで交戦しないため、親案を生産turnまで進めた状態から子案を再開できる。
#[derive(Clone)]
struct CombatRun<'c> {
    catalog: &'c SimulationCatalog,
    /// 戦闘に加わる生産案（`catalog.production_units` の添字、購入列の順）。
    production: Vec<usize>,
    /// 友軍の攻撃優先順（`catalog.frontage.is_some()` 時のみソート済み、`is_none()` 時は `0..len`）。
    order: Vec<usize>,
    /// 既存unit、生産unitの順に並ぶ友軍の状態。
    friendly_states: Vec<UnitCombatState>,
    protected_states: Vec<UnitCombatState>,
    enemy_states: Vec<EnemyCombatState>,
    first_attack_turn: Option<u32>,
    turn_forecasts: Vec<CampaignTurnForecast>,
    completed_turns: u32,
    /// 全敵を排除して占領期限も過ぎたため、以後のturnを打ち切った。
    finished: bool,
    /// 保持期限の手番を終えた時点で、拠点を取って保持できていたか。
    holds_at_window: Option<bool>,
}

/// 探索中の候補比較に必要なスカラー値だけの軽量スコア。
/// 探索ループでは `ForcePackagePlan` の `Vec` 群や `turn_forecasts` を作らず、
/// 最終的に選ばれた勝者 1 件だけフルの `ForcePackagePlan` を構築する。
#[derive(Debug, Clone, Copy)]
struct PlanScore {
    feasible: bool,
    remaining_hp: u32,
    expected_loss: u32,
    first_attack_turn: Option<u32>,
    elimination_turn: Option<u32>,
    occupation_turn: Option<u32>,
    production_cost: u32,
}

impl PlanScore {
    #[inline]
    fn completion_for_ordering(self) -> u32 {
        self.occupation_turn
            .or(self.elimination_turn)
            .unwrap_or(u32::MAX)
    }

    #[inline]
    fn utility_cost(self, delay_cost_per_turn: u32) -> u64 {
        u64::from(self.production_cost)
            + u64::from(self.expected_loss)
            + u64::from(self.completion_for_ordering())
                .saturating_mul(u64::from(delay_cost_per_turn))
    }
}

/// `CombatRun::advance_to_inner` の再利用スクラッチバッファ。
struct CombatScratch {
    direct_attacks: Vec<u32>,
    lane_counts: Vec<u32>,
    /// 今手番に生存・展開済みの生産ユニット `(prod_pos, option_index, indirect_max_range)`。
    active_production: Vec<(u16, u16, u16)>,
}

impl CombatScratch {
    fn for_catalog(catalog: &SimulationCatalog) -> Self {
        Self {
            direct_attacks: vec![0_u32; catalog.enemies.len()],
            lane_counts: vec![0_u32; catalog.lane_widths.len()],
            active_production: Vec::new(),
        }
    }
}

/// ビーム探索で候補展開時に clone を避けるための軽量記述子。
#[derive(Debug, Clone, Copy)]
enum BeamCandidate {
    Skip {
        parent_idx: usize,
    },
    Buy {
        parent_idx: usize,
        option_index: usize,
        companion: Option<ProductionSlot>,
        cost: u32,
    },
}

impl<'c> CombatRun<'c> {
    /// ワーカー再利用バッファ用の空 `CombatRun`。
    fn empty(catalog: &'c SimulationCatalog) -> Self {
        Self {
            catalog,
            production: Vec::new(),
            order: Vec::new(),
            friendly_states: Vec::new(),
            protected_states: Vec::new(),
            enemy_states: Vec::new(),
            first_attack_turn: None,
            turn_forecasts: Vec::new(),
            completed_turns: 0,
            finished: false,
            holds_at_window: None,
        }
    }

    /// 既存 `Vec` バッファを再利用して親の `CombatRun` を上書きコピーする。
    fn clone_from_run(&mut self, other: &Self) {
        self.catalog = other.catalog;
        self.production.clear();
        self.production.extend_from_slice(&other.production);
        self.order.clear();
        self.order.extend_from_slice(&other.order);
        self.friendly_states.clear();
        self.friendly_states
            .extend_from_slice(&other.friendly_states);
        self.protected_states.clear();
        self.protected_states
            .extend_from_slice(&other.protected_states);
        self.enemy_states.clear();
        self.enemy_states.extend_from_slice(&other.enemy_states);
        self.first_attack_turn = other.first_attack_turn;
        self.turn_forecasts.clear();
        self.completed_turns = other.completed_turns;
        self.finished = other.finished;
        self.holds_at_window = other.holds_at_window;
    }
}

/// 編成案の選び方。先のものほど優先して選ぶ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Selection {
    WithinDeadline,
    Hold,
    /// 戦力節約の守り
    CheapestHold,
    Feasible,
    BestEffort,
}

impl Selection {
    /// `score` の案が入る選び方のうち、最も優先するもの。
    fn of(input: &RollingPlanInput, score: PlanScore) -> Self {
        let in_time = || {
            input
                .hard_deadline
                .is_some_and(|deadline| score.elimination_turn.is_some_and(|turn| turn <= deadline))
        };
        match (score.feasible, input.hold_window.is_some()) {
            (false, _) => Self::BestEffort,
            (true, true) if input.economy_of_force => Self::CheapestHold,
            (true, true) => Self::Hold,
            (true, false) if in_time() => Self::WithinDeadline,
            (true, false) => Self::Feasible,
        }
    }

    /// 案を比べる値。小さい方がよく、先頭から順に比べる。使わない桁は 0。
    #[inline]
    fn key(self, score: PlanScore, delay_cost_per_turn: u32) -> [u64; 4] {
        let cost = u64::from(score.production_cost);
        let loss = u64::from(score.expected_loss);
        let remaining = u64::from(score.remaining_hp);
        match self {
            Self::WithinDeadline | Self::Feasible => [
                score.utility_cost(delay_cost_per_turn),
                u64::from(score.completion_for_ordering()),
                cost,
                0,
            ],
            Self::Hold | Self::BestEffort => [
                remaining,
                loss,
                u64::from(score.first_attack_turn.unwrap_or(u32::MAX)),
                cost,
            ],
            Self::CheapestHold => [
                u64::from(score.production_cost.saturating_add(score.expected_loss)),
                cost,
                remaining,
                0,
            ],
        }
    }
}

/// 選び方の違う案も含めた、編成案の順位。小さい方がよい。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct PackageRank {
    selection: Selection,
    key: [u64; 4],
}

fn package_rank(input: &RollingPlanInput, score: PlanScore) -> PackageRank {
    let selection = Selection::of(input, score);
    PackageRank {
        selection,
        key: selection.key(score, input.delay_cost_per_turn),
    }
}

impl PackageRank {
    /// 判断の記録に使う、比べた順に並べた値。
    fn keys(&self) -> Vec<Key> {
        let [a, b, c, d] = self.key.map(|value| value as f64);
        let or_text = |key: Key, text| {
            if key.value == f64::from(u32::MAX) {
                key.with_text(text)
            } else {
                key
            }
        };
        let (outlook, rest) = match self.selection {
            Selection::WithinDeadline | Selection::Feasible => (
                if self.selection == Selection::Feasible {
                    "敵を倒しきる"
                } else {
                    "期限までに敵を倒しきる"
                },
                vec![
                    Key::lower("費用・損害・遅れの合計", a),
                    or_text(Key::lower("終わるまでの手番", b), "終わらない"),
                    Key::lower("編成の費用", c),
                ],
            ),
            Selection::Hold | Selection::BestEffort => (
                if self.selection == Selection::Hold {
                    "拠点を守りきる"
                } else {
                    "作戦を果たす見込みがない"
                },
                vec![
                    Key::lower("残る敵の HP", a),
                    Key::lower("受ける損害の見込み", b),
                    or_text(Key::lower("最初の攻撃までの手番", c), "攻撃できない"),
                    Key::lower("編成の費用", d),
                ],
            ),
            Selection::CheapestHold => (
                "拠点を守りきる",
                vec![
                    Key::lower("費用と損害の合計", a),
                    Key::lower("編成の費用", b),
                    Key::lower("残る敵の HP", c),
                ],
            ),
        };
        // 選び方は、先のものほど優先する
        let order = Selection::BestEffort as i32 - self.selection as i32;
        std::iter::once(Key::higher("編成案の見込み", order).with_text(outlook))
            .chain(rest)
            .collect()
    }
}

/// この手番に買える (施設, 兵種) ごとの、それを買わない最良の案。判断の記録中だけ作る。
struct RunnerUps(Vec<RunnerUp>);

struct RunnerUp {
    /// 買わない (施設, 兵種)
    without: (GridPosition, UnitType),
    best: Option<(PackageRank, SearchState)>,
}

impl RunnerUp {
    fn improves(&self, rank: PackageRank) -> bool {
        self.best.as_ref().is_none_or(|(best, _)| rank < *best)
    }
}

impl RunnerUps {
    fn new(input: &RollingPlanInput) -> Self {
        let mut items: Vec<_> = input
            .production_options
            .iter()
            .map(|option| option.purchase)
            .filter(|purchase| purchase.build_turn == 0)
            .map(|purchase| (purchase.facility, purchase.unit_type))
            .collect();
        let mut seen = HashSet::default();
        items.retain(|item| seen.insert(*item));
        Self(
            items
                .into_iter()
                .map(|without| RunnerUp {
                    without,
                    best: None,
                })
                .collect(),
        )
    }

    /// 案を 1 つ比べる。同点は先の案を残す（最良の案の選び方と同じ）。
    fn offer(
        &mut self,
        input: &RollingPlanInput,
        score: PlanScore,
        materialize: impl FnOnce() -> SearchState,
    ) {
        let rank = package_rank(input, score);
        // どの控えよりもよくなければ、案を組み立てない
        if !self.0.iter().any(|kept| kept.improves(rank)) {
            return;
        }
        let state = materialize();
        let bought = current_items(input, &state);
        for kept in &mut self.0 {
            if kept.improves(rank) && !bought.contains(&kept.without) {
                kept.best = Some((rank, state.clone()));
            }
        }
    }

    /// 最終の購入列 `purchases` のうち、この手番の購入ごとの比較。`winner` は探索で選んだ案。
    fn explain(
        &self,
        input: &RollingPlanInput,
        winner: (PlanScore, &SearchState),
        purchases: &[PlannedPurchase],
    ) -> Vec<(PlannedPurchase, Comparison)> {
        let rank = package_rank(input, winner.0);
        let searched = current_items(input, winner.1);
        let current: Vec<_> = purchases.iter().filter(|p| p.build_turn == 0).collect();
        let is_kept = |(facility, unit_type): &(GridPosition, UnitType)| {
            current
                .iter()
                .any(|p| p.facility == *facility && p.unit_type == *unit_type)
        };
        let compared = |item: (GridPosition, UnitType)| {
            let runner_up = self
                .0
                .iter()
                .find(|kept| kept.without == item)
                .and_then(|kept| kept.best.as_ref());
            // 含まない案がないのは、前の計画で約束した購入だけ
            let Some((other_rank, other)) = runner_up else {
                return Comparison::ruled(Subject::Purchase(item.0, item.1), CONTINUED_PLAN);
            };
            let instead = instead_of(input, item, &searched, other);
            Comparison {
                first: Choice::new(Subject::Purchase(item.0, item.1), rank.keys()),
                others: vec![(Relation::WithoutIt, Choice::new(instead, other_rank.keys()))],
                tie: "先に調べた編成案を選びます",
                rule: None,
                need: None,
            }
        };
        let later: Vec<_> = winner
            .1
            .option_indices
            .iter()
            .map(|&index| input.production_options[index].purchase)
            .filter(|purchase| purchase.build_turn > 0)
            .collect();
        current
            .iter()
            .map(|&&purchase| {
                let item = (purchase.facility, purchase.unit_type);
                // 同じ兵種の購入が、探索の後で別の施設へ移った場合
                let moved_from = searched
                    .iter()
                    .find(|other| other.1 == item.1 && !is_kept(other));
                let comparison = if searched.contains(&item) {
                    compared(item)
                } else if let Some(origin) = moved_from {
                    compared(*origin)
                } else {
                    let planned = later.iter().any(|other| other.unit_type == item.1);
                    let rule = if planned {
                        PULLED_FORWARD
                    } else {
                        FILLS_IDLE_SITE
                    };
                    Comparison::ruled(Subject::Purchase(item.0, item.1), rule)
                };
                (purchase, comparison)
            })
            .collect()
    }
}

/// 案 `other` が、購入 `item` の代わりにすること。`chosen` は、選んだ案がこの手番に買うもの。
fn instead_of(
    input: &RollingPlanInput,
    item: (GridPosition, UnitType),
    chosen: &[(GridPosition, UnitType)],
    other: &SearchState,
) -> Subject {
    let (site, unit_type) = item;
    let bought = current_items(input, other);
    let same_site = bought.iter().find(|(at, _)| *at == site);
    // 選んだ案にない、別の施設での同じ兵種の購入
    let other_site = || {
        bought
            .iter()
            .find(|other| other.1 == unit_type && !chosen.contains(other))
    };
    if let Some(&(at, kind)) = same_site.or_else(other_site) {
        return Subject::Purchase(at, kind);
    }
    let later = other
        .option_indices
        .iter()
        .map(|&index| input.production_options[index].purchase)
        .find(|purchase| purchase.build_turn > 0 && purchase.unit_type == unit_type);
    match later {
        Some(purchase) => Subject::Postponed(purchase.facility, unit_type),
        None => Subject::NoPurchase(site),
    }
}

/// 案 `state` が、この手番に買う (施設, 兵種)。
fn current_items(input: &RollingPlanInput, state: &SearchState) -> Vec<(GridPosition, UnitType)> {
    state
        .option_indices
        .iter()
        .map(|&index| input.production_options[index].purchase)
        .filter(|purchase| purchase.build_turn == 0)
        .map(|purchase| (purchase.facility, purchase.unit_type))
        .collect()
}

fn update_best_feasible_score_lazy(
    best: &mut Option<(PlanScore, SearchState)>,
    score: PlanScore,
    delay_cost_per_turn: u32,
    materialize: impl FnOnce() -> SearchState,
) {
    let key = |score| Selection::Feasible.key(score, delay_cost_per_turn);
    if best
        .as_ref()
        .is_none_or(|(current, _)| key(score) < key(*current))
    {
        *best = Some((score, materialize()));
    }
}

fn update_best_hold_score_lazy(
    best: &mut Option<(PlanScore, SearchState)>,
    score: PlanScore,
    materialize: impl FnOnce() -> SearchState,
) {
    let key = |score| Selection::Hold.key(score, 0);
    if best
        .as_ref()
        .is_none_or(|(current, _)| key(score) < key(*current))
    {
        *best = Some((score, materialize()));
    }
}

fn update_cheapest_score_lazy(
    best: &mut Option<(PlanScore, SearchState)>,
    score: PlanScore,
    materialize: impl FnOnce() -> SearchState,
) {
    let key = |score| Selection::CheapestHold.key(score, 0);
    if best
        .as_ref()
        .is_none_or(|(current, _)| key(score) < key(*current))
    {
        *best = Some((score, materialize()));
    }
}

fn update_best_effort_score_lazy(
    best: &mut Option<(PlanScore, SearchState)>,
    score: PlanScore,
    materialize: impl FnOnce() -> SearchState,
) {
    let key = |score| Selection::BestEffort.key(score, 0);
    if best
        .as_ref()
        .is_none_or(|(current, _)| key(score) < key(*current))
    {
        *best = Some((score, materialize()));
    }
}

/// 1体が計画内シミュレーションで予測した交戦結果。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct UnitLedger {
    pub shots: u32,
    pub dealt_value: u32,
    pub taken_value: u32,
    pub first_shot_turn: Option<u32>,
    pub death_turn: Option<u32>,
}

/// 購入1件ごとの予測。`predict_unit_outcomes` の戻り値。
#[derive(Debug, Clone, Copy)]
pub(crate) struct PredictedUnit {
    pub purchase: PlannedPurchase,
    pub ledger: UnitLedger,
    pub simulated_turns: u32,
}

/// 選ばれた購入列を、交戦シミュレーションで再実行し、購入ごとの予測を返す。
pub(crate) fn predict_unit_outcomes(
    _input: &RollingPlanInput,
    _purchases: &[PlannedPurchase],
) -> Vec<PredictedUnit> {
    Vec::new()
}

impl<'c> CombatRun<'c> {
    fn start(catalog: &'c SimulationCatalog, state: &SearchState) -> Self {
        let existing_len = catalog.existing_units.len();
        let mut order: Vec<usize> = (0..existing_len).collect();
        if catalog.frontage.is_some() {
            order.sort_by_key(|&index| {
                let friendly = &catalog.existing_units[index];
                (
                    friendly.stats.min_range > 1,
                    std::cmp::Reverse(friendly.front_strength),
                    index,
                )
            });
        }
        let mut run = Self {
            catalog,
            production: Vec::with_capacity(state.option_indices.len()),
            order,
            friendly_states: catalog
                .existing_units
                .iter()
                .map(UnitCombatState::of)
                .collect(),
            protected_states: catalog
                .protected_units
                .iter()
                .map(UnitCombatState::of)
                .collect(),
            enemy_states: catalog.enemies.iter().map(EnemyCombatState::of).collect(),
            first_attack_turn: None,
            turn_forecasts: Vec::new(),
            completed_turns: 0,
            finished: false,
            holds_at_window: None,
        };
        for option_index in &state.option_indices {
            run.add_production(*option_index);
        }
        run
    }

    /// 生産unitを友軍の末尾へ加えた子案。生産turnまでの経過は親と同じである。
    fn with_purchase(&self, option_index: usize) -> Self {
        let mut child = self.clone();
        child.add_production(option_index);
        child
    }

    fn add_production(&mut self, option_index: usize) {
        let unit = &self.catalog.production_units[option_index];
        debug_assert!(
            unit.available_turn > self.completed_turns,
            "経過済みturnに交戦できる生産unitを後から加えない"
        );
        let new_index = self.friendly_states.len();
        self.production.push(option_index);
        self.friendly_states.push(UnitCombatState::of(unit));
        if self.catalog.frontage.is_some() {
            let new_key = (
                unit.stats.min_range > 1,
                std::cmp::Reverse(unit.front_strength),
                new_index,
            );
            let pos = self
                .order
                .iter()
                .position(|&idx| {
                    let f = self.friendly(idx);
                    (
                        f.stats.min_range > 1,
                        std::cmp::Reverse(f.front_strength),
                        idx,
                    ) > new_key
                })
                .unwrap_or(self.order.len());
            self.order.insert(pos, new_index);
        } else {
            self.order.push(new_index);
        }
    }

    /// `turn` 時点で戦場に生存している地上直接戦闘unit（保護対象の占領歩兵を含む）の数。
    #[inline]
    fn living_ground_direct_count(&self, turn: u32) -> u32 {
        let mut count = 0_u32;
        for state in &self.friendly_states {
            if state.hp > 0
                && turn >= state.available_turn
                && (state.flags & FLAG_GROUND_DIRECT) != 0
            {
                count += 1;
            }
        }
        for state in &self.protected_states {
            if state.hp > 0
                && turn >= state.available_turn
                && (state.flags & FLAG_GROUND_DIRECT) != 0
            {
                count += 1;
            }
        }
        count
    }

    #[inline]
    fn friendly(&self, index: usize) -> &'c SimFriendly {
        let existing = &self.catalog.existing_units;
        if index < existing.len() {
            &existing[index]
        } else {
            &self.catalog.production_units[self.production[index - existing.len()]]
        }
    }

    /// `last_turn` まで交戦を進める（打ち切り済みなら何もしない）。
    fn advance_to(&mut self, input: &RollingPlanInput, last_turn: u32) {
        let mut scratch = CombatScratch::for_catalog(self.catalog);
        self.advance_to_with_scratch(input, last_turn, &mut scratch, true);
    }

    /// `last_turn` まで交戦を進める（探索用：forecast記録の有効/無効と再利用バッファを指定可能）。
    fn advance_to_with_scratch(
        &mut self,
        input: &RollingPlanInput,
        last_turn: u32,
        scratch: &mut CombatScratch,
        record_forecasts: bool,
    ) {
        while !self.finished && self.completed_turns < last_turn {
            let turn = self.completed_turns + 1;
            self.simulate_turn_inner(input, turn, scratch, record_forecasts);
            self.completed_turns = turn;
        }
    }

    fn simulate_turn_inner(
        &mut self,
        input: &RollingPlanInput,
        turn: u32,
        scratch: &mut CombatScratch,
        record_forecasts: bool,
    ) {
        let catalog = self.catalog;
        if record_forecasts {
            let enemy_arrival_hp = catalog
                .enemies
                .iter()
                .filter(|enemy| enemy.source.available_turn == turn)
                .map(|enemy| enemy.source.hp)
                .sum();
            let enemy_hp_before = arrived_enemy_hp(&catalog.enemies, &self.enemy_states, turn);
            let friendly_hp_before =
                total_hp(&self.friendly_states) + total_hp(&self.protected_states);
            let attack_count = self.friendly_attacks_inner(turn, scratch);
            self.enemy_attacks(turn, scratch);
            let enemy_hp_after = arrived_enemy_hp(&catalog.enemies, &self.enemy_states, turn);
            let friendly_hp_after =
                total_hp(&self.friendly_states) + total_hp(&self.protected_states);
            self.turn_forecasts.push(CampaignTurnForecast {
                turn,
                enemy_arrival_hp,
                enemy_hp_removed: enemy_hp_before.saturating_sub(enemy_hp_after),
                friendly_hp_lost: friendly_hp_before.saturating_sub(friendly_hp_after),
                attack_count,
            });
        } else {
            self.friendly_attacks_inner(turn, scratch);
            self.enemy_attacks(turn, scratch);
        }
        if input.hold_window == Some(turn) {
            self.holds_at_window = Some(self.holds_objective(input, turn));
        }
        if self.enemy_states.iter().all(|enemy| enemy.hp == 0)
            && input
                .capture_completion_turn
                .is_none_or(|capture_turn| turn >= capture_turn)
        {
            self.finished = true;
        }
    }

    /// テスト用ラッパ（`shared_frontage_tests` から直接呼ばれる）。
    #[cfg(test)]
    fn friendly_attacks(&mut self, turn: u32) -> u32 {
        let mut scratch = CombatScratch::for_catalog(self.catalog);
        self.friendly_attacks_inner(turn, &mut scratch)
    }

    /// 友軍が並び順に1回ずつ攻撃し、生存した標的から反撃を受ける。攻撃回数を返す。
    fn friendly_attacks_inner(&mut self, turn: u32, scratch: &mut CombatScratch) -> u32 {
        let catalog = self.catalog;
        let mut attack_count = 0_u32;
        scratch.direct_attacks.fill(0);
        scratch.lane_counts.fill(0);
        let living_ground_direct = self.living_ground_direct_count(turn);
        let mut engaged_front = 0_u32;
        let mut indirect_fired = 0_u32;
        let mut shared_direct_attacks = 0_u32;
        let frontage = catalog.frontage.as_ref();
        let shared_direct_width = frontage.and_then(|f| f.shared_direct_width);
        let chokepoint_width = frontage.map(|f| f.ground_chokepoint_width);

        for &index in &self.order {
            let state = &self.friendly_states[index];
            if state.hp == 0 || state.attacks_left == 0 || turn < state.available_turn {
                continue;
            }
            let friendly = self.friendly(index);
            let Some(entry) =
                select_target(friendly, &self.enemy_states, &scratch.direct_attacks, turn)
            else {
                continue;
            };
            let target_index = entry.enemy_index as usize;
            if let Some(lane_id) = friendly.lane_id {
                let lid = lane_id as usize;
                if scratch.lane_counts[lid] >= catalog.lane_widths[lid] {
                    continue;
                }
            }
            if friendly.lane_ground_direct
                && shared_direct_width.is_some_and(|width| shared_direct_attacks >= width)
            {
                continue;
            }
            if friendly.is_indirect
                && let Some(cw) = chokepoint_width
            {
                let screen_units = living_ground_direct.max(engaged_front);
                if screen_units < cw && indirect_fired >= screen_units {
                    continue;
                }
            }
            if friendly.is_indirect {
                indirect_fired = indirect_fired.saturating_add(1);
            } else {
                engaged_front = engaged_front.saturating_add(1);
            }
            if entry.firing_slots != u16::MAX {
                scratch.direct_attacks[target_index] =
                    scratch.direct_attacks[target_index].saturating_add(1);
            }
            if let Some(lane_id) = friendly.lane_id {
                scratch.lane_counts[lane_id as usize] += 1;
            }
            if friendly.lane_ground_direct {
                shared_direct_attacks += 1;
            }
            let friendly_state = &mut self.friendly_states[index];
            let target = &mut self.enemy_states[target_index];
            let damage = calculate_damage_formula(
                entry.base_damage as u32,
                friendly_state.hp,
                entry.defense_bonus as u32,
                false,
            );
            if damage == 0 {
                continue;
            }
            self.first_attack_turn.get_or_insert(turn);
            attack_count = attack_count.saturating_add(1);
            target.hp = target.hp.saturating_sub(damage);
            friendly_state.attacks_left = friendly_state.attacks_left.saturating_sub(1);
            if target.hp == 0 {
                target.destroyed_turn = Some(turn);
                continue;
            }
            let counter_base = entry.incoming_damage as u32;
            if counter_base > 0 {
                let counter =
                    calculate_damage_formula(counter_base, target.hp, 0, true).saturating_add(10);
                friendly_state.hp = friendly_state.hp.saturating_sub(counter);
            }
        }
        attack_count
    }

    /// 探索評価用の軽量スコアを算出する（アロケーションなし）。
    fn to_score(&self, input: &RollingPlanInput, production_cost: u32) -> PlanScore {
        let enemy_states = &self.enemy_states;
        let elimination_turn = if enemy_states.is_empty() {
            Some(0)
        } else {
            let mut max_turn = 0_u32;
            let mut all_dead = true;
            for enemy in enemy_states {
                match enemy.destroyed_turn {
                    Some(t) => {
                        if t > max_turn {
                            max_turn = t;
                        }
                    }
                    None => {
                        all_dead = false;
                        break;
                    }
                }
            }
            all_dead.then_some(max_turn)
        };
        let remaining_hp: u32 = enemy_states.iter().map(|e| e.hp).sum();
        let protected_survivor_count = self.capture_survivor_count();
        let protected_force_survives = input.capture_completion_turn.is_none()
            || protected_survivor_count >= input.required_capture_survivors.max(1);
        let holds_objective = input.hold_window.map(|window| {
            self.holds_at_window
                .unwrap_or_else(|| self.holds_objective(input, window))
        });
        let occupation_turn = match (holds_objective, input.hold_window) {
            (Some(holds), Some(window)) => {
                holds.then(|| input.capture_completion_turn.unwrap_or(window).min(window))
            }
            _ => elimination_turn
                .zip(input.capture_completion_turn)
                .filter(|_| protected_force_survives)
                .map(|(elimination, capture)| elimination.max(capture)),
        };
        let mut expected_loss = 0_u32;
        for state in &self.friendly_states {
            let lost_hp = u32::from(state.initial_hp).saturating_sub(state.hp);
            expected_loss = expected_loss.saturating_add(state.cost.saturating_mul(lost_hp) / 100);
        }
        for state in &self.protected_states {
            let lost_hp = u32::from(state.initial_hp).saturating_sub(state.hp);
            expected_loss = expected_loss.saturating_add(state.cost.saturating_mul(lost_hp) / 100);
        }
        PlanScore {
            feasible: holds_objective
                .unwrap_or(elimination_turn.is_some() && protected_force_survives),
            remaining_hp,
            expected_loss,
            first_attack_turn: self.first_attack_turn,
            elimination_turn,
            occupation_turn,
            production_cost,
        }
    }

    /// 敵砲兵・直接戦闘unitも手番ごとに最も有利な友軍を攻撃する。
    /// 占領兵だけを損耗対象にすると、射程へ入った護衛砲台が無傷という予測になり、
    /// 間接火力だけの脆い編成を過大評価する。
    fn enemy_attacks(&mut self, turn: u32, scratch: &mut CombatScratch) {
        let catalog = self.catalog;
        let existing_count = catalog.existing_units.len();
        // 地上直接戦闘unitが隘路幅（ground_chokepoint_width）以上生存していれば前線の壁が成立し、
        // 敵の地上直接攻撃と、壁の向こうから射程が届かない短射程の敵地上間接砲は後方の長射程砲へ届かない。
        // 航空部隊（MovementType::Air）は地上の壁を飛び越えて後方の砲台を攻撃できる。
        let chokepoint = catalog
            .frontage
            .as_ref()
            .map_or(1, |frontage| frontage.ground_chokepoint_width.max(1));
        let ground_screen_holds =
            catalog.positional && self.living_ground_direct_count(turn) >= chokepoint;

        // 生存・展開済みの生産ユニットを 1 回だけ抽出して全敵の走査で使い回す。
        scratch.active_production.clear();
        for (prod_pos, &option_index) in self.production.iter().enumerate() {
            let state = &self.friendly_states[existing_count + prod_pos];
            if state.hp > 0 && turn >= state.available_turn {
                let indirect_max_range = catalog.production_units[option_index].indirect_max_range;
                scratch.active_production.push((
                    prod_pos as u16,
                    option_index as u16,
                    indirect_max_range,
                ));
            }
        }

        for enemy_index in 0..catalog.enemy_meta.len() {
            let meta = catalog.enemy_meta[enemy_index];
            let enemy_state = self.enemy_states[enemy_index];
            let enemy_hp = enemy_state.hp;
            if enemy_hp == 0 || enemy_state.attacks_left == 0 || turn < meta.available_turn {
                continue;
            }
            let shielded_min_max_range = if ground_screen_holds {
                meta.shielded_min_max_range
            } else {
                0
            };
            let existing_target = strongest_attack_in_damage_order_flat(
                &catalog.existing_by_enemy_damage[enemy_index],
                &self.friendly_states[..existing_count],
                enemy_hp,
                turn,
                shielded_min_max_range,
            );
            let production_target = if scratch.active_production.is_empty() {
                None
            } else {
                let prod_states = &self.friendly_states[existing_count..];
                let mut best: Option<(u32, u32, usize)> = None;
                for &(prod_pos, option_index, indirect_max_range) in &scratch.active_production {
                    let p_idx = prod_pos as usize;
                    let hp = prod_states[p_idx].hp;
                    if hp == 0 {
                        continue;
                    }
                    if shielded_min_max_range != 0 && indirect_max_range >= shielded_min_max_range {
                        continue;
                    }
                    let (base_damage, contact_turn) = catalog.production_units
                        [option_index as usize]
                        .enemy_attack_compact[enemy_index];
                    if base_damage == 0 || turn < contact_turn {
                        continue;
                    }
                    let damage =
                        calculate_damage_formula(u32::from(base_damage), enemy_hp, 0, true)
                            .saturating_add(10);
                    let key = (damage, 100_u32.saturating_sub(hp), p_idx);
                    if best.is_none_or(|best_key| key > best_key) {
                        best = Some(key);
                    }
                }
                best.map(|(damage, _, p_idx)| (existing_count + p_idx, damage))
            };
            // 既存unitの後に生産unitが並ぶ。同じdamage・HPなら後方の要素を選ぶ従来の順序を保つ。
            let combat_target = match (existing_target, production_target) {
                (Some(existing), Some(produced))
                    if (
                        existing.1,
                        attack_priority(&self.friendly_states, existing.0),
                    ) > (
                        produced.1,
                        attack_priority(&self.friendly_states, produced.0),
                    ) =>
                {
                    Some(existing)
                }
                (existing, None) => existing,
                (_, produced) => produced,
            };
            let protected_table = &catalog.protected_by_enemy_damage[enemy_index];
            let protected_target = if protected_table.is_empty() {
                None
            } else {
                strongest_attack_in_damage_order_flat(
                    protected_table,
                    &self.protected_states,
                    enemy_hp,
                    turn,
                    0,
                )
            };
            let (target_states, target_index, damage) = match (combat_target, protected_target) {
                (Some((_index, damage)), Some((protected_index, protected_damage)))
                    if protected_damage > damage =>
                {
                    (
                        &mut self.protected_states,
                        protected_index,
                        protected_damage,
                    )
                }
                (Some((index, damage)), _) => (&mut self.friendly_states, index, damage),
                (None, Some((index, damage))) => (&mut self.protected_states, index, damage),
                (None, None) => {
                    continue;
                }
            };
            target_states[target_index].hp = target_states[target_index].hp.saturating_sub(damage);
            if damage == 0 {
                continue;
            }
            let enemy_state = &mut self.enemy_states[enemy_index];
            enemy_state.attacks_left = enemy_state.attacks_left.saturating_sub(1);
        }
    }

    /// `turn` までにいずれかの敵を攻撃できる位置へ着く戦闘unit（保護対象の占領役を除く）の
    /// うち、生き残ったもののHP比例コスト。作戦に割り当てていても戦場に間に合わないunitや、
    /// 期限後に出来上がる生産は、拠点の保持に寄与しないので数えない。
    fn surviving_friendly_value(&self, turn: u32) -> u32 {
        (0..self.friendly_states.len())
            .map(|index| (self.friendly(index), &self.friendly_states[index]))
            .filter(|(unit, _)| unit.available_turn <= turn && unit.min_raw_ready_turn <= turn)
            .fold(0_u32, |total, (unit, unit_state)| {
                total.saturating_add(unit.stats.cost.saturating_mul(unit_state.hp) / 100)
            })
    }

    /// `turn` までに作戦地点へ届いて保持を争う敵のうち、生き残ったもののHP比例コスト。
    fn surviving_enemy_value(&self, input: &RollingPlanInput, turn: u32) -> u32 {
        self.catalog
            .enemies
            .iter()
            .zip(&self.enemy_states)
            .enumerate()
            .filter(|(index, (enemy, _))| {
                enemy.source.available_turn <= turn
                    && input.hold_contestants.get(*index).copied().unwrap_or(true)
            })
            .map(|(_, pair)| pair)
            .fold(0_u32, |total, (enemy, enemy_state)| {
                total.saturating_add(enemy.source.stats.cost.saturating_mul(enemy_state.hp) / 100)
            })
    }

    /// 生き残っている保護対象の占領役と、戦闘枠で買った占領できる兵の数。
    fn capture_survivor_count(&self) -> usize {
        let mut count = 0_usize;
        for state in &self.protected_states {
            if state.hp > 0 {
                count += 1;
            }
        }
        for state in &self.friendly_states {
            if state.hp > 0 && (state.flags & FLAG_CAN_CAPTURE) != 0 {
                count += 1;
            }
        }
        count
    }

    /// `turn` の時点で拠点を取って保持できているか。必要な占領役が生き残り、
    /// 局地の戦力で保持を争う敵を上回っていれば、奪回されずに保持できる。
    fn holds_objective(&self, input: &RollingPlanInput, turn: u32) -> bool {
        let capturers_survive = input.capture_completion_turn.is_none()
            || self.capture_survivor_count() >= input.required_capture_survivors.max(1);
        capturers_survive
            && self.surviving_friendly_value(turn) > self.surviving_enemy_value(input, turn)
    }

    fn into_plan(self, input: &RollingPlanInput, state: &SearchState) -> ForcePackagePlan {
        let catalog = self.catalog;
        let purchases: Vec<_> = state
            .option_indices
            .iter()
            .map(|index| input.production_options[*index].purchase)
            .collect();
        let enemy_states = &self.enemy_states;
        let elimination_turn = if enemy_states.is_empty() {
            Some(0)
        } else {
            enemy_states
                .iter()
                .map(|enemy| enemy.destroyed_turn)
                .collect::<Option<Vec<_>>>()
                .and_then(|turns| turns.into_iter().max())
        };
        // Combat枠の歩兵・重歩兵も、生き残ればそのまま前線施設を占領できる。
        // 専任Captureとして同数を二重要求せず、作戦パッケージ全体の占領能力を数える。
        let protected_survivor_count = self.capture_survivor_count();
        let protected_force_survives = input.capture_completion_turn.is_none()
            || protected_survivor_count >= input.required_capture_survivors.max(1);
        // 固定2ターンを足さず、実campaignのPickup/Transit/Drop/Capture ETAと残敵排除の
        // 遅い方を採る。輸送編成がまだ存在しない場合は占領完了を予測しない。
        // 保持判定のある作戦では、全滅ではなく「占領役が生き残り、保持期限に局地の
        // 戦力で敵を上回る」ことを成立条件にする。上回っていれば奪回されずに保持できる。
        let holds_objective = input.hold_window.map(|window| {
            self.holds_at_window
                .unwrap_or_else(|| self.holds_objective(input, window))
        });
        let occupation_turn = match (holds_objective, input.hold_window) {
            (Some(holds), Some(window)) => {
                holds.then(|| input.capture_completion_turn.unwrap_or(window).min(window))
            }
            _ => elimination_turn
                .zip(input.capture_completion_turn)
                .filter(|_| protected_force_survives)
                .map(|(elimination, capture)| elimination.max(capture)),
        };
        let expected_loss = (0..self.friendly_states.len())
            .map(|index| (self.friendly(index), &self.friendly_states[index]))
            .chain(catalog.protected_units.iter().zip(&self.protected_states))
            .fold(0_u32, |total, (unit, unit_state)| {
                let lost_hp = unit.initial_hp.saturating_sub(unit_state.hp);
                total.saturating_add(unit.stats.cost.saturating_mul(lost_hp) / 100)
            });
        let first_attack_turn = self.first_attack_turn;
        let turn_forecasts = self.turn_forecasts;
        ForcePackagePlan {
            capture_purchases: Vec::new(),
            combat_purchases: Vec::new(),
            front_breakthrough_turn: None,
            deadline_target_first_attack_turn: None,
            target_first_attack_turns: Vec::new(),
            blocked_next_turn_production_slots: 0,
            direct_fire_lane_count: 0,
            direct_front_shortfall: 0,
            direct_enemy_remaining_hp: Vec::new(),
            direct_damage_by_target: Vec::new(),
            existing_indirect_damage_by_target: Vec::new(),
            produced_indirect_damage_by_target: Vec::new(),
            surviving_combat_value: 0,
            required_overmatch_value: 0,
            overmatch_ready: false,
            deadline_capture_survivor_count: 0,
            candidates_pruned: 0,
            purchases,
            target_forecasts: catalog
                .enemies
                .iter()
                .zip(enemy_states)
                .map(|(enemy, enemy_state)| TargetForecast {
                    entity: enemy.source.entity,
                    unit_type: enemy.source.stats.unit_type,
                    available_turn: enemy.source.available_turn,
                    initial_hp: enemy.source.hp,
                    remaining_hp: enemy_state.hp,
                    destroyed_turn: enemy_state.destroyed_turn,
                })
                .collect(),
            turn_forecasts,
            feasible: holds_objective
                .unwrap_or(elimination_turn.is_some() && protected_force_survives),
            first_attack_turn,
            elimination_turn,
            occupation_turn,
            production_cost: state.cost,
            expected_loss,
            protected_unit_count: input.protected_units.len(),
            protected_survivor_count,
            required_capture_survivor_count: input.required_capture_survivors,
            candidates_considered: 0,
            search_truncated: false,
            why: Vec::new(),
        }
    }
}

/// 両モデルで同じ購入unitの基礎状態を作る。生産当日は行動せず、次手番からだけ
/// 行動できる。拡張の占領役も到着turnまでは待たせず、経路上での交戦を表現する。
fn sim_production_friendly(
    input: &RollingPlanInput,
    option: &ProductionPlanOption,
    can_advance_to_enemy: bool,
) -> SimFriendly {
    sim_friendly(
        input,
        &FriendlyPlanUnit {
            protection_completion_turn: None,
            stats: option.stats.clone(),
            position: option.purchase.facility,
            hp: 100,
            available_turn: option.purchase.build_turn.saturating_add(1),
            engageable_enemy_indices: option.engageable_enemy_indices.clone(),
        },
        can_advance_to_enemy,
        None,
    )
}

fn sim_friendly(
    input: &RollingPlanInput,
    source: &FriendlyPlanUnit,
    can_advance_to_enemy: bool,
    approach_cache: Option<&mut ApproachCache>,
) -> SimFriendly {
    // 保護完了時刻は、保護契約の生存を予測する拡張経路のモデルだけが使う。
    // 通常経路は従来どおり保護期限を持たない戦力として初期化する。
    let protection_completion_turn = if crate::ai::code_path::is_extended() {
        source.protection_completion_turn
    } else {
        None
    };
    EngagementTemplate::build(
        input,
        &source.stats,
        source.position,
        &source.engageable_enemy_indices,
        approach_cache,
    )
    .instantiate(
        source.available_turn,
        source.hp,
        can_advance_to_enemy,
        protection_completion_turn,
    )
}

/// 友軍1体と各敵の交戦条件のうち、行動可能turnに依存しない部分。
///
/// 敵・友軍位置と兵種は1回のRolling Plan探索中は不変である。同じbeam内の
/// 数千候補で距離・相性・接触turnを再計算せず、敵indexに対応する表へ固定する。
struct EngagementTemplate {
    stats: UnitStats,
    engageable_enemy_indices: Vec<usize>,
    attacks_left: u32,
    rows: Vec<EngagementRow>,
    target_order: Arc<[usize]>,
}

/// 敵1体との交戦条件。turnは友軍の行動可能turnからの相対値で持つ。
#[derive(Debug, Clone, Copy)]
struct EngagementRow {
    /// 友軍から攻撃できる場合の (基礎damage, 被反撃damage, 射撃位置までのturn)。
    attack: Option<(u32, u32, u32)>,
    /// 攻勢の運搬砲台が進軍途上で敵を射程に捉えて早期降車できる場合の相対turn。
    direct_ferry_readiness: Option<u32>,
    /// 敵からこの友軍への基礎damage（0なら攻撃されない）。
    enemy_base_damage: u32,
    /// 敵が陣地（または現在地）へ射程に入れるturn（絶対値）。
    enemy_contact_turn: u32,
    /// 敵が出発点（工場・現在地）まで到達して射程に入れるturn（絶対値）。
    enemy_origin_contact_turn: u32,
    /// 砲台が陣地に降車して配置につくまでの相対turn。
    emplacement_arrival_offset: Option<u32>,
    /// 友軍が敵の射程へ入るまでの移動turn。
    friendly_travel: u32,
    /// 同じ手番にこの敵を直接攻撃できるunit数の上限。
    firing_slots: Option<u32>,
    /// 据えた砲台を敵が射程へ入るまで撃てないとき、その最早turn（絶対値）。
    enemy_in_range_turn: Option<u32>,
}

impl EngagementTemplate {
    fn build(
        input: &RollingPlanInput,
        stats: &UnitStats,
        position: GridPosition,
        engageable_enemy_indices: &[usize],
        approach_cache: Option<&mut ApproachCache>,
    ) -> Self {
        let total_ammo = stats.max_ammo1.saturating_add(stats.max_ammo2).max(1);
        let fuel_turns = stats
            .max_fuel
            .checked_div(stats.daily_fuel_consumption)
            .unwrap_or(u32::MAX);
        debug_assert!(
            engageable_enemy_indices
                .windows(2)
                .all(|pair| pair[0] < pair[1]),
            "交戦可能敵indexは盤面走査順の昇順で保持する"
        );
        // 通常経路では、接近を直線距離ではなく地形と敵の陣取りを踏まえた経路で見積もる。
        // 小規模マップの拡張経路は独自の実経路projectionを持つため、従来の見積りを保つ。
        // 砲台は輸送部隊が運ぶので、輸送部隊の足で射撃位置への経路を測る。
        let carrier = ferry_carrier(input, stats);
        let mut owned_cache;
        let cache_ref = if !crate::ai::code_path::is_extended() {
            Some(match approach_cache {
                Some(c) => c,
                None => {
                    owned_cache = ApproachCache::new(input);
                    &mut owned_cache
                }
            })
        } else {
            None
        };
        let approach = cache_ref.as_ref().map(|_| {
            // 下の match で borrow を分離するため、ここではまだ呼ばない
        });
        let _ = approach;
        let (approach, emplacement) = if let Some(cache) = cache_ref {
            let mover = carrier.unwrap_or(stats);
            let app = cache.approach_blocked(&input.map, mover.movement_type, position);
            let emp = carrier
                .filter(|_| input.positional)
                .and_then(|carrier| emplacement_site(input, carrier, stats, position, &app, cache));
            (Some((app, cache)), emp)
        } else {
            (None, None)
        };
        let (approach, mut cache_for_enemies) = match approach {
            Some((a, c)) => (Some(a), Some(c)),
            None => (None, None),
        };
        let rows = input
            .enemies
            .iter()
            .enumerate()
            .map(|(enemy_index, enemy)| {
                let distance =
                    input
                        .map
                        .distance(position.x, position.y, enemy.position.x, enemy.position.y);
                let base_damage =
                    best_damage(&input.damage_chart, stats.unit_type, enemy.stats.unit_type);
                let can_attack =
                    engageable_enemy_indices.binary_search(&enemy_index).is_ok() && base_damage > 0;
                let enemy_approach = match (emplacement, cache_for_enemies.as_deref_mut()) {
                    (Some(_), Some(cache)) => Some(cache.approach_unblocked(
                        &input.map,
                        enemy.stats.movement_type,
                        enemy.position,
                    )),
                    _ => None,
                };
                // 据えた位置の射程へ敵が入るturn（絶対値）。
                let enemy_in_range_turn = emplacement.map(|(site, _)| {
                    enemy_approach
                        .as_ref()
                        .and_then(|approach| {
                            approach.travel_turns_into_range(
                                &input.map,
                                &enemy.stats,
                                site,
                                (stats.min_range.max(1), stats.max_range.max(1)),
                            )
                        })
                        .map_or(u32::MAX / 4, |travel| {
                            enemy.available_turn.saturating_add(travel)
                        })
                });
                let direct_ferry_readiness = if !input.defensive_emplacement
                    && emplacement.is_some()
                    && let (Some(approach), Some(carrier)) = (approach.as_ref(), carrier)
                {
                    Some(approach.ferried_readiness_turns(
                        &input.map,
                        carrier,
                        stats,
                        position,
                        enemy.position,
                    ))
                } else {
                    None
                };
                let readiness = approach.as_ref().map_or_else(
                    || attack_readiness_turns(distance, stats),
                    |approach| match carrier {
                        Some(_) if emplacement.is_some() => {
                            emplacement.map_or(u32::MAX / 4, |(_, ferry)| ferry)
                        }
                        Some(carrier) => approach.ferried_readiness_turns(
                            &input.map,
                            carrier,
                            stats,
                            position,
                            enemy.position,
                        ),
                        None => approach.attack_readiness_turns(&input.map, stats, enemy.position),
                    },
                );
                let attack = can_attack.then(|| {
                    (
                        base_damage,
                        super::combat_profile::planned_counter_damage(
                            &input.master_data,
                            &input.damage_chart,
                            stats,
                            &enemy.stats,
                            distance,
                        ),
                        readiness,
                    )
                });
                let origin_enemy_travel = attack_readiness_turns(distance, &enemy.stats);
                // 据えた砲台へ敵が攻撃できるturnも、地形を通った経路で測る。
                let enemy_travel = match (emplacement, enemy_approach.as_ref()) {
                    (Some((site, _)), Some(approach)) => approach
                        .travel_turns_into_range(
                            &input.map,
                            &enemy.stats,
                            site,
                            (enemy.stats.min_range.max(1), enemy.stats.max_range.max(1)),
                        )
                        .unwrap_or(u32::MAX / 4),
                    _ => origin_enemy_travel,
                };
                let friendly_travel = approach
                    .as_ref()
                    .and_then(|approach| {
                        approach.travel_turns_into_range(
                            &input.map,
                            carrier.unwrap_or(stats),
                            enemy.position,
                            (0, enemy.stats.max_range.max(1)),
                        )
                    })
                    .unwrap_or_else(|| {
                        distance
                            .saturating_sub(enemy.stats.max_range.max(1))
                            .div_ceil(stats.max_movement.max(1))
                    });
                let firing_slots = approach
                    .as_ref()
                    .filter(|_| stats.min_range <= 1)
                    .map(|approach| approach.firing_slots(&input.map, stats, enemy.position));
                EngagementRow {
                    attack,
                    direct_ferry_readiness,
                    enemy_base_damage: best_damage(
                        &input.damage_chart,
                        enemy.stats.unit_type,
                        stats.unit_type,
                    ),
                    enemy_contact_turn: enemy.available_turn.saturating_add(enemy_travel),
                    enemy_origin_contact_turn: enemy
                        .available_turn
                        .saturating_add(origin_enemy_travel),
                    emplacement_arrival_offset: emplacement
                        .map(|(_, ferry)| ferry.saturating_sub(1)),
                    friendly_travel,
                    firing_slots,
                    enemy_in_range_turn,
                }
            })
            .collect::<Vec<EngagementRow>>();
        let mut target_order = rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                row.attack.map(|(_, incoming_damage, _)| {
                    (
                        std::cmp::Reverse(incoming_damage),
                        strategic_rank(&input.enemies[index].stats),
                        index,
                    )
                })
            })
            .collect::<Vec<_>>();
        target_order.sort_unstable();
        Self {
            stats: stats.clone(),
            engageable_enemy_indices: engageable_enemy_indices.to_vec(),
            attacks_left: total_ammo.min(fuel_turns.max(1)),
            rows,
            target_order: target_order
                .into_iter()
                .map(|(_, _, index)| index)
                .collect(),
        }
    }

    /// 同じ表を使える生産案か（兵種性能と交戦可能な敵が同じ）。
    fn matches(&self, option: &ProductionPlanOption) -> bool {
        self.stats == option.stats
            && self.engageable_enemy_indices == option.engageable_enemy_indices
    }

    fn instantiate(
        &self,
        available_turn: u32,
        hp: u32,
        can_advance_to_enemy: bool,
        protection_completion_turn: Option<u32>,
    ) -> SimFriendly {
        let attack_profiles = self
            .rows
            .iter()
            .map(|row| {
                row.attack.map(|(base_damage, incoming_damage, readiness)| {
                    let emplaced_ready = available_turn
                        .saturating_add(readiness)
                        .max(row.enemy_in_range_turn.unwrap_or(0));
                    let ready_turn = match row.direct_ferry_readiness {
                        Some(direct) => emplaced_ready.min(available_turn.saturating_add(direct)),
                        None => emplaced_ready,
                    };
                    FriendlyAttackProfile {
                        firing_position: None,
                        requires_movement: false,
                        base_damage,
                        incoming_damage,
                        ready_turn,
                        firing_slots: row.firing_slots,
                    }
                })
            })
            .collect::<Vec<_>>();
        let enemy_attack_profiles = self
            .rows
            .iter()
            .map(|row| {
                // 陣地へ運ぶ砲台は、陣地へ降車するより前には陣地側の敵から攻撃されない
                // （出発点そのものへ敵が到達する場合を除く）。
                let contact_turn = if let Some(arrival_offset) = row.emplacement_arrival_offset {
                    let arrival_at_site = available_turn.saturating_add(arrival_offset);
                    row.enemy_contact_turn
                        .max(arrival_at_site)
                        .min(row.enemy_origin_contact_turn)
                } else if can_advance_to_enemy && row.enemy_in_range_turn.is_none() {
                    row.enemy_contact_turn
                        .min(available_turn.saturating_add(row.friendly_travel))
                } else {
                    row.enemy_contact_turn
                };
                (row.enemy_base_damage > 0).then_some(EnemyAttackProfile {
                    base_damage: row.enemy_base_damage,
                    contact_turn,
                })
            })
            .collect::<Vec<_>>();
        SimFriendly {
            purchase: None,
            capture_contract: None,
            protection_completion_turn,
            survived_protection_completion: None,
            stats: self.stats.clone(),
            hp,
            initial_hp: hp,
            available_turn,
            attacks_left: self.attacks_left,
            attack_profiles: attack_profiles.into(),
            enemy_attack_profiles: enemy_attack_profiles.into(),
            target_order: Arc::clone(&self.target_order),
            targets: Box::new([]),
            min_attack_turn: u32::MAX,
            min_raw_ready_turn: u32::MAX,
            indirect_max_range: 0,
            min_enemy_contact_turn: u32::MAX,
            enemy_attack_compact: Box::new([]),
            front_strength: 0,
            is_indirect: false,
            is_ground_direct: false,
            lane_ground_direct: false,
            lane_id: None,
        }
    }
}

/// 友軍1体の標的。比較順は（被反撃damageの大きい順、占領・輸送・その他の順、残HPの少ない順、index順）。
///
/// 占領能力だけで標的順を固定すると、後方の砲兵を放置したまま前衛へ損耗を重ねる。
/// 自分へ返せる最大与ダメージを先に比較し、同程度なら勝利条件へ直結する占領・
/// 輸送能力と残HPで集中撃破先を決める。前2項は探索中不変なので `target_order` の順に
/// 調べ、最初に攻撃できる敵と同じ前2項の範囲だけで残HPを比べる。
fn select_target(
    friendly: &SimFriendly,
    enemy_states: &[EnemyCombatState],
    direct_attacks: &[u32],
    turn: u32,
) -> Option<TargetEntry> {
    if turn < friendly.min_attack_turn {
        return None;
    }
    let mut leading_group = u16::MAX;
    let mut best: Option<(u32, TargetEntry)> = None;
    for &entry in friendly.targets.iter() {
        if leading_group != u16::MAX && entry.group_id != leading_group {
            break;
        }
        let idx = entry.enemy_index as usize;
        let enemy_hp = enemy_states[idx].hp;
        if enemy_hp == 0 || turn < entry.min_turn {
            continue;
        }
        if entry.firing_slots != u16::MAX && direct_attacks[idx] >= u32::from(entry.firing_slots) {
            continue;
        }
        leading_group = entry.group_id;
        // 同一グループ内は enemy_index 昇順のため、厳密小なりで (enemy_hp, index) 最小と一致する。
        if best.is_none_or(|(best_hp, _)| enemy_hp < best_hp) {
            best = Some((enemy_hp, entry));
        }
    }
    best.map(|(_, entry)| entry)
}

/// 標的選択で占領能力・輸送能力を持つ敵を先に狙う順位。
fn strategic_rank(stats: &UnitStats) -> u8 {
    if stats.can_capture {
        0
    } else if stats.max_cargo > 0 {
        1
    } else {
        2
    }
}

/// 同じdamageの友軍では、HPの低い方を敵が優先する。
fn attack_priority(states: &[UnitCombatState], index: usize) -> u32 {
    100_u32.saturating_sub(states[index].hp)
}

/// 基礎damage降順に並べたコンパクト配列から、敵1体の最良攻撃対象を選ぶ。
/// 同じ `base_damage` の計算結果を直前値でメモ化し、最良damageを下回った時点で打ち切る。
fn strongest_attack_in_damage_order_flat(
    entries: &[EnemyTargetEntry],
    unit_states: &[UnitCombatState],
    enemy_hp: u32,
    turn: u32,
    shielded_min_max_range: u16,
) -> Option<(usize, u32)> {
    let mut best: Option<(u32, u32, usize)> = None;
    let mut best_base_damage = 0_u16;
    let mut last_base_damage = u16::MAX;
    let mut last_damage = 0_u32;
    for entry in entries {
        if let Some((best_damage, _, _)) = best
            && entry.base_damage < best_base_damage
        {
            let damage = if entry.base_damage == last_base_damage {
                last_damage
            } else {
                let d = calculate_damage_formula(u32::from(entry.base_damage), enemy_hp, 0, true)
                    .saturating_add(10);
                last_base_damage = entry.base_damage;
                last_damage = d;
                d
            };
            if damage < best_damage {
                break;
            }
        }
        if shielded_min_max_range != 0 && entry.indirect_max_range >= shielded_min_max_range {
            continue;
        }
        let idx = entry.unit_index as usize;
        if turn < entry.min_turn || unit_states[idx].hp == 0 {
            continue;
        }
        let damage = if entry.base_damage == last_base_damage {
            last_damage
        } else {
            let d = calculate_damage_formula(u32::from(entry.base_damage), enemy_hp, 0, true)
                .saturating_add(10);
            last_base_damage = entry.base_damage;
            last_damage = d;
            d
        };
        if best.is_some_and(|(best_damage, _, _)| damage < best_damage) {
            break;
        }
        let key = (damage, attack_priority(unit_states, idx), idx);
        if best.is_none_or(|best_key| key > best_key) {
            best = Some(key);
            best_base_damage = entry.base_damage;
        }
    }
    best.map(|(damage, _, idx)| (idx, damage))
}

const FLAG_GROUND_DIRECT: u8 = 1 << 0;
const FLAG_CAN_CAPTURE: u8 = 1 << 1;

/// 1候補のシミュレーション中に変わる友軍の状態。ホットループ参照用に不変メタデータも同居させる。
#[derive(Debug, Clone, Copy)]
struct UnitCombatState {
    hp: u32,
    attacks_left: u32,
    available_turn: u32,
    cost: u32,
    initial_hp: u16,
    flags: u8,
}

impl UnitCombatState {
    fn of(unit: &SimFriendly) -> Self {
        let mut flags = 0_u8;
        if unit.is_ground_direct {
            flags |= FLAG_GROUND_DIRECT;
        }
        if unit.stats.can_capture {
            flags |= FLAG_CAN_CAPTURE;
        }
        Self {
            hp: unit.hp,
            attacks_left: unit.attacks_left,
            available_turn: unit.available_turn,
            cost: unit.stats.cost,
            initial_hp: unit.initial_hp.min(u16::MAX as u32) as u16,
            flags,
        }
    }
}

/// 1候補のシミュレーション中に変わる敵の状態。
#[derive(Debug, Clone, Copy)]
struct EnemyCombatState {
    hp: u32,
    attacks_left: u32,
    destroyed_turn: Option<u32>,
}

impl EnemyCombatState {
    fn of(enemy: &SimEnemy) -> Self {
        Self {
            hp: enemy.hp,
            attacks_left: enemy.attacks_left,
            destroyed_turn: enemy.destroyed_turn,
        }
    }
}

fn total_hp(states: &[UnitCombatState]) -> u32 {
    states.iter().map(|state| state.hp).sum()
}

/// `turn` までに戦場へ到着している敵の残HP合計。
fn arrived_enemy_hp(enemies: &[SimEnemy], states: &[EnemyCombatState], turn: u32) -> u32 {
    enemies
        .iter()
        .zip(states)
        .filter(|(enemy, _)| enemy.source.available_turn <= turn)
        .map(|(_, state)| state.hp)
        .sum()
}

fn best_damage(chart: &DamageChart, attacker: UnitType, defender: UnitType) -> u32 {
    chart.get_base_damage(attacker, defender).unwrap_or(0).max(
        chart
            .get_base_damage_secondary(attacker, defender)
            .unwrap_or(0),
    )
}

/// 友軍が敵に与えられる最大の基礎damage。前線に立てる順番に使う。
fn front_strength(friendly: &SimFriendly) -> u32 {
    friendly
        .attack_profiles
        .iter()
        .flatten()
        .map(|profile| profile.base_damage)
        .max()
        .unwrap_or(0)
}

/// 同じ射撃位置を取り合う友軍の区分。直接戦闘unitは移動種別、間接砲は移動種別（および輸送車の有無）と射程で分ける。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FiringLane {
    movement_type: MovementType,
    carrier_movement_type: Option<MovementType>,
    /// 直接戦闘unitは `None`、間接砲は (最小射程, 最大射程)。
    indirect_range: Option<(u32, u32)>,
}

impl FiringLane {
    #[cfg(test)]
    fn of(stats: &UnitStats) -> Self {
        Self::with_carrier(stats, None)
    }

    fn for_unit(input: &RollingPlanInput, stats: &UnitStats) -> Self {
        Self::with_carrier(
            stats,
            ferry_carrier(input, stats).map(|carrier| carrier.movement_type),
        )
    }

    fn with_carrier(stats: &UnitStats, carrier_move: Option<MovementType>) -> Self {
        Self {
            movement_type: stats.movement_type,
            carrier_movement_type: carrier_move.filter(|_| is_ferried_gun(stats)),
            indirect_range: (stats.min_range > 1).then_some((stats.min_range, stats.max_range)),
        }
    }
}

/// 1turnに攻撃できる友軍数の上限を、区分（`FiringLane`）ごとに持つ。
#[derive(Debug, Clone)]
struct BattleFrontage {
    widths: HashMap<FiringLane, u32>,
    /// 地上車両が前線へ至る経路の最小点カット幅（橋などの隘路では 1〜2、広い平地では大）。
    ground_chokepoint_width: u32,
    /// 地上の直接戦闘部隊全体が1手番に攻撃できる数。移動タイプごとの区分では別枠になる
    /// 同じマスを、実際には戦車も装甲車も歩兵も取り合うため、共有試作時だけ持つ。
    shared_direct_width: Option<u32>,
}

/// 明示的な計画診断で、直接部隊と間接部隊に与える射点上限の差を確認する。
pub(crate) fn frontage_diagnostic(input: &RollingPlanInput) -> serde_json::Value {
    let Some(frontage) = battle_frontage(input) else {
        return serde_json::Value::Null;
    };
    let mut lanes = frontage
        .widths
        .iter()
        .map(|(lane, width)| {
            serde_json::json!({
                "movement": format!("{:?}", lane.movement_type),
                "carrier": format!("{:?}", lane.carrier_movement_type),
                "indirect_range": lane.indirect_range, "width": width,
            })
        })
        .collect::<Vec<_>>();
    lanes.sort_by_key(|row| row.to_string());
    serde_json::json!({"ground_chokepoint_width":frontage.ground_chokepoint_width,
        "shared_direct_width":frontage.shared_direct_width, "lanes":lanes})
}

impl BattleFrontage {
    /// 区分の上限。表に無い区分は上限なし。
    fn width(&self, lane: &FiringLane) -> Option<u32> {
        self.widths.get(lane).copied()
    }
}

/// 戦場で同時に攻撃できる友軍数の上限を、射撃位置を取り合う区分ごとに返す。
///
/// 盤面に今いる敵のマスは通れないものとし、友軍の出発点（既存unitと生産施設）から
/// 突破せずに入れるマスだけを射撃位置として数える。
/// - 直接戦闘unit: 出発点から敵に隣接した空きマスへ至る経路を最も狭いところで塞ぐのに
///   要るマス数（最小点カット）。橋や細い回廊を通らなければ届かない戦場では小さい。
/// - 間接砲: いずれかの敵を射程に収める、入れる空きマスの数（運搬砲台は輸送車が到達して
///   隣へ降ろせる砲台進入可能マスを含む）。射程が短いほど、また川や山の向こうの敵ほど少なく、
///   撃てる位置が無ければ撃てない。
///
/// 山を越えられる歩兵と戦車では通れる地形が違うため、移動種別ごとに求める。今いる敵が
/// いなければ上限を設けない。
fn battle_frontage(input: &RollingPlanInput) -> Option<BattleFrontage> {
    battle_frontage_with(input, !crate::ai::code_path::is_extended())
}

fn battle_frontage_with(input: &RollingPlanInput, shared_direct: bool) -> Option<BattleFrontage> {
    let width = input.map.width;
    let height = input.map.height;
    let len = width.saturating_mul(height);
    let mut blocked_list = Vec::new();
    let mut blocked_grid = vec![false; len];
    for enemy in &input.enemies {
        if enemy.available_turn == 0 && enemy.position.x < width && enemy.position.y < height {
            let idx = enemy.position.y * width + enemy.position.x;
            if !blocked_grid[idx] {
                blocked_grid[idx] = true;
                blocked_list.push(enemy.position);
            }
        }
    }
    if blocked_list.is_empty() {
        return None;
    }
    let mut terrain_costs = [[None; Terrain::COUNT]; MovementType::COUNT];
    for mt in [
        MovementType::Infantry,
        MovementType::Tank,
        MovementType::Artillery,
        MovementType::ArmoredCar,
        MovementType::Air,
        MovementType::Ship,
    ] {
        terrain_costs[mt.as_index()] =
            crate::systems::movement::terrain_valid_movement_cost_table(&input.master_data, mt);
    }
    let mut origins_by_lane: HashMap<FiringLane, Vec<GridPosition>> = HashMap::default();
    let mut ground_origins = Vec::new();
    let origins = input
        .existing_units
        .iter()
        .map(|unit| (&unit.stats, unit.position))
        .chain(
            input
                .production_options
                .iter()
                .map(|option| (&option.stats, option.purchase.facility)),
        );
    for (stats, origin) in origins {
        origins_by_lane
            .entry(FiringLane::for_unit(input, stats))
            .or_default()
            .push(origin);
        if !matches!(stats.movement_type, MovementType::Air | MovementType::Ship) {
            ground_origins.push(origin);
        }
    }
    for protected in &input.protected_units {
        if !matches!(
            protected.stats.movement_type,
            MovementType::Air | MovementType::Ship
        ) {
            ground_origins.push(protected.position);
        }
    }
    ground_origins.sort_unstable_by_key(|pos| (pos.y, pos.x));
    ground_origins.dedup();
    let ground_chokepoint_width = if ground_origins.is_empty() {
        1
    } else {
        front_min_cut(
            input,
            &terrain_costs,
            &[MovementType::Tank],
            &ground_origins,
            &blocked_list,
            &blocked_grid,
        )
        .max(1)
    };
    let widths = origins_by_lane
        .into_iter()
        .map(|(lane, origins)| {
            // 直接戦闘unitは周りの敵を倒せば入れるため1体分は残す。間接砲は撃てる位置が
            // 無ければ撃てない。
            let width = match lane.indirect_range {
                None => front_min_cut(
                    input,
                    &terrain_costs,
                    &[lane.movement_type],
                    &origins,
                    &blocked_list,
                    &blocked_grid,
                )
                .max(1),
                Some(range) => indirect_firing_cells(
                    input,
                    &terrain_costs,
                    lane.movement_type,
                    lane.carrier_movement_type,
                    range,
                    &origins,
                    &blocked_list,
                    &blocked_grid,
                ),
            };
            (lane, width)
        })
        .collect::<HashMap<_, _>>();
    let shared_direct_width = shared_direct.then(|| {
        // 戦車も装甲車も歩兵も、同じ地上の前線マスに立つ。通れる地形の違いは各区分の幅に
        // 残し、全体では「どれかが入れるマス」の最小点カットを超えて同時に攻撃させない。
        let mut types = Vec::<MovementType>::new();
        let mut origins = Vec::<GridPosition>::new();
        let mut lane_sum = 0_u32;
        for (lane, width) in &widths {
            if lane.indirect_range.is_none()
                && !matches!(lane.movement_type, MovementType::Air | MovementType::Ship)
            {
                if !types.contains(&lane.movement_type) {
                    types.push(lane.movement_type);
                }
                lane_sum = lane_sum.saturating_add(*width);
            }
        }
        for (stats, origin) in input
            .existing_units
            .iter()
            .map(|unit| (&unit.stats, unit.position))
            .chain(
                input
                    .production_options
                    .iter()
                    .map(|option| (&option.stats, option.purchase.facility)),
            )
        {
            if stats.min_range <= 1 && types.contains(&stats.movement_type) {
                origins.push(origin);
            }
        }
        origins.sort_unstable_by_key(|pos| (pos.y, pos.x));
        origins.dedup();
        front_min_cut(
            input,
            &terrain_costs,
            &types,
            &origins,
            &blocked_list,
            &blocked_grid,
        )
        .max(1)
        .min(lane_sum.max(1))
    });
    Some(BattleFrontage {
        widths,
        ground_chokepoint_width,
        shared_direct_width,
    })
}

/// 複数の出発点から、`blocked` を通らずに入れる盤面マス集合（フラット配列）を返す。
fn reachable_cells_flat(
    map: &Map,
    terrain_costs: &[Option<u32>; Terrain::COUNT],
    origins: &[GridPosition],
    blocked: &[bool],
) -> Vec<bool> {
    let width = map.width;
    let height = map.height;
    let mut reachable = vec![false; width.saturating_mul(height)];
    let mut queue = std::collections::VecDeque::new();
    for origin in origins {
        if origin.x < width && origin.y < height {
            let idx = origin.y * width + origin.x;
            if !reachable[idx] {
                reachable[idx] = true;
                queue.push_back((origin.x, origin.y));
            }
        }
    }
    while let Some((px, py)) = queue.pop_front() {
        for (x, y) in map.adjacent_tiles(px, py) {
            let idx = y * width + x;
            if blocked[idx] || reachable[idx] {
                continue;
            }
            if terrain_costs[map.tiles[idx].as_index()].is_some() {
                reachable[idx] = true;
                queue.push_back((x, y));
            }
        }
    }
    reachable
}

/// いずれかの敵を射程に収める、出発点から突破せずに入れる空きマスの数。
/// 輸送車で運ぶ砲台（`carrier_movement_type` が `Some`）は、輸送車が森などを越えて到達し、
/// その隣（または同マス）へ降ろせる砲台進入可能マスも射撃位置に含める。
#[allow(clippy::too_many_arguments)]
fn indirect_firing_cells(
    input: &RollingPlanInput,
    terrain_costs: &[[Option<u32>; Terrain::COUNT]; MovementType::COUNT],
    movement_type: MovementType,
    carrier_movement_type: Option<MovementType>,
    (min_range, max_range): (u32, u32),
    origins: &[GridPosition],
    blocked_list: &[GridPosition],
    blocked_grid: &[bool],
) -> u32 {
    let map = &input.map;
    let width = map.width;
    let height = map.height;
    let len = width.saturating_mul(height);
    let gun_costs = &terrain_costs[movement_type.as_index()];
    let reachable = match carrier_movement_type {
        None => reachable_cells_flat(map, gun_costs, origins, blocked_grid),
        Some(carrier_move) => {
            let carrier_costs = &terrain_costs[carrier_move.as_index()];
            let carrier_reach = reachable_cells_flat(map, carrier_costs, origins, blocked_grid);
            let mut drop_cells = vec![false; len];
            for y in 0..height {
                for x in 0..width {
                    let idx = y * width + x;
                    if !carrier_reach[idx] {
                        continue;
                    }
                    if !blocked_grid[idx] && gun_costs[map.tiles[idx].as_index()].is_some() {
                        drop_cells[idx] = true;
                    }
                    for (ax, ay) in map.adjacent_tiles(x, y) {
                        let aidx = ay * width + ax;
                        if !blocked_grid[aidx] && gun_costs[map.tiles[aidx].as_index()].is_some() {
                            drop_cells[aidx] = true;
                        }
                    }
                }
            }
            drop_cells
        }
    };
    let mut counted = vec![false; len];
    let mut count = 0_u32;
    for enemy in blocked_list {
        for (cell, distance) in cells_within(map, *enemy, max_range) {
            let idx = cell.y * width + cell.x;
            if distance >= min_range && reachable[idx] && !blocked_grid[idx] && !counted[idx] {
                counted[idx] = true;
                count = count.saturating_add(1);
            }
        }
    }
    count
}

/// 出発点群から敵に隣接した空きマス群までの最小点カット（各マスの容量1の最大流）。
///
/// どのマスも1体分の容量を持つ（出発点のマスにも1体しか立てない）。結果は敵に隣接した
/// マスの数を超えない。
#[allow(clippy::too_many_arguments)]
fn front_min_cut(
    input: &RollingPlanInput,
    terrain_costs: &[[Option<u32>; Terrain::COUNT]; MovementType::COUNT],
    movement_types: &[MovementType],
    origins: &[GridPosition],
    blocked_list: &[GridPosition],
    blocked_grid: &[bool],
) -> u32 {
    let map = &input.map;
    let width = map.width;
    let height = map.height;
    let len = width.saturating_mul(height);

    let mut is_origin = vec![false; len];
    for origin in origins {
        if origin.x < width && origin.y < height {
            is_origin[origin.y * width + origin.x] = true;
        }
    }
    let mut is_sink = vec![false; len];
    for enemy in blocked_list {
        for (ax, ay) in map.adjacent_tiles(enemy.x, enemy.y) {
            is_sink[ay * width + ax] = true;
        }
    }

    // 1体の移動経路は単一の移動タイプの地形だけを通る。異なる区分の経路を混ぜず、
    // 各タイプが到達できるマスの和集合を共有の前線マスとする。
    let mut reachable = vec![false; len];
    for movement_type in movement_types {
        let sub = reachable_cells_flat(
            map,
            &terrain_costs[movement_type.as_index()],
            origins,
            blocked_grid,
        );
        for (dst, src) in reachable.iter_mut().zip(sub) {
            *dst |= src;
        }
    }

    let mut index_of = vec![usize::MAX; len];
    let mut cells = Vec::new();
    let mut has_sink = false;
    for y in 0..height {
        for x in 0..width {
            let idx = y * width + x;
            if !reachable[idx] {
                continue;
            }
            let passable = !blocked_grid[idx]
                && movement_types
                    .iter()
                    .any(|mt| terrain_costs[mt.as_index()][map.tiles[idx].as_index()].is_some());
            if passable || is_origin[idx] {
                let node_idx = cells.len();
                index_of[idx] = node_idx;
                cells.push((x, y, idx));
                if is_sink[idx] {
                    has_sink = true;
                }
            }
        }
    }
    if !has_sink {
        return 0;
    }

    // 頂点 v を v_in = 2v, v_out = 2v+1 に分け、v_in→v_out の容量を1にする。
    const INFINITE: u32 = u32::MAX / 4;
    let source = cells.len() * 2;
    let sink = source + 1;
    let mut graph = FlowGraph::new(sink + 1);
    for (node_idx, &(x, y, flat_idx)) in cells.iter().enumerate() {
        graph.add_edge(node_idx * 2, node_idx * 2 + 1, 1);
        if is_origin[flat_idx] {
            graph.add_edge(source, node_idx * 2, INFINITE);
        }
        if is_sink[flat_idx] {
            graph.add_edge(node_idx * 2 + 1, sink, INFINITE);
        }
        for (ax, ay) in map.adjacent_tiles(x, y) {
            let next = index_of[ay * width + ax];
            if next != usize::MAX {
                graph.add_edge(node_idx * 2 + 1, next * 2, INFINITE);
            }
        }
    }
    graph.max_flow(source, sink).min(INFINITE)
}

/// 前線の幅の計算に使う、隣接リスト表現の最大流（Dinic法）。
struct FlowGraph {
    /// (行き先, 残容量, 逆辺の添字)
    edges: Vec<Vec<(usize, u32, usize)>>,
}

impl FlowGraph {
    fn new(node_count: usize) -> Self {
        Self {
            edges: vec![Vec::new(); node_count],
        }
    }

    fn add_edge(&mut self, from: usize, to: usize, capacity: u32) {
        let reverse_from = self.edges[to].len();
        let reverse_to = self.edges[from].len();
        self.edges[from].push((to, capacity, reverse_from));
        self.edges[to].push((from, 0, reverse_to));
    }

    fn max_flow(&mut self, source: usize, sink: usize) -> u32 {
        let n = self.edges.len();
        let mut level = vec![u32::MAX; n];
        let mut it = vec![0_usize; n];
        let mut queue = std::collections::VecDeque::new();
        let mut total = 0_u32;
        loop {
            level.fill(u32::MAX);
            level[source] = 0;
            queue.clear();
            queue.push_back(source);
            while let Some(node) = queue.pop_front() {
                let next_level = level[node] + 1;
                for &(next, capacity, _) in &self.edges[node] {
                    if capacity > 0 && level[next] == u32::MAX {
                        level[next] = next_level;
                        queue.push_back(next);
                    }
                }
            }
            if level[sink] == u32::MAX {
                return total;
            }
            it.fill(0);
            loop {
                let pushed = self.dfs(source, sink, u32::MAX, &level, &mut it);
                if pushed == 0 {
                    break;
                }
                total = total.saturating_add(pushed);
            }
        }
    }

    fn dfs(&mut self, v: usize, sink: usize, pushed: u32, level: &[u32], it: &mut [usize]) -> u32 {
        if v == sink || pushed == 0 {
            return pushed;
        }
        while it[v] < self.edges[v].len() {
            let idx = it[v];
            let (to, cap, rev) = self.edges[v][idx];
            if cap > 0 && level[v] + 1 == level[to] {
                let tr = self.dfs(to, sink, pushed.min(cap), level, it);
                if tr > 0 {
                    self.edges[v][idx].1 -= tr;
                    self.edges[to][rev].1 += tr;
                    return tr;
                }
            }
            it[v] += 1;
        }
        0
    }
}

/// `SimulationCatalog` 構築中に `ApproachMap` の探索結果と占有グリッドを共有するキャッシュ。
///
/// 同一 `(movement_type, origin)` の別兵種や、複数の運搬砲台候補から見た敵ごとの
/// `unblocked` 経路表を 1 回だけ計算して再利用する。
struct ApproachCache {
    width: usize,
    height: usize,
    blocked_grid: Arc<[bool]>,
    empty_blocked: Arc<[bool]>,
    owned_city_grid: Vec<bool>,
    terrain_costs: [[Option<u32>; Terrain::COUNT]; MovementType::COUNT],
    blocked: HashMap<(MovementType, GridPosition), Arc<[u32]>>,
    unblocked: HashMap<(MovementType, GridPosition), Arc<[u32]>>,
}

impl ApproachCache {
    fn new(input: &RollingPlanInput) -> Self {
        let width = input.map.width;
        let height = input.map.height;
        let len = width.saturating_mul(height);
        let mut blocked_grid = vec![false; len];
        for enemy in &input.enemies {
            if enemy.available_turn == 0 && enemy.position.x < width && enemy.position.y < height {
                blocked_grid[enemy.position.y * width + enemy.position.x] = true;
            }
        }
        let mut owned_city_grid = vec![false; len];
        for city in &input.owned_cities {
            if city.x < width && city.y < height {
                owned_city_grid[city.y * width + city.x] = true;
            }
        }
        let mut terrain_costs = [[None; Terrain::COUNT]; MovementType::COUNT];
        for mt in [
            MovementType::Infantry,
            MovementType::Tank,
            MovementType::Artillery,
            MovementType::ArmoredCar,
            MovementType::Air,
            MovementType::Ship,
        ] {
            terrain_costs[mt.as_index()] =
                crate::systems::movement::terrain_valid_movement_cost_table(&input.master_data, mt);
        }
        Self {
            width,
            height,
            blocked_grid: Arc::from(blocked_grid),
            empty_blocked: Arc::from(vec![false; len]),
            owned_city_grid,
            terrain_costs,
            blocked: HashMap::default(),
            unblocked: HashMap::default(),
        }
    }

    #[inline]
    fn is_owned_city(&self, pos: GridPosition) -> bool {
        pos.x < self.width
            && pos.y < self.height
            && self.owned_city_grid[pos.y * self.width + pos.x]
    }

    fn costs_unblocked(
        &mut self,
        map: &Map,
        movement_type: MovementType,
        origin: GridPosition,
    ) -> Arc<[u32]> {
        let key = (movement_type, origin);
        if let Some(cached) = self.unblocked.get(&key) {
            return Arc::clone(cached);
        }
        let table = &self.terrain_costs[movement_type.as_index()];
        let computed: Arc<[u32]> =
            Arc::from(movement_costs_flat(map, table, origin, &self.empty_blocked));
        self.unblocked.insert(key, Arc::clone(&computed));
        computed
    }

    fn approach_blocked(
        &mut self,
        map: &Map,
        movement_type: MovementType,
        origin: GridPosition,
    ) -> ApproachMap {
        let key = (movement_type, origin);
        let costs = if let Some(cached) = self.blocked.get(&key) {
            Arc::clone(cached)
        } else {
            let table = &self.terrain_costs[movement_type.as_index()];
            let computed: Arc<[u32]> =
                Arc::from(movement_costs_flat(map, table, origin, &self.blocked_grid));
            self.blocked.insert(key, Arc::clone(&computed));
            computed
        };
        let unblocked_costs = self.costs_unblocked(map, movement_type, origin);
        ApproachMap {
            width: self.width,
            height: self.height,
            blocked: Arc::clone(&self.blocked_grid),
            costs,
            unblocked_costs,
        }
    }

    fn approach_unblocked(
        &mut self,
        map: &Map,
        movement_type: MovementType,
        origin: GridPosition,
    ) -> ApproachMap {
        let costs = self.costs_unblocked(map, movement_type, origin);
        ApproachMap {
            width: self.width,
            height: self.height,
            blocked: Arc::clone(&self.empty_blocked),
            unblocked_costs: Arc::clone(&costs),
            costs,
        }
    }
}

/// 1体の友軍の出発点から、地形の移動コストで測った到達コストの表（フラット配列）。
///
/// 盤面に現在いる敵のマスは通れないものとして扱い、橋や回廊の出口に陣取った敵の
/// 向こうへは回り込めないことを接近の見積りへ反映する。敵を避けて届かない地点だけ、
/// 敵を無視した経路に1手番（敵を押しのける分）を足して見積もる。
struct ApproachMap {
    width: usize,
    height: usize,
    blocked: Arc<[bool]>,
    costs: Arc<[u32]>,
    unblocked_costs: Arc<[u32]>,
}

impl ApproachMap {
    #[cfg(test)]
    fn new(input: &RollingPlanInput, stats: &UnitStats, origin: GridPosition) -> Self {
        let mut cache = ApproachCache::new(input);
        cache.approach_blocked(&input.map, stats.movement_type, origin)
    }

    #[inline]
    fn is_blocked(&self, pos: GridPosition) -> bool {
        pos.x < self.width && pos.y < self.height && self.blocked[pos.y * self.width + pos.x]
    }

    #[inline]
    fn cost_at(&self, pos: GridPosition) -> Option<u32> {
        if pos.x >= self.width || pos.y >= self.height {
            return None;
        }
        let v = self.costs[pos.y * self.width + pos.x];
        (v != u32::MAX).then_some(v)
    }

    #[inline]
    fn unblocked_cost_at(&self, pos: GridPosition) -> Option<u32> {
        if pos.x >= self.width || pos.y >= self.height {
            return None;
        }
        let v = self.unblocked_costs[pos.y * self.width + pos.x];
        (v != u32::MAX).then_some(v)
    }

    /// `target` から `range` の距離にあるマスのうち、最も早く着けるマスまでの移動turn。
    /// どこにも届かなければ `None`。
    fn travel_turns_into_range(
        &self,
        map: &Map,
        stats: &UnitStats,
        target: GridPosition,
        (min_range, max_range): (u32, u32),
    ) -> Option<u32> {
        let movement = stats.max_movement.max(1);
        let mut min_blocked = u32::MAX;
        let mut min_unblocked = u32::MAX;
        for (cell, distance) in cells_within(map, target, max_range) {
            if distance < min_range || self.is_blocked(cell) {
                continue;
            }
            let idx = cell.y * self.width + cell.x;
            let bc = self.costs[idx];
            if bc < min_blocked {
                min_blocked = bc;
            }
            let uc = self.unblocked_costs[idx];
            if uc < min_unblocked {
                min_unblocked = uc;
            }
        }
        if min_blocked != u32::MAX {
            Some(min_blocked.div_ceil(movement))
        } else if min_unblocked != u32::MAX {
            Some(min_unblocked.div_ceil(movement).saturating_add(1))
        } else {
            None
        }
    }

    /// 射撃位置に着いて撃てるまでのturn。間接砲は移動した手番に撃てないため1turn足す。
    fn attack_readiness_turns(&self, map: &Map, stats: &UnitStats, target: GridPosition) -> u32 {
        let travel = self
            .travel_turns_into_range(
                map,
                stats,
                target,
                (stats.min_range.max(1), stats.max_range.max(1)),
            )
            .unwrap_or(u32::MAX / 4);
        travel.saturating_add(u32::from(travel > 0 && stats.min_range > 1))
    }

    /// 輸送部隊が運ぶ砲台を射撃位置に据えて撃てるまでのturn。今いる位置から射程に
    /// 捉えていれば0。そうでなければ、輸送部隊へ乗る1turn、射撃位置の隣まで運んで降ろす
    /// turn、降ろした次の手番に撃つ1turnを足す。`self` は輸送部隊の足で作った表。
    fn ferried_readiness_turns(
        &self,
        map: &Map,
        carrier: &UnitStats,
        gun: &UnitStats,
        origin: GridPosition,
        target: GridPosition,
    ) -> u32 {
        let distance = map.distance(origin.x, origin.y, target.x, target.y);
        if (gun.min_range.max(1)..=gun.max_range.max(1)).contains(&distance) {
            return 0;
        }
        // 輸送部隊は射撃位置の隣で止まり、砲台を射撃位置へ降ろす。
        self.travel_turns_into_range(
            map,
            carrier,
            target,
            (
                gun.min_range.max(1).saturating_sub(1),
                gun.max_range.max(1).saturating_add(1),
            ),
        )
        .map_or(u32::MAX / 4, |travel| travel.max(1))
    }

    /// 同じ手番に `target` を直接攻撃できる射撃位置の数（地形上到達でき、敵のいないマス）。
    ///
    /// 橋や回廊の出口では周りのマスが少なく、敵の陣取りでさらに減る。周りの敵は
    /// 交戦中に倒れ得るため、どのマスも塞がれていても1体分は攻撃できるものとする。
    fn firing_slots(&self, map: &Map, stats: &UnitStats, target: GridPosition) -> u32 {
        let min_r = stats.min_range.max(1);
        let slots = cells_within(map, target, stats.max_range.max(1))
            .filter(|(cell, distance)| {
                *distance >= min_r
                    && !self.is_blocked(*cell)
                    && self.unblocked_cost_at(*cell).is_some()
            })
            .count();
        u32::try_from(slots).unwrap_or(u32::MAX).max(1)
    }
}

/// `center` から距離 `radius` 以内の盤面内マスと、その距離。
fn cells_within(
    map: &Map,
    center: GridPosition,
    radius: u32,
) -> impl Iterator<Item = (GridPosition, u32)> + '_ {
    let reach = radius as usize;
    let xs = center.x.saturating_sub(reach)..=(center.x + reach).min(map.width.saturating_sub(1));
    let ys = center.y.saturating_sub(reach)..=(center.y + reach).min(map.height.saturating_sub(1));
    ys.flat_map(move |y| xs.clone().map(move |x| GridPosition { x, y }))
        .filter_map(move |cell| {
            let distance = map.distance(cell.x, cell.y, center.x, center.y);
            (distance <= radius).then_some((cell, distance))
        })
}

/// `origin` から各マスへの最小移動コスト（Dijkstra、フラット配列）。`blocked` のマスには入らない。
fn movement_costs_flat(
    map: &Map,
    terrain_costs: &[Option<u32>; Terrain::COUNT],
    origin: GridPosition,
    blocked: &[bool],
) -> Vec<u32> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let width = map.width;
    let height = map.height;
    let mut costs = vec![u32::MAX; width.saturating_mul(height)];
    if origin.x >= width || origin.y >= height {
        return costs;
    }
    costs[origin.y * width + origin.x] = 0;
    let mut queue = BinaryHeap::with_capacity(width.saturating_mul(height) / 4);
    queue.push((Reverse(0_u32), origin.y, origin.x));
    while let Some((Reverse(cost), y, x)) = queue.pop() {
        let cur_idx = y * width + x;
        if costs[cur_idx] < cost {
            continue;
        }
        for (next_x, next_y) in map.adjacent_tiles(x, y) {
            let next_idx = next_y * width + next_x;
            if blocked[next_idx] {
                continue;
            }
            let Some(step) = terrain_costs[map.tiles[next_idx].as_index()] else {
                continue;
            };
            let next_cost = cost.saturating_add(step);
            if next_cost < costs[next_idx] {
                costs[next_idx] = next_cost;
                queue.push((Reverse(next_cost), next_y, next_x));
            }
        }
    }
    costs
}

fn attack_readiness_turns(distance: u32, stats: &UnitStats) -> u32 {
    let travel = distance
        .saturating_sub(stats.max_range.max(1))
        .div_ceil(stats.max_movement.max(1));
    travel.saturating_add(u32::from(travel > 0 && stats.min_range > 1))
}

/// 輸送専用ユニット（非武装の補給輸送車、または空・海の輸送機/輸送船）かどうか。
/// 装甲車のように地上戦闘武器を持ちつつ歩兵を搭載できる戦闘車両は除外しない。
pub(crate) fn is_non_combat_transport(stats: &UnitStats) -> bool {
    stats.max_cargo > 0
        && (stats.max_range == 0
            || matches!(stats.movement_type, MovementType::Air | MovementType::Ship))
}

/// 生産可能施設から、現在手番と将来2手番分の離散的な生産slotを作る。
pub(crate) fn production_options(
    current_facilities: &[(GridPosition, Terrain)],
    future_facilities: &[(GridPosition, Terrain)],
    available_types: &[(UnitType, UnitStats)],
    master_data: &crate::resources::master_data::MasterDataRegistry,
    future_turns: u32,
    mut can_reach: impl FnMut(GridPosition, &UnitStats) -> bool,
) -> Vec<ProductionPlanOption> {
    let allow_cargo = crate::ai::code_path::is_extended();
    let mut options = Vec::new();
    for build_turn in 0..future_turns {
        let facilities = if build_turn == 0 {
            current_facilities
        } else {
            future_facilities
        };
        for (facility, terrain) in facilities {
            for (unit_type, stats) in available_types {
                if stats.cost == 0
                    || (!allow_cargo && is_non_combat_transport(stats))
                    || !master_data.can_produce_unit(terrain.as_str(), *unit_type)
                    || !can_reach(*facility, stats)
                {
                    continue;
                }
                options.push(ProductionPlanOption {
                    capture_target: None,
                    capture_arrival_turn: None,
                    capture_completion_turn: None,
                    capture_durability: None,
                    capture_blocking_enemy_index: None,
                    purchase: PlannedPurchase {
                        facility: *facility,
                        unit_type: *unit_type,
                        build_turn,
                        cost: stats.cost,
                    },
                    stats: stats.clone(),
                    engageable_enemy_indices: Vec::new(),
                });
            }
        }
    }
    options.sort_by_key(|option| {
        (
            option.purchase.build_turn,
            option.purchase.facility.y,
            option.purchase.facility.x,
            option.purchase.cost,
            option.purchase.unit_type.as_str(),
        )
    });
    options
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resources::master_data::UnitName;
    use crate::resources::{GridTopology, MovementType};

    fn stats(unit_type: UnitType, cost: u32, movement: u32) -> UnitStats {
        let master = MasterDataRegistry::load().unwrap();
        let weapon_stats = master
            .create_unit_stats(&UnitName(unit_type.as_str().to_owned()))
            .unwrap();
        UnitStats {
            unit_type,
            cost,
            max_movement: movement,
            movement_type: MovementType::Air,
            max_fuel: 99,
            max_ammo1: weapon_stats.max_ammo1,
            max_ammo2: weapon_stats.max_ammo2,
            min_range: weapon_stats.min_range,
            max_range: weapon_stats.max_range,
            ..UnitStats::mock()
        }
    }

    pub(super) fn input() -> RollingPlanInput {
        let map = Map::new(12, 1, Terrain::Plains, GridTopology::Square);
        let mut chart = DamageChart::new();
        chart.insert_damage(UnitType::Bcopters, UnitType::Infantry, 40);
        chart.insert_damage(UnitType::Bomber, UnitType::Infantry, 100);
        chart.insert_damage(UnitType::Infantry, UnitType::Bcopters, 10);
        RollingPlanInput {
            current_turn: 0,
            opening_policy: OpeningProductionPolicy::Standard,
            production_attack_projections: Vec::new(),
            deadline_target_index: None,
            interdiction_deadlines: Vec::new(),
            prioritize_deadline_interdiction: false,
            exact_property_control: false,
            hold_window: None,
            hold_contestants: Vec::new(),
            committed_purchases: Vec::new(),
            artillery_carrier: None,
            spare_artillery_carriers: 0,
            carrier_facilities_now: Vec::new(),
            carrier_facilities_later: Vec::new(),
            owned_cities: Vec::new(),
            positional: false,
            deploy_anchor: None,
            defensive_emplacement: false,
            economy_of_force: false,
            map: Arc::new(map),
            master_data: Arc::new(MasterDataRegistry::load().unwrap()),
            damage_chart: Arc::new(chart),
            existing_units: Vec::new(),
            protected_units: Vec::new(),
            enemies: vec![EnemyPlanUnit {
                entity: Some(crate::components::entity_from_index(7)),
                stats: UnitStats {
                    can_capture: true,
                    ..stats(UnitType::Infantry, 1_000, 3)
                },
                position: GridPosition { x: 8, y: 0 },
                hp: 100,
                defense_bonus: 0,
                available_turn: 0,
            }],
            production_options: vec![
                ProductionPlanOption {
                    capture_target: None,
                    capture_arrival_turn: None,
                    capture_completion_turn: None,
                    capture_durability: None,
                    capture_blocking_enemy_index: None,
                    purchase: PlannedPurchase {
                        facility: GridPosition { x: 0, y: 0 },
                        unit_type: UnitType::Bcopters,
                        build_turn: 0,
                        cost: 7_500,
                    },
                    stats: stats(UnitType::Bcopters, 7_500, 6),
                    engageable_enemy_indices: vec![0],
                },
                ProductionPlanOption {
                    capture_target: None,
                    capture_arrival_turn: None,
                    capture_completion_turn: None,
                    capture_durability: None,
                    capture_blocking_enemy_index: None,
                    purchase: PlannedPurchase {
                        facility: GridPosition { x: 1, y: 0 },
                        unit_type: UnitType::Bomber,
                        build_turn: 0,
                        cost: 20_000,
                    },
                    stats: stats(UnitType::Bomber, 20_000, 6),
                    engageable_enemy_indices: vec![0],
                },
            ],
            current_funds: 30_000,
            income_per_turn: 0,
            hard_deadline: None,
            capture_completion_turn: None,
            required_capture_survivors: 0,
            delay_cost_per_turn: 5_000,
            search_beam_width: SEARCH_BEAM_WIDTH,
        }
    }

    /// 橋の出口を敵が塞いでいる対岸の敵へは、直線距離ではなく迂回と押しのけを含めて
    /// 接近を見積もる。直接攻撃できる数は、敵の周りの敵のいないマスに限られる。
    #[test]
    fn approach_map_measures_bridge_crossing_and_firing_slots() {
        // x=3 の列は海で、(3,0) だけが橋。対岸の出口 (4,0) に敵が陣取る。
        let mut map = Map::new(7, 3, Terrain::Plains, GridTopology::Square);
        for y in 1..3 {
            map.set_terrain(3, y, Terrain::Sea).unwrap();
        }
        map.set_terrain(3, 0, Terrain::Bridge).unwrap();
        let blocker = GridPosition { x: 4, y: 0 };
        let target = GridPosition { x: 5, y: 1 };
        let guard = GridPosition { x: 5, y: 0 };
        let mut input = input();
        input.map = Arc::new(map);
        input.enemies = [blocker, target, guard]
            .into_iter()
            .map(|position| EnemyPlanUnit {
                entity: None,
                stats: stats(UnitType::Infantry, 1_000, 3),
                position,
                hp: 100,
                defense_bonus: 0,
                available_turn: 0,
            })
            .collect();
        let tank = UnitStats {
            movement_type: MovementType::Tank,
            ..stats(UnitType::Tank, 7_000, 3)
        };
        let origin = GridPosition { x: 1, y: 1 };

        let approach = ApproachMap::new(&input, &tank, origin);

        // 直線距離なら1手番で隣接できるが、橋を渡り出口の敵を押しのけて回り込む。
        assert_eq!(
            attack_readiness_turns(
                input.map.distance(origin.x, origin.y, target.x, target.y),
                &tank
            ),
            1
        );
        assert_eq!(
            approach.attack_readiness_turns(&input.map, &tank, target),
            3
        );
        // 周りの4マスのうち、敵のいる (5,0) を除く3マスから攻撃できる。
        assert_eq!(approach.firing_slots(&input.map, &tank, target), 3);
    }

    /// F14の共通初期化は入力順、HP、行動可能turn、弾数を保持する。
    /// 購入identity・占領契約・保護期限は拡張モデルだけが持つ。
    #[test]
    fn simulation_catalog_preserves_input_order_and_model_specific_contracts() {
        let mut input = input();
        let friendly = |hp, available_turn| FriendlyPlanUnit {
            stats: stats(UnitType::Bcopters, 7_500, 6),
            position: GridPosition { x: 0, y: 0 },
            hp,
            available_turn,
            engageable_enemy_indices: vec![0],
            protection_completion_turn: Some(5),
        };
        input.existing_units = vec![friendly(37, 2), friendly(81, 3)];
        input.protected_units = vec![friendly(62, 4)];
        // 友軍は弾数の和を燃料で制限する。弾数0・燃料0でも従来の最低1を保持。
        input.existing_units[0].stats.max_ammo1 = u32::MAX;
        input.existing_units[0].stats.max_ammo2 = 1;
        input.existing_units[0].stats.max_fuel = 4;
        input.existing_units[0].stats.daily_fuel_consumption = 2;
        input.existing_units[1].stats.max_ammo1 = 0;
        input.existing_units[1].stats.max_ammo2 = 0;
        input.existing_units[1].stats.max_fuel = 0;
        input.existing_units[1].stats.daily_fuel_consumption = 1;
        // 占領契約のunitは自分から敵へ前進しないため、遅い敵の接触turnが変わる。
        input.enemies[0].stats.max_movement = 1;
        input.enemies[0].stats.max_range = 1;
        input.production_options[1].purchase.build_turn = u32::MAX;
        input.production_options[0].capture_target = Some(GridPosition { x: 8, y: 0 });
        input.production_options[0].capture_arrival_turn = Some(3);
        input.production_options[0].capture_completion_turn = Some(5);
        input.production_options[0].capture_durability = Some(20);
        input.production_options[0].capture_blocking_enemy_index = Some(0);
        // 敵の弾数は0でも最低1、和が溢れる場合は飽和する（燃料で制限しない）。
        input.enemies[0].stats.max_ammo1 = 0;
        input.enemies[0].stats.max_ammo2 = 0;
        let mut second_enemy = input.enemies[0].clone();
        second_enemy.hp = 53;
        second_enemy.entity = Some(crate::components::entity_from_index(8));
        second_enemy.stats.max_ammo1 = u32::MAX;
        second_enemy.stats.max_ammo2 = 1;
        input.enemies.push(second_enemy);

        for (path, has_contracts) in [
            (crate::ai::code_path::CodePath::MainCompatible, false),
            (crate::ai::code_path::CodePath::Extended, true),
        ] {
            let _guard = crate::ai::code_path::enter(path);
            let catalog = SimulationCatalog::new(&input);
            assert_eq!(
                catalog
                    .existing_units
                    .iter()
                    .map(|unit| unit.hp)
                    .collect::<Vec<_>>(),
                vec![37, 81]
            );
            assert_eq!(catalog.protected_units[0].hp, 62);
            assert_eq!(catalog.existing_units[0].available_turn, 2);
            assert_eq!(catalog.existing_units[0].attacks_left, 2);
            assert_eq!(catalog.existing_units[1].attacks_left, 1);
            assert_eq!(
                catalog.production_units[0].enemy_attack_profiles[0]
                    .expect("敵歩兵からの被攻撃予測")
                    .contact_turn,
                if has_contracts { 7 } else { 3 },
                "{path:?}"
            );
            assert_eq!(catalog.production_units.len(), 2);
            assert_eq!(
                catalog.production_units[0].stats.unit_type,
                UnitType::Bcopters
            );
            assert_eq!(
                catalog.production_units[1].stats.unit_type,
                UnitType::Bomber
            );
            assert_eq!(catalog.production_units[0].hp, 100);
            assert_eq!(catalog.production_units[0].available_turn, 1);
            assert_eq!(catalog.production_units[1].available_turn, u32::MAX);
            assert_eq!(
                catalog.production_units[0].purchase.is_some(),
                has_contracts
            );
            assert_eq!(
                catalog.production_units[0].capture_contract.is_some(),
                has_contracts
            );
            assert!(catalog.production_units[1].capture_contract.is_none());
            assert_eq!(
                catalog.protected_units[0].protection_completion_turn,
                has_contracts.then_some(5)
            );
            assert_eq!(
                catalog
                    .enemies
                    .iter()
                    .map(|enemy| enemy.hp)
                    .collect::<Vec<_>>(),
                vec![100, 53]
            );
            assert_eq!(catalog.enemies[0].attacks_left, 1);
            assert_eq!(catalog.enemies[1].attacks_left, u32::MAX);
            assert_eq!(
                catalog.enemies[0].source.entity,
                Some(crate::components::entity_from_index(7))
            );
            assert!(
                catalog
                    .enemies
                    .iter()
                    .all(|enemy| enemy.destroyed_turn.is_none())
            );
        }
    }

    /// projectionの行なしは近似を保持し、要素なしは攻撃不能としてprofileを除去する。
    /// 元から攻撃不能な敵のprofileは、projectionがあっても復活させない。
    #[test]
    fn simulation_catalog_applies_exact_profiles_only_on_extended_path() {
        let mut input = input();
        let mut second_enemy = input.enemies[0].clone();
        second_enemy.entity = Some(crate::components::entity_from_index(8));
        input.enemies.push(second_enemy);
        input.production_options[0].engageable_enemy_indices = vec![0, 1];
        let projection = ProductionAttackProjection {
            ready_turn: 9,
            firing_position: GridPosition { x: 7, y: 0 },
            requires_movement: true,
        };
        // 1番目候補は両敵と交戦可。2番目候補は敵0だけと交戦可。
        input.production_attack_projections =
            vec![vec![Some(projection)], vec![None, Some(projection)]];
        for path in [
            crate::ai::code_path::CodePath::MainCompatible,
            crate::ai::code_path::CodePath::Extended,
        ] {
            let _guard = crate::ai::code_path::enter(path);
            let catalog = SimulationCatalog::new(&input);
            let first = catalog.production_units[0].attack_profiles[0].expect("交戦可能な敵0");
            if path == crate::ai::code_path::CodePath::Extended {
                assert_eq!(first.ready_turn, 9);
                assert_eq!(first.firing_position, Some(projection.firing_position));
                assert!(first.requires_movement);
                assert!(
                    catalog.production_units[0].attack_profiles[1].is_none(),
                    "短い行の欠落要素は除去"
                );
                assert!(
                    catalog.production_units[1].attack_profiles[0].is_none(),
                    "明示Noneは除去"
                );
            } else {
                assert!(first.ready_turn < 9);
                assert_eq!(first.firing_position, None);
                assert!(!first.requires_movement);
                assert!(catalog.production_units[0].attack_profiles[1].is_some());
                assert!(catalog.production_units[1].attack_profiles[0].is_some());
            }
            assert!(
                catalog.production_units[1].attack_profiles[1].is_none(),
                "攻撃不能profileは復活しない"
            );
        }
        input.production_attack_projections.truncate(1);
        let _guard = crate::ai::code_path::enter(crate::ai::code_path::CodePath::Extended);
        let catalog = SimulationCatalog::new(&input);
        let profile =
            catalog.production_units[1].attack_profiles[0].expect("行自体がなければ近似を保持");
        assert_eq!(profile.firing_position, None);
        assert!(!profile.requires_movement);
    }

    /// F15のグループ化は同じ施設・turnの兵種を入力順で保持し、別turnを混ぜない。
    #[test]
    fn production_slot_groups_keep_candidate_order_and_separate_turns() {
        let mut input = input();
        let mut later = input.production_options[0].clone();
        later.purchase.build_turn = 2;
        let mut same_slot = input.production_options[1].clone();
        same_slot.purchase.facility = input.production_options[0].purchase.facility;
        input.production_options.extend([later, same_slot]);
        let groups = group_production_options_by_slot(&input);
        assert_eq!(groups.len(), 3);
        assert_eq!(
            groups[&input.production_options[0].purchase.into()],
            vec![0, 3]
        );
        assert_eq!(
            groups[&input.production_options[1].purchase.into()],
            vec![1]
        );
        assert_eq!(
            groups[&input.production_options[2].purchase.into()],
            vec![2]
        );
    }

    /// 累積購入費が生産turnまでの資金と等しければ許可し、1だけ超えれば除外する。
    /// 子状態の生成は親状態を変更せず、候補順・既存slot・既存占領対象を保持する。
    #[test]
    fn search_child_respects_cumulative_budget_and_preserves_parent_state() {
        let mut input = input();
        input.current_funds = 7;
        input.income_per_turn = 4;
        input.production_options[1].purchase.build_turn = 2;
        input.production_options[1].purchase.cost = 10;
        let slot = input.production_options[1].purchase.into();
        let previous_slot = input.production_options[0].purchase.into();
        let target = GridPosition { x: 8, y: 0 };
        let state = SearchState {
            ferried_guns: 0,
            option_indices: vec![0],
            used_slots: HashSet::from_iter([previous_slot]),
            used_capture_targets: HashSet::from_iter([target]),
            cost: 5,
        };
        let child = state
            .with_affordable_purchase(&input, 1, slot)
            .expect("5+10は7+4*2の資金と等しい");
        assert_eq!(child.option_indices, vec![0, 1]);
        assert_eq!(child.used_slots, HashSet::from_iter([previous_slot, slot]));
        assert_eq!(child.used_capture_targets, HashSet::from_iter([target]));
        assert_eq!(child.cost, 15);
        assert_eq!(state.option_indices, vec![0]);
        assert_eq!(state.used_slots, HashSet::from_iter([previous_slot]));
        assert_eq!(state.cost, 5);

        input.production_options[1].purchase.cost = 11;
        assert!(state.with_affordable_purchase(&input, 1, slot).is_none());
        // 将来収入を現在turnの購入に流用しない。
        input.production_options[1].purchase.build_turn = 0;
        input.production_options[1].purchase.cost = 3;
        assert!(
            state
                .with_affordable_purchase(&input, 1, input.production_options[1].purchase.into())
                .is_none()
        );
    }

    /// 購入費・収入の加算と乗算は、従来の探索と同じ飽和演算で扱う。
    #[test]
    fn search_child_preserves_saturating_budget_arithmetic() {
        let mut input = input();
        input.current_funds = u32::MAX - 1;
        input.income_per_turn = u32::MAX;
        input.production_options[0].purchase.build_turn = 2;
        input.production_options[0].purchase.cost = 10;
        let slot = input.production_options[0].purchase.into();
        let state = SearchState {
            ferried_guns: 0,
            cost: u32::MAX - 5,
            ..SearchState::default()
        };
        let child = state
            .with_affordable_purchase(&input, 0, slot)
            .expect("双方ともMAXに飽和");
        assert_eq!(child.cost, u32::MAX);
    }

    #[test]
    fn fast_expensive_package_can_beat_slow_cheap_package() {
        let plan = plan_force_package(&input()).unwrap();
        assert!(plan.feasible);
        assert_eq!(plan.purchases.len(), 1);
        assert_eq!(plan.purchases[0].unit_type, UnitType::Bomber);
        assert_eq!(plan.elimination_turn, Some(2));
    }

    /// 記録しながら編成案を探す。
    fn recorded(input: &RollingPlanInput) -> ForcePackagePlan {
        crate::ai::decision_record::capture(|| plan_force_package(input).unwrap()).0
    }

    /// 施設 3 つで、戦闘ヘリ・爆撃機・戦闘ヘリを買える盤面。
    fn three_options() -> RollingPlanInput {
        let mut input = input();
        let mut third = input.production_options[0].clone();
        third.purchase.facility = GridPosition { x: 2, y: 0 };
        input.production_options.push(third);
        input.current_funds = 40_000;
        input
    }

    /// この手番の購入ごとに、それを含まないすべての案のうち最良のものと比べる。
    #[test]
    fn each_current_purchase_is_compared_with_the_best_plan_without_it() {
        let input = three_options();
        let plan = recorded(&input);
        let bought: Vec<_> = plan.current_purchases().collect();
        assert!(!bought.is_empty());
        assert_eq!(plan.why.len(), bought.len());
        // 3 つの購入の部分集合をすべて評価する
        let score = |chosen: &[PlannedPurchase]| {
            let plan = evaluate_fixed_package(&input, chosen).unwrap();
            PlanScore {
                feasible: plan.feasible,
                remaining_hp: plan.remaining_hp(),
                expected_loss: plan.expected_loss,
                first_attack_turn: plan.first_attack_turn,
                elimination_turn: plan.elimination_turn,
                occupation_turn: plan.occupation_turn,
                production_cost: plan.production_cost,
            }
        };
        let options: Vec<_> = input
            .production_options
            .iter()
            .map(|o| o.purchase)
            .collect();
        for (purchase, comparison) in &plan.why {
            let best = (0..8_u32)
                .map(|bits| {
                    let taken = |i: &usize| bits & (1 << i) != 0;
                    (0..3).filter(taken).map(|i| options[i]).collect::<Vec<_>>()
                })
                .filter(|chosen| !chosen.contains(purchase))
                .map(|chosen| package_rank(&input, score(&chosen)))
                .min()
                .unwrap();
            let [(Relation::WithoutIt, other)] = comparison.others.as_slice() else {
                panic!("買わない案がない: {comparison:?}");
            };
            assert_eq!(other.keys, best.keys());
            assert_eq!(
                comparison.first.subject,
                Subject::Purchase(purchase.facility, purchase.unit_type)
            );
        }
    }

    /// 次点の案が代わりにすることを示す: 同じ施設の別の兵種、別の施設の同じ兵種、後の手番、
    /// どれでもなければ買わない。
    #[test]
    fn the_runner_up_says_what_it_does_instead() {
        let mut input = three_options();
        let mut later = input.production_options[1].clone();
        later.purchase.build_turn = 1;
        input.production_options.push(later);
        // 0: 戦闘ヘリ@0、1: 爆撃機@1、2: 戦闘ヘリ@2、3: 爆撃機@1（次の手番）
        let at = |x| GridPosition { x, y: 0 };
        let bomber = (at(1), UnitType::Bomber);
        let heli = (at(0), UnitType::Bcopters);
        let state = |option_indices: &[usize]| SearchState {
            option_indices: option_indices.to_vec(),
            ..SearchState::default()
        };
        let chosen = [bomber, heli];
        let instead = |item, indices: &[usize]| instead_of(&input, item, &chosen, &state(indices));
        assert_eq!(
            instead(heli, &[1, 2]),
            Subject::Purchase(at(2), UnitType::Bcopters)
        );
        assert_eq!(
            instead(bomber, &[0, 3]),
            Subject::Postponed(at(1), UnitType::Bomber)
        );
        assert_eq!(instead(bomber, &[0]), Subject::NoPurchase(at(1)));
        let mut other_type = input.production_options[0].clone();
        other_type.purchase.facility = at(1);
        input.production_options.push(other_type);
        assert_eq!(
            instead_of(&input, bomber, &chosen, &state(&[0, 4])),
            Subject::Purchase(at(1), UnitType::Bcopters)
        );
    }

    #[test]
    fn recording_does_not_change_the_plan() {
        let input = three_options();
        let plan = plan_force_package(&input).unwrap();
        assert!(plan.why.is_empty());
        let recorded = recorded(&input);
        assert_eq!(recorded.purchases, plan.purchases);
        assert_eq!(recorded.candidates_considered, plan.candidates_considered);
    }

    /// どの案にも入る約束済みの購入は、前の計画の続きとして示す。
    #[test]
    fn a_committed_purchase_is_reported_as_a_continuation() {
        let mut input = three_options();
        input.committed_purchases = vec![input.production_options[0].purchase];
        let plan = recorded(&input);
        let (_, comparison) = plan
            .why
            .iter()
            .find(|(purchase, _)| *purchase == input.committed_purchases[0])
            .expect("約束した購入が計画にない");
        assert_eq!(comparison.rule, Some(CONTINUED_PLAN));
    }

    #[test]
    fn current_combat_purchase_is_not_blocked_by_a_hypothetical_future_capturer() {
        let mut input = input();
        input.current_funds = 8_000;
        input.income_per_turn = 10_000;
        let escort_now = PlannedPurchase {
            facility: GridPosition { x: 0, y: 0 },
            unit_type: UnitType::Bcopters,
            build_turn: 0,
            cost: 7_500,
        };
        let second_escort = PlannedPurchase {
            facility: GridPosition { x: 1, y: 0 },
            unit_type: UnitType::Bcopters,
            build_turn: 1,
            cost: 7_500,
        };

        assert!(funding_suffices(&input, &[escort_now]));
        assert!(funding_suffices(&input, &[escort_now, second_escort]));
    }

    #[test]
    fn infeasible_plan_spends_an_idle_current_slot_before_late_purchases() {
        let mut input = input();
        input.current_funds = 8_500;
        Arc::make_mut(&mut input.damage_chart).insert_damage(
            UnitType::Infantry,
            UnitType::Infantry,
            55,
        );
        Arc::make_mut(&mut input.damage_chart).insert_damage(
            UnitType::Infantry,
            UnitType::Bcopters,
            10,
        );
        input.production_options.push(ProductionPlanOption {
            capture_target: None,
            capture_arrival_turn: None,
            capture_completion_turn: None,
            capture_durability: None,
            capture_blocking_enemy_index: None,
            purchase: PlannedPurchase {
                facility: GridPosition { x: 1, y: 0 },
                unit_type: UnitType::Infantry,
                build_turn: 0,
                cost: 1_000,
            },
            stats: UnitStats {
                unit_type: UnitType::Infantry,
                cost: 1_000,
                can_capture: true,
                max_movement: 3,
                movement_type: MovementType::Infantry,
                max_fuel: 99,
                max_ammo1: 9,
                min_range: 1,
                max_range: 1,
                ..UnitStats::mock()
            },
            engageable_enemy_indices: vec![0],
        });
        let state = SearchState {
            ferried_guns: 0,
            used_capture_targets: HashSet::default(),
            option_indices: vec![0],
            used_slots: HashSet::from_iter([ProductionSlot {
                facility: GridPosition { x: 0, y: 0 },
                build_turn: 0,
            }]),
            cost: 7_500,
        };
        let mut selected = simulate_state(&input, &state, DEFAULT_SEARCH_TURNS);
        selected.feasible = false;

        let catalog = SimulationCatalog::new(&input);
        let augmented =
            fill_best_effort_current_screen(&input, &catalog, selected, DEFAULT_SEARCH_TURNS);

        assert!(augmented.purchases.iter().any(|purchase| {
            purchase.build_turn == 0 && purchase.unit_type == UnitType::Infantry
        }));
        assert_eq!(
            augmented
                .purchases
                .iter()
                .filter(|purchase| purchase.build_turn == 0)
                .count(),
            2
        );
    }

    #[test]
    fn best_effort_prefers_lower_loss_when_enemy_progress_is_equal() {
        let mut high_loss = plan_force_package(&input()).unwrap();
        high_loss.feasible = false;
        high_loss.expected_loss = 20_000;
        high_loss.first_attack_turn = Some(1);
        high_loss.target_forecasts[0].remaining_hp = 20;
        let mut low_loss = high_loss.clone();
        low_loss.expected_loss = 2_000;
        low_loss.first_attack_turn = Some(2);
        let mut selected = None;

        update_best_effort(&mut selected, &high_loss);
        update_best_effort(&mut selected, &low_loss);

        assert_eq!(selected.unwrap().expected_loss, 2_000);
    }

    /// 前線の幅は、橋のような細い通路を通らなければ敵に届かない戦場で小さくなる。
    /// 間接砲は射程に敵を収める入れる空きマスの数で、川越しに撃てる位置も数える。
    #[test]
    fn battle_frontage_narrows_at_a_bridge() {
        // x=3 の列は海で、(3,1) だけが橋。敵は対岸の (5,1) にいる。
        let mut map = Map::new(7, 3, Terrain::Plains, GridTopology::Square);
        for y in [0, 2] {
            map.set_terrain(3, y, Terrain::Sea).unwrap();
        }
        map.set_terrain(3, 1, Terrain::Bridge).unwrap();
        let master = MasterDataRegistry::load().unwrap();
        let unit = |name: &str| {
            master
                .create_unit_stats(&UnitName(name.to_owned()))
                .unwrap()
        };
        let option = |name: &str, y: usize| {
            let stats = unit(name);
            ProductionPlanOption {
                capture_target: None,
                capture_arrival_turn: None,
                capture_completion_turn: None,
                capture_durability: None,
                capture_blocking_enemy_index: None,
                purchase: PlannedPurchase {
                    facility: GridPosition { x: 0, y },
                    unit_type: stats.unit_type,
                    build_turn: 0,
                    cost: stats.cost,
                },
                stats,
                engageable_enemy_indices: vec![0],
            }
        };
        let mut input = input();
        input.map = Arc::new(map);
        input.enemies[0].position = GridPosition { x: 5, y: 1 };
        input.production_options = vec![option("中戦車", 0), option("ロケットランチャー", 2)];

        let frontage = battle_frontage(&input).expect("今いる敵がいる");

        let tank = FiringLane::of(&input.production_options[0].stats);
        let rockets = FiringLane::of(&input.production_options[1].stats);
        // 戦車は橋1マスを通るしかない。
        assert_eq!(frontage.width(&tank), Some(1));
        // ロケット砲（射程2〜3）は、対岸の (4,0)(4,2)(5,0)… などと、橋の手前の
        // (2,1)(3,1) から撃てる。敵の周りの4マスは射程の内側なので数えない。
        let rocket_width = frontage.width(&rockets).unwrap();
        assert!(rocket_width >= 2, "rocket_width={rocket_width}");
    }

    #[test]
    fn production_unit_cannot_attack_before_travel_finishes() {
        let mut input = input();
        input.production_options.truncate(1);
        let plan = plan_force_package(&input).unwrap();
        assert!(plan.first_attack_turn.is_some_and(|turn| turn >= 3));
    }

    #[test]
    fn sim_friendly_keeps_protection_deadline_only_on_extended_path() {
        // 保護完了時刻は、保護契約を予測する拡張経路だけがsimulation unitへ渡す
        // （F17の経路差を固定する）。
        let input = input();
        let source = FriendlyPlanUnit {
            protection_completion_turn: Some(4),
            stats: UnitStats {
                unit_type: UnitType::Infantry,
                can_capture: true,
                ..UnitStats::mock()
            },
            position: GridPosition { x: 8, y: 0 },
            hp: 100,
            available_turn: 0,
            engageable_enemy_indices: Vec::new(),
        };
        for (path, expected) in [
            (crate::ai::code_path::CodePath::MainCompatible, None),
            (crate::ai::code_path::CodePath::Extended, Some(4)),
        ] {
            let _guard = crate::ai::code_path::enter(path);
            let simulated = sim_friendly(&input, &source, false, None);
            assert_eq!(simulated.protection_completion_turn, expected, "{path:?}");
        }
    }

    #[test]
    fn occupation_uses_live_campaign_eta_instead_of_a_fixed_delay() {
        let mut input = input();
        input.capture_completion_turn = Some(7);
        input.required_capture_survivors = 1;
        input.protected_units.push(FriendlyPlanUnit {
            protection_completion_turn: None,
            stats: UnitStats {
                unit_type: UnitType::Infantry,
                can_capture: true,
                ..UnitStats::mock()
            },
            position: GridPosition { x: 8, y: 0 },
            hp: 100,
            available_turn: 0,
            engageable_enemy_indices: Vec::new(),
        });

        let plan = plan_force_package(&input).unwrap();

        assert!(plan.elimination_turn.is_some_and(|turn| turn <= 7));
        assert_eq!(plan.occupation_turn, Some(7));
    }

    #[test]
    fn combat_capturer_counts_once_as_a_surviving_occupation_unit() {
        let mut input = input();
        input.production_options.clear();
        input.existing_units = vec![FriendlyPlanUnit {
            protection_completion_turn: None,
            stats: UnitStats {
                unit_type: UnitType::Infantry,
                cost: 1_000,
                can_capture: true,
                max_ammo1: 9,
                max_fuel: 99,
                max_movement: 3,
                movement_type: MovementType::Infantry,
                min_range: 1,
                max_range: 1,
                ..UnitStats::mock()
            },
            position: GridPosition { x: 8, y: 0 },
            hp: 100,
            available_turn: 0,
            engageable_enemy_indices: vec![0],
        }];
        Arc::make_mut(&mut input.damage_chart).insert_damage(
            UnitType::Infantry,
            UnitType::Infantry,
            100,
        );
        input.capture_completion_turn = Some(2);
        input.required_capture_survivors = 1;

        let plan = plan_force_package(&input).expect("歩兵だけで撃破と占領を継続できる");

        assert!(plan.feasible);
        assert_eq!(plan.protected_unit_count, 0);
        assert_eq!(plan.protected_survivor_count, 1);
        assert_eq!(plan.occupation_turn, Some(2));
    }

    #[test]
    fn losing_one_of_two_required_capturers_makes_the_plan_infeasible() {
        let mut input = input();
        input.production_options.clear();
        Arc::make_mut(&mut input.damage_chart).insert_damage(
            UnitType::Infantry,
            UnitType::Infantry,
            100,
        );
        input.existing_units.push(FriendlyPlanUnit {
            protection_completion_turn: None,
            stats: stats(UnitType::Bomber, 20_000, 6),
            position: GridPosition { x: 6, y: 0 },
            hp: 100,
            // 敵を最終的には倒せるが、占領兵が先に損耗する状況を作る。
            available_turn: 2,
            engageable_enemy_indices: vec![0],
        });
        let capturer = FriendlyPlanUnit {
            protection_completion_turn: None,
            stats: UnitStats {
                unit_type: UnitType::Infantry,
                can_capture: true,
                ..UnitStats::mock()
            },
            position: GridPosition { x: 7, y: 0 },
            hp: 100,
            available_turn: 0,
            engageable_enemy_indices: Vec::new(),
        };
        input.protected_units = vec![capturer.clone(), capturer];
        input.capture_completion_turn = Some(3);
        input.required_capture_survivors = 2;

        let plan = plan_force_package(&input).unwrap();

        assert_eq!(plan.elimination_turn, Some(3));
        assert_eq!(plan.protected_unit_count, 2);
        assert_eq!(plan.protected_survivor_count, 0);
        assert_eq!(plan.required_capture_survivor_count, 2);
        assert!(!plan.feasible);
        assert_eq!(plan.occupation_turn, None);
    }

    #[test]
    fn mixed_package_is_selected_when_one_type_cannot_clear_all_targets() {
        let mut input = input();
        input.enemies[0].stats.max_ammo1 = 0;
        input.enemies[0].stats.max_ammo2 = 0;
        Arc::make_mut(&mut input.damage_chart).insert_damage(
            UnitType::Infantry,
            UnitType::Bcopters,
            0,
        );
        Arc::make_mut(&mut input.damage_chart).insert_secondary_damage(
            UnitType::Infantry,
            UnitType::Bcopters,
            0,
        );
        Arc::make_mut(&mut input.damage_chart).insert_damage(
            UnitType::Bcopters,
            UnitType::Infantry,
            0,
        );
        Arc::make_mut(&mut input.damage_chart).insert_damage(
            UnitType::Bomber,
            UnitType::Fighter,
            0,
        );
        Arc::make_mut(&mut input.damage_chart).insert_secondary_damage(
            UnitType::Bcopters,
            UnitType::Fighter,
            70,
        );
        input.enemies.push(EnemyPlanUnit {
            entity: Some(crate::components::entity_from_index(8)),
            stats: UnitStats {
                max_ammo1: 0,
                max_ammo2: 0,
                ..stats(UnitType::Fighter, 9_000, 9)
            },
            position: GridPosition { x: 8, y: 0 },
            hp: 100,
            defense_bonus: 0,
            available_turn: 0,
        });
        for option in &mut input.production_options {
            option.engageable_enemy_indices = vec![0, 1];
        }
        let plan = plan_force_package(&input).unwrap();
        assert!(plan.feasible);
        assert!(
            plan.purchases
                .iter()
                .any(|purchase| purchase.unit_type == UnitType::Bomber)
        );
        assert!(
            plan.purchases
                .iter()
                .any(|purchase| purchase.unit_type == UnitType::Bcopters)
        );
    }

    #[test]
    fn occupied_facility_is_available_only_to_future_production_slots() {
        let registry = crate::resources::master_data::MasterDataRegistry::load().unwrap();
        let airport = GridPosition { x: 2, y: 0 };
        let options = production_options(
            &[],
            &[(airport, Terrain::Airport)],
            &[(UnitType::Bcopters, stats(UnitType::Bcopters, 7_500, 6))],
            &registry,
            3,
            |_, _| true,
        );

        assert!(!options.is_empty());
        assert!(options.iter().all(|option| option.purchase.build_turn > 0));
    }

    #[test]
    fn fixed_formation_uses_a_new_free_facility_without_changing_composition() {
        let mut input = input();
        let old_facility = GridPosition { x: 0, y: 0 };
        let new_facility = GridPosition { x: 2, y: 0 };
        input.production_options = vec![
            ProductionPlanOption {
                capture_target: None,
                capture_arrival_turn: None,
                capture_completion_turn: None,
                capture_durability: None,
                capture_blocking_enemy_index: None,
                purchase: PlannedPurchase {
                    facility: new_facility,
                    unit_type: UnitType::Bcopters,
                    build_turn: 0,
                    cost: 7_500,
                },
                stats: stats(UnitType::Bcopters, 7_500, 6),
                engageable_enemy_indices: vec![0],
            },
            ProductionPlanOption {
                capture_target: None,
                capture_arrival_turn: None,
                capture_completion_turn: None,
                capture_durability: None,
                capture_blocking_enemy_index: None,
                purchase: PlannedPurchase {
                    facility: old_facility,
                    unit_type: UnitType::Bcopters,
                    build_turn: 1,
                    cost: 7_500,
                },
                stats: stats(UnitType::Bcopters, 7_500, 6),
                engageable_enemy_indices: vec![0],
            },
        ];

        let plan = evaluate_fixed_package(
            &input,
            &[PlannedPurchase {
                facility: old_facility,
                unit_type: UnitType::Bcopters,
                build_turn: 1,
                cost: 7_500,
            }],
        )
        .unwrap();

        assert_eq!(plan.purchases.len(), 1);
        assert_eq!(plan.purchases[0].facility, new_facility);
        assert_eq!(plan.purchases[0].build_turn, 0);
        assert_eq!(plan.purchases[0].unit_type, UnitType::Bcopters);
    }

    #[test]
    fn schedule_compaction_does_not_steal_an_unprocessed_original_slot() {
        let mut input = input();
        let facility = GridPosition { x: 0, y: 0 };
        input.production_options = vec![
            ProductionPlanOption {
                capture_target: None,
                capture_arrival_turn: None,
                capture_completion_turn: None,
                capture_durability: None,
                capture_blocking_enemy_index: None,
                purchase: PlannedPurchase {
                    facility,
                    unit_type: UnitType::Bcopters,
                    build_turn: 1,
                    cost: 7_500,
                },
                stats: stats(UnitType::Bcopters, 7_500, 6),
                engageable_enemy_indices: vec![0],
            },
            ProductionPlanOption {
                capture_target: None,
                capture_arrival_turn: None,
                capture_completion_turn: None,
                capture_durability: None,
                capture_blocking_enemy_index: None,
                purchase: PlannedPurchase {
                    facility,
                    unit_type: UnitType::Bomber,
                    build_turn: 1,
                    cost: 20_000,
                },
                stats: stats(UnitType::Bomber, 20_000, 6),
                engageable_enemy_indices: vec![0],
            },
        ];
        let original = vec![
            PlannedPurchase {
                facility,
                unit_type: UnitType::Bcopters,
                build_turn: 0,
                cost: 7_500,
            },
            PlannedPurchase {
                facility,
                unit_type: UnitType::Bomber,
                build_turn: 1,
                cost: 20_000,
            },
        ];

        let shifted = left_shift_purchases(&input, &original);
        let slots = shifted
            .iter()
            .map(|purchase| (purchase.facility, purchase.build_turn))
            .collect::<HashSet<_>>();

        assert_eq!(slots.len(), shifted.len());
        assert!(matches!(
            evaluate_fixed_package(&input, &original),
            Err(FixedPackageError::ProductionSlotUnavailable)
        ));
    }

    #[test]
    fn schedule_compaction_preserves_funding_for_later_original_purchases() {
        let mut input = input();
        input.current_funds = 7_500;
        input.income_per_turn = 10_000;
        let facility = GridPosition { x: 0, y: 0 };
        input.production_options = vec![
            ProductionPlanOption {
                capture_target: None,
                capture_arrival_turn: None,
                capture_completion_turn: None,
                capture_durability: None,
                capture_blocking_enemy_index: None,
                purchase: PlannedPurchase {
                    facility,
                    unit_type: UnitType::Bcopters,
                    build_turn: 0,
                    cost: 7_500,
                },
                stats: stats(UnitType::Bcopters, 7_500, 6),
                engageable_enemy_indices: vec![0],
            },
            ProductionPlanOption {
                capture_target: None,
                capture_arrival_turn: None,
                capture_completion_turn: None,
                capture_durability: None,
                capture_blocking_enemy_index: None,
                purchase: PlannedPurchase {
                    facility,
                    unit_type: UnitType::Bcopters,
                    build_turn: 1,
                    cost: 7_500,
                },
                stats: stats(UnitType::Bcopters, 7_500, 6),
                engageable_enemy_indices: vec![0],
            },
            ProductionPlanOption {
                capture_target: None,
                capture_arrival_turn: None,
                capture_completion_turn: None,
                capture_durability: None,
                capture_blocking_enemy_index: None,
                purchase: PlannedPurchase {
                    facility,
                    unit_type: UnitType::Bomber,
                    build_turn: 2,
                    cost: 20_000,
                },
                stats: stats(UnitType::Bomber, 20_000, 6),
                engageable_enemy_indices: vec![0],
            },
        ];
        let original = vec![
            PlannedPurchase {
                facility,
                unit_type: UnitType::Bcopters,
                build_turn: 1,
                cost: 7_500,
            },
            PlannedPurchase {
                facility,
                unit_type: UnitType::Bomber,
                build_turn: 2,
                cost: 20_000,
            },
        ];

        let shifted = left_shift_purchases(&input, &original);

        assert_eq!(shifted[0].build_turn, 0);
        assert_eq!(shifted[1].build_turn, 2);
        assert!(funding_suffices(&input, &shifted));
        assert!(!matches!(
            evaluate_fixed_package(&input, &original),
            Err(FixedPackageError::FundingUnavailable)
        ));
    }

    #[test]
    fn future_enemy_must_be_removed_before_plan_is_feasible() {
        let mut input = input();
        input.enemies.push(EnemyPlanUnit {
            entity: None,
            stats: UnitStats {
                unit_type: UnitType::Infantry,
                cost: 1_000,
                can_capture: true,
                ..UnitStats::mock()
            },
            position: GridPosition { x: 8, y: 0 },
            hp: 100,
            defense_bonus: 0,
            available_turn: 5,
        });
        for option in &mut input.production_options {
            option.engageable_enemy_indices = vec![0, 1];
        }

        let plan = plan_force_package(&input).unwrap();

        assert!(plan.feasible);
        assert!(plan.elimination_turn.is_some_and(|turn| turn >= 5));
        assert_eq!(plan.target_forecasts.len(), 2);
        assert_eq!(
            plan.turn_forecasts
                .iter()
                .find(|forecast| forecast.turn == 5)
                .map(|forecast| forecast.enemy_arrival_hp),
            Some(100)
        );
    }

    #[test]
    fn search_depth_comes_from_facility_turns_not_a_fixed_unit_cap() {
        let mut input = input();
        input.enemies[0].stats.unit_type = UnitType::TransportHelicopter;
        input.enemies[0].stats.max_ammo1 = 0;
        input.enemies[0].stats.max_ammo2 = 0;
        Arc::make_mut(&mut input.damage_chart).insert_damage(
            UnitType::Bcopters,
            UnitType::TransportHelicopter,
            100,
        );
        input.production_options.truncate(1);
        input.production_options[0].stats.max_ammo1 = 1;
        input.production_options[0].stats.max_ammo2 = 0;
        input.production_options[0].engageable_enemy_indices = (0..6).collect();
        for build_turn in 1..6 {
            let mut option = input.production_options[0].clone();
            option.purchase.build_turn = build_turn;
            input.production_options.push(option);
        }
        for raw in 8..13 {
            let mut enemy = input.enemies[0].clone();
            enemy.entity = Some(crate::components::entity_from_index(raw));
            input.enemies.push(enemy);
        }
        input.current_funds = 45_000;

        let plan = plan_force_package(&input).unwrap();

        assert!(plan.feasible, "{plan:#?}");
        assert_eq!(plan.purchases.len(), 6);
    }

    #[test]
    fn chokepoint_bridge_selects_ferried_artillery_across_forest_while_air_bypasses_ground_wall() {
        // x=2 は森（砲台は徒歩不可・補給輸送車は通行可）、x=9 は (9,1) だけ橋の1マス隘路。
        // 工場 (0,1) は敵から距離10以上離れており、森を越えなければ射程6でも一切届かない。
        // 味方の重戦車が橋の手前 (8,1) を塞ぎ、対岸の (10,1) に中戦車、(12,1) に重自走砲、
        // (13,1) に攻略目標の拠点がある。
        let mut map = Map::new(18, 3, Terrain::Plains, GridTopology::Square);
        for y in 0..3 {
            map.set_terrain(2, y, Terrain::Forest).unwrap();
        }
        for y in [0, 2] {
            map.set_terrain(9, y, Terrain::Sea).unwrap();
        }
        map.set_terrain(9, 1, Terrain::Bridge).unwrap();
        let master = MasterDataRegistry::load().unwrap();
        let unit = |name: &str| {
            master
                .create_unit_stats(&UnitName(name.to_owned()))
                .unwrap()
        };
        let mut raw_chart = DamageChart::new();
        for (a, d, dmg) in [
            (UnitType::TankZ, UnitType::MdTank, 86),
            (UnitType::TankZ, UnitType::HeavySpGun, 85),
            (UnitType::MdTank, UnitType::TankZ, 23),
            (UnitType::MdTank, UnitType::MdTank, 46),
            (UnitType::MdTank, UnitType::HeavySpGun, 78),
            (UnitType::MdTank, UnitType::Artillery, 82),
            (UnitType::HeavySpGun, UnitType::TankZ, 21),
            (UnitType::HeavySpGun, UnitType::MdTank, 83),
            (UnitType::HeavySpGun, UnitType::HeavySpGun, 63),
            (UnitType::HeavySpGun, UnitType::Artillery, 42),
            (UnitType::Artillery, UnitType::MdTank, 87),
            (UnitType::Artillery, UnitType::HeavySpGun, 88),
            // 戦闘ヘリ: 重戦車には15で重戦車は生き残るが、砲台には65の大損害を与える。
            (UnitType::Bcopters, UnitType::TankZ, 5),
            (UnitType::Bcopters, UnitType::Artillery, 65),
            (UnitType::Tank, UnitType::MdTank, 28),
            (UnitType::MdTank, UnitType::Tank, 15),
            (UnitType::HeavySpGun, UnitType::Tank, 15),
        ] {
            raw_chart.insert_damage(a, d, dmg);
        }
        let chart = Arc::new(raw_chart);
        let carrier = unit("補給輸送車");
        let tank_z = unit("重戦車");
        let md_tank = unit("中戦車");
        let heavy_sp = unit("重自走砲");
        let artillery = unit("砲台");
        let facility = GridPosition { x: 0, y: 1 };
        let make_option = |stats: UnitStats, cost: u32| ProductionPlanOption {
            capture_target: None,
            capture_arrival_turn: None,
            capture_completion_turn: None,
            capture_durability: None,
            capture_blocking_enemy_index: None,
            purchase: PlannedPurchase {
                facility,
                unit_type: stats.unit_type,
                build_turn: 0,
                cost,
            },
            stats,
            engageable_enemy_indices: vec![0, 1],
        };

        let mut base = input();
        base.map = Arc::new(map);
        base.master_data = Arc::new(master);
        base.damage_chart = chart;
        base.positional = true;
        base.artillery_carrier = Some(carrier.clone());
        // 施設は1つだけなので、砲台と輸送車を同じ手番には作れない。砲台を運ぶ空いた
        // 補給輸送車が既にある前提で、地形による砲台の選択を検証する。
        base.spare_artillery_carriers = 1;
        base.deploy_anchor = Some(GridPosition { x: 13, y: 1 });
        base.hold_window = Some(8);
        base.hold_contestants = vec![true, true];
        base.current_funds = 24_000;
        base.income_per_turn = 0;
        base.existing_units = vec![FriendlyPlanUnit {
            protection_completion_turn: None,
            stats: tank_z.clone(),
            position: GridPosition { x: 8, y: 1 },
            hp: 100,
            available_turn: 0,
            engageable_enemy_indices: vec![0, 1],
        }];
        base.enemies = vec![
            EnemyPlanUnit {
                entity: Some(crate::components::entity_from_index(1)),
                stats: md_tank,
                position: GridPosition { x: 10, y: 1 },
                hp: 100,
                defense_bonus: 0,
                available_turn: 0,
            },
            EnemyPlanUnit {
                entity: Some(crate::components::entity_from_index(2)),
                stats: heavy_sp.clone(),
                position: GridPosition { x: 12, y: 1 },
                hp: 100,
                defense_bonus: 0,
                available_turn: 0,
            },
        ];
        base.production_options = vec![
            make_option(md_tank_clone(&base.enemies[0].stats), 18_000),
            make_option(heavy_sp, 16_500),
            make_option(
                artillery.clone(),
                artillery.cost.saturating_add(carrier.cost),
            ),
        ];

        let frontage = battle_frontage(&base).unwrap();
        let art_lane = FiringLane::for_unit(&base, &artillery);
        assert!(
            frontage.width(&art_lane).unwrap_or(0) > 0,
            "補給輸送車で森を越えて降ろせる砲台の射撃位置は0にならないはず"
        );
        let plan = plan_force_package(&base).expect("隘路突破の編成案");
        assert!(
            plan.purchases
                .iter()
                .any(|p| p.unit_type == UnitType::Artillery),
            "1マス橋の隘路では森を越えて運ぶ射程6の砲台が選ばれるはず: {:?}",
            plan.purchases
        );
        assert_eq!(
            plan.remaining_hp(),
            0,
            "据えた砲台が実際に砲撃して対岸の中戦車・重自走砲を撃破するはず: {:?}",
            plan.target_forecasts
        );

        // 敵が航空部隊（戦闘ヘリ）なら、5手番で地上の重戦車が生き残っていても飛び越えて砲台を攻撃できる。
        let bcopters = base
            .master_data
            .create_unit_stats(&UnitName("戦闘ヘリ".to_owned()))
            .unwrap();
        let mut air_case = base.clone();
        air_case.hard_deadline = Some(6);
        air_case.hold_window = None;
        air_case.existing_units[0].stats = tank_z;
        air_case.enemies = vec![EnemyPlanUnit {
            entity: Some(crate::components::entity_from_index(3)),
            stats: bcopters,
            position: GridPosition { x: 10, y: 1 },
            hp: 100,
            defense_bonus: 0,
            available_turn: 0,
        }];
        air_case.hold_contestants = Vec::new();
        air_case.production_options = vec![ProductionPlanOption {
            engageable_enemy_indices: Vec::new(),
            ..make_option(
                artillery.clone(),
                artillery.cost.saturating_add(carrier.cost),
            )
        }];
        let without_gun = evaluate_fixed_package(&air_case, &[]).unwrap();
        let with_gun =
            evaluate_fixed_package(&air_case, &[air_case.production_options[0].purchase]).unwrap();
        assert!(
            without_gun.expected_loss < air_case.existing_units[0].stats.cost,
            "前衛の重戦車は6手番時点で生存している前提: loss={}",
            without_gun.expected_loss
        );
        assert!(
            with_gun.expected_loss > without_gun.expected_loss,
            "地上の壁が生き残っていても航空部隊は砲台を攻撃できるはず: with={} without={}",
            with_gun.expected_loss,
            without_gun.expected_loss
        );
    }

    /// 施設2つ・資金は十分な盤面で、運ぶ砲台と戦車を生産候補にした入力。
    fn two_facility_ferry_input(spare_carriers: usize) -> RollingPlanInput {
        let master = MasterDataRegistry::load().unwrap();
        let unit = |name: &str| {
            master
                .create_unit_stats(&UnitName(name.to_owned()))
                .unwrap()
        };
        let gun = unit("砲台");
        let tank = unit("中戦車");
        let mut case = input();
        case.artillery_carrier = Some(unit("補給輸送車"));
        case.spare_artillery_carriers = spare_carriers;
        case.carrier_facilities_now =
            vec![GridPosition { x: 0, y: 0 }, GridPosition { x: 1, y: 0 }];
        case.current_funds = 200_000;
        case.production_options = [GridPosition { x: 0, y: 0 }, GridPosition { x: 1, y: 0 }]
            .into_iter()
            .flat_map(|facility| {
                [(gun.clone(), 23_500), (tank.clone(), 18_000)].map(|(stats, cost)| {
                    ProductionPlanOption {
                        capture_target: None,
                        capture_arrival_turn: None,
                        capture_completion_turn: None,
                        capture_durability: None,
                        capture_blocking_enemy_index: None,
                        purchase: PlannedPurchase {
                            facility,
                            unit_type: stats.unit_type,
                            build_turn: 0,
                            cost,
                        },
                        stats,
                        engageable_enemy_indices: vec![0],
                    }
                })
            })
            .collect();
        case
    }

    #[test]
    fn ferried_gun_also_uses_the_carrier_production_slot() {
        let case = two_facility_ferry_input(0);
        let gun_at = |x: usize| {
            case.production_options
                .iter()
                .position(|o| {
                    o.purchase.facility.x == x && o.stats.unit_type == UnitType::Artillery
                })
                .unwrap()
        };
        let slot = |x: usize| ProductionSlot {
            facility: GridPosition { x, y: 0 },
            build_turn: 0,
        };
        let one_gun = SearchState::default()
            .with_affordable_purchase(&case, gun_at(0), slot(0))
            .expect("施設が2つあれば砲台と輸送車を同じ手番に作れる");
        assert_eq!(
            one_gun.used_slots.len(),
            2,
            "輸送車も同じ手番に施設を1つ使う"
        );
        assert!(
            one_gun
                .with_affordable_purchase(&case, gun_at(1), slot(1))
                .is_none(),
            "残りの施設は輸送車が使うので、同じ手番に2門目は作れない"
        );
        // 2施設に砲台2門という前の計画は、載せ直すと施設が足りず実行できない。
        let two_guns = [gun_at(0), gun_at(1)].map(|i| case.production_options[i].purchase);
        assert!(matches!(
            evaluate_fixed_package(&case, &two_guns),
            Err(FixedPackageError::ProductionSlotUnavailable)
        ));
    }

    #[test]
    fn spare_carrier_lets_a_gun_use_a_single_slot() {
        let case = two_facility_ferry_input(1);
        let gun = case
            .production_options
            .iter()
            .position(|o| o.purchase.facility.x == 0 && o.stats.unit_type == UnitType::Artillery)
            .unwrap();
        let tank = case
            .production_options
            .iter()
            .position(|o| o.purchase.facility.x == 1 && o.stats.unit_type == UnitType::MdTank)
            .unwrap();
        let state = SearchState::default()
            .with_affordable_purchase(&case, gun, case.production_options[gun].purchase.into())
            .unwrap();
        assert_eq!(state.used_slots.len(), 1, "空いた既存の輸送車で運べる");
        assert!(
            state
                .with_affordable_purchase(
                    &case,
                    tank,
                    case.production_options[tank].purchase.into()
                )
                .is_some(),
            "残りの施設で戦車を作れる"
        );
    }

    #[test]
    fn walking_units_are_unaffected_without_a_carrier_model() {
        let mut case = two_facility_ferry_input(0);
        case.artillery_carrier = None;
        let guns = case
            .production_options
            .iter()
            .filter(|o| o.stats.unit_type == UnitType::Artillery)
            .map(|o| o.purchase)
            .collect::<Vec<_>>();
        assert_eq!(
            slots_with_carriers(&case, &guns).map(|slots| slots.len()),
            Some(2),
            "輸送車を使わない経路（小規模マップ等）の施設計算は変えない"
        );
    }

    fn md_tank_clone(stats: &UnitStats) -> UnitStats {
        stats.clone()
    }

    #[test]
    fn artillery_without_actual_carrier_does_not_fire_infinitely() {
        let map = Map::new(10, 1, Terrain::Plains, GridTopology::Square);
        let mut raw_chart = DamageChart::new();
        raw_chart.insert_damage(UnitType::Artillery, UnitType::MdTank, 30);
        let chart = Arc::new(raw_chart);

        let mut input = input();
        input.map = Arc::new(map);
        input.damage_chart = chart;
        input.positional = true;
        let master = MasterDataRegistry::load().unwrap();
        // 前衛ユニット（壁役）として重戦車を配置
        let mut tank_z = master
            .create_unit_stats(&UnitName("重戦車".to_owned()))
            .unwrap();
        tank_z.max_ammo1 = 0; // 攻撃なし

        let carrier = master
            .create_unit_stats(&UnitName("補給輸送車".to_owned()))
            .unwrap();
        input.artillery_carrier = Some(carrier);
        input.owned_cities = Vec::new();

        // 実在する補給車はなく、平地に砲台（弾数2発）が1基ある
        let mut artillery = master
            .create_unit_stats(&UnitName("砲台".to_owned()))
            .unwrap();
        artillery.max_ammo1 = 2;
        artillery.max_ammo2 = 0;

        input.existing_units = vec![
            FriendlyPlanUnit {
                protection_completion_turn: None,
                stats: tank_z,
                position: GridPosition { x: 2, y: 0 },
                hp: 100,
                available_turn: 0,
                engageable_enemy_indices: vec![],
            },
            FriendlyPlanUnit {
                protection_completion_turn: None,
                stats: artillery.clone(),
                position: GridPosition { x: 0, y: 0 },
                hp: 100,
                available_turn: 0,
                engageable_enemy_indices: vec![0],
            },
        ];

        // 敵は射程内の (4, 0) にHP 100 の中戦車
        // 1発30ダメージなので撃破には4発必要。残弾2発では削りきれず40HP残るはず
        let mut md_tank = master
            .create_unit_stats(&UnitName("中戦車".to_owned()))
            .unwrap();
        md_tank.max_ammo1 = 0; // 反撃なし
        input.enemies = vec![EnemyPlanUnit {
            entity: Some(crate::components::entity_from_index(1)),
            stats: md_tank,
            position: GridPosition { x: 4, y: 0 },
            hp: 100,
            defense_bonus: 0,
            available_turn: 0,
        }];
        input.hard_deadline = Some(5);
        input.production_options = Vec::new();

        let catalog = SimulationCatalog::new(&input);
        let state = SearchState::default();
        let run = CombatRun::start(&catalog, &state);

        // 1. 実在補給車がない場合、friendly_stateのattacks_leftが架空のu32::MAXに化けてはならない
        assert_eq!(
            run.friendly_states[1].attacks_left, 2,
            "実在補給がない場合、砲台の残弾はスペック通りの有限弾数(2)であるべき"
        );

        // 2. 計画シミュレーションでも、4回撃って敵を撃破（残HP 0）する架空勝利になってはならず、
        // 2回射撃（31*2=62ダメージ）した時点で弾切れとなり残HP 38で止まるはず
        let plan = plan_force_package(&input).expect("計画シミュレーション");
        assert_eq!(
            plan.remaining_hp(),
            38,
            "実在補給がない砲台は残弾2発で弾切れし、HP100の敵を削りきれないはず"
        );
    }

    #[test]
    fn distant_carrier_or_city_does_not_infinite_resupply() {
        let map = Map::new(20, 1, Terrain::Plains, GridTopology::Square);
        let mut raw_chart = DamageChart::new();
        raw_chart.insert_damage(UnitType::Artillery, UnitType::MdTank, 30);
        let chart = Arc::new(raw_chart);

        let mut input = input();
        input.map = Arc::new(map);
        input.damage_chart = chart;
        input.positional = true;

        let master = MasterDataRegistry::load().unwrap();
        let carrier = master
            .create_unit_stats(&UnitName("補給輸送車".to_owned()))
            .unwrap();
        input.artillery_carrier = Some(carrier.clone());
        // 自軍都市が離れた位置に存在
        input.owned_cities = vec![GridPosition { x: 19, y: 0 }];

        let mut artillery = master
            .create_unit_stats(&UnitName("砲台".to_owned()))
            .unwrap();
        artillery.max_ammo1 = 2;
        artillery.max_ammo2 = 0;

        let mut tank_z = master
            .create_unit_stats(&UnitName("重戦車".to_owned()))
            .unwrap();
        tank_z.max_ammo1 = 0;

        // 盤面に補給車がいるが、はるか遠方 (18, 0) にいて交戦中の砲台 (0, 0) へ隣接・随伴できない
        input.existing_units = vec![
            FriendlyPlanUnit {
                protection_completion_turn: None,
                stats: tank_z,
                position: GridPosition { x: 2, y: 0 },
                hp: 100,
                available_turn: 0,
                engageable_enemy_indices: vec![],
            },
            FriendlyPlanUnit {
                protection_completion_turn: None,
                stats: artillery,
                position: GridPosition { x: 0, y: 0 },
                hp: 100,
                available_turn: 0,
                engageable_enemy_indices: vec![0],
            },
            FriendlyPlanUnit {
                protection_completion_turn: None,
                stats: carrier,
                position: GridPosition { x: 18, y: 0 },
                hp: 100,
                available_turn: 0,
                engageable_enemy_indices: vec![],
            },
        ];

        let mut md_tank = master
            .create_unit_stats(&UnitName("中戦車".to_owned()))
            .unwrap();
        md_tank.max_ammo1 = 0;
        input.enemies = vec![EnemyPlanUnit {
            entity: Some(crate::components::entity_from_index(1)),
            stats: md_tank,
            position: GridPosition { x: 4, y: 0 },
            hp: 100,
            defense_bonus: 0,
            available_turn: 0,
        }];
        input.hard_deadline = Some(5);
        input.production_options = Vec::new();

        let catalog = SimulationCatalog::new(&input);
        let state = SearchState::default();
        let run = CombatRun::start(&catalog, &state);

        // 遠方の車や都市があっても、砲台の残弾が架空にu32::MAXに化けてはならない
        assert_eq!(
            run.friendly_states[1].attacks_left, 2,
            "到達・随伴できない遠方の車や都市によって砲台残弾が無制限化されてはならない"
        );

        let plan = plan_force_package(&input).expect("計画シミュレーション");
        assert_eq!(
            plan.remaining_hp(),
            38,
            "遠方の車や都市による架空補給を排除し、現在の弾薬(2発)で弾切れするはず"
        );
    }

    #[test]
    fn single_carrier_with_multiple_guns_does_not_infinite_resupply() {
        let map = Map::new(10, 1, Terrain::Plains, GridTopology::Square);
        let mut raw_chart = DamageChart::new();
        raw_chart.insert_damage(UnitType::Artillery, UnitType::MdTank, 30);
        let chart = Arc::new(raw_chart);

        let mut input = input();
        input.map = Arc::new(map);
        input.damage_chart = chart;
        input.positional = true;

        let master = MasterDataRegistry::load().unwrap();
        let carrier = master
            .create_unit_stats(&UnitName("補給輸送車".to_owned()))
            .unwrap();
        input.artillery_carrier = Some(carrier.clone());

        let mut artillery1 = master
            .create_unit_stats(&UnitName("砲台".to_owned()))
            .unwrap();
        artillery1.max_ammo1 = 2;
        artillery1.max_ammo2 = 0;

        let mut artillery2 = artillery1.clone();
        artillery2.max_ammo1 = 1;

        let mut tank_z = master
            .create_unit_stats(&UnitName("重戦車".to_owned()))
            .unwrap();
        tank_z.max_ammo1 = 0;

        // 車1台に対して砲台が2基ある
        input.existing_units = vec![
            FriendlyPlanUnit {
                protection_completion_turn: None,
                stats: tank_z,
                position: GridPosition { x: 2, y: 0 },
                hp: 100,
                available_turn: 0,
                engageable_enemy_indices: vec![],
            },
            FriendlyPlanUnit {
                protection_completion_turn: None,
                stats: artillery1,
                position: GridPosition { x: 0, y: 0 },
                hp: 100,
                available_turn: 0,
                engageable_enemy_indices: vec![0],
            },
            FriendlyPlanUnit {
                protection_completion_turn: None,
                stats: artillery2,
                position: GridPosition { x: 1, y: 0 },
                hp: 100,
                available_turn: 0,
                engageable_enemy_indices: vec![0],
            },
            FriendlyPlanUnit {
                protection_completion_turn: None,
                stats: carrier,
                position: GridPosition { x: 0, y: 0 },
                hp: 100,
                available_turn: 0,
                engageable_enemy_indices: vec![],
            },
        ];

        let catalog = SimulationCatalog::new(&input);
        let state = SearchState::default();
        let run = CombatRun::start(&catalog, &state);

        // 複数砲台があっても各々の現在弾薬に制限される
        assert_eq!(
            run.friendly_states[1].attacks_left, 2,
            "砲台1は現在弾薬(2)に制限される"
        );
        assert_eq!(
            run.friendly_states[2].attacks_left, 1,
            "砲台2は現在弾薬(1)に制限される"
        );
    }

    #[test]
    fn actual_resupply_reflects_in_next_plan_input() {
        // 実補給の反映確認: ゲームシステムで実際に補給を受ければ、次回計画入力時に実残弾として反映される
        let map = Map::new(10, 1, Terrain::Plains, GridTopology::Square);
        let mut raw_chart = DamageChart::new();
        raw_chart.insert_damage(UnitType::Artillery, UnitType::MdTank, 30);
        let chart = Arc::new(raw_chart);

        let mut input = input();
        input.map = Arc::new(map);
        input.damage_chart = chart;
        input.positional = true;

        let master = MasterDataRegistry::load().unwrap();
        let mut artillery = master
            .create_unit_stats(&UnitName("砲台".to_owned()))
            .unwrap();

        // ターンN: 弾薬が1発に減っていた状態
        artillery.max_ammo1 = 1;
        input.existing_units = vec![FriendlyPlanUnit {
            protection_completion_turn: None,
            stats: artillery.clone(),
            position: GridPosition { x: 0, y: 0 },
            hp: 100,
            available_turn: 0,
            engageable_enemy_indices: vec![0],
        }];

        let catalog_before = SimulationCatalog::new(&input);
        assert_eq!(
            catalog_before.existing_units[0].attacks_left, 1,
            "補給前の計画では現在残弾1として評価される"
        );

        // ゲーム内で実補給が行われ、弾薬が5発に回復した状態の次回ターン入力 (ターンN+1)
        artillery.max_ammo1 = 5;
        input.existing_units[0].stats = artillery;

        let catalog_after = SimulationCatalog::new(&input);
        assert_eq!(
            catalog_after.existing_units[0].attacks_left, 5,
            "実補給を受けた次回手番の計画では回復した実残弾5として自然に評価される"
        );
    }
}

// 小規模マップ戦略など拡張経路の実装。main互換経路と本文が異なる関数と拡張専用の項目を置く。
mod combat_capture_simulation;
mod exact_property_control;
mod facility_assignment;
mod force_package;
mod frontier;
mod model;
mod opening_package;
mod plan_ranking;
mod role_multiset;
mod search_diagnostics;
pub(crate) use model::OpeningProductionPolicy;
pub(crate) use model::PlannedCapturePurchase;
pub(crate) use model::PlannedCombatPurchase;
pub(crate) use model::ProductionAttackProjection;
use model::SimCaptureContract;
#[cfg(test)]
#[path = "rolling_plan/tests.rs"]
mod small_map_tests;
