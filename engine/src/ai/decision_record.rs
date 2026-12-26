//! V4 がどの判断で手を決めたかの記録（助言の理由に使う）。
//!
//! 呼び出し側が [`capture`] で AI の 1 手を包むと、手を決めた層（[`DecisionLayer`]）と、
//! 戦術が選んだ手の優先度・点数（[`TacticsChoice`]）が返る。`capture` の外では何も書かない。
//! 記録は呼び出し元の thread だけに持つ。AI の候補・順位・score は変えない。

use crate::ai::comparison::{Comparison, Need};
use crate::ai::tactics::scoring::ActionPriority;
use bevy_ecs::prelude::*;
use serde::Serialize;
use std::cell::{Cell, RefCell};

/// 手を決めた判断の層。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionLayer {
    ArtilleryDuel,
    EarlyRelief,
    Naval,
    PortRelief,
    FormingCapture,
    IndirectFirst,
    Ferry,
    GunSiteBlocker,
    GunGuard,
    GunScreen,
    FieldResupply,
    SupplyStandby,
    CarrierDrop,
    Sealift,
    TransportStep,
    Tactics,
    Reassigned,
    LateRelief,
    FinalFerry,
    KeepReturn,
    NavalAfter,
    SingleBridge,
    SureKillFinish,
    ClearBlockers,
    CapturePlan,
    AirCorridor,
    Softening,
    SureKill,
    LineEntry,
    HomeDefense,
    SquadAction,
    LineHolder,
    Production,
    EndTurn,
    LandingInstead,
    GroundRefuel,
}

impl DecisionLayer {
    /// 全ての層。
    pub const ALL: [DecisionLayer; 36] = [
        Self::ArtilleryDuel,
        Self::EarlyRelief,
        Self::Naval,
        Self::PortRelief,
        Self::FormingCapture,
        Self::IndirectFirst,
        Self::Ferry,
        Self::GunSiteBlocker,
        Self::GunGuard,
        Self::GunScreen,
        Self::FieldResupply,
        Self::SupplyStandby,
        Self::CarrierDrop,
        Self::Sealift,
        Self::TransportStep,
        Self::Tactics,
        Self::Reassigned,
        Self::LateRelief,
        Self::FinalFerry,
        Self::KeepReturn,
        Self::NavalAfter,
        Self::SingleBridge,
        Self::SureKillFinish,
        Self::ClearBlockers,
        Self::CapturePlan,
        Self::AirCorridor,
        Self::Softening,
        Self::SureKill,
        Self::LineEntry,
        Self::HomeDefense,
        Self::SquadAction,
        Self::LineHolder,
        Self::Production,
        Self::EndTurn,
        Self::LandingInstead,
        Self::GroundRefuel,
    ];

    /// 診断ログに出す名前。
    pub fn log_name(self) -> &'static str {
        match self {
            Self::ArtilleryDuel => "artillery_duel",
            Self::EarlyRelief => "early_relief",
            Self::Naval => "naval",
            Self::PortRelief => "port_relief",
            Self::FormingCapture => "forming_capture",
            Self::IndirectFirst => "indirect_first",
            Self::Ferry => "ferry",
            Self::GunSiteBlocker => "gun_site_blocker",
            Self::GunGuard => "gun_guard",
            Self::GunScreen => "gun_screen",
            Self::FieldResupply => "field_resupply",
            Self::SupplyStandby => "supply_standby",
            Self::CarrierDrop => "carrier_drop",
            Self::Sealift => "sealift",
            Self::TransportStep => "transport_step",
            Self::Tactics => "normal",
            Self::Reassigned => "reassigned",
            Self::LateRelief => "late_relief",
            Self::FinalFerry => "final_ferry",
            Self::KeepReturn => "keep_return",
            Self::NavalAfter => "naval_after",
            Self::SingleBridge => "single_bridge",
            Self::SureKillFinish => "sure_kill_finish",
            Self::ClearBlockers => "clear_blockers",
            Self::CapturePlan => "capture_plan",
            Self::AirCorridor => "air_corridor",
            Self::Softening => "softening",
            Self::SureKill => "sure_kill",
            Self::LineEntry => "line_entry",
            Self::HomeDefense => "home_defense",
            Self::SquadAction => "squad_v4",
            Self::LineHolder => "holder",
            Self::Production => "production",
            Self::EndTurn => "end_turn",
            Self::LandingInstead => "landing_instead",
            Self::GroundRefuel => "ground_refuel",
        }
    }

    /// 利用者に示す説明。
    pub fn description(self) -> &'static str {
        match self {
            Self::ArtilleryDuel => "対岸の敵と撃ち合うため、間接部隊の射撃と位置取りを優先しました",
            Self::EarlyRelief => "生産施設をふさいでいるので、場所を空けます",
            Self::Naval => "戦艦は動くと撃てないので、射撃と位置取りを先に決めました",
            Self::PortRelief => "港や空港をふさいでいるので、場所を空けます",
            Self::FormingCapture => "乗船を待つ間に、足元の拠点を占領します",
            Self::IndirectFirst => {
                "間接攻撃は反撃を受けません。先に削ると、後の直接攻撃が受ける反撃も小さくなります"
            }
            Self::Ferry => "砲台を、撃てる位置へ運びます",
            Self::GunSiteBlocker => "砲台を置く場所を空けます",
            Self::GunGuard => "敵が砲台の隣へ入れないように、マスをふさぎます",
            Self::GunScreen => "砲台の予定地の前に、守りの部隊を送ります",
            Self::FieldResupply => "消耗した味方へ補給に向かいます",
            Self::SupplyStandby => "安全な所から補給するか、補給の要る味方の近くで待ちます",
            Self::CarrierDrop => "運んできた歩兵を、拠点の近くで降ろします",
            Self::Sealift => "離れた陸地の部隊を、船やヘリで運びます",
            Self::TransportStep => "輸送の予定を 1 つ進めます",
            Self::Tactics => "いまの盤面で、いちばん効果が高い手です",
            Self::Reassigned => "手の空いた部隊を、次の目的へ向かわせます",
            Self::LateRelief => "前へ進めなかったので、生産施設の場所を空けます",
            Self::FinalFerry => "味方が場所を空けるのを待ってから、砲台の輸送を決めました",
            Self::KeepReturn => "燃料が切れる前に帰れるよう、航空機を空港か帰れる所へ動かします",
            Self::NavalAfter => "ほかの部隊が動いた後に残った敵を、戦艦で撃ちます",
            Self::SingleBridge => {
                "橋が 1 本しかないので、橋の突破と、敵の生産施設の封鎖を軸にした専用の戦術で決めました"
            }
            Self::SureKillFinish => "前の攻撃で削った敵に、とどめを刺します",
            Self::ClearBlockers => "守るべき線に入り込んだ敵を、先に倒します",
            Self::CapturePlan => "占領と守りを、歩兵に割り当てた結果です",
            Self::AirCorridor => "航空部隊の通り道をふさぐ敵を、先に倒します",
            Self::Softening => "味方がとどめを刺せるように、先に削ります",
            Self::SureKill => "乱数が最小でも倒しきれる攻撃です",
            Self::LineEntry => "守る線のマスに入ります",
            Self::HomeDefense => "本拠に近づく敵に備えます",
            Self::SquadAction => "分隊の任務に沿った手です",
            Self::LineHolder => "守る線の部隊を、最後に動かしました",
            Self::Production => "生産の計画に沿った購入です",
            Self::EndTurn => "動かす部隊も、作る部隊も残っていません",
            Self::LandingInstead => "このまま待つと空港へ帰れなくなるので、今のうちに着陸します",
            Self::GroundRefuel => "燃料を補給するため、拠点へ向かいます",
        }
    }
}

impl DecisionLayer {
    /// 候補を比べて手を決め、比べた値（[`Comparison`]）を残す層か。
    pub(crate) fn keeps_comparison(self) -> bool {
        matches!(
            self,
            Self::Tactics
                | Self::Reassigned
                | Self::SquadAction
                | Self::IndirectFirst
                | Self::Softening
                | Self::SureKill
                | Self::SureKillFinish
                | Self::CapturePlan
                | Self::LineEntry
                | Self::Production
        )
    }
}

impl ActionPriority {
    /// 利用者に示す説明。通常の位置取りや攻撃（`Normal`）には、層の説明以上の理由がない。
    pub(crate) fn description(self) -> Option<&'static str> {
        Some(match self {
            Self::Normal => return None,
            Self::SupportAdvance => "前衛が開いた後ろの射撃位置へ、間接部隊を進めます",
            Self::RouteAdvance => "首都への進軍路に沿って前進します",
            Self::CaptureAdvance => "担当の拠点へ近づきます",
            Self::StrategicTargetFallback => "作戦に必要な攻撃です。ほかに有利な標的はありません",
            Self::TacticalMerge => "傷ついた部隊どうしを合流させ、戦力を立て直します",
            Self::FavorableLocalTarget => "近くにいる、相性のよい敵を攻撃します",
            Self::FavorableStrategicTarget => "作戦の標的で、相性もよい敵を攻撃します",
            Self::AssaultStrike => "突破する相手への直接攻撃です",
            Self::AssaultSupportFire => "突破する相手を先に削り、進む道を開きます",
            Self::EnemyProductionBlockade => "敵の生産施設に入り、補充を止めます",
            Self::CaptureExecution => "担当の拠点を占領します",
            Self::ProductionSiteRelief => "埋まった生産施設の場所を、1 つ空けます",
        })
    }
}

/// 戦術が選んだ手の評価。
#[derive(Clone, Copy, Debug)]
pub(crate) struct TacticsChoice {
    pub priority: ActionPriority,
    pub score: i32,
}

/// 1 手の判断の記録。
#[derive(Clone, Debug, Default)]
pub(crate) struct DecisionRecord {
    pub layer: Option<DecisionLayer>,
    pub tactics: Option<TacticsChoice>,
    /// 部隊の手を選ぶときに比べた候補。候補を比べない層の手にはない
    pub comparison: Option<Comparison>,
    /// この間に計画した購入の比較。購入は手番の最初にまとめて計画するので、
    /// この手で出さなかった購入の分も含む
    pub purchases: Vec<Comparison>,
}

/// 記録中の内容。どちらも部隊ごとに照合できるように、対象の部隊を持つ。
#[derive(Default)]
struct Pending {
    /// 生産と手番終了は、対象の部隊がない。
    layer: Option<(Option<Entity>, DecisionLayer)>,
    tactics: Option<(Entity, TacticsChoice)>,
    comparisons: Vec<(Entity, Comparison)>,
    purchases: Vec<Comparison>,
}

thread_local! {
    /// [`capture`] の中だけ `Some`。
    static PENDING: RefCell<Option<Pending>> = const { RefCell::new(None) };
}

/// `run` の中で AI が決めた手の記録を、戻り値と一緒に返す。
/// 入れ子にした場合、内側で決めた手は内側の記録にだけ入る。
pub(crate) fn capture<T>(run: impl FnOnce() -> T) -> (T, DecisionRecord) {
    /// 外側の記録へ戻す。`run` が panic しても戻るように、drop で行う。
    struct Restore(Option<Pending>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PENDING.set(self.0.take());
        }
    }

    let _restore = Restore(PENDING.replace(Some(Pending::default())));
    let value = run();
    let pending = PENDING.take().unwrap_or_default();
    let (entity, layer) = pending.layer.unzip();
    // 点数は、手を決めた部隊のものだけを返す
    let tactics = pending
        .tactics
        .filter(|(chosen, _)| entity == Some(Some(*chosen)))
        .map(|(_, choice)| choice);
    let comparison = pending
        .comparisons
        .into_iter()
        .rfind(|(chosen, _)| entity == Some(Some(*chosen)))
        .map(|(_, comparison)| comparison)
        .filter(|_| layer.is_some_and(DecisionLayer::keeps_comparison));
    let record = DecisionRecord {
        layer,
        tactics,
        comparison,
        purchases: pending.purchases,
    };
    (value, record)
}

/// 記録中の内容があれば書き換える。
fn update(write: impl FnOnce(&mut Pending)) {
    PENDING.with_borrow_mut(|pending| {
        if let Some(pending) = pending {
            write(pending);
        }
    });
}

/// `entity` の手を決めた層を記録する。
/// 通常の戦術（[`DecisionLayer::Tactics`]）は、同じ部隊に先に記録した詳しい層を上書きしない。
pub(crate) fn note_layer(entity: Entity, layer: DecisionLayer) {
    update(|pending| {
        let has_own_layer = matches!(pending.layer, Some((Some(noted), _)) if noted == entity);
        if layer != DecisionLayer::Tactics || !has_own_layer {
            pending.layer = Some((Some(entity), layer));
        }
    });
}

/// 部隊を持たない手（生産・手番終了）の層を記録する。
pub(crate) fn note_global_layer(layer: DecisionLayer) {
    update(|pending| pending.layer = Some((None, layer)));
}

/// 発行の直前に命令が差し替わった手の層を記録する。元の手の層・優先度・点数は、
/// 実際の手の理由ではないので捨てる。
/// 診断ログの層は差し替え前の名前のままにする（実装前とログを比べられるように、
/// [`crate::ai::runtime::action_log`] は通さない）。
pub(crate) fn note_replacement(entity: Entity, layer: DecisionLayer) {
    update(|pending| {
        pending.layer = Some((Some(entity), layer));
        pending.tactics = None;
        pending.comparisons.retain(|(noted, _)| *noted != entity);
    });
}

/// 戦術が選んだ手の優先度と点数を記録する。
pub(crate) fn note_tactics(entity: Entity, priority: ActionPriority, score: i32) {
    update(|pending| pending.tactics = Some((entity, TacticsChoice { priority, score })));
}

/// `entity` の手を選ぶときに比べた候補を記録する。
pub(crate) fn note_comparison(entity: Entity, comparison: impl FnOnce() -> Comparison) {
    if recording() {
        // 作る途中でも `recording` を呼べるように、書き込む前に作る
        let comparison = comparison();
        update(|pending| pending.comparisons.push((entity, comparison)));
    }
}

/// 最後に記録した `entity` の比較に、手を替えた後段の規則を添える。
pub(crate) fn note_rule(entity: Entity, rule: &'static str) {
    update(|pending| {
        let last = pending.comparisons.iter_mut().rfind(|(e, _)| *e == entity);
        if let Some((_, comparison)) = last {
            comparison.rule = Some(rule);
        }
    });
}

/// 購入を計画したときに比べた候補を記録する。
pub(crate) fn note_purchase(comparison: impl FnOnce() -> Option<Comparison>) {
    if recording() {
        let comparison = comparison();
        update(|pending| pending.purchases.extend(comparison));
    }
}

/// 最後に記録した購入の比較に、埋める役割の不足を添える。
pub(crate) fn note_need(need: impl FnOnce() -> Need) {
    update(|pending| {
        if let Some(comparison) = pending.purchases.last_mut() {
            comparison.need = Some(need());
        }
    });
}

/// 発行せずに保留した手の記録を捨てる。同じ部隊が後で別の層から動く場合に、持ち越さない。
pub(crate) fn discard(entity: Entity) {
    update(|pending| {
        if matches!(pending.layer, Some((Some(noted), _)) if noted == entity) {
            pending.layer = None;
        }
        if matches!(pending.tactics, Some((noted, _)) if noted == entity) {
            pending.tactics = None;
        }
        pending.comparisons.retain(|(noted, _)| *noted != entity);
    });
}

thread_local! {
    /// [`with_runners_up`] の中だけ true。
    static KEEPS_RUNNERS_UP: Cell<bool> = const { Cell::new(false) };
}

/// `run` の中で戦術が評価した部隊ごとに、上位の手を残させる（助言の候補一覧に使う）。
/// 外では最良の手だけを残し、次点の命令は作らない。
pub(crate) fn with_runners_up<T>(run: impl FnOnce() -> T) -> T {
    /// `run` が panic しても戻るように、drop で戻す。
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            KEEPS_RUNNERS_UP.set(self.0);
        }
    }

    let _restore = Restore(KEEPS_RUNNERS_UP.replace(true));
    run()
}

/// 部隊ごとの上位の手と、点数の内訳を残すか。
pub(crate) fn keeps_runners_up() -> bool {
    KEEPS_RUNNERS_UP.get() || recording()
}

/// 記録中か。重い記録（割り当ての解き直しなど）を、記録中だけ行うために使う。
pub(crate) fn recording() -> bool {
    PENDING.with_borrow(Option::is_some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::ai_version::{AiVersion, PlayerAiSettings};
    use crate::ai::comparison::Subject;
    use crate::ai::execute_ai_turn;
    use crate::components::PlayerId;
    use crate::resources::master_data::MasterDataRegistry;
    use crate::resources::{GameRng, GridTopology, MatchState, Players};

    /// 1ターン内で許容する手数の上限（無限ループ検出用）。
    const MAX_STEPS_PER_TURN: usize = 400;

    fn v4_game(map_name: &str) -> (World, Schedule) {
        let registry = MasterDataRegistry::load().unwrap();
        let (mut world, schedule) = crate::setup::initialize_world_from_master_data_with_topology(
            &registry,
            map_name,
            GridTopology::Hex,
        )
        .unwrap();
        world.insert_resource(GameRng::new(1));
        let mut settings = PlayerAiSettings::default();
        settings.set_version(PlayerId(1), AiVersion::V4);
        settings.set_version(PlayerId(2), AiVersion::V4);
        world.insert_resource(settings);
        (world, schedule)
    }

    /// 指定ターンまで V4 同士で打ち、毎手の記録を返す。全手に層があることも確かめる。
    fn record_game(map_name: &str, turns: u32) -> Vec<DecisionRecord> {
        let (mut world, mut schedule) = v4_game(map_name);
        let mut records = Vec::new();
        let mut steps = 0;
        let mut last_turn = 0;
        loop {
            let state = world.resource::<MatchState>();
            let turn = state.current_turn_number.0;
            let index = state.active_player_index.0;
            if state.game_over.is_some() || turn > turns {
                return records;
            }
            if turn != last_turn {
                (last_turn, steps) = (turn, 0);
            }
            steps += 1;
            assert!(steps < MAX_STEPS_PER_TURN, "T{turn} が手数の上限を超過");
            let active = world.resource::<Players>().0[index].id;
            let (action, record) = capture(|| execute_ai_turn(&mut world, active));
            assert!(record.layer.is_some(), "{map_name} T{turn} {action:?}");
            if action.is_none() {
                assert_eq!(record.layer, Some(DecisionLayer::EndTurn));
            }
            records.push(record);
            schedule.run(&mut world);
        }
    }

    #[test]
    fn every_layer_has_a_description_and_a_unique_log_name() {
        let mut names = std::collections::BTreeSet::new();
        for layer in DecisionLayer::ALL {
            assert!(!layer.description().is_empty(), "{layer:?}");
            assert!(names.insert(layer.log_name()), "{layer:?}");
        }
    }

    #[test]
    fn every_v4_decision_is_recorded_with_its_layer() {
        // 小規模マップの戦術が選んだ手には、優先度と点数も残る
        let small = record_game("map_1", 5);
        assert!(small.iter().any(|record| record.tactics.is_some()));
        record_game("map_6", 2);
    }

    #[test]
    fn single_bridge_decisions_are_recorded() {
        let records = record_game("map_5", 3);
        assert!(
            records
                .iter()
                .any(|record| record.layer == Some(DecisionLayer::SingleBridge))
        );
    }

    #[test]
    fn nothing_is_recorded_outside_capture() {
        let (mut world, _) = v4_game("map_1");
        execute_ai_turn(&mut world, PlayerId(1));
        // `capture` は開始時に記録を新しくするので、外で書いていないことは中身で直接確かめる
        assert!(!recording());
        let ((), record) = capture(|| ());
        assert_eq!(record.layer, None);
        assert!(record.tactics.is_none());
    }

    #[test]
    fn every_priority_except_normal_has_a_description() {
        assert_eq!(ActionPriority::Normal.description(), None);
        assert!(
            ActionPriority::RouteAdvance
                .description()
                .is_some_and(|text| !text.is_empty())
        );
    }

    fn units() -> (Entity, Entity) {
        let mut world = World::new();
        (world.spawn_empty().id(), world.spawn_empty().id())
    }

    #[test]
    fn traced_layer_wins_over_later_tactics_of_the_same_unit_only() {
        let (first, second) = units();
        let ((), record) = capture(|| {
            note_tactics(first, ActionPriority::RouteAdvance, 10);
            note_layer(first, DecisionLayer::CapturePlan);
            note_layer(first, DecisionLayer::Tactics);
        });
        assert_eq!(record.layer, Some(DecisionLayer::CapturePlan));
        let choice = record.tactics.unwrap();
        assert_eq!(
            (choice.priority, choice.score),
            (ActionPriority::RouteAdvance, 10)
        );
        // 別の部隊の手には、前の部隊の層を付けない
        let ((), record) = capture(|| {
            note_tactics(first, ActionPriority::RouteAdvance, 10);
            note_layer(first, DecisionLayer::CapturePlan);
            note_layer(second, DecisionLayer::Tactics);
        });
        assert_eq!(record.layer, Some(DecisionLayer::Tactics));
        assert!(record.tactics.is_none());
        // 通常の戦術以外の後からの記録は上書きする
        let ((), record) = capture(|| {
            note_layer(first, DecisionLayer::SquadAction);
            note_layer(first, DecisionLayer::Reassigned);
        });
        assert_eq!(record.layer, Some(DecisionLayer::Reassigned));
    }

    #[test]
    fn discarded_unit_leaves_no_record() {
        let (first, second) = units();
        let ((), record) = capture(|| {
            note_tactics(first, ActionPriority::RouteAdvance, 10);
            note_layer(first, DecisionLayer::CapturePlan);
            discard(first);
            // 保留した部隊が後で別の層から動く場合、前の点数は付かない
            note_layer(first, DecisionLayer::KeepReturn);
        });
        assert_eq!(record.layer, Some(DecisionLayer::KeepReturn));
        assert!(record.tactics.is_none());
        let ((), record) = capture(|| {
            note_layer(second, DecisionLayer::CapturePlan);
            discard(first);
        });
        assert_eq!(record.layer, Some(DecisionLayer::CapturePlan));
    }

    fn compared(entity: Entity) -> Comparison {
        let target_pos = crate::components::GridPosition { x: 0, y: 0 };
        let command = crate::ai::command::AiCommand::Wait { target_pos };
        Comparison::ruled(Subject::Unit(entity, command), "規則")
    }

    /// 比較を返すのは、手を決めた部隊のもので、候補を比べる層のときだけ。
    #[test]
    fn only_comparing_layers_return_a_comparison() {
        let (first, second) = units();
        let record_of = |decided: Entity, layer: DecisionLayer| {
            capture(|| {
                note_comparison(first, || compared(first));
                note_layer(decided, layer);
            })
            .1
        };
        let comparison = record_of(first, DecisionLayer::Tactics).comparison;
        assert_eq!(comparison, Some(compared(first)));
        assert_eq!(record_of(first, DecisionLayer::Naval).comparison, None);
        assert_eq!(record_of(second, DecisionLayer::Tactics).comparison, None);
        note_comparison(first, || panic!("記録中でないのに比較を作った"));
        note_purchase(|| panic!("記録中でないのに購入の比較を作った"));
    }

    #[test]
    fn a_replaced_move_loses_its_comparison() {
        let (first, _) = units();
        let ((), record) = capture(|| {
            note_comparison(first, || compared(first));
            note_layer(first, DecisionLayer::Tactics);
            note_replacement(first, DecisionLayer::LandingInstead);
            // 差し替えた後に、同じ部隊が候補を比べる層で動いたことにしても戻らない
            note_layer(first, DecisionLayer::Reassigned);
        });
        assert_eq!(record.comparison, None);
        let ((), record) = capture(|| {
            note_comparison(first, || compared(first));
            discard(first);
            note_layer(first, DecisionLayer::Tactics);
        });
        assert_eq!(record.comparison, None);
    }

    #[test]
    fn capture_leaves_no_state_after_nesting_or_panic() {
        let (first, second) = units();
        let (inner, outer) = capture(|| {
            note_layer(first, DecisionLayer::Naval);
            capture(|| note_layer(second, DecisionLayer::Ferry)).1
        });
        assert_eq!(inner.layer, Some(DecisionLayer::Ferry));
        assert_eq!(outer.layer, Some(DecisionLayer::Naval));
        let panicked = std::panic::catch_unwind(|| capture(|| panic!("中断")));
        assert!(panicked.is_err());
        assert!(!recording());
    }
}
