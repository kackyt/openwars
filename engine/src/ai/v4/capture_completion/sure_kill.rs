//! 乱数が最小でも倒しきれる直接攻撃（単独、または削り役＋仕上げ役の2体）を、
//! 他の敵を倒せる部隊を温存する順に割り当てる。
//!
//! - 撃破の判定は乱数の上乗せなしの基礎ダメージで行う（上乗せは 0 以上なので、どの seed でも撃破する）。
//! - 部隊の「温存価値」は、その部隊が単独で倒しきれる敵の数（移動力+1の範囲、射点の空きは問わない）。
//!   撃破の候補は、使う部隊の温存価値の合計が小さい順、同じなら撃破する敵の価格×HPが大きい順に選ぶ。
//!   重い部隊が弱った敵の仕上げに使われ、その部隊しか倒せない敵が残るのを避ける。
//! - 2体の組は削り役を先に撃ち、実盤面で残りHPを確かめてから仕上げ役を撃つ（手番をまたいで予約しない）。
//! - 座標・手番・調整定数は使わない。毎回、現在の盤面から選び直す。

use super::{UnitView, occupancy, reachable, units};
use crate::ai::command::AiCommand;
use crate::ai::comparison::{Choice, Comparison, Key, Rivals, Subject};
use crate::ai::decision_record::{note_comparison, recording};
use crate::ai::tactics::candidates::{air_move_preserves_return_fuel, airport_facts};
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, PlayerId};
use crate::resources::{DamageChart, Map, MatchState, TurnNumber, master_data::MasterDataRegistry};
use crate::systems::combat::get_expected_damage;
use bevy_ecs::prelude::*;
use std::collections::BTreeSet;

type Cell = (usize, usize);
type Action = (Entity, AiCommand);

/// 削り役が撃った後に、同じ手番で撃つ仕上げ役。
#[derive(Resource, Clone)]
pub(in crate::ai::v4) struct PendingFinish {
    player: PlayerId,
    turn: TurnNumber,
    finisher: Entity,
    tile: GridPosition,
    target: Entity,
}

fn trace(stage: &str, detail: serde_json::Value) {
    if std::env::var_os("OPENWARS_TRACE_SURE_KILL").is_some() {
        eprintln!(
            "TRACE_SURE_KILL {}",
            serde_json::json!({"stage": stage, "detail": detail})
        );
    }
}

/// 乱数の上乗せなしの基礎ダメージ（隣接マスから撃つ直接攻撃）。
pub(super) fn base(
    map: &Map,
    registry: &MasterDataRegistry,
    chart: &DamageChart,
    a: &UnitView,
    f: &UnitView,
) -> u32 {
    let defense = map
        .get_terrain(f.position.x, f.position.y)
        .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain));
    get_expected_damage(
        &a.stats, a.hp,
        // 敵手番の反撃でも弾を消費するため、攻撃時点の残弾で武器を選ぶ。
        a.ammo, &f.stats, defense, 1, registry, chart, false,
    )
}

fn attack(actor: Entity, tile: GridPosition, target: Entity) -> Action {
    (
        actor,
        AiCommand::Attack {
            target_pos: tile,
            target_entity: target,
        },
    )
}

/// 削り役の射撃が終わっていれば、仕上げ役の射撃を出す。残りHPが仕上げ役の最小ダメージを超えたら取りやめる。
pub(crate) fn continue_finish(
    world: &mut World,
    player: PlayerId,
    skip: &HashSet<Entity>,
) -> Option<Action> {
    let pending = world.remove_resource::<PendingFinish>()?;
    if pending.player != player
        || pending.turn != world.resource::<MatchState>().current_turn_number
    {
        return None;
    }
    let map = world.resource::<Map>();
    let registry = world.resource::<MasterDataRegistry>();
    let chart = world.resource::<DamageChart>();
    let all = units(world, skip);
    let finisher = all
        .iter()
        .find(|unit| unit.entity == pending.finisher && unit.available)?;
    let target = all.iter().find(|unit| unit.entity == pending.target)?;
    let board = occupancy(all.iter());
    let tile = (pending.tile.x, pending.tile.y);
    // 予約後に盤面が変わるため、仕上げ役も実行時の燃料と空港を確認する。
    let usable = (tile == (finisher.position.x, finisher.position.y)
        || (!board.contains_key(&tile)
            && reachable(map, registry, &board, finisher).contains(&tile)))
        && air_move_preserves_return_fuel(
            map,
            &airport_facts(world),
            player,
            &finisher.stats,
            finisher.position,
            pending.tile,
            finisher.fuel,
        );
    let damage = base(map, registry, chart, finisher, target);
    trace(
        "finish",
        serde_json::json!({"finisher": [finisher.position.x, finisher.position.y], "tile": tile,
            "target": [target.position.x, target.position.y], "hp": target.hp, "base": damage, "usable": usable}),
    );
    if !usable || damage < target.hp {
        return None;
    }
    let (finisher, command) = attack(finisher.entity, pending.tile, target.entity);
    note_comparison(finisher, || {
        Comparison::ruled(
            Subject::Unit(finisher, command.clone()),
            "組にした部隊が削った敵を、続けて倒しきります",
        )
    });
    Some((finisher, command))
}

/// 1つの撃破案（単独なら `chip` が None）。
#[derive(Clone)]
struct Plan {
    first: (Entity, GridPosition),
    finish: Option<(Entity, GridPosition)>,
    target: Entity,
    key: (std::cmp::Reverse<u32>, u64, std::cmp::Reverse<u64>),
    /// `key` が同点のときの、敵の生産拠点・ほかの撃破案とのぶつかりの次の決着（攻撃マスの防御が高い、
    /// 位置の順）。
    tie: (u32, std::cmp::Reverse<u64>),
    /// 攻撃マスのうち敵の生産拠点の上にある数（立てば次の敵手番にそこで生産されない）。
    sites: u32,
}

impl Plan {
    /// この案が使う部隊と攻撃マス。
    fn uses(&self) -> impl Iterator<Item = (Entity, GridPosition)> + '_ {
        std::iter::once(self.first).chain(self.finish)
    }

    /// 標的の違う案と、部隊か攻撃マスを取り合うか。
    fn conflicts(&self, other: &Plan) -> bool {
        self.target != other.target
            && self.uses().any(|(unit, tile)| {
                other
                    .uses()
                    .any(|(other_unit, other_tile)| unit == other_unit || tile == other_tile)
            })
    }
}

/// 選んだ撃破案 `chosen` と、比べたほかの案を記録する。値の並びは [`least_conflicting`] と同じ。
fn note_plans(plans: &[Plan], chosen: &Plan) {
    let mut rivals = Rivals::begin();
    for plan in plans {
        rivals.offer(|| {
            let (strength, value, cost) = plan.key;
            let mut keys = vec![
                Key::lower("使う部隊が単独で倒せる敵の数", strength.0),
                // 価格×HP を、ほかの判断と同じ金額（満タンの HP が 100）にそろえる
                Key::higher("倒す敵の価値", value as f64 / 100.0),
                Key::lower("使う部隊の費用", cost.0 as f64),
            ];
            // ここから後は、上の 3 つが並んだ案の決着にだけ使う
            if plan.key == chosen.key {
                let conflicts = plans.iter().filter(|other| plan.conflicts(other)).count();
                keys.extend([
                    Key::higher("敵の生産拠点の上に立つ部隊の数", plan.sites),
                    Key::lower("ほかの撃破と取り合う数", conflicts as f64),
                    Key::higher("攻撃するマスの防御", plan.tie.0),
                ]);
            }
            let act = |(unit, tile): (Entity, GridPosition)| attack(unit, tile, plan.target);
            let (unit, command) = act(plan.first);
            Choice {
                follow_up: plan.finish.map(act),
                ..Choice::new(Subject::Unit(unit, command), keys)
            }
        });
    }
    let (unit, command) = attack(chosen.first.0, chosen.first.1, chosen.target);
    let finish = chosen
        .finish
        .map(|(unit, tile)| attack(unit, tile, chosen.target));
    if let Some(comparison) =
        rivals.unit_move(unit, &command, finish.as_ref(), "位置の順に選びます")
    {
        note_comparison(unit, || comparison);
    }
}

/// `key` が最大の案のうち、
/// 1. 攻撃マスが敵の生産拠点の上にある数が多い（敵の生産を止める。ユーザー方針: 敵の生産拠点を押さえる）、
/// 2. ほかの撃破案（標的の違う案）と部隊や攻撃マスを取り合う数が少ない（その案を実行しても、ほかの撃破が
///    成り立ったまま残りやすい）、
/// 3. 攻撃マスの防御が高い、位置の順（部隊の番号にはよらない）の案を選ぶ。
fn least_conflicting(plans: Vec<Plan>) -> Option<Plan> {
    let top = plans.iter().map(|plan| plan.key).max()?;
    plans
        .iter()
        .filter(|plan| plan.key == top)
        .max_by_key(|plan| {
            let conflicts = plans.iter().filter(|other| plan.conflicts(other)).count();
            (plan.sites, std::cmp::Reverse(conflicts), plan.tie)
        })
        .cloned()
}

/// 確定撃破の次の1手。`holders` は陣地線のマスから動かさない部隊（その場からだけ撃つ）。
/// `entrants` は陣地線への入線を後回しにした部隊と、その入線先（入線先からだけ撃つ）。
pub(crate) fn decide(
    world: &mut World,
    player: PlayerId,
    skip: &HashSet<Entity>,
    holders: &HashSet<Entity>,
    entrants: &HashMap<Entity, GridPosition>,
) -> Option<Action> {
    let map = world.get_resource::<Map>()?;
    let registry = world.get_resource::<MasterDataRegistry>()?;
    let chart = world.get_resource::<DamageChart>()?;
    let all = units(world, skip);
    let board = occupancy(all.iter());
    let foes = all.iter().filter(|u| u.owner != player).collect::<Vec<_>>();
    let attackers = all
        .iter()
        .filter(|u| {
            u.owner == player && u.available && u.stats.min_range <= 1 && u.stats.max_range >= 1
        })
        .collect::<Vec<_>>();
    if foes.is_empty() || attackers.is_empty() {
        return None;
    }
    // 基礎ダメージは部隊×敵で1回だけ求める
    let damage = attackers
        .iter()
        .flat_map(|a| foes.iter().map(move |f| ((a.entity, f.entity), (*a, *f))))
        .map(|(key, (a, f))| (key, base(map, registry, chart, a, f)))
        .collect::<HashMap<_, _>>();
    // 温存価値: 単独で倒しきれる敵の数（保持役は隣接する敵だけ）。
    let strength = attackers
        .iter()
        .map(|a| {
            // 保持役は今のマス、入線を待つ部隊は入線先から隣だけ
            let (origin, range) = match entrants.get(&a.entity) {
                Some(tile) => (*tile, 1),
                None if holders.contains(&a.entity) => (a.position, 1),
                None => (a.position, a.stats.max_movement.saturating_add(1)),
            };
            let count = foes
                .iter()
                .filter(|f| {
                    map.distance(origin.x, origin.y, f.position.x, f.position.y) <= range
                        && damage[&(a.entity, f.entity)] >= f.hp
                })
                .count() as u32;
            (a.entity, count)
        })
        .collect::<HashMap<_, _>>();
    // 到達マスは移動できる部隊ごとに1回
    let reach = attackers
        .iter()
        .filter(|a| !holders.contains(&a.entity) && !entrants.contains_key(&a.entity))
        .map(|a| (a.entity, reachable(map, registry, &board, a)))
        .collect::<HashMap<Entity, BTreeSet<Cell>>>();
    // 入線先のマスは、その入線役のためにほかの部隊の射点から外す
    let reserved = entrants
        .values()
        .map(|tile| (tile.x, tile.y))
        .collect::<HashSet<_>>();
    let airports = airport_facts(world);
    // 通常射点に加え、保持位置や指定入線先から撃つ場合にも同じ燃料条件を使う。
    let fuel_allows = |a: &UnitView, (x, y): Cell| {
        air_move_preserves_return_fuel(
            map,
            &airports,
            player,
            &a.stats,
            a.position,
            GridPosition { x, y },
            a.fuel,
        )
    };
    let tiles_for = |a: &UnitView, f: &UnitView| -> Vec<Cell> {
        if let Some(tile) = entrants.get(&a.entity) {
            let cell = (tile.x, tile.y);
            let adjacent = map.distance(tile.x, tile.y, f.position.x, f.position.y) == 1;
            let open = cell == (a.position.x, a.position.y) || !board.contains_key(&cell);
            return if adjacent && open && fuel_allows(a, cell) {
                vec![cell]
            } else {
                Vec::new()
            };
        }
        let own = (a.position.x, a.position.y);
        map.get_adjacent(f.position.x, f.position.y)
            .into_iter()
            .filter(|&tile| {
                tile == own
                    || (!reserved.contains(&tile)
                        && reach.get(&a.entity).is_some_and(|cells| {
                            cells.contains(&tile) && !board.contains_key(&tile)
                        }))
            })
            .filter(|&tile| fuel_allows(a, tile))
            .collect()
    };
    let defense_of = |(x, y): Cell| {
        map.get_terrain(x, y)
            .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain))
    };
    // 防御の高いマスを選ぶ（同点は座標順）
    let pick = |tiles: &[Cell], except: Option<Cell>| -> Option<Cell> {
        tiles
            .iter()
            .copied()
            .filter(|tile| Some(*tile) != except)
            .max_by_key(|&(x, y)| (defense_of((x, y)), std::cmp::Reverse((y, x))))
    };
    let pos = |(x, y): Cell| GridPosition { x, y };
    // 撃破案の価値: 敵の価格×HP
    let kill_value = |f: &UnitView| u64::from(f.stats.cost) * u64::from(f.hp);
    let territory = super::TerritoryScope::build(world, player);
    // 各非占領ユニットが敵ごとに得られる
    // 「（期待与損害価値 − 期待反撃価値）÷ 到達ターン数」を見積もる。
    // 地上ユニットは今手番に実際に届く敵（1ターン）のみ、空中ユニットは地形・ZOCを飛び越えられるため
    // 距離ベースの複数ターン先の敵も含める。
    const MEAN_BONUS: u32 = 5;
    let unit_net_vpt = |a: &UnitView, h: &UnitView, turns: u32| -> u64 {
        let base_dmg = damage[&(a.entity, h.entity)];
        if base_dmg == 0 || turns == 0 {
            return 0;
        }
        let h_max_hp = world
            .get::<crate::components::Health>(h.entity)
            .map_or(100, |hp| hp.max)
            .max(1);
        let dealt = u64::from(h.stats.cost) * u64::from((base_dmg + MEAN_BONUS).min(h.hp))
            / u64::from(h_max_hp);
        let counter_val = if h.stats.min_range <= 1 && h.stats.max_range >= 1 {
            let a_max_hp = world
                .get::<crate::components::Health>(a.entity)
                .map_or(100, |hp| hp.max)
                .max(1);
            let c_base = get_expected_damage(
                &h.stats, h.hp, h.ammo, &a.stats, 0, 1, registry, chart, true,
            );
            if c_base > 0 {
                u64::from(a.stats.cost) * u64::from((c_base + MEAN_BONUS).min(a.hp))
                    / u64::from(a_max_hp)
            } else {
                0
            }
        } else {
            0
        };
        dealt.saturating_sub(counter_val) / u64::from(turns)
    };
    let best_other_vpt = |a: &UnitView, exclude: Entity| -> u64 {
        if a.stats.can_capture {
            return 0;
        }
        let is_air = a.stats.movement_type == crate::resources::MovementType::Air
            && !holders.contains(&a.entity)
            && !entrants.contains_key(&a.entity)
            && a.stats.max_movement > 0;
        foes.iter()
            .copied()
            .filter(|h| h.entity != exclude)
            .filter_map(|h| {
                let turns = if !tiles_for(a, h).is_empty() {
                    1
                } else if is_air {
                    // 今手番に攻撃できない敵（ZOCや経路封鎖を含む）は、距離が近くても最短2ターン先として扱う。
                    let d = map.distance(a.position.x, a.position.y, h.position.x, h.position.y);
                    d.saturating_sub(1).div_ceil(a.stats.max_movement).max(2)
                } else {
                    return None;
                };
                Some(unit_net_vpt(a, h, turns))
            })
            .max()
            .unwrap_or(0)
    };
    let mut plans: Vec<Plan> = Vec::new();
    let enemy_sites = super::enemy_production_cells(world, player);
    let on_site = |tile: Cell| enemy_sites.iter().any(|site| (site.x, site.y) == tile) as u32;
    for f in foes.iter().copied() {
        let in_territory = territory.contains(map, f.position);
        let target_max_hp = world
            .get::<crate::components::Health>(f.entity)
            .map_or(100, |h| h.max)
            .max(1);
        let target_value = u64::from(f.stats.cost) * u64::from(f.hp) / u64::from(target_max_hp);
        let options = attackers
            .iter()
            .copied()
            .filter_map(|a| {
                let d = damage[&(a.entity, f.entity)];
                let tiles = tiles_for(a, f);
                (d > 0 && !tiles.is_empty()).then_some((a, d, tiles))
            })
            .collect::<Vec<_>>();
        for (a, d, tiles) in &options {
            if *d >= f.hp {
                let tile = pick(tiles, None).unwrap();
                let value = kill_value(f);
                if (!in_territory || super::air_vpt_in_territory(&a.stats)) && !a.stats.can_capture
                {
                    let kill_net = unit_net_vpt(a, f, 1);
                    if best_other_vpt(a, f.entity) > kill_net {
                        continue;
                    }
                }
                plans.push(Plan {
                    first: (a.entity, pos(tile)),
                    finish: None,
                    target: f.entity,
                    key: (
                        std::cmp::Reverse(strength[&a.entity]),
                        value,
                        std::cmp::Reverse(u64::from(a.stats.cost)),
                    ),
                    tie: (defense_of(tile), std::cmp::Reverse(a.tie_rank())),
                    sites: on_site(tile),
                });
            }
        }
        // 2体の組: どちらも単独では倒せず、最小ダメージの合計で倒しきれる
        for (i, (c, dc, tc)) in options.iter().enumerate() {
            for (j, (g, dg, tg)) in options.iter().enumerate() {
                if i == j || *dc >= f.hp || *dg >= f.hp || dc + dg < f.hp {
                    continue;
                }
                // 同じ2体の順序違いは、基礎ダメージの小さい方を削り役にする
                if dc > dg {
                    continue;
                }
                let Some(finish_tile) = pick(tg, None) else {
                    continue;
                };
                let Some(chip_tile) = pick(tc, Some(finish_tile)) else {
                    continue;
                };
                let value = kill_value(f);
                // 航空部隊は自陣側の敵でも価値で比べる
                let compare = |u: &UnitView| !in_territory || super::air_vpt_in_territory(&u.stats);
                if (compare(c)
                    && !c.stats.can_capture
                    && best_other_vpt(c, f.entity) > target_value)
                    || (compare(g)
                        && !g.stats.can_capture
                        && best_other_vpt(g, f.entity) > target_value)
                {
                    continue;
                }
                plans.push(Plan {
                    first: (c.entity, pos(chip_tile)),
                    finish: Some((g.entity, pos(finish_tile))),
                    target: f.entity,
                    key: (
                        std::cmp::Reverse(strength[&c.entity] + strength[&g.entity]),
                        value,
                        std::cmp::Reverse(u64::from(c.stats.cost + g.stats.cost)),
                    ),
                    tie: (
                        defense_of(chip_tile) + defense_of(finish_tile),
                        std::cmp::Reverse(c.tie_rank().min(g.tie_rank())),
                    ),
                    sites: on_site(chip_tile) + on_site(finish_tile),
                });
            }
        }
    }
    let compared = recording().then(|| plans.clone());
    let plan = least_conflicting(plans)?;
    if let Some(plans) = compared {
        note_plans(&plans, &plan);
    }
    let at = |entity: Entity| {
        all.iter()
            .find(|u| u.entity == entity)
            .map(|u| [u.position.x, u.position.y])
    };
    trace(
        "plan",
        serde_json::json!({
            "first": at(plan.first.0), "first_tile": [plan.first.1.x, plan.first.1.y],
            "finish": plan.finish.map(|(e, t)| (at(e), [t.x, t.y])),
            "target": at(plan.target), "strength": plan.key.0.0, "value": plan.key.1,
        }),
    );
    if let Some((finisher, tile)) = plan.finish {
        let turn = world.resource::<MatchState>().current_turn_number;
        world.insert_resource(PendingFinish {
            player,
            turn,
            finisher,
            tile,
            target: plan.target,
        });
    }
    Some(attack(plan.first.0, plan.first.1, plan.target))
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::ai::comparison::{Relation, Verdict};
    use crate::ai::decision_record::{DecisionLayer, capture, note_layer};
    use crate::components::{ActionCompleted, Ammo, Faction, Fuel, HasMoved, Health, UnitId};
    use crate::resources::master_data::UnitName;
    use crate::resources::{GridTopology, Terrain, UnitType};

    /// 平地だけの 8x7 の盤面（部隊なし）。
    pub(in crate::ai::v4::capture_completion) fn fixture() -> World {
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
            width: 8,
            height: 7,
            tiles: vec![Terrain::Plains; 56],
            topology: GridTopology::Square,
        });
        world
    }

    pub(in crate::ai::v4::capture_completion) fn unit(
        world: &mut World,
        player: u32,
        kind: UnitType,
        (x, y): Cell,
        hp: u32,
    ) -> Entity {
        let stats = world
            .resource::<MasterDataRegistry>()
            .create_unit_stats(&UnitName(kind.as_str().to_owned()))
            .unwrap();
        let id = UnitId(uuid::Uuid::from_u128(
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
                Ammo {
                    ammo1: stats.max_ammo1,
                    max_ammo1: stats.max_ammo1,
                    ammo2: stats.max_ammo2,
                    max_ammo2: stats.max_ammo2,
                },
                stats,
                Health {
                    current: hp,
                    max: 100,
                },
                HasMoved(false),
                ActionCompleted(false),
            ))
            .id()
    }

    #[test]
    fn bomber_without_bombs_cannot_be_assigned_a_sure_kill() {
        let mut world = fixture();
        let bomber = unit(&mut world, 2, UnitType::Bomber, (3, 2), 100);
        let victim = unit(&mut world, 1, UnitType::Infantry, (3, 3), 1);
        assert!(base_of(&mut world, bomber, victim) >= 1);
        world.get_mut::<Ammo>(bomber).unwrap().ammo1 = 0;
        assert_eq!(base_of(&mut world, bomber, victim), 0);
        assert!(
            decide(
                &mut world,
                PlayerId(2),
                &HashSet::default(),
                &HashSet::default(),
                &HashMap::default()
            )
            .is_none()
        );
    }

    #[test]
    fn sure_kill_aircraft_reserves_return_fuel() {
        let mut world = fixture();
        let player = PlayerId(1);
        let bomber = unit(&mut world, 1, UnitType::Bomber, (2, 0), 100);
        let victim = unit(&mut world, 2, UnitType::Infantry, (5, 0), 1);
        let airport = GridPosition { x: 0, y: 0 };
        world
            .resource_mut::<Map>()
            .set_terrain(0, 0, Terrain::Airport)
            .unwrap();
        world.spawn((
            airport,
            crate::components::Property::new(Terrain::Airport, Some(player), 100),
        ));
        let daily = world
            .get::<crate::components::UnitStats>(bomber)
            .unwrap()
            .daily_fuel_consumption;
        let decide_attack = |world: &mut World| {
            decide(
                world,
                player,
                &HashSet::default(),
                &HashSet::default(),
                &HashMap::default(),
            )
        };
        // 最短の射点 (4,0) へ2、そこから空港へ4。空港外での日次消費も必要。
        world.get_mut::<Fuel>(bomber).unwrap().current = 6 + daily;
        assert!(
            matches!(decide_attack(&mut world), Some((entity, AiCommand::Attack { target_pos: GridPosition { x: 4, y: 0 }, target_entity })) if entity == bomber && target_entity == victim)
        );
        world.get_mut::<Fuel>(bomber).unwrap().current -= 1;
        assert!(
            decide_attack(&mut world).is_none(),
            "帰投できる射点がなければ確定撃破にも出ない"
        );
    }

    /// 乱数の上乗せなしの基礎ダメージ（平地の敵へ）。
    fn base_of(world: &mut World, actor: Entity, target: Entity) -> u32 {
        let all = units(world, &HashSet::default());
        let find = |e: Entity| all.iter().find(|u| u.entity == e).unwrap();
        base(
            world.resource::<Map>(),
            world.resource::<MasterDataRegistry>(),
            world.resource::<DamageChart>(),
            find(actor),
            find(target),
        )
    }

    fn target_of(action: &Action) -> Entity {
        match action.1 {
            AiCommand::Attack { target_entity, .. } => target_entity,
            ref other => panic!("攻撃ではない: {other:?}"),
        }
    }

    /// 弱った敵は、他の敵も倒せる装甲車ではなく、倒せる最小の部隊（歩兵）で仕上げる。
    #[test]
    fn weakest_sufficient_unit_finishes_and_strong_unit_is_saved() {
        let mut world = fixture();
        let infantry = unit(&mut world, 1, UnitType::Infantry, (1, 3), 100);
        let car = unit(&mut world, 1, UnitType::Recon, (4, 0), 100);
        let weak = unit(&mut world, 2, UnitType::Infantry, (3, 3), 1);
        let tough = unit(&mut world, 2, UnitType::Infantry, (6, 3), 100);
        // 歩兵では倒せず、装甲車なら倒せる HP にする
        let infantry_damage = base_of(&mut world, infantry, tough);
        let car_damage = base_of(&mut world, car, tough);
        assert!(infantry_damage < car_damage);
        world.get_mut::<Health>(tough).unwrap().current = car_damage;

        let action = decide(
            &mut world,
            PlayerId(1),
            &HashSet::default(),
            &HashSet::default(),
            &HashMap::default(),
        )
        .expect("確定撃破がある");
        assert_eq!(action.0, infantry);
        assert_eq!(target_of(&action), weak);
    }

    /// `decide` の手と、その比較の記録。
    fn recorded(world: &mut World) -> (Action, Comparison) {
        let (action, record) = capture(|| {
            let action = decide(
                world,
                PlayerId(1),
                &HashSet::default(),
                &HashSet::default(),
                &HashMap::default(),
            )
            .unwrap();
            note_layer(action.0, DecisionLayer::SureKill);
            action
        });
        (action, record.comparison.expect("比較の記録がない"))
    }

    /// 弱った敵を倒せる 2 部隊のうち、ほかの敵も倒せる装甲車を残したことが分かる。
    #[test]
    fn the_kill_compares_the_units_that_could_do_it() {
        let mut world = fixture();
        let infantry = unit(&mut world, 1, UnitType::Infantry, (1, 3), 100);
        let car = unit(&mut world, 1, UnitType::Recon, (4, 0), 100);
        unit(&mut world, 2, UnitType::Infantry, (3, 3), 1);
        let tough = unit(&mut world, 2, UnitType::Infantry, (6, 3), 100);
        world.get_mut::<Health>(tough).unwrap().current = base_of(&mut world, car, tough);

        let (action, comparison) = recorded(&mut world);
        assert_eq!(action.0, infantry);
        assert_eq!(
            comparison.first.subject,
            Subject::Unit(action.0, action.1.clone())
        );
        assert!(comparison.others.iter().any(|(relation, other)| {
            *relation == Relation::OtherUnit
                && matches!(other.subject, Subject::Unit(unit, _) if unit == car)
        }));
        let Verdict::Key { key, .. } = comparison.verdict() else {
            panic!("{comparison:?}");
        };
        assert_eq!(
            comparison.first.keys[key].name,
            "使う部隊が単独で倒せる敵の数"
        );
    }

    #[test]
    fn a_pair_names_the_finisher() {
        let mut world = fixture();
        let strong = unit(&mut world, 1, UnitType::Infantry, (2, 3), 100);
        let weak = unit(&mut world, 1, UnitType::Infantry, (4, 1), 50);
        let foe = unit(&mut world, 2, UnitType::Infantry, (4, 3), 100);
        let total = base_of(&mut world, strong, foe) + base_of(&mut world, weak, foe);
        world.get_mut::<Health>(foe).unwrap().current = total;
        let (action, comparison) = recorded(&mut world);
        assert_eq!(action.0, weak);
        let (finisher, command) = comparison.first.follow_up.unwrap();
        assert_eq!(finisher, strong);
        assert!(matches!(command, AiCommand::Attack { target_entity, .. } if target_entity == foe));
    }

    /// どちらも単独では倒せないが、最小ダメージの合計で倒せる2体は、弱い方が先に削り、強い方を仕上げに予約する。
    #[test]
    fn pair_chips_with_weaker_unit_and_reserves_finisher() {
        let mut world = fixture();
        let strong = unit(&mut world, 1, UnitType::Infantry, (2, 3), 100);
        let weak = unit(&mut world, 1, UnitType::Infantry, (4, 1), 50);
        let foe = unit(&mut world, 2, UnitType::Infantry, (4, 3), 100);
        let strong_damage = base_of(&mut world, strong, foe);
        let weak_damage = base_of(&mut world, weak, foe);
        assert!(weak_damage < strong_damage);
        world.get_mut::<Health>(foe).unwrap().current = strong_damage + weak_damage;

        let action = decide(
            &mut world,
            PlayerId(1),
            &HashSet::default(),
            &HashSet::default(),
            &HashMap::default(),
        )
        .expect("2体の組がある");
        assert_eq!(action.0, weak);
        assert_eq!(target_of(&action), foe);
        let pending = world.resource::<PendingFinish>();
        assert_eq!(pending.finisher, strong);
        assert_eq!(pending.target, foe);
    }

    /// 最小ダメージの合計が1足りなければ、期待値では倒せても組を作らない。
    #[test]
    fn pair_short_by_one_is_not_planned() {
        let mut world = fixture();
        let strong = unit(&mut world, 1, UnitType::Infantry, (2, 3), 100);
        let weak = unit(&mut world, 1, UnitType::Infantry, (4, 1), 50);
        let foe = unit(&mut world, 2, UnitType::Infantry, (4, 3), 100);
        let total = base_of(&mut world, strong, foe) + base_of(&mut world, weak, foe);
        world.get_mut::<Health>(foe).unwrap().current = total + 1;

        assert!(
            decide(
                &mut world,
                PlayerId(1),
                &HashSet::default(),
                &HashSet::default(),
                &HashMap::default(),
            )
            .is_none()
        );
        assert!(world.get_resource::<PendingFinish>().is_none());
    }

    /// 同点の撃破案は、敵の生産拠点の上から撃つ案、次にほかの撃破案と部隊・攻撃マスを取り合わない案を選ぶ。
    #[test]
    fn least_conflicting_prefers_sites_then_fewer_conflicts() {
        let mut world = World::new();
        let [u1, u2, u3, t1, t2] = [(); 5].map(|_| world.spawn_empty().id());
        let at = |x, y| GridPosition { x, y };
        let plan = |unit, tile, target, sites| Plan {
            first: (unit, tile),
            finish: None,
            target,
            key: (std::cmp::Reverse(0), 100, std::cmp::Reverse(0)),
            tie: (0, std::cmp::Reverse(0)),
            sites,
        };
        // p1 と p2 は同じ敵 t1 への同点の案。p1 の攻撃マスは、別の敵 t2 への案 p3 と同じ
        let p1 = plan(u1, at(1, 1), t1, 0);
        let p2 = plan(u2, at(2, 2), t1, 0);
        let p3 = plan(u3, at(1, 1), t2, 0);
        let chosen = least_conflicting(vec![p1.clone(), p2.clone(), p3.clone()]).unwrap();
        assert_eq!(chosen.first.0, u2, "取り合いのない案");
        // p1 が敵の生産拠点の上から撃つなら、取り合いがあっても p1
        let p1_site = plan(u1, at(1, 1), t1, 1);
        let chosen = least_conflicting(vec![p1_site, p2, p3]).unwrap();
        assert_eq!(chosen.first.0, u1, "敵の生産拠点の上");
    }

    /// 非占領ユニットが安い敵を確定撃破できるときでも、別の高価値目標に対する1ターンあたり期待交換価値の方が
    /// 高ければ、確定撃破の横取りをスキップする。
    #[test]
    fn value_per_turn_skips_cheap_sure_kill_when_higher_value_target_exists() {
        let mut world = fixture();
        let bomber = unit(&mut world, 1, UnitType::Bomber, (1, 1), 100);
        let cheap_inf = unit(&mut world, 2, UnitType::Infantry, (2, 1), 100);
        let base_dmg = base_of(&mut world, bomber, cheap_inf);
        assert!(base_dmg > 0);
        world.get_mut::<Health>(cheap_inf).unwrap().current = base_dmg;
        let _arty = unit(&mut world, 2, UnitType::Artillery, (6, 6), 100);

        // 高価値目標（砲台）のターンあたり価値が上回るため、軽歩兵の確定撃破をスキップする。
        let action = decide(
            &mut world,
            PlayerId(1),
            &HashSet::default(),
            &HashSet::default(),
            &HashMap::default(),
        );
        assert!(
            action.is_none(),
            "高価値目標より低い確定撃破をスキップすべき"
        );
    }

    /// 占領可能ユニット（歩兵）はVPT横取り抑止の対象外で、確定撃破を実行する。
    #[test]
    fn value_per_turn_keeps_sure_kill_for_capturing_unit() {
        let mut world = fixture();
        let inf = unit(&mut world, 1, UnitType::Infantry, (1, 1), 100);
        let weak_inf = unit(&mut world, 2, UnitType::Infantry, (2, 1), 10);
        let _arty = unit(&mut world, 2, UnitType::Artillery, (6, 6), 100);

        let action = decide(
            &mut world,
            PlayerId(1),
            &HashSet::default(),
            &HashSet::default(),
            &HashMap::default(),
        )
        .expect("占領ユニットは確定撃破を実行する");
        assert_eq!(action.0, inf);
        assert_eq!(target_of(&action), weak_inf);
    }
}
