//! #117 Gate 1: 通常Waitを給油行動へ差し替える実行層（実行モードA/B/C）。
//!
//! - A（既定）: 給油の自主行動なし。命令は一切変えない。
//! - B: 通常Waitのうち、本人に手番計画の給油予約がある部隊だけを給油先（または給油先への前進）へ差し替える。
//! - C: B に加えて、任務維持のために見つかった代替通常移動先へ通常Waitを差し替える。
//!
//! 差し替えは「実際の命令発行元が通常行動（[`CommandSource::Normal`]）」で、命令が `Wait` のときだけ行う。
//! Attack・Capture・輸送・搭載・降車・専任任務・緊急防衛などの命令は変更しない。
//! 手番計画は手番開始時に1回だけ作り、各命令では本人と落選者だけを局所的に再評価する
//! （毎アクションの全軍再評価はしない）。

use super::Cell;
use super::allocator::RefuelReservation;
use super::fuel_path::{enemy_occupied_cells, min_adjacent_passable_cost, reverse_min_fuel_field};
use super::shadow::{ShadowMode, TurnRefuelPlan};
use crate::ai::context::board::{BoardUnit, PlayerBoard};
use crate::ai::tactics::scoring::ActionPriority;
use crate::ai::v4::capital_route::tactical::is_capture_target_reserved;
use crate::ai::v4::maritime::threat::ThreatMap;
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, PlayerId};
use crate::resources::{DamageChart, Terrain};
use crate::systems::movement::{OccupantInfo, calculate_reachable_tile_costs_and_fuel};
use crate::systems::production::is_within_production_range;
use crate::systems::turn_management::can_resupply_on_terrain;
use bevy_ecs::prelude::{Entity, World};
use std::sync::OnceLock;

/// 実行モード（同一バイナリで環境変数 `OPENWARS_GROUND_REFUEL` により切り替える）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExecMode {
    /// 既定。給油の自主行動なし。
    A,
    /// 通常Waitの自主給油のみ。
    B,
    /// B に加えて、通常Waitの代替通常移動。
    C,
}

impl ExecMode {
    /// 環境変数の値から実行モードを決める（未設定・不明値はA）。
    pub(crate) fn parse(value: Option<&str>) -> Self {
        match value.map(|v| v.trim().to_ascii_uppercase()).as_deref() {
            Some("B") => Self::B,
            Some("C") => Self::C,
            _ => Self::A,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
        }
    }
}

/// 実行モードを取得する（環境変数は1回だけ読む）。
pub(crate) fn exec_mode() -> ExecMode {
    static MODE: OnceLock<ExecMode> = OnceLock::new();
    *MODE.get_or_init(|| ExecMode::parse(std::env::var("OPENWARS_GROUND_REFUEL").ok().as_deref()))
}

/// 命令の発行元。通常Wait以外の発行元は保護して変更しない。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommandSource {
    /// 通常の戦術行動（V2系の通常評価、小規模マップの Squad 通常行動、再接続後の通常行動）。
    Normal,
    /// 専任任務・緊急防衛・輸送・退避など、変更しない発行元。
    Protected,
}

impl CommandSource {
    /// 戦術が選んだ手の優先度から発行元を決める。通常の優先度の手だけを通常発行元とし、
    /// 敵生産口封鎖・専任占領（接近・実行）・生産口退避・DAG前進・支援前進・
    /// 攻撃系など、通常より優先された行動はすべて保護する。
    pub(crate) fn from_priority(priority: ActionPriority) -> Self {
        if priority == ActionPriority::Normal {
            Self::Normal
        } else {
            Self::Protected
        }
    }
}

/// 手番計画の挙動を決める設定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Policy {
    pub exec: ExecMode,
    /// 代替通常移動の提案で、その部隊の給油需要を抑えるか。
    pub alt_suppresses_need: bool,
}

impl Policy {
    /// 実行モードと影実行モードから設定を決める。
    /// 代替提案で需要を抑えるのは、モードCと旧影実行（A + trace=1/silent）だけ。
    /// モードBと、A + gate1 の計測は抑えない（B と同じ需要を比較する）。
    pub(crate) fn new(exec: ExecMode, shadow: ShadowMode) -> Self {
        Self {
            exec,
            alt_suppresses_need: exec == ExecMode::C
                || (exec == ExecMode::A && shadow != ShadowMode::Gate1),
        }
    }

    pub(crate) fn from_env() -> Self {
        Self::new(exec_mode(), super::shadow::mode())
    }

    /// 手番計画（予約・差分・割当）を動かす必要があるか。
    /// 実行モードB/Cか、旧影実行（trace=1/silent）が有効なときだけ動かす。
    /// A + gate1 は元命令・実行命令の最小ログだけで、計画は一切動かさない。
    pub(crate) fn plan_active(self, shadow: ShadowMode) -> bool {
        self.exec != ExecMode::A || matches!(shadow, ShadowMode::Trace | ShadowMode::Silent)
    }

    /// 命令を書き換えるモードか。
    pub(crate) fn rewrites(self) -> bool {
        self.exec != ExecMode::A
    }
}

/// 通常Waitの差し替え結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rewrite {
    /// 差し替え後のWait終点（変更なしならNone）。
    pub dest: Option<Cell>,
    /// 変更種別（ログ用）。
    pub kind: &'static str,
    /// 差し替えできなかった理由（占有・到達・安全性・他者予約との競合）。
    pub blocked: Option<&'static str>,
}

impl Rewrite {
    pub(crate) const fn none() -> Self {
        Self {
            dest: None,
            kind: "none",
            blocked: None,
        }
    }

    const fn blocked(kind: &'static str, reason: &'static str) -> Self {
        Self {
            dest: None,
            kind,
            blocked: Some(reason),
        }
    }
}

/// 実行直前の盤面（占有・到達・安全性の判定に使う）。
struct Scene<'a> {
    world: &'a World,
    /// 砲台の輸送車が今手番に予約した置き場（降ろすマスと止まるマス）。
    gun_sites: HashSet<Cell>,
    board: &'a PlayerBoard,
    occupancy: &'a HashMap<Cell, OccupantInfo>,
    threat: &'a ThreatMap<'a>,
    player: PlayerId,
}

impl Scene<'_> {
    /// `unit` 以外の部隊が `cell` を占有しているか。
    fn occupied_by_other(&self, unit: &BoardUnit, cell: Cell) -> bool {
        self.board.units.iter().any(|u| {
            u.entity != unit.entity
                && u.is_deployed()
                && !u.transported
                && (u.position.x, u.position.y) == cell
        })
    }

    /// `cell` が自軍所有で、この兵種が補給を受けられる拠点か。
    fn is_own_supply_base(&self, unit: &BoardUnit, cell: Cell) -> bool {
        self.board.properties.iter().any(|p| {
            (p.position.x, p.position.y) == cell
                && p.owner == Some(self.player)
                && can_resupply_on_terrain(&self.board.registry, unit.stats.unit_type, p.terrain)
        })
    }

    /// 砲台の置き場、または友軍の占領予定の未所有施設（占領予約マス）か。
    /// 給油前進・代替通常移動の終点にしない（通常戦術の候補生成と同じ予約規則）。
    fn is_reserved_site(&self, cell: Cell) -> bool {
        if self.gun_sites.contains(&cell) {
            return true;
        }
        let position = GridPosition {
            x: cell.0,
            y: cell.1,
        };
        self.board
            .properties
            .iter()
            .any(|p| p.position == position && p.owner != Some(self.player))
            && is_capture_target_reserved(self.world, self.player, position)
    }

    /// 自軍の生産口（首都の生産圏内にある自軍の生産施設）へ新たに入って塞ぐか。
    /// 通常戦術の `blocks_own_production` と同じ判定。すでにその上にいる部隊が留まる場合は
    /// 新たな閉塞ではなく、生産口でない都市での補給も対象外。
    fn newly_blocks_production(&self, unit: &BoardUnit, cell: Cell) -> bool {
        newly_blocks_production(
            self.board,
            self.player,
            (unit.position.x, unit.position.y),
            cell,
        )
    }

    /// 給油前進・代替通常移動の終点として使えないマスか（予約マス・生産口の新規閉塞）。
    fn is_excluded_stop(&self, unit: &BoardUnit, cell: Cell) -> bool {
        self.is_reserved_site(cell) || self.newly_blocks_production(unit, cell)
    }

    /// `cell` に止まった次の敵手番で致命的な被害を受けないか。
    fn is_safe(&self, unit: &BoardUnit, cell: Cell) -> bool {
        self.threat.damage_hp(unit, cell) < unit.health.unwrap_or(0)
    }

    /// 残燃料 `remaining` で `cell` に止まったあとも動けるか（拠点なら補給されるので可）。
    fn is_mobile_at(&self, unit: &BoardUnit, cell: Cell, remaining: u32) -> bool {
        self.is_own_supply_base(unit, cell)
            || (remaining > 0
                && min_adjacent_passable_cost(
                    &self.board.map,
                    &self.board.registry,
                    unit.stats.movement_type,
                    unit.stats.max_movement,
                    cell,
                )
                .is_some_and(|c| remaining >= c))
    }
}

/// 自軍の生産口（首都の生産圏内にある自軍の生産施設）へ `from` から新たに入って塞ぐか。
/// 計画側（給油先・代替候補）と実行側で同じ判定を使う。`from` がすでにその上なら新たな閉塞ではない。
pub(super) fn newly_blocks_production(
    board: &PlayerBoard,
    player: PlayerId,
    from: Cell,
    cell: Cell,
) -> bool {
    if cell == from {
        return false;
    }
    let is_own_site = board.properties.iter().any(|p| {
        (p.position.x, p.position.y) == cell
            && p.owner == Some(player)
            && board.registry.is_production_facility(p.terrain.as_str())
    });
    let capitals: Vec<GridPosition> = board
        .properties
        .iter()
        .filter(|p| p.owner == Some(player) && p.terrain == Terrain::Capital)
        .map(|p| p.position)
        .collect();
    is_own_site && is_within_production_range(&capitals, cell.0, cell.1, board.map.topology)
}

/// 他の部隊が今手番に使う予定のマス（今手番の給油枠・代替通常移動先）か。
fn reserved_by_other_today(plan: &TurnRefuelPlan, entity: Entity, cell: Cell) -> bool {
    plan.reservations
        .iter()
        .any(|(e, r)| *e != entity && r.arrival_turn_offset == 1 && r.base_cell == cell)
        || plan
            .alternatives
            .iter()
            .any(|(e, c)| *e != entity && *c == cell)
}

/// 予約済みの給油先へ今手番に入れるか、入れなければ前進できるかを実行直前の盤面で確認し、終点を返す。
fn refuel_destination(
    scene: &Scene<'_>,
    plan: &TurnRefuelPlan,
    unit: &BoardUnit,
    res: &RefuelReservation,
    reachable: &std::collections::BTreeMap<Cell, (u32, u32)>,
) -> Result<Cell, &'static str> {
    let entity = unit.entity;
    let fuel = unit.fuel.unwrap_or(0);
    let pos = (unit.position.x, unit.position.y);
    if res.arrival_turn_offset <= 1 {
        // 今手番に給油先へ入る。占有・到達・拠点所有・他者の今手番予約・安全性を直前に確認する。
        if !scene.is_own_supply_base(unit, res.base_cell) {
            return Err("base_lost");
        }
        if scene.is_excluded_stop(unit, res.base_cell) {
            return Err("reserved_or_production_site");
        }
        if !reachable.contains_key(&res.base_cell) {
            return Err("base_unreachable_now");
        }
        if scene.occupied_by_other(unit, res.base_cell) {
            return Err("base_occupied");
        }
        if reserved_by_other_today(plan, entity, res.base_cell) {
            return Err("slot_conflict");
        }
        if !scene.is_safe(unit, res.base_cell) {
            return Err("lethal_threat");
        }
        return Ok(res.base_cell);
    }

    // 複数手番かかる給油: 今手番に到達できるマスのうち、給油先までの最少燃料が最も小さくなるマスへ前進する。
    let enemy_cells = enemy_occupied_cells(scene.board, scene.player);
    let field = reverse_min_fuel_field(
        &scene.board.map,
        &scene.board.registry,
        unit.stats.movement_type,
        unit.stats.max_movement,
        &[res.base_cell],
        Some(&enemy_cells),
    );
    let here = field.get(&pos).map(|(f, _)| f.0).ok_or("no_path_to_base")?;
    let mut best: Option<(u32, Cell)> = None;
    for (&cell, &(_, used)) in reachable {
        if cell == pos || used > fuel {
            continue;
        }
        let remaining = fuel - used;
        // 前進後も給油先へ届く燃料が残り、今より給油先へ近づくマスだけを使う。
        let Some(&(to_base, _)) = field.get(&cell) else {
            continue;
        };
        if to_base.0 > remaining || to_base.0 >= here {
            continue;
        }
        if scene.occupied_by_other(unit, cell)
            || scene.is_excluded_stop(unit, cell)
            || reserved_by_other_today(plan, entity, cell)
            || !scene.is_mobile_at(unit, cell, remaining)
            || !scene.is_safe(unit, cell)
        {
            continue;
        }
        let key = (to_base.0, cell);
        if best.is_none_or(|b| key < b) {
            best = Some(key);
        }
    }
    best.map(|(_, cell)| cell).ok_or("no_safe_progress")
}

/// 代替通常移動先が実行直前の盤面でも有効か確認する。
fn alternative_is_valid(
    scene: &Scene<'_>,
    plan: &TurnRefuelPlan,
    unit: &BoardUnit,
    cell: Cell,
    reachable: &std::collections::BTreeMap<Cell, (u32, u32)>,
) -> Result<(), &'static str> {
    let fuel = unit.fuel.unwrap_or(0);
    let Some(&(_, used)) = reachable.get(&cell) else {
        return Err("alt_unreachable_now");
    };
    if used > fuel {
        return Err("alt_unreachable_now");
    }
    if scene.occupied_by_other(unit, cell) {
        return Err("alt_occupied");
    }
    if scene.is_excluded_stop(unit, cell) {
        return Err("alt_reserved_or_production_site");
    }
    if reserved_by_other_today(plan, unit.entity, cell) {
        return Err("alt_slot_conflict");
    }
    if !scene.is_safe(unit, cell) {
        return Err("alt_lethal_threat");
    }
    if !scene.is_mobile_at(unit, cell, fuel - used) {
        return Err("alt_immobile");
    }
    Ok(())
}

/// 通常Waitを給油行動（B/C）または代替通常移動（C）へ差し替えるか決める。
///
/// 本人の予約・代替提案は直前の `revalidate_and_evaluate_chosen` で更新済みであること。
/// 今手番の給油枠を実行できないときは、枠を解放して未行動の落選者へ局所再配分する。
pub(super) fn plan_wait_rewrite(
    world: &mut World,
    player: PlayerId,
    entity: Entity,
    orig_dest: Cell,
    plan: &mut TurnRefuelPlan,
) -> Rewrite {
    // 任務先に到達済みで現に守備・保持・予備任務を実行している部隊の通常Waitは差し替えない。
    // （移動途中の部隊は最後の給油機会を奪わないよう対象に含める。）
    if plan
        .evals_by_entity
        .get(&entity)
        .is_some_and(|ev| ev.mission.is_hold_role && ev.mission.goals.contains(&ev.position))
    {
        return Rewrite::blocked("protected_mission", "hold_role_mission");
    }
    let reservation = plan.reservations.get(&entity).cloned();
    let alternative = plan.alternatives.get(&entity).copied();
    if reservation.is_none() && (plan.policy.exec != ExecMode::C || alternative.is_none()) {
        return Rewrite::none();
    }

    let board = PlayerBoard::observe(world, player);
    let occupancy = board.occupancy();
    let default_chart = DamageChart::default();
    let chart = world
        .get_resource::<DamageChart>()
        .unwrap_or(&default_chart);
    let threat = ThreatMap::new(&board, chart, &occupancy, player);
    let scene = Scene {
        world,
        gun_sites: crate::ai::v4::artillery_ferry::reserved_gun_sites(world, player),
        board: &board,
        occupancy: &occupancy,
        threat: &threat,
        player,
    };
    let Some(unit) = board
        .units
        .iter()
        .find(|u| u.entity == entity && u.action_completed == Some(false))
    else {
        return Rewrite::none();
    };
    let pos = (unit.position.x, unit.position.y);
    // 元のWaitの終点がすでに補給を受けられる自軍拠点なら差し替えない。
    // 予約先と異なる拠点でも同様で、今手番の予約は呼び出し側が解放して再配分する。
    if scene.is_own_supply_base(unit, orig_dest) {
        return Rewrite::none();
    }
    let reachable = calculate_reachable_tile_costs_and_fuel(
        &board.map,
        scene.occupancy,
        pos,
        unit.stats.movement_type,
        unit.stats.max_movement,
        unit.fuel.unwrap_or(0),
        player,
        unit.stats.unit_type,
        &board.registry,
    );

    if let Some(res) = reservation {
        let now = res.arrival_turn_offset <= 1;
        return match refuel_destination(&scene, plan, unit, &res, &reachable) {
            Ok(cell) if cell == orig_dest => Rewrite {
                dest: None,
                kind: "refuel_same_as_normal",
                blocked: None,
            },
            Ok(cell) => Rewrite {
                dest: Some(cell),
                kind: if now { "refuel_now" } else { "refuel_advance" },
                blocked: None,
            },
            Err(reason) => {
                // 今手番の枠を実行できない: 枠を解放して未行動の落選者へ回す。
                if now {
                    super::shadow::release_today_slot(world, player, entity, plan);
                    Rewrite::blocked("refuel_released", reason)
                } else {
                    Rewrite::blocked("refuel_blocked", reason)
                }
            }
        };
    }

    // 代替通常移動（モードCのみ）。
    let Some(cell) = alternative else {
        return Rewrite::none();
    };
    match alternative_is_valid(&scene, plan, unit, cell, &reachable) {
        Ok(()) if cell == orig_dest => Rewrite::none(),
        Ok(()) => Rewrite {
            dest: Some(cell),
            kind: "alt_normal",
            blocked: None,
        },
        Err(reason) => Rewrite::blocked("alt_blocked", reason),
    }
}
