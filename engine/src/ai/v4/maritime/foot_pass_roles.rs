//! 歩兵と装甲車だけが渡れる隘路（[`NarrowFront::observe_foot_pass`]）の盤面で、足りない役割を
//! 選んで買う判断。
//!
//! 対岸へ渡れる部隊と、手前から撃てる部隊が分かれているので、1体の価値を「与えた損害」だけでは
//! 比べられない。勝つために欠かせない役割は次の3つで、足りない役割から買う。
//!
//! - 占拠（[`Role::Blockade`]）: 隘路を渡り、敵の生産拠点に居座って補充を止める車両。敵の生産
//!   拠点1か所につき1両あれば、全部を塞げる。
//! - 盾（[`Role::Shield`]）: 渡ってくる敵を受け止め、敵の攻撃を引き受ける占領役。渡ってこられる
//!   敵と同じ数を保つ。最も安い占領役なので、高い部隊が撃たれるのを防げる。
//! - 火力（[`Role::Fire`]）: 手前や海から対岸の敵を減らす間接射撃の部隊。上の2つを満たした残りの
//!   資金をすべて使う。1か所から届く敵に与えられる損害を、費用あたりで比べて選ぶ。買えなければ、
//!   安い部隊で使い切らずに貯める。
//!
//! どの数も盤面とマスターデータから求め、割合や上限の定数を持たない。
//!
//! 今は判断を記録するだけで、購入には使わない（[`shadow`]）。

use super::front::NarrowFront;
use super::landmass::{AdvanceRoutes, is_ground};
use super::sealift::landing_site_strength as strength;
use super::theater::{is_passable, sea_distances};
use crate::ai::context::board::{BoardProperty, BoardUnit, PlayerBoard};
use crate::ai::v4::artillery_ferry::{is_artillery_carrier, is_ferried_gun};
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, PlayerId, UnitStats};
use crate::resources::{
    DamageChart, MatchState, MovementType, Players, Terrain, UnitRegistry, UnitType,
};
use bevy_ecs::prelude::*;

/// 盤面のセル座標。
type Cell = (usize, usize);

/// 隘路の盤面で部隊が担う役割。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Blockade,
    Shield,
    Fire,
}

/// 数で満たす役割の、必要な数と今の数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Headcount {
    pub(crate) need: usize,
    pub(crate) have: usize,
}

impl Headcount {
    fn is_short(self) -> bool {
        self.have < self.need
    }

    /// `other` より、必要な数に対する不足の割合が大きいか。
    fn is_shorter_than(self, other: Self) -> bool {
        self.have * other.need < other.have * self.need
    }
}

/// 火力の候補。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FireOption {
    pub(crate) unit_type: UnitType,
    /// 購入に要る資金。運ぶ部隊が要る砲台は、その分も含む。
    pub(crate) price: u32,
    /// 最も良い空きセルから届く敵に与えられる損害（生産費×HP）の合計。
    pub(crate) reach_value: u64,
}

impl FireOption {
    /// 費用あたりの価値が `other` より大きいか。
    fn outperforms(&self, other: &Self) -> bool {
        self.reach_value * u64::from(other.price) > other.reach_value * u64::from(self.price)
    }
}

/// 次の1体の判断。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Buy(Role, UnitType),
    /// 最も足りない役割の部隊を買えるまで貯める。
    Save(Role, UnitType),
    /// 買う理由のある部隊が無い。
    Nothing,
}

/// 盤面から求めた、役割ごとの需給。
#[derive(Debug, Clone)]
pub(crate) struct RoleBalance {
    pub(crate) blockade: Headcount,
    pub(crate) shield: Headcount,
    /// 費用あたりの価値が高い順の、火力の候補。
    pub(crate) fire: Vec<FireOption>,
    blockader: Option<(UnitType, u32)>,
    shield_unit: Option<(UnitType, u32)>,
}

impl RoleBalance {
    /// 隘路の盤面なら、役割ごとの需給を求める。
    pub(crate) fn observe(world: &mut World, player_id: PlayerId) -> Option<Self> {
        let board = PlayerBoard::observe(world, player_id);
        let front = NarrowFront::observe_foot_pass(&board, player_id)?;
        let registry = world.get_resource::<UnitRegistry>()?;
        let chart = world.get_resource::<DamageChart>()?;
        Observer::new(&board, &front, registry, chart, player_id).map(|observer| observer.balance())
    }

    /// 資金 `funds` で次に買う1体。`buildable` は、今その兵種を作れる空き拠点があるか。
    pub(crate) fn decide(&self, funds: u32, buildable: impl Fn(UnitType) -> bool) -> Decision {
        let mut roles = [
            (Role::Blockade, self.blockade, self.blockader),
            (Role::Shield, self.shield, self.shield_unit),
        ];
        // 不足の割合が大きい役割から埋める。
        if self.shield.is_shorter_than(self.blockade) {
            roles.reverse();
        }
        let headcount = roles
            .into_iter()
            .filter(|(_, count, _)| count.is_short())
            .filter_map(|(role, _, unit)| unit.map(|(unit_type, price)| (role, unit_type, price)));
        let fire = self
            .fire
            .iter()
            .filter(|option| option.reach_value > 0)
            .map(|option| (Role::Fire, option.unit_type, option.price));
        for (role, unit_type, price) in headcount.chain(fire) {
            if !buildable(unit_type) {
                continue;
            }
            return if price <= funds {
                Decision::Buy(role, unit_type)
            } else {
                Decision::Save(role, unit_type)
            };
        }
        Decision::Nothing
    }

    /// 1体買った後の需給。
    fn after(&self, role: Role) -> Self {
        let mut next = self.clone();
        match role {
            Role::Blockade => next.blockade.have += 1,
            Role::Shield => next.shield.have += 1,
            Role::Fire => {}
        }
        next
    }
}

/// 需給を求めるための、1手番の盤面。
struct Observer<'a> {
    board: &'a PlayerBoard,
    front: &'a NarrowFront,
    registry: &'a UnitRegistry,
    chart: &'a DamageChart,
    player_id: PlayerId,
    /// 自軍の首都。生産した部隊の陸路の起点とみなす。
    home: GridPosition,
    /// 移動タイプごとの、自軍の進路。
    routes: HashMap<MovementType, AdvanceRoutes>,
}

impl<'a> Observer<'a> {
    fn new(
        board: &'a PlayerBoard,
        front: &'a NarrowFront,
        registry: &'a UnitRegistry,
        chart: &'a DamageChart,
        player_id: PlayerId,
    ) -> Option<Self> {
        let home = board
            .properties
            .iter()
            .find(|property| {
                property.terrain == Terrain::Capital && property.owner == Some(player_id)
            })?
            .position;
        let routes = registry
            .0
            .values()
            .map(|stats| stats.movement_type)
            .collect::<HashSet<_>>()
            .into_iter()
            .map(|movement| (movement, AdvanceRoutes::observe(board, player_id, movement)))
            .collect();
        Some(Self {
            board,
            front,
            registry,
            chart,
            player_id,
            home,
            routes,
        })
    }

    fn balance(&self) -> RoleBalance {
        let count = |role: fn(&Self, &UnitStats) -> bool| {
            self.board
                .units
                .iter()
                .filter(|unit| unit.owner == self.player_id && role(self, &unit.stats))
                .count()
        };
        let mut fire: Vec<FireOption> = self
            .candidates(Self::is_fire)
            .into_iter()
            .map(|stats| self.fire_option(stats))
            .collect();
        fire.sort_by(|a, b| {
            let by_value = b.outperforms(a).cmp(&a.outperforms(b));
            by_value.then(a.price.cmp(&b.price))
        });
        let cheapest = |role: fn(&Self, &UnitStats) -> bool| {
            self.candidates(role)
                .first()
                .map(|stats| (stats.unit_type, stats.cost))
        };
        RoleBalance {
            blockade: Headcount {
                need: self.enemy_production_sites(),
                have: count(Self::is_blockader),
            },
            shield: Headcount {
                need: self.enemies_able_to_cross(),
                have: count(Self::is_shield),
            },
            fire,
            blockader: cheapest(Self::is_blockader),
            shield_unit: cheapest(Self::is_shield),
        }
    }

    /// 役割 `role` を担える兵種。安い順（同額なら兵種の順）。
    fn candidates(&self, role: fn(&Self, &UnitStats) -> bool) -> Vec<&'a UnitStats> {
        let mut found: Vec<_> = self
            .registry
            .0
            .values()
            .filter(|stats| role(self, stats))
            .collect();
        found.sort_by_key(|stats| (stats.cost, stats.unit_type as usize));
        found
    }

    /// 自軍の本拠から隘路を渡って、敵の領地へ進めるか。
    fn crosses(&self, stats: &UnitStats) -> bool {
        self.routes
            .get(&stats.movement_type)
            .is_some_and(|routes| routes.lead_from(self.home))
            && !matches!(stats.movement_type, MovementType::Air | MovementType::Ship)
    }

    /// 敵の生産拠点に居座れる部隊か（渡れる、占領役でない戦闘車両）。
    fn is_blockader(&self, stats: &UnitStats) -> bool {
        self.crosses(stats) && !stats.can_capture && stats.max_range > 0
    }

    /// 盾になる部隊か（渡れる占領役）。
    fn is_shield(&self, stats: &UnitStats) -> bool {
        self.crosses(stats) && stats.can_capture
    }

    /// 手前や海から撃てる、間接射撃の部隊か。
    fn is_fire(&self, stats: &UnitStats) -> bool {
        stats.min_range > 1 && stats.movement_type != MovementType::Air
    }

    /// 居座って塞げる、敵の生産拠点の数。
    fn enemy_production_sites(&self) -> usize {
        self.board
            .properties
            .iter()
            .filter(|property| {
                property.owner != Some(self.player_id) && is_producing(self.board, property)
            })
            .count()
    }

    /// 隘路を渡ってこられる敵の数。
    fn enemies_able_to_cross(&self) -> usize {
        // 隘路はどちらの側からも同じ部隊が渡れるので、自軍の進路で判定できる。
        self.enemies()
            .filter(|enemy| is_ground(enemy) && self.crosses(&enemy.stats))
            .count()
    }

    fn enemies(&self) -> impl Iterator<Item = &BoardUnit> {
        self.board
            .units
            .iter()
            .filter(|unit| unit.owner != self.player_id && unit.is_deployed())
    }

    /// 1体買い足したときの、費用と、届く敵に与えられる損害。
    fn fire_option(&self, stats: &UnitStats) -> FireOption {
        let reach_value = self
            .firing_cells(stats)
            .into_iter()
            .map(|cell| self.reach_value(stats, cell))
            .max()
            .unwrap_or(0);
        FireOption {
            unit_type: stats.unit_type,
            price: stats.cost + self.carrier_price(stats),
            reach_value,
        }
    }

    /// `cell` から射程に入る敵に与えられる損害（生産費×HP）の合計。
    fn reach_value(&self, stats: &UnitStats, cell: Cell) -> u64 {
        self.enemies()
            .filter(|enemy| {
                let distance =
                    self.board
                        .map
                        .distance(cell.0, cell.1, enemy.position.x, enemy.position.y);
                (stats.min_range..=stats.max_range).contains(&distance)
            })
            .map(|enemy| {
                let target = enemy.stats.unit_type;
                let damage = self
                    .chart
                    .get_base_damage(stats.unit_type, target)
                    .max(
                        self.chart
                            .get_base_damage_secondary(stats.unit_type, target),
                    )
                    .unwrap_or(0)
                    .min(enemy.health.unwrap_or(100));
                u64::from(enemy.stats.cost) * u64::from(damage) / 100
            })
            .sum()
    }

    /// `stats` の部隊が据わって撃てる空きセル。艦船は自軍の港から出られる海、地上部隊は隘路の
    /// 手前の陸地のうち、生産を塞がない所。
    fn firing_cells(&self, stats: &UnitStats) -> Vec<Cell> {
        let occupied: HashSet<Cell> = self
            .board
            .units
            .iter()
            .filter(|unit| unit.is_deployed())
            .map(|unit| (unit.position.x, unit.position.y))
            .collect();
        let own_sites: HashSet<Cell> = self
            .board
            .properties
            .iter()
            .filter(|property| {
                property.owner == Some(self.player_id) && is_producing(self.board, property)
            })
            .map(|property| (property.position.x, property.position.y))
            .collect();
        let free = |cell: &Cell| !occupied.contains(cell) && !own_sites.contains(cell);
        if stats.movement_type == MovementType::Ship {
            let ports = self
                .board
                .properties
                .iter()
                .filter(|property| {
                    property.owner == Some(self.player_id) && property.terrain == Terrain::Port
                })
                .map(|property| (property.position.x, property.position.y));
            return sea_distances(self.board, ports)
                .into_keys()
                .filter(free)
                .collect();
        }
        // 運ばれる砲台は、運ぶ部隊の陸路で据える所へ着く。
        let travel = if is_ferried_gun(stats) {
            self.carrier()
                .map_or(stats.movement_type, |carrier| carrier.movement_type)
        } else {
            stats.movement_type
        };
        let Some(routes) = self.routes.get(&travel) else {
            return Vec::new();
        };
        self.front
            .home_side
            .iter()
            .copied()
            .filter(free)
            .filter(|cell| {
                is_passable(self.board, stats.movement_type, cell.0, cell.1)
                    && routes.connect(
                        self.home,
                        GridPosition {
                            x: cell.0,
                            y: cell.1,
                        },
                    )
            })
            .collect()
    }

    /// 砲台を運ぶ部隊。
    fn carrier(&self) -> Option<&'a UnitStats> {
        self.candidates(|_, stats| is_artillery_carrier(stats))
            .into_iter()
            .next()
    }

    /// 運ぶ部隊が砲台の数に足りないときに、砲台と一緒に買う運ぶ部隊の費用。
    fn carrier_price(&self, stats: &UnitStats) -> u32 {
        if !is_ferried_gun(stats) {
            return 0;
        }
        let own = |matches: fn(&UnitStats) -> bool| {
            self.board
                .units
                .iter()
                .filter(|unit| unit.owner == self.player_id && matches(&unit.stats))
                .count()
        };
        if own(is_artillery_carrier) > own(is_ferried_gun) {
            0
        } else {
            self.carrier().map_or(0, |carrier| carrier.cost)
        }
    }
}

/// 中立拠点を取り合う序盤が終わったか。それまでは占領役を先に出す通常の生産に任せる。
fn opening_is_over(board: &PlayerBoard) -> bool {
    board
        .properties
        .iter()
        .all(|property| property.owner.is_some())
}

/// `property` が、所有者の部隊を作れる生産拠点か。首都の生産範囲にある都市でも作れる。
fn is_producing(board: &PlayerBoard, property: &BoardProperty) -> bool {
    let capitals: Vec<GridPosition> = board
        .properties
        .iter()
        .filter(|other| other.terrain == Terrain::Capital && other.owner == property.owner)
        .map(|other| other.position)
        .collect();
    property.owner.is_some()
        && board
            .registry
            .is_production_facility(property.terrain.as_str())
        && crate::systems::production::is_within_production_range(
            &capitals,
            property.position.x,
            property.position.y,
            board.map.topology,
        )
}

/// 診断（`OPENWARS_FOOT_PASS_SHADOW`、既定では無効）: この手番に判断が買う部隊を `FOOTPASS {json}`
/// の1行で標準エラーへ出す。実際の購入は変えない。同じ手番では最初の1回だけ出す。
pub(crate) fn shadow(world: &mut World, player_id: PlayerId) {
    if std::env::var_os("OPENWARS_FOOT_PASS_SHADOW").is_none() {
        return;
    }
    let turn = world
        .get_resource::<MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    let mut recorded = world.get_resource_or_insert_with(ShadowRecord::default);
    if recorded.0.insert(player_id, turn) == Some(turn) {
        return;
    }
    if !opening_is_over(&PlayerBoard::observe(world, player_id)) {
        return;
    }
    let Some(balance) = RoleBalance::observe(world, player_id) else {
        return;
    };
    let Some(funds) = world.get_resource::<Players>().and_then(|players| {
        players
            .0
            .iter()
            .find(|player| player.id == player_id)
            .map(|player| player.funds)
    }) else {
        return;
    };
    let sites = free_production_sites(world, player_id);
    let (bought, last) = plan_turn(world, &balance, funds, sites);
    let board = PlayerBoard::observe(world, player_id);
    eprintln!(
        "FOOTPASS {}",
        serde_json::json!({
            "turn": turn,
            "player": player_id.0,
            "funds": funds,
            "blockade": [balance.blockade.have, balance.blockade.need],
            "shield": [balance.shield.have, balance.shield.need],
            "fire": balance.fire.iter().map(|option| serde_json::json!([
                option.unit_type.as_str(), option.price, option.reach_value,
            ])).collect::<Vec<_>>(),
            "buy": bought.iter().map(|(role, unit_type)| serde_json::json!([
                format!("{role:?}"), unit_type.as_str(),
            ])).collect::<Vec<_>>(),
            // 自軍の生産拠点と、塞いでいる部隊（兵種・HP・主武器の残弾）。
            "sites": board.properties.iter().filter(|property| {
                property.owner == Some(player_id) && is_producing(&board, property)
            }).map(|property| {
                let blocker = board.units.iter().find(|unit| {
                    unit.is_deployed() && unit.position == property.position
                });
                serde_json::json!([
                    property.terrain.as_str(),
                    [property.position.x, property.position.y],
                    blocker.map(|unit| unit.stats.unit_type.as_str()),
                    blocker.and_then(|unit| unit.health),
                    blocker.and_then(|unit| unit.ammo.map(|(main, _)| [main, unit.stats.max_ammo1])),
                ])
            }).collect::<Vec<_>>(),
            // 敵の残り（部隊数と、生産費×HP の合計）。
            "enemy": [
                board.units.iter().filter(|unit| unit.owner != player_id).count() as i64,
                board.units.iter().filter(|unit| unit.owner != player_id).map(strength).sum::<i64>(),
            ],
            "then": match last {
                Decision::Save(role, unit_type) => format!("Save {role:?} {}", unit_type.as_str()),
                other => format!("{other:?}"),
            },
        })
    );
}

/// 診断を出した手番（プレイヤーごと）。
#[derive(Resource, Default)]
struct ShadowRecord(HashMap<PlayerId, u32>);

/// 今作れる、空いている自軍の生産拠点。
fn free_production_sites(world: &mut World, player_id: PlayerId) -> Vec<Terrain> {
    let board = PlayerBoard::observe(world, player_id);
    let occupancy = board.occupancy();
    board
        .properties
        .iter()
        .filter(|property| {
            property.owner == Some(player_id)
                && !occupancy.contains_key(&(property.position.x, property.position.y))
                && is_producing(&board, property)
        })
        .map(|property| property.terrain)
        .collect()
}

/// 1手番に買う部隊の並びと、買うのをやめた理由。
fn plan_turn(
    world: &World,
    balance: &RoleBalance,
    mut funds: u32,
    mut sites: Vec<Terrain>,
) -> (Vec<(Role, UnitType)>, Decision) {
    let master = world.resource::<crate::resources::master_data::MasterDataRegistry>();
    let registry = world.resource::<UnitRegistry>();
    let produces =
        |terrain: &Terrain, unit_type| master.can_produce_unit(terrain.as_str(), unit_type);
    let mut balance = balance.clone();
    let mut bought = Vec::new();
    loop {
        let decision = balance.decide(funds, |unit_type| {
            sites.iter().any(|terrain| produces(terrain, unit_type))
        });
        let Decision::Buy(role, unit_type) = decision else {
            return (bought, decision);
        };
        let price = balance
            .fire
            .iter()
            .find(|option| role == Role::Fire && option.unit_type == unit_type)
            .map(|option| option.price)
            .or_else(|| registry.get_stats(unit_type).map(|stats| stats.cost))
            .unwrap_or(u32::MAX);
        funds = funds.saturating_sub(price);
        if let Some(index) = sites
            .iter()
            .position(|terrain| produces(terrain, unit_type))
        {
            sites.remove(index);
        }
        bought.push((role, unit_type));
        balance = balance.after(role);
    }
}

#[cfg(test)]
mod tests {
    use super::super::foot_pass_tests::empty_map;
    use super::super::test_support::{load, spawn};
    use super::*;

    const P1: PlayerId = PlayerId(1);

    fn balance(world: &mut World) -> RoleBalance {
        RoleBalance::observe(world, P1).unwrap()
    }

    /// map_37 で敵がよく居る、工場の周りの部隊。
    fn enemy_base(world: &mut World) {
        for (unit_type, x, y) in [
            (UnitType::Tank, 10, 9),
            (UnitType::Tank, 11, 10),
            (UnitType::Tank, 12, 9),
            (UnitType::Artillery, 11, 8),
            (UnitType::Recon, 10, 10),
            (UnitType::Infantry, 9, 11),
            (UnitType::Mech, 11, 12),
        ] {
            spawn(world, 2, unit_type, x, y);
        }
    }

    #[test]
    fn blockade_wants_one_vehicle_for_each_enemy_production_site() {
        let mut world = empty_map("map_37");
        // 敵の生産拠点は、首都・工場4・港の6か所。
        assert_eq!(balance(&mut world).blockade, Headcount { need: 6, have: 0 });
        // 装甲車は、船に載っていても、もう渡っていても数える。渡れない戦車は数えない。
        spawn(&mut world, 1, UnitType::Recon, 4, 9);
        spawn(&mut world, 1, UnitType::Recon, 10, 10);
        let lander = spawn(&mut world, 1, UnitType::Lander, 1, 8);
        load(&mut world, lander, UnitType::Recon, 1);
        spawn(&mut world, 1, UnitType::MdTank, 4, 10);
        assert_eq!(balance(&mut world).blockade, Headcount { need: 6, have: 3 });
    }

    #[test]
    fn only_cities_near_the_capital_are_production_sites() {
        let mut world = empty_map("map_37");
        let take = |world: &mut World, x, y| {
            world
                .query::<(&GridPosition, &mut crate::components::Property)>()
                .iter_mut(world)
                .find(|(position, _)| (position.x, position.y) == (x, y))
                .map(|(_, mut property)| property.owner_id = Some(PlayerId(2)))
                .unwrap();
        };
        // 首都 (11,8) から4マスの都市では、部隊を作れない。
        take(&mut world, 11, 12);
        assert_eq!(balance(&mut world).blockade.need, 6);
        // 3マスの都市では作れるので、塞ぐ対象になる。
        take(&mut world, 11, 5);
        assert_eq!(balance(&mut world).blockade.need, 7);
    }

    #[test]
    fn the_opening_race_for_neutral_properties_is_left_to_the_ordinary_production() {
        let mut world = empty_map("map_37");
        assert!(!opening_is_over(&PlayerBoard::observe(&mut world, P1)));
        for (_, mut property) in world
            .query::<(&GridPosition, &mut crate::components::Property)>()
            .iter_mut(&mut world)
        {
            property.owner_id.get_or_insert(PlayerId(2));
        }
        assert!(opening_is_over(&PlayerBoard::observe(&mut world, P1)));
    }

    #[test]
    fn shield_matches_the_enemies_that_can_cross_the_pass() {
        let mut world = empty_map("map_37");
        enemy_base(&mut world);
        spawn(&mut world, 2, UnitType::Battleship, 9, 1);
        spawn(&mut world, 1, UnitType::Infantry, 5, 9);
        spawn(&mut world, 1, UnitType::Mech, 4, 9);
        // 渡れるのは装甲車・軽歩兵・重歩兵。軽戦車と砲台と戦艦は渡れない。
        assert_eq!(balance(&mut world).shield, Headcount { need: 3, have: 2 });
    }

    #[test]
    fn short_ranged_guns_are_the_worst_fire_across_the_strait() {
        let mut world = empty_map("map_37");
        enemy_base(&mut world);
        let fire = balance(&mut world).fire;
        let rank = |unit_type| {
            fire.iter()
                .position(|option| option.unit_type == unit_type)
                .unwrap()
        };
        assert!(
            rank(UnitType::Battleship) < rank(UnitType::HeavySpGun),
            "{fire:?}"
        );
        assert!(
            rank(UnitType::Artillery) < rank(UnitType::HeavySpGun),
            "{fire:?}"
        );
    }

    fn sample(blockade: (usize, usize), shield: (usize, usize)) -> RoleBalance {
        let count = |(have, need)| Headcount { need, have };
        RoleBalance {
            blockade: count(blockade),
            shield: count(shield),
            fire: vec![
                FireOption {
                    unit_type: UnitType::Battleship,
                    price: 30_000,
                    reach_value: 60_000,
                },
                FireOption {
                    unit_type: UnitType::Artillery,
                    price: 23_500,
                    reach_value: 40_000,
                },
            ],
            blockader: Some((UnitType::Recon, 4_200)),
            shield_unit: Some((UnitType::Infantry, 1_000)),
        }
    }

    #[test]
    fn the_role_with_the_larger_shortage_is_filled_first() {
        let everywhere = |_| true;
        assert_eq!(
            sample((3, 6), (9, 12)).decide(20_000, everywhere),
            Decision::Buy(Role::Blockade, UnitType::Recon)
        );
        assert_eq!(
            sample((5, 6), (4, 12)).decide(20_000, everywhere),
            Decision::Buy(Role::Shield, UnitType::Infantry)
        );
    }

    #[test]
    fn funds_are_saved_for_the_best_fire_once_the_headcounts_are_met() {
        let filled = sample((6, 6), (12, 12));
        // 砲台なら買える資金でも、より良い戦艦のために貯める。
        assert_eq!(
            filled.decide(25_000, |_| true),
            Decision::Save(Role::Fire, UnitType::Battleship)
        );
        assert_eq!(
            filled.decide(30_000, |_| true),
            Decision::Buy(Role::Fire, UnitType::Battleship)
        );
        // 港が塞がっていて戦艦を作れない手番は、次に良い火力を買う。
        assert_eq!(
            filled.decide(30_000, |unit_type| unit_type != UnitType::Battleship),
            Decision::Buy(Role::Fire, UnitType::Artillery)
        );
    }

    #[test]
    fn boards_that_tanks_can_cross_are_left_to_the_ordinary_production() {
        for name in ["map_20", "map_47", "map_49"] {
            assert!(RoleBalance::observe(&mut empty_map(name), P1).is_none());
        }
    }
}
