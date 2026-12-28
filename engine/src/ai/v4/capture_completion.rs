//! 占領役（歩兵）の 1 手番の仕事を、占領と陣地線の両方を対象に一度に割り当てる。
//!
//! 仕事と優先順（重みの辞書式）:
//!   1. この手番に完了できる占領（残り耐久 <= 歩兵の占領力（HP 由来））。占領の進みは拠点に残るので、
//!      途中まで進んだ拠点は誰が仕上げてもよい。拠点に乗った味方が自分で仕上げられなければ入れ替える。
//!   2. この手番に届く拠点での占領開始。敵の生産拠点を先に、完了までの手番数が少ない拠点ほど先。
//!   3. 次の敵手番に敵が入れる陣地線のマス（急ぎの陣地線）を、この手番に押さえる・保つ。
//!
//! 前にいる歩兵ほど陣地線に、工場から出たばかりの歩兵ほど後方の拠点に届くので、
//! 到達できる組だけを辺にした最大重みの対応づけで、自然に分担が決まる。座標や拠点の並び順は使わない。
//!
//! 計算量: 到達マスは歩兵ごと・敵ごとに 1 回（入れ替え候補だけ占有者を除いて再計算）、
//! 対応づけ（ハンガリー法）は O(n²m)。

use crate::ai::command::AiCommand;
use crate::ai::comparison::{Choice, Comparison, Key, Part, Relation, Rivals, Subject};
use crate::ai::decision_record::{note_comparison, note_rule, recording};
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
pub(crate) mod clear_blockers;
pub(crate) mod indirect_value;
pub(crate) mod line_need;
mod line_relief;
pub(crate) mod safe_advance;

pub(crate) mod sure_kill;

/// 同点の最後の決着に使う部隊の順位（小さいほど先）。盤面上の位置（行・列の順）で決め、Entity の番号
/// （生成順）にはよらない。
///
/// 番号で決めると、同じ盤面でも部隊を作った順で行動が変わる（同じ敵を撃てるロケットが2台あると、番号の
/// 小さい方が撃ち、残った方の行動から手番全体が分かれた）。各層は機会費用（その部隊でなければできない
/// 仕事を優先する）などで決め、最後の決着は盤面上の位置で決める。
fn tie_rank(position: GridPosition) -> u64 {
    ((position.y as u64) << 32) | position.x as u64
}

pub(in crate::ai::v4) struct UnitView {
    pub(in crate::ai::v4) entity: Entity,
    pub(in crate::ai::v4) position: GridPosition,
    pub(in crate::ai::v4) owner: PlayerId,
    pub(in crate::ai::v4) stats: UnitStats,
    pub(in crate::ai::v4) hp: u32,
    pub(in crate::ai::v4) ammo: (u32, u32),
    pub(in crate::ai::v4) fuel: u32,
    pub(in crate::ai::v4) available: bool,
}

pub(in crate::ai::v4) fn units(world: &World, skip: &HashSet<Entity>) -> Vec<UnitView> {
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
    result.sort_unstable_by_key(|unit| tie_rank(unit.position));
    result
}

impl UnitView {
    /// 同点の最後の決着に使う順位（[`tie_rank`]）。
    fn tie_rank(&self) -> u64 {
        tie_rank(self.position)
    }
}

pub(in crate::ai::v4) fn occupancy<'a>(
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

pub(in crate::ai::v4) fn reachable(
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
}

impl Job {
    fn position(self) -> GridPosition {
        match self {
            Job::Complete(p) | Job::UrgentLine(p) | Job::Start(p, _) => p,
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
    ordered.sort_unstable_by_key(|entity| {
        let position = world
            .get::<GridPosition>(*entity)
            .copied()
            .unwrap_or(GridPosition { x: 0, y: 0 });
        tie_rank(position)
    });
    let entity = *ordered.first()?;
    let position = *world.get::<GridPosition>(entity)?;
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

/// 直接攻撃の部隊と、攻撃に使える到達マス。
type DirectReach<'a> = (&'a UnitView, BTreeSet<(usize, usize)>);

/// 直接攻撃の部隊ごとの到達マス。`entrants`（入線を後回しにした歩兵）は入線先のマスからだけ攻撃に加わる。
/// `target_positions` が `Some(targets)` のときは、そのいずれかの敵から `max_movement.min(fuel) + 1`
/// マス以内に居る直接攻撃部隊だけ Reachable 計算を行う（範囲外の部隊はいかなる敵の隣接マスにも届かない）。
fn direct_reach<'a>(
    world: &World,
    player: PlayerId,
    all: &'a [UnitView],
    occupied: &HashMap<(usize, usize), OccupantInfo>,
    entrants: &HashMap<Entity, GridPosition>,
) -> Option<Vec<DirectReach<'a>>> {
    direct_reach_filtered(world, player, all, occupied, entrants, None)
}

fn direct_reach_filtered<'a>(
    world: &World,
    player: PlayerId,
    all: &'a [UnitView],
    occupied: &HashMap<(usize, usize), OccupantInfo>,
    entrants: &HashMap<Entity, GridPosition>,
    target_positions: Option<&[GridPosition]>,
) -> Option<Vec<DirectReach<'a>>> {
    let map = world.get_resource::<Map>()?;
    let registry = world.get_resource::<MasterDataRegistry>()?;
    Some(
        all.iter()
            .filter(|unit| {
                unit.owner == player
                    && unit.available
                    && unit.stats.min_range <= 1
                    && unit.stats.max_range >= 1
            })
            .filter(
                |unit| match (target_positions, entrants.get(&unit.entity)) {
                    (_, Some(_)) | (None, None) => true,
                    (Some(targets), None) => {
                        let reach_limit = unit.stats.max_movement.min(unit.fuel).saturating_add(1);
                        targets.iter().any(|foe_pos| {
                            map.distance(unit.position.x, unit.position.y, foe_pos.x, foe_pos.y)
                                <= reach_limit
                        })
                    }
                },
            )
            .map(|unit| match entrants.get(&unit.entity) {
                Some(tile) => (unit, BTreeSet::from([(tile.x, tile.y)])),
                None => (unit, reachable(map, registry, occupied, unit)),
            })
            .collect(),
    )
}

/// 利用可能な自軍間接部隊が射程内に捉えて期待ダメージ 1 以上を与えられる敵の位置一覧を返す。
fn targetable_foe_positions(
    world: &World,
    player: PlayerId,
    all: &[UnitView],
) -> Vec<GridPosition> {
    let Some(map) = world.get_resource::<Map>() else {
        return Vec::new();
    };
    let Some(chart) = world.get_resource::<crate::resources::DamageChart>() else {
        return Vec::new();
    };
    let shooters = all
        .iter()
        .filter(|unit| unit.owner == player && unit.available && unit.stats.min_range > 1)
        .collect::<Vec<_>>();
    if shooters.is_empty() {
        return Vec::new();
    }
    all.iter()
        .filter(|foe| foe.owner != player)
        .filter(|foe| {
            shooters.iter().any(|shooter| {
                let distance = map.distance(
                    shooter.position.x,
                    shooter.position.y,
                    foe.position.x,
                    foe.position.y,
                );
                (shooter.stats.min_range..=shooter.stats.max_range).contains(&distance)
                    && crate::ai::pruning::evaluate_attack_exchange(
                        world,
                        shooter.entity,
                        foe.entity,
                        shooter.position,
                        chart,
                    )
                    .is_some_and(|exchange| exchange.expected_damage > 0)
            })
        })
        .map(|foe| foe.position)
        .collect()
}

/// `skip` を除いた未行動の自軍間接部隊の中に、射程内の敵へ期待ダメージ 1 以上を出せる撃ち手が
/// 1 体でも居るかを高速に判定する。居なければ `indirect_fire_holds` 等の重い解析を丸ごと飛ばせる。
pub(crate) fn has_available_indirect_shot_candidate(
    world: &World,
    player: PlayerId,
    skip: &HashSet<Entity>,
) -> bool {
    let Some(map) = world.get_resource::<Map>() else {
        return false;
    };
    let Some(chart) = world.get_resource::<crate::resources::DamageChart>() else {
        return false;
    };
    let all = units(world, skip);
    let shooters = all
        .iter()
        .filter(|unit| unit.owner == player && unit.available && unit.stats.min_range > 1)
        .collect::<Vec<_>>();
    if shooters.is_empty() {
        return false;
    }
    shooters.into_iter().any(|shooter| {
        all.iter().any(|foe| {
            foe.owner != player
                && (shooter.stats.min_range..=shooter.stats.max_range).contains(&map.distance(
                    shooter.position.x,
                    shooter.position.y,
                    foe.position.x,
                    foe.position.y,
                ))
                && crate::ai::pruning::evaluate_attack_exchange(
                    world,
                    shooter.entity,
                    foe.entity,
                    shooter.position,
                    chart,
                )
                .is_some_and(|exchange| exchange.expected_damage > 0)
        })
    })
}

/// 間接部隊（その場から撃てる砲台・重自走砲・ロケット砲など）の1発を、その射撃が生む価値
/// （[`indirect_value`]: 与える損害と、後の直接攻撃で倒しやすくなる分・反撃が減る分）で選ぶ。
/// 撃ち手が生産施設を塞いでいて撃つ価値が生産より小さければ、撃たずに施設を空ける移動を返す。
/// `skip` の部隊は撃ち手にも直接攻撃の部隊にも数えない。`ranking` は撃ち手と標的の比べ方。
/// 価値のある射撃がなければ None。
pub(crate) fn decide_indirect_shot(
    world: &World,
    player: PlayerId,
    skip: &HashSet<Entity>,
    entrants: &HashMap<Entity, GridPosition>,
    ranking: indirect_value::ShotRanking,
) -> Option<(Entity, AiCommand)> {
    let all = units(world, skip);
    let target_positions = targetable_foe_positions(world, player, &all);
    if target_positions.is_empty() {
        return None;
    }
    let occupied = occupancy(all.iter());
    let directs = direct_reach_filtered(
        world,
        player,
        &all,
        &occupied,
        entrants,
        Some(&target_positions),
    )?;
    let choice =
        indirect_value::best_shot_detail(world, player, &all, &directs, &occupied, ranking)?;
    if let Some(destination) =
        indirect_value::vacate_for_production_if_needed(world, player, &choice, &all, &occupied)
    {
        note_rule(
            choice.shooter,
            "この射撃より、施設を空けて部隊を作る方が価値があります",
        );
        return Some((
            choice.shooter,
            AiCommand::Wait {
                target_pos: destination,
            },
        ));
    }
    Some((
        choice.shooter,
        AiCommand::Attack {
            target_pos: choice.position,
            target_entity: choice.target,
        },
    ))
}

/// 間接部隊の標的選び。1発が生む価値（与ダメージと、後の直接攻撃が受ける反撃の減り方）で
/// 撃ち手と標的を選ぶ（[`indirect_value`]）。価値のある射撃がなければ、直接攻撃の部隊による削りへ進む。
pub(crate) fn decide_softening_shot(
    world: &mut World,
    player: PlayerId,
    skip: &HashSet<Entity>,
    plan: &LinePlan,
) -> Option<(Entity, AiCommand)> {
    // 1発の価値が最大の射撃を撃つ。価値のある射撃がなければ直接攻撃の削りへ進む
    if let Some(action) = decide_indirect_shot(
        world,
        player,
        skip,
        &plan.entrants,
        indirect_value::ShotRanking::KillsFirst,
    ) {
        return Some(action);
    }
    let map = world.get_resource::<Map>()?;
    let registry = world.get_resource::<MasterDataRegistry>()?;
    let chart = world.get_resource::<crate::resources::DamageChart>()?;
    let all = units(world, skip);
    let occupied = occupancy(all.iter());
    // 入線を後回しにした歩兵は、入線先のマスからだけ攻撃に加わる
    let entrants = &plan.entrants;
    // 直接攻撃の部隊ごとの到達マス（この手番に 1 回だけ求める）
    let directs = direct_reach(world, player, &all, &occupied, entrants)?;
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
    let mut rivals = Rivals::begin();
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
            rivals.offer(|| {
                let command = AiCommand::Attack {
                    target_pos: from,
                    target_entity: target.entity,
                };
                Choice::new(
                    Subject::Unit(attacker.entity, command),
                    // 価格×HP を金額（満タンの HP が 100）にそろえる
                    vec![Key::higher("倒す敵の価値", value as f64 / 100.0)],
                )
            });
            if best_chip.as_ref().is_none_or(|(v, ..)| value > *v) {
                best_chip = Some((value, attacker.entity, from, target.entity));
            }
        }
    }
    let (_, attacker, from, target) = best_chip?;
    let command = AiCommand::Attack {
        target_pos: from,
        target_entity: target,
    };
    if let Some(comparison) = rivals.unit_move(attacker, &command, None, "先に調べた手を選びます")
    {
        note_comparison(attacker, || comparison);
    }
    Some((attacker, command))
}

fn decide(world: &World, player: PlayerId, skip: &HashSet<Entity>) -> Option<LinePlan> {
    let map = world.get_resource::<Map>()?;
    let registry = world.get_resource::<MasterDataRegistry>()?;
    let mut all = units(world, skip);
    crate::ai::v4::threat_forecast::resupply_enemies(world, registry, player, &mut all);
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
    // 地上の敵ごとの到達マス（マスの危険度の判定に使う）
    let enemy_reaches = all
        .iter()
        .filter(|unit| {
            unit.owner != player && unit.stats.movement_type != crate::resources::MovementType::Air
        })
        .map(|unit| (unit, reachable(map, registry, &occupied, unit)))
        .collect::<Vec<_>>();
    // 空の敵は地形にほぼ縛られないので、距離（移動力＋射程）で届くかを見積もる
    let air_enemies = all
        .iter()
        .filter(|unit| {
            unit.owner != player && unit.stats.movement_type == crate::resources::MovementType::Air
        })
        .collect::<Vec<_>>();
    // 試験: マスの危険度 = 次の敵手番にそのマスを攻撃できる敵の数（直接攻撃は隣へ届くか、間接攻撃は
    // 弾が残っていて、今の位置から射程内か。今の盤面で見積もる）
    let threat = |cell: GridPosition| -> u64 {
        enemy_reaches
            .iter()
            .filter(|(enemy, reach)| {
                if enemy.stats.min_range > 1 {
                    let distance = map.distance(enemy.position.x, enemy.position.y, cell.x, cell.y);
                    enemy.ammo.0 > 0
                        && (enemy.stats.min_range..=enemy.stats.max_range).contains(&distance)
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
    // 空けたら次の敵手番に敵が入れるマスだけを陣地線の仕事にする
    let needed = line_need::needed_cells(world, player, &line_cells);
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
                    "needed": needed.contains(cell),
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
        if needed.contains(&cell) {
            jobs.push(Job::UrgentLine(cell));
        }
    }

    // 重み行列（実行できない組は 0）
    let mut weights = vec![vec![0_u64; 0]; capturers.len()];
    let mut start_jobs: Vec<Job> = Vec::new();
    // 到達計算は占領開始の判定・割当・陣地線の交代で共有する。
    let reaches = capturers
        .iter()
        .map(|unit| reachable(map, registry, &occupied, unit))
        .collect::<Vec<_>>();
    let can_swap_into = |unit: &UnitView, key| {
        by_position
            .get(&key)
            .is_some_and(|occupant| occupant.owner == player && occupant.available)
            && {
                let mut without = occupied.clone();
                without.remove(&key);
                reachable(map, registry, &without, unit).contains(&key)
            }
    };
    // 届く歩兵で完了できない拠点にだけ、占領開始の列を作る。完了時は交代も許す。
    for &(position, points, _, _) in &properties {
        let key = (position.x, position.y);
        let actions = capturers
            .iter()
            .zip(&reaches)
            .filter(|(unit, reach)| {
                unit.position == position
                    || (!by_position.contains_key(&key) && reach.contains(&key))
            })
            .map(|(unit, _)| {
                crate::ai::v4::property_control::capture_actions_needed(
                    points,
                    crate::ai::v4::property_control::capture_power_from_hp(unit.hp),
                )
            })
            .min();
        if let Some(actions) = actions.filter(|&actions| actions >= 2)
            && !capturers.iter().any(|unit| {
                crate::ai::v4::property_control::capture_power_from_hp(unit.hp) >= points
                    && can_swap_into(unit, key)
            })
        {
            start_jobs.push(Job::Start(position, actions));
        }
    }
    jobs.extend(start_jobs);
    let total = capturers.len() as u64;
    // 敵の生産拠点での占領を上の段にする。段（重みの辞書式）は `tiered_weight`。
    // 敵の生産拠点の上にいれば敵はそこで生産できず、占領を終えれば生産拠点が減る（人間戦 T13: 人間は
    // この手番で終えられる手前の都市 (2,9) より、敵の首都周りの生産拠点 (2,11)(3,10) へ歩兵を送った）。
    let production_sites = enemy_production_cells(world, player);
    let tiered = |job: Job| -> u64 { assignment_weight(job, total, &production_sites) };
    // 段の重みが同じ割当の決着。歩兵と仕事の組ごとに
    // 移動距離の短さ（近い仕事を近い歩兵へ。遠くの歩兵を引き抜くと、その歩兵の近くの仕事が空く）、
    // 次に「HP × 仕事のマスの危険度」（強い歩兵を危ないマスへ。弱った歩兵は次の敵手番にほぼ倒される）を、
    // 段の重みの下の桁に足す（段の辞書式の順は変えない）
    // さらに、中立の占領開始（`Job::Start`）に限り、自軍生産範囲内の中立生産拠点を最優先したうえで、
    // 残る中立拠点は敵首都に近い方を先に選ぶ（敵所有拠点には適用しない）。
    const THREAT_CAP: u64 = 10;
    const DISTANCE_CAP: u64 = 31;
    const HP_THREAT_UNIT: u64 = 100 * THREAT_CAP + 1;
    const DIST_UNIT: u64 = (DISTANCE_CAP + 1) * HP_THREAT_UNIT;
    let pair_unit = (DISTANCE_CAP + 2) * DIST_UNIT;
    let scale = pair_unit * total + 1;
    let job_threat = jobs
        .iter()
        .map(|job| threat(job.position()).min(THREAT_CAP))
        .collect::<Vec<_>>();
    let own_capitals = world
        .iter_entities()
        .filter_map(|entity| {
            let property = entity.get::<Property>()?;
            (property.terrain == crate::resources::Terrain::Capital
                && property.owner_id == Some(player))
            .then(|| entity.get::<GridPosition>().copied())
            .flatten()
        })
        .collect::<Vec<_>>();
    let enemy_capitals = world
        .iter_entities()
        .filter_map(|entity| {
            let property = entity.get::<Property>()?;
            (property.terrain == crate::resources::Terrain::Capital
                && property.owner_id.is_some_and(|owner| owner != player))
            .then(|| entity.get::<GridPosition>().copied())
            .flatten()
        })
        .collect::<Vec<_>>();
    let neutral_capital_priority = if !enemy_capitals.is_empty() {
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
        if base == 0 {
            return base;
        }
        let cell = jobs[j].position();
        let distance = u64::from(map.distance(unit.position.x, unit.position.y, cell.x, cell.y))
            .min(DISTANCE_CAP);
        let cap_bonus = neutral_capital_priority.get(j).copied().unwrap_or(0);
        base * scale
            + cap_bonus * DIST_UNIT
            + (DISTANCE_CAP - distance) * HP_THREAT_UNIT
            + u64::from(unit.hp.min(100)) * job_threat[j]
    };
    // 入れ替えが要る完了占領は、少しだけ軽くする（同数なら入れ替えの少ない割当）
    let mut needs_swap = vec![vec![false; jobs.len()]; capturers.len()];
    for (i, (unit, reach)) in capturers.iter().zip(&reaches).enumerate() {
        let power = crate::ai::v4::property_control::capture_power_from_hp(unit.hp);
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
                    if can_swap_into(unit, key) {
                        needs_swap[i][j] = true;
                        tiered(*job) - 1
                    } else {
                        0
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
                Job::UrgentLine(_) => {
                    if here || free {
                        tiered(*job)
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
    }

    let pairs = solve_assignment(&weights);
    if pairs.is_empty() {
        return None;
    }
    // 判断の記録: 組 (歩兵, 仕事) を選んだ割当と、次点の割当。割当を何度も解き直すので、記録中だけ使う
    let tiers = AssignmentTiers {
        jobs: &jobs,
        units: total,
        scale,
        fine_units: (DIST_UNIT, HP_THREAT_UNIT),
        sites: &production_sites,
    };
    let note_pair = |entity: Entity, (i, j): (usize, usize)| {
        if !recording() {
            return;
        }
        let choice = |pair: (usize, usize), pairs: &[(usize, usize)]| {
            let (unit, command) = command_for(
                capturers[pair.0],
                jobs[pair.1],
                world,
                map,
                registry,
                &by_position,
                player,
            );
            Choice {
                parts: tiers.fine_parts(&weights, pairs),
                ..Choice::new(Subject::Unit(unit, command), tiers.keys(&weights, pairs))
            }
        };
        // 組を 1 つずつ固定して解き、重みの合計が最大の割当を次点にする
        let runner_up = |candidates: &mut dyn Iterator<Item = (usize, usize)>| {
            let sum = |pairs: &[(usize, usize)]| -> u64 {
                pairs.iter().map(|&(i, j)| weights[i][j]).sum()
            };
            candidates
                .filter_map(|pair| Some((pair, best_assignment_with(&weights, pair)?)))
                .max_by_key(|(pair, pairs)| (sum(pairs), std::cmp::Reverse(*pair)))
                .map(|(pair, pairs)| choice(pair, &pairs))
        };
        let own = runner_up(&mut (0..jobs.len()).filter(|other| *other != j).map(|j| (i, j)));
        let other = runner_up(
            &mut (0..capturers.len())
                .filter(|other| *other != i)
                .map(|i| (i, j)),
        );
        note_comparison(entity, || Comparison {
            first: choice((i, j), &pairs),
            others: [(Relation::SameUnit, own), (Relation::OtherUnit, other)]
                .into_iter()
                .filter_map(|(relation, choice)| Some((relation, choice?)))
                .collect(),
            tie: "割り当ての計算で先に見つかった組を選びます",
            rule: None,
            need: None,
        });
    };

    // 保持役（陣地線のマスにとどまる歩兵）と、まだ入っていない入線役を記録する
    let mut holders = HashSet::default();
    let mut entrants = HashMap::default();
    for &(i, j) in &pairs {
        if matches!(jobs[j], Job::UrgentLine(_)) {
            if capturers[i].position == jobs[j].position() {
                holders.insert(capturers[i].entity);
            } else {
                entrants.insert(capturers[i].entity, jobs[j].position());
            }
        }
    }
    // 後回しにした入線（入線先から確定撃破できれば攻撃）
    let entry = pairs.iter().find_map(|&(i, j)| {
        (matches!(jobs[j], Job::UrgentLine(_)) && capturers[i].position != jobs[j].position()).then(
            || {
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
                note_pair(capturers[i].entity, (i, j));
                command_for(
                    capturers[i],
                    jobs[j],
                    world,
                    map,
                    registry,
                    &by_position,
                    player,
                )
            },
        )
    });

    // 弱った保持役を陣地線上の味方へ合流させ、空いたマスを仕事のない歩兵に渡す
    let relief = line_relief::decide(
        world,
        &all,
        &capturers,
        &reaches,
        &pairs,
        &jobs,
        &line_cells,
    );

    // 次の 1 手（保持役はここでは動かさない）
    let action = (|| -> Option<(Entity, AiCommand)> {
        // 実行順: 完了（入れ替え不要）→ 入れ替えの退去 → 陣地線 → 占領開始
        for &(i, j) in &pairs {
            if matches!(jobs[j], Job::Complete(_)) && !needs_swap[i][j] {
                note_pair(capturers[i].entity, (i, j));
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
        // 組 `pair` の歩兵に場所をゆずるため、退く味方が拠点の隣などの空きマスへ動く手
        let step_aside = |occupant: &UnitView, pair: (usize, usize)| {
            let position = occupant.position;
            reachable(map, registry, &occupied, occupant)
                .into_iter()
                .filter(|&(x, y)| {
                    (x, y) != (position.x, position.y)
                        && !occupied.contains_key(&(x, y))
                        && !planned.contains(&(x, y))
                        && !is_own_production(world, registry, player, x, y)
                })
                .min_by_key(|&(x, y)| (map.distance(x, y, position.x, position.y), y, x))
                .map(|(x, y)| {
                    note_pair(occupant.entity, pair);
                    note_rule(
                        occupant.entity,
                        "この拠点の占領を終えられる歩兵に、場所をゆずります",
                    );
                    (
                        occupant.entity,
                        AiCommand::Wait {
                            target_pos: GridPosition { x, y },
                        },
                    )
                })
        };
        // 退く味方も、別の味方が退くのを待っている組
        let mut waiting = Vec::new();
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
                // その仕事も入れ替え待ちなら、まだ行き先に味方がいる。先頭の味方が退く手を探す
                if needs_swap[oi][oj] {
                    waiting.push((*occupant, (i, j)));
                    continue;
                }
                note_pair(occupant.entity, (oi, oj));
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
            if let Some(action) = step_aside(occupant, (i, j)) {
                return Some(action);
            }
        }
        // 互いに相手の拠点へ入ろうとしている。1 体が退けば、もう 1 体は占領を終えられる
        if let Some(action) = waiting
            .into_iter()
            .find_map(|(occupant, pair)| step_aside(occupant, pair))
        {
            return Some(action);
        }
        // 陣地線の交代（入線と占領開始より先に、空くマスを作る）
        if let Some((entity, command)) = relief {
            note_comparison(entity, || {
                Comparison::ruled(
                    Subject::Unit(entity, command.clone()),
                    "弱った部隊を合流させ、元気な歩兵に守りを替わります",
                )
            });
            return Some((entity, command));
        }
        // 陣地線への入線は後の層（[`LinePlan::entry`]）が出す。保持役（すでに陣地線のマスにいる）は
        // 後で decide_holder_action が動かす。
        for &(i, j) in &pairs {
            if matches!(jobs[j], Job::Start(_, _)) {
                note_pair(capturers[i].entity, (i, j));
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
        None
    })();
    Some(LinePlan {
        action,
        entry,
        holders,
        entrants,
    })
}

/// 重み（行が歩兵、列が仕事。0 は実行できない組）の合計が最大の割当を、組の一覧で返す。
fn solve_assignment(weights: &[Vec<u64>]) -> Vec<(usize, usize)> {
    let jobs = weights.first().map_or(0, Vec::len);
    if jobs == 0 {
        return Vec::new();
    }
    // 最大重みの対応づけ = 費用 (BIG - 重み) の最小費用割当。実行できない組は割当なしより悪くする
    // 重みが下の桁の分だけ大きくなるので、費用の上限も大きく取る
    let big: u64 = 1 << 60;
    // 割当なしの列（費用 big）を歩兵の数だけ足し、誰も無理に割り当てないようにする
    let costs = weights
        .iter()
        .map(|row| {
            row.iter()
                .map(|&w| if w == 0 { big * 2 } else { big - w })
                .chain(std::iter::repeat_n(big, weights.len()))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    crate::ai::assignment_solver::min_cost_assignment(&costs, big * 2)
        .into_iter()
        .enumerate()
        .filter_map(|(i, j)| Some((i, j.filter(|&j| j < jobs && weights[i][j] > 0)?)))
        .collect()
}

/// 組 `fixed` を必ず使うときの、重みの合計が最大の割当。その組を実行できなければ None。
fn best_assignment_with(
    weights: &[Vec<u64>],
    fixed: (usize, usize),
) -> Option<Vec<(usize, usize)>> {
    let (row, column) = fixed;
    if weights[row][column] == 0 {
        return None;
    }
    let mut rest = weights.to_vec();
    rest[row].fill(0);
    for weights in &mut rest {
        weights[column] = 0;
    }
    let mut pairs = solve_assignment(&rest);
    pairs.push(fixed);
    Some(pairs)
}

/// 割当の重みの合計を、段ごとの値に分ける（判断の記録用）。段の区切りは [`assignment_weight`] と同じ。
struct AssignmentTiers<'a> {
    jobs: &'a [Job],
    units: u64,
    /// 段の重みに掛けた数。これで割った余りが、段の同じ割当の決着に使う値
    scale: u64,
    /// 余りのうち、拠点の優先 1 と、近さ 1 マスの重さ
    fine_units: (u64, u64),
    sites: &'a [GridPosition],
}

impl AssignmentTiers<'_> {
    /// 比べた順に並べた値。順は重みの合計の順と一致する。
    fn keys(&self, weights: &[Vec<u64>], pairs: &[(usize, usize)]) -> Vec<Key> {
        let step = self.units + 1;
        let (mut completed, mut site_starts, mut starts) = (0, 0, 0);
        let (mut swaps, mut fine) = (0, 0);
        for &(i, j) in pairs {
            let weight = weights[i][j] / self.scale;
            fine += weights[i][j] % self.scale;
            match self.jobs[j] {
                Job::Complete(_) => {
                    completed += 1;
                    // 入れ替えが要る組は、重みを 1 だけ軽くしてある
                    swaps += u64::from(weight < 512 * step.pow(4));
                }
                Job::Start(position, _) if self.sites.contains(&position) => {
                    site_starts += weight / (64 * step.pow(3));
                }
                // 守る線への入線は、始める占領の 1 手番分と同じ重さなので、合わせて 1 つの値にする
                Job::Start(..) | Job::UrgentLine(_) => starts += weight / (8 * step.pow(2)),
            }
        }
        vec![
            Key::higher("この手番に終える占領の数", completed as f64),
            Key::higher(
                "敵の生産拠点で始める占領（早く終わるほど大きい）",
                site_starts as f64,
            ),
            Key::higher(
                "始める占領と守る線の点（早く終わる占領ほど大きい）",
                starts as f64,
            ),
            Key::lower("場所の入れ替えの数", swaps as f64),
            Key::higher("拠点の優先・近さ・危険度の点", fine as f64),
        ]
    }

    /// 最後の値の内訳。部隊ごとの点を足すと下の桁が上の桁へ繰り上がるので、V4 は 3 つを別々には
    /// 比べない。比べるのは合計だけである。
    fn fine_parts(&self, weights: &[Vec<u64>], pairs: &[(usize, usize)]) -> Vec<Part> {
        let (priority_unit, near_unit) = self.fine_units;
        let (mut priority, mut near, mut danger) = (0, 0, 0);
        for &(i, j) in pairs {
            let fine = weights[i][j] % self.scale;
            priority += fine - fine % priority_unit;
            near += fine % priority_unit - fine % near_unit;
            danger += fine % near_unit;
        }
        let part = |name, value: u64| Part {
            name,
            value: value as i32,
        };
        vec![
            part(
                "拠点の優先（自軍の首都の近くの生産拠点、次に敵の首都に近い拠点）",
                priority,
            ),
            part("近さ", near),
            part("強い歩兵を危ないマスへ送る点", danger),
        ]
    }
}

/// 仕事の重み。段: 占領を終える（拠点の種類によらず）＞ 生産拠点（`sites`: 敵の生産拠点）で占領を始める
/// （完了までの手番の少ない順）＞ 生産拠点以外で占領を始める ＞ 急ぎの陣地線。各段は下の段をすべて合わせた
/// より重い（`units` 体まで）。占領の開始は急ぎの陣地線より上の段にする。
/// 占領を終えられる拠点は終えたうえで、占領を始めるときは生産拠点を優先する（人間戦 T13: 人間は (1,9) の
/// 占領を終え、手前の都市の開始より敵の首都周りの生産拠点 (2,11)(3,10) での開始を選んだ）。
fn tiered_weight(job: Job, units: u64, sites: &[GridPosition]) -> u64 {
    // 各段は「下の段の最大の重み × 部隊数」を上回る。(8 − 手番数) は 1〜7 なので 8 で段を区切る
    let step = units + 1;
    let on_site = sites.contains(&job.position());
    let left = |actions: u32| 8 - u64::from(actions.min(7));
    match job {
        Job::Complete(_) => 512 * step.pow(4),
        Job::Start(_, actions) if on_site => 64 * step.pow(3) * left(actions),
        Job::Start(_, actions) => 8 * step.pow(2) * left(actions),
        Job::UrgentLine(_) => 8 * step,
    }
}

/// 割当に使う仕事の重み。急ぎの陣地線だけは [`tiered_weight`] より重く、生産拠点以外で始める占領の
/// 1 手番分と同じ重さになる。
fn assignment_weight(job: Job, units: u64, sites: &[GridPosition]) -> u64 {
    match job {
        Job::UrgentLine(_) => job.weight(units),
        Job::Complete(_) | Job::Start(..) => tiered_weight(job, units, sites),
    }
}

/// 航空部隊は、自陣側（陣地線上・自陣側）に入った敵を撃つときも、1ターンあたりの正味期待交換価値
/// （（期待与損害価値 − 期待反撃価値）÷ 到達ターン数）でほかの敵と比べる（地上部隊は自陣側の敵を比べずに
/// 優先する）。通し対局（cpRWP_VPT、T10〜T12）の爆撃機の行動36回のうち、敵の砲台系を撃ったのは1回、
/// 森・自陣側の敵を撃ったのが28回（敵の砲台系の HP は T9 192 → T12 183）。人間は T11〜T13 に爆撃機で
/// 砲台と重自走砲を倒した。
pub(crate) fn air_vpt_in_territory(stats: &crate::components::UnitStats) -> bool {
    stats.movement_type == crate::resources::MovementType::Air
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

/// 小規模マップの V4 が使う陣地線と、そのうち空けると次の敵の手番に敵の地上部隊が入れるマス。
/// どちらも位置（行・列）の順。陣地線を使わない盤面では None。
pub(crate) fn hold_line(
    world: &World,
    player: PlayerId,
) -> Option<(Vec<GridPosition>, Vec<GridPosition>)> {
    if !crate::ai::code_path::would_use_extended(world, player) {
        return None;
    }
    let mut cells = line_cells(world, player);
    if cells.is_empty() {
        return None;
    }
    let mut needed: Vec<_> = line_need::needed_cells(world, player, &cells)
        .into_iter()
        .collect();
    cells.sort_unstable_by_key(|at| (at.y, at.x));
    needed.sort_unstable_by_key(|at| (at.y, at.x));
    Some((cells, needed))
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
        Job::UrgentLine(_) => {
            let kill = sure_kill_from(world, map, registry, by_position, player, unit, position);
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
                std::cmp::Reverse(foe.tie_rank()),
            )
        })
        .map(|foe| foe.entity)
}

#[cfg(test)]
mod tiered_tests {
    use super::*;

    /// 同点の最後の決着の順位: 位置（行、列）の順で、部隊の番号にはよらない。
    #[test]
    fn tie_rank_orders_by_position() {
        let front = GridPosition { x: 5, y: 2 };
        let back = GridPosition { x: 1, y: 3 };
        let same_row = GridPosition { x: 6, y: 2 };
        // 行の小さい方が先、同じ行なら列の小さい方が先
        assert!(tie_rank(front) < tie_rank(back));
        assert!(tie_rank(front) < tie_rank(same_row));
    }

    /// 占領の開始を陣地線より上の段にする: 終える > 生産拠点で始める > 生産拠点以外で始める > 急ぎの陣地線。
    #[test]
    fn capture_starts_rank_above_urgent_lines() {
        let units = 20;
        let site = GridPosition { x: 1, y: 1 };
        let other = GridPosition { x: 2, y: 2 };
        let sites = [site];
        let w = |job| tiered_weight(job, units, &sites);
        let n = units;
        assert!(w(Job::Complete(other)) > n * w(Job::Start(site, 2)));
        assert!(w(Job::Start(site, 7)) > n * w(Job::Start(other, 2)));
        assert!(w(Job::Start(other, 7)) > n * w(Job::UrgentLine(other)));
        // 敵の生産拠点がなくても、開始は陣地線より上
        let w = |job| tiered_weight(job, units, &[]);
        assert!(w(Job::Start(other, 7)) > n * w(Job::UrgentLine(other)));
    }

    /// 固定なしの最適の割り当てに入る組は、固定しても合計が変わらず、ほかの組を固定した合計以上になる。
    #[test]
    fn fixing_the_chosen_pair_gives_the_best_total() {
        let weights = vec![vec![9, 8, 0], vec![9, 5, 4], vec![0, 7, 6]];
        let total =
            |pairs: &[(usize, usize)]| pairs.iter().map(|&(i, j)| weights[i][j]).sum::<u64>();
        let best = solve_assignment(&weights);
        assert_eq!(total(&best), 23);
        for i in 0..3 {
            for j in 0..3 {
                let fixed = best_assignment_with(&weights, (i, j));
                if weights[i][j] == 0 {
                    assert_eq!(fixed, None);
                    continue;
                }
                let fixed = fixed.unwrap();
                assert!(fixed.contains(&(i, j)));
                let columns: HashSet<_> = fixed.iter().map(|&(_, j)| j).collect();
                assert_eq!(columns.len(), fixed.len(), "同じ仕事を 2 度使わない");
                assert!(total(&fixed) <= 23);
                assert_eq!(total(&fixed) == 23, best.contains(&(i, j)));
            }
        }
    }

    /// 段ごとに分けた値の順が、重みの合計の順と一致する。
    #[test]
    fn assignment_keys_order_like_the_weights() {
        let at = |x| GridPosition { x, y: 0 };
        let jobs = [
            Job::Complete(at(0)),
            Job::Start(at(1), 2),
            Job::Start(at(2), 2),
            Job::UrgentLine(at(3)),
            Job::Start(at(4), 2),
        ];
        let sites = [at(1)];
        let (units, scale) = (3_u64, 1_000_u64);
        let weights: Vec<Vec<u64>> = (0..units)
            .map(|i| {
                (0..5_u64)
                    .map(|j| {
                        // 占領にかかる手番は歩兵ごとに違い、2 人目が終える占領には入れ替えが要る
                        let job = match jobs[j as usize] {
                            Job::Start(p, _) => Job::Start(p, 2 + i as u32),
                            job => job,
                        };
                        let swap = u64::from(i == 1 && j == 0);
                        let base = assignment_weight(job, units, &sites) - swap;
                        base * scale + (i * 37 + j * 91) % 300
                    })
                    .collect()
            })
            .collect();
        let tiers = AssignmentTiers {
            jobs: &jobs,
            units,
            scale,
            fine_units: (100, 10),
            sites: &sites,
        };
        // すべての割り当て（None は仕事なし）
        let mut all = vec![Vec::new()];
        for i in 0..units as usize {
            all = all
                .into_iter()
                .flat_map(|pairs: Vec<(usize, usize)>| {
                    let free = (0..5).filter(|j| !pairs.iter().any(|(_, used)| used == j));
                    let taken: Vec<_> = free
                        .map(|j| pairs.iter().copied().chain([(i, j)]).collect())
                        .collect();
                    std::iter::once(pairs.clone()).chain(taken)
                })
                .collect();
        }
        assert!(all.len() > 100);
        let total =
            |pairs: &[(usize, usize)]| pairs.iter().map(|&(i, j)| weights[i][j]).sum::<u64>();
        for a in &all {
            for b in &all {
                assert_eq!(
                    crate::ai::comparison::compare(
                        &tiers.keys(&weights, a),
                        &tiers.keys(&weights, b)
                    ),
                    total(a).cmp(&total(b)),
                    "{a:?} {b:?}"
                );
            }
        }
    }

    /// 占領の割り当ての次点は、その歩兵の別の仕事と、その仕事を受け持つ別の歩兵。
    #[test]
    fn the_capture_plan_reports_another_job_and_another_unit() {
        use crate::ai::comparison::Relation;
        use crate::ai::decision_record::{DecisionLayer, capture, note_layer};
        use crate::resources::{Terrain, UnitType};
        let mut world = test_world();
        for y in [3, 5] {
            world.spawn((
                GridPosition { x: 5, y },
                Property::new(Terrain::City, None, 200),
            ));
            spawn_test_unit(&mut world, 2, UnitType::Infantry, (4, y));
        }
        let (action, record) = capture(|| {
            let action = plan(&world, PlayerId(2), &HashSet::default())
                .action
                .unwrap();
            note_layer(action.0, DecisionLayer::CapturePlan);
            action
        });
        let comparison = record.comparison.expect("比較の記録がない");
        assert_eq!(
            comparison.first.subject,
            Subject::Unit(action.0, action.1.clone())
        );
        let [(Relation::SameUnit, own), (Relation::OtherUnit, other)] =
            comparison.others.as_slice()
        else {
            panic!("次点がそろっていない: {comparison:?}");
        };
        // 同じ歩兵は別の拠点へ、別の歩兵は同じ拠点へ向かう
        assert!(matches!(own.subject, Subject::Unit(unit, _) if unit == action.0));
        assert!(
            matches!(&other.subject, Subject::Unit(unit, command) if *unit != action.0 && *command == action.1)
        );
    }

    /// 近い拠点より優先した拠点を選んだとき、近さでなく拠点の優先で決まったことが内訳で分かる。
    #[test]
    fn a_farther_site_is_explained_by_its_priority() {
        use crate::ai::decision_record::{DecisionLayer, capture, note_layer};
        use crate::resources::{Terrain, UnitType};
        let mut world = test_world();
        world.spawn((
            GridPosition { x: 5, y: 10 },
            Property::new(Terrain::Capital, Some(PlayerId(1)), 400),
        ));
        // (5,5) は (5,3) より遠いが、敵の首都に近い
        for y in [3, 5] {
            world.spawn((
                GridPosition { x: 5, y },
                Property::new(Terrain::City, None, 200),
            ));
        }
        spawn_test_unit(&mut world, 2, UnitType::Infantry, (4, 3));
        let (_, record) = capture(|| {
            let (unit, command) = plan(&world, PlayerId(2), &HashSet::default())
                .action
                .unwrap();
            note_layer(unit, DecisionLayer::CapturePlan);
            command
        });
        let comparison = record.comparison.expect("比較の記録がない");
        let near = &comparison.others[0].1;
        let part = |choice: &Choice, name: &str| {
            let part = choice.parts.iter().find(|part| part.name.starts_with(name));
            part.unwrap_or_else(|| panic!("{name} がない: {choice:?}"))
                .value
        };
        let first = &comparison.first;
        assert!(part(first, "拠点の優先") > part(near, "拠点の優先"));
        assert!(part(first, "近さ") < part(near, "近さ"));
        for choice in [first, near] {
            let total: i32 = choice.parts.iter().map(|part| part.value).sum();
            assert_eq!(choice.keys.last().unwrap().value, f64::from(total));
        }
    }

    fn test_world() -> World {
        let master = MasterDataRegistry::load().unwrap();
        let (mut world, _) =
            crate::setup::initialize_world_from_master_data(&master, "map_1").unwrap();
        let entities: Vec<Entity> = world
            .query_filtered::<Entity, With<crate::components::GridPosition>>()
            .iter(&world)
            .collect();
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
        let id = crate::components::UnitId(uuid::Uuid::from_u128(
            world.entities().count_spawned() as u128 + 1000,
        ));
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

    /// 届かない満タンの歩兵がいても、拠点上の負傷兵が占領を続ける。
    #[test]
    fn distant_healthy_infantry_does_not_prevent_partial_capture() {
        use crate::resources::{Terrain, UnitType};
        let mut world = test_world();
        let target = GridPosition { x: 1, y: 1 };
        let mut city = Property::new(Terrain::City, None, 200);
        city.capture_points = 80;
        world.spawn((target, city));
        let wounded = spawn_test_unit(&mut world, 2, UnitType::Infantry, (1, 1));
        world.get_mut::<Health>(wounded).unwrap().current = 50;
        spawn_test_unit(&mut world, 2, UnitType::Infantry, (11, 11));

        let plan = plan(&world, PlayerId(2), &HashSet::default());
        assert!(matches!(
            plan.action,
            Some((unit, AiCommand::Capture { target_pos })) if unit == wounded && target_pos == target
        ));
    }

    /// 中立の2都市が同段のとき、自軍生産範囲内を最優先し、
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

        let plan = decide(&world, PlayerId(2), &HashSet::default()).unwrap();
        assert!(matches!(
            plan.action,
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
        let own_prod_plan = decide(&own_prod_world, PlayerId(2), &HashSet::default()).unwrap();
        assert!(matches!(
            own_prod_plan.action,
            Some((_, AiCommand::Capture { target_pos })) if target_pos == GridPosition { x: 1, y: 0 }
        ));

        // ケース3: 敵所有の都市では距離優先（近い (5,3) を選ぶ）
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
        let enemy_plan = decide(&enemy_owned_world, PlayerId(2), &HashSet::default()).unwrap();
        assert!(matches!(
            enemy_plan.action,
            Some((_, AiCommand::Capture { target_pos })) if target_pos == GridPosition { x: 5, y: 3 }
        ));
    }

    /// 互いに相手の拠点でしか占領を終えられない 2 体は、1 体が空きマスへ退いてから、もう 1 体が占領する。
    /// 味方がいるままのマスへ入って重ならない。
    #[test]
    fn mutual_swap_steps_aside_instead_of_stacking() {
        use crate::resources::{Terrain, UnitType};
        let mut world = test_world();
        // (5,5) は弱った歩兵でも終えられ、(6,5) は元気な歩兵でなければ終えられない
        for ((x, y), points) in [((5, 5), 50), ((6, 5), 100)] {
            let mut property = Property::new(Terrain::City, None, 200);
            property.capture_points = points;
            world.spawn((GridPosition { x, y }, property));
        }
        let strong = spawn_test_unit(&mut world, 2, UnitType::Infantry, (5, 5));
        let weak = spawn_test_unit(&mut world, 2, UnitType::Infantry, (6, 5));
        world.get_mut::<Health>(weak).unwrap().current = 50;

        let ((aside, command), record) = crate::ai::decision_record::capture(|| {
            let action = plan(&world, PlayerId(2), &HashSet::default())
                .action
                .expect("1 体が退く");
            crate::ai::decision_record::note_layer(
                action.0,
                crate::ai::decision_record::DecisionLayer::CapturePlan,
            );
            action
        });
        let comparison = record.comparison.expect("比較の記録がない");
        assert!(
            comparison
                .rule
                .is_some_and(|rule| rule.contains("ゆずります"))
        );
        let AiCommand::Wait { target_pos } = command else {
            panic!("退く手ではない: {command:?}");
        };
        assert!(![(5, 5), (6, 5)].contains(&(target_pos.x, target_pos.y)));
        *world.get_mut::<GridPosition>(aside).unwrap() = target_pos;
        world.get_mut::<ActionCompleted>(aside).unwrap().0 = true;

        let (entity, command) = plan(&world, PlayerId(2), &HashSet::default())
            .action
            .expect("残った 1 体が占領する");
        assert!([strong, weak].contains(&entity) && entity != aside);
        let AiCommand::Capture { target_pos } = command else {
            panic!("占領ではない: {command:?}");
        };
        assert!([(5, 5), (6, 5)].contains(&(target_pos.x, target_pos.y)));
    }
}
