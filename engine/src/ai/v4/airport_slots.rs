//! 本拠の空港の生産枠。
//!
//! 首都同士が海で隔てられた盤面では、陸路で敵へ届く部隊が無く、戦力になる購入は航空機と艦船に
//! 限られる。空港1つで買える航空機は1手番に1機なので、資金が余ると、収入ではなく空港の数が
//! 生産の上限になる（map_18 は港が無く、本拠の空港2つだけが上限を決める）。この局面では、
//!
//! - 本拠の空港に自軍機が居座ると、その手番の航空機を1機買えない。修理や乗船待ちには使わない
//!   （[`scarce`]）。燃料切れは墜落につながるので、給油には使ってよい。
//! - 費用に見合う安い機体で枠を使うと、資金が余ったまま戦力が増えない。1機の強さで機種を選ぶ
//!   （[`strengthen_purchases`]）。
//!
//! 小規模マップの戦術が、枠の足りない手番に自軍の生産施設を修理先から外すのと同じ考え方である。

use crate::ai::comparison::{Choice, Key, Rivals, Subject};
use crate::ai::context::board::PlayerBoard;
use crate::ai::decision_record::note_purchase;
use crate::ai::v4::maritime::theater::MaritimeTheater;
use crate::ai::v4::*;
use crate::components::EntityId;

/// 資金に対して枠の足りない、生産できる自軍の空港。足りていれば空。
///
/// 生産できる空港と港のすべてで最も高い部隊を買っても資金が足りるとき、生産の上限は資金ではなく
/// 枠にある。工場は数えない（海で隔てられた盤面では、工場の部隊は運べる数しか買えない）。
pub(crate) fn scarce(world: &mut World, player: PlayerId) -> HashSet<GridPosition> {
    // 盤面の観測は重いので、空港1つ分の資金も無ければ観測しない。
    let Some(budget) = SlotBudget::observe(world, player) else {
        return HashSet::default();
    };
    budget.scarce_airports(&PlayerBoard::observe(world, player))
}

/// [`scarce`] と同じ判定を、呼び出し側が観測済みの盤面で行う。
pub(crate) fn scarce_on(world: &World, board: &PlayerBoard) -> HashSet<GridPosition> {
    SlotBudget::observe(world, board.player)
        .map(|budget| budget.scarce_airports(board))
        .unwrap_or_default()
}

/// 枠が足りるかを判定する、資金と枠1つ分の価格。
struct SlotBudget {
    funds: u32,
    /// 最も高い航空機と艦船の価格。
    aircraft: u32,
    ship: u32,
}

impl SlotBudget {
    /// 空港1つ分の資金も無ければ、枠は足りているので None。
    fn observe(world: &World, player: PlayerId) -> Option<Self> {
        let players = world.get_resource::<Players>()?;
        let funds = players
            .0
            .iter()
            .find(|candidate| candidate.id == player)?
            .funds;
        let units = world.get_resource::<UnitRegistry>()?;
        let dearest = |movement: MovementType| {
            units
                .0
                .values()
                .filter(|stats| stats.movement_type == movement)
                .map(|stats| stats.cost)
                .max()
        };
        let aircraft = dearest(MovementType::Air).filter(|price| *price > 0)?;
        (funds >= aircraft).then(|| Self {
            funds,
            aircraft,
            ship: dearest(MovementType::Ship).unwrap_or(0),
        })
    }

    fn scarce_airports(&self, board: &PlayerBoard) -> HashSet<GridPosition> {
        let mut airports = HashSet::default();
        let mut capacity = 0_u32;
        for property in &board.properties {
            let price = match property.terrain {
                Terrain::Airport => self.aircraft,
                Terrain::Port => self.ship,
                _ => continue,
            };
            if property.owner != Some(board.player) || !board.is_producing(property) {
                continue;
            }
            capacity = capacity.saturating_add(price);
            if property.terrain == Terrain::Airport {
                airports.insert(property.position);
            }
        }
        if airports.is_empty()
            || self.funds < capacity
            || !MaritimeTheater::observe(board, board.player).capitals_separated_by_sea
        {
            return HashSet::default();
        }
        airports
    }
}

/// 枠の足りない空港 `scarce` で買う戦闘機体を、1機あたりの戦力が最も大きい機種へ替える。
///
/// 計画は費用に見合う機種を選ぶので、資金が余っていても安い機体で枠を使う。費用が増える分、空港の
/// 購入を先に出し、資金を超える残りの購入は取り下げる。
pub(in crate::ai::v4) fn strengthen_purchases(
    scan: &BoardScan,
    scarce: &HashSet<GridPosition>,
    planned: &mut Vec<PlannedProduction>,
    trace: &mut ProductionPlanTrace,
) {
    let takes_slot = |purchase: &PlannedProduction| {
        matches!(purchase.role, SlotKind::Combat | SlotKind::Intercept)
            && scarce.contains(&facility_of(purchase))
    };
    if !planned.iter().any(takes_slot) {
        return;
    }
    // それぞれの中では計画の順を保つ。
    planned.sort_by_key(|purchase| !takes_slot(purchase));
    let mut targets = RemainingTargets::new(scan);
    let mut funds = scan.funds;
    planned.retain_mut(|purchase| {
        if takes_slot(purchase) {
            if let Some((unit_type, cost)) = targets.stronger_aircraft(purchase, funds) {
                replace_unit(purchase, unit_type, cost, trace);
            }
            targets.engage(purchase);
        }
        let affordable = purchase.cost <= funds;
        if affordable {
            funds -= purchase.cost;
        }
        affordable
    });
}

fn facility_of(purchase: &PlannedProduction) -> GridPosition {
    GridPosition {
        x: purchase.command.target_x,
        y: purchase.command.target_y,
    }
}

/// 購入の兵種を替える。元の計画の工程とは別の部隊になるので、工程との対応は外す。
fn replace_unit(
    purchase: &mut PlannedProduction,
    new_type: UnitType,
    new_cost: u32,
    trace: &mut ProductionPlanTrace,
) {
    let site = facility_of(purchase);
    purchase.command.unit_type = new_type;
    purchase.cost = new_cost;
    purchase.purpose = PurchasePurpose::OperationSlot;
    if let Some(deployment) = &mut purchase.deployment {
        deployment.plan_step = None;
    }
    // 診断の記録を、実際に出す購入とそろえる。
    for step in &mut trace.steps {
        if let ProductionDecision::Produced {
            unit_type,
            cost,
            facility,
        }
        | ProductionDecision::ProducedImmediateReinforcement {
            unit_type,
            cost,
            facility,
        } = &mut step.decision
            && *facility == site
        {
            *unit_type = new_type;
            *cost = new_cost;
        }
    }
}

/// この手番に買う機体が狙う敵の、残りのHP。同じ敵へ重ねて買わないように差し引いていく。
struct RemainingTargets<'a> {
    scan: &'a BoardScan,
    hp: HashMap<Entity, u32>,
}

/// 1機の1発。
#[derive(Clone, Copy)]
struct Shot {
    /// 標的の残りHPまでの損害価値（与ダメージ×生産費）。
    value: u64,
    /// 残りHPで頭打ちにしない損害価値。傷んだ敵をどの機体でも倒せて `value` が並ぶときに、
    /// 強い機体を選ぶ。資金は余っているので、安く済ませる必要は無い。
    power: u64,
    enemy: Entity,
    damage: u32,
}

impl<'a> RemainingTargets<'a> {
    fn new(scan: &'a BoardScan) -> Self {
        let hp = scan
            .enemy_units
            .iter()
            .filter_map(|unit| Some((unit.entity?, unit.hp)))
            .collect();
        Self { scan, hp }
    }

    /// 購入の狙う敵のうち、まだ倒しきる見込みの無いもの。
    ///
    /// 1体も居なければ、盤面の敵全体を相手にする。予測した増援に備える購入は、狙う敵が盤面に
    /// 居ない。先に買う機体で狙う敵を倒しきれる場合も、残りの敵に使える機体を買う。
    fn targets_of(&self, purchase: &PlannedProduction) -> Vec<(Entity, &'a UnitSnapshot)> {
        let standing: Vec<_> = self
            .scan
            .enemy_units
            .iter()
            .filter_map(|unit| Some((unit.entity?, unit)))
            .filter(|(entity, _)| self.hp.get(entity).is_some_and(|hp| *hp > 0))
            .collect();
        let aimed: Vec<_> = standing
            .iter()
            .filter(|(entity, _)| {
                purchase
                    .deployment
                    .as_ref()
                    .is_some_and(|deployment| deployment.priority_enemies.contains(entity))
            })
            .copied()
            .collect();
        if aimed.is_empty() { standing } else { aimed }
    }

    /// `attacker` が `targets` へ与える、最も価値の大きい1発。
    ///
    /// 1機が1手番に撃てるのは1体なので、複数の敵への損害は足し合わせない。足すと、どの敵にも
    /// 中程度に効く安い機体が、敵を確実に減らせる機体より良く見える。
    fn best_shot(&self, targets: &[(Entity, &UnitSnapshot)], attacker: UnitType) -> Option<Shot> {
        targets
            .iter()
            .filter_map(|(entity, target)| {
                let full = best_damage(&self.scan.damage_chart, attacker, target.stats.unit_type);
                let damage = full.min(*self.hp.get(entity)?);
                let price = u64::from(target.stats.cost);
                (damage > 0).then(|| Shot {
                    value: u64::from(damage) * price,
                    power: u64::from(full) * price,
                    enemy: *entity,
                    damage,
                })
            })
            // 強さが並ぶ標的は、先に作られた部隊を選ぶ。
            .max_by_key(|shot| {
                let older_first = std::cmp::Reverse(shot.enemy.id_bits());
                (shot.value, shot.power, older_first, shot.damage)
            })
    }

    /// 計画の機種より強い1発を撃てる、`funds` 以内の機種。無ければ None。
    fn stronger_aircraft(
        &self,
        purchase: &PlannedProduction,
        funds: u32,
    ) -> Option<(UnitType, u32)> {
        let targets = self.targets_of(purchase);
        let strength = |unit_type| {
            self.best_shot(&targets, unit_type)
                .map(|shot| (shot.value, shot.power))
        };
        let planned = strength(purchase.command.unit_type);
        let candidates: Vec<_> = self
            .scan
            .available_types
            .iter()
            .filter(|(unit_type, stats)| {
                stats.movement_type == MovementType::Air
                    && stats.max_cargo == 0
                    && stats.cost <= funds
                    && self.scan.can_produce(Terrain::Airport, *unit_type)
            })
            .map(|(unit_type, stats)| (strength(*unit_type), stats.cost, *unit_type))
            .collect();
        let &(_, cost, unit_type) = candidates
            .iter()
            .filter(|(strength, ..)| *strength > planned)
            .max_by_key(|(strength, cost, _)| (*strength, std::cmp::Reverse(*cost)))?;
        note_purchase(|| {
            let site = facility_of(purchase);
            let mut rivals = Rivals::begin();
            for &(strength, cost, candidate) in &candidates {
                // 損害価値は、与ダメージ（%）×生産費なので、金額にそろえる
                let (value, power) = strength.unwrap_or_default();
                rivals.offer(|| {
                    let keys = vec![
                        Key::higher("1 発で与える損害", value as f64 / 100.0),
                        Key::higher("敵の残り HP を考えない損害", power as f64 / 100.0),
                        Key::lower("費用", cost),
                    ];
                    Choice::new(Subject::Purchase(site, candidate), keys)
                });
            }
            rivals.purchase(site, unit_type, "兵種の一覧の順に選びます", None)
        });
        Some((unit_type, cost))
    }

    /// 買う機体の最も価値の大きい1発分を、標的の残りHPから差し引く。
    fn engage(&mut self, purchase: &PlannedProduction) {
        let targets = self.targets_of(purchase);
        if let Some(shot) = self.best_shot(&targets, purchase.command.unit_type)
            && let Some(hp) = self.hp.get_mut(&shot.enemy)
        {
            *hp = hp.saturating_sub(shot.damage);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::v4::maritime::test_support::{empty_map, set_funds, spawn, take_property};

    const P1: PlayerId = PlayerId(1);
    /// map_18 のプレイヤー1の、首都の生産範囲にある空港。
    const HOME: [GridPosition; 2] = [GridPosition { x: 6, y: 2 }, GridPosition { x: 6, y: 3 }];
    /// 同じく、首都の生産範囲にある工場。
    const FACTORY: GridPosition = GridPosition { x: 4, y: 3 };

    #[test]
    fn home_airports_are_scarce_once_funds_fill_every_slot() {
        let mut world = empty_map("map_18");
        // 中央の島の空港は、所有していても生産圏の外なので枠に数えない。
        take_property(&mut world, 1, (8, 9));
        // 最も高い航空機は重戦闘機（26,000）。空港2つで52,000。
        let board = PlayerBoard::observe(&mut world, P1);
        set_funds(&mut world, P1, 51_999);
        assert!(scarce(&mut world, P1).is_empty());
        assert!(scarce_on(&world, &board).is_empty());
        set_funds(&mut world, P1, 52_000);
        assert_eq!(scarce(&mut world, P1), HashSet::from_iter(HOME));
        assert_eq!(scarce_on(&world, &board), HashSet::from_iter(HOME));
    }

    #[test]
    fn airports_are_not_scarce_where_ground_units_can_reach_the_enemy() {
        // 陸続きの盤面では、余った資金を工場の地上部隊へ回せる。
        let mut world = empty_map("map_6");
        set_funds(&mut world, P1, 99_999);
        assert!(scarce(&mut world, P1).is_empty());
    }

    #[test]
    fn bundled_maps_whose_airports_can_become_scarce() {
        // 資金の上限（99,999）でも空港と港の枠を埋めきれない盤面は、対象にならない。
        let affected: Vec<String> = (1..=56)
            .map(|number| format!("map_{number}"))
            .filter(|name| {
                let mut world = empty_map(name);
                [P1, PlayerId(2)].into_iter().any(|player| {
                    set_funds(&mut world, player, 99_999);
                    !scarce(&mut world, player).is_empty()
                })
            })
            .collect();
        assert_eq!(
            affected,
            ["map_3", "map_9", "map_18", "map_46", "map_53", "map_55"]
        );
    }

    /// 計画の狙う敵。
    #[derive(Clone, Copy, PartialEq)]
    enum Aim {
        /// 盤面に居る敵。
        OnBoard,
        /// これから来ると予測した増援。盤面に居ないので、購入の記録には残らない。
        Predicted,
    }

    const TANK_AND_BOMBER: [(UnitType, u32); 2] =
        [(UnitType::MdTank, 100), (UnitType::Bomber, 100)];

    /// 敵（兵種とHP）が居る map_18 で、本拠の空港2つに戦闘ヘリ、工場に対空ミサイルを買う計画。
    /// 機種を強化した後の購入（兵種と施設）を返す。
    fn strengthened(
        funds: u32,
        scarce: &HashSet<GridPosition>,
        foes: &[(UnitType, u32)],
        aim: Aim,
    ) -> Vec<(UnitType, GridPosition)> {
        let mut world = empty_map("map_18");
        set_funds(&mut world, P1, funds);
        let mut enemies = Vec::new();
        for (index, (unit_type, hp)) in foes.iter().enumerate() {
            let enemy = spawn(&mut world, 2, *unit_type, 8 + index, 8);
            world.get_mut::<Health>(enemy).unwrap().current = *hp;
            enemies.push(enemy);
        }
        if aim == Aim::Predicted {
            enemies.clear();
        }
        let prepared = strategy_pipeline::prepare_production_scan(&mut world, P1);
        let queries = board_scan::BoardScanQueries::prepare(&mut world);
        let policy = ProductionPolicy::Standard;
        let scan = BoardScan::collect(&world, P1, prepared.as_ref(), &queries, policy).unwrap();
        let purchase = |unit_type, cost, site: GridPosition| PlannedProduction {
            command: ProduceUnitCommand {
                player_id: P1,
                target_x: site.x,
                target_y: site.y,
                unit_type,
            },
            role: SlotKind::Combat,
            cost,
            purpose: PurchasePurpose::OperationSlot,
            deployment: Some(PlannedDeployment {
                anchor: site,
                staging_anchor: site,
                posture: deployment::DeploymentPosture::Execute,
                slot_kind: SlotKind::Combat,
                priority_enemies: enemies.clone(),
                threat_horizon: 1,
                forecast: deployment::DeploymentForecast::default(),
                plan_step: None,
                operation_binding: None,
            }),
            capture_intent: None,
        };
        let mut planned = vec![
            purchase(UnitType::Missiles, 12_000, FACTORY),
            purchase(UnitType::Bcopters, 7_500, HOME[0]),
            purchase(UnitType::Bcopters, 7_500, HOME[1]),
        ];
        let mut trace = ProductionPlanTrace::new(P1, scan.funds, scan.free_facilities.len());
        strengthen_purchases(&scan, scarce, &mut planned, &mut trace);
        planned
            .iter()
            .map(|purchase| (purchase.command.unit_type, facility_of(purchase)))
            .collect()
    }

    #[test]
    fn scarce_slots_buy_the_strongest_aircraft_against_different_enemies() {
        // 爆撃機(22,000)へは重戦闘機が87、中戦車(18,000)へは爆撃機が86を与える。
        assert_eq!(
            strengthened(
                60_000,
                &HashSet::from_iter(HOME),
                &TANK_AND_BOMBER,
                Aim::OnBoard
            ),
            [
                (UnitType::HeavyFighter, HOME[0]),
                (UnitType::Bomber, HOME[1]),
                (UnitType::Missiles, FACTORY),
            ]
        );
    }

    /// 空港の枠が足りずに替えた機種は、替えたときに比べた機種を示す。
    #[test]
    fn a_strengthened_purchase_compares_the_aircraft() {
        use crate::ai::comparison::{Subject, Verdict};
        let (bought, record) = crate::ai::decision_record::capture(|| {
            strengthened(
                60_000,
                &HashSet::from_iter(HOME),
                &TANK_AND_BOMBER,
                Aim::OnBoard,
            )
        });
        let subjects: Vec<_> = record
            .purchases
            .iter()
            .map(|comparison| comparison.first.subject.clone())
            .collect();
        // 替えなかった工場の購入は、この段では記録しない
        let replaced: Vec<_> = bought[..2]
            .iter()
            .map(|&(unit_type, site)| Subject::Purchase(site, unit_type))
            .collect();
        assert_eq!(subjects, replaced);
        for comparison in &record.purchases {
            assert!(!comparison.others.is_empty());
            assert!(matches!(comparison.verdict(), Verdict::Key { .. }));
        }
    }

    #[test]
    fn purchases_against_predicted_reinforcements_are_strengthened_too() {
        // 狙う敵が盤面に居なくても、盤面の敵全体を相手に選ぶ。
        assert_eq!(
            strengthened(
                60_000,
                &HashSet::from_iter(HOME),
                &TANK_AND_BOMBER,
                Aim::Predicted
            ),
            [
                (UnitType::HeavyFighter, HOME[0]),
                (UnitType::Bomber, HOME[1]),
                (UnitType::Missiles, FACTORY),
            ]
        );
    }

    #[test]
    fn stronger_aircraft_wins_when_any_would_finish_the_enemy() {
        // 残りHP14の軽歩兵は戦闘ヘリ（65）でも爆撃機（77）でも倒せる。同点なら強い方を買う。
        let wounded = [(UnitType::Infantry, 14), (UnitType::Infantry, 14)];
        assert_eq!(
            strengthened(60_000, &HashSet::from_iter(HOME), &wounded, Aim::OnBoard),
            [
                (UnitType::Bomber, HOME[0]),
                (UnitType::Bomber, HOME[1]),
                (UnitType::Missiles, FACTORY),
            ]
        );
    }

    #[test]
    fn purchases_beyond_the_funds_are_dropped_after_the_airports() {
        assert_eq!(
            strengthened(
                52_000,
                &HashSet::from_iter(HOME),
                &TANK_AND_BOMBER,
                Aim::OnBoard
            ),
            [
                (UnitType::HeavyFighter, HOME[0]),
                (UnitType::Bomber, HOME[1]),
            ]
        );
    }

    #[test]
    fn plan_is_kept_while_funds_are_the_limit() {
        assert_eq!(
            strengthened(60_000, &HashSet::default(), &TANK_AND_BOMBER, Aim::OnBoard),
            [
                (UnitType::Missiles, FACTORY),
                (UnitType::Bcopters, HOME[0]),
                (UnitType::Bcopters, HOME[1]),
            ]
        );
    }
}
