//! 陸上輸送: 装甲車に歩兵類（重歩兵・軽歩兵）を載せ、前線の奥の敵を突ける位置まで運んで
//! 降ろす（V4・標準経路）。
//!
//! 軽歩兵（移動力3）も、歩けば前線まで8手番ほどかかり、狭い通路を長く塞ぐ。人間は
//! 装甲車に載せて運ぶので、同じ判断で運ぶ。
//!
//! 重歩兵は移動力2で前線まで遠い。装甲車（移動力6、歩兵類1体）で運べば、反撃しない
//! 重自走砲などの間接砲や、数で削れる中戦車・軽戦車を、高価な重戦車を買わずに突ける。
//! 装甲車自身は装甲目標にほとんど損害を与えられず、中戦車の主砲で落ちるので、
//! 運んだら降ろして戻る。
//!
//! 積み込むと装甲車はその手番に動けなくなり、載せた手番には降ろせない。そのため
//! 1往復は次の順に進む。
//!
//! 1. 空の装甲車が、後方の重歩兵が移動して届くセルまで迎えに行く（[`GroundLift::rendezvous`]）。
//! 2. 重歩兵がその装甲車へ乗る（[`GroundLift::board`]）。
//! 3. 次の手番、装甲車は降ろした重歩兵が次の手番に攻撃できる敵の近くまで運んで降ろす。
//!    届かなければ近づくだけにする（[`GroundLift::deliver`]）。
//!
//! 両首都が同じ陸塊にある盤面だけで動く。海で隔てられた盤面の装甲車は、輸送船へ
//! 積む揚陸の判断（`maritime::sealift` / `maritime::carrier`）が扱う。

use crate::ai::command::AiCommand;
use crate::ai::context::board::{BoardUnit, PlayerBoard};
use crate::ai::v4::maritime::threat::ThreatMap;
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, HasMoved, PlayerId, Transporting};
use crate::resources::{DamageChart, MovementType, Terrain, UnitType};
use crate::systems::movement::{
    OccupantInfo, calculate_reachable_tile_costs, get_valid_movement_cost,
};
use bevy_ecs::prelude::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// 盤面のセル座標。
type Cell = (usize, usize);

/// 未所有の拠点の近くへ降ろす価値。敵を突けない場合の降車先として、占領で得る
/// 収入の目安（都市1つ分）を使う。
const PROPERTY_DROP_VALUE: i64 = 1000;

/// 陸上輸送の判断を使うか。実験中は環境変数で切り替える。
pub(crate) fn ground_lift_enabled() -> bool {
    std::env::var("OPENWARS_GROUND_LIFT").is_ok()
}

/// 自軍の装甲車・歩兵類の、陸上輸送としての次の1手。担当外ならNone。
pub(crate) fn decide_ground_lift(
    world: &mut World,
    player_id: PlayerId,
    skip: &HashSet<Entity>,
) -> Option<(Entity, AiCommand)> {
    let turn = world
        .get_resource::<crate::resources::MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    // 一度「やることが無い」と判断した手番では再計算しない（盤面の観測が重い）。
    if world
        .get_resource::<GroundLiftIdle>()
        .is_some_and(|idle| idle.player_id == player_id && idle.turn == turn)
        || !has_idle_carrier(world, player_id, skip)
    {
        return None;
    }
    let board = PlayerBoard::observe(world, player_id);
    let island = shared_capital_island(&board, player_id)?;
    let chart = world
        .get_resource::<DamageChart>()
        .cloned()
        .unwrap_or_default();
    let moved = board
        .units
        .iter()
        .filter(|unit| {
            world
                .get::<HasMoved>(unit.entity)
                .is_some_and(|moved| moved.0)
        })
        .map(|unit| unit.entity)
        .collect::<HashSet<_>>();
    let cargo_of = board
        .units
        .iter()
        .filter_map(|unit| {
            world
                .get::<Transporting>(unit.entity)
                .map(|transporting| (transporting.0, unit.entity))
        })
        .collect::<HashMap<_, _>>();
    let occupancy = board.occupancy();
    let threat = ThreatMap::new(&board, &chart, &occupancy, player_id);
    let delivered = world
        .get_resource::<GroundLiftDelivered>()
        .map(|record| record.carriers.clone())
        .unwrap_or_default();
    // 進軍路の配分案で主攻と決めた方面の要衝。運ぶ先はこの方面の前線に限る。
    let main_front = world
        .get_resource::<crate::ai::v4::capital_route::force_demand::RoutePostureMemory>()
        .and_then(|memory| memory.by_player.get(&player_id))
        .and_then(|decision| {
            decision
                .orders
                .iter()
                .find(|order| !order.defend && Some(order.key_point) == decision.main)
                .map(|order| order.key_point)
        });
    let lift = GroundLift {
        board: &board,
        chart: &chart,
        occupancy: &occupancy,
        threat: &threat,
        island,
        moved: &moved,
        cargo_of: &cargo_of,
        skip,
        delivered: &delivered,
        main_front,
    };
    let decision = lift
        .deliver()
        .or_else(|| lift.rendezvous())
        .or_else(|| lift.board());
    match &decision {
        None => world.insert_resource(GroundLiftIdle { player_id, turn }),
        // 歩兵を降ろした装甲車は、以後は迎えに戻らず通常の戦術で戦う。
        Some((carrier, AiCommand::Drop { .. })) => {
            world
                .get_resource_or_insert_with(GroundLiftDelivered::default)
                .carriers
                .insert(*carrier);
        }
        Some(_) => {}
    }
    decision
}

/// 判断の対象が居るか。盤面の観測は重いので先に調べる。自軍の装甲車が居て、
/// 装甲車か歩兵類のどちらかがまだ行動できる場合に限る。
fn has_idle_carrier(world: &mut World, player_id: PlayerId, skip: &HashSet<Entity>) -> bool {
    let mut query = world.query::<(
        Entity,
        &crate::components::Faction,
        &crate::components::UnitStats,
        &crate::components::ActionCompleted,
    )>();
    let mut has_carrier = false;
    let mut has_idle = false;
    for (entity, faction, stats, done) in query.iter(world) {
        if faction.0 != player_id {
            continue;
        }
        let carrier = is_carrier_stats(stats);
        has_carrier |= carrier;
        has_idle |= !done.0 && !skip.contains(&entity) && (carrier || is_rider(stats.unit_type));
    }
    has_carrier && has_idle
}

/// 運ぶ先とする前線の、主攻の要衝からの範囲（格子距離）。装甲車（移動力6）の2手番分。
///
/// 運ぶ先を「生産拠点から最も近い、歩兵が突いて得をする敵か未所有の拠点」で選ぶと、
/// map_20 では主攻の西（P2の工場から装甲車で移動コスト36〜42）ではなく、東北の
/// 重自走砲（同18〜25）へ運んでしまう。人間は西と中央の北へ運んで占領させている。
const MAIN_FRONT_RADIUS: u32 = 12;

/// 歩兵を一度降ろし終えた装甲車。
///
/// 人間は装甲車を生産した次の手番に歩兵を1体積み、前線で降ろした後は戦闘に使う
/// （map_20 の対局で26両中24両が1往復だけ）。装甲車を送迎に使い続けると、装甲車の
/// 攻撃が減って戦果が落ちるので、送迎は1両につき1往復に限る。
#[derive(Resource, Debug, Clone, Default)]
struct GroundLiftDelivered {
    carriers: HashSet<Entity>,
}

/// その手番に陸上輸送の判断が尽きたことの記録。
#[derive(Resource, Debug, Clone, Copy)]
struct GroundLiftIdle {
    player_id: PlayerId,
    turn: u32,
}

/// 装甲車で運ぶ歩兵類（重歩兵・軽歩兵）か。
fn is_rider(unit_type: UnitType) -> bool {
    matches!(unit_type, UnitType::Mech | UnitType::Infantry)
}

/// 歩兵類を載せて陸上を走る輸送部隊（装甲車）の能力か。
fn is_carrier_stats(stats: &crate::components::UnitStats) -> bool {
    stats.max_cargo > 0 && stats.movement_type == MovementType::ArmoredCar
}

/// 自軍と敵の首都が同じ陸塊にあれば、その陸塊。
fn shared_capital_island(board: &PlayerBoard, player_id: PlayerId) -> Option<usize> {
    let island_of = |owner_is_me: bool| {
        board
            .properties
            .iter()
            .filter(|property| {
                property.terrain == Terrain::Capital
                    && property.owner.is_some()
                    && (property.owner == Some(player_id)) == owner_is_me
            })
            .find_map(|property| board.island_map.get_island_at(&property.position))
            .map(|island| island.id.0)
    };
    let home = island_of(true)?;
    (island_of(false) == Some(home)).then_some(home)
}

/// 陸上輸送の判断で共有する盤面。
struct GroundLift<'a> {
    board: &'a PlayerBoard,
    chart: &'a DamageChart,
    occupancy: &'a HashMap<Cell, OccupantInfo>,
    threat: &'a ThreatMap<'a>,
    island: usize,
    /// この手番に移動済みの部隊。
    moved: &'a HashSet<Entity>,
    /// 輸送部隊から、載せている部隊へ。
    cargo_of: &'a HashMap<Entity, Entity>,
    skip: &'a HashSet<Entity>,
    /// 歩兵を一度降ろし終え、戦闘に回った装甲車。
    delivered: &'a HashSet<Entity>,
    /// 主攻の方面の要衝（配分案が無ければNone）。
    main_front: Option<GridPosition>,
}

impl GroundLift<'_> {
    /// 自軍の、行動できる装甲車。
    fn carriers(&self) -> impl Iterator<Item = &BoardUnit> {
        self.board.units.iter().filter(|unit| {
            unit.owner == self.board.player
                && unit.is_deployed()
                && is_carrier_stats(&unit.stats)
                && self.on_island(unit.position)
        })
    }

    fn on_island(&self, position: GridPosition) -> bool {
        self.board
            .island_map
            .get_island_at(&position)
            .is_some_and(|island| island.id.0 == self.island)
    }

    fn unit(&self, entity: Entity) -> Option<&BoardUnit> {
        self.board.units.iter().find(|unit| unit.entity == entity)
    }

    fn can_act(&self, unit: &BoardUnit) -> bool {
        unit.action_completed == Some(false) && !self.skip.contains(&unit.entity)
    }

    /// 重歩兵が敵 `target` を突く価値。与える損害の価格から、反撃で失う重歩兵の価格を引く。
    /// 間接砲は隣から突かれても反撃できない。
    fn strike_value(&self, rider: &crate::components::UnitStats, target: &BoardUnit) -> i64 {
        let dealt = i64::from(best_damage(
            self.chart,
            rider.unit_type,
            target.stats.unit_type,
        )) * i64::from(target.stats.cost)
            * i64::from(target.health.unwrap_or(100))
            / 10_000;
        let counter = if target.stats.min_range > 1 {
            0
        } else {
            i64::from(best_damage(
                self.chart,
                target.stats.unit_type,
                rider.unit_type,
            )) * i64::from(rider.cost)
                / 100
        };
        dealt - counter
    }

    /// 重歩兵が突いて得になる、同じ陸塊の敵。
    fn strike_targets(&self, rider: &crate::components::UnitStats) -> Vec<(GridPosition, i64)> {
        self.board
            .units
            .iter()
            .filter(|unit| {
                unit.owner != self.board.player
                    && unit.is_deployed()
                    && self.on_island(unit.position)
            })
            .filter_map(|unit| {
                let value = self.strike_value(rider, unit);
                (value > 0).then_some((unit.position, value))
            })
            .collect()
    }

    /// 重歩兵が占領できる、同じ陸塊の未所有の拠点。
    fn open_properties(&self) -> Vec<GridPosition> {
        self.board
            .properties
            .iter()
            .filter(|property| {
                property.owner != Some(self.board.player) && self.on_island(property.position)
            })
            .map(|property| property.position)
            .collect()
    }

    /// 自軍の生産口（装甲車が止まると生産を塞ぐ）。首都の生産圏内の生産施設で、手番の
    /// 初めに部隊をどかす判断（`tactics::relief`）と同じ範囲。ここで手番を終えると、
    /// 次の手番の初めに通常の戦術がどかしてしまい、運ぶ判断と交互に行き来する。
    fn own_production_sites(&self) -> HashSet<Cell> {
        let capitals = self
            .board
            .properties
            .iter()
            .filter(|property| {
                property.owner == Some(self.board.player) && property.terrain == Terrain::Capital
            })
            .map(|property| property.position)
            .collect::<Vec<_>>();
        self.board
            .properties
            .iter()
            .filter(|property| {
                property.owner == Some(self.board.player)
                    && self
                        .board
                        .registry
                        .is_production_facility(property.terrain.as_str())
                    && crate::systems::production::is_within_production_range(
                        &capitals,
                        property.position.x,
                        property.position.y,
                        self.board.map.topology,
                    )
            })
            .map(|property| (property.position.x, property.position.y))
            .collect()
    }

    fn reachable(&self, unit: &BoardUnit) -> Vec<Cell> {
        calculate_reachable_tile_costs(
            &self.board.map,
            self.occupancy,
            (unit.position.x, unit.position.y),
            unit.stats.movement_type,
            unit.stats.max_movement,
            unit.fuel.unwrap_or(unit.stats.max_fuel),
            unit.owner,
            unit.stats.unit_type,
            &self.board.registry,
        )
        .into_keys()
        .collect()
    }

    /// 部隊が止まれるセル（現在地か空きセル）。
    fn stops(&self, unit: &BoardUnit) -> Vec<Cell> {
        let current = (unit.position.x, unit.position.y);
        self.reachable(unit)
            .into_iter()
            .filter(|cell| *cell == current || !self.occupancy.contains_key(cell))
            .collect()
    }

    fn passable(&self, rider: &crate::components::UnitStats, cell: Cell) -> bool {
        self.board
            .map
            .get_terrain(cell.0, cell.1)
            .is_some_and(|terrain| {
                get_valid_movement_cost(&self.board.registry, rider.movement_type, terrain)
                    .is_some()
            })
    }

    fn distance(&self, from: Cell, to: GridPosition) -> u32 {
        self.board.map.distance(from.0, from.1, to.x, to.y)
    }

    /// 降ろした重歩兵が次の手番に得る価値: 隣まで歩いて突ける敵の価値の最大、
    /// なければ届く拠点。敵の歩兵の壁（ZOC）の後ろの重自走砲は、距離が近くても
    /// 隣の空きセルへ入れないので数えない。
    fn drop_value(
        &self,
        rider: &BoardUnit,
        cell: Cell,
        targets: &[(GridPosition, i64)],
        properties: &[GridPosition],
    ) -> i64 {
        let reach = rider.stats.max_movement.saturating_add(1);
        let near = targets
            .iter()
            .filter(|(position, _)| self.distance(cell, *position) <= reach)
            .collect::<Vec<_>>();
        if !near.is_empty() {
            let stops = calculate_reachable_tile_costs(
                &self.board.map,
                self.occupancy,
                cell,
                rider.stats.movement_type,
                rider.stats.max_movement,
                rider.fuel.unwrap_or(rider.stats.max_fuel),
                rider.owner,
                rider.stats.unit_type,
                &self.board.registry,
            )
            .into_keys()
            .filter(|stop| *stop == cell || !self.occupancy.contains_key(stop))
            .collect::<Vec<_>>();
            let strike = near
                .iter()
                .filter(|(position, _)| {
                    stops
                        .iter()
                        .any(|stop| self.distance(*stop, *position) == 1)
                })
                .map(|(_, value)| *value)
                .max()
                .unwrap_or(0);
            if strike > 0 {
                return strike;
            }
        }
        if properties
            .iter()
            .any(|position| self.distance(cell, *position) <= rider.stats.max_movement)
        {
            PROPERTY_DROP_VALUE
        } else {
            0
        }
    }

    /// 運ぶ先とする前線: 主攻の要衝から [`MAIN_FRONT_RADIUS`] 以内の、突ける敵と未所有の拠点。
    /// その範囲に何も無ければ要衝そのものへ運ぶ。配分案が無ければ盤面全体を前線とする。
    fn fronts(
        &self,
        rider: &crate::components::UnitStats,
    ) -> (Vec<(GridPosition, i64)>, Vec<GridPosition>) {
        let mut targets = self.strike_targets(rider);
        let mut properties = self.open_properties();
        let Some(main) = self.main_front else {
            return (targets, properties);
        };
        let near_main = |position: GridPosition| {
            self.distance((position.x, position.y), main) <= MAIN_FRONT_RADIUS
        };
        targets.retain(|(position, _)| near_main(*position));
        properties.retain(|position| near_main(*position));
        if targets.is_empty() && properties.is_empty() {
            properties.push(main);
        }
        (targets, properties)
    }

    /// 前線までの距離（突ける敵、なければ未所有拠点への最短距離）。
    fn front_distance(
        &self,
        cell: Cell,
        targets: &[(GridPosition, i64)],
        properties: &[GridPosition],
    ) -> u32 {
        targets
            .iter()
            .map(|(position, _)| *position)
            .chain(properties.iter().copied())
            .map(|position| self.distance(cell, position))
            .min()
            .unwrap_or(u32::MAX)
    }

    /// 輸送部隊が各セルから前線（突ける敵、なければ未所有拠点）まで走る地形の移動コスト。
    ///
    /// 直線距離で近づくと、装甲車は山や川（1マスに移動力6）へ入り、1手番に1マスしか
    /// 進めない。道なりに速く着くセルを選ぶため、前線のセルを起点に地形の進入コストを
    /// 逆向きに積み上げる。占有は手番ごとに変わるので数えない。
    fn front_travel_costs(
        &self,
        carrier: &BoardUnit,
        targets: &[(GridPosition, i64)],
        properties: &[GridPosition],
    ) -> HashMap<Cell, u32> {
        let mut costs = HashMap::default();
        let mut queue = BinaryHeap::new();
        for position in targets
            .iter()
            .map(|(position, _)| *position)
            .chain(properties.iter().copied())
        {
            let cell = (position.x, position.y);
            if costs.insert(cell, 0).is_none() {
                queue.push(Reverse((0u32, cell)));
            }
        }
        while let Some(Reverse((cost, cell))) = queue.pop() {
            if costs.get(&cell).is_some_and(|best| *best < cost) {
                continue;
            }
            // 隣のセルから `cell` へ入るコスト（前線の敵のセル自体には入らないので0）。
            let enter = if cost == 0 {
                0
            } else {
                let Some(step) = self
                    .board
                    .map
                    .get_terrain(cell.0, cell.1)
                    .and_then(|terrain| {
                        get_valid_movement_cost(
                            &self.board.registry,
                            carrier.stats.movement_type,
                            terrain,
                        )
                    })
                else {
                    continue;
                };
                step
            };
            for next in self.board.map.get_adjacent(cell.0, cell.1) {
                let candidate = cost.saturating_add(enter.max(1));
                if costs.get(&next).is_none_or(|best| candidate < *best) {
                    costs.insert(next, candidate);
                    queue.push(Reverse((candidate, next)));
                }
            }
        }
        costs
    }

    /// 1. 重歩兵を載せた装甲車を、突ける敵の近くまで運んで降ろす。
    fn deliver(&self) -> Option<(Entity, AiCommand)> {
        for carrier in self.carriers().filter(|carrier| self.can_act(carrier)) {
            let Some(rider) = self
                .cargo_of
                .get(&carrier.entity)
                .and_then(|entity| self.unit(*entity))
            else {
                continue;
            };
            // 今手番に載せた部隊は降ろせない（装甲車も行動済みになっている）。
            if rider.action_completed != Some(false) {
                continue;
            }
            if let Some(command) = self.deliver_one(carrier, rider) {
                return Some((carrier.entity, command));
            }
        }
        None
    }

    fn deliver_one(&self, carrier: &BoardUnit, rider: &BoardUnit) -> Option<AiCommand> {
        let (targets, properties) = self.fronts(&rider.stats);
        let current = (carrier.position.x, carrier.position.y);
        let fresh = !self.moved.contains(&carrier.entity);
        let stops = if fresh {
            self.stops(carrier)
        } else {
            vec![current]
        };
        let hp = carrier.health.unwrap_or(100).max(1);
        let travel = self.front_travel_costs(carrier, &targets, &properties);
        let production_sites = self.own_production_sites();
        // (撃破されない, 降車の価値, 前線に近い, 被弾が少ない, 座標) が最大の降車。
        type DropKey = (bool, i64, Reverse<u32>, Reverse<u32>, Reverse<(Cell, Cell)>);
        let mut best_drop: Option<DropKey> = None;
        // (撃破されない, 前線に近い, 被弾が少ない, 座標) が最大の移動先。
        type MoveKey = (bool, Reverse<u32>, Reverse<u32>, Reverse<Cell>);
        let mut best_move: Option<MoveKey> = None;
        // 生産口の上では手番を終えない（次の手番の初めにどかされる）。
        for stop in stops
            .into_iter()
            .filter(|stop| !production_sites.contains(stop))
        {
            let threat_hp = self.threat.damage_hp(carrier, stop);
            let survives = threat_hp < hp;
            // 降ろせないときの移動先は、前線まで道なりに近いセル（直線距離ではない）。
            let front = travel.get(&stop).copied().unwrap_or(u32::MAX);
            let move_key = (survives, Reverse(front), Reverse(threat_hp), Reverse(stop));
            if best_move.is_none_or(|best| move_key > best) {
                best_move = Some(move_key);
            }
            for cell in self.board.map.get_adjacent(stop.0, stop.1) {
                let vacated = cell == current;
                if (!vacated && self.occupancy.contains_key(&cell))
                    || !self.on_island(GridPosition {
                        x: cell.0,
                        y: cell.1,
                    })
                    || !self.passable(&rider.stats, cell)
                {
                    continue;
                }
                let value = self.drop_value(rider, cell, &targets, &properties);
                if value <= 0 {
                    continue;
                }
                let key = (
                    survives,
                    value,
                    Reverse(self.front_distance(cell, &targets, &properties)),
                    Reverse(threat_hp),
                    Reverse((stop, cell)),
                );
                if best_drop.is_none_or(|best| key > best) {
                    best_drop = Some(key);
                }
            }
        }
        if let Some((_, _, _, _, Reverse((stop, cell)))) = best_drop {
            return Some(AiCommand::Drop {
                transport_target_pos: GridPosition {
                    x: stop.0,
                    y: stop.1,
                },
                cargo_drop_pos: GridPosition {
                    x: cell.0,
                    y: cell.1,
                },
                cargo_entity: rider.entity,
            });
        }
        let (.., Reverse(stop)) = best_move?;
        (fresh && stop != current).then_some(AiCommand::Wait {
            target_pos: GridPosition {
                x: stop.0,
                y: stop.1,
            },
        })
    }

    /// 前線から遠く、装甲車で運ぶ価値のある自軍の歩兵類（未行動・未移動）。
    fn waiting_riders(&self) -> Vec<&BoardUnit> {
        let own_open = self
            .board
            .properties
            .iter()
            .filter(|property| property.owner != Some(self.board.player))
            .map(|property| (property.position.x, property.position.y))
            .collect::<HashSet<_>>();
        self.board
            .units
            .iter()
            .filter(|unit| {
                unit.owner == self.board.player
                    && unit.is_deployed()
                    && is_rider(unit.stats.unit_type)
                    && self.can_act(unit)
                    && !self.moved.contains(&unit.entity)
                    && self.on_island(unit.position)
                    // 未所有の拠点の上に居る重歩兵は占領を続ける。
                    && !own_open.contains(&(unit.position.x, unit.position.y))
            })
            .filter(|unit| {
                let cell = (unit.position.x, unit.position.y);
                let walk = unit.stats.max_movement.saturating_mul(2) + 1;
                // 歩いて2手番以内に主攻の前線へ着くなら運ばない。
                let (targets, properties) = self.fronts(&unit.stats);
                let front = self.front_distance(cell, &targets, &properties);
                // 主攻の外でも、すぐ近くで戦える歩兵（守りの方面の前線に居る歩兵）は連れ出さない。
                let nearby = self.front_distance(
                    cell,
                    &self.strike_targets(&unit.stats),
                    &self.open_properties(),
                );
                front != u32::MAX && front > walk && nearby > walk
            })
            .collect()
    }

    /// 空き枠があり、送迎に使える装甲車か（降ろし終えた装甲車は戦闘に回す）。
    fn has_room(&self, carrier: &BoardUnit) -> bool {
        !self.delivered.contains(&carrier.entity)
            && carrier
                .cargo
                .is_some_and(|cargo| cargo.loaded < cargo.max && cargo.max > 0)
            && !self.cargo_of.contains_key(&carrier.entity)
    }

    /// 2. 空の装甲車が、後方の重歩兵の届くセルまで迎えに行く。
    fn rendezvous(&self) -> Option<(Entity, AiCommand)> {
        let riders = self.waiting_riders();
        if riders.is_empty() {
            return None;
        }
        let rider_reach = riders
            .iter()
            .map(|rider| {
                (
                    rider.entity,
                    self.reachable(rider).into_iter().collect::<HashSet<_>>(),
                )
            })
            .collect::<Vec<_>>();
        // 迎えに来て行動を終えた装甲車が既に届く重歩兵は、その装甲車へ乗る。
        let served = rider_reach
            .iter()
            .filter(|(_, reach)| {
                self.carriers().any(|carrier| {
                    !self.can_act(carrier)
                        && self.has_room(carrier)
                        && reach.contains(&(carrier.position.x, carrier.position.y))
                })
            })
            .map(|(entity, _)| *entity)
            .collect::<HashSet<_>>();
        let production_sites = self.own_production_sites();
        // 生産口に居る（生産したばかりの）歩兵類。人間は装甲車と同じ手番に生産した歩兵を
        // 次の手番に積む。既に歩き出した歩兵を迎えに行くと、新しい歩兵が歩き出して運べない。
        let fresh = riders
            .iter()
            .map(|rider| production_sites.contains(&(rider.position.x, rider.position.y)))
            .collect::<Vec<_>>();
        let (targets, properties) = self.fronts(&riders[0].stats);
        for carrier in self.carriers().filter(|carrier| {
            self.can_act(carrier) && self.has_room(carrier) && !self.moved.contains(&carrier.entity)
        }) {
            let hp = carrier.health.unwrap_or(100).max(1);
            let stops = self.stops(carrier);
            // (撃破されない, 生産したばかりの歩兵類が届く, 歩兵類が届く, 前線に近い, 被弾が少ない,
            // 座標) が最大の待ち合わせ先。
            type MeetKey = (bool, bool, bool, Reverse<u32>, Reverse<u32>, Reverse<Cell>);
            let mut best: Option<MeetKey> = None;
            for stop in stops {
                if production_sites.contains(&stop) {
                    continue;
                }
                let threat_hp = self.threat.damage_hp(carrier, stop);
                let mut reached = false;
                let mut fresh_reached = false;
                let mut nearest = u32::MAX;
                for ((rider, (entity, reach)), is_fresh) in
                    riders.iter().zip(&rider_reach).zip(&fresh)
                {
                    if served.contains(entity) {
                        continue;
                    }
                    if reach.contains(&stop) {
                        reached = true;
                        fresh_reached |= *is_fresh;
                    }
                    nearest = nearest.min(self.distance(stop, rider.position));
                }
                if nearest == u32::MAX {
                    continue;
                }
                let front = if reached {
                    self.front_distance(stop, &targets, &properties)
                } else {
                    nearest
                };
                let key = (
                    threat_hp < hp,
                    fresh_reached,
                    reached,
                    Reverse(front),
                    Reverse(threat_hp),
                    Reverse(stop),
                );
                if best.is_none_or(|current| key > current) {
                    best = Some(key);
                }
            }
            let Some((.., Reverse(stop))) = best else {
                continue;
            };
            if stop == (carrier.position.x, carrier.position.y) {
                continue;
            }
            return Some((
                carrier.entity,
                AiCommand::Wait {
                    target_pos: GridPosition {
                        x: stop.0,
                        y: stop.1,
                    },
                },
            ));
        }
        None
    }

    /// 3. 後方の重歩兵が、移動して届く空の装甲車へ乗る。迎えを待つ装甲車は既に行動済み。
    fn board(&self) -> Option<(Entity, AiCommand)> {
        // 生産口に居る（生産したばかりの）歩兵類から乗せる。
        let production_sites = self.own_production_sites();
        let mut riders = self.waiting_riders();
        riders
            .sort_by_key(|rider| !production_sites.contains(&(rider.position.x, rider.position.y)));
        for rider in riders {
            let reach = self.reachable(rider).into_iter().collect::<HashSet<_>>();
            let carrier = self
                .carriers()
                .filter(|carrier| {
                    self.has_room(carrier)
                        && (self.moved.contains(&carrier.entity) || !self.can_act(carrier))
                        && reach.contains(&(carrier.position.x, carrier.position.y))
                        && carrier
                            .stats
                            .loadable_unit_types
                            .contains(&rider.stats.unit_type)
                })
                .min_by_key(|carrier| (carrier.position.y, carrier.position.x));
            if let Some(carrier) = carrier {
                return Some((
                    rider.entity,
                    AiCommand::Load {
                        target_pos: carrier.position,
                        transport_entity: carrier.entity,
                    },
                ));
            }
        }
        None
    }
}

/// 主武器・副武器のうち有効な方の基本ダメージ。
fn best_damage(chart: &DamageChart, attacker: UnitType, defender: UnitType) -> u32 {
    chart.get_base_damage(attacker, defender).unwrap_or(0).max(
        chart
            .get_base_damage_secondary(attacker, defender)
            .unwrap_or(0),
    )
}

#[cfg(test)]
mod tests;
