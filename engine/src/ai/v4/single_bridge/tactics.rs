//! 単一橋マップ用のフェーズ別直列実行戦術AI（`rebuild_v10`）。
//!
//! 1. Phase 0: 即勝利・敵首都の占有解除
//! 2. Phase 1: 自陣島の最速占領（敵占有物件除外・生産口での足踏み禁止・後方歩兵優先）
//! 3. Phase 2: 敵島占領・敵生産口ブロック維持（奥施設掃討・敵間接ハンティング・首都占領役護衛・橋出口明け渡し）
//! 4. Phase 3: 間接砲火の先制射撃（不動砲台は絶対にスキップせず射撃）
//! 5. Phase 3.5: 橋上歩兵プラグの交代退避（後続直接部隊が安全に入れるときのみ）
//! 6. Phase 4: 直接突破部隊（安全発射台・敵島死角即突入・敵島味方増援突破 `is_reinforce_far`）
//! 7. Phase 4.5: 序盤橋上軽歩兵プラグ＆門前・自陣被脅威拠点死守（間接配置より前）
//! 8. Phase 5: 機動間接の位置取り・補給（短射程間接は発射台を戦車へ譲歩・橋上待機禁止）
//! 9. Phase 6: 残りの占領歩兵（護衛2両以上で敵首都へ全力疾走・発射台を開けて後方待機）
//! 10. Phase 7: 最終フォールバック

use bevy_ecs::prelude::*;

use crate::ai::command::AiCommand;
use crate::ai::pruning::{evaluate_attack_exchange, is_overflow_merge_without_refund};
use crate::ai::squad::SquadManager;
use crate::ai::tactics::blockade::EnemyProductionBlockade;
use crate::ai::tactics::board::{SquadRoles, TacticalBoard, movable_units_and_occupancy};
use crate::ai::tactics::unit::UnitState;
use crate::ai::threat::{expected_incoming_damage, indirect_fire_expected_damage};
use crate::ai::v4::single_bridge::{SingleBridgeFront, is_ground_production_terrain};
use crate::collections::HashSet;
use crate::components::{GridPosition, Health, PlayerId, UnitStats};
use crate::resources::{Terrain, UnitType};
use crate::systems::combat::get_detailed_expected_damage;
use crate::systems::movement::calculate_reachable_tiles;

/// 不動とみなす最大移動力。
const IMMOBILE_MAX_MOVEMENT: u32 = 1;

/// 敵生産口の占領維持を続ける最小HP。
const BLOCKADE_HOLD_MIN_HP: u32 = 25;

/// より奥の敵生産口へ踏み込む／新規ブロックする最小HP。
const BLOCKADE_ADVANCE_MIN_HP: u32 = 30;

/// 橋上の負傷先頭を「退避・合流で道を開けるべき」と判定するHP閾値。
const CORRIDOR_CLOGGER_MAX_HP: u32 = 45;

/// 橋上の負傷先頭の背後にいる「健康な後続直接部隊」のHP下限とHP差下限。
const HEALTHY_FOLLOWER_MIN_HP: u32 = 65;
const HEALTHY_FOLLOWER_HP_GAP: u32 = 25;

/// 橋上1マスでの非確定撃破攻撃を控える負傷HP閾値（背後に健康部隊がいる場合）。
const CORRIDOR_NON_LETHAL_MIN_HP: u32 = 50;
const CORRIDOR_FRESH_BACKUP_HP: u32 = 75;

/// 敵島での確定撃破攻撃を積極的に許す最小HP。
const FAR_LETHAL_ATTACK_MIN_HP: u32 = 40;

/// 敵長射程間接（砲台/重自走砲）に狙われているとみなす間接期待被弾閾値。
const CORRIDOR_LETHAL_INDIRECT_DMG: u32 = 55;

/// 高価値敵ユニットとみなすコスト閾値（敵砲台射程内でも確殺できるなら踏み込む対象）。
const HIGH_VALUE_ENEMY_COST: u32 = 15_000;

/// 敵高価値間接（砲台・重自走砲）が都市上でも集中砲火で撃破を狙えるHP上限。
const COUNTER_BATTERY_VULNERABLE_MAX_HP: u32 = 60;

/// 都市外（0%防御平地等）へ露出した敵高価値間接への対砲兵優先スコア加算。
const COUNTER_BATTERY_EXPOSED_BONUS: i32 = 15_000;

/// 敵長射程間接が存在しないときに軽間接射程下の橋上確殺押し込みを許可する敵最小コスト。
const CORRIDOR_LIGHT_INDIRECT_KILL_MIN_COST: u32 = 5_000;

/// 間接部隊が移動先に許容する期待被ダメージ上限（現在HPに対する%）。
const INDIRECT_SAFE_DAMAGE_PCT: u32 = 60;

/// 自陣侵入時に歩兵が保持すべき自陣拠点への敵接近距離上限（距離1の直接脅威のみ保持し、後方都市での凍結を防ぐ）。
const INVASION_PROP_HOLD_ENEMY_DIST: u32 = 1;

/// 占領歩兵を敵島へ追従させるために必要な敵島上の護衛戦車数。
const FAR_INFANTRY_ESCORT_MIN_ARMOR: usize = 2;

/// 発射台（脇砲座）を戦車に譲るべき短射程機動間接の最大射程上限。
const SHORT_INDIRECT_MAX_RANGE: u32 = 3;

/// 敵が橋上・敵橋頭堡・自陣側にいるときの間接射撃ティア定数。
const INDIRECT_TIER_KILL_LAUNCH_CLEAR: u8 = 5;
const INDIRECT_TIER_KILL_NEAR_OR_CORRIDOR: u8 = 4;
const INDIRECT_TIER_KILL_BRIDGEHEAD_OR_PROD: u8 = 3;
const INDIRECT_TIER_CHIP_NEAR_OR_CORRIDOR: u8 = 2;
const INDIRECT_TIER_CHIP_BRIDGEHEAD_OR_FAR: u8 = 1;
const INDIRECT_TIER_OTHER: u8 = 0;

/// 直接突破部隊の行動ティア定数。
const DIRECT_TIER_BLOCKADE: u8 = 5;
const DIRECT_TIER_ATTACK: u8 = 4;
const DIRECT_TIER_UNCLOG: u8 = 3;
const DIRECT_TIER_ADVANCE: u8 = 2;
const DIRECT_TIER_FALLBACK: u8 = 1;

/// 1体の敵ユニットの戦術スナップショット。
struct EnemyInfo {
    entity: Entity,
    pos: GridPosition,
    hp: u32,
    cost: u32,
    min_range: u32,
    max_range: u32,
    max_movement: u32,
    is_indirect: bool,
    /// 次の手番に主兵装を撃てるか（弾が残っているか、手番の初めに拠点で補給される）
    can_fire_main: bool,
    is_capturer: bool,
    on_enemy_prod: bool,
}

/// 全未行動ユニットの評価に使う共有コンテキスト。
struct BridgeTacticsCtx<'a> {
    world: &'a World,
    front: &'a SingleBridgeFront,
    board: &'a TacticalBoard,
    blockade: &'a EnemyProductionBlockade,
    own_prod_set: HashSet<GridPosition>,
    enemies: Vec<EnemyInfo>,
    unacted: Vec<UnitState>,
    all_own_positions: Vec<(Entity, GridPosition, bool, u32, bool)>,
}

impl<'a> BridgeTacticsCtx<'a> {
    fn enemy_by_entity(&self, entity: Entity) -> Option<&EnemyInfo> {
        self.enemies.iter().find(|e| e.entity == entity)
    }

    fn reachable(&self, unit: &UnitState) -> Vec<GridPosition> {
        calculate_reachable_tiles(
            &self.board.map,
            &self.board.occupancy,
            (unit.position.x, unit.position.y),
            unit.stats.movement_type,
            unit.stats.max_movement,
            unit.fuel,
            self.board.player_id,
            unit.stats.unit_type,
            &self.board.registry,
        )
        .into_iter()
        .map(|(x, y)| GridPosition { x, y })
        .collect()
    }

    fn dist(&self, a: GridPosition, b: GridPosition) -> u32 {
        self.board.map.distance(a.x, a.y, b.x, b.y)
    }

    fn terrain_def(&self, pos: GridPosition) -> u32 {
        self.board
            .map
            .get_terrain(pos.x, pos.y)
            .map_or(0, |t| self.board.registry.get_terrain_defense_bonus(t))
    }

    fn incoming_dmg(&self, unit_type: UnitType, pos: GridPosition) -> u32 {
        expected_incoming_damage(
            &self.board.map,
            (pos.x, pos.y),
            unit_type,
            self.terrain_def(pos),
            &self.board.enemies,
            &self.board.damage_chart,
            &self.board.registry,
        )
    }

    fn indirect_only_incoming_dmg(&self, unit_type: UnitType, pos: GridPosition) -> u32 {
        indirect_fire_expected_damage(
            &self.board.map,
            (pos.x, pos.y),
            unit_type,
            self.terrain_def(pos),
            &self.board.enemies,
            &self.board.damage_chart,
            &self.board.registry,
        )
    }

    /// 乱数上乗せなしの基礎ダメージ（確定撃破判定用）。
    fn min_attack_damage(
        &self,
        unit: &UnitState,
        target_entity: Entity,
        from: GridPosition,
    ) -> u32 {
        let (Some(def_stats), Some(def_pos)) = (
            self.world.get::<UnitStats>(target_entity),
            self.world.get::<GridPosition>(target_entity),
        ) else {
            return 0;
        };
        let dist = self.dist(from, *def_pos);
        get_detailed_expected_damage(
            &unit.stats,
            unit.hp,
            unit.ammo,
            def_stats,
            self.terrain_def(*def_pos),
            dist,
            &self.board.registry,
            &self.board.damage_chart,
            false,
        )
        .map_or(0, |(dmg, _)| dmg)
    }

    /// 敵橋頭堡の中心目標（地上生産施設を優先）。
    fn bridgehead_target(&self) -> GridPosition {
        self.front
            .enemy_bridgehead
            .iter()
            .copied()
            .find(|pos| {
                self.property_terrain(*pos)
                    .is_some_and(|t| is_ground_production_terrain(&self.board.registry, t))
            })
            .or_else(|| self.front.enemy_bridgehead.first().copied())
            .unwrap_or(self.front.enemy_capital)
    }

    /// 未行動の自軍直接部隊が1ターンで敵橋頭堡へ飛び込める発射台に待機しているか。
    fn has_unacted_direct_at_launch_pad(&self) -> bool {
        let bh = self.bridgehead_target();
        self.unacted.iter().any(|u| {
            !u.stats.can_capture
                && u.stats.min_range <= 1
                && u.hp >= HEALTHY_FOLLOWER_MIN_HP
                && self.dist(u.position, bh) <= u.stats.max_movement
        })
    }

    /// 敵首都を空けるべきか（未行動の自軍占領役が敵首都の移動範囲内にいるか）。
    fn should_vacate_enemy_capital(&self) -> bool {
        self.unacted.iter().any(|u| {
            u.stats.can_capture
                && self.dist(u.position, self.front.enemy_capital) <= u.stats.max_movement
        })
    }

    /// 味方占領部隊が現在敵首都を占領中（敵首都マスに滞在）か。
    fn has_ally_capturing_enemy_capital(&self) -> bool {
        self.all_own_positions
            .iter()
            .any(|&(_, pos, is_cap, _, _)| is_cap && pos == self.front.enemy_capital)
    }

    /// 敵ユニットが敵首都上の味方占領部隊を攻撃可能な位置にいるか。
    fn threatens_enemy_capital(&self, enemy: &EnemyInfo) -> bool {
        let cap = self.front.enemy_capital;
        let d = self.dist(enemy.pos, cap);
        if enemy.is_indirect {
            enemy.can_fire_main && (enemy.min_range..=enemy.max_range).contains(&d)
        } else {
            d <= enemy.max_movement.saturating_add(1)
        }
    }

    /// 他の未行動の健康な直接部隊が、指定の直接部隊より後ろ（敵首都から遠い）にいるか。
    fn has_healthy_direct_behind(&self, unit: &UnitState, min_hp: u32, min_gap: u32) -> bool {
        let my_dist = self.dist(unit.position, self.front.enemy_capital);
        self.unacted.iter().any(|other| {
            other.entity != unit.entity
                && !other.stats.can_capture
                && other.stats.min_range <= 1
                && other.hp >= min_hp
                && other.hp >= unit.hp.saturating_add(min_gap)
                && self.dist(other.position, self.front.enemy_capital) > my_dist
        })
    }

    /// 未行動の自軍直接部隊が、敵を残りHP `remaining_hp` で確定撃破できるか。
    fn unacted_direct_can_sure_kill_after_chip(
        &self,
        enemy: &EnemyInfo,
        remaining_hp: u32,
    ) -> bool {
        if remaining_hp == 0 {
            return true;
        }
        self.unacted.iter().any(|ally| {
            if ally.stats.can_capture || ally.stats.min_range > 1 {
                return false;
            }
            if self.dist(ally.position, enemy.pos) > ally.stats.max_movement + 1 {
                return false;
            }
            let adj = self
                .board
                .map
                .get_adjacent(enemy.pos.x, enemy.pos.y)
                .into_iter()
                .next()
                .map(|(x, y)| GridPosition { x, y })
                .unwrap_or(ally.position);
            self.min_attack_damage(ally, enemy.entity, adj) >= remaining_hp
        })
    }

    fn is_own_prod(&self, pos: GridPosition) -> bool {
        self.own_prod_set.contains(&pos)
    }

    fn property_terrain(&self, pos: GridPosition) -> Option<Terrain> {
        self.board
            .properties
            .iter()
            .find(|(p, _, _)| *p == pos)
            .map(|(_, t, _)| *t)
    }

    fn is_occupied_by_other(&self, actor: Entity, pos: GridPosition) -> bool {
        self.all_own_positions
            .iter()
            .any(|&(e, p, ..)| e != actor && p == pos)
            || self.enemies.iter().any(|e| e.pos == pos)
    }

    fn enemy_on_corridor(&self) -> bool {
        self.enemies
            .iter()
            .any(|e| self.front.corridor_set.contains(&e.pos))
    }

    fn enemy_at_near_entry(&self) -> bool {
        let entry = self.front.near_entry();
        self.enemies.iter().any(|e| e.pos == entry)
    }

    fn enemy_on_near_side(&self) -> bool {
        self.enemies
            .iter()
            .any(|e| self.front.near_side.contains(&e.pos))
    }

    fn corridor_enemy_count(&self) -> usize {
        self.enemies
            .iter()
            .filter(|e| self.front.corridor_set.contains(&e.pos))
            .count()
    }

    fn has_bridge_plug(&self, exclude_entity: Option<Entity>) -> bool {
        self.all_own_positions.iter().any(|&(e, p, ..)| {
            Some(e) != exclude_entity
                && (self.front.corridor_set.contains(&p) || self.front.far_side.contains(&p))
        })
    }

    /// 橋の自陣寄り半分（序盤に軽歩兵で物理封鎖すべきゾーン）。
    fn corridor_plug_zone(&self) -> &[GridPosition] {
        let len = self.front.corridor.len();
        let end = (len / 2 + 1).min(len);
        &self.front.corridor[..end]
    }

    fn friendly_on_far(&self) -> bool {
        self.all_own_positions
            .iter()
            .any(|&(_, p, ..)| self.front.far_side.contains(&p))
    }

    fn friendly_direct_on_far_count(&self) -> usize {
        self.all_own_positions
            .iter()
            .filter(|&&(_, p, is_cap, _, is_ind)| {
                !is_cap && !is_ind && self.front.far_side.contains(&p)
            })
            .count()
    }

    fn friendly_direct_on_far(&self) -> bool {
        self.friendly_direct_on_far_count() > 0
    }

    fn has_any_friendly_direct_armor(&self) -> bool {
        self.all_own_positions
            .iter()
            .any(|&(_, _, is_cap, _, is_ind)| !is_cap && !is_ind)
    }

    fn enemy_has_long_indirect(&self) -> bool {
        self.board
            .enemies
            .iter()
            .any(|e| e.min_range > 1 && e.max_range >= 4)
    }

    fn has_other_unacted_launch_tank(&self, exclude: Entity) -> bool {
        let bh = self.bridgehead_target();
        self.unacted.iter().any(|ally| {
            ally.entity != exclude
                && !ally.stats.can_capture
                && ally.stats.min_range <= 1
                && ally.hp >= HEALTHY_FOLLOWER_MIN_HP
                && self.dist(ally.position, bh) <= ally.stats.max_movement
        })
    }

    fn friendly_armor_ahead(&self) -> bool {
        self.all_own_positions.iter().any(|&(_, p, is_cap, _, _)| {
            !is_cap && (self.front.corridor_set.contains(&p) || self.front.far_side.contains(&p))
        })
    }
}

/// 小規模単一橋マップでの当手番1手を決定する。
pub(crate) fn decide_action(
    world: &mut World,
    player_id: PlayerId,
    skip: &HashSet<Entity>,
) -> Option<(Entity, AiCommand)> {
    let front = SingleBridgeFront::observe_world(world, player_id)?;
    let (movable, occupancy) = movable_units_and_occupancy(world, player_id, skip, None);
    if movable.is_empty() {
        return None;
    }

    let board = TacticalBoard::observe(
        world,
        player_id,
        occupancy,
        SquadRoles::from_manager(SquadManager::default()),
    );
    let blockade = EnemyProductionBlockade::observe(&board);
    let own_prod_set: HashSet<GridPosition> = board.own_production_sites().collect();

    let mut unacted = Vec::with_capacity(movable.len());
    for entity in movable {
        if let Some(state) = UnitState::observe(world, &board, entity) {
            unacted.push(state);
        }
    }
    if unacted.is_empty() {
        return None;
    }
    unacted.sort_by_key(|u| (u.position.y, u.position.x));

    let mut all_own_positions = Vec::new();
    let mut enemies = Vec::new();
    for entity in world.iter_entities() {
        if entity.get::<crate::components::Transporting>().is_some() {
            continue;
        }
        let (Some(pos), Some(faction), Some(stats), Some(hp)) = (
            entity.get::<GridPosition>(),
            entity.get::<crate::components::Faction>(),
            entity.get::<UnitStats>(),
            entity.get::<Health>(),
        ) else {
            continue;
        };
        if hp.current == 0 {
            continue;
        }
        if faction.0 == player_id {
            all_own_positions.push((
                entity.id(),
                *pos,
                stats.can_capture,
                hp.current,
                stats.min_range > 1,
            ));
        } else {
            enemies.push(EnemyInfo {
                entity: entity.id(),
                pos: *pos,
                hp: hp.current,
                cost: stats.cost,
                min_range: stats.min_range,
                max_range: stats.max_range,
                max_movement: stats.max_movement,
                is_indirect: stats.min_range > 1,
                can_fire_main: entity
                    .get::<crate::components::Ammo>()
                    .is_none_or(|ammo| ammo.ammo1 > 0)
                    || crate::systems::turn_management::is_resupplied_at_turn_start(
                        &board.registry,
                        stats.unit_type,
                        faction.0,
                        *pos,
                        board.properties.iter().copied(),
                    ),
                is_capturer: stats.can_capture,
                on_enemy_prod: blockade.sites.contains(pos),
            });
        }
    }
    enemies.sort_by_key(|e| (e.pos.y, e.pos.x));

    let ctx = BridgeTacticsCtx {
        world,
        front: &front,
        board: &board,
        blockade: &blockade,
        own_prod_set,
        enemies,
        unacted,
        all_own_positions,
    };

    if let Some(action) = phase0_capital_capture_and_vacate(&ctx) {
        return Some(action);
    }
    if let Some(action) = phase1_near_side_captures(&ctx) {
        return Some(action);
    }
    if let Some(action) = phase2_far_captures_and_blockade_hold(&ctx) {
        return Some(action);
    }
    if let Some(action) = phase3_indirect_prefire(&ctx) {
        return Some(action);
    }
    if let Some(action) = phase3_5_vacate_bridge_for_armor(&ctx) {
        return Some(action);
    }
    if let Some(action) = phase4_direct_spearhead(&ctx) {
        return Some(action);
    }
    // 橋プラグ歩兵を間接移動より先に配置・死守し、脇砲座の直接脅威遮断を成立させる。
    if let Some(action) = phase4_5_bridge_plug_infantry(&ctx) {
        return Some(action);
    }
    if let Some(action) = phase5_indirect_position_and_resupply(&ctx) {
        return Some(action);
    }
    if let Some(action) = phase6_remaining_capturers(&ctx) {
        return Some(action);
    }
    phase7_fallback(&ctx)
}

/// Phase 0: 敵首都を今ターン占領できるなら即実行。占領役が届く位置にいるのに味方非占領役が
/// 敵首都を塞いでいる場合は退避・攻撃で空ける。
fn phase0_capital_capture_and_vacate(ctx: &BridgeTacticsCtx<'_>) -> Option<(Entity, AiCommand)> {
    let cap = ctx.front.enemy_capital;
    for unit in ctx.unacted.iter().filter(|u| u.stats.can_capture) {
        if ctx.reachable(unit).contains(&cap) {
            let targets = ctx.board.action_targets.action_targets_at(
                unit.entity,
                &unit.stats,
                cap,
                cap != unit.position,
            );
            if targets.can_capture {
                return Some((unit.entity, AiCommand::Capture { target_pos: cap }));
            }
        }
    }

    if ctx.should_vacate_enemy_capital()
        && let Some(blocker) = ctx
            .unacted
            .iter()
            .find(|u| !u.stats.can_capture && u.position == cap)
    {
        let mut best: Option<((u8, i32, u32), AiCommand)> = None;
        for dest in ctx.reachable(blocker) {
            if dest == cap {
                continue;
            }
            let targets = ctx.board.action_targets.action_targets_at(
                blocker.entity,
                &blocker.stats,
                dest,
                true,
            );
            for &enemy_entity in &targets.attackable_targets {
                let exchange = evaluate_attack_exchange(
                    ctx.world,
                    blocker.entity,
                    enemy_entity,
                    dest,
                    &ctx.board.damage_chart,
                )
                .unwrap_or_default();
                let is_block = u8::from(
                    ctx.front.far_side.contains(&dest) && ctx.blockade.sites.contains(&dest),
                );
                let score = (
                    2 + is_block,
                    exchange.damage_value_dealt as i32 - exchange.counter_value_received as i32,
                    std::cmp::Reverse(ctx.dist(dest, cap)).0,
                );
                if best.as_ref().is_none_or(|(s, _)| score > *s) {
                    best = Some((
                        score,
                        AiCommand::Attack {
                            target_pos: dest,
                            target_entity: enemy_entity,
                        },
                    ));
                }
            }
            if targets.can_wait {
                let tier = u8::from(
                    ctx.front.far_side.contains(&dest) && ctx.blockade.sites.contains(&dest),
                );
                let incoming = ctx.incoming_dmg(blocker.stats.unit_type, dest);
                let score = (
                    tier,
                    -(incoming as i32),
                    std::cmp::Reverse(ctx.dist(dest, cap)).0,
                );
                if best.as_ref().is_none_or(|(s, _)| score > *s) {
                    best = Some((score, AiCommand::Wait { target_pos: dest }));
                }
            }
        }
        if let Some((_, cmd)) = best {
            return Some((blocker.entity, cmd));
        }
    }
    None
}

/// Phase 1: 自陣島の未所有物件を占領する（橋入口に最も近い拠点優先・後方歩兵を優先割当）。
fn phase1_near_side_captures(ctx: &BridgeTacticsCtx<'_>) -> Option<(Entity, AiCommand)> {
    for unit in ctx.unacted.iter().filter(|u| u.stats.can_capture) {
        if !ctx.front.near_side.contains(&unit.position) {
            continue;
        }
        let targets = ctx.board.action_targets.action_targets_at(
            unit.entity,
            &unit.stats,
            unit.position,
            false,
        );
        if targets.can_capture {
            return Some((
                unit.entity,
                AiCommand::Capture {
                    target_pos: unit.position,
                },
            ));
        }
    }

    let entry = ctx.front.near_entry();
    let mut open_near: Vec<GridPosition> = ctx
        .board
        .unowned_properties()
        .filter(|pos| {
            ctx.front.near_side.contains(pos)
                && !ctx.all_own_positions.iter().any(|&(_, p, ..)| p == *pos)
                && !ctx.enemies.iter().any(|e| e.pos == *pos)
        })
        .collect();
    open_near.sort_by_key(|pos| (ctx.dist(*pos, entry), pos.y, pos.x));
    if open_near.is_empty() {
        return None;
    }

    for &prop in &open_near {
        if let Some(unit) = ctx
            .unacted
            .iter()
            .filter(|u| u.stats.can_capture && ctx.front.near_side.contains(&u.position))
            .filter(|u| ctx.reachable(u).contains(&prop))
            .max_by_key(|u| {
                (
                    ctx.dist(u.position, entry),
                    std::cmp::Reverse(ctx.dist(u.position, prop)),
                    std::cmp::Reverse((u.position.y, u.position.x)),
                )
            })
        {
            let targets = ctx.board.action_targets.action_targets_at(
                unit.entity,
                &unit.stats,
                prop,
                prop != unit.position,
            );
            if targets.can_capture {
                return Some((unit.entity, AiCommand::Capture { target_pos: prop }));
            }
        }
    }

    let mut best_approach: Option<((u32, bool, u32), Entity, GridPosition)> = None;
    for unit in ctx
        .unacted
        .iter()
        .filter(|u| u.stats.can_capture && ctx.front.near_side.contains(&u.position))
    {
        let cur_best_dist = open_near
            .iter()
            .map(|&p| ctx.dist(unit.position, p))
            .min()
            .unwrap_or(u32::MAX);
        for dest in ctx.reachable(unit) {
            if !ctx.front.near_side.contains(&dest) {
                continue;
            }
            let targets = ctx.board.action_targets.action_targets_at(
                unit.entity,
                &unit.stats,
                dest,
                dest != unit.position,
            );
            if !targets.can_wait {
                continue;
            }
            let Some((best_prop, new_dist)) = open_near
                .iter()
                .map(|&p| (p, ctx.dist(dest, p)))
                .min_by_key(|&(p, d)| (d, ctx.dist(p, entry), p.y, p.x))
            else {
                continue;
            };
            if new_dist >= cur_best_dist
                && (!ctx.is_own_prod(unit.position) || dest == unit.position)
            {
                continue;
            }
            let key = (new_dist, ctx.is_own_prod(dest), ctx.dist(best_prop, entry));
            if best_approach.as_ref().is_none_or(|(k, _, _)| key < *k) {
                best_approach = Some((key, unit.entity, dest));
            }
        }
    }
    best_approach.map(|(_, entity, dest)| (entity, AiCommand::Wait { target_pos: dest }))
}

/// Phase 2: 敵島の未所有物件を占領し、すでに敵生産口にいる非占領役は奥へ進めるか封鎖維持する。
fn phase2_far_captures_and_blockade_hold(
    ctx: &BridgeTacticsCtx<'_>,
) -> Option<(Entity, AiCommand)> {
    let cap = ctx.front.enemy_capital;
    let mut best_cap: Option<((u8, u32), Entity, GridPosition)> = None;
    for unit in ctx.unacted.iter().filter(|u| u.stats.can_capture) {
        for dest in ctx.reachable(unit) {
            if !ctx.front.far_side.contains(&dest) {
                continue;
            }
            let targets = ctx.board.action_targets.action_targets_at(
                unit.entity,
                &unit.stats,
                dest,
                dest != unit.position,
            );
            if !targets.can_capture {
                continue;
            }
            let terrain = ctx.property_terrain(dest);
            let prio = if dest == cap {
                3
            } else if terrain.is_some_and(|t| ctx.board.registry.is_production_facility(t.as_str()))
            {
                2
            } else {
                1
            };
            let key = (prio, std::cmp::Reverse(ctx.dist(dest, cap)).0);
            if best_cap.as_ref().is_none_or(|(k, _, _)| key > *k) {
                best_cap = Some((key, unit.entity, dest));
            }
        }
    }
    if let Some((_, entity, dest)) = best_cap {
        return Some((entity, AiCommand::Capture { target_pos: dest }));
    }

    let vacate_cap = ctx.should_vacate_enemy_capital();
    let entry = ctx.front.near_entry();
    let far_direct_count = ctx.friendly_direct_on_far_count();
    for unit in ctx.unacted.iter().filter(|u| !u.stats.can_capture) {
        if !ctx.front.far_side.contains(&unit.position)
            || !ctx.blockade.sites.contains(&unit.position)
            || (vacate_cap && unit.position == cap)
        {
            continue;
        }
        let cur_cap_dist = ctx.dist(unit.position, cap);
        let cur_bridge_dist = ctx.dist(unit.position, entry);
        if unit.hp >= BLOCKADE_ADVANCE_MIN_HP {
            let mut deeper_best: Option<((u8, u8, u32, i32), AiCommand)> = None;
            let on_bridgehead = ctx.front.enemy_bridgehead_set.contains(&unit.position);
            let ally_waiting_on_corridor = on_bridgehead
                && (ctx.has_unacted_direct_at_launch_pad()
                    || ctx.unacted.iter().any(|ally| {
                        ally.entity != unit.entity
                            && !ally.stats.can_capture
                            && ally.stats.min_range <= 1
                            && ally.hp >= HEALTHY_FOLLOWER_MIN_HP
                            && ctx.front.corridor_set.contains(&ally.position)
                    }));
            for dest in ctx.reachable(unit) {
                let is_deeper_blockade = ctx.front.far_side.contains(&dest)
                    && ctx.blockade.sites.contains(&dest)
                    && dest != unit.position
                    && (ctx.dist(dest, cap) < cur_cap_dist
                        || (ctx.dist(dest, cap) <= cur_cap_dist
                            && ctx.dist(dest, entry) > cur_bridge_dist));
                let is_exit_clearing_attack = ally_waiting_on_corridor
                    && dest != unit.position
                    && ctx.front.far_side.contains(&dest);
                let can_hunt_indirect = far_direct_count >= FAR_INFANTRY_ESCORT_MIN_ARMOR
                    && dest != unit.position
                    && ctx.front.far_side.contains(&dest);
                if !is_deeper_blockade && !is_exit_clearing_attack && !can_hunt_indirect {
                    continue;
                }
                let targets = ctx.board.action_targets.action_targets_at(
                    unit.entity,
                    &unit.stats,
                    dest,
                    true,
                );
                let rev_dist = std::cmp::Reverse(ctx.dist(dest, cap)).0;
                for &enemy_entity in &targets.attackable_targets {
                    let Some(enemy) = ctx.enemy_by_entity(enemy_entity) else {
                        continue;
                    };
                    let exchange = evaluate_attack_exchange(
                        ctx.world,
                        unit.entity,
                        enemy_entity,
                        dest,
                        &ctx.board.damage_chart,
                    )
                    .unwrap_or_default();
                    let min_dmg = ctx.min_attack_damage(unit, enemy_entity, dest);
                    let lethal = min_dmg >= enemy.hp;
                    if !is_deeper_blockade
                        && !is_exit_clearing_attack
                        && !(enemy.is_indirect && lethal)
                    {
                        continue;
                    }
                    if lethal
                        || enemy.is_indirect
                        || exchange.is_favorable_matchup()
                        || exchange.expected_counter_damage < unit.hp
                    {
                        let margin = i32::from(lethal && !enemy.is_capturer) * 20_000
                            + exchange.damage_value_dealt as i32
                            - exchange.counter_value_received as i32;
                        let prio = if is_deeper_blockade {
                            5
                        } else if can_hunt_indirect && enemy.is_indirect && lethal {
                            3
                        } else {
                            2
                        };
                        let key = (prio, u8::from(enemy.is_indirect), rev_dist, margin);
                        if deeper_best.as_ref().is_none_or(|(k, _)| key > *k) {
                            deeper_best = Some((
                                key,
                                AiCommand::Attack {
                                    target_pos: dest,
                                    target_entity: enemy_entity,
                                },
                            ));
                        }
                    }
                }
                if is_deeper_blockade && targets.can_wait {
                    let key = (4, 0, rev_dist, ctx.dist(dest, entry) as i32);
                    if deeper_best.as_ref().is_none_or(|(k, _)| key > *k) {
                        deeper_best = Some((key, AiCommand::Wait { target_pos: dest }));
                    }
                }
            }
            if let Some((_, cmd)) = deeper_best {
                return Some((unit.entity, cmd));
            }
        }

        let targets = ctx.board.action_targets.action_targets_at(
            unit.entity,
            &unit.stats,
            unit.position,
            false,
        );
        let ally_capturing_cap = ctx.has_ally_capturing_enemy_capital();
        let mut best_atk: Option<((u8, i32), Entity)> = None;
        for &enemy_entity in &targets.attackable_targets {
            let Some(enemy) = ctx.enemy_by_entity(enemy_entity) else {
                continue;
            };
            let exchange = evaluate_attack_exchange(
                ctx.world,
                unit.entity,
                enemy_entity,
                unit.position,
                &ctx.board.damage_chart,
            )
            .unwrap_or_default();
            let min_dmg = ctx.min_attack_damage(unit, enemy_entity, unit.position);
            let lethal = min_dmg >= enemy.hp;
            let protects_cap = ally_capturing_cap && ctx.threatens_enemy_capital(enemy);
            if lethal
                || enemy.is_indirect
                || enemy.on_enemy_prod
                || exchange.is_favorable_matchup()
                || (protects_cap && exchange.expected_counter_damage < unit.hp)
            {
                let tier = u8::from(enemy.is_indirect) * 4
                    + u8::from(lethal && !enemy.is_capturer) * 2
                    + u8::from(lethal);
                let margin = exchange.damage_value_dealt as i32
                    - exchange.counter_value_received as i32
                    + i32::from(protects_cap) * 25_000;
                let key = (tier, margin);
                if best_atk.as_ref().is_none_or(|(k, _)| key > *k) {
                    best_atk = Some((key, enemy_entity));
                }
            }
        }
        if let Some((_, enemy_entity)) = best_atk {
            return Some((
                unit.entity,
                AiCommand::Attack {
                    target_pos: unit.position,
                    target_entity: enemy_entity,
                },
            ));
        }

        let incoming = ctx.incoming_dmg(unit.stats.unit_type, unit.position);
        if unit.hp >= BLOCKADE_HOLD_MIN_HP || incoming < unit.hp {
            return Some((
                unit.entity,
                AiCommand::Wait {
                    target_pos: unit.position,
                },
            ));
        }
    }
    None
}

/// Phase 3: 間接部隊がその場から先制射撃してZOCを排除・削り込む。
/// 不動砲台は絶対に射撃をスキップしない。
fn phase3_indirect_prefire(ctx: &BridgeTacticsCtx<'_>) -> Option<(Entity, AiCommand)> {
    let entry = ctx.front.near_entry();
    let launch_ready = ctx.has_unacted_direct_at_launch_pad();
    let bh_target = ctx.bridgehead_target();
    type IndirectShotCandidate = ((u8, i32, u32), Entity, GridPosition, Entity);
    let mut best_shot: Option<IndirectShotCandidate> = None;

    for unit in ctx
        .unacted
        .iter()
        .filter(|u| u.stats.min_range > 1 && u.ammo.0 > 0)
    {
        let targets = ctx.board.action_targets.action_targets_at(
            unit.entity,
            &unit.stats,
            unit.position,
            false,
        );
        if targets.attackable_targets.is_empty() {
            continue;
        }

        let is_immobile = unit.stats.max_movement <= IMMOBILE_MAX_MOVEMENT;
        if !is_immobile {
            // 機動間接が自陣生産口上で、橋上／自陣に射程内の敵が1体もおらず安全な脇砲座へ行けるなら先に移動する。
            let can_hit_front = targets.attackable_targets.iter().any(|&ee| {
                ctx.enemy_by_entity(ee).is_some_and(|e| {
                    ctx.front.corridor_set.contains(&e.pos) || ctx.front.near_side.contains(&e.pos)
                })
            });
            if ctx.is_own_prod(unit.position)
                && !can_hit_front
                && ctx.reachable(unit).into_iter().any(|dest| {
                    ctx.front.flank_batteries.contains(&dest)
                        && dest != unit.position
                        && !ctx.is_occupied_by_other(unit.entity, dest)
                        && ctx.incoming_dmg(unit.stats.unit_type, dest)
                            < unit.hp.saturating_mul(INDIRECT_SAFE_DAMAGE_PCT) / 100
                })
            {
                continue;
            }

            // 敵直接部隊が隣接し、背後に未行動直接部隊がいて安全に退避できるなら移動を優先。
            let adj_enemy_direct = ctx
                .enemies
                .iter()
                .any(|e| !e.is_indirect && ctx.dist(unit.position, e.pos) == 1);
            let ally_direct_behind = ctx.unacted.iter().any(|ally| {
                !ally.stats.can_capture
                    && ally.stats.min_range <= 1
                    && ctx.front.near_side.contains(&ally.position)
            });
            let has_safe_escape = ctx.reachable(unit).into_iter().any(|dest| {
                dest != unit.position
                    && !ctx.is_own_prod(dest)
                    && !ctx.is_occupied_by_other(unit.entity, dest)
                    && ctx.incoming_dmg(unit.stats.unit_type, dest)
                        < unit.hp.saturating_mul(INDIRECT_SAFE_DAMAGE_PCT) / 100
            });
            if adj_enemy_direct && ally_direct_behind && has_safe_escape {
                continue;
            }
        }

        for &enemy_entity in &targets.attackable_targets {
            let Some(enemy) = ctx.enemy_by_entity(enemy_entity) else {
                continue;
            };
            let exchange = evaluate_attack_exchange(
                ctx.world,
                unit.entity,
                enemy_entity,
                unit.position,
                &ctx.board.damage_chart,
            )
            .unwrap_or_default();
            if exchange.expected_damage == 0 {
                continue;
            }
            let min_dmg = ctx.min_attack_damage(unit, enemy_entity, unit.position);
            let lethal = min_dmg >= enemy.hp;
            let on_corridor = ctx.front.corridor_set.contains(&enemy.pos);
            let on_near_or_corridor = on_corridor || ctx.front.near_side.contains(&enemy.pos);
            let on_bridgehead_or_prod =
                ctx.front.enemy_bridgehead_set.contains(&enemy.pos) || enemy.on_enemy_prod;
            let on_far = ctx.front.far_side.contains(&enemy.pos);

            let is_exposed_heavy_indirect = !ctx.enemy_on_near_side()
                && enemy.is_indirect
                && enemy.cost >= HIGH_VALUE_ENEMY_COST
                && (!enemy.on_enemy_prod || enemy.hp <= COUNTER_BATTERY_VULNERABLE_MAX_HP);

            // 発射台に中戦車がいるときは、橋上・敵橋頭堡都市の確定撃破を最優先してZOCを一掃する。
            let tier = if lethal && launch_ready && (on_corridor || enemy.pos == bh_target) {
                INDIRECT_TIER_KILL_LAUNCH_CLEAR
            } else if lethal && (on_near_or_corridor || is_exposed_heavy_indirect) {
                INDIRECT_TIER_KILL_NEAR_OR_CORRIDOR
            } else if (lethal && on_bridgehead_or_prod) || is_exposed_heavy_indirect {
                INDIRECT_TIER_KILL_BRIDGEHEAD_OR_PROD
            } else if on_near_or_corridor {
                INDIRECT_TIER_CHIP_NEAR_OR_CORRIDOR
            } else if on_bridgehead_or_prod || on_far {
                INDIRECT_TIER_CHIP_BRIDGEHEAD_OR_FAR
            } else {
                INDIRECT_TIER_OTHER
            };

            let rem_hp = enemy.hp.saturating_sub(min_dmg);
            let enables_kill_bonus =
                if !lethal && ctx.unacted_direct_can_sure_kill_after_chip(enemy, rem_hp) {
                    20_000
                } else {
                    0
                };
            let artillery_bonus = if enemy.is_indirect { 8_000 } else { 0 };
            let prod_bonus = if enemy.on_enemy_prod { 6_000 } else { 0 };
            let bh_bonus = if enemy.pos == bh_target { 5_000 } else { 0 };
            let exposed_counter_battery_bonus = if is_exposed_heavy_indirect && !enemy.on_enemy_prod
            {
                COUNTER_BATTERY_EXPOSED_BONUS
            } else {
                0
            };
            let cap_guard_bonus =
                if ctx.has_ally_capturing_enemy_capital() && ctx.threatens_enemy_capital(enemy) {
                    15_000
                } else {
                    0
                };
            let dmg_value = exchange.damage_value_dealt as i32;
            let score = dmg_value
                + enables_kill_bonus
                + artillery_bonus
                + prod_bonus
                + bh_bonus
                + exposed_counter_battery_bonus
                + cap_guard_bonus;
            let tie_dist = std::cmp::Reverse(ctx.dist(enemy.pos, entry)).0;
            let key = (tier, score, tie_dist);
            if best_shot.as_ref().is_none_or(|(k, _, _, _)| key > *k) {
                best_shot = Some((key, unit.entity, unit.position, enemy_entity));
            }
        }
    }

    best_shot.map(|(_, shooter, pos, target)| {
        (
            shooter,
            AiCommand::Attack {
                target_pos: pos,
                target_entity: target,
            },
        )
    })
}

/// Phase 3.5: 橋上の歩兵プラグ役を、背後の健康な直接戦闘部隊が実際に安全に入れる場合だけ退避させる。
fn phase3_5_vacate_bridge_for_armor(ctx: &BridgeTacticsCtx<'_>) -> Option<(Entity, AiCommand)> {
    let cap = ctx.front.enemy_capital;
    let enemy_near = ctx.enemy_on_near_side() || ctx.enemy_at_near_entry();
    for unit in ctx
        .unacted
        .iter()
        .filter(|u| u.stats.can_capture && ctx.front.corridor_set.contains(&u.position))
    {
        let my_cap_dist = ctx.dist(unit.position, cap);
        let enemy_ahead_adjacent = ctx.enemies.iter().any(|e| {
            ctx.dist(unit.position, e.pos) == 1
                && (ctx.front.corridor_set.contains(&e.pos)
                    || ctx.front.enemy_bridgehead_set.contains(&e.pos))
                && ctx.dist(e.pos, cap) < my_cap_dist
        });
        if !enemy_ahead_adjacent {
            continue;
        }
        // 背後の健康な直接部隊が、敵島へ抜けられるか、橋マスが敵砲台射程外か、自陣防衛のときだけ交代する。
        let healthy_armor_wants_tile = ctx.unacted.iter().any(|ally| {
            if ally.entity == unit.entity
                || ally.stats.can_capture
                || ally.stats.min_range > 1
                || ally.hp < HEALTHY_FOLLOWER_MIN_HP
                || ctx.dist(ally.position, unit.position) > ally.stats.max_movement
            {
                return false;
            }
            let safe_from_ind = ctx.indirect_only_incoming_dmg(ally.stats.unit_type, unit.position)
                < CORRIDOR_LETHAL_INDIRECT_DMG;
            let reaches_far = ctx
                .front
                .enemy_bridgehead
                .iter()
                .any(|&bh| ctx.dist(ally.position, bh) <= ally.stats.max_movement);
            safe_from_ind || enemy_near || (reaches_far && ctx.corridor_enemy_count() <= 1)
        });
        if !healthy_armor_wants_tile {
            continue;
        }

        let mut best: Option<((bool, bool, i32), GridPosition)> = None;
        for dest in ctx.reachable(unit) {
            if dest == unit.position {
                continue;
            }
            let targets =
                ctx.board
                    .action_targets
                    .action_targets_at(unit.entity, &unit.stats, dest, true);
            if !targets.can_wait {
                continue;
            }
            let non_prod = !ctx.is_own_prod(dest);
            let off_corridor = !ctx.front.corridor_set.contains(&dest);
            let incoming = ctx.incoming_dmg(unit.stats.unit_type, dest);
            let score = ctx.terrain_def(dest) as i32 * 5 - incoming as i32;
            let key = (non_prod, off_corridor, score);
            if best.as_ref().is_none_or(|(k, _)| key > *k) {
                best = Some((key, dest));
            }
        }
        if let Some((_, dest)) = best {
            return Some((unit.entity, AiCommand::Wait { target_pos: dest }));
        }
    }
    None
}

/// Phase 4: 直接突破部隊（敵首都に近い順＝前衛から順）。
/// 敵砲台の射程内の橋マスでの餌殴り・待機を避け、安全な発射台から敵島死角へ1ターンで飛び込む。
fn phase4_direct_spearhead(ctx: &BridgeTacticsCtx<'_>) -> Option<(Entity, AiCommand)> {
    let cap = ctx.front.enemy_capital;
    let entry = ctx.front.near_entry();
    let bh_target = ctx.bridgehead_target();
    let mut directs: Vec<&UnitState> = ctx
        .unacted
        .iter()
        .filter(|u| !u.stats.can_capture && u.stats.min_range <= 1)
        .collect();
    if directs.is_empty() {
        return None;
    }
    directs.sort_by_key(|u| (ctx.dist(u.position, cap), u.position.y, u.position.x));
    let unit = directs[0];

    let is_clogger = ctx.front.corridor_set.contains(&unit.position)
        && unit.hp < CORRIDOR_CLOGGER_MAX_HP
        && ctx.has_healthy_direct_behind(unit, HEALTHY_FOLLOWER_MIN_HP, HEALTHY_FOLLOWER_HP_GAP);
    let has_fresh_backup = ctx.has_healthy_direct_behind(unit, CORRIDOR_FRESH_BACKUP_HP, 0);
    let corridor_enemies = ctx.corridor_enemy_count();

    let advance_goal = ctx
        .blockade
        .sites
        .iter()
        .copied()
        .filter(|pos| {
            ctx.front.far_side.contains(pos) && !ctx.is_occupied_by_other(unit.entity, *pos)
        })
        .min_by_key(|pos| {
            (
                ctx.dist(unit.position, *pos),
                ctx.dist(*pos, cap),
                pos.y,
                pos.x,
            )
        })
        .unwrap_or(cap);

    let reachable = ctx.reachable(unit);
    let has_safe_non_prod_wait = reachable.iter().any(|&dest| {
        !ctx.is_own_prod(dest)
            && ctx.indirect_only_incoming_dmg(unit.stats.unit_type, dest)
                < CORRIDOR_LETHAL_INDIRECT_DMG
            && ctx.incoming_dmg(unit.stats.unit_type, dest) < unit.hp
            && ctx
                .board
                .action_targets
                .action_targets_at(unit.entity, &unit.stats, dest, dest != unit.position)
                .can_wait
    });
    let has_any_non_prod_wait = reachable.iter().any(|&dest| {
        !ctx.is_own_prod(dest)
            && ctx
                .board
                .action_targets
                .action_targets_at(unit.entity, &unit.stats, dest, dest != unit.position)
                .can_wait
    });

    let mut best: Option<((u8, i32, i32), AiCommand)> = None;
    let mut consider = |key: (u8, i32, i32), cmd: AiCommand| {
        if best.as_ref().is_none_or(|(k, _)| key > *k) {
            best = Some((key, cmd));
        }
    };

    for dest in reachable {
        let is_moved = dest != unit.position;
        let targets =
            ctx.board
                .action_targets
                .action_targets_at(unit.entity, &unit.stats, dest, is_moved);
        let on_far = ctx.front.far_side.contains(&dest);
        let on_corridor = ctx.front.corridor_set.contains(&dest);
        let on_own_prod = ctx.is_own_prod(dest);
        let incoming = ctx.incoming_dmg(unit.stats.unit_type, dest);
        let ind_dmg = ctx.indirect_only_incoming_dmg(unit.stats.unit_type, dest);
        let dist_cap = ctx.dist(dest, cap) as i32;
        let non_prod_bonus = if on_own_prod { -100_000 } else { 0 };

        // Tier 5: 敵島生産口ブロック（敵砲台の死角最深部・橋から遠い奥施設へ飛び込む）
        if on_far
            && ctx.blockade.sites.contains(&dest)
            && (unit.hp >= BLOCKADE_ADVANCE_MIN_HP || is_clogger)
        {
            let deep_score = 10_000 - dist_cap * 100 + ctx.dist(dest, entry) as i32 * 20;
            for &enemy_entity in &targets.attackable_targets {
                let Some(enemy) = ctx.enemy_by_entity(enemy_entity) else {
                    continue;
                };
                let exchange = evaluate_attack_exchange(
                    ctx.world,
                    unit.entity,
                    enemy_entity,
                    dest,
                    &ctx.board.damage_chart,
                )
                .unwrap_or_default();
                let min_dmg = ctx.min_attack_damage(unit, enemy_entity, dest);
                let lethal = min_dmg >= enemy.hp;
                if lethal
                    || enemy.is_indirect
                    || exchange.is_favorable_matchup()
                    || exchange.expected_counter_damage < unit.hp
                {
                    let atk_score = 500
                        + i32::from(enemy.is_indirect) * 600
                        + i32::from(lethal && !enemy.is_capturer) * 400
                        + i32::from(lethal) * 100
                        + (exchange.damage_value_dealt as i32
                            - exchange.counter_value_received as i32)
                            / 10;
                    consider(
                        (DIRECT_TIER_BLOCKADE, deep_score, atk_score),
                        AiCommand::Attack {
                            target_pos: dest,
                            target_entity: enemy_entity,
                        },
                    );
                }
            }
            if targets.can_wait {
                consider(
                    (DIRECT_TIER_BLOCKADE, deep_score, 0),
                    AiCommand::Wait { target_pos: dest },
                );
            }
        }

        // Tier 4: 確定撃破 / ZOC排除 / 高価値攻撃 / 敵島味方増援突破
        for &enemy_entity in &targets.attackable_targets {
            let Some(enemy) = ctx.enemy_by_entity(enemy_entity) else {
                continue;
            };
            let exchange = evaluate_attack_exchange(
                ctx.world,
                unit.entity,
                enemy_entity,
                dest,
                &ctx.board.damage_chart,
            )
            .unwrap_or_default();
            let min_dmg = ctx.min_attack_damage(unit, enemy_entity, dest);
            let lethal = min_dmg >= enemy.hp;
            let survives_counter = exchange.expected_counter_damage < unit.hp;

            if on_corridor && unit.hp < CORRIDOR_NON_LETHAL_MIN_HP && !lethal && has_fresh_backup {
                continue;
            }
            // 敵砲台の射程内の橋マスでの餌殴りを禁止（防衛・高価値確殺・突破直前確殺・味方増援突破のみ許可）。
            if on_corridor && ind_dmg >= CORRIDOR_LETHAL_INDIRECT_DMG {
                let is_defense = ctx.front.near_side.contains(&enemy.pos) || enemy.pos == entry;
                let is_high_value_kill = (enemy.cost >= HIGH_VALUE_ENEMY_COST || enemy.is_indirect)
                    && lethal
                    && survives_counter;
                let is_breakthrough_key = lethal
                    && survives_counter
                    && corridor_enemies <= 1
                    && (has_fresh_backup || ctx.has_other_unacted_launch_tank(unit.entity));
                let enemy_on_bh_or_far = ctx.front.enemy_bridgehead_set.contains(&enemy.pos)
                    || ctx.front.far_side.contains(&enemy.pos);
                let is_bridgehead_assault = enemy_on_bh_or_far
                    && survives_counter
                    && (lethal || exchange.is_favorable_matchup() || enemy.is_indirect)
                    && (ctx.friendly_on_far()
                        || (ctx.front.corridor.last().copied() == Some(dest)
                            && (has_fresh_backup
                                || ctx.has_other_unacted_launch_tank(unit.entity))));
                let is_reinforce_far = ctx.friendly_direct_on_far()
                    && survives_counter
                    && (lethal || exchange.is_favorable_matchup() || enemy.is_indirect);
                let is_light_indirect_push = !ctx.enemy_has_long_indirect()
                    && !enemy.is_capturer
                    && enemy.cost >= CORRIDOR_LIGHT_INDIRECT_KILL_MIN_COST
                    && lethal
                    && survives_counter
                    && ind_dmg.saturating_add(exchange.expected_counter_damage) < unit.hp;
                if !(is_defense
                    || is_high_value_kill
                    || is_breakthrough_key
                    || is_bridgehead_assault
                    || is_reinforce_far
                    || is_light_indirect_push)
                {
                    continue;
                }
            }

            let enemy_near_or_corridor = ctx.front.corridor_set.contains(&enemy.pos)
                || ctx.front.near_side.contains(&enemy.pos);
            let enemy_far = ctx.front.far_side.contains(&enemy.pos);
            let protects_cap =
                ctx.has_ally_capturing_enemy_capital() && ctx.threatens_enemy_capital(enemy);
            let accepted = (lethal && survives_counter)
                || (protects_cap && survives_counter)
                || (enemy_near_or_corridor
                    && (exchange.is_favorable_matchup()
                        || exchange.damage_value_dealt >= exchange.counter_value_received
                        || enemy.is_indirect))
                || (enemy_far
                    && (enemy.is_indirect
                        || exchange.is_favorable_matchup()
                        || (lethal && unit.hp >= FAR_LETHAL_ATTACK_MIN_HP)));
            if !accepted {
                continue;
            }
            let value_margin =
                exchange.damage_value_dealt as i32 - exchange.counter_value_received as i32;
            let priority = i32::from(protects_cap) * 25_000
                + i32::from(lethal && enemy_near_or_corridor) * 30_000
                + i32::from(enemy.is_indirect) * 20_000
                + i32::from(lethal) * 10_000
                + value_margin
                + non_prod_bonus;
            let pos_score = i32::from(on_far) * 500 - dist_cap * 20 + ctx.terrain_def(dest) as i32;
            consider(
                (DIRECT_TIER_ATTACK, priority, pos_score),
                AiCommand::Attack {
                    target_pos: dest,
                    target_entity: enemy_entity,
                },
            );
        }

        // Tier 3: 負傷先頭の橋退避・合流
        if is_clogger {
            for &merge_entity in &targets.mergeable_targets {
                let Some(ally_hp) = ctx.world.get::<Health>(merge_entity) else {
                    continue;
                };
                if !is_overflow_merge_without_refund(unit.hp, *ally_hp) {
                    consider(
                        (DIRECT_TIER_UNCLOG, 20_000, -dist_cap),
                        AiCommand::Merge {
                            target_pos: dest,
                            target_entity: merge_entity,
                        },
                    );
                }
            }
            if !on_corridor && targets.can_wait && !on_own_prod {
                let is_rear_repair = ctx.front.near_side.contains(&dest)
                    && Some(dest) != ctx.front.front_city
                    && ctx
                        .board
                        .own_repair_sites(&unit.stats)
                        .any(|site| site == dest);
                let unclog_score =
                    i32::from(on_far) * 15_000 + i32::from(is_rear_repair) * 10_000 + 5_000
                        - incoming as i32 * 50;
                consider(
                    (DIRECT_TIER_UNCLOG, unclog_score, -dist_cap),
                    AiCommand::Wait { target_pos: dest },
                );
            }
        }

        // Tier 2: 全力前進（敵島突入 > 安全な発射台待機 > 危険回避）
        if targets.can_wait {
            let dangerous_corridor = on_corridor
                && ind_dmg >= CORRIDOR_LETHAL_INDIRECT_DMG
                && (ctx.enemy_has_long_indirect() || ind_dmg >= unit.hp);
            if (on_own_prod && has_any_non_prod_wait)
                || ((incoming >= unit.hp || dangerous_corridor) && has_safe_non_prod_wait)
            {
                // 自軍生産口および敵砲台射程内の橋マスは安全な発射台があれば避ける。
            } else {
                let is_launch_pad = ctx.dist(dest, bh_target) <= unit.stats.max_movement;
                let zone_bonus = if on_far {
                    60_000
                } else if is_launch_pad {
                    25_000
                } else if on_corridor {
                    15_000
                } else if ctx.front.flank_batteries.contains(&dest) {
                    5_000
                } else {
                    0
                };
                let goal_dist = ctx.dist(dest, advance_goal) as i32;
                let primary = zone_bonus - goal_dist * 1_000 + non_prod_bonus;
                let secondary = -dist_cap * 50 + ctx.terrain_def(dest) as i32 - incoming as i32;
                consider(
                    (DIRECT_TIER_ADVANCE, primary, secondary),
                    AiCommand::Wait { target_pos: dest },
                );
            }
            consider(
                (DIRECT_TIER_FALLBACK, non_prod_bonus, -(incoming as i32)),
                AiCommand::Wait { target_pos: dest },
            );
        }
    }

    best.map(|(_, cmd)| (unit.entity, cmd))
}

/// Phase 4.5: 序盤の橋上軽歩兵プラグ＆門前（`front_city`）死守。
/// Phase 5（間接配置）より先に実行し、脇砲座の直接脅威遮断を成立させる。
fn phase4_5_bridge_plug_infantry(ctx: &BridgeTacticsCtx<'_>) -> Option<(Entity, AiCommand)> {
    if !ctx.enemy_on_near_side()
        && (ctx.friendly_armor_ahead()
            || (ctx.has_any_friendly_direct_armor() && !ctx.enemy_at_near_entry()))
    {
        return None;
    }
    let cap = ctx.front.enemy_capital;
    let entry = ctx.front.near_entry();
    let enemy_at_entry = ctx.enemy_at_near_entry();
    let enemy_on_near = ctx.enemy_on_near_side();
    let enemy_pressuring = ctx.enemies.iter().any(|e| {
        ctx.front.corridor_set.contains(&e.pos)
            || ctx.front.near_side.contains(&e.pos)
            || ctx.front.enemy_bridgehead_set.contains(&e.pos)
    });
    let plug_zone = ctx.corridor_plug_zone();

    // A. 既存プラグ・門前保持歩兵・自陣侵入で脅威を受けている自陣拠点の歩兵を死守する。
    for unit in ctx.unacted.iter().filter(|u| u.stats.can_capture) {
        let on_corridor = ctx.front.corridor_set.contains(&unit.position);
        let is_sole_plug = on_corridor && !ctx.has_bridge_plug(Some(unit.entity));
        let enemy_ahead_adjacent = on_corridor
            && ctx.enemies.iter().any(|e| {
                ctx.dist(unit.position, e.pos) == 1
                    && (ctx.front.corridor_set.contains(&e.pos)
                        || ctx.front.enemy_bridgehead_set.contains(&e.pos))
                    && ctx.dist(e.pos, cap) < ctx.dist(unit.position, cap)
            });
        let holding_front_gate = enemy_at_entry && Some(unit.position) == ctx.front.front_city;
        let holding_threatened_near_prop = enemy_on_near
            && ctx.front.near_side.contains(&unit.position)
            && ctx.property_terrain(unit.position).is_some()
            && ctx
                .enemies
                .iter()
                .any(|e| ctx.dist(unit.position, e.pos) <= INVASION_PROP_HOLD_ENEMY_DIST);

        if holding_front_gate
            || holding_threatened_near_prop
            || (enemy_pressuring && (is_sole_plug || enemy_ahead_adjacent))
        {
            let targets = ctx.board.action_targets.action_targets_at(
                unit.entity,
                &unit.stats,
                unit.position,
                false,
            );
            let mut best_stay_kill: Option<(i32, Entity)> = None;
            for &enemy_entity in &targets.attackable_targets {
                let Some(enemy) = ctx.enemy_by_entity(enemy_entity) else {
                    continue;
                };
                let exchange = evaluate_attack_exchange(
                    ctx.world,
                    unit.entity,
                    enemy_entity,
                    unit.position,
                    &ctx.board.damage_chart,
                )
                .unwrap_or_default();
                let min_dmg = ctx.min_attack_damage(unit, enemy_entity, unit.position);
                let disrupts_near_capturer = enemy.is_capturer
                    && ctx.front.near_side.contains(&enemy.pos)
                    && unit.hp >= enemy.hp;
                if (min_dmg >= enemy.hp || disrupts_near_capturer)
                    && exchange.expected_counter_damage < unit.hp
                {
                    let margin =
                        exchange.damage_value_dealt as i32 - exchange.counter_value_received as i32;
                    if best_stay_kill.as_ref().is_none_or(|(m, _)| margin > *m) {
                        best_stay_kill = Some((margin, enemy_entity));
                    }
                }
            }
            if let Some((_, target)) = best_stay_kill {
                return Some((
                    unit.entity,
                    AiCommand::Attack {
                        target_pos: unit.position,
                        target_entity: target,
                    },
                ));
            }
            if targets.can_wait {
                return Some((
                    unit.entity,
                    AiCommand::Wait {
                        target_pos: unit.position,
                    },
                ));
            }
        }
    }

    // B. 橋上に自軍がまだ1体もいなければ、門前死守またはプラグゾーンへ前進する。
    if ctx.has_bridge_plug(None) || ctx.friendly_armor_ahead() {
        return None;
    }
    let front_city_occupied = ctx
        .front
        .front_city
        .is_some_and(|fc| ctx.all_own_positions.iter().any(|&(_, p, ..)| p == fc));
    let mut capturers: Vec<&UnitState> =
        ctx.unacted.iter().filter(|u| u.stats.can_capture).collect();
    capturers.sort_by_key(|u| (ctx.dist(u.position, entry), u.position.y, u.position.x));

    for unit in capturers {
        let reachable = ctx.reachable(unit);
        if enemy_at_entry
            && let Some(fc) = ctx.front.front_city
            && reachable.contains(&fc)
            && (fc == unit.position || !ctx.is_occupied_by_other(unit.entity, fc))
            && ctx
                .board
                .action_targets
                .action_targets_at(unit.entity, &unit.stats, fc, fc != unit.position)
                .can_wait
        {
            return Some((unit.entity, AiCommand::Wait { target_pos: fc }));
        }

        // 門前が砲台等で塞がれており直接戦車も不在なら、安全な脇砲座から橋入口を遮蔽する。
        if enemy_at_entry && front_city_occupied && !ctx.has_any_friendly_direct_armor() {
            let screen_tile = ctx
                .front
                .flank_batteries
                .iter()
                .copied()
                .filter(|&pos| {
                    reachable.contains(&pos)
                        && ctx.dist(pos, entry) == 1
                        && (pos == unit.position || !ctx.is_occupied_by_other(unit.entity, pos))
                        && ctx.incoming_dmg(unit.stats.unit_type, pos) < unit.hp
                        && ctx
                            .board
                            .action_targets
                            .action_targets_at(unit.entity, &unit.stats, pos, pos != unit.position)
                            .can_wait
                })
                .min_by_key(|&pos| (ctx.incoming_dmg(unit.stats.unit_type, pos), pos.y, pos.x));
            if let Some(pos) = screen_tile {
                return Some((unit.entity, AiCommand::Wait { target_pos: pos }));
            }
        }

        if !enemy_at_entry {
            let best_plug = plug_zone
                .iter()
                .copied()
                .filter(|pos| {
                    reachable.contains(pos)
                        && (*pos == unit.position || !ctx.is_occupied_by_other(unit.entity, *pos))
                        && ctx
                            .board
                            .action_targets
                            .action_targets_at(
                                unit.entity,
                                &unit.stats,
                                *pos,
                                *pos != unit.position,
                            )
                            .can_wait
                })
                .min_by_key(|pos| (ctx.dist(*pos, cap), pos.y, pos.x));
            if let Some(plug_tile) = best_plug {
                return Some((
                    unit.entity,
                    AiCommand::Wait {
                        target_pos: plug_tile,
                    },
                ));
            }
        }

        let cur_entry_dist = ctx.dist(unit.position, entry);
        let best_approach = reachable
            .into_iter()
            .filter(|&dest| {
                !ctx.is_own_prod(dest)
                    && ctx
                        .board
                        .action_targets
                        .action_targets_at(unit.entity, &unit.stats, dest, dest != unit.position)
                        .can_wait
                    && (ctx.dist(dest, entry) < cur_entry_dist || ctx.is_own_prod(unit.position))
            })
            .min_by_key(|&dest| {
                (
                    ctx.dist(dest, entry),
                    i32::from(
                        ctx.front.flank_batteries.contains(&dest)
                            && ctx.has_any_friendly_direct_armor(),
                    ),
                    dest.y,
                    dest.x,
                )
            });
        if let Some(dest) = best_approach {
            return Some((unit.entity, AiCommand::Wait { target_pos: dest }));
        }
    }
    None
}

/// Phase 5: 間接部隊の位置取り・補給。不動砲台は絶対に移動させない。
fn phase5_indirect_position_and_resupply(
    ctx: &BridgeTacticsCtx<'_>,
) -> Option<(Entity, AiCommand)> {
    let entry = ctx.front.near_entry();
    let farthest_ally_dist = ctx
        .all_own_positions
        .iter()
        .filter(|&&(_, _, is_cap, _, is_ind)| !is_cap && !is_ind)
        .map(|&(_, p, ..)| ctx.dist(p, ctx.front.enemy_capital))
        .min()
        .unwrap_or(u32::MAX);

    for unit in ctx.unacted.iter().filter(|u| u.stats.min_range > 1) {
        // 不動砲台は都市上から動かさずその場で待機（自動補給・自動回復を維持）。
        if unit.stats.max_movement <= IMMOBILE_MAX_MOVEMENT {
            return Some((
                unit.entity,
                AiCommand::Wait {
                    target_pos: unit.position,
                },
            ));
        }

        let reachable = ctx.reachable(unit);

        if unit.ammo.0 == 0 {
            let supply_sites: Vec<GridPosition> = ctx
                .board
                .own_repair_sites(&unit.stats)
                .filter(|pos| *pos == unit.position || !ctx.is_occupied_by_other(unit.entity, *pos))
                .collect();
            if let Some(goal) = supply_sites
                .into_iter()
                .max_by_key(|pos| (ctx.dist(*pos, entry), std::cmp::Reverse((pos.y, pos.x))))
            {
                let mut best_ret: Option<((u32, bool), GridPosition)> = None;
                for dest in reachable {
                    let targets = ctx.board.action_targets.action_targets_at(
                        unit.entity,
                        &unit.stats,
                        dest,
                        dest != unit.position,
                    );
                    if !targets.can_wait {
                        continue;
                    }
                    let key = (ctx.dist(dest, goal), ctx.is_own_prod(dest) && dest != goal);
                    if best_ret.as_ref().is_none_or(|(k, _)| key < *k) {
                        best_ret = Some((key, dest));
                    }
                }
                if let Some((_, dest)) = best_ret {
                    return Some((unit.entity, AiCommand::Wait { target_pos: dest }));
                }
            }
            continue;
        }

        let safe_limit = unit.hp.saturating_mul(INDIRECT_SAFE_DAMAGE_PCT) / 100;
        let kill_zone_tiles: Vec<GridPosition> = ctx
            .front
            .corridor
            .iter()
            .chain(ctx.front.enemy_bridgehead.iter())
            .copied()
            .collect();

        let bridge_plugged_no_near_enemy = ctx.has_bridge_plug(None) && !ctx.enemy_on_near_side();
        let must_yield_launch =
            ctx.has_any_friendly_direct_armor() && unit.stats.max_range <= SHORT_INDIRECT_MAX_RANGE;
        type IndirectMoveCandidate = (bool, bool, bool, (i32, i32, i32), GridPosition);
        let mut candidates: Vec<IndirectMoveCandidate> = Vec::new();
        for dest in reachable {
            let targets = ctx.board.action_targets.action_targets_at(
                unit.entity,
                &unit.stats,
                dest,
                dest != unit.position,
            );
            if !targets.can_wait {
                continue;
            }
            let incoming =
                if bridge_plugged_no_near_enemy && ctx.front.flank_batteries.contains(&dest) {
                    ctx.indirect_only_incoming_dmg(unit.stats.unit_type, dest)
                } else {
                    ctx.incoming_dmg(unit.stats.unit_type, dest)
                };
            let is_safe = incoming < safe_limit;
            let on_corridor = ctx.front.corridor_set.contains(&dest);
            if on_corridor
                && ctx.dist(dest, ctx.front.enemy_capital) < farthest_ally_dist
                && incoming > 0
            {
                continue;
            }
            let on_own_prod = ctx.is_own_prod(dest);
            let on_flank = ctx.front.flank_batteries.contains(&dest);
            let covers_bh = ctx.front.enemy_bridgehead.iter().any(|&bh| {
                let d = ctx.dist(dest, bh);
                (unit.stats.min_range..=unit.stats.max_range).contains(&d)
            });
            let yield_short_pad = must_yield_launch && !covers_bh && (on_flank || on_corridor);
            let avoid_corridor_wait = on_corridor;
            let lane_clear = !yield_short_pad && !avoid_corridor_wait;

            let live_coverage: i32 = ctx
                .enemies
                .iter()
                .map(|e| {
                    let d = ctx.dist(dest, e.pos);
                    if (unit.stats.min_range..=unit.stats.max_range).contains(&d) {
                        if ctx.front.corridor_set.contains(&e.pos)
                            || ctx.front.near_side.contains(&e.pos)
                            || ctx.front.enemy_bridgehead_set.contains(&e.pos)
                        {
                            2
                        } else {
                            1
                        }
                    } else {
                        0
                    }
                })
                .sum();
            let bridge_coverage: i32 = kill_zone_tiles
                .iter()
                .filter(|&&t| {
                    let d = ctx.dist(dest, t);
                    (unit.stats.min_range..=unit.stats.max_range).contains(&d)
                })
                .count() as i32;
            let flank_bonus = if yield_short_pad {
                -500
            } else if on_flank && (unit.stats.max_range > SHORT_INDIRECT_MAX_RANGE || covers_bh) {
                100
            } else {
                0
            };
            let pos_score = flank_bonus + ctx.terrain_def(dest) as i32 * 5
                - ctx.dist(dest, entry) as i32 * 10
                - incoming as i32;
            let coverage_score = if yield_short_pad { 0 } else { live_coverage };
            let kz_score = if yield_short_pad { 0 } else { bridge_coverage };
            candidates.push((
                is_safe,
                !on_own_prod,
                lane_clear,
                (coverage_score, kz_score, pos_score),
                dest,
            ));
        }

        if candidates.is_empty() {
            continue;
        }
        let any_safe = candidates.iter().any(|c| c.0);
        let any_safe_non_prod = candidates.iter().any(|c| c.0 && c.1);
        let any_safe_non_prod_clear = candidates.iter().any(|c| c.0 && c.1 && c.2);
        let chosen = candidates
            .into_iter()
            .filter(|c| {
                if any_safe_non_prod_clear {
                    c.0 && c.1 && c.2
                } else if any_safe_non_prod {
                    c.0 && c.1
                } else if any_safe {
                    c.0
                } else {
                    true
                }
            })
            .max_by_key(|c| c.3)
            .map(|c| c.4);
        if let Some(dest) = chosen {
            return Some((unit.entity, AiCommand::Wait { target_pos: dest }));
        }
    }
    None
}

/// Phase 6: 残りの占領歩兵（護衛付き敵島占領・突破追従・発射台を開けた後方待機）。
fn phase6_remaining_capturers(ctx: &BridgeTacticsCtx<'_>) -> Option<(Entity, AiCommand)> {
    let cap = ctx.front.enemy_capital;
    let far_direct_count = ctx.friendly_direct_on_far_count();
    let should_push_far = far_direct_count >= FAR_INFANTRY_ESCORT_MIN_ARMOR
        || (ctx.friendly_direct_on_far() && !ctx.enemy_on_corridor())
        || (!ctx.enemy_on_corridor() && !ctx.enemy_has_long_indirect());
    let has_direct_armor = ctx.has_any_friendly_direct_armor();
    let open_far: Vec<GridPosition> = ctx
        .board
        .unowned_properties()
        .filter(|pos| ctx.front.far_side.contains(pos))
        .collect();

    let escorted_rush = far_direct_count >= FAR_INFANTRY_ESCORT_MIN_ARMOR;
    for unit in ctx.unacted.iter().filter(|u| u.stats.can_capture) {
        let reachable = ctx.reachable(unit);
        let on_corridor = ctx.front.corridor_set.contains(&unit.position);
        let is_sole_plug = on_corridor && !ctx.has_bridge_plug(Some(unit.entity));

        // 1. 占領可能な未所有拠点があれば即占領。
        let mut best_cap: Option<((u8, u32), GridPosition)> = None;
        for &dest in &reachable {
            let targets = ctx.board.action_targets.action_targets_at(
                unit.entity,
                &unit.stats,
                dest,
                dest != unit.position,
            );
            if targets.can_capture {
                let prio = if dest == cap {
                    3
                } else if ctx
                    .property_terrain(dest)
                    .is_some_and(|t| ctx.board.registry.is_production_facility(t.as_str()))
                {
                    2
                } else {
                    1
                };
                let key = (prio, std::cmp::Reverse(ctx.dist(dest, cap)).0);
                if best_cap.as_ref().is_none_or(|(k, _)| key > *k) {
                    best_cap = Some((key, dest));
                }
            }
        }
        if let Some((_, dest)) = best_cap {
            return Some((unit.entity, AiCommand::Capture { target_pos: dest }));
        }

        // 2. 確定撃破かつ生存、または有利交換かつ生存できる攻撃（唯一の橋プラグ中は橋から降りない）。
        // 護衛疾走中で敵島未到達のときは、非確定撃破攻撃で足止めされず敵首都へ急ぐ。
        let mut best_atk: Option<((u8, i32), GridPosition, Entity)> = None;
        let on_far_already = ctx.front.far_side.contains(&unit.position);
        for &dest in &reachable {
            if is_sole_plug && dest != unit.position {
                continue;
            }
            let targets = ctx.board.action_targets.action_targets_at(
                unit.entity,
                &unit.stats,
                dest,
                dest != unit.position,
            );
            for &enemy_entity in &targets.attackable_targets {
                let Some(enemy) = ctx.enemy_by_entity(enemy_entity) else {
                    continue;
                };
                let exchange = evaluate_attack_exchange(
                    ctx.world,
                    unit.entity,
                    enemy_entity,
                    dest,
                    &ctx.board.damage_chart,
                )
                .unwrap_or_default();
                let min_dmg = ctx.min_attack_damage(unit, enemy_entity, dest);
                let lethal = min_dmg >= enemy.hp;
                if escorted_rush && !on_far_already && !lethal {
                    continue;
                }
                if exchange.expected_counter_damage < unit.hp
                    && (lethal || exchange.is_favorable_matchup())
                {
                    let non_prod = u8::from(!ctx.is_own_prod(dest));
                    let margin =
                        exchange.damage_value_dealt as i32 - exchange.counter_value_received as i32;
                    let key = (non_prod * 2 + u8::from(lethal), margin);
                    if best_atk.as_ref().is_none_or(|(k, _, _)| key > *k) {
                        best_atk = Some((key, dest, enemy_entity));
                    }
                }
            }
        }
        if let Some((_, dest, target)) = best_atk {
            return Some((
                unit.entity,
                AiCommand::Attack {
                    target_pos: dest,
                    target_entity: target,
                },
            ));
        }

        // 3. 突破後は敵島の未所有拠点（敵首都優先）へ前進。
        // 敵島に味方直接部隊2両以上がいるときは被弾懸念で橋途中で折り返さず全力疾走する。
        if should_push_far && !open_far.is_empty() {
            let goal = if open_far.contains(&cap) {
                cap
            } else {
                open_far
                    .iter()
                    .copied()
                    .min_by_key(|&p| (ctx.dist(p, cap), p.y, p.x))
                    .unwrap_or(cap)
            };
            let mut best_adv: Option<((bool, bool, i32, i32), GridPosition)> = None;
            let cur_dist = ctx.dist(unit.position, goal);
            for &dest in &reachable {
                let targets = ctx.board.action_targets.action_targets_at(
                    unit.entity,
                    &unit.stats,
                    dest,
                    dest != unit.position,
                );
                if !targets.can_wait {
                    continue;
                }
                let incoming = ctx.incoming_dmg(unit.stats.unit_type, dest);
                let safe_move = incoming < unit.hp || ctx.front.far_side.contains(&dest);
                if !safe_move && !escorted_rush && ctx.dist(dest, goal) < cur_dist {
                    continue;
                }
                let safe_priority = escorted_rush || safe_move;
                let zone = if ctx.front.far_side.contains(&dest) {
                    20_000
                } else if ctx.front.corridor_set.contains(&dest) {
                    10_000
                } else {
                    0
                };
                let key = (
                    !ctx.is_own_prod(dest),
                    safe_priority,
                    zone - ctx.dist(dest, goal) as i32 * 100,
                    ctx.terrain_def(dest) as i32,
                );
                if best_adv.as_ref().is_none_or(|(k, _)| key > *k) {
                    best_adv = Some((key, dest));
                }
            }
            if let Some(((_, safe_priority, _, _), dest)) = best_adv
                && safe_priority
            {
                return Some((unit.entity, AiCommand::Wait { target_pos: dest }));
            }
        }

        // 4. 自軍生産口・発射台（脇砲座／橋上）に留まらず、安全な後方非生産待機マスへ退避。
        let mut best_wait: Option<((bool, bool, bool, i32), GridPosition)> = None;
        for &dest in &reachable {
            let targets = ctx.board.action_targets.action_targets_at(
                unit.entity,
                &unit.stats,
                dest,
                dest != unit.position,
            );
            if !targets.can_wait {
                continue;
            }
            let incoming = ctx.incoming_dmg(unit.stats.unit_type, dest);
            let is_non_prod = !ctx.is_own_prod(dest);
            let is_safe = incoming < unit.hp;
            let avoids_launch = !has_direct_armor
                || (!ctx.front.flank_batteries.contains(&dest)
                    && !ctx.front.corridor_set.contains(&dest));
            let score = ctx.terrain_def(dest) as i32 * 5
                - incoming as i32
                - i32::from(ctx.front.flank_batteries.contains(&dest)) * 100;
            let key = (is_non_prod, is_safe, avoids_launch, score);
            if best_wait.as_ref().is_none_or(|(k, _)| key > *k) {
                best_wait = Some((key, dest));
            }
        }
        if let Some((_, dest)) = best_wait {
            return Some((unit.entity, AiCommand::Wait { target_pos: dest }));
        }
    }
    None
}

/// Phase 7: 未行動ユニットが残っていた場合の安全な待機フォールバック。
fn phase7_fallback(ctx: &BridgeTacticsCtx<'_>) -> Option<(Entity, AiCommand)> {
    let unit = ctx.unacted.first()?;
    let mut best: Option<((bool, i32), GridPosition)> = None;
    for dest in ctx.reachable(unit) {
        let targets = ctx.board.action_targets.action_targets_at(
            unit.entity,
            &unit.stats,
            dest,
            dest != unit.position,
        );
        if targets.can_wait {
            let incoming = ctx.incoming_dmg(unit.stats.unit_type, dest);
            let key = (!ctx.is_own_prod(dest), -(incoming as i32));
            if best.as_ref().is_none_or(|(k, _)| key > *k) {
                best = Some((key, dest));
            }
        }
    }
    best.map(|(_, dest)| (unit.entity, AiCommand::Wait { target_pos: dest }))
}
