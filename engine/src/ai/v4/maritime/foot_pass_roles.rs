//! 歩兵と装甲車だけが渡れる隘路（[`NarrowFront::observe_foot_pass`]）の盤面で、足りない役割を
//! 選んで買う判断。
//!
//! 対岸へ渡れる部隊と、手前から撃てる部隊が分かれているので、1体の価値を「与えた損害」だけでは
//! 比べられない。勝つために欠かせない役割は次の4つで、足りない役割から買う。
//!
//! - 占拠（[`Role::Blockade`]）: 隘路を渡り、敵の生産拠点に居座って補充を止める車両。敵の生産
//!   拠点1か所につき1両あれば、全部を塞げる。
//! - 盾（[`Role::Shield`]）: 渡ってくる敵を受け止め、敵の攻撃を引き受ける占領役。渡ってこられる
//!   敵と同じ数を保つ。最も安い占領役なので、高い部隊が撃たれるのを防げる。
//! - 輸送（[`Role::Sealift`]）: 隘路の順番待ちから漏れた部隊を、海から対岸へ渡す輸送船。敵の地上
//!   戦力が、隘路を渡れる自軍の戦力以下になったら買う。それまでは、降ろしても敵の拠点へ届く前に
//!   倒される。以下になれば、足りないのは戦力でなく、一度に渡れる数になる。
//! - 火力（[`Role::Fire`]）: 手前や海から対岸の敵を減らす間接射撃の部隊。上の3つを満たした残りの
//!   資金をすべて使う。陸の火力と海の火力を、それぞれ最も遠くから撃てる兵種で担い、撃たれにくく
//!   場所を取り合わない海を優先して、港が使えない手番だけ陸を買う。買えなければ、安い部隊で使い
//!   切らずに貯める。空いた置き場から撃てる的が残らない火力は、買っても撃てないので買わない。
//!
//! どの数も盤面とマスターデータから求め、割合や上限の定数を持たない。
//!
//! 中立拠点を取り終えた後の購入は、通常の生産の代わりにこの判断で決める（[`next_purchase`]）。

use super::front::NarrowFront;
use super::landmass::{AdvanceRoutes, is_ground};
use super::sealift::{assault_tuning, is_transport_ship, landing_site_strength as strength};
use super::theater::{is_passable, sea_distances};
use crate::ai::context::board::{BoardProperty, BoardUnit, PlayerBoard};
use crate::ai::v4::artillery_ferry::{is_artillery_carrier, is_ferried_gun};
use crate::collections::{HashMap, HashSet};
use crate::components::{GridPosition, PlayerId, UnitStats};
use crate::events::ProduceUnitCommand;
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{
    DamageChart, MatchState, MovementType, Players, Terrain, UnitRegistry, UnitType,
};
use bevy_ecs::prelude::*;
use std::cmp::Reverse;

/// 盤面のセル座標。
type Cell = (usize, usize);

/// 隘路の盤面で部隊が担う役割。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Blockade,
    Shield,
    Sealift,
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
    /// 今ある同じ兵種が1発ずつ撃った後に、買い足した1体が最も良い空きセルから1発で与えられる損害
    /// （生産費×HP）。0 なら、買い足しても撃てる的が無い。
    pub(crate) extra_shot: u64,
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
    /// 漏れた部隊を海から渡す輸送船。
    pub(crate) ships: Headcount,
    /// 運ばれる砲台の数に対する、運ぶ部隊の数。
    pub(crate) carriers: Headcount,
    /// 陸の火力と海の火力。
    pub(crate) land_fire: Option<FireOption>,
    pub(crate) sea_fire: Option<FireOption>,
    blockader: Option<(UnitType, u32)>,
    shield_unit: Option<(UnitType, u32)>,
    ship: Option<(UnitType, u32)>,
    carrier: Option<(UnitType, u32)>,
}

impl RoleBalance {
    /// 隘路の盤面なら、役割ごとの需給を求める。
    pub(crate) fn observe(world: &mut World, player_id: PlayerId) -> Option<Self> {
        let board = PlayerBoard::observe(world, player_id);
        let front = NarrowFront::observe_foot_pass(&board, player_id)?;
        let registry = world.get_resource::<UnitRegistry>()?;
        let chart = world.get_resource::<DamageChart>()?;
        let observer = Observer::new(&board, &front, registry, chart, player_id)?;
        Some(observer.balance())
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
        // 砲台は運ばないと撃てる所へ着かないので、次の火力より先に運ぶ部隊をそろえる。
        let headcount = roles
            .into_iter()
            .chain([
                (Role::Sealift, self.ships, self.ship),
                (Role::Fire, self.carriers, self.carrier),
            ])
            .filter(|(_, count, _)| count.is_short())
            .filter_map(|(role, _, unit)| unit.map(|(unit_type, price)| (role, unit_type, price)));
        // 海の火力を優先し、港が使えない手番だけ陸の火力を買う。
        let fires = [self.sea_fire, self.land_fire]
            .into_iter()
            .flatten()
            .filter(|option| option.extra_shot > 0);
        let fire = fires
            .clone()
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
        // 最も欲しい火力の生産拠点が塞がっているだけなら、空くまで貯める。
        fires.clone().next().map_or(Decision::Nothing, |option| {
            Decision::Save(Role::Fire, option.unit_type)
        })
    }

    /// `unit_type` を買った後の需給。
    fn after(&self, role: Role, unit_type: UnitType) -> Self {
        let mut next = self.clone();
        match role {
            Role::Blockade => next.blockade.have += 1,
            Role::Shield => next.shield.have += 1,
            Role::Sealift => next.ships.have += 1,
            Role::Fire => {
                let is = |unit: Option<UnitType>| unit == Some(unit_type);
                next.carriers.have += usize::from(is(self.carrier.map(|(carrier, _)| carrier)));
                next.carriers.need += usize::from(is(self.land_fire.map(|gun| gun.unit_type)));
            }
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
        // 対岸を手前から撃つので、陸と海のそれぞれで、最も遠くから撃てる兵種（同じなら安い兵種）が
        // 担う。射程の短い自走砲は、撃つために敵の射程へ入ることになる。
        let fire = |naval: bool| {
            self.candidates(Self::is_fire)
                .into_iter()
                .filter(|stats| (stats.movement_type == MovementType::Ship) == naval)
                .min_by_key(|stats| (Reverse(stats.max_range), stats.cost))
                .map(|stats| self.fire_option(stats))
        };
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
            ships: Headcount {
                need: self.ships_needed(),
                have: count(|_, stats| is_transport_ship(stats)),
            },
            carriers: Headcount {
                need: count(|_, stats| is_ferried_gun(stats)),
                have: count(|_, stats| is_artillery_carrier(stats)),
            },
            land_fire: fire(false),
            sea_fire: fire(true),
            blockader: cheapest(Self::is_blockader),
            shield_unit: cheapest(Self::is_shield),
            ship: cheapest(|_, stats| is_transport_ship(stats)),
            carrier: cheapest(|_, stats| is_artillery_carrier(stats)),
        }
    }

    /// 要る輸送船の数。敵の地上戦力が、隘路を渡れる自軍の戦力を上回る間は0。
    fn ships_needed(&self) -> usize {
        let force = |counts: &dyn Fn(&BoardUnit) -> bool| -> i64 {
            self.board
                .units
                .iter()
                .filter(|unit| is_ground(unit) && counts(unit))
                .map(strength)
                .sum()
        };
        let enemy = force(&|unit| unit.owner != self.player_id);
        let own = force(&|unit| {
            unit.owner == self.player_id
                && (self.is_blockader(&unit.stats) || self.is_shield(&unit.stats))
        });
        if enemy > own {
            return 0;
        }
        // 敵の守る浜へは、この数の輸送船で一斉に降ろす。
        assault_tuning().min_wave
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

    /// 手前や海から地上の敵を撃てる、間接射撃の部隊か（対空専用の部隊は除く）。
    fn is_fire(&self, stats: &UnitStats) -> bool {
        stats.min_range > 1
            && stats.movement_type != MovementType::Air
            && self.registry.0.values().any(|target| {
                !matches!(target.movement_type, MovementType::Air | MovementType::Ship)
                    && self.damage(stats, target.unit_type) > 0
            })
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

    /// 1体買い足したときの、費用と、撃てる的。
    fn fire_option(&self, stats: &UnitStats) -> FireOption {
        let own = self
            .board
            .units
            .iter()
            .filter(|unit| unit.owner == self.player_id && unit.stats.unit_type == stats.unit_type)
            .count();
        FireOption {
            unit_type: stats.unit_type,
            price: stats.cost + self.carrier_price(stats),
            extra_shot: self.extra_shot(stats, own),
        }
    }

    /// `guns` 体が1発ずつ、損害の大きい的から撃った後に、もう1体が1発で与えられる損害。
    /// 1つのセルからは1体しか撃てない。
    fn extra_shot(&self, stats: &UnitStats, guns: usize) -> u64 {
        let mut cells = self.firing_cells(stats);
        let mut targets: Vec<(&BoardUnit, u32)> = self
            .enemies()
            .map(|enemy| (enemy, enemy.health.unwrap_or(100)))
            .collect();
        for shot in 0..=guns {
            let best = cells
                .iter()
                .enumerate()
                .flat_map(|(cell_index, &cell)| {
                    targets
                        .iter()
                        .enumerate()
                        .map(move |(index, &(enemy, hp))| (cell_index, cell, index, enemy, hp))
                })
                .filter(|(_, cell, _, enemy, _)| {
                    let to = enemy.position;
                    let distance = self.board.map.distance(cell.0, cell.1, to.x, to.y);
                    (stats.min_range..=stats.max_range).contains(&distance)
                })
                .map(|(cell_index, cell, index, enemy, hp)| {
                    let damage = self.damage(stats, enemy.stats.unit_type).min(hp);
                    let value = u64::from(enemy.stats.cost) * u64::from(damage) / 100;
                    (value, Reverse((cell, index)), cell_index, damage)
                })
                .max_by_key(|&(value, order, ..)| (value, order));
            let Some((value, Reverse((_, index)), cell_index, damage)) = best else {
                return 0;
            };
            if shot == guns || value == 0 {
                return value;
            }
            cells.swap_remove(cell_index);
            targets[index].1 -= damage;
        }
        0
    }

    /// 1発の基礎ダメージ（撃てない相手には 0）。
    fn damage(&self, stats: &UnitStats, target: UnitType) -> u32 {
        self.chart
            .get_base_damage(stats.unit_type, target)
            .max(
                self.chart
                    .get_base_damage_secondary(stats.unit_type, target),
            )
            .unwrap_or(0)
    }

    /// `stats` の部隊が据わって撃てるセル（空きと、同じ兵種の自軍が居る所）。艦船は自軍の港から
    /// 出られる海、地上部隊は隘路の手前の陸地のうち、生産を塞がない所。
    fn firing_cells(&self, stats: &UnitStats) -> Vec<Cell> {
        let occupied: HashSet<Cell> = self
            .board
            .units
            .iter()
            .filter(|unit| {
                let same_gun =
                    unit.owner == self.player_id && unit.stats.unit_type == stats.unit_type;
                unit.is_deployed() && !same_gun
            })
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
pub(super) fn is_producing(board: &PlayerBoard, property: &BoardProperty) -> bool {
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
    let Some(funds) = funds_of(world, player_id) else {
        return;
    };
    let board = PlayerBoard::observe(world, player_id);
    let sites = free_production_sites(&board, player_id)
        .into_iter()
        .map(|(_, terrain)| terrain)
        .collect();
    let (bought, last) = plan_turn(world, &balance, funds, sites);
    eprintln!(
        "FOOTPASS {}",
        serde_json::json!({
            "turn": turn,
            "player": player_id.0,
            "funds": funds,
            "blockade": [balance.blockade.have, balance.blockade.need],
            "shield": [balance.shield.have, balance.shield.need],
            "ships": [balance.ships.have, balance.ships.need],
            "carriers": [balance.carriers.have, balance.carriers.need],
            "fire": balance.land_fire.iter().chain(&balance.sea_fire).map(|option| {
                serde_json::json!([
                    option.unit_type.as_str(), option.price, option.extra_shot,
                ])
            }).collect::<Vec<_>>(),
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

fn funds_of(world: &World, player_id: PlayerId) -> Option<u32> {
    let players = &world.get_resource::<Players>()?.0;
    players
        .iter()
        .find(|player| player.id == player_id)
        .map(|player| player.funds)
}

/// 隘路の盤面での、次の生産の指示。
pub(crate) enum Purchase {
    Buy(ProduceUnitCommand),
    /// この手番はもう買わない（通常の生産もしない）。
    Finished,
}

/// 役割の不足から、次に出す生産の指示を決める。隘路の盤面でないか、中立拠点を取り合う序盤なら
/// None（通常の生産に任せる）。`produced` は、この手番にもう生産した拠点。
pub(crate) fn next_purchase(
    world: &mut World,
    player_id: PlayerId,
    produced: &HashSet<Cell>,
) -> Option<Purchase> {
    let board = PlayerBoard::observe(world, player_id);
    if !opening_is_over(&board) {
        return None;
    }
    let balance = RoleBalance::observe(world, player_id)?;
    let funds = funds_of(world, player_id)?;
    let enemy_capital = board
        .properties
        .iter()
        .find(|property| property.terrain == Terrain::Capital && property.owner != Some(player_id))?
        .position;
    let distance = |site: &GridPosition| {
        board
            .map
            .distance(site.x, site.y, enemy_capital.x, enemy_capital.y)
    };
    let mut sites = free_production_sites(&board, player_id);
    sites.retain(|(site, _)| !produced.contains(&(site.x, site.y)));
    // 前線に近い拠点から使う。
    sites.sort_by_key(|(site, _)| (distance(site), site.y, site.x));
    let master = world.resource::<MasterDataRegistry>();
    let site_for = |unit_type| {
        sites
            .iter()
            .find(|(_, terrain)| master.can_produce_unit(terrain.as_str(), unit_type))
            .map(|(site, _)| *site)
    };
    let decision = balance.decide(funds, |unit_type| site_for(unit_type).is_some());
    let Decision::Buy(_, unit_type) = decision else {
        return Some(Purchase::Finished);
    };
    let site = site_for(unit_type)?;
    Some(Purchase::Buy(ProduceUnitCommand {
        player_id,
        target_x: site.x,
        target_y: site.y,
        unit_type,
    }))
}

/// 診断を出した手番（プレイヤーごと）。
#[derive(Resource, Default)]
struct ShadowRecord(HashMap<PlayerId, u32>);

/// 今作れる、空いている自軍の生産拠点。
fn free_production_sites(board: &PlayerBoard, player_id: PlayerId) -> Vec<(GridPosition, Terrain)> {
    let occupancy = board.occupancy();
    board
        .properties
        .iter()
        .filter(|property| {
            property.owner == Some(player_id)
                && !occupancy.contains_key(&(property.position.x, property.position.y))
                && is_producing(board, property)
        })
        .map(|property| (property.position, property.terrain))
        .collect()
}

/// 1手番に買う部隊の並びと、買うのをやめた理由。
fn plan_turn(
    world: &World,
    balance: &RoleBalance,
    mut funds: u32,
    mut sites: Vec<Terrain>,
) -> (Vec<(Role, UnitType)>, Decision) {
    let master = world.resource::<MasterDataRegistry>();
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
        let price = registry
            .get_stats(unit_type)
            .map_or(u32::MAX, |stats| stats.cost);
        funds = funds.saturating_sub(price);
        if let Some(index) = sites
            .iter()
            .position(|terrain| produces(terrain, unit_type))
        {
            sites.remove(index);
        }
        bought.push((role, unit_type));
        balance = balance.after(role, unit_type);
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
    fn the_longest_ranged_gun_of_the_land_and_of_the_sea_give_the_fire() {
        let mut world = empty_map("map_37");
        enemy_base(&mut world);
        // 射程の短い自走砲やロケットランチャーも、射程は長いが対空専用の空母も選ばない。
        let balance = balance(&mut world);
        let land = balance.land_fire.unwrap();
        let sea = balance.sea_fire.unwrap();
        assert_eq!(land.unit_type, UnitType::Artillery);
        assert_eq!(sea.unit_type, UnitType::Battleship);
        assert!(land.extra_shot > 0 && sea.extra_shot > 0, "{balance:?}");
        // 運ぶ補給車が無いので、砲台はその分も含めた値段になる。
        assert_eq!((land.price, sea.price), (23_500, 30_000));
    }

    #[test]
    fn a_gun_has_no_targets_left_once_the_guns_at_hand_can_finish_them() {
        let mut world = empty_map("map_37");
        // 砲台1発で倒れる軽歩兵が1体だけ、橋の出口に居る。
        let enemy = spawn(&mut world, 2, UnitType::Infantry, 8, 11);
        world
            .get_mut::<crate::components::Health>(enemy)
            .unwrap()
            .current = 50;
        assert!(balance(&mut world).land_fire.unwrap().extra_shot > 0);
        // 補給車に載ったままの砲台も、撃てる砲台として数える。
        let truck = spawn(&mut world, 1, UnitType::SupplyTruck, 3, 9);
        load(&mut world, truck, UnitType::Artillery, 1);
        assert_eq!(balance(&mut world).land_fire.unwrap().extra_shot, 0);
        // 敵が増えれば、買い足した砲台にも的がある。
        enemy_base(&mut world);
        assert!(balance(&mut world).land_fire.unwrap().extra_shot > 0);
    }

    fn sample(blockade: (usize, usize), shield: (usize, usize)) -> RoleBalance {
        let count = |(have, need)| Headcount { need, have };
        let fire = |unit_type, price| {
            Some(FireOption {
                unit_type,
                price,
                extra_shot: 5_000,
            })
        };
        RoleBalance {
            blockade: count(blockade),
            shield: count(shield),
            ships: count((0, 0)),
            carriers: count((2, 2)),
            land_fire: fire(UnitType::Artillery, 23_500),
            sea_fire: fire(UnitType::Battleship, 30_000),
            blockader: Some((UnitType::Recon, 4_200)),
            shield_unit: Some((UnitType::Infantry, 1_000)),
            ship: Some((UnitType::Lander, 16_500)),
            carrier: Some((UnitType::SupplyTruck, 3_500)),
        }
    }

    const ARTILLERY: Decision = Decision::Buy(Role::Fire, UnitType::Artillery);
    const BATTLESHIP: Decision = Decision::Buy(Role::Fire, UnitType::Battleship);

    #[test]
    fn the_role_with_the_larger_shortage_is_filled_first() {
        let decide = |balance: RoleBalance| balance.decide(20_000, |_| true);
        assert_eq!(
            decide(sample((3, 6), (9, 12))),
            Decision::Buy(Role::Blockade, UnitType::Recon)
        );
        assert_eq!(
            decide(sample((5, 6), (4, 12))),
            Decision::Buy(Role::Shield, UnitType::Infantry)
        );
    }

    #[test]
    fn ships_are_wanted_once_the_enemy_ground_force_does_not_outweigh_the_crossing_one() {
        let mut world = empty_map("map_37");
        let ships = |world: &mut World| balance(world).ships;
        // 対岸の中戦車1両（18000）は、橋を渡れない戦車でも、降ろした部隊を倒す戦力に数える。
        let tank = spawn(&mut world, 2, UnitType::MdTank, 11, 9);
        // 戦艦は、降ろした部隊の戦力に比べない。
        spawn(&mut world, 2, UnitType::Battleship, 9, 1);
        for (x, y) in [(4, 9), (4, 10), (3, 10), (2, 9)] {
            spawn(&mut world, 1, UnitType::Recon, x, y);
        }
        // 渡れない自軍の戦車は数えない。
        spawn(&mut world, 1, UnitType::MdTank, 2, 10);
        let recon = world
            .resource::<UnitRegistry>()
            .get_stats(UnitType::Recon)
            .unwrap()
            .cost;
        let own = 4 * recon;
        assert!(own < 18_000);
        assert_eq!(ships(&mut world), Headcount { need: 0, have: 0 });
        // 残りHPの分だけ数え、同じ戦力になれば2隻要る。
        let set_health = |world: &mut World, health| {
            world
                .get_mut::<crate::components::Health>(tank)
                .unwrap()
                .current = health;
        };
        let equal = own * 100 / 18_000;
        set_health(&mut world, equal + 1);
        assert_eq!(ships(&mut world).need, 0);
        set_health(&mut world, equal);
        assert_eq!(ships(&mut world), Headcount { need: 2, have: 0 });
        spawn(&mut world, 1, UnitType::Lander, 1, 8);
        assert_eq!(ships(&mut world), Headcount { need: 2, have: 1 });
    }

    #[test]
    fn ships_come_after_the_headcounts_and_before_the_fire() {
        let short_of_ships = |blockade, shield| RoleBalance {
            ships: Headcount { need: 2, have: 1 },
            ..sample(blockade, shield)
        };
        let decide = |balance: &RoleBalance, funds| balance.decide(funds, |_| true);
        let ready = short_of_ships((6, 6), (12, 12));
        assert_eq!(
            decide(&ready, 40_000),
            Decision::Buy(Role::Sealift, UnitType::Lander)
        );
        // 2隻目を買えば、残りは火力へ回す。
        assert_eq!(
            decide(&ready.after(Role::Sealift, UnitType::Lander), 40_000),
            BATTLESHIP
        );
        assert_eq!(
            decide(&short_of_ships((5, 6), (12, 12)), 40_000),
            Decision::Buy(Role::Blockade, UnitType::Recon)
        );
    }

    #[test]
    fn funds_are_saved_for_the_preferred_fire_once_the_headcounts_are_met() {
        let filled = sample((6, 6), (12, 12));
        let decide = |funds, port_is_free: bool| {
            filled.decide(funds, |unit_type| {
                port_is_free || unit_type != UnitType::Battleship
            })
        };
        // 砲台なら買える資金でも、より良い戦艦のために貯める。
        assert_eq!(
            decide(25_000, true),
            Decision::Save(Role::Fire, UnitType::Battleship)
        );
        assert_eq!(decide(30_000, true), BATTLESHIP);
        // 港が塞がっていて戦艦を作れない手番は、陸の火力を買う。
        assert_eq!(decide(30_000, false), ARTILLERY);
    }

    #[test]
    fn a_blocked_port_does_not_turn_the_funds_to_guns_without_targets() {
        let mut filled = sample((6, 6), (12, 12));
        filled.land_fire.as_mut().unwrap().extra_shot = 0;
        assert_eq!(
            filled.decide(60_000, |unit_type| unit_type != UnitType::Battleship),
            Decision::Save(Role::Fire, UnitType::Battleship)
        );
    }

    #[test]
    fn a_gun_without_a_carrier_is_given_one_before_more_fire() {
        let bought = sample((6, 6), (12, 12)).after(Role::Fire, UnitType::Artillery);
        assert_eq!(bought.carriers, Headcount { need: 3, have: 2 });
        let decide = |balance: &RoleBalance| balance.decide(60_000, |_| true);
        assert_eq!(
            decide(&bought),
            Decision::Buy(Role::Fire, UnitType::SupplyTruck)
        );
        let carried = bought.after(Role::Fire, UnitType::SupplyTruck);
        assert_eq!(decide(&carried), BATTLESHIP);
    }

    /// 購入の入口が、中立拠点を取り終えてから、前線に近い空き拠点で不足している役割を買う。
    #[test]
    fn purchases_replace_the_ordinary_production_only_after_the_opening() {
        let mut world = empty_map("map_37");
        for player in &mut world.resource_mut::<Players>().0 {
            player.funds = 10_000;
        }
        let none = HashSet::default();
        assert!(next_purchase(&mut world, P1, &none).is_none());
        for (_, mut property) in world
            .query::<(&GridPosition, &mut crate::components::Property)>()
            .iter_mut(&mut world)
        {
            property.owner_id.get_or_insert(PlayerId(2));
        }
        let site = |purchase| match purchase {
            Some(Purchase::Buy(command)) => {
                assert_eq!(command.unit_type, UnitType::Recon);
                (command.target_x, command.target_y)
            }
            _ => panic!("装甲車を買うはず"),
        };
        let first = site(next_purchase(&mut world, P1, &none));
        // もう生産した拠点は使わない。
        let second = site(next_purchase(&mut world, P1, &HashSet::from_iter([first])));
        assert_ne!(first, second);
        // 資金が無ければ、通常の生産にも任せずに買うのを終える。
        for player in &mut world.resource_mut::<Players>().0 {
            player.funds = 0;
        }
        assert!(matches!(
            next_purchase(&mut world, P1, &none),
            Some(Purchase::Finished)
        ));
    }

    #[test]
    fn boards_that_tanks_can_cross_are_left_to_the_ordinary_production() {
        for name in ["map_20", "map_47", "map_49"] {
            assert!(RoleBalance::observe(&mut empty_map(name), P1).is_none());
        }
    }
}
