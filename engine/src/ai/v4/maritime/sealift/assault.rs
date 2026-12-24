//! 敵の地上部隊が守る陸塊への揚陸作戦（まとめて上陸する）。
//!
//! 輸送船を1隻ずつ揚陸地点へ送ると、降ろした2体は次の敵手番に各個撃破される。
//! 敵の地上部隊が居る陸塊へは、次の手順で一斉に上陸する。
//!
//! 1. 浜の選択: 陸塊へ降ろせる停泊セル（港・浅瀬）を近いものどうしで浜にまとめ、
//!    上陸できるか・反撃の危険・進軍路で得られるもので浜を選ぶ（[`super::landing_site`]）。
//!    上陸済みの浜（橋頭堡）は、塞がれて上陸できなくならない限り使い続ける。
//! 2. 集結: 積荷を載せた輸送船は、次の手番に浜へ届く海上のセル（集結海域）で待つ。
//! 3. 出撃: 今手番に浜へ届く輸送船（波）がそろい、上陸戦力が浜の守りを上回ったら、
//!    同じ手番に一斉に降ろす。戦艦は手番の初めに浜の守りを優先して撃つ。
//!
//! 出撃の条件は [`ASSAULT_TUNING`] にまとめる。

use super::landing_site::{LandingSite, strength};
use super::{Cell, SealiftContext};
use crate::ai::context::board::BoardUnit;
use crate::ai::v4::maritime::landmass::is_ground;
use crate::ai::v4::maritime::theater::sea_distances;
use crate::collections::{HashMap, HashSet};
use crate::components::PlayerId;
use crate::resources::MovementType;
use crate::systems::combat::get_expected_damage;
use bevy_ecs::prelude::*;
use std::rc::Rc;

/// 浜へ降ろした1体を、次の敵手番に同時に攻撃できる敵の数の見込み。
const ATTACKERS_PER_LANDED_UNIT: usize = 3;
/// 乗船地点の選択で航行手番数を見積もる、輸送船の移動力。
const LANDER_MOVEMENT: u32 = 5;

/// 揚陸作戦の調整値。
#[derive(Debug, Clone, Copy)]
pub(crate) struct AssaultTuning {
    /// 出撃に必要な、上陸戦力の浜の守りに対する比（%）。
    pub(crate) ratio_percent: i64,
    /// 浜に守りがあるときの、1回の出撃の最少輸送船数。
    pub(crate) min_wave: usize,
    /// 集結を始めてから、戦力比に届かなくても出撃する手番数。
    pub(crate) max_wait: u32,
    /// 浜の守り・上陸済みの味方を数える、停泊セルからの距離。
    pub(crate) defense_radius: u32,
    /// 選んだ浜を別の浜へ変える、評価の比（%）。
    pub(crate) switch_percent: i64,
    /// 戦艦が浜の守りを撃つときの、損害価値の上乗せ（%）。
    pub(crate) beach_fire_bonus_percent: u32,
}

/// 揚陸作戦の既定の調整値。
const ASSAULT_TUNING: AssaultTuning = AssaultTuning {
    ratio_percent: 150,
    min_wave: 2,
    max_wait: 3,
    defense_radius: 3,
    switch_percent: 150,
    beach_fire_bonus_percent: 100,
};

/// 揚陸作戦の調整値。
pub(crate) fn tuning() -> &'static AssaultTuning {
    &ASSAULT_TUNING
}

/// プレイヤーごとの揚陸作戦。戦艦の射撃（手番の初め）が浜の守りを優先するために残す。
#[derive(Resource, Debug, Clone, Default)]
pub(crate) struct AssaultPlans(pub(crate) HashMap<PlayerId, AssaultPlan>);

/// 1つの揚陸作戦。
#[derive(Debug, Clone)]
pub(crate) struct AssaultPlan {
    /// 上陸先の陸塊。
    pub(crate) landmass: u32,
    /// 浜の停泊セル（輸送船が止まって降ろすセル）。
    pub(crate) stops: Vec<Cell>,
    /// この判断をした手番。
    decided_turn: u32,
    /// この浜で集結を始めた手番（出撃したら次の集結の始まりに戻す）。
    since_turn: u32,
    /// この手番に一斉に降ろすか。
    pub(crate) launch: bool,
}

impl SealiftContext {
    /// 前の手番までの作戦を引き継ぎ、この手番の揚陸作戦を決める。
    pub(super) fn plan_assault(
        &self,
        previous: Option<&AssaultPlan>,
        turn: u32,
    ) -> Option<AssaultPlan> {
        let tuning = tuning();
        // 同じ手番の中では、最初の判断（輸送船が動く前の波の構成）を保つ。
        if let Some(previous) = previous
            && previous.decided_turn == turn
        {
            return Some(previous.clone());
        }
        let landmass = self.assault_landmass()?;
        let sites = self.landing_sites(landmass);
        if std::env::var("OPENWARS_ASSAULT_TRACE").is_ok() {
            for site in &sites {
                eprintln!(
                    "SITE p{} T{turn} first{:?} n{} free{}/{} drop{} route{:?}/{} counter{} reinf{} fr{} value{} score{}",
                    self.player_id.0,
                    site.stops.first(),
                    site.stops.len(),
                    site.free_stops,
                    site.free_drop_cells,
                    site.drop_cells.len(),
                    site.route_steps,
                    site.route_properties,
                    site.counterattack,
                    site.reinforcement,
                    site.friendly,
                    site.value(),
                    site.score()
                );
            }
        }
        if self.landmasses.ships_only_tanks && std::env::var_os("OPENWARS_X_SEA_SAFE").is_some() {
            return self.plan_tank_landing(landmass, &sites, previous, turn);
        }
        let (site, since_turn) = self.choose_landing_site(&sites, previous, turn)?;
        // 1手番に降ろせるのは停泊セルの数の輸送船まで。積荷の強い輸送船から数える。
        let mut wave: Vec<(i64, &BoardUnit)> = self
            .assault_wave(landmass, &site.stops)
            .into_iter()
            .map(|transport| (self.cargo_strength(transport), transport))
            .collect();
        wave.sort_unstable_by_key(|(value, _)| std::cmp::Reverse(*value));
        wave.truncate(site.free_stops);
        // 上陸戦力は、降ろす積荷・上陸済みの味方・浜を撃てる戦艦の削り量の和。
        let power: i64 =
            wave.iter().map(|(value, _)| value).sum::<i64>() + site.friendly + site.naval_support;
        let waited = turn.saturating_sub(since_turn);
        // 浜の守りは、降ろした波が次の敵手番に受ける損害の見込み（[`Self::landing_exposure`]）。
        let landed: Vec<&BoardUnit> = wave
            .iter()
            .flat_map(|(_, transport)| self.droppable_cargo(transport))
            .collect();
        // 浜の守り（次の敵手番に降車セルを攻撃できる敵の生産費×HP）と近くの敵生産拠点からの
        // 増援で判断する。
        let defense = site.threat();
        let defended = defense > site.friendly;
        // 停泊セルが少ない浜では、波の最少数を停泊セルの数で頭打ちにする。
        let min_wave = tuning.min_wave.min(site.free_stops);
        let by_strength = !defended
            || site.friendly * 100 >= tuning.ratio_percent * defense
            || (wave.len() >= min_wave
                && (power * 100 >= tuning.ratio_percent * defense
                    // 待ちが長い・浜が満杯でも、守りの半分に届かない上陸はしない。
                    || (power * 2 >= defense
                        && (waited >= tuning.max_wait || wave.len() >= site.free_stops))));
        // 待ちが長い浜は、降ろした波が受ける損害の見込みで判断し直す。安い歩兵の群れで海岸線を
        // 埋められると、生産費の守りは大きく見えるが、重戦車にはほとんど傷を付けられない。
        let by_exposure = waited >= tuning.max_wait
            && wave.len() >= min_wave
            && power * 100 >= tuning.ratio_percent * self.landing_exposure(site, &landed);
        let launch = !wave.is_empty() && site.feasible() && (by_strength || by_exposure);
        if std::env::var("OPENWARS_ASSAULT_TRACE").is_ok() {
            eprintln!(
                "ASSAULT p{} T{turn} land{landmass} stops{:?} free{} route{:?}/{} counter{} reinf{} fr{} naval{} score{} wave{} power{} waited{} launch{launch}",
                self.player_id.0,
                site.stops,
                site.free_stops,
                site.route_steps,
                site.route_properties,
                site.counterattack,
                site.reinforcement,
                site.friendly,
                site.naval_support,
                site.score(),
                wave.len(),
                power,
                waited
            );
        }
        Some(AssaultPlan {
            landmass,
            stops: site.stops.clone(),
            decided_turn: turn,
            // 出撃したら、次の波の集結はこの手番から数え直す。
            since_turn: if launch { turn } else { since_turn },
            launch,
        })
    }

    /// 試作: 戦車の揚陸。上陸部隊が全部そろい、その戦力が対岸の敵の地上戦力以上になるまで
    /// 沖で待つ。
    fn plan_tank_landing(
        &self,
        landmass: u32,
        sites: &[LandingSite],
        previous: Option<&AssaultPlan>,
        turn: u32,
    ) -> Option<AssaultPlan> {
        let env = |name: &str, default: u32| {
            std::env::var(format!("OPENWARS_X_{name}"))
                .ok()
                .and_then(|value| value.parse().ok())
                .unwrap_or(default)
        };
        let force = 2 * env("SEA_L", 2) as usize;
        let aboard: Vec<&BoardUnit> = self
            .transports()
            .iter()
            .flat_map(|transport| self.droppable_cargo(transport))
            .collect();
        let ashore: Vec<&BoardUnit> = self
            .own_units()
            .filter(|unit| {
                unit.stats.movement_type == MovementType::Tank
                    && self.landmasses.land.at(unit.position) == Some(landmass)
            })
            .collect();
        let sample = *aboard.first()?;
        let landing = aboard.len().min(force);
        // 浜ごとの、次の敵手番に受けるダメージ（1両あたり%の合計）と、倒される戦車の数。
        let judged: Vec<(u32, u32, Vec<Cell>, usize, &LandingSite)> = sites
            .iter()
            .filter(|site| site.feasible())
            .filter_map(|site| {
                let (berths, free) = self.berths(site, force)?;
                let (killed, damage) = self.landing_damage(site, sample, landing);
                Some((killed, damage, berths, free, site))
            })
            .collect();
        // 前の手番の浜を続ける。倒される見込みが出たときだけ、別の浜へ変える。
        let (killed, damage, berths, free, site) =
            judged
                .into_iter()
                .min_by_key(|(killed, damage, berths, ..)| {
                    let kept = previous.is_some_and(|previous| previous.stops == *berths);
                    (*killed, !kept, *damage, berths.clone())
                })?;
        let wave: Vec<&BoardUnit> = self
            .assault_wave(landmass, &berths)
            .into_iter()
            .filter(|transport| {
                let reachable = self.reachable(transport);
                berths.iter().all(|stop| reachable.contains_key(stop))
            })
            .flat_map(|transport| self.droppable_cargo(transport))
            .collect();
        let complete = !wave.is_empty() && wave.len() + ashore.len() >= force;
        // 対岸の敵の地上戦力が、降ろす部隊と上陸済みの戦車の戦力以下なら出撃する。
        //
        // 上陸後の数手番に受ける損害は、浜へ届く敵の攻撃を1体ずつ積み上げた見積もり
        // （[`Self::landing_damage`]）より、敵の地上戦力の合計とよく相関する。敵の戦力が
        // 上回ると、降ろした部隊の大半が3手番以内に倒される（map_37 の門番なしの対戦で確認）。
        let own: i64 = wave.iter().chain(&ashore).map(|unit| strength(unit)).sum();
        let enemy = self.enemy_ground_beyond_pass();
        let launch = complete && enemy <= own && site.free_drop_cells >= landing;
        if std::env::var("OPENWARS_ASSAULT_TRACE").is_ok() {
            eprintln!(
                "TANKLAND p{} T{turn} stops{:?} free{} aboard{} wave{} ashore{} killed{killed} damage{damage} own{own} enemy{enemy} launch{launch}",
                self.player_id.0,
                berths,
                free,
                aboard.len(),
                wave.len(),
                ashore.len()
            );
        }
        let since_turn = previous.map_or(turn, |previous| previous.since_turn);
        Some(AssaultPlan {
            landmass,
            stops: berths,
            decided_turn: turn,
            since_turn,
            launch,
        })
    }

    /// 試作: 隘路より向こうに居る敵の地上戦力（生産費×HP）の合計。
    fn enemy_ground_beyond_pass(&self) -> i64 {
        let Some(front) = &self.landmasses.foot_pass else {
            return 0;
        };
        self.board
            .units
            .iter()
            .filter(|unit| {
                unit.owner != self.player_id
                    && unit.is_deployed()
                    && is_ground(unit)
                    && !front
                        .home_side
                        .contains(&(unit.position.x, unit.position.y))
            })
            .map(strength)
            .sum()
    }

    /// 試作: 浜 `site` で `force` 両を同じ手番に降ろせる停泊セルの組と、空いている降車セルの数。
    /// 1隻が2両を降ろすので、降車セルの重ならない停泊セルから選ぶ。
    fn berths(&self, site: &LandingSite, force: usize) -> Option<(Vec<Cell>, usize)> {
        let map = &self.board.map;
        let drops = |stop: &Cell| -> HashSet<Cell> {
            map.get_adjacent(stop.0, stop.1)
                .into_iter()
                .filter(|cell| {
                    site.drop_cells.iter().any(|drop| (drop.x, drop.y) == *cell)
                        && map.get_terrain(cell.0, cell.1).is_some_and(|terrain| {
                            crate::systems::movement::get_valid_movement_cost(
                                &self.board.registry,
                                MovementType::Tank,
                                terrain,
                            )
                            .is_some()
                        })
                })
                .collect()
        };
        let mut chosen: Vec<Cell> = Vec::new();
        let mut covered: HashSet<Cell> = HashSet::default();
        while chosen.len() * 2 < force {
            let next = site
                .stops
                .iter()
                .copied()
                .filter(|stop| !chosen.contains(stop) && drops(stop).len() >= 2)
                .max_by_key(|stop| (drops(stop).difference(&covered).count(), *stop))?;
            covered.extend(drops(&next));
            chosen.push(next);
        }
        if covered.len() < force {
            return None;
        }
        let free = covered
            .iter()
            .filter(|cell| !self.occupancy.contains_key(cell))
            .count();
        chosen.sort_unstable();
        Some((chosen, free))
    }

    /// 試作: 停泊セル `stop` から戦車を降ろせるセル。
    fn tank_drops(&self, stop: Cell) -> Vec<Cell> {
        let map = &self.board.map;
        let landmass = self.assault.as_ref().map(|plan| plan.landmass);
        map.get_adjacent(stop.0, stop.1)
            .into_iter()
            .filter(|cell| {
                self.landmasses.land.at(crate::components::GridPosition {
                    x: cell.0,
                    y: cell.1,
                }) == landmass
            })
            .collect()
    }

    /// 試作: 上陸部隊が降車セルを分け合うための、停泊セルと降車セルの減点。
    ///
    /// 戦車は、他の停泊セルからも使える降車セルを後に残す。戦車でない積荷（占領班）は、
    /// 降車セルが全部埋まったときに敵が隣接できるマスの最も少ないセルへ降ろす。
    pub(super) fn landing_slot_penalty(
        &self,
        transport: &BoardUnit,
        item: &super::Cargo,
        stop: Cell,
        cell: Cell,
    ) -> i64 {
        let Some(plan) = self.assault.as_ref().filter(|_| {
            self.landmasses.ships_only_tanks && std::env::var_os("OPENWARS_X_SEA_SAFE").is_some()
        }) else {
            return 0;
        };
        let map = &self.board.map;
        let sharing = |cell: Cell| {
            plan.stops
                .iter()
                .filter(|other| map.distance(other.0, other.1, cell.0, cell.1) == 1)
                .count() as i64
        };
        let mut penalty = 100 * sharing(cell);
        if std::env::var_os("OPENWARS_X_SEA_COVER").is_none() {
            return penalty;
        }
        let soft = |unit: &BoardUnit| unit.stats.movement_type != MovementType::Tank;
        let carries_soft = |ship: &BoardUnit| self.droppable_cargo(ship).into_iter().any(soft);
        let slots: HashSet<Cell> = plan
            .stops
            .iter()
            .flat_map(|stop| self.tank_drops(*stop))
            .collect();
        // 降車セルが全部埋まったとき、敵が隣接できるマスの数。
        let open_sides = |cell: Cell| {
            map.get_adjacent(cell.0, cell.1)
                .into_iter()
                .filter(|next| {
                    !slots.contains(next)
                        && map.get_terrain(next.0, next.1).is_some_and(|terrain| {
                            crate::systems::movement::get_valid_movement_cost(
                                &self.board.registry,
                                MovementType::Infantry,
                                terrain,
                            )
                            .is_some()
                        })
                })
                .count()
        };
        // 占領班の停泊セルと降車セル。他の停泊セルに2体分の降車セルが残る組から選ぶ。
        let sheltered = plan
            .stops
            .iter()
            .flat_map(|stop| {
                self.tank_drops(*stop)
                    .into_iter()
                    .map(move |cell| (*stop, cell))
            })
            .filter(|(stop, cell)| {
                plan.stops.iter().all(|other| {
                    let left = self
                        .tank_drops(*other)
                        .into_iter()
                        .filter(|drop| drop != cell)
                        .count();
                    left >= if other == stop { 1 } else { 2 }
                })
            })
            .min_by_key(|(stop, cell)| (open_sides(*cell), *cell, *stop));
        if let Some((soft_stop, soft_cell)) = sheltered
            && self.transports().into_iter().any(carries_soft)
        {
            if carries_soft(transport) != (stop == soft_stop) {
                penalty += 1_000;
            }
            let item_is_soft = item.stats.movement_type != MovementType::Tank;
            if item_is_soft != (cell == soft_cell) {
                penalty += 500;
            }
        }
        penalty
    }

    /// 試作: 浜へ `count` 両降ろしたとき、次の敵手番に倒される数と、受けるダメージの合計（HP）。
    /// 敵は1両へ [`ATTACKERS_PER_LANDED_UNIT`] 体まで集中し、ダメージの大きい部隊から割り当てる。
    fn landing_damage(&self, site: &LandingSite, tank: &BoardUnit, count: usize) -> (u32, u32) {
        let mut blows: Vec<u32> = site
            .defenders
            .iter()
            .filter_map(|entity| self.board.units.iter().find(|unit| unit.entity == *entity))
            .map(|defender| {
                get_expected_damage(
                    &defender.stats,
                    defender.health.unwrap_or(100),
                    defender
                        .ammo
                        .unwrap_or((defender.stats.max_ammo1, defender.stats.max_ammo2)),
                    &tank.stats,
                    0,
                    defender.stats.min_range.max(1),
                    &self.board.registry,
                    &self.chart,
                    false,
                )
            })
            .collect();
        blows.sort_unstable_by(|a, b| b.cmp(a));
        blows.truncate(count * ATTACKERS_PER_LANDED_UNIT);
        let killed = blows
            .chunks(ATTACKERS_PER_LANDED_UNIT)
            .filter(|chunk| chunk.iter().sum::<u32>() >= 100)
            .count() as u32;
        (killed, blows.iter().sum())
    }

    /// 輸送船が今手番に降ろせる積荷の部隊。
    fn droppable_cargo<'a>(&'a self, transport: &BoardUnit) -> Vec<&'a BoardUnit> {
        self.cargo
            .get(&transport.entity)
            .into_iter()
            .flatten()
            .filter(|item| item.can_drop)
            .filter_map(|item| {
                self.board
                    .units
                    .iter()
                    .find(|unit| unit.entity == item.entity)
            })
            .collect()
    }

    /// 浜へ降ろした部隊 `landed` が、次の敵手番に受ける損害の見込み（資金換算）。
    ///
    /// 出撃の判断は、この損害の見込みを上陸戦力と比べる。浜の守りの各部隊は、降ろした部隊のうち最も大きな損害（生産費×損害率）を
    /// 与えられる部隊を攻撃するとみなす。1体を同時に攻撃できるのは [`ATTACKERS_PER_LANDED_UNIT`] 体
    /// までとし、損害の大きい守りから数える。生産費で比べると、重戦車にほとんど傷を
    /// 付けられない歩兵の群れを強い守りと見なしてしまう。近くの敵生産拠点からの増援の
    /// 見込みを足す。まだ降ろす部隊が無ければ、守りの戦力（生産費×HP）で見積もる。
    fn landing_exposure(&self, site: &LandingSite, landed: &[&BoardUnit]) -> i64 {
        if landed.is_empty() {
            return site.threat();
        }
        // 降車セルの地形効果は、最も守りの薄いセルで数える（控えめな見積もり）。
        let terrain_defense = site
            .drop_cells
            .iter()
            .filter_map(|cell| self.board.map.get_terrain(cell.x, cell.y))
            .map(|terrain| self.board.registry.get_terrain_defense_bonus(terrain))
            .min()
            .unwrap_or(0);
        let mut blows: Vec<i64> = site
            .defenders
            .iter()
            .filter_map(|entity| self.board.units.iter().find(|unit| unit.entity == *entity))
            .map(|defender| {
                landed
                    .iter()
                    .map(|target| {
                        let damage = get_expected_damage(
                            &defender.stats,
                            defender.health.unwrap_or(100),
                            defender
                                .ammo
                                .unwrap_or((defender.stats.max_ammo1, defender.stats.max_ammo2)),
                            &target.stats,
                            terrain_defense,
                            defender.stats.min_range.max(1),
                            &self.board.registry,
                            &self.chart,
                            false,
                        )
                        .min(target.health.unwrap_or(100));
                        i64::from(target.stats.cost) * i64::from(damage) / 100
                    })
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        blows.sort_unstable_by(|a, b| b.cmp(a));
        blows.truncate(landed.len() * ATTACKERS_PER_LANDED_UNIT);
        // 波の戦力を超える損害は数えない（全滅以上の損害は無い）。
        let wave_value: i64 = landed.iter().map(|unit| strength(unit)).sum();
        blows.iter().sum::<i64>().min(wave_value) + site.reinforcement
    }

    /// 輸送船が今手番に降ろせる積荷の戦力。
    fn cargo_strength(&self, transport: &BoardUnit) -> i64 {
        self.cargo
            .get(&transport.entity)
            .into_iter()
            .flatten()
            .filter(|item| item.can_drop)
            .map(|item| {
                self.board
                    .units
                    .iter()
                    .find(|unit| unit.entity == item.entity)
                    .map_or(i64::from(item.stats.cost), strength)
            })
            .sum()
    }

    /// 揚陸作戦の上陸先。敵の地上部隊が居る陸塊のうち、積荷を載せた輸送船が最も多く
    /// 向かっている陸塊。
    fn assault_landmass(&self) -> Option<u32> {
        let mut counts: HashMap<u32, u32> = HashMap::default();
        for transport in self.transports() {
            if transport.stats.movement_type != MovementType::Ship {
                continue;
            }
            let Some((landmass, _)) = self.destination(transport) else {
                continue;
            };
            if self
                .landmasses
                .info
                .get(&landmass)
                .is_some_and(|info| info.enemy_ground > 0)
            {
                *counts.entry(landmass).or_default() += 1;
            }
        }
        counts
            .into_iter()
            .max_by_key(|(landmass, count)| {
                let capital = self
                    .landmasses
                    .info
                    .get(landmass)
                    .is_some_and(|info| info.enemy_capital);
                (*count, capital, std::cmp::Reverse(*landmass))
            })
            .map(|(landmass, _)| landmass)
    }

    /// 揚陸先の浜を選ぶ。選んだ浜と、その浜で集結を始めた手番を返す。
    ///
    /// 敵に塞がれた浜も候補に残す。塞いでいる敵の戦力は反撃の見込みとして評価に入り、
    /// 戦艦が浜の守りとして優先して撃つ。降車セルが空くまで出撃しない（`plan_assault`）。
    ///
    /// 1. 上陸済みの浜（首都攻略DAGの起点に接する浜）を使い続ける。
    /// 2. まだ上陸していなければ、評価（得られるもの÷反撃の危険）が最も良い浜を選ぶ。
    ///    前の手番の浜は、明らかに良い浜が無い限り変えない。
    fn choose_landing_site<'a>(
        &self,
        sites: &'a [LandingSite],
        previous: Option<&AssaultPlan>,
        turn: u32,
    ) -> Option<(&'a LandingSite, u32)> {
        let tuning = tuning();
        let continuing = |site: &LandingSite| {
            previous
                .filter(|previous| site.stops.iter().any(|stop| previous.stops.contains(stop)))
                .map_or(turn, |previous| previous.since_turn)
        };
        // 前の手番の浜を続けるか、より良い浜へ移る。
        let best = sites
            .iter()
            .max_by_key(|site| (site.score(), std::cmp::Reverse(site.stops.clone())))?;
        // 長い海岸線を分けた浜は重なり合うので、前の手番と同じ停泊セルの浜を優先して引き継ぐ。
        let kept = previous.and_then(|previous| {
            sites
                .iter()
                .find(|site| site.stops == previous.stops)
                .or_else(|| {
                    sites
                        .iter()
                        .find(|site| site.stops.iter().any(|stop| previous.stops.contains(stop)))
                })
        });
        let site = match kept {
            Some(kept) if best.score() * 100 <= kept.score() * tuning.switch_percent => kept,
            _ => best,
        };
        Some((site, continuing(site)))
    }

    /// 今手番に浜 `stops` へ届いて降ろせる、陸塊 `landmass` 行きの輸送船（波）。
    fn assault_wave(&self, landmass: u32, stops: &[Cell]) -> Vec<&BoardUnit> {
        self.transports()
            .into_iter()
            .filter(|transport| {
                transport.stats.movement_type == MovementType::Ship
                    && self.fresh.contains(&transport.entity)
                    && self
                        .cargo
                        .get(&transport.entity)
                        .is_some_and(|cargo| cargo.iter().any(|item| item.can_drop))
                    && self
                        .destination(transport)
                        .is_some_and(|(destination, _)| destination == landmass)
                    && {
                        let reachable = self.reachable(transport);
                        stops.iter().any(|stop| {
                            reachable.contains_key(stop) && self.is_free_for(transport, *stop)
                        })
                    }
            })
            .collect()
    }

    /// 輸送船が停止セル `stop` から陸塊 `landmass` へ降ろすのを、揚陸作戦が止めるか。
    pub(super) fn assault_holds(&self, transport: &BoardUnit, stop: Cell, landmass: u32) -> bool {
        self.assault.as_ref().is_some_and(|plan| {
            plan.landmass == landmass
                && transport.stats.movement_type == MovementType::Ship
                && !(plan.launch && plan.stops.contains(&stop))
        })
    }

    /// 乗船地点 `cell` から揚陸作戦の浜までの、輸送船の航行手番数。作戦が無ければ0。
    ///
    /// 取り残された部隊の乗船地点は、陸路の手番数とこの航行手番数の和で選ぶ。浜へ海路で
    /// 近い乗船地点でも、部隊が歩いて何手番もかかるなら、近くの港・浅瀬から乗る方が早い。
    pub(super) fn sail_turns(&self, cell: Cell) -> u32 {
        let Some(plan) = self.assault.as_ref() else {
            return 0;
        };
        let field = self
            .sail_cache
            .borrow_mut()
            .get_or_insert_with(|| Rc::new(sea_distances(&self.board, plan.stops.iter().copied())))
            .clone();
        field
            .get(&cell)
            .map_or(0, |distance| distance.div_ceil(LANDER_MOVEMENT))
    }

    /// 揚陸作戦の陸塊へ向かう輸送船の目的地。出撃前は集結海域、出撃後は浜の停泊セル。
    /// 揚陸作戦の対象外なら None。
    pub(super) fn assault_destination(
        &self,
        transport: &BoardUnit,
        landmass: u32,
    ) -> Option<HashSet<Cell>> {
        let plan = self.assault.as_ref()?;
        if plan.landmass != landmass || transport.stats.movement_type != MovementType::Ship {
            return None;
        }
        let stops: HashSet<Cell> = plan.stops.iter().copied().collect();
        if plan.launch {
            return Some(stops);
        }
        // 次の手番に浜へ届く、浜そのものではない海上のセル。
        let movement = transport.stats.max_movement.max(1);
        // 試作: どの停泊セルへも次の手番に届く海域で待つ（全隻が別々の停泊セルへ着ける）。
        if self.landmasses.ships_only_tanks && std::env::var_os("OPENWARS_X_SEA_SAFE").is_some() {
            let fields: Vec<_> = stops
                .iter()
                .map(|stop| sea_distances(&self.board, [*stop]))
                .collect();
            let common: HashSet<Cell> = fields
                .first()
                .into_iter()
                .flat_map(|field| field.keys().copied())
                .filter(|cell| {
                    !stops.contains(cell)
                        && fields.iter().all(|field| {
                            field
                                .get(cell)
                                .is_some_and(|distance| *distance <= movement)
                        })
                })
                .collect();
            if !common.is_empty() {
                return Some(common);
            }
        }
        let staging: HashSet<Cell> = sea_distances(&self.board, stops.iter().copied())
            .into_iter()
            .filter(|(_, distance)| (1..=movement).contains(distance))
            .map(|(cell, _)| cell)
            .collect();
        Some(if staging.is_empty() { stops } else { staging })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::context::board::PlayerBoard;
    use crate::ai::v4::maritime::foot_pass_tests::empty_map;
    use crate::ai::v4::maritime::landmass::Landmasses;
    use crate::ai::v4::maritime::test_support::{load, spawn};
    use crate::components::Health;
    use crate::resources::UnitType;

    /// 沖の輸送船2隻に中戦車4両を載せ、対岸に `enemies` が居るとき、出撃するか。
    fn launches_against(enemies: &[(UnitType, usize, usize)]) -> bool {
        let mut world = empty_map("map_37");
        for (x, y) in [(9, 3), (9, 4)] {
            let lander = spawn(&mut world, 1, UnitType::Lander, x, y);
            load(&mut world, lander, UnitType::MdTank, 1);
            load(&mut world, lander, UnitType::MdTank, 1);
        }
        for (unit_type, x, y) in enemies {
            spawn(&mut world, 2, *unit_type, *x, *y);
        }
        let mut context = SealiftContext::observe(&mut world, PlayerId(1), &HashSet::default());
        context.landmasses = Landmasses::observe_tank_lift(&context.board, PlayerId(1));
        let landmass = context.assault_landmass().unwrap();
        let sites = context.landing_sites(landmass);
        context
            .plan_tank_landing(landmass, &sites, None, 10)
            .unwrap()
            .launch
    }

    #[test]
    fn tanks_land_when_the_enemy_ground_force_does_not_outweigh_them() {
        // 浜を襲える中戦車4両。降ろす4両と同じ戦力までなら、損害を覚悟して降ろす。
        let mut enemies = vec![
            (UnitType::MdTank, 11, 7),
            (UnitType::MdTank, 12, 7),
            (UnitType::MdTank, 11, 8),
            (UnitType::MdTank, 12, 8),
        ];
        assert!(launches_against(&enemies));
        enemies.push((UnitType::Infantry, 12, 9));
        assert!(!launches_against(&enemies));
    }

    #[test]
    fn distant_enemy_guns_still_count_against_the_landing() {
        // 次の敵手番には浜へ届かない砲台でも、上陸後の数手番で押し返す戦力になる。
        let guns =
            [(10, 12), (11, 12), (11, 13), (12, 11)].map(|(x, y)| (UnitType::Artillery, x, y));
        assert!(launches_against(&guns[..3]));
        assert!(!launches_against(&guns));
    }

    #[test]
    fn every_kind_of_battle_tank_waits_for_a_ship() {
        let mut world = empty_map("map_37");
        for (x, unit_type) in [UnitType::Tank, UnitType::MdTank, UnitType::TankZ]
            .into_iter()
            .enumerate()
        {
            spawn(&mut world, 1, unit_type, 2 + x, 9);
        }
        // 手前から対岸を撃つ砲は、船を待たない。
        spawn(&mut world, 1, UnitType::HeavySpGun, 2, 8);
        let board = PlayerBoard::observe(&mut world, PlayerId(1));
        let landmasses = Landmasses::observe_tank_lift(&board, PlayerId(1));
        for unit in &board.units {
            assert_eq!(
                landmasses.is_stranded(unit),
                unit.stats.unit_type != UnitType::HeavySpGun,
                "{:?}",
                unit.stats.unit_type
            );
        }
    }

    #[test]
    fn rough_enemy_strength_sums_ground_troops_beyond_the_pass() {
        let mut world = empty_map("map_37");
        // 橋の出口の歩兵と、浜から離れた首都の戦車は、どこに居ても数える。
        spawn(&mut world, 2, UnitType::Infantry, 8, 11);
        let tank = spawn(&mut world, 2, UnitType::MdTank, 11, 8);
        // こちら側へ渡ってきた敵、敵の艦船、自軍は数えない。
        spawn(&mut world, 2, UnitType::Recon, 4, 9);
        spawn(&mut world, 2, UnitType::Battleship, 8, 1);
        spawn(&mut world, 1, UnitType::MdTank, 11, 9);
        let measured = |world: &mut World| {
            SealiftContext::observe(world, PlayerId(1), &HashSet::default())
                .enemy_ground_beyond_pass()
        };
        assert_eq!(measured(&mut world), 1_000 + 18_000);
        // 傷んだ部隊は、残りHPの分だけ数える。
        world.get_mut::<Health>(tank).unwrap().current = 50;
        assert_eq!(measured(&mut world), 1_000 + 9_000);
    }
}
