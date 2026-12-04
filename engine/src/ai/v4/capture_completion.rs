//! 占領役（歩兵）の 1 手番の仕事を、占領と陣地線の両方を対象に一度に割り当てる（試験スイッチ）。
//!
//! 仕事と優先順（重みの辞書式）:
//!   1. この手番に完了できる占領（残り耐久 <= 歩兵の占領力（HP 由来））。占領の進みは拠点に残るので、
//!      途中まで進んだ拠点は誰が仕上げてもよい。拠点に乗った味方が自分で仕上げられなければ入れ替える。
//!   2. 次の敵手番に敵が入れる陣地線のマス（急ぎの陣地線）を、この手番に押さえる・保つ。
//!   3. この手番に届く拠点での占領開始（完了までの手番数が少ない拠点ほど先）。
//!   4. 急がない陣地線のマス。
//!
//! 前にいる歩兵ほど陣地線に、工場から出たばかりの歩兵ほど後方の拠点に届くので、
//! 到達できる組だけを辺にした最大重みの対応づけで、自然に分担が決まる。座標や拠点の並び順は使わない。
//!
//! 計算量: 到達マスは歩兵ごと・敵ごとに 1 回（入れ替え候補だけ占有者を除いて再計算）、
//! 対応づけ（ハンガリー法）は O(n²m)。

use crate::ai::command::AiCommand;
use crate::collections::{HashMap, HashSet};
use crate::components::{
    ActionCompleted, Ammo, CargoCapacity, Faction, Fuel, GridPosition, HasMoved, Health, PlayerId,
    Property, Transporting, UnitStats,
};
use crate::resources::Map;
use crate::resources::master_data::MasterDataRegistry;
use crate::systems::movement::{OccupantInfo, calculate_reachable_tiles};
use bevy_ecs::prelude::*;
use std::collections::BTreeSet;

pub(crate) mod air_corridor;
pub(crate) mod chip_intruder;
pub(crate) mod clear_blockers;
mod follow_up;
mod indirect_value;
pub(crate) mod line_need;
mod line_relief;
pub(crate) mod safe_advance;
pub(crate) use follow_up::continue_attack;
pub(crate) use indirect_value::{continue_indirect_finish, production_facility_relief_enabled};
pub(crate) mod sure_kill;

/// 試験スイッチ（`OPENWARS_V4_CAPTURE_COMPLETION_FIRST=1`）。
pub(crate) fn enabled() -> bool {
    std::env::var("OPENWARS_V4_CAPTURE_COMPLETION_FIRST").as_deref() == Ok("1")
}

/// 試験スイッチ（`OPENWARS_V4_MEANINGFUL_TIES=1`、既定オフ）: 評価が同点のときの決着を、部隊の Entity の
/// 番号（生成順）ではなく意味のある基準で決める。
///
/// 番号で決めると、同じ盤面でも部隊を作った順で行動が変わる（HANDOFF「続き15」「続き16」: 同じ敵を撃てる
/// ロケットが2台あると、番号の小さい方が撃ち、残った方の行動から手番全体が分かれた）。オンなら、
/// 各層は機会費用（その部隊でなければできない仕事を優先する）などで決め、最後の決着は盤面上の位置で
/// 決める（番号にはよらない）。
pub(crate) fn meaningful_ties() -> bool {
    std::env::var("OPENWARS_V4_MEANINGFUL_TIES").as_deref() == Ok("1")
}

/// 同点の最後の決着に使う部隊の順位（小さいほど先）。`ties`（[`meaningful_ties`]）なら盤面上の位置
/// （行・列の順）、そうでなければ従来どおり Entity の番号。
fn tie_rank(ties: bool, entity: Entity, position: GridPosition) -> u64 {
    if ties {
        ((position.y as u64) << 32) | position.x as u64
    } else {
        entity.to_bits()
    }
}

struct UnitView {
    entity: Entity,
    position: GridPosition,
    owner: PlayerId,
    stats: UnitStats,
    hp: u32,
    ammo: (u32, u32),
    fuel: u32,
    available: bool,
}

fn units(world: &World, skip: &HashSet<Entity>) -> Vec<UnitView> {
    let mut result = world
        .iter_entities()
        .filter_map(|entity| {
            if entity.contains::<Transporting>() {
                return None;
            }
            let stats = entity.get::<UnitStats>()?.clone();
            let hp = entity.get::<Health>()?.current;
            let position = *entity.get::<GridPosition>()?;
            let owner = entity.get::<Faction>()?.0;
            if hp == 0 {
                return None;
            }
            Some(UnitView {
                entity: entity.id(),
                position,
                owner,
                ammo: entity.get::<Ammo>().map_or((0, 0), |a| (a.ammo1, a.ammo2)),
                fuel: entity
                    .get::<Fuel>()
                    .map_or(stats.max_fuel, |fuel| fuel.current),
                available: !skip.contains(&entity.id())
                    && !entity.get::<HasMoved>().is_some_and(|moved| moved.0)
                    && !entity
                        .get::<ActionCompleted>()
                        .is_some_and(|completed| completed.0)
                    && !entity
                        .get::<CargoCapacity>()
                        .is_some_and(|cargo| !cargo.loaded.is_empty()),
                stats,
                hp,
            })
        })
        .collect::<Vec<_>>();
    let ties = meaningful_ties();
    result.sort_unstable_by_key(|unit| tie_rank(ties, unit.entity, unit.position));
    result
}

impl UnitView {
    /// 同点の最後の決着に使う順位（[`tie_rank`]）。
    fn tie_rank(&self, ties: bool) -> u64 {
        tie_rank(ties, self.entity, self.position)
    }
}

fn occupancy<'a>(
    units: impl Iterator<Item = &'a UnitView>,
) -> HashMap<(usize, usize), OccupantInfo> {
    units
        .map(|unit| {
            (
                (unit.position.x, unit.position.y),
                OccupantInfo {
                    player_id: unit.owner,
                    is_transport: unit.stats.max_cargo > 0,
                    unit_type: unit.stats.unit_type,
                    loadable_types: unit.stats.loadable_unit_types.clone(),
                    free_slots: 0,
                },
            )
        })
        .collect()
}

fn reachable(
    map: &Map,
    registry: &MasterDataRegistry,
    occupied: &HashMap<(usize, usize), OccupantInfo>,
    unit: &UnitView,
) -> BTreeSet<(usize, usize)> {
    calculate_reachable_tiles(
        map,
        occupied,
        (unit.position.x, unit.position.y),
        unit.stats.movement_type,
        unit.stats.max_movement,
        unit.fuel,
        unit.owner,
        unit.stats.unit_type,
        registry,
    )
}

/// 仕事の種類。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Job {
    /// この手番に完了できる占領。
    Complete(GridPosition),
    /// 急ぎの陣地線のマス。
    UrgentLine(GridPosition),
    /// 占領開始（完了までの手番数）。
    Start(GridPosition, u32),
    /// 急がない陣地線のマス。
    Line(GridPosition),
}

impl Job {
    fn position(self) -> GridPosition {
        match self {
            Job::Complete(p) | Job::UrgentLine(p) | Job::Start(p, _) | Job::Line(p) => p,
        }
    }

    /// 重み（大きいほど優先）。各段は下の段をすべて合わせたより重い（辞書式）。
    fn weight(self, units: u64) -> u64 {
        let step = units + 1;
        match self {
            Job::Complete(_) => step * step * step * 8,
            Job::UrgentLine(_) => step * step * 8,
            // 完了までの手番数が少ないほど重い（2 手番の都市 > 3 手番の空港）
            Job::Start(_, actions) => step * (8 - u64::from(actions.min(7))),
            Job::Line(_) => 1,
        }
    }
}

/// 1 手ぶんの占領・陣地線の割当の結果。同じ盤面から 1 回だけ割当を解き、各層はこの結果を使う。
///
/// 割当（ハンガリー法と到達計算）は 1 手ごとに 1 回だけ解く。以前は行動・保持役・入線役を別々に
/// 求めていたので、同じ割当を 1 手に最大 5 回解いていた。
#[derive(Default)]
pub(crate) struct LinePlan {
    /// 次に実行する 1 手（占領・入れ替えの退去・陣地線への移動）。
    /// すでに陣地線のマスにいて、そのまま保つ歩兵（保持役）はここでは動かさない。保持役の攻撃は、
    /// 間接部隊などほかの部隊が動き終えてから [`decide_holder_action`] で決める（削られた敵を仕上げるため）。
    /// [`line_entry_after_fire`] のときは入線を含まない。
    pub(crate) action: Option<(Entity, AiCommand)>,
    /// 後回しにした陣地線への入線（[`line_entry_after_fire`] のときだけ出す）。
    pub(crate) entry: Option<(Entity, AiCommand)>,
    /// 今の割当で、陣地線のマスにとどまる保持役の一覧。ほかの層はこの部隊を動かさない。
    pub(crate) holders: HashSet<Entity>,
    /// まだ陣地線のマスに入っていない、陣地線の仕事を割り当てられた歩兵と、そのマス。
    pub(crate) entrants: HashMap<Entity, GridPosition>,
}

/// 今の盤面で占領役の仕事を割り当てる（[`LinePlan`]）。
pub(crate) fn plan(world: &World, player: PlayerId, skip: &HashSet<Entity>) -> LinePlan {
    decide(world, player, skip).unwrap_or_default()
}

/// 試験（`OPENWARS_V4_LINE_ENTRY_SURE_KILL=1`）: 陣地線へ入る歩兵が、そのマスから乱数が最小でも
/// 倒しきれる隣の敵を攻撃する。撃破する攻撃にも反撃は来る（反撃は攻撃前の敵HPで計算される）ので、
/// 入線する歩兵は反撃の分だけ弱る。
pub(crate) fn line_entry_sure_kill() -> bool {
    line_entry_after_fire()
        || std::env::var("OPENWARS_V4_LINE_ENTRY_SURE_KILL").as_deref() == Ok("1")
}

/// 試験（`OPENWARS_V4_LINE_ENTRY_AFTER_FIRE=1`）: 陣地線への入線を、間接部隊の射撃と確定撃破の層の後に回す。
/// 入線する歩兵は、それまで割り当てられた陣地線のマスからだけ確定撃破に加わる。入線時の確定撃破も含む。
pub(crate) fn line_entry_after_fire() -> bool {
    std::env::var("OPENWARS_V4_LINE_ENTRY_AFTER_FIRE").as_deref() == Ok("1")
}

/// 保持役の 1 手。その場から倒しきれる敵、または交換が有利な敵（与える損害の価値 > 受ける反撃の価値）
/// がいれば攻撃し、いなければ陣地線のマスで待機する。陣地線のマスから出て攻撃はしない。
pub(crate) fn decide_holder_action(
    world: &World,
    player: PlayerId,
    holders: &HashSet<Entity>,
) -> Option<(Entity, AiCommand)> {
    let chart = world.get_resource::<crate::resources::DamageChart>()?;
    let map = world.get_resource::<Map>()?;
    let mut ordered = holders.iter().copied().collect::<Vec<_>>();
    let ties = meaningful_ties();
    ordered.sort_unstable_by_key(|entity| {
        let position = world
            .get::<GridPosition>(*entity)
            .copied()
            .unwrap_or(GridPosition { x: 0, y: 0 });
        tie_rank(ties, *entity, position)
    });
    let entity = *ordered.first()?;
    let position = *world.get::<GridPosition>(entity)?;
    // 試験（`OPENWARS_V4_HOLDER_SURVIVAL=1`）: 待てば次の敵手番を生き延びる保持役は、倒しきれない攻撃で
    // 反撃を受けて生き延びられなくなるなら攻撃しない（撃破する攻撃は反撃を受けても行う）
    let guard = holder_survival();
    let survives_waiting = guard && safe_advance::survives(world, player, entity, position);
    let hp = world
        .get::<Health>(entity)
        .map_or(0, |health| health.current);
    let safe_kill = safe_sure_kill();
    let territory = safe_kill.then(|| TerritoryScope::build(world, player));
    let mut best: Option<((bool, i64), Entity)> = None;
    for (x, y) in map.get_adjacent(position.x, position.y) {
        let Some(target) = world.iter_entities().find(|candidate| {
            candidate.get::<GridPosition>() == Some(&GridPosition { x, y })
                && candidate
                    .get::<Faction>()
                    .is_some_and(|faction| faction.0 != player)
                && !candidate.contains::<Transporting>()
        }) else {
            continue;
        };
        let target_hp = target.get::<Health>().map_or(0, |health| health.current);
        let Some(exchange) = crate::ai::pruning::evaluate_attack_exchange(
            world,
            entity,
            target.id(),
            position,
            chart,
        ) else {
            continue;
        };
        if exchange.expected_damage == 0 {
            continue;
        }
        let lethal = exchange.expected_damage >= target_hp;
        let margin =
            i64::from(exchange.damage_value_dealt) - i64::from(exchange.counter_value_received);
        if !lethal && margin <= 0 {
            continue;
        }
        let in_territory = territory
            .as_ref()
            .is_some_and(|scope| scope.contains(map, GridPosition { x, y }));
        if safe_kill && lethal && !in_territory {
            let added_loss = safe_advance::kill_added_loss_value(
                world,
                player,
                entity,
                position,
                target.id(),
                exchange.expected_counter_damage,
            );
            if added_loss > u64::from(exchange.damage_value_dealt) {
                continue;
            }
        }
        if survives_waiting
            && !lethal
            && !safe_advance::survives_with(
                world,
                player,
                entity,
                position,
                Some(hp.saturating_sub(exchange.expected_counter_damage)),
            )
        {
            continue;
        }
        let key = (
            lethal,
            if lethal {
                i64::from(exchange.damage_value_dealt)
            } else {
                margin
            },
        );
        if best.as_ref().is_none_or(|(best_key, _)| key > *best_key) {
            best = Some((key, target.id()));
        }
    }
    let command = match best {
        Some((_, target)) => AiCommand::Attack {
            target_pos: position,
            target_entity: target,
        },
        None => AiCommand::Wait {
            target_pos: position,
        },
    };
    Some((entity, command))
}

/// 間接部隊の標的選び。直接攻撃の部隊だけでは倒せないが、この 1 発を足せば倒せる敵を最優先で撃つ
/// （重い砲は硬い敵に使い、直接攻撃で倒せる敵は直接攻撃に任せる）。
///
/// 直接攻撃の見込みは、この手番に動ける自軍の直接攻撃の部隊が、届く空いた隣接マスから与える期待ダメージ
/// （同じマスは 1 体まで、大きい順に貪欲）。撃破する攻撃にも反撃は来る（攻撃前の敵HPで計算される）ので、
/// 仕上げ役も反撃を受ける。この見積もりは反撃の損耗を考えない。
///
/// 試験 `OPENWARS_V4_INDIRECT_VALUE=1` では、上の優先順の代わりに、1発が生む価値（与ダメージと、
/// 後の直接攻撃が受ける反撃の減り方）で撃ち手と標的を選ぶ（[`indirect_value`]）。
/// 候補の優先順: (直接だけでは倒せないか, この 1 発で実際に削れる HP × 価格)。
pub(crate) fn decide_softening_shot(
    world: &mut World,
    player: PlayerId,
    skip: &HashSet<Entity>,
    plan: &LinePlan,
) -> Option<(Entity, AiCommand)> {
    let map = world.get_resource::<Map>()?;
    let registry = world.get_resource::<MasterDataRegistry>()?;
    let chart = world.get_resource::<crate::resources::DamageChart>()?;
    let all = units(world, skip);
    let occupied = occupancy(all.iter());
    // 入線を後回しにした歩兵は、入線先のマスからだけ攻撃に加わる
    let no_entrants = HashMap::default();
    let entrants = if line_entry_after_fire() {
        &plan.entrants
    } else {
        &no_entrants
    };
    // 直接攻撃の部隊ごとの到達マス（この手番に 1 回だけ求める）
    let directs = all
        .iter()
        .filter(|unit| {
            unit.owner == player
                && unit.available
                && unit.stats.min_range <= 1
                && unit.stats.max_range >= 1
        })
        .map(|unit| match entrants.get(&unit.entity) {
            Some(tile) => (unit, BTreeSet::from([(tile.x, tile.y)])),
            None => (unit, reachable(map, registry, &occupied, unit)),
        })
        .collect::<Vec<_>>();
    // 敵ごとに、直接攻撃だけで与えられる期待ダメージの合計（攻撃マスの取り合いを考える）
    let direct_total = |target: &UnitView| -> u32 {
        let defense = map
            .get_terrain(target.position.x, target.position.y)
            .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain));
        let mut options = directs
            .iter()
            .filter_map(|(unit, reach)| {
                let tiles = map
                    .get_adjacent(target.position.x, target.position.y)
                    .into_iter()
                    .filter(|tile| {
                        *tile == (unit.position.x, unit.position.y)
                            || (reach.contains(tile) && !occupied.contains_key(tile))
                    })
                    .collect::<Vec<_>>();
                if tiles.is_empty() {
                    return None;
                }
                let damage = crate::systems::combat::get_expected_damage(
                    &unit.stats,
                    unit.hp,
                    (u32::MAX, u32::MAX),
                    &target.stats,
                    defense,
                    1,
                    registry,
                    chart,
                    false,
                );
                (damage > 0).then_some((damage, tiles))
            })
            .collect::<Vec<_>>();
        options.sort_by_key(|(damage, _)| std::cmp::Reverse(*damage));
        let mut used = HashSet::default();
        let mut total = 0;
        for (damage, tiles) in options {
            if let Some(tile) = tiles.into_iter().find(|tile| !used.contains(tile)) {
                used.insert(tile);
                total += damage;
            }
        }
        total
    };
    let mut best: Option<((bool, u64), Entity, GridPosition, Entity)> = None;
    let mut direct_cache: HashMap<Entity, u32> = HashMap::default();
    for shooter in all
        .iter()
        .filter(|unit| unit.owner == player && unit.available && unit.stats.min_range > 1)
    {
        for target in all.iter().filter(|unit| unit.owner != player) {
            let distance = map.distance(
                shooter.position.x,
                shooter.position.y,
                target.position.x,
                target.position.y,
            );
            if distance < shooter.stats.min_range || distance > shooter.stats.max_range {
                continue;
            }
            let Some(exchange) = crate::ai::pruning::evaluate_attack_exchange(
                world,
                shooter.entity,
                target.entity,
                shooter.position,
                chart,
            ) else {
                continue;
            };
            let shot = exchange.expected_damage;
            if shot == 0 {
                continue;
            }
            let direct = *direct_cache
                .entry(target.entity)
                .or_insert_with(|| direct_total(target));
            // この 1 発と直接攻撃で倒せる敵だけを撃つ
            if shot + direct < target.hp {
                continue;
            }
            let needs_shot = direct < target.hp;
            let key = (
                needs_shot,
                u64::from(target.stats.cost) * u64::from(shot.min(target.hp)),
            );
            // 診断: 支援射撃の候補ごとの判定値（行動は変えない）
            if std::env::var_os("OPENWARS_TRACE_SOFTENING").is_some() {
                eprintln!(
                    "TRACE_SOFTENING {}",
                    serde_json::json!({
                        "stage": "candidate",
                        "shooter": [shooter.position.x, shooter.position.y],
                        "target": [target.position.x, target.position.y],
                        "target_hp": target.hp,
                        "shot": shot,
                        "direct": direct,
                        "needs_shot": needs_shot,
                        "value": key.1,
                    })
                );
            }
            if best.as_ref().is_none_or(|(k, ..)| key > *k) {
                best = Some((key, shooter.entity, shooter.position, target.entity));
            }
        }
    }
    if indirect_value::enabled() {
        // 試験: 1発の価値が最大の射撃を撃つ。価値のある射撃がなければ直接攻撃の削りへ進む
        if let Some(choice) = indirect_value::best_shot_detail(
            world,
            player,
            &all,
            &directs,
            &occupied,
            indirect_value::kills_first(),
            indirect_value::kills_expected(),
        ) {
            if indirect_value::production_facility_relief_enabled()
                && let Some(destination) = indirect_value::vacate_for_production_if_needed(
                    world, player, &choice, &all, &occupied,
                )
            {
                return Some((
                    choice.shooter,
                    AiCommand::Wait {
                        target_pos: destination,
                    },
                ));
            }
            if let Some((partner_shooter, partner_pos)) = choice.partner
                && let Some(turn) = world
                    .get_resource::<crate::resources::MatchState>()
                    .map(|state| state.current_turn_number)
            {
                world.insert_resource(indirect_value::PendingIndirectFinish {
                    player,
                    turn,
                    shooter: partner_shooter,
                    position: partner_pos,
                    target: choice.target,
                });
            }
            return Some((
                choice.shooter,
                AiCommand::Attack {
                    target_pos: choice.position,
                    target_entity: choice.target,
                },
            ));
        }
    } else if follow_up::enabled() {
        let baseline = best
            .filter(|((needed, _), ..)| *needed)
            .map_or(0, |((_, value), ..)| value);
        if let Some(candidate) = follow_up::select(
            world,
            player,
            &all,
            &occupied,
            &directs,
            baseline,
            &direct_cache,
        ) {
            if std::env::var_os("OPENWARS_TRACE_SOFTENING").is_some() {
                eprintln!(
                    "TRACE_SOFTENING {}",
                    serde_json::json!({
                        "stage": "follow_up_chosen",
                        "baseline": baseline,
                        "value": candidate.value(),
                    })
                );
            }
            return Some(candidate.start(world, player));
        }
    }
    if !indirect_value::enabled()
        && let Some(((true, _), shooter, position, target)) = best
    {
        return Some((
            shooter,
            AiCommand::Attack {
                target_pos: position,
                target_entity: target,
            },
        ));
    }
    // 直接攻撃の部隊による削り: 陣地線の保持役が隣から仕上げられる敵を、倒しきれなくても削る。
    // 削りは有利な交換（与える損害 > 受ける反撃）に限る。弱った保持役は倒しきる攻撃だけに使う
    // （撃破する攻撃にも反撃は来るが、敵を残さないので次の敵手番の攻撃は減る）。
    // 仕上げ役: 陣地線のマスにとどまる保持役（今いるマスから攻撃する）
    let holders = &plan.holders;
    let finishers = all
        .iter()
        .filter(|unit| holders.contains(&unit.entity))
        .map(|unit| (unit, unit.position))
        .collect::<Vec<_>>();
    // その部隊が、届く空いた隣接マスから単独で倒しきれるか
    let can_kill_alone = |unit: &UnitView, reach: &BTreeSet<(usize, usize)>, target: &UnitView| {
        let defense = map
            .get_terrain(target.position.x, target.position.y)
            .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain));
        map.get_adjacent(target.position.x, target.position.y)
            .into_iter()
            .any(|tile| {
                tile == (unit.position.x, unit.position.y)
                    || (reach.contains(&tile) && !occupied.contains_key(&tile))
            })
            && crate::systems::combat::get_expected_damage(
                &unit.stats,
                unit.hp,
                (u32::MAX, u32::MAX),
                &target.stats,
                defense,
                1,
                registry,
                chart,
                false,
            ) >= target.hp
    };
    let mut best_chip: Option<(u64, Entity, GridPosition, Entity)> = None;
    for (attacker, reach) in &directs {
        if holders.contains(&attacker.entity) || !attacker.stats.can_capture {
            continue;
        }
        // 自分で倒しきれる敵がいる部隊は削りに回さない（撃破を優先する）
        if all
            .iter()
            .filter(|unit| unit.owner != player)
            .any(|target| can_kill_alone(attacker, reach, target))
        {
            continue;
        }
        for target in all.iter().filter(|unit| unit.owner != player) {
            let defense = map
                .get_terrain(target.position.x, target.position.y)
                .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain));
            // 仕上げ役（隣の保持役）の、倒しきるのに足りるダメージ
            let finish = finishers
                .iter()
                .filter(|(holder, cell)| {
                    holder.entity != attacker.entity
                        && map.distance(cell.x, cell.y, target.position.x, target.position.y) == 1
                })
                .map(|(holder, _)| {
                    crate::systems::combat::get_expected_damage(
                        &holder.stats,
                        holder.hp,
                        (u32::MAX, u32::MAX),
                        &target.stats,
                        defense,
                        1,
                        registry,
                        chart,
                        false,
                    )
                })
                .max()
                .unwrap_or(0);
            if finish == 0 || finish >= target.hp {
                continue; // 仕上げ役がいない、または削らなくても仕上げられる
            }
            // 攻撃マス: 届く空いた隣接マスのうち防御の高いマス（同点は座標順）
            let tile = map
                .get_adjacent(target.position.x, target.position.y)
                .into_iter()
                .filter(|tile| {
                    *tile == (attacker.position.x, attacker.position.y)
                        || (reach.contains(tile) && !occupied.contains_key(tile))
                })
                .filter(|tile| !finishers.iter().any(|(_, cell)| (cell.x, cell.y) == *tile))
                .max_by_key(|&(x, y)| {
                    (
                        map.get_terrain(x, y)
                            .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain)),
                        std::cmp::Reverse((y, x)),
                    )
                });
            let Some((x, y)) = tile else {
                continue;
            };
            let from = GridPosition { x, y };
            let Some(exchange) = crate::ai::pruning::evaluate_attack_exchange(
                world,
                attacker.entity,
                target.entity,
                from,
                chart,
            ) else {
                continue;
            };
            let chip = exchange.expected_damage;
            if chip == 0
                || chip >= target.hp
                || chip + finish < target.hp
                || exchange.damage_value_dealt <= exchange.counter_value_received
            {
                continue;
            }
            let value = u64::from(target.stats.cost) * u64::from(target.hp);
            if best_chip.as_ref().is_none_or(|(v, ..)| value > *v) {
                best_chip = Some((value, attacker.entity, from, target.entity));
            }
        }
    }
    let (_, attacker, from, target) = best_chip?;
    Some((
        attacker,
        AiCommand::Attack {
            target_pos: from,
            target_entity: target,
        },
    ))
}

/// 陣地線への入線をどの段で出すか。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lines {
    /// 従来どおり、占領開始より先に入線させる。
    All,
    /// 入線を出さない（後の層で [`LinePlan::entry`] が出す）。
    Defer,
}

fn decide(world: &World, player: PlayerId, skip: &HashSet<Entity>) -> Option<LinePlan> {
    decide_with(
        world,
        player,
        skip,
        meaningful_ties(),
        capture_contested_first(),
    )
}

fn decide_with(
    world: &World,
    player: PlayerId,
    skip: &HashSet<Entity>,
    ties: bool,
    contested_first: bool,
) -> Option<LinePlan> {
    let map = world.get_resource::<Map>()?;
    let registry = world.get_resource::<MasterDataRegistry>()?;
    let all = units(world, skip);
    let by_position = all
        .iter()
        .map(|unit| ((unit.position.x, unit.position.y), unit))
        .collect::<HashMap<_, _>>();
    let capturers = all
        .iter()
        .filter(|unit| unit.owner == player && unit.available && unit.stats.can_capture)
        .collect::<Vec<_>>();
    if capturers.is_empty() {
        return None;
    }
    let occupied = occupancy(all.iter());

    // 拠点（自軍以外が所有・中立、敵が乗っていない）
    let mut properties = world
        .iter_entities()
        .filter_map(|entity| {
            let position = *entity.get::<GridPosition>()?;
            let property = entity.get::<Property>()?;
            (property.owner_id != Some(player)
                && property.max_capture_points > 0
                && property.capture_points > 0)
                .then_some((
                    position,
                    property.capture_points,
                    property.owner_id.is_none(),
                    property.terrain,
                ))
        })
        .filter(|(position, _, _, _)| {
            by_position
                .get(&(position.x, position.y))
                .is_none_or(|unit| unit.owner == player)
        })
        .collect::<Vec<_>>();
    properties.sort_unstable_by_key(|(position, _, _, _)| (position.y, position.x));

    // 陣地線のマスと、次の敵手番に敵が入れるか（急ぎか）
    let line_cells = line_cells(world, player);
    // 地上の敵ごとの到達マス（陣地線の急ぎの判定と、試験 `MEANINGFUL_TIES` の危険度の判定に使う）
    let enemy_reaches = all
        .iter()
        .filter(|unit| {
            unit.owner != player && unit.stats.movement_type != crate::resources::MovementType::Air
        })
        .map(|unit| (unit, reachable(map, registry, &occupied, unit)))
        .collect::<Vec<_>>();
    let enemy_reach = enemy_reaches
        .iter()
        .flat_map(|(_, reach)| reach.iter().copied())
        .collect::<HashSet<_>>();
    // 空の敵は地形にほぼ縛られないので、距離（移動力＋射程）で届くかを見積もる
    let air_enemies = all
        .iter()
        .filter(|unit| {
            ties && unit.owner != player
                && unit.stats.movement_type == crate::resources::MovementType::Air
        })
        .collect::<Vec<_>>();
    // 試験: マスの危険度 = 次の敵手番にそのマスを攻撃できる敵の数（直接攻撃は隣へ届くか、間接攻撃は
    // 今の位置から射程内か。今の盤面で見積もる）
    let threat = |cell: GridPosition| -> u64 {
        enemy_reaches
            .iter()
            .filter(|(enemy, reach)| {
                if enemy.stats.min_range > 1 {
                    let distance = map.distance(enemy.position.x, enemy.position.y, cell.x, cell.y);
                    (enemy.stats.min_range..=enemy.stats.max_range).contains(&distance)
                } else {
                    map.get_adjacent(cell.x, cell.y).into_iter().any(|tile| {
                        tile == (enemy.position.x, enemy.position.y) || reach.contains(&tile)
                    })
                }
            })
            .count() as u64
            + air_enemies
                .iter()
                .filter(|enemy| {
                    map.distance(enemy.position.x, enemy.position.y, cell.x, cell.y)
                        <= enemy.stats.max_movement + enemy.stats.max_range
                })
                .count() as u64
    };

    let mut jobs = Vec::new();
    let max_power = crate::ai::v4::property_control::capture_power_from_hp(100);
    for &(position, points, _, _) in &properties {
        if points <= max_power {
            jobs.push(Job::Complete(position));
        }
    }
    // 試験: 空けたら次の敵手番に敵が入れるマスだけを陣地線の仕事にする
    let needed = line_need::enabled().then(|| line_need::needed_cells(world, player, &line_cells));
    // 診断: 陣地線の各マスの状態（自軍・敵・空き）と、守る必要の判定（行動は変えない）
    if std::env::var_os("OPENWARS_TRACE_LINE_JOBS").is_some() {
        let cells = line_cells
            .iter()
            .map(|cell| {
                let (state, hp) = match by_position.get(&(cell.x, cell.y)) {
                    Some(unit) if unit.owner == player => ("own", unit.hp),
                    Some(unit) => ("enemy", unit.hp),
                    None => ("empty", 0),
                };
                serde_json::json!({
                    "cell": [cell.x, cell.y],
                    "state": state,
                    "hp": hp,
                    "needed": needed.as_ref().map(|n| n.contains(cell)),
                    "enemy_reach": enemy_reach.contains(&(cell.x, cell.y)),
                })
            })
            .collect::<Vec<_>>();
        eprintln!("TRACE_LINE_JOBS {}", serde_json::json!(cells));
    }
    for &cell in &line_cells {
        let key = (cell.x, cell.y);
        if by_position
            .get(&key)
            .is_some_and(|unit| unit.owner != player)
        {
            continue;
        }
        if let Some(needed) = &needed {
            if needed.contains(&cell) {
                jobs.push(Job::UrgentLine(cell));
            }
            continue;
        }
        if enemy_reach.contains(&key) {
            jobs.push(Job::UrgentLine(cell));
        } else {
            jobs.push(Job::Line(cell));
        }
    }

    // 重み行列（実行できない組は 0）
    let mut weights = vec![vec![0_u64; 0]; capturers.len()];
    let mut start_jobs: Vec<Job> = Vec::new();
    // 占領開始は歩兵ごとに完了手番数が違うので、拠点ごとに 1 列（手番数は最良の歩兵で表す）
    for &(position, points, _, _) in &properties {
        let actions = capturers
            .iter()
            .map(|unit| {
                crate::ai::v4::property_control::capture_actions_needed(
                    points,
                    crate::ai::v4::property_control::capture_power_from_hp(unit.hp),
                )
            })
            .min()
            .unwrap_or(u32::MAX);
        if actions >= 2 {
            start_jobs.push(Job::Start(position, actions));
        }
    }
    jobs.extend(start_jobs);
    let total = capturers.len() as u64;
    // 試験（`OPENWARS_V4_CAPTURE_PRODUCTION_FIRST=1`）: 敵の生産拠点での占領を上の段にする。
    // 段（重みの辞書式）は `tiered_weight`。
    // 敵の生産拠点の上にいれば敵はそこで生産できず、占領を終えれば生産拠点が減る（人間戦 T13: 人間は
    // この手番で終えられる手前の都市 (2,9) より、敵の首都周りの生産拠点 (2,11)(3,10) へ歩兵を送った）。
    let production_sites = if capture_production_first() {
        enemy_production_cells(world, player)
    } else {
        Vec::new()
    };
    let capture_first = capture_before_line();
    let tiered = |job: Job| -> u64 {
        tiered_weight(
            job,
            total,
            capture_production_first().then_some(production_sites.as_slice()),
            capture_first,
        )
    };
    // 試験（`OPENWARS_V4_MEANINGFUL_TIES=1`）: 段の重みが同じ割当の決着。歩兵と仕事の組ごとに
    // 移動距離の短さ（近い仕事を近い歩兵へ。遠くの歩兵を引き抜くと、その歩兵の近くの仕事が空く）、
    // 次に「HP × 仕事のマスの危険度」（強い歩兵を危ないマスへ。弱った歩兵は次の敵手番にほぼ倒される）を、
    // 段の重みの下の桁に足す（段の辞書式の順は変えない）
    // さらに `OPENWARS_V4_CAPTURE_NEUTRAL_FRONTIER=1` がオンのときは、現在安全かつ中立の占領開始
    // （`Job::Start`）に限り、距離の短さより敵首都への近さを優先する（序盤の占領配置改善）。
    const THREAT_CAP: u64 = 10;
    const DISTANCE_CAP: u64 = 31;
    let hp_threat_unit = 100 * THREAT_CAP + 1;
    let dist_unit = (DISTANCE_CAP + 1) * hp_threat_unit;
    let pair_unit = if contested_first {
        (DISTANCE_CAP + 2) * dist_unit
    } else {
        dist_unit
    };
    let scale = pair_unit * total + 1;
    let job_threat = if ties {
        jobs.iter()
            .map(|job| threat(job.position()).min(THREAT_CAP))
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let own_capitals = if ties && contested_first {
        world
            .iter_entities()
            .filter_map(|entity| {
                let property = entity.get::<Property>()?;
                (property.terrain == crate::resources::Terrain::Capital
                    && property.owner_id == Some(player))
                .then(|| entity.get::<GridPosition>().copied())
                .flatten()
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let enemy_capitals = if ties && contested_first {
        world
            .iter_entities()
            .filter_map(|entity| {
                let property = entity.get::<Property>()?;
                (property.terrain == crate::resources::Terrain::Capital
                    && property.owner_id.is_some_and(|owner| owner != player))
                .then(|| entity.get::<GridPosition>().copied())
                .flatten()
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let neutral_capital_priority = if ties && contested_first && !enemy_capitals.is_empty() {
        jobs.iter()
            .map(|job| {
                let Job::Start(pos, _) = *job else {
                    return 0;
                };
                let Some((_, _, neutral, terrain)) =
                    properties.iter().find(|(p, _, _, _)| *p == pos)
                else {
                    return 0;
                };
                if !neutral {
                    return 0;
                }
                let in_own_production = registry.is_production_facility(terrain.as_str())
                    && crate::systems::production::is_within_production_range(
                        &own_capitals,
                        pos.x,
                        pos.y,
                        map.topology,
                    );
                if in_own_production {
                    return DISTANCE_CAP + 1;
                }
                let dist_to_cap = enemy_capitals
                    .iter()
                    .map(|cap| u64::from(map.distance(pos.x, pos.y, cap.x, cap.y)))
                    .min()
                    .unwrap_or(DISTANCE_CAP)
                    .min(DISTANCE_CAP);
                DISTANCE_CAP - dist_to_cap
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let refine = |base: u64, unit: &UnitView, j: usize| -> u64 {
        if !ties || base == 0 {
            return base;
        }
        let cell = jobs[j].position();
        let distance = u64::from(map.distance(unit.position.x, unit.position.y, cell.x, cell.y))
            .min(DISTANCE_CAP);
        let cap_bonus = neutral_capital_priority.get(j).copied().unwrap_or(0);
        base * scale
            + cap_bonus * dist_unit
            + (DISTANCE_CAP - distance) * hp_threat_unit
            + u64::from(unit.hp.min(100)) * job_threat[j]
    };
    // 入れ替えが要る完了占領は、少しだけ軽くする（同数なら入れ替えの少ない割当）
    let mut needs_swap = vec![vec![false; jobs.len()]; capturers.len()];
    // 歩兵ごとの到達マス（陣地線の交代でも使う）
    let mut reaches = Vec::with_capacity(capturers.len());
    for (i, unit) in capturers.iter().enumerate() {
        let power = crate::ai::v4::property_control::capture_power_from_hp(unit.hp);
        let reach = reachable(map, registry, &occupied, unit);
        let mut pair_weight = |j: usize, job: &Job| -> u64 {
            let position = job.position();
            let key = (position.x, position.y);
            let here = unit.position == position;
            let free = !by_position.contains_key(&key) && reach.contains(&key);
            match *job {
                Job::Complete(_) => {
                    let points = properties
                        .iter()
                        .find(|(p, _, _, _)| *p == position)
                        .map_or(u32::MAX, |(_, points, _, _)| *points);
                    if power < points {
                        return 0;
                    }
                    if here || free {
                        return tiered(*job);
                    }
                    // 乗っている味方を退かせれば入れるか
                    match by_position.get(&key) {
                        Some(occupant) if occupant.owner == player && occupant.available => {
                            let mut without = occupied.clone();
                            without.remove(&key);
                            if reachable(map, registry, &without, unit).contains(&key) {
                                needs_swap[i][j] = true;
                                tiered(*job) - 1
                            } else {
                                0
                            }
                        }
                        _ => 0,
                    }
                }
                Job::Start(_, _) => {
                    if !(here || free) {
                        return 0;
                    }
                    let actions = crate::ai::v4::property_control::capture_actions_needed(
                        properties
                            .iter()
                            .find(|(p, _, _, _)| *p == position)
                            .map_or(u32::MAX, |(_, points, _, _)| *points),
                        power,
                    );
                    if actions < 2 {
                        return 0;
                    }
                    tiered(Job::Start(position, actions))
                }
                Job::UrgentLine(_) | Job::Line(_) => {
                    if here || free {
                        job.weight(total)
                    } else {
                        0
                    }
                }
            }
        };
        let row = jobs
            .iter()
            .enumerate()
            .map(|(j, job)| refine(pair_weight(j, job), unit, j))
            .collect::<Vec<_>>();
        weights[i] = row;
        reaches.push(reach);
    }

    // 最大重みの対応づけ = 費用 (BIG - 重み) の最小費用割当。実行できない組は割当なしより悪くする
    // 試験 `MEANINGFUL_TIES` では重みが下の桁の分だけ大きくなるので、費用の上限も上げる
    let big: u64 = if ties { 1 << 60 } else { 1 << 50 };
    let costs = weights
        .iter()
        .map(|row| {
            row.iter()
                .map(|&w| if w == 0 { big * 2 } else { big - w })
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let matching = if jobs.is_empty() {
        vec![None; capturers.len()]
    } else {
        // 割当なしの列（費用 big）を歩兵の数だけ足し、誰も無理に割り当てないようにする
        let padded = costs
            .iter()
            .map(|row| {
                let mut row = row.clone();
                row.extend(std::iter::repeat_n(big, capturers.len()));
                row
            })
            .collect::<Vec<_>>();
        crate::ai::assignment_solver::min_cost_assignment(&padded, big * 2)
            .into_iter()
            .map(|j| j.filter(|&j| j < jobs.len()))
            .collect()
    };
    let pairs = matching
        .iter()
        .enumerate()
        .filter_map(|(i, j)| j.filter(|&j| weights[i][j] > 0).map(|j| (i, j)))
        .collect::<Vec<_>>();
    if pairs.is_empty() {
        return None;
    }

    // 保持役（陣地線のマスにとどまる歩兵）と、まだ入っていない入線役を記録する
    let mut holders = HashSet::default();
    let mut entrants = HashMap::default();
    for &(i, j) in &pairs {
        if matches!(jobs[j], Job::UrgentLine(_) | Job::Line(_)) {
            if capturers[i].position == jobs[j].position() {
                holders.insert(capturers[i].entity);
            } else {
                entrants.insert(capturers[i].entity, jobs[j].position());
            }
        }
    }
    let lines = if line_entry_after_fire() {
        Lines::Defer
    } else {
        Lines::All
    };
    // 後回しにした入線（入線先から確定撃破できれば攻撃）
    let entry = (lines == Lines::Defer)
        .then(|| {
            pairs.iter().find_map(|&(i, j)| {
                (matches!(jobs[j], Job::UrgentLine(_) | Job::Line(_))
                    && capturers[i].position != jobs[j].position())
                .then(|| {
                    // 診断: 入線の仕事の種類（急ぎか）と、その時点の敵の数（行動は変えない）
                    if std::env::var_os("OPENWARS_TRACE_LINE_ENTRY").is_some() {
                        eprintln!(
                            "TRACE_LINE_ENTRY {}",
                            serde_json::json!({
                                "unit": [capturers[i].position.x, capturers[i].position.y],
                                "cell": [jobs[j].position().x, jobs[j].position().y],
                                "urgent": matches!(jobs[j], Job::UrgentLine(_)),
                                "enemies": all.iter().filter(|u| u.owner != player).count(),
                            })
                        );
                    }
                    command_for(
                        capturers[i],
                        jobs[j],
                        world,
                        map,
                        registry,
                        &by_position,
                        player,
                    )
                })
            })
        })
        .flatten();

    // 試験: 弱った保持役を陣地線上の味方へ合流させ、空いたマスを仕事のない歩兵に渡す
    let relief = line_relief::enabled()
        .then(|| {
            line_relief::decide(
                world,
                &all,
                &capturers,
                &reaches,
                &pairs,
                &jobs,
                &line_cells,
            )
        })
        .flatten();

    // 次の 1 手（保持役はここでは動かさない）
    let action = (|| -> Option<(Entity, AiCommand)> {
        // 実行順: 完了（入れ替え不要）→ 入れ替えの退去 → 陣地線 → 占領開始
        for &(i, j) in &pairs {
            if matches!(jobs[j], Job::Complete(_)) && !needs_swap[i][j] {
                return Some((
                    capturers[i].entity,
                    AiCommand::Capture {
                        target_pos: jobs[j].position(),
                    },
                ));
            }
        }
        let planned = pairs
            .iter()
            .map(|&(_, j)| (jobs[j].position().x, jobs[j].position().y))
            .collect::<HashSet<_>>();
        for &(i, j) in &pairs {
            if !needs_swap[i][j] {
                continue;
            }
            let position = jobs[j].position();
            let Some(occupant) = by_position.get(&(position.x, position.y)) else {
                continue;
            };
            // 退く味方自身に仕事があればそれを先に実行する（その移動で拠点が空く）
            if let Some(&(oi, oj)) = pairs
                .iter()
                .find(|(oi, _)| capturers[*oi].entity == occupant.entity)
            {
                return Some(command_for(
                    capturers[oi],
                    jobs[oj],
                    world,
                    map,
                    registry,
                    &by_position,
                    player,
                ));
            }
            let destination = reachable(map, registry, &occupied, occupant)
                .into_iter()
                .filter(|&(x, y)| {
                    (x, y) != (position.x, position.y)
                        && !occupied.contains_key(&(x, y))
                        && !planned.contains(&(x, y))
                        && !is_own_production(world, registry, player, x, y)
                })
                .min_by_key(|&(x, y)| (map.distance(x, y, position.x, position.y), y, x));
            let Some(destination) = destination else {
                continue;
            };
            return Some((
                occupant.entity,
                AiCommand::Wait {
                    target_pos: GridPosition {
                        x: destination.0,
                        y: destination.1,
                    },
                },
            ));
        }
        // 陣地線の交代（入線と占領開始より先に、空くマスを作る）
        if let Some(action) = relief {
            return Some(action);
        }
        for phase in 0..2 {
            for &(i, j) in &pairs {
                let is_phase = match jobs[j] {
                    // 保持役（すでに陣地線のマスにいる）は後で decide_holder_action が動かす
                    Job::UrgentLine(_) | Job::Line(_) => {
                        phase == 0
                            && lines == Lines::All
                            && capturers[i].position != jobs[j].position()
                    }
                    Job::Start(_, _) => phase == 1,
                    Job::Complete(_) => false,
                };
                if is_phase {
                    return Some(command_for(
                        capturers[i],
                        jobs[j],
                        world,
                        map,
                        registry,
                        &by_position,
                        player,
                    ));
                }
            }
        }
        None
    })();
    Some(LinePlan {
        action,
        entry,
        holders,
        entrants,
    })
}

/// 仕事の重み。`sites`（敵の生産拠点、試験がオフなら `None`）があるときの段:
/// 占領を終える（拠点の種類によらず）＞ 生産拠点で占領を始める（完了までの手番の少ない順）＞ 急ぎの陣地線
/// ＞ 生産拠点以外で占領を始める ＞ 急がない陣地線。各段は下の段をすべて合わせたより重い（`units` 体まで）。
/// 占領を終えられる拠点は終えたうえで、占領を始めるときは生産拠点を優先する（人間戦 T13: 人間は (1,9) の
/// 占領を終え、手前の都市の開始より敵の首都周りの生産拠点 (2,11)(3,10) での開始を選んだ）。
/// `capture_first`（試験 `OPENWARS_V4_CAPTURE_BEFORE_LINE`）なら占領の開始を急ぎの陣地線より上の段にする。
fn tiered_weight(job: Job, units: u64, sites: Option<&[GridPosition]>, capture_first: bool) -> u64 {
    // 試験: 占領の開始を急ぎの陣地線より上の段にする（終える > 生産拠点で始める > 生産拠点以外で始める
    // > 急ぎの陣地線 > 急がない陣地線）
    if capture_first {
        // 各段は「下の段の最大の重み × 部隊数」を上回る。(8 − 手番数) は 1〜7 なので 8 で段を区切る
        let step = units + 1;
        let on_site = sites.is_some_and(|sites| sites.contains(&job.position()));
        let left = |actions: u32| 8 - u64::from(actions.min(7));
        return match job {
            Job::Complete(_) => 512 * step.pow(4),
            Job::Start(_, actions) if on_site => 64 * step.pow(3) * left(actions),
            Job::Start(_, actions) => 8 * step.pow(2) * left(actions),
            Job::UrgentLine(_) => 8 * step,
            Job::Line(_) => 1,
        };
    }
    let Some(sites) = sites else {
        return job.weight(units);
    };
    let step = units + 1;
    match job {
        // 開始の段は (8 − 手番数) が 1〜7 なので 8 倍して、最も軽い開始でも急ぎの陣地線の全員分を上回る。
        // 終える段は開始の段の全員分（最大 7×8）を上回るように 64 倍する
        Job::Complete(_) => step.pow(4) * 64,
        Job::Start(position, actions) if sites.contains(&position) => {
            step.pow(3) * 8 * (8 - u64::from(actions.min(7)))
        }
        _ => job.weight(units),
    }
}

/// 試験スイッチ（`OPENWARS_V4_HOLDER_SURVIVAL=1`、既定オフ）: 陣地線の保持役を次の敵手番に生き延びさせる。
/// 1. 待てば生き延びる保持役は、倒しきれない攻撃で反撃を受けて生き延びられなくなるなら攻撃しない。
/// 2. 陣地線の交代で、保持役が今の HP では次の敵手番に倒されるなら、行動を終えた合流先へ、HP の上限を
///    超える分を捨てる合流も行う（倒されればその HP はすべて失われる。合流先の行動は失わない）。
///
/// 人間戦 T8: 人間は (1,7) の HP58 で攻撃せず HP58 のまま残し、(5,7) の HP38 を (4,7) の HP64 へ合流させて
/// （合計 102、2 は上限で捨てる）空いた (5,7) へ HP100 の歩兵を入れた。V4 は (1,7) で倒しきれない攻撃をして
/// 反撃で HP31〜34 になり、(5,7) の HP38 を残した。
pub(crate) fn holder_survival() -> bool {
    std::env::var("OPENWARS_V4_HOLDER_SURVIVAL").as_deref() == Ok("1")
}

/// 試験（`OPENWARS_V4_CAPTURE_BEFORE_LINE=1`）: 占領の開始を急ぎの陣地線より上の段にする。人間戦の序盤
/// （T3）、人間は守る必要のある森を空けたまま、歩兵をすべて占領に使った（占領は収入と生産拠点を早く増やす）。
fn capture_before_line() -> bool {
    std::env::var("OPENWARS_V4_CAPTURE_BEFORE_LINE").as_deref() == Ok("1")
}

/// 試験（`OPENWARS_V4_CAPTURE_PRODUCTION_FIRST=1`）: 敵の生産拠点での占領を上の段にする。
fn capture_production_first() -> bool {
    std::env::var("OPENWARS_V4_CAPTURE_PRODUCTION_FIRST").as_deref() == Ok("1")
}

/// 試験（`OPENWARS_V4_CAPTURE_CONTESTED_FIRST=1`）: 中立拠点の占領開始に限り、
/// 自軍生産範囲内の中立生産拠点を最優先したうえで、残る中立拠点は敵首都に近い方を先に選ぶ
/// （敵所有拠点には適用しない）。
pub(crate) fn capture_contested_first() -> bool {
    std::env::var("OPENWARS_V4_CAPTURE_CONTESTED_FIRST").as_deref() == Ok("1")
}

/// 試験（`OPENWARS_V4_SAFE_SURE_KILL=1`、既定オフ）: 確定撃破の候補選び・保持役の攻撃で、
/// 領土外の敵を倒すと敵のいたマスが空くこと等により自軍の予測損失価値が純増し、
/// その増加分が倒す敵の価値を上回る低価値のとどめを候補から外す。
pub(crate) fn safe_sure_kill() -> bool {
    std::env::var("OPENWARS_V4_SAFE_SURE_KILL").as_deref() == Ok("1")
}

/// 試験（`OPENWARS_V4_VALUE_PER_TURN=1`、既定オフ）: 1ターンあたりの正味期待交換価値
/// （（期待与損害価値 − 期待反撃価値）÷ 到達ターン数）で、安い敵への確定撃破が
/// 高価値目標への削り・接近を横取りするのを防ぎ、接近目標も同基準で選ぶ。
/// 試験（`OPENWARS_V4_AIR_VPT_IN_TERRITORY=1`、既定オフ、[`value_per_turn`] と併用）: 航空部隊は、
/// 自陣側（陣地線上・自陣側）に入った敵を撃つときも、1ターンあたりの正味期待交換価値でほかの敵と比べる
/// （地上部隊は従来どおり自陣側の敵を比べずに優先する）。通し対局（cpRWP_VPT、T10〜T12）の爆撃機の行動
/// 36 回のうち、敵の砲台系を撃ったのは 1 回、森・自陣側の敵を撃ったのが 28 回（敵の砲台系の HP は
/// T9 192 → T12 183）。人間は T11〜T13 に爆撃機で砲台と重自走砲を倒した。
pub(crate) fn air_vpt_in_territory(stats: &crate::components::UnitStats) -> bool {
    stats.movement_type == crate::resources::MovementType::Air
        && std::env::var("OPENWARS_V4_AIR_VPT_IN_TERRITORY").as_deref() == Ok("1")
}

pub(crate) fn value_per_turn() -> bool {
    std::env::var("OPENWARS_V4_VALUE_PER_TURN").as_deref() == Ok("1")
}

/// 陣地線のマスおよび陣地線より自陣側（領土内）を判定するためのスナップショット。
pub(crate) struct TerritoryScope {
    line: HashSet<GridPosition>,
    line_vec: Vec<GridPosition>,
    own_sites: Vec<GridPosition>,
}

impl TerritoryScope {
    pub(crate) fn build(world: &World, player: PlayerId) -> Self {
        let line_vec = line_cells(world, player);
        let line = line_vec.iter().copied().collect::<HashSet<_>>();
        let own_sites = if line_vec.is_empty() {
            Vec::new()
        } else {
            world
                .iter_entities()
                .filter_map(|entity| {
                    let property = entity.get::<Property>()?;
                    (property.owner_id == Some(player))
                        .then(|| entity.get::<GridPosition>().copied())
                        .flatten()
                })
                .collect()
        };
        Self {
            line,
            line_vec,
            own_sites,
        }
    }

    /// マス `pos` が陣地線の上、または陣地線より自陣側（自軍所有拠点に最寄りの陣地線マスより近い）か。
    pub(crate) fn contains(&self, map: &Map, pos: GridPosition) -> bool {
        if self.line_vec.is_empty() {
            return false;
        }
        if self.line.contains(&pos) {
            return true;
        }
        if self.own_sites.is_empty() {
            return false;
        }
        let Some(nearest_front) = self
            .line_vec
            .iter()
            .copied()
            .min_by_key(|front| map.distance(pos.x, pos.y, front.x, front.y))
        else {
            return false;
        };
        let dist_pos = self
            .own_sites
            .iter()
            .map(|h| map.distance(h.x, h.y, pos.x, pos.y))
            .min()
            .unwrap_or(u32::MAX);
        let dist_front = self
            .own_sites
            .iter()
            .map(|h| map.distance(h.x, h.y, nearest_front.x, nearest_front.y))
            .min()
            .unwrap_or(u32::MAX);
        dist_pos < dist_front
    }
}

/// 敵部隊または敵の生産拠点を射程に収めた重自走砲は、生産枠を作るための退去対象から外す。
pub(crate) fn holds_front_battery(
    world: &World,
    player: PlayerId,
    position: GridPosition,
    stats: &UnitStats,
) -> bool {
    if stats.unit_type != crate::resources::UnitType::HeavySpGun {
        return false;
    }
    let map = world.resource::<Map>();
    let registry = world.resource::<MasterDataRegistry>();
    world.iter_entities().any(|e| {
        let Some(cell) = e.get::<GridPosition>() else {
            return false;
        };
        let distance = map.distance(position.x, position.y, cell.x, cell.y);
        (stats.min_range..=stats.max_range).contains(&distance)
            && ((e.get::<Faction>().is_some_and(|f| f.0 != player)
                && !e.contains::<Transporting>())
                || e.get::<Property>().is_some_and(|p| {
                    p.owner_id.is_some_and(|owner| owner != player)
                        && registry.is_production_facility(p.terrain.as_str())
                }))
    })
}

/// 陣地線のマス（初期の保持地点から求める）。
pub(crate) fn line_cells(world: &World, player: PlayerId) -> Vec<GridPosition> {
    let (Some(map), Some(registry)) = (
        world.get_resource::<Map>(),
        world.get_resource::<MasterDataRegistry>(),
    ) else {
        return Vec::new();
    };
    world
        .get_resource::<crate::ai::v4::hold_line::planner::InitialHoldSites>()
        .and_then(|sites| sites.line_for(player, map, registry))
        .map(|line| line.cells.clone())
        .unwrap_or_default()
}

/// 敵の生産拠点: 敵の所有で、生産施設の地形（マスターデータ）で、その所有者の首都から生産できる距離に
/// あるマス（エンジンの生産ルール `can_produce_at_tile` と同じ条件。占有は見ない）。
pub(crate) fn enemy_production_cells(world: &World, player: PlayerId) -> Vec<GridPosition> {
    let (Some(map), Some(registry)) = (
        world.get_resource::<Map>(),
        world.get_resource::<MasterDataRegistry>(),
    ) else {
        return Vec::new();
    };
    let properties = world
        .iter_entities()
        .filter_map(|entity| Some((*entity.get::<GridPosition>()?, *entity.get::<Property>()?)))
        .collect::<Vec<_>>();
    properties
        .iter()
        .filter_map(|(position, property)| {
            let owner = property.owner_id.filter(|owner| *owner != player)?;
            let capitals = properties
                .iter()
                .filter(|(_, p)| {
                    p.owner_id == Some(owner) && p.terrain == crate::resources::Terrain::Capital
                })
                .map(|(pos, _)| *pos)
                .collect::<Vec<_>>();
            (registry.is_production_facility(property.terrain.as_str())
                && crate::systems::production::is_within_production_range(
                    &capitals,
                    position.x,
                    position.y,
                    map.topology,
                ))
            .then_some(*position)
        })
        .collect()
}

fn is_own_production(
    world: &World,
    registry: &MasterDataRegistry,
    player: PlayerId,
    x: usize,
    y: usize,
) -> bool {
    world.iter_entities().any(|entity| {
        entity.get::<GridPosition>() == Some(&GridPosition { x, y })
            && entity.get::<Property>().is_some_and(|property| {
                property.owner_id == Some(player)
                    && registry.is_production_facility(property.terrain.as_str())
            })
    })
}

/// 仕事を実際の命令にする（陣地線のマスへの移動は待機。保持役の攻撃は decide_holder_action）。
fn command_for(
    unit: &UnitView,
    job: Job,
    world: &World,
    map: &Map,
    registry: &MasterDataRegistry,
    by_position: &HashMap<(usize, usize), &UnitView>,
    player: PlayerId,
) -> (Entity, AiCommand) {
    let position = job.position();
    match job {
        Job::Complete(_) | Job::Start(_, _) => (
            unit.entity,
            AiCommand::Capture {
                target_pos: position,
            },
        ),
        Job::UrgentLine(_) | Job::Line(_) => {
            let kill = line_entry_sure_kill()
                .then(|| sure_kill_from(world, map, registry, by_position, player, unit, position))
                .flatten();
            (
                unit.entity,
                match kill {
                    Some(target) => AiCommand::Attack {
                        target_pos: position,
                        target_entity: target,
                    },
                    None => AiCommand::Wait {
                        target_pos: position,
                    },
                },
            )
        }
    }
}

/// `tile` から乱数が最小でも倒しきれる隣の敵のうち、価格×HP が最大の敵。
fn sure_kill_from(
    world: &World,
    map: &Map,
    registry: &MasterDataRegistry,
    by_position: &HashMap<(usize, usize), &UnitView>,
    player: PlayerId,
    unit: &UnitView,
    tile: GridPosition,
) -> Option<Entity> {
    let chart = world.get_resource::<crate::resources::DamageChart>()?;
    let ties = meaningful_ties();
    map.get_adjacent(tile.x, tile.y)
        .into_iter()
        .filter_map(|cell| by_position.get(&cell))
        .filter(|foe| foe.owner != player)
        .filter(|foe| {
            let defense = map
                .get_terrain(foe.position.x, foe.position.y)
                .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain));
            crate::systems::combat::get_expected_damage(
                &unit.stats,
                unit.hp,
                (u32::MAX, u32::MAX),
                &foe.stats,
                defense,
                1,
                registry,
                chart,
                false,
            ) >= foe.hp
        })
        .max_by_key(|foe| {
            (
                u64::from(foe.stats.cost) * u64::from(foe.hp),
                std::cmp::Reverse(foe.tie_rank(ties)),
            )
        })
        .map(|foe| foe.entity)
}

#[cfg(test)]
mod tiered_tests {
    use super::*;

    /// 同点の最後の決着の順位: 試験がオンなら位置（行、列）の順で、部隊の番号にはよらない。
    #[test]
    fn tie_rank_orders_by_position_when_meaningful() {
        let mut world = World::new();
        let early = world.spawn_empty().id();
        let late = world.spawn_empty().id();
        let front = GridPosition { x: 5, y: 2 };
        let back = GridPosition { x: 1, y: 3 };
        // 位置: 行の小さい方が先（番号の大小と逆でも）
        assert!(tie_rank(true, late, front) < tie_rank(true, early, back));
        assert!(tie_rank(true, early, front) < tie_rank(true, late, back));
        // オフなら従来どおり番号の順
        assert!(tie_rank(false, early, back) < tie_rank(false, late, front));
    }

    /// 段: 占領を終える > 生産拠点で始める > 急ぎの陣地線 > 生産拠点以外で始める。各段は下の段を
    /// 全員が受け持っても上回る（辞書式）。
    #[test]
    fn production_site_starts_rank_below_completions_and_above_lines() {
        let units = 20;
        let site = GridPosition { x: 1, y: 1 };
        let other = GridPosition { x: 2, y: 2 };
        let sites = [site];
        let w = |job| tiered_weight(job, units, Some(&sites), false);
        let n = units;
        // 生産拠点以外で終える > 生産拠点で始める（最も重い2手番）を全員分
        assert!(w(Job::Complete(other)) > n * w(Job::Start(site, 2)));
        // 生産拠点で始める（最も軽い7手番）> 急ぎの陣地線を全員分
        assert!(w(Job::Start(site, 7)) > n * w(Job::UrgentLine(other)));
        // 急ぎの陣地線 > 生産拠点以外で始める を全員分（従来どおり）
        assert!(w(Job::UrgentLine(other)) > n * w(Job::Start(other, 2)));
        assert_eq!(w(Job::Complete(site)), w(Job::Complete(other)));
        // 試験がオフなら従来の重み
        assert_eq!(
            tiered_weight(Job::Start(site, 2), units, None, false),
            Job::Start(site, 2).weight(units)
        );
    }

    /// 占領の開始を陣地線より上の段にする: 終える > 生産拠点で始める > 生産拠点以外で始める > 急ぎの陣地線。
    #[test]
    fn capture_starts_rank_above_urgent_lines_when_capture_first() {
        let units = 20;
        let site = GridPosition { x: 1, y: 1 };
        let other = GridPosition { x: 2, y: 2 };
        let sites = [site];
        let w = |job| tiered_weight(job, units, Some(&sites), true);
        let n = units;
        assert!(w(Job::Complete(other)) > n * w(Job::Start(site, 2)));
        assert!(w(Job::Start(site, 7)) > n * w(Job::Start(other, 2)));
        assert!(w(Job::Start(other, 7)) > n * w(Job::UrgentLine(other)));
        assert!(w(Job::UrgentLine(other)) > n * w(Job::Line(other)));
        // 生産拠点の試験がオフでも、開始は陣地線より上
        let w = |job| tiered_weight(job, units, None, true);
        assert!(w(Job::Start(other, 7)) > n * w(Job::UrgentLine(other)));
    }

    fn test_world() -> World {
        let master = MasterDataRegistry::load().unwrap();
        let (mut world, _) =
            crate::setup::initialize_world_from_master_data(&master, "map_1").unwrap();
        let entities: Vec<Entity> = world.query::<Entity>().iter(&world).collect();
        for entity in entities {
            world.despawn(entity);
        }
        world.insert_resource(Map {
            width: 12,
            height: 12,
            tiles: vec![crate::resources::Terrain::Plains; 144],
            topology: crate::resources::GridTopology::Square,
        });
        world.remove_resource::<crate::ai::v4::hold_line::planner::InitialHoldSites>();
        world
    }

    fn spawn_test_unit(
        world: &mut World,
        player: u32,
        kind: crate::resources::UnitType,
        (x, y): (usize, usize),
    ) -> Entity {
        let stats = world
            .resource::<MasterDataRegistry>()
            .create_unit_stats(&crate::resources::master_data::UnitName(
                kind.as_str().to_owned(),
            ))
            .unwrap();
        let id =
            crate::components::UnitId(uuid::Uuid::from_u128(world.entities().len() as u128 + 1000));
        world
            .spawn((
                id,
                Faction(PlayerId(player)),
                GridPosition { x, y },
                Fuel {
                    current: stats.max_fuel,
                    max: stats.max_fuel,
                },
                crate::components::Ammo {
                    ammo1: stats.max_ammo1,
                    max_ammo1: stats.max_ammo1,
                    ammo2: stats.max_ammo2,
                    max_ammo2: stats.max_ammo2,
                },
                stats,
                Health {
                    current: 100,
                    max: 100,
                },
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id()
    }

    /// 中立の2都市が同段のとき、スイッチオンなら自軍生産範囲内を最優先し、
    /// 生産範囲外同士なら敵首都に近い方を選ぶ。敵所有都市では距離優先を維持する。
    #[test]
    fn contested_first_prefers_enemy_capital_proximity_only_for_neutral_starts() {
        use crate::resources::{Terrain, UnitType};
        // ケース1: 生産範囲外の2中立都市（(5,3) は距離1で後方、(5,5) は距離2で敵首都(5,10)に近い）
        let mut world = test_world();
        world.spawn((
            GridPosition { x: 5, y: 10 },
            Property::new(Terrain::Capital, Some(PlayerId(1)), 400),
        ));
        world.spawn((
            GridPosition { x: 5, y: 3 },
            Property::new(Terrain::City, None, 200),
        ));
        world.spawn((
            GridPosition { x: 5, y: 5 },
            Property::new(Terrain::City, None, 200),
        ));
        spawn_test_unit(&mut world, 2, UnitType::Infantry, (4, 3));

        let off_plan = decide_with(&world, PlayerId(2), &HashSet::default(), true, false).unwrap();
        assert!(matches!(
            off_plan.action,
            Some((_, AiCommand::Capture { target_pos })) if target_pos == GridPosition { x: 5, y: 3 }
        ));
        let on_plan = decide_with(&world, PlayerId(2), &HashSet::default(), true, true).unwrap();
        assert!(matches!(
            on_plan.action,
            Some((_, AiCommand::Capture { target_pos })) if target_pos == GridPosition { x: 5, y: 5 }
        ));

        // ケース2: 自軍首都(0,0)から生産範囲内の中立都市(1,0)は、範囲外の前線都市(4,0)より優先される
        let mut own_prod_world = test_world();
        own_prod_world.spawn((
            GridPosition { x: 0, y: 0 },
            Property::new(Terrain::Capital, Some(PlayerId(2)), 400),
        ));
        own_prod_world.spawn((
            GridPosition { x: 10, y: 0 },
            Property::new(Terrain::Capital, Some(PlayerId(1)), 400),
        ));
        own_prod_world.spawn((
            GridPosition { x: 1, y: 0 },
            Property::new(Terrain::City, None, 200),
        ));
        own_prod_world.spawn((
            GridPosition { x: 4, y: 0 },
            Property::new(Terrain::City, None, 200),
        ));
        spawn_test_unit(&mut own_prod_world, 2, UnitType::Infantry, (2, 0));
        let own_prod_plan = decide_with(
            &own_prod_world,
            PlayerId(2),
            &HashSet::default(),
            true,
            true,
        )
        .unwrap();
        assert!(matches!(
            own_prod_plan.action,
            Some((_, AiCommand::Capture { target_pos })) if target_pos == GridPosition { x: 1, y: 0 }
        ));

        // ケース3: 敵所有の都市ではスイッチオンでも距離優先（近い (5,3) を選ぶ）
        let mut enemy_owned_world = test_world();
        enemy_owned_world.spawn((
            GridPosition { x: 5, y: 10 },
            Property::new(Terrain::Capital, Some(PlayerId(1)), 400),
        ));
        enemy_owned_world.spawn((
            GridPosition { x: 5, y: 3 },
            Property::new(Terrain::City, Some(PlayerId(1)), 200),
        ));
        enemy_owned_world.spawn((
            GridPosition { x: 5, y: 5 },
            Property::new(Terrain::City, Some(PlayerId(1)), 200),
        ));
        spawn_test_unit(&mut enemy_owned_world, 2, UnitType::Infantry, (4, 3));
        let enemy_plan = decide_with(
            &enemy_owned_world,
            PlayerId(2),
            &HashSet::default(),
            true,
            true,
        )
        .unwrap();
        assert!(matches!(
            enemy_plan.action,
            Some((_, AiCommand::Capture { target_pos })) if target_pos == GridPosition { x: 5, y: 3 }
        ));
    }
}
