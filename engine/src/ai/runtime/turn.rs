//! V2〜V4の手番進行。
//!
//! 1回の呼び出しで命令を1件だけ発行し、発行できる命令が尽きたら手番を終える。
//! 段階は次の順で、最初に命令を出せた段階で返る。
//!
//! 1. 計画済みの生産命令の続き
//! 2. （手番の最初だけ）Squad編成と目標探索
//! 3. 生産施設上でFormingする作戦unitの退避
//! 4. 輸送Squadの1手
//! 5. 通常行動（戦術による最良の1手）
//! 6. （V4）Squadを失ったunitを再接続した後の通常行動
//! 7. （V4）通常行動で進めなかった作戦unitの生産施設からの退避
//! 8. 生産
//! 9. 手番終了（遊兵の計上と次フェーズの要求）
//!
//! 版・経路で異なるのは、通常行動を選ぶ戦術（[`TurnTactics`]）と、3の退避の対象だけである。

use crate::ai::code_path::{self, CodePath};
use crate::ai::command::AiCommand;
use crate::ai::context::tactical::transport_has_other_actionable_cargo;
use crate::ai::decision_record::{self, DecisionLayer};
use crate::ai::runtime::issue::execute_ai_command;
use crate::ai::runtime::production_queue::AiProductionCommandQueue;
use crate::ai::runtime::production_queue::AiProductionCooldown;
use crate::ai::runtime::production_queue::issue_production_command;
use crate::ai::runtime::production_queue::take_next_queued_production_command;
use crate::ai::runtime::state::AiActionCooldown;
use crate::ai::runtime::state::AiTurnProgress;
use crate::ai::tactics::relief::{
    decide_early_campaign_site_relief, decide_forming_campaign_site_relief,
};
use crate::ai::tactics::scoring::RankedCommand;
use crate::ai::tactics::small_map::squad_executor::decide_squad_action_v4_ranked;
use crate::ai::tactics::v2::decide_action as decide_ai_action_v2;
use crate::ai::tactics::v2::decide_action_ranked as decide_ai_action_v2_ranked;
use crate::ai::v4::air_return::keep_return::{self, Review};
use crate::ai::v4::artillery_duel::DuelDecision;
use crate::ai::v4::ground_refuel::execution::CommandSource;
use crate::ai::v4::maritime::NavalDecision;
use crate::ai::v4::maritime::foot_pass_roles::Purchase;
use crate::components::EntityId;

use crate::ai::squad::{MissionPhase, MissionType, SquadManager, TransportPhase};
use crate::collections::HashSet;
use crate::components::{GridPosition, PlayerId};
use bevy_ecs::prelude::*;

/// 通常行動を選ぶ戦術。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TurnTactics {
    /// V2/V3と通常経路のV4: 全unitを横断して最良の1手を選ぶ。
    Standard,
    /// 小規模マップのV4: 本拠防衛を先に判定し、SquadごとにDAG・占領契約に沿って1手を選ぶ。
    SmallMapSquads,
}

/// 1回の手番進行で共有する事実。
struct TurnStep {
    player_id: PlayerId,
    turn: u32,
    /// この手番に行動済みのEntity。
    acted: HashSet<Entity>,
    uses_v3_tactics: bool,
    is_v4: bool,
    tactics: TurnTactics,
}

impl TurnStep {
    fn begin(world: &World, player_id: PlayerId, path: CodePath) -> Self {
        let ai_version = crate::ai::resolve_player_ai_version(world, player_id);
        Self {
            player_id,
            turn: world
                .get_resource::<crate::resources::MatchState>()
                .map_or(0, |state| state.current_turn_number.0),
            acted: world
                .get_resource::<AiActionCooldown>()
                .map(|cooldown| cooldown.0.clone())
                .unwrap_or_default(),
            uses_v3_tactics: ai_version.uses_v3_tactics(),
            is_v4: ai_version == crate::ai::ai_version::AiVersion::V4,
            tactics: if path == CodePath::Extended {
                TurnTactics::SmallMapSquads
            } else {
                TurnTactics::Standard
            },
        }
    }

    /// 通常行動の前に、実行中のAttack/Capture任務まで生産施設から退避させるか。
    /// 小規模マップでは、工場から届く敵への合法な初撃を退避Waitが横取りしないよう、
    /// 前段ではForming中の輸送役・護衛待ち占領役だけを動かす。
    fn early_relief_includes_active_missions(&self) -> bool {
        self.is_v4 && self.tactics == TurnTactics::Standard
    }
}

/// V2〜V4のAIの手番を1命令だけ進める。命令を出したらその内容、手番を終えたらNone。
pub(crate) fn execute_turn_step(world: &mut World, player_id: PlayerId) -> Option<String> {
    // 手番の入口で実装経路を確定する。小規模マップのV4だけが拡張経路を使う。
    let path = code_path::for_player(world, player_id);
    let _code_path = code_path::enter(path);
    let mut step = TurnStep::begin(world, player_id, path);
    // 空港が空くのを待つ航空機は、手番の最後（`keep_return::release`）まで動かさない（V4）。
    if step.is_v4 {
        step.acted
            .extend(keep_return::held(world, player_id, step.turn));
    }
    // 診断（`OPENWARS_GUN_TURN_DIAG`、既定では無効）: 手番の初めの砲台の状態を記録する
    if step.is_v4 {
        crate::ai::v4::gun_turn_diag::begin(world, player_id);
    }
    // 診断（`OPENWARS_TRACE_FIELD_RESUPPLY`、既定では無効）: 手番開始時の部隊の補給状態を出す。
    if step.is_v4 && step.tactics == TurnTactics::Standard {
        crate::ai::v4::field_resupply::trace::turn_start(world, player_id);
    }
    // 影実行（`OPENWARS_TRACE_GROUND_REFUEL=1`、既定では無効）: 補給処理後の対象地上部隊を記録する。
    if step.is_v4 {
        crate::ai::v4::air_return::shadow::trace_start(world, player_id);
        crate::ai::v4::ground_refuel::shadow::observe_turn_start(world, player_id);
    }

    if has_queued_production(world, &step)
        && let Some(command) = take_next_queued_production_command(world, player_id, step.turn)
    {
        return issue_production_command(world, command);
    }
    // 地形だけで決まる行き止まりの入口（首都の組が変わったときだけ求め直す）
    crate::ai::dead_end_passage::refresh(world, player_id);
    if step.acted.is_empty() {
        crate::ai::dead_end_passage::trace_turn_start(world, player_id, step.turn);
    }
    prepare_squads(world, &step);
    // 対岸へ渡る手段が無く撃ち合いだけで決着する盤面では、間接部隊の射撃と位置取りを専用の判断で
    // 決める（V4）。進軍や退避を前提にした後の段には、間接部隊を渡さない。
    if step.is_v4 {
        match crate::ai::v4::artillery_duel::decide_action(world, player_id, &step.acted) {
            DuelDecision::Act(entity, command) => {
                super::action_log::note_layer(entity, DecisionLayer::ArtilleryDuel);
                return Some(issue_unit_command(world, entity, command));
            }
            DuelDecision::Hold(guns) => step.acted.extend(guns),
        }
    }
    crate::ai::wait_probe::stage(world, "early_production_relief");
    // 未完成の島嶼輸送パッケージが生産施設上でFormingすると、不足している次の
    // 輸送役を自分で生産不能にする。任務所属は維持したまま隣接待機地へ一歩だけ退避する。
    // 運ぶ砲台は燃料1で、工場から1歩どかすと輸送車へ乗れなくなる。隣で待つ補給輸送車も
    // どかすと乗り込みが遅れる。どちらも退避の対象から外す。
    let relief_skip = relief_skip_entities(world, &step);
    let is_small_single_bridge = step.is_v4
        && step.tactics == TurnTactics::SmallMapSquads
        && crate::ai::v4::single_bridge::SingleBridgeFront::observe_world(world, player_id)
            .is_some();
    if step.uses_v3_tactics
        && !is_small_single_bridge
        && let Some((entity, command)) = decide_early_campaign_site_relief(
            world,
            player_id,
            &relief_skip,
            step.early_relief_includes_active_missions(),
        )
    {
        super::action_log::note_layer(entity, DecisionLayer::EarlyRelief);
        return Some(issue_unit_command(world, entity, command));
    }
    // 戦艦は移動した手番に撃てないため、汎用の戦術評価より先に射撃・位置取りを決める。
    // 他unitの攻撃より先に撃つことで、後続の直接攻撃が撃破を取りやすくなる。
    // 他の部隊で倒しきれる敵の歩兵しか狙えない戦艦は、他の部隊が動き終わるまで待たせる。
    let mut held_ships = HashSet::default();
    if step.is_v4 {
        match crate::ai::v4::maritime::decide_naval_first(world, player_id, &step.acted) {
            NavalDecision::Act(entity, command) => {
                super::action_log::note_layer(entity, DecisionLayer::Naval);
                return Some(issue_unit_command(world, entity, command));
            }
            NavalDecision::Hold(held) => held_ships = held,
        }
        // 待たせている戦艦は、後の段（通常の戦術など）に渡さない。
        step.acted.extend(held_ships.iter().copied());
    }
    // 港・空港に居座る地上部隊を退かせ、艦船・航空機の生産枠を空ける（V4）。
    if step.is_v4
        && let Some((entity, command)) =
            crate::ai::v4::maritime::decide_port_relief(world, player_id, &step.acted)
    {
        super::action_log::note_layer(entity, DecisionLayer::PortRelief);
        return Some(issue_unit_command(world, entity, command));
    }
    // 乗船待ちの占領役は通常行動から外れるため、足元の未所有拠点はここで占領させる（V4）。
    if step.is_v4
        && let Some((entity, command)) =
            crate::ai::v4::forming_capture::decide_forming_capture(world, player_id, &step.acted)
    {
        super::action_log::note_layer(entity, DecisionLayer::FormingCapture);
        return Some(issue_unit_command(world, entity, command));
    }
    // 間接部隊（砲台・重自走砲・ロケット砲）がその場から撃つ1発を、運搬や直接攻撃より先に決める
    // （V4）。間接攻撃には反撃がなく、先に削れば後の直接攻撃が受ける
    // 反撃も小さくなる。標的は、後の直接攻撃で倒しやすくなる分も含めた1発の価値で選ぶ。
    // 運搬が範囲の外として運び直す砲台と、補給を受けられる間接部隊（補給が先）は撃たせない。
    if step.is_v4
        && step.tactics == TurnTactics::Standard
        && let Some((entity, command)) = decide_indirect_first(world, &step)
    {
        crate::ai::v4::gun_turn_diag::record(world, entity, "indirect_first", &command);
        super::action_log::note_layer(entity, DecisionLayer::IndirectFirst);
        return Some(issue_unit_command(world, entity, command));
    }
    // 補給輸送車が砲台を撃てる位置へ運び、撃つ敵が居なくなれば積み直して前へ運ぶ（V4）。
    if step.is_v4
        && step.tactics == TurnTactics::Standard
        && let Some((entity, command)) =
            crate::ai::v4::artillery_ferry::decide_artillery_ferry(world, player_id, &step.acted)
    {
        trace_loaded_carrier_command(world, entity, "ferry", &format!("{command:?}"));
        super::action_log::note_layer(entity, DecisionLayer::Ferry);
        crate::ai::v4::field_resupply::trace::command(world, "ferry", entity, &command);
        return Some(issue_transport_command(world, entity, command));
    }
    // 砲台の置き場（降ろすマスと輸送車が止まるマス）に立っている味方を、通常の戦術より先に
    // 動かして置き場を空ける（V4）。置き場は通常の戦術の移動先から外れるので、どくことになる。
    if step.is_v4 && step.tactics == TurnTactics::Standard {
        let base_skip = decision_skip_entities(world, &step);
        for blocker in
            crate::ai::v4::artillery_ferry::gun_site_blockers(world, player_id, &base_skip)
        {
            crate::ai::v4::artillery_ferry::mark_gun_site_blocker_tried(world, blocker);
            // その部隊だけを通常の戦術で動かす（ほかの自軍の部隊は今は外す）
            let mut only = base_skip.clone();
            only.extend(
                world
                    .query::<(Entity, &crate::components::Faction)>()
                    .iter(world)
                    .filter(|(entity, faction)| faction.0 == player_id && *entity != blocker)
                    .map(|(entity, _)| entity),
            );
            if let Some((entity, command)) = decide_ai_action_v2(world, player_id, &only) {
                if crate::ai::v4::artillery_ferry::drop_diagnostics_enabled() {
                    eprintln!("FERRY-VACATE e={} cmd={command:?}", entity.id_bits());
                }
                super::action_log::note_layer(entity, DecisionLayer::GunSiteBlocker);
                return Some(issue_unit_command(world, entity, command));
            }
        }
    }
    // 重い敵が次の手番に砲台の隣へ入れるマスを、攻撃も占領もない味方で塞ぐ（V4）。
    // 通常の戦術より先に決め、砲台が直接攻撃を受けないようにする。
    if step.is_v4 && step.tactics == TurnTactics::Standard {
        let skip = decision_skip_entities(world, &step);
        if let Some((entity, command)) =
            crate::ai::v4::gun_guard::decide_gun_guard(world, player_id, &skip)
        {
            super::action_log::note_layer(entity, DecisionLayer::GunGuard);
            return Some(issue_unit_command(world, entity, command));
        }
    }
    // 直近の防衛を優先した上で、通常の進軍より先に砲台の予定地へ前衛を送る。
    if step.is_v4
        && step.tactics == TurnTactics::Standard
        && let Some((entity, command)) = crate::ai::v4::artillery_ferry::decide_screen(
            world,
            player_id,
            &decision_skip_entities(world, &step),
        )
    {
        super::action_log::note_layer(entity, DecisionLayer::GunScreen);
        return Some(issue_unit_command(world, entity, command));
    }
    // 砲台運搬の担当外の補給輸送車を、消耗した味方へ派遣する（V4）。
    if step.is_v4
        && step.tactics == TurnTactics::Standard
        && let Some((entity, command)) =
            crate::ai::v4::field_resupply::decide_field_resupply(world, player_id, &step.acted)
    {
        crate::ai::v4::field_resupply::trace::command(world, "field", entity, &command);
        super::action_log::note_layer(entity, DecisionLayer::FieldResupply);
        return Some(issue_transport_command(world, entity, command));
    }
    // 砲台の運搬にも野戦補給にも就いていない補給輸送車は、通常の戦術（攻撃・占領の部隊）に渡さず、
    // 敵の攻撃が届かない所から味方へ補給するか、補給の要る味方の近くで控える（V4）。
    if step.is_v4
        && step.tactics == TurnTactics::Standard
        && let Some((entity, command)) =
            crate::ai::v4::field_resupply::decide_supply_standby(world, player_id, &step.acted)
    {
        super::action_log::note_layer(entity, DecisionLayer::SupplyStandby);
        return Some(issue_unit_command(world, entity, command));
    }
    // 揚陸した装甲車は、載せてきた歩兵を拠点の近くへ運んで降ろす（V4）。
    // 本拠で船を待つ上陸部隊は、船の側で乗せるまで動かさない。
    if step.is_v4 {
        let mut skip = crate::ai::v4::maritime::landing_party(world, player_id);
        skip.extend(step.acted.iter().copied());
        if let Some((entity, command)) =
            crate::ai::v4::maritime::decide_carrier_drop(world, player_id, &skip)
        {
            super::action_log::note_layer(entity, DecisionLayer::CarrierDrop);
            return Some(issue_transport_command(world, entity, command));
        }
    }
    // 島で隔てられた盤面では、仕事の無い陸塊に取り残された地上部隊を輸送船・輸送ヘリで
    // 運ぶ（V4）。担当しない輸送部隊は従来の輸送Squadへ残す。
    // 帰れなくなる命令を受けた輸送ヘリは、帰れる移動に替えるか、手番の最後まで保留する。
    while step.is_v4
        && let Some((entity, command)) =
            crate::ai::v4::maritime::decide_sealift_action(world, player_id, &step.acted)
    {
        let Some((command, replaced)) = review_return(world, &step, entity, command) else {
            step.acted.insert(entity);
            continue;
        };
        note_reviewed_layer(entity, DecisionLayer::Sealift, replaced);
        return Some(issue_transport_command(world, entity, command));
    }
    crate::ai::wait_probe::stage(world, "transport");
    if let Some((entity, command)) = select_transport_step(world, &step) {
        super::action_log::note_layer(entity, DecisionLayer::TransportStep);
        return Some(issue_transport_command(world, entity, command));
    }
    let mut decision_skip = decision_skip_entities(world, &step);
    crate::ai::wait_probe::stage(world, "normal_tactics");
    while let Some((entity, command, source)) = decide_normal_action(world, &step, &decision_skip) {
        // 帰る余裕が無くなる移動を受けた航空機は、早めに帰すか、手番の最後まで保留する（V4）。
        let (command, replaced) = if step.is_v4 {
            let Some(reviewed) = review_return(world, &step, entity, command) else {
                step.acted.insert(entity);
                decision_skip.insert(entity);
                continue;
            };
            reviewed
        } else {
            (command, false)
        };
        note_reviewed_layer(entity, DecisionLayer::Tactics, replaced);
        return Some(issue_unit_command_from(world, entity, command, source));
    }
    if step.is_v4 {
        // Drop/Capture/作戦完了で手番途中にSquadを失ったEntityを、全通常行動が尽きた
        // 時点で再接続する。Reserve行動そのものが目標到達でSquadを完了させる場合もあるため、
        // 通常行動が尽きるたびに取り直す。行動候補が無ければ生産へ進む。
        crate::ai::squad::reconcile_v4_end_turn_reserves(world, player_id);
        crate::ai::wait_probe::stage(world, "reassigned_tactics");
        while let Some((entity, command, source)) = decide_reassigned_action(world, &step) {
            let Some((command, replaced)) = review_return(world, &step, entity, command) else {
                step.acted.insert(entity);
                continue;
            };
            note_reviewed_layer(entity, DecisionLayer::Reassigned, replaced);
            return Some(issue_unit_command_from(world, entity, command, source));
        }
        // 通常の作戦行動で進めなかった任務所属unitも、生産施設だけは塞ぎ続けない。
        // 先に通常行動を試した後のfallbackなので、前線へ進めるunitの移動距離は奪わない。
        crate::ai::wait_probe::stage(world, "late_production_relief");
        if let Some((entity, command)) =
            decide_forming_campaign_site_relief(world, player_id, &relief_skip, true)
        {
            super::action_log::note_layer(entity, DecisionLayer::LateRelief);
            return Some(issue_unit_command(world, entity, command));
        }
    }
    // 前衛が行き先を空けるのを待って判断を保留した砲台の輸送車は、手番の終わりにもう一度判断させる（V4）。
    if step.is_v4
        && step.tactics == TurnTactics::Standard
        && let Some((entity, command)) =
            crate::ai::v4::artillery_ferry::final_ferry_pass(world, player_id, &step.acted)
    {
        trace_loaded_carrier_command(world, entity, "ferry", &format!("{command:?}"));
        crate::ai::v4::field_resupply::trace::command(world, "ferry", entity, &command);
        super::action_log::note_layer(entity, DecisionLayer::FinalFerry);
        return Some(issue_transport_command(world, entity, command));
    }
    // 命令の無いまま帰る余裕が無くなる航空機も、手番の最後に帰す（V4）。
    if step.is_v4 {
        keep_return::hold_idle(world, player_id, step.turn, &step.acted);
    }
    // 保留した航空機を、味方が空けた空港へ着陸させるか、帰れる所で待たせる（V4）。
    if step.is_v4
        && let Some((entity, command)) = keep_return::release(world, player_id, step.turn)
    {
        super::action_log::note_layer(entity, DecisionLayer::KeepReturn);
        return Some(issue_transport_command(world, entity, command));
    }
    // 動かなかった部隊に任せたままの戦艦は、手番を終える前に撃つ（V4）。
    if !held_ships.is_empty() {
        step.acted.retain(|entity| !held_ships.contains(entity));
        if let Some((entity, command)) =
            crate::ai::v4::maritime::decide_naval_action(world, player_id, &step.acted)
        {
            super::action_log::note_layer(entity, DecisionLayer::NavalAfter);
            return Some(issue_unit_command(world, entity, command));
        }
    }
    issue_production_or_end_turn(world, &step)
}

/// 部隊を動かさずに生産の段だけを進める。命令を出したらその内容、買うものがなければ None
/// （助言が、使い捨ての盤面で購入の見込みを求めるときに使う）。
pub(crate) fn execute_production_step(world: &mut World, player_id: PlayerId) -> Option<String> {
    let path = code_path::for_player(world, player_id);
    let _code_path = code_path::enter(path);
    let step = TurnStep::begin(world, player_id, path);
    issue_production_or_end_turn(world, &step)
}

/// 手番の途中の盤面から、V4 の計画を立て直す（助言用の控えの盤面で使う）。
///
/// 人間が先に部隊を動かしていると、行動済みの部隊を外すだけでは分隊が編成されない（編成は
/// 誰も動いていない手番の初めだけに行う）。そのため、ここで編成してから外す。誰も動いて
/// いなければ、最初の 1 手がいつもどおり編成する。
pub(crate) fn replan_from_current_board(world: &mut World, player_id: PlayerId) {
    super::state::reset_turn_plan(world);
    if let Some(mut traces) =
        world.get_resource_mut::<crate::ai::v4::trace::ProductionTraceDiagnostics>()
    {
        traces.forget(player_id);
    }
    let used = units_already_used(world, player_id);
    if used.is_empty() {
        return;
    }
    let path = code_path::for_player(world, player_id);
    let _code_path = code_path::enter(path);
    crate::ai::dead_end_passage::refresh(world, player_id);
    crate::ai::squad::plan_squads(world, player_id);
    crate::ai::beam_search::run_squad_beam_search(world, player_id);
    mark_acted(world, used);
}

/// 手を選ばず、今の盤面で未行動の部隊の上位の手を、実行経路に合う戦術で評価する
/// （助言の候補一覧に使う）。専任の規則で決まる手と、輸送の分隊の手は含まない。
pub(crate) fn tactics_candidates(world: &mut World, player_id: PlayerId) -> Vec<RankedCommand> {
    let path = code_path::for_player(world, player_id);
    let _code_path = code_path::enter(path);
    let mut step = TurnStep::begin(world, player_id, path);
    // 提案した部隊も、V4 の計画の上では行動済みになっている。別の手を出すために、
    // 盤面で実際に動いた部隊だけを外す
    step.acted = HashSet::from_iter(units_already_used(world, player_id));
    let skip = decision_skip_entities(world, &step);
    decision_record::with_runners_up(|| match step.tactics {
        TurnTactics::Standard => crate::ai::tactics::v2::rank_actions(world, player_id, &skip),
        TurnTactics::SmallMapSquads => {
            crate::ai::tactics::small_map::rank_actions(world, player_id, &skip)
        }
    })
}

/// この手番にまだ出していない生産の予定。
pub(crate) fn planned_production(
    world: &World,
    player_id: PlayerId,
) -> Vec<crate::events::ProduceUnitCommand> {
    let turn = world
        .get_resource::<crate::resources::MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    world
        .get_resource::<AiProductionCommandQueue>()
        .filter(|queue| queue.player_id == Some(player_id) && queue.turn == turn)
        .map(|queue| queue.commands.iter().cloned().collect())
        .unwrap_or_default()
}

/// この手番に行動したか、動かした自軍部隊。まだ降ろせる部隊を積む輸送役は、その場で
/// 降ろす手が残っているので含めない。
fn units_already_used(world: &World, player_id: PlayerId) -> Vec<Entity> {
    world
        .iter_entities()
        .filter(|unit| {
            unit.get::<crate::components::Faction>()
                .is_some_and(|faction| faction.0 == player_id)
        })
        .filter(|unit| {
            let done = unit
                .get::<crate::components::ActionCompleted>()
                .is_some_and(|done| done.0);
            let moved = unit
                .get::<crate::components::HasMoved>()
                .is_some_and(|moved| moved.0);
            done || moved && !transport_has_other_actionable_cargo(world, unit.id(), unit.id())
        })
        .map(|unit| unit.id())
        .collect()
}

/// 航空機の帰投の見直し（[`keep_return::review`]）を通す。出す命令と、差し替わったかを返す。
/// 手番の最後まで保留するなら None。
fn review_return(
    world: &mut World,
    step: &TurnStep,
    entity: Entity,
    command: AiCommand,
) -> Option<(AiCommand, bool)> {
    let before = wait_target(&command);
    match keep_return::review(world, step.player_id, step.turn, entity, command) {
        Review::Issue(command) => {
            // 差し替えた命令は必ず待機で、元の命令とは停止先が違う
            let replaced = wait_target(&command) != before;
            Some((command, replaced))
        }
        Review::Hold => {
            decision_record::discard(entity);
            None
        }
    }
}

/// 命令を決めた層を記録する。帰投の見直しで差し替わった命令は、その理由を記録する。
fn note_reviewed_layer(entity: Entity, layer: DecisionLayer, replaced: bool) {
    super::action_log::note_layer(entity, layer);
    if replaced {
        decision_record::note_replacement(entity, DecisionLayer::KeepReturn);
    }
}

/// 通常経路のV4で、その場から撃てる間接部隊の1発を選ぶ。運搬が撃たせない砲台と、この手番に
/// 補給を受けられる間接部隊（補給は未行動の部隊にしかできない）は撃ち手から外す。
fn decide_indirect_first(world: &mut World, step: &TurnStep) -> Option<(Entity, AiCommand)> {
    // 撃てる間接部隊が無い場合でも、手番の最初の砲台進軍路割当（GunRouteAssignment）の確定時刻を保つ。
    crate::ai::v4::artillery_ferry::ensure_gun_routes(world, step.player_id, step.turn);
    if !crate::ai::v4::capture_completion::has_available_indirect_shot_candidate(
        world,
        step.player_id,
        &step.acted,
    ) {
        return None;
    }
    let mut skip = step.acted.clone();
    skip.extend(crate::ai::v4::artillery_ferry::indirect_fire_holds(
        world,
        step.player_id,
        &step.acted,
    ));
    // 行き止まりの入口に立つ自走の間接部隊は、その場から撃たせず、通常の戦術で入口を空けさせる
    // （入口の手前から撃てばよい。入口は突破できる占領役の通り道）。
    skip.extend(crate::ai::dead_end_passage::units_to_clear_mouths(
        world,
        step.player_id,
    ));
    crate::ai::v4::capture_completion::decide_indirect_shot(
        world,
        step.player_id,
        &skip,
        &crate::collections::HashMap::default(),
        // 1発の価値だけで比べる（撃破の成立を先に比べると、砲台が中戦車より倒せる歩兵を撃って
        // 与える損害が減った。人間の盤面からの分岐、生産固定、4 seed）
        crate::ai::v4::capture_completion::indirect_value::ShotRanking::ValueOnly,
    )
}

/// 生産施設からの退避で動かさないunit。行動済みに加え、運ぶ砲台と補給輸送車、船を待つ上陸部隊を
/// 含む。
fn relief_skip_entities(world: &mut World, step: &TurnStep) -> HashSet<Entity> {
    let mut skip = step.acted.clone();
    if step.is_v4 && step.tactics == TurnTactics::Standard {
        skip.extend(crate::ai::v4::artillery_ferry::own_ferry_units(
            world,
            step.player_id,
        ));
        skip.extend(crate::ai::v4::maritime::landing_party(
            world,
            step.player_id,
        ));
    }
    skip
}

fn has_queued_production(world: &World, step: &TurnStep) -> bool {
    world
        .get_resource::<AiProductionCommandQueue>()
        .is_some_and(|queue| {
            queue.player_id == Some(step.player_id)
                && queue.turn == step.turn
                && !queue.commands.is_empty()
        })
}

/// 手番の最初の呼び出しだけSquadを編成し、ビーム探索で目標を割り当てる。
/// V3以降は行動可能unitが無くても同じ手番に再編成しない（V1/V2は従来条件を維持）。
/// それ以外の呼び出しでは、降車・搭乗が実際に起きた場合だけSquadを更新する。
fn prepare_squads(world: &mut World, step: &TurnStep) {
    let squads_planned_this_turn = world
        .get_resource::<AiTurnProgress>()
        .is_some_and(|cache| cache.squads_planned(step.player_id));
    let should_plan_squads =
        step.acted.is_empty() && (!step.uses_v3_tactics || !squads_planned_this_turn);
    if should_plan_squads {
        crate::ai::squad::plan_squads(world, step.player_id);
        crate::ai::beam_search::run_squad_beam_search(world, step.player_id);
    } else if transport_boarding_changed(world) {
        crate::ai::squad::update_squads(world, step.player_id);
    }
}

/// 輸送Squadで降車済みのcargo、または全cargoの搭乗完了が起きたか。
fn transport_boarding_changed(world: &World) -> bool {
    let Some(manager) = world.get_resource::<SquadManager>() else {
        return false;
    };
    manager.squads.iter().any(|squad| {
        let delivered_cargo = matches!(
            squad.plan.phase,
            MissionPhase::Transport(TransportPhase::Transit | TransportPhase::Drop)
        ) && squad.cargo_entities.iter().any(|cargo| {
            world
                .get::<crate::components::Transporting>(*cargo)
                .is_none()
                && world.get::<GridPosition>(*cargo).is_some()
        });
        let pickup_completed = matches!(
            squad.plan.phase,
            MissionPhase::Transport(TransportPhase::Pickup)
        ) && !squad.cargo_entities.is_empty()
            && squad.cargo_entities.iter().all(|cargo| {
                squad.transport_entity.is_some_and(|transport| {
                    world
                        .get::<crate::components::Transporting>(*cargo)
                        .is_some_and(|transporting| transporting.0 == transport)
                })
            });
        delivered_cargo || pickup_completed
    })
}

/// 自軍の輸送Squadから、行動できる輸送役・cargoの次の1手を選ぶ。
/// V4では、命令を受けるEntityがそのSquadへ所属している場合だけ実行する。
fn select_transport_step(world: &mut World, step: &TurnStep) -> Option<(Entity, AiCommand)> {
    let mut manager = world.remove_resource::<SquadManager>()?;
    let mut transport_action = None;
    for mut squad in manager.edit_each() {
        if squad.plan.mission_type != MissionType::Transport
            || squad.plan.owner_id != Some(step.player_id)
            || !crate::ai::squad::squad_is_mutable_by_player(world, &squad, step.player_id)
        {
            continue;
        }
        // 輸送役と指名cargoは独立して行動できるため、いずれかが行動可能なら継続する。
        let transport_acted = squad
            .transport_entity
            .is_none_or(|entity| step.acted.contains(&entity));
        let all_cargo_acted = !squad.cargo_entities.is_empty()
            && squad
                .cargo_entities
                .iter()
                .all(|entity| step.acted.contains(entity));
        if transport_acted && all_cargo_acted {
            continue;
        }
        let Some((entity, command)) =
            crate::ai::squad::execute_transport_squad_step(world, &mut squad, &step.acted)
        else {
            continue;
        };
        if step.is_v4
            && !world
                .get_resource::<crate::ai::operation_assignment::UnitOperationRegistry>()
                .and_then(|registry| registry.assignment(entity))
                .is_some_and(|assignment| assignment.squad_id == Some(squad.id))
        {
            continue;
        }
        if !step.acted.contains(&entity) {
            transport_action = Some((entity, command));
            break;
        }
    }
    world.insert_resource(manager);
    transport_action
}

/// 通常行動で除外するEntity: 行動済みに加え、輸送Squadの輸送役とcargo。
/// Forming中は複数の輸送役をmembersへ束ねる。代表transport_entityだけを除外すると
/// 残りが通常行動へ漏れ、空荷で前線へ進んでしまう。
fn decision_skip_entities(world: &World, step: &TurnStep) -> HashSet<Entity> {
    let mut skip = step.acted.clone();
    // 前衛が行き先を空けるのを待っている砲台の輸送車は、通常の戦術で動かさない。
    skip.extend(crate::ai::v4::artillery_ferry::deferred_carriers(
        world,
        step.player_id,
        step.turn,
    ));
    if let Some(manager) = world.get_resource::<SquadManager>() {
        for squad in manager
            .squads
            .iter()
            .filter(|squad| squad.plan.mission_type == MissionType::Transport)
        {
            skip.extend(squad.members.iter().copied());
            if let Some(transport_entity) = *squad.transport_entity {
                skip.insert(transport_entity);
            }
            skip.extend(squad.cargo_entities.iter().copied());
        }
    }
    skip
}

/// 通常行動。小規模マップでは、Squadの目標同期より先に占領開始turnを失うと後から
/// 戦闘力を足しても収入差を埋められないため、本拠防衛（未割当歩兵の占領開始を含む）を先に判定する。
fn decide_normal_action(
    world: &mut World,
    step: &TurnStep,
    skip: &HashSet<Entity>,
) -> Option<(Entity, AiCommand, CommandSource)> {
    // 通常の戦術行動だけを通常発行元とし、占領計画・保持役・本拠防衛など専任の層は保護する。
    let protected = |(entity, command)| (entity, command, CommandSource::Protected);
    match step.tactics {
        TurnTactics::Standard => decide_ai_action_v2_ranked(world, step.player_id, skip).map(
            |(entity, command, priority)| (entity, command, CommandSource::from_priority(priority)),
        ),
        TurnTactics::SmallMapSquads => {
            // 小規模単一橋マップは専用のフェーズ別戦術で橋突破と生産口開放を一貫制御する。
            if let Some(action) =
                crate::ai::v4::single_bridge::decide_action(world, step.player_id, skip)
            {
                return traced(world, DecisionLayer::SingleBridge, action).map(protected);
            }
            // 確定撃破の2体の組で、削り役の後に仕上げ役を撃つ
            if let Some(action) = crate::ai::v4::capture_completion::sure_kill::continue_finish(
                world,
                step.player_id,
                skip,
            ) {
                return traced(world, DecisionLayer::SureKillFinish, action).map(protected);
            }
            // 陣地線のマスを守る必要があるかを、この 1 手の盤面で 1 回だけ求めて保存する
            crate::ai::v4::capture_completion::line_need::refresh(world, step.player_id);
            // 守るべき陣地線のマスを作っている敵を、占領できない部隊で先に倒す（占領の割当より前。
            // 人間戦 T13: 装甲車が先に敵の生産拠点の上から倒し、歩兵はその後で奥の生産拠点へ向かった）
            if let Some(action) = crate::ai::v4::capture_completion::clear_blockers::decide(
                world,
                step.player_id,
                skip,
            ) {
                return traced(world, DecisionLayer::ClearBlockers, action).map(protected);
            }
            // 占領役の割当はこの 1 手で 1 回だけ解き、行動・保持役・入線役をそこから使う
            let mut line_plan =
                crate::ai::v4::capture_completion::plan(world, step.player_id, skip);
            if let Some(action) = line_plan.action.take() {
                return traced(world, DecisionLayer::CapturePlan, action).map(protected);
            }
            // 航空部隊の進路上の ZOC ブロッカーを陸・間接部隊で先に排除する
            if let Some(action) = crate::ai::v4::capture_completion::air_corridor::decide(
                world,
                step.player_id,
                skip,
                &line_plan.holders,
                &line_plan.entrants,
            ) {
                return traced(world, DecisionLayer::AirCorridor, action).map(protected);
            }
            // 保持役がとどめを刺せるように、間接部隊が先に削る
            if let Some(action) = crate::ai::v4::capture_completion::decide_softening_shot(
                world,
                step.player_id,
                skip,
                &line_plan,
            ) {
                return traced(world, DecisionLayer::Softening, action).map(protected);
            }
            // 陣地線の保持役は、ほかの部隊（間接部隊など）が動き終えるまで他の層に渡さない
            let holders = std::mem::take(&mut line_plan.holders);
            // 乱数が最小でも倒しきれる直接攻撃を、他の敵を倒せる部隊を温存する順に割り当てる
            let entrants = std::mem::take(&mut line_plan.entrants);
            if let Some(action) = crate::ai::v4::capture_completion::sure_kill::decide(
                world,
                step.player_id,
                skip,
                &holders,
                &entrants,
            ) {
                return traced(world, DecisionLayer::SureKill, action).map(protected);
            }
            // 後回しにした陣地線への入線（入線先から確定撃破できれば攻撃）
            if let Some(action) = line_plan.entry.take() {
                return traced(world, DecisionLayer::LineEntry, action).map(protected);
            }
            let others = skip.union(&holders).copied().collect::<HashSet<_>>();
            let defense =
                crate::ai::v4::home_defense::decide_action(world, step.player_id, &others);
            let source = if defense.is_some() {
                DecisionLayer::HomeDefense
            } else {
                DecisionLayer::SquadAction
            };
            // 本拠防衛は保護。Squad通常行動は、選ばれた手の優先度が通常のときだけ通常発行元にする
            // （敵生産口封鎖・専任占領・生産口退避・DAG前進などの優先行動は保護）。
            let action = defense
                .map(|(e, c)| (e, c, CommandSource::Protected))
                .or_else(|| {
                    decide_squad_action_v4_ranked(world, step.player_id, &others)
                        .map(|(e, c, p)| (e, c, CommandSource::from_priority(p)))
                });
            if let Some((entity, command, origin)) = action {
                trace_indirect_source(world, Some(&(entity, command.clone())), source.log_name());
                return traced(world, source, (entity, command))
                    .map(|(entity, command)| (entity, command, origin));
            }
            crate::ai::v4::capture_completion::decide_holder_action(world, step.player_id, &holders)
                .and_then(|action| traced(world, DecisionLayer::LineHolder, action))
                .map(protected)
        }
    }
}

/// 小規模マップの各手をどの層が決めたかを判断の記録に残す。
/// 診断: `OPENWARS_TRACE_ACTION_SOURCE=1` のときは stderr にも出す（既定オフ。行動は変えない）。
fn traced(
    world: &World,
    layer: DecisionLayer,
    action: (Entity, AiCommand),
) -> Option<(Entity, AiCommand)> {
    decision_record::note_layer(action.0, layer);
    if std::env::var("OPENWARS_TRACE_ACTION_SOURCE").is_ok_and(|v| v == "1") {
        let pos = world.get::<GridPosition>(action.0).copied();
        eprintln!(
            "TRACE_ACTION_SOURCE {}",
            serde_json::json!({
                "pos": pos.map(|p| [p.x, p.y]),
                "source": layer.log_name(),
                "command": format!("{:?}", action.1),
            })
        );
    }
    Some(action)
}

/// 診断: `OPENWARS_TRACE_INDIRECT=1` のとき、間接部隊の手をどの層が決めたかを stderr に出す（既定オフ）。
fn trace_indirect_source(world: &World, action: Option<&(Entity, AiCommand)>, source: &str) {
    let Some((entity, command)) = action else {
        return;
    };
    if !std::env::var("OPENWARS_TRACE_INDIRECT").is_ok_and(|v| v == "1") {
        return;
    }
    let Some(stats) = world.get::<crate::components::UnitStats>(*entity) else {
        return;
    };
    if stats.min_range <= 1 {
        return;
    }
    let pos = world.get::<GridPosition>(*entity).copied();
    eprintln!(
        "TRACE_INDIRECT_SOURCE {}",
        serde_json::json!({
            "turn": world.get_resource::<crate::resources::MatchState>().map(|m| m.current_turn_number.0),
            "unit": entity.id_bits(),
            "unit_type": stats.unit_type.as_str(),
            "pos": pos.map(|p| [p.x, p.y]),
            "source": source,
            "command": format!("{command:?}"),
        })
    );
}

/// 再接続後の通常行動。輸送Squadのunitも対象に含める（行動済みだけを除外する）。
fn decide_reassigned_action(
    world: &mut World,
    step: &TurnStep,
) -> Option<(Entity, AiCommand, CommandSource)> {
    match step.tactics {
        TurnTactics::Standard => {
            // 前衛が行き先を空けるのを待っている砲台の輸送車は動かさない。
            let mut skip = step.acted.clone();
            skip.extend(crate::ai::v4::artillery_ferry::deferred_carriers(
                world,
                step.player_id,
                step.turn,
            ));
            decide_ai_action_v2_ranked(world, step.player_id, &skip)
        }
        TurnTactics::SmallMapSquads => {
            decide_squad_action_v4_ranked(world, step.player_id, &step.acted)
        }
    }
    .map(|(entity, command, priority)| (entity, command, CommandSource::from_priority(priority)))
}

/// 同じ手番で再選択しないEntityを行動済みcooldownへ登録する。
fn mark_acted(world: &mut World, entities: impl IntoIterator<Item = Entity>) {
    if let Some(mut cooldown) = world.get_resource_mut::<AiActionCooldown>() {
        cooldown.0.extend(entities);
    } else {
        world.insert_resource(AiActionCooldown(HashSet::from_iter(entities)));
    }
}

/// 待機の命令の停止先。
fn wait_target(command: &AiCommand) -> Option<GridPosition> {
    match command {
        AiCommand::Wait { target_pos } => Some(*target_pos),
        _ => None,
    }
}

/// 発行直前の差し替え（着陸・給油）を通し、命令が実際に変わったときは、その理由を判断の記録に残す。
/// どちらの差し替えも `Wait` の停止先を変えるだけなので、停止先を比べる（命令の複製や文字列化はしない）。
fn record_replacement(
    entity: Entity,
    layer: DecisionLayer,
    command: AiCommand,
    replace: impl FnOnce(AiCommand) -> AiCommand,
) -> AiCommand {
    let before = wait_target(&command);
    let command = replace(command);
    if wait_target(&command) != before {
        decision_record::note_replacement(entity, layer);
    }
    command
}

/// unit命令を適用して行動済みにし、ログ用の命令文字列を返す。
fn issue_unit_command(world: &mut World, entity: Entity, command: AiCommand) -> String {
    issue_unit_command_from(world, entity, command, CommandSource::Protected)
}

/// 発行元を指定してunit命令を適用する。通常行動（[`CommandSource::Normal`]）のWaitだけは、
/// #117 の実行モードB/Cで給油行動へ差し替わり、差し替え後の命令が履歴・実行へ渡る。
pub(crate) fn issue_unit_command_from(
    world: &mut World,
    entity: Entity,
    command: AiCommand,
    source: CommandSource,
) -> String {
    let command = record_replacement(entity, DecisionLayer::LandingInstead, command, |command| {
        crate::ai::v4::air_return::execution::land_instead_of_waiting(world, entity, command)
    });
    let command = record_replacement(entity, DecisionLayer::GroundRefuel, command, |command| {
        crate::ai::v4::ground_refuel::shadow::observe_decision(
            world, entity, command, "unit", source,
        )
    });
    let command_text = format!("{:?}", command);
    trace_loaded_carrier_command(world, entity, "unit", &command_text);
    crate::ai::v4::gun_turn_diag::record(world, entity, "unit", &command);
    super::action_log::record(world, entity, "unit", &command);
    crate::ai::v4::air_return::shadow::trace_command(world, entity, &command);

    execute_ai_command(world, entity, command);
    mark_acted(world, [entity]);
    command_text
}

/// 輸送Squadの命令を適用する。Dropは輸送役だけでなく降車したcargoの行動も消費するので
/// 両方を記録し、行動済みのcargoを遊兵として数えない。ただしUnload systemは未行動cargoが
/// 残る間は輸送役を行動完了にしないため、最後のcargoを降ろすまで輸送役は行動済みにしない。
pub(crate) fn issue_transport_command(
    world: &mut World,
    entity: Entity,
    command: AiCommand,
) -> String {
    let command = record_replacement(entity, DecisionLayer::LandingInstead, command, |command| {
        crate::ai::v4::air_return::execution::land_instead_of_waiting(world, entity, command)
    });
    trace_loaded_carrier_command(world, entity, "transport", &format!("{:?}", command));
    crate::ai::v4::gun_turn_diag::record(world, entity, "transport", &command);
    super::action_log::record(world, entity, "transport", &command);
    let command = record_replacement(entity, DecisionLayer::GroundRefuel, command, |command| {
        crate::ai::v4::ground_refuel::shadow::observe_decision(
            world,
            entity,
            command,
            "transport",
            CommandSource::Protected,
        )
    });
    crate::ai::v4::air_return::shadow::trace_command(world, entity, &command);
    let (dropped_cargo, transport_keeps_dropping) = match &command {
        AiCommand::Drop { cargo_entity, .. } => (
            Some(*cargo_entity),
            transport_has_other_actionable_cargo(world, entity, *cargo_entity),
        ),
        _ => (None, false),
    };
    let command_text = format!("{:?}", command);
    execute_ai_command(world, entity, command);
    let acted_transport = (!transport_keeps_dropping).then_some(entity);
    mark_acted(world, acted_transport.into_iter().chain(dropped_cargo));
    command_text
}

/// 生産命令を1件発行する。直前に失敗した命令と生産済みの施設は飛ばす。
/// 敵が行動しない同一生産フェーズでは全施設分を一度だけ計画し、残りを列に積む。
/// 発行できる命令が無ければ手番を終える。
fn issue_production_or_end_turn(world: &mut World, step: &TurnStep) -> Option<String> {
    // 生産を固定した側（調査用）は、指定の購入だけを出す
    if let Some(forced) = crate::ai::production::forced::next_command(world, step.player_id) {
        if let Some(command) = forced {
            return issue_production_command(world, command);
        }
        // 生産の判断を飛ばしても、方面（進軍路の配分案）は決める
        crate::ai::v4::refresh_route_posture_for_forced_production(world, step.player_id);
        end_turn(world, step.player_id);
        return None;
    }
    if step.is_v4 {
        crate::ai::v4::maritime::foot_pass_roles::shadow(world, step.player_id);
    }
    let produced_sites = world
        .get_resource::<AiProductionCooldown>()
        .map(|cooldown| cooldown.0.clone())
        .unwrap_or_default();
    let (last_error, last_event) = world
        .get_resource::<crate::resources::ProductionDiagnostic>()
        .map_or((None, None), |diagnostic| {
            (diagnostic.last_error.clone(), diagnostic.last_event.clone())
        });
    let failed_last_time =
        |command_text: &str| last_error.is_some() && last_event.as_deref() == Some(command_text);

    // 歩兵と装甲車だけが渡れる隘路の盤面では、通常の生産の代わりに、役割の不足で買う。
    // 撃ち合いだけで決着する盤面でも、占領役をそろえた後は砲台へ資金を集める。
    let special_purchase = if step.is_v4 {
        crate::ai::v4::maritime::foot_pass_roles::next_purchase(
            world,
            step.player_id,
            &produced_sites,
        )
        .or_else(|| {
            crate::ai::v4::artillery_duel::next_purchase(world, step.player_id, &produced_sites)
        })
    } else {
        None
    };
    if let Some(purchase) = special_purchase {
        if let Purchase::Buy(command) = purchase
            && !failed_last_time(&format!("{:?}", command))
        {
            return issue_production_command(world, command);
        }
        // 通常の生産の判断を飛ばしても、方面（進軍路の配分案）は決める
        crate::ai::v4::refresh_route_posture_for_forced_production(world, step.player_id);
        end_turn(world, step.player_id);
        return None;
    }

    let mut queue = world
        .remove_resource::<AiProductionCommandQueue>()
        .unwrap_or_default();
    if queue.player_id != Some(step.player_id) || queue.turn != step.turn {
        queue.player_id = Some(step.player_id);
        queue.turn = step.turn;
        queue.commands.clear();
    }
    // 直前の計画に残る別施設の命令を、重い戦略分析を再実行せず先に消費する。
    while let Some(command) = queue.commands.pop_front() {
        if produced_sites.contains(&(command.target_x, command.target_y)) {
            continue;
        }
        let command_text = format!("{:?}", command);
        if failed_last_time(&command_text) {
            continue;
        }
        world.insert_resource(queue);
        return issue_production_command(world, command);
    }

    let mut planned =
        super::super::production::decide_production(world, step.player_id).into_iter();
    while let Some(command) = planned.next() {
        if produced_sites.contains(&(command.target_x, command.target_y)) {
            continue;
        }
        let command_text = format!("{:?}", command);
        if failed_last_time(&command_text) {
            if let Some(mut cooldown) = world.get_resource_mut::<AiProductionCooldown>() {
                cooldown.0.insert((command.target_x, command.target_y));
            }
            continue;
        }
        queue.commands.extend(planned);
        world.insert_resource(queue);
        return issue_production_command(world, command);
    }
    world.insert_resource(queue);
    // 作戦生産が使い切らなかった資金で、海上戦域に寄与する艦船を補う（V4）。
    if step.is_v4
        && let Some(command) = crate::ai::v4::maritime::decide_supplementary_production(
            world,
            step.player_id,
            &produced_sites,
        )
        && !failed_last_time(&format!("{:?}", command))
    {
        return issue_production_command(world, command);
    }
    end_turn(world, step.player_id);
    None
}

/// 手番を終える。終了直前は「この手番に結局何が動かなかったか」が確定する唯一の点で、
/// 行動済みcooldownは手番境界で破棄されるため、ここで遊兵を計上する。
fn end_turn(world: &mut World, player_id: PlayerId) {
    decision_record::note_global_layer(DecisionLayer::EndTurn);
    // 診断（`OPENWARS_GUN_TURN_DIAG`、既定では無効）: 砲台ごとの手番の記録を出す
    crate::ai::v4::gun_turn_diag::finish(world, player_id);
    let acted_entities = world
        .get_resource::<AiActionCooldown>()
        .map(|cooldown| cooldown.0.clone())
        .unwrap_or_default();
    let idle_audit = crate::ai::idle_audit::audit_idle_units(world, player_id, &acted_entities);
    let turn = world
        .get_resource::<crate::resources::MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    if let Some(mut diagnostics) =
        world.get_resource_mut::<crate::ai::idle_audit::IdleAuditDiagnostics>()
    {
        diagnostics.record(turn, idle_audit);
    } else {
        let mut diagnostics = crate::ai::idle_audit::IdleAuditDiagnostics::default();
        diagnostics.record(turn, idle_audit);
        world.insert_resource(diagnostics);
    }
    if let Some(mut events) = world.get_resource_mut::<Messages<crate::events::NextPhaseCommand>>()
    {
        events.write(crate::events::NextPhaseCommand);
    }
}

/// 砲台を積んだ輸送部隊への命令を標準エラーへ出す診断（`OPENWARS_FERRY_DROP_DIAG`、既定では無効）。
/// 「誰が輸送車を動かしたか」を、発行経路（`via`）つきで追うために使う。
fn trace_loaded_carrier_command(world: &mut World, entity: Entity, via: &str, command: &str) {
    if std::env::var_os("OPENWARS_FERRY_DROP_DIAG").is_none() {
        return;
    }
    let loaded = world
        .query::<&crate::components::Transporting>()
        .iter(world)
        .any(|transporting| transporting.0 == entity);
    if !loaded {
        return;
    }
    let turn = world
        .get_resource::<crate::resources::MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    eprintln!(
        "CARRIER-CMD T{turn} e={} via={via} cmd={command}",
        entity.id_bits()
    );
}
