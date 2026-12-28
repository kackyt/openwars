//! 輸送ヘリの往復の燃料（#121）。
//!
//! 輸送ヘリは空港の外で燃料が尽きると墜落する。積荷を降ろした後に帰れるかを、輸送の途中の
//! 次の2か所で確かめる。
//!
//! 1. 任務へ向かう前（[`SealiftContext::refuel_before_trip`]）: 拾って・運んで・帰る燃料が
//!    足りなければ先に給油する。空港で待つ間に、近くの部隊はその空港で乗り込める。
//! 2. 降ろす直前（[`SealiftContext::choose_drop`]）: 降ろすと帰れなくなるなら、帰れる別の
//!    地点へ降ろすか、積んだまま給油してから降ろす。積荷が目標へ着くのが早い方を選ぶ。
//!
//! 給油へ寄るのは、今手番のうちに着陸できるときだけ。何手番もかかる帰投は途中で空港が
//! 塞がれて間に合わないことが多く、輸送の遅れに見合わない。
use super::*;
use crate::ai::v4::air_return::outlook::ReturnOutlook;
use crate::components::EntityId;

/// 優先順のキーが最大の候補。同点なら先に挙げた候補（積荷の順）。
fn best_option<'a>(options: impl Iterator<Item = &'a DropOption>) -> Option<&'a DropOption> {
    options.reduce(|best, option| if option.key > best.key { option } else { best })
}

/// これから始める輸送。
struct Trip {
    cargo: Vec<Cargo>,
    /// 積荷を載せて飛び立つセル。
    from: Cell,
    /// `from` から飛び立つまでに使う燃料。
    before: u32,
}

impl SealiftContext {
    /// 降車の候補から1つを選ぶ。輸送ヘリでは、降ろした後に帰れることも考える。
    pub(super) fn choose_drop(
        &self,
        transport: &BoardUnit,
        cargo: &[Cargo],
        options: &[DropOption],
        threat: &ThreatMap,
    ) -> Option<AiCommand> {
        let best = best_option(options.iter())?;
        self.drop_and_return(transport, cargo, options, best, threat)
            .or_else(|| Some(best.command()))
    }

    /// 最良の候補 `best` へ降ろすと帰れなくなる輸送ヘリの、代わりの命令。
    /// 降ろしても帰れる・もう帰れない・代わりが無いときは None（`best` へ降ろす）。
    fn drop_and_return(
        &self,
        transport: &BoardUnit,
        cargo: &[Cargo],
        options: &[DropOption],
        best: &DropOption,
        threat: &ThreatMap,
    ) -> Option<AiCommand> {
        // 移動済みで降車を続けるヘリは、停止セルを選び直せない。
        if transport.stats.movement_type != MovementType::Air
            || !self.fresh.contains(&transport.entity)
        {
            return None;
        }
        let outlook = ReturnOutlook::observe(&self.board, transport.entity)?;
        let (stop, cell) = best.cells();
        if outlook.returns_after_drop(stop, cell) {
            return None;
        }
        let (airport, landing) = outlook.landing()?;

        // 同じ陸塊へ同じ価値・同じ安全さで降ろせて、その後も帰れる候補。帰れるかは停止セルで
        // 決まり、降ろした部隊が空港を塞ぐときだけ降車セルにもよる。
        let mut returns: HashMap<(Cell, Option<Cell>), bool> = HashMap::default();
        let alternative = best_option(
            options
                .iter()
                .filter(|option| option.landmass == best.landmass && option.worth() == best.worth())
                .filter(|option| {
                    let (stop, cell) = option.cells();
                    let blocked = self.own_airports.contains(&cell).then_some(cell);
                    *returns
                        .entry((stop, blocked))
                        .or_insert_with(|| outlook.returns_after_drop(stop, cell))
                }),
        );
        // 積荷が目標へ着くまでの遅れ。別の地点なら余分に歩く手番数、給油なら着陸して
        // 飛び直す手番数。
        let walk = |option: &DropOption| {
            let movement = cargo
                .iter()
                .find(|item| item.entity == option.cargo)
                .map_or(1, |item| item.stats.max_movement.max(1));
            option.approach().div_ceil(movement)
        };
        let flight = self
            .board
            .map
            .distance(airport.0, airport.1, stop.0, stop.1)
            .div_ceil(transport.stats.max_movement.max(1))
            .max(1);
        let refuel_delay = landing + flight - 1;
        if let Some(option) = alternative
            && walk(option).saturating_sub(walk(best)) <= refuel_delay
        {
            return Some(option.command());
        }
        (landing == 1)
            .then(|| self.go_to_supply(transport, threat))
            .flatten()
    }

    /// 往復の燃料が足りない輸送ヘリを、任務へ向かう前に空港へ寄らせる。
    pub(super) fn refuel_before_trip(
        &self,
        transport: &BoardUnit,
        stranded: &[&BoardUnit],
        threat: &ThreatMap,
    ) -> Option<AiCommand> {
        if transport.stats.movement_type != MovementType::Air {
            return None;
        }
        let trip = self.next_trip(transport, stranded)?;
        let need = trip.before + self.round_trip_fuel(transport, &trip.cargo, trip.from)?;
        if transport.fuel? >= need {
            return None;
        }
        let (airport, landing) =
            ReturnOutlook::observe(&self.board, transport.entity)?.landing()?;
        // 満タンでも往復できない任務は、給油しても変わらない。
        let after_refuel = self.round_trip_fuel(transport, &trip.cargo, airport)?;
        if landing != 1 || after_refuel > transport.stats.max_fuel {
            return None;
        }
        self.go_to_supply(transport, threat)
    }

    /// 輸送ヘリの次の輸送。積荷があればそれを、空なら最も近い取り残された部隊を運ぶ。
    fn next_trip(&self, transport: &BoardUnit, stranded: &[&BoardUnit]) -> Option<Trip> {
        let current = (transport.position.x, transport.position.y);
        if let Some(cargo) = self.cargo.get(&transport.entity)
            && !cargo.is_empty()
        {
            return Some(Trip {
                cargo: cargo.clone(),
                from: current,
                before: 0,
            });
        }
        let map = &self.board.map;
        let distance_to =
            |unit: &BoardUnit| map.distance(unit.position.x, unit.position.y, current.0, current.1);
        let unit = stranded
            .iter()
            .filter(|unit| {
                transport
                    .stats
                    .loadable_unit_types
                    .contains(&unit.stats.unit_type)
            })
            .min_by_key(|unit| (distance_to(unit), unit.entity.id_bits()))?;
        let cargo = vec![Cargo {
            entity: unit.entity,
            stats: unit.stats.clone(),
            can_drop: true,
            passengers: 0,
        }];
        let distance = distance_to(unit);
        let daily = transport.stats.daily_fuel_consumption;
        // 部隊が今のセルへ乗りに来られるなら動かずに待つ。そうでなければ部隊の居場所まで飛ぶ。
        // どちらも、載せた手番は飛べないので、飛び立つまでに日次消費がある。
        let boards_here =
            distance <= unit.stats.max_movement && self.reachable(unit).contains_key(&current);
        Some(if boards_here {
            Trip {
                cargo,
                from: current,
                before: daily,
            }
        } else {
            let turns = distance
                .div_ceil(transport.stats.max_movement.max(1))
                .max(1);
            Trip {
                cargo,
                from: (unit.position.x, unit.position.y),
                before: distance + daily * turns,
            }
        })
    }

    /// `from` から `cargo` を揚陸地点へ届けて自軍空港へ帰るまでの燃料。
    ///
    /// 揚陸地点は最も少ない燃料で往復できるもの。直線距離と日次消費だけの下限で、
    /// 迂回や空港の占有は見ない（帰る頃の占有は今の占有では決まらない）。
    fn round_trip_fuel(&self, transport: &BoardUnit, cargo: &[Cargo], from: Cell) -> Option<u32> {
        let map = &self.board.map;
        let movement = transport.stats.max_movement.max(1);
        let (_, cells) = self.destination_from(transport, cargo, from)?;
        cells
            .iter()
            .filter_map(|cell| {
                let back = self
                    .own_airports
                    .iter()
                    .map(|airport| map.distance(cell.0, cell.1, airport.0, airport.1))
                    .min()?;
                let out = map.distance(from.0, from.1, cell.0, cell.1);
                // 降ろした手番の終わりにも日次消費がある。着陸した手番には無い。
                let nights =
                    out.div_ceil(movement).max(1) + back.div_ceil(movement).saturating_sub(1);
                Some(out + back + transport.stats.daily_fuel_consumption * nights)
            })
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::v4::maritime::test_support::{load, naval_world, property, spawn};
    use crate::components::Fuel;

    fn decide(world: &mut World) -> (Entity, AiCommand) {
        decide_sealift_action(world, PlayerId(1), &HashSet::default()).expect("命令がある")
    }

    fn heli(world: &mut World, x: usize, y: usize, fuel: u32) -> Entity {
        let heli = spawn(world, 1, UnitType::TransportHelicopter, x, y);
        world.get_mut::<Fuel>(heli).unwrap().current = fuel;
        heli
    }

    fn waits_at(command: &AiCommand, x: usize, y: usize) -> bool {
        matches!(command, AiCommand::Wait { target_pos } if *target_pos == GridPosition { x, y })
    }

    /// 左の自軍の島（空港(1,0)）に取り残された歩兵(3,0)。右の島に中立都市(10,0)。
    fn pickup_world(fuel: u32) -> (World, Entity, Entity) {
        let mut world = naval_world(&["HA...~~~~.C"]);
        property(&mut world, 1, 0, 0);
        property(&mut world, 1, 1, 0);
        property(&mut world, 0, 10, 0);
        let infantry = spawn(&mut world, 1, UnitType::Infantry, 3, 0);
        let heli = heli(&mut world, 2, 0, fuel);
        (world, heli, infantry)
    }

    #[test]
    fn empty_helicopter_refuels_before_a_trip_it_cannot_return_from() {
        // 既存の補給の条件（空港まで1＋予備6）は超えるが、右の島への往復には足りない。
        let (mut world, heli, infantry) = pickup_world(12);
        let (entity, command) = decide(&mut world);
        assert_eq!(entity, heli);
        assert!(waits_at(&command, 1, 0), "空港へ寄る: {command:?}");

        // 空港で行動を終えたヘリに、歩兵は同じ手番のうちに乗れる。
        world.entity_mut(heli).insert((
            GridPosition { x: 1, y: 0 },
            HasMoved(true),
            ActionCompleted(true),
        ));
        let (entity, command) = decide(&mut world);
        assert_eq!(entity, infantry);
        assert!(
            matches!(command, AiCommand::Load { transport_entity, .. } if transport_entity == heli),
            "空港で乗り込む: {command:?}"
        );
    }

    #[test]
    fn empty_helicopter_with_enough_fuel_waits_for_boarding() {
        let (mut world, heli, _) = pickup_world(60);
        let (entity, command) = decide(&mut world);
        assert_eq!(entity, heli);
        assert!(waits_at(&command, 2, 0), "その場で乗船を待つ: {command:?}");
    }

    #[test]
    fn refuel_is_skipped_when_a_full_tank_cannot_make_the_round_trip() {
        // 給油しても足りない任務で空港へ戻り続けると、部隊を運べなくなる。
        let (mut world, heli, _) = pickup_world(12);
        world.get_mut::<UnitStats>(heli).unwrap().max_fuel = 12;
        let (entity, command) = decide(&mut world);
        assert_eq!(entity, heli);
        assert!(!waits_at(&command, 1, 0), "空港へ寄らない: {command:?}");
    }

    /// 自軍空港(0,1)の近くに、歩兵を載せたヘリ(1,1)。右の島の中立都市は(8,1)。
    fn loaded_world(fuel: u32) -> (World, Entity) {
        let mut world = naval_world(&["H.~~~~....", "A.~~~~..C.", "..~~~~...."]);
        property(&mut world, 1, 0, 0);
        property(&mut world, 1, 0, 1);
        property(&mut world, 0, 8, 1);
        let heli = heli(&mut world, 1, 1, fuel);
        load(&mut world, heli, UnitType::Infantry, 1);
        (world, heli)
    }

    #[test]
    fn helicopter_drops_where_it_can_still_return() {
        // 都市の隣(7,1)まで飛ぶと帰りの燃料が足りない。手前へ降ろしても、歩兵が都市へ
        // 着く手番は給油してから降ろすより遅れない。
        let (mut world, heli) = loaded_world(14);
        let (entity, command) = decide(&mut world);
        assert_eq!(entity, heli);
        let AiCommand::Drop {
            transport_target_pos: stop,
            cargo_drop_pos: cell,
            ..
        } = command
        else {
            panic!("手前へ降ろす: {command:?}");
        };
        let board = PlayerBoard::observe(&mut world, PlayerId(1));
        let outlook = ReturnOutlook::observe(&board, heli).unwrap();
        assert!(outlook.returns_after_drop((stop.x, stop.y), (cell.x, cell.y)));
        assert!(cell.x < 8, "都市そのものには届かない: {cell:?}");
    }

    #[test]
    fn helicopter_refuels_with_its_cargo_when_no_landing_site_allows_a_return() {
        // 右の島のどこへ降ろしても帰れないが、空港へは今手番に戻れる。
        let (mut world, heli) = loaded_world(8);
        let (entity, command) = decide(&mut world);
        assert_eq!(entity, heli);
        assert!(waits_at(&command, 0, 1), "積んだまま給油する: {command:?}");
    }

    #[test]
    fn helicopter_that_cannot_return_anyway_still_delivers() {
        // 空港が味方で塞がり、降ろさなくても帰れない。積荷だけは届ける。
        let (mut world, heli) = loaded_world(8);
        spawn(&mut world, 1, UnitType::Fighter, 0, 1);
        let (entity, command) = decide(&mut world);
        assert_eq!(entity, heli);
        assert!(matches!(command, AiCommand::Drop { .. }), "{command:?}");
    }
}
