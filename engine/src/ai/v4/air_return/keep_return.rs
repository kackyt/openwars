//! #121: 帰れる輸送ヘリを、帰れなくする命令から守る。
//!
//! 輸送の判断（[`crate::ai::v4::maritime::decide_sealift_action`]）が出した移動・降車のうち、
//! 実行すると自軍空港へ帰れなくなるものだけを差し替える。
//!
//! - 空いている空港へ帰れる: 帰れる状態を保つセルへ動く（着陸を含む）。
//! - 届く空港が味方で塞がっている: 命令を保留し、手番の最後にもう一度見る。味方が出ていけば
//!   着陸し、まだ塞がっていれば届く所で待つ。輸送の判断は他の部隊より先に行うので、すぐに
//!   決めると、後から出ていく味方の空港を使えない。
//!
//! もう帰れない機体は、積荷を届ける・部隊を運ぶ仕事を続けさせる。
use super::assessment::assess;
use super::*;
use crate::ai::command::AiCommand;
use crate::ai::v4::maritime::threat::ThreatMap;
use crate::components::{ActionCompleted, GridPosition, PlayerId, UnitStats};
use crate::resources::DamageChart;
use bevy_ecs::prelude::*;

/// 輸送の判断が出した命令の扱い。
#[derive(Debug)]
pub(crate) enum Review {
    /// この命令を出す（元の命令か、帰れる状態を保つ移動）。
    Issue(AiCommand),
    /// 近くの空港が空くのを、手番の最後まで待つ（[`release`] が命令を出す）。
    Hold,
}

/// 手番の最後まで命令を保留している輸送ヘリ（保留した順）。その手番の間だけ有効。
#[derive(Resource)]
struct HeldHelicopters {
    player: PlayerId,
    turn: u32,
    units: Vec<Entity>,
}

/// この手番に保留している輸送ヘリ。ほかの判断で動かさず、部隊も乗せない。
pub(crate) fn held(world: &World, player: PlayerId, turn: u32) -> &[Entity] {
    world
        .get_resource::<HeldHelicopters>()
        .filter(|held| held.player == player && held.turn == turn)
        .map_or(&[], |held| &held.units)
}

/// 手番の最後まで保留する。前の手番や相手の記録は捨てる。
pub(crate) fn hold(world: &mut World, player: PlayerId, turn: u32, entity: Entity) {
    let mut units = held(world, player, turn).to_vec();
    units.push(entity);
    world.insert_resource(HeldHelicopters {
        player,
        turn,
        units,
    });
}

/// 輸送の判断が選んだ命令を、出す前に確かめる。
pub(crate) fn review(
    world: &mut World,
    player: PlayerId,
    turn: u32,
    entity: Entity,
    command: AiCommand,
) -> Review {
    if !matches!(command, AiCommand::Wait { .. } | AiCommand::Drop { .. })
        || world
            .get::<UnitStats>(entity)
            .is_none_or(|stats| stats.unit_type != UnitType::TransportHelicopter)
    {
        return Review::Issue(command);
    }
    let board = PlayerBoard::observe(world, player);
    let Some(plan) = assess(world, &board, entity, &command) else {
        return Review::Issue(command);
    };
    let loses_return = matches!(
        plan.next,
        Err(Failure::NoRouteWithinFuel | Failure::CrashAtUpdate)
    );
    if plan.before.spent || !loses_return {
        return Review::Issue(command);
    }
    match plan.now {
        Ok(_) => Review::Issue(
            refuge(world, &board, entity, Refuge::OpenAirport).map_or(command, move_to),
        ),
        Err(Failure::Occupied) => {
            hold(world, player, turn, entity);
            Review::Hold
        }
        Err(_) => Review::Issue(command),
    }
}

/// 手番の最後に、保留した輸送ヘリを1機ずつ着陸させるか、帰れる所で待たせる。
pub(crate) fn release(
    world: &mut World,
    player: PlayerId,
    turn: u32,
) -> Option<(Entity, AiCommand)> {
    while !held(world, player, turn).is_empty() {
        let entity = world.resource_mut::<HeldHelicopters>().units.remove(0);
        // 保留している間に失われた・行動を終えた機体は飛ばす。
        if world
            .get::<ActionCompleted>(entity)
            .is_none_or(|done| done.0)
        {
            continue;
        }
        let board = PlayerBoard::observe(world, player);
        let Some(view) = ReturnBoard::new(&board, entity) else {
            continue;
        };
        let Some(flight) = shadow::current(&view) else {
            continue;
        };
        let cell = match estimate(&view, flight) {
            Ok(landing) if landing.turns <= 1 => Some(landing.pos),
            Ok(_) => refuge(world, &board, entity, Refuge::OpenAirport),
            Err(_) => refuge(world, &board, entity, Refuge::BlockedAirport),
        };
        return Some((entity, move_to(cell.unwrap_or(flight.pos))));
    }
    None
}

fn move_to((x, y): Cell) -> AiCommand {
    AiCommand::Wait {
        target_pos: GridPosition { x, y },
    }
}

/// どの空港へ帰れる状態を保つか。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Refuge {
    /// 空いている空港。早く着ける方がよい。
    OpenAirport,
    /// 味方が退けば降りられる空港。
    BlockedAirport,
}

/// 移動して手番を終えても帰れるセル。
///
/// 次の優先順で選ぶ: 次の敵手番に撃墜されない → 早く着陸できる → 被弾が少ない → 燃料を
/// 使わない。待つ間に味方の占領や補給を妨げないよう、降りる空港のほかは物件の上を避ける。
fn refuge(world: &World, board: &PlayerBoard, entity: Entity, refuge: Refuge) -> Option<Cell> {
    let view = ReturnBoard::new(board, entity)?;
    let flight = shadow::current(&view)?;
    let occupancy = board.occupancy();
    let chart = world.get_resource::<DamageChart>()?;
    let threat = ThreatMap::new(board, chart, &occupancy, board.player);
    let hp = view.plane.health.unwrap_or(100).max(1);
    let is_property = |cell: Cell| {
        board
            .properties
            .iter()
            .any(|property| (property.position.x, property.position.y) == cell)
    };
    let can_stop = |cell: Cell| {
        cell == flight.pos
            || (!occupancy.contains_key(&cell)
                && (view.sites.iter().any(|(site, _)| *site == cell) || !is_property(cell)))
    };
    view.moves(flight.pos, flight.fuel)
        .into_iter()
        .filter(|(cell, _)| can_stop(*cell))
        .filter_map(|(cell, (_, cost))| {
            let after = Flight {
                pos: cell,
                fuel: flight.fuel - cost,
                spent: true,
                ..flight
            };
            let turns = match (estimate(&view, after), refuge) {
                (Ok(landing), Refuge::OpenAirport) => landing.turns,
                (Ok(_) | Err(Failure::Occupied), Refuge::BlockedAirport) => 0,
                _ => return None,
            };
            let damage = threat.damage_hp(view.plane, cell);
            Some((damage >= hp, turns, damage, cost, cell))
        })
        .min()
        .map(|(.., cell)| cell)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::v4::maritime::test_support::{load, naval_world, property, spawn};
    use crate::components::{Fuel, HasMoved};

    const P: PlayerId = PlayerId(1);
    const TURN: u32 = 9;

    fn wait(x: usize, y: usize) -> AiCommand {
        AiCommand::Wait {
            target_pos: GridPosition { x, y },
        }
    }

    fn cell(command: &AiCommand) -> Cell {
        match command {
            AiCommand::Wait { target_pos } => (target_pos.x, target_pos.y),
            other => panic!("移動のはず: {other:?}"),
        }
    }

    /// 近くの空港(1,0)に味方の戦闘機、2マス離れた(3,0)に残燃料8のヘリ。空いている空港(15,0)は
    /// 12マス先で燃料が届かない。戻り値は（盤面, ヘリ, 戦闘機）。
    fn blocked_world() -> (World, Entity, Entity) {
        let mut world = naval_world(&[".A.............A"]);
        property(&mut world, 1, 1, 0);
        property(&mut world, 1, 15, 0);
        let fighter = spawn(&mut world, 1, UnitType::Fighter, 1, 0);
        let heli = heli(&mut world, 3, 0, 8);
        (world, heli, fighter)
    }

    fn heli(world: &mut World, x: usize, y: usize, fuel: u32) -> Entity {
        let heli = spawn(world, 1, UnitType::TransportHelicopter, x, y);
        world.get_mut::<Fuel>(heli).unwrap().current = fuel;
        heli
    }

    #[test]
    fn helicopter_waits_for_a_blocked_airport_instead_of_flying_out_of_fuel() {
        let (mut world, heli, fighter) = blocked_world();
        let verdict = review(&mut world, P, TURN, heli, wait(10, 0));
        assert!(matches!(verdict, Review::Hold), "{verdict:?}");
        assert_eq!(held(&world, P, TURN), [heli]);

        // 味方が任務で出ていけば、同じ手番のうちに着陸する。
        world
            .entity_mut(fighter)
            .insert(GridPosition { x: 6, y: 0 });
        let (entity, command) = release(&mut world, P, TURN).unwrap();
        assert_eq!((entity, cell(&command)), (heli, (1, 0)));
        assert!(release(&mut world, P, TURN).is_none(), "1回だけ出す");
    }

    #[test]
    fn helicopter_stays_within_reach_while_the_airport_is_blocked() {
        let (mut world, heli, _) = blocked_world();
        review(&mut world, P, TURN, heli, wait(10, 0));
        let (entity, command) = release(&mut world, P, TURN).unwrap();
        assert_eq!(entity, heli);
        let (x, _) = cell(&command);
        // 残燃料8から移動と日次消費2を引いても、空港(1,0)へ戻れる。
        assert!(x != 1 && 8 - x.abs_diff(3) - 2 >= x.abs_diff(1), "({x},0)");
    }

    #[test]
    fn helicopter_takes_a_route_its_fuel_allows() {
        // 空いた空港(10,0)まで10マス。残燃料12では、1マスの寄り道で帰れなくなる。
        let mut world = naval_world(&["..........A", "..........."]);
        property(&mut world, 1, 10, 0);
        let heli = heli(&mut world, 0, 0, 12);
        let Review::Issue(command) = review(&mut world, P, TURN, heli, wait(0, 1)) else {
            panic!("空港は空いているので待たない");
        };
        let map = world.resource::<crate::resources::Map>();
        let (x, y) = cell(&command);
        let left = map.distance(x, y, 10, 0);
        assert!(left <= 7, "次の手番に着陸できる所まで進む: ({x},{y})");
        assert!(12 - map.distance(0, 0, x, y) - 2 >= left, "燃料が足りる");
    }

    #[test]
    fn helicopter_does_not_drop_where_it_can_never_return() {
        let drop = |cargo| AiCommand::Drop {
            transport_target_pos: GridPosition { x: 9, y: 0 },
            cargo_drop_pos: GridPosition { x: 10, y: 0 },
            cargo_entity: cargo,
        };
        // 塞がった空港しか届かないなら、積んだまま待つ。
        let (mut world, blocked, fighter) = blocked_world();
        let cargo = load(&mut world, blocked, UnitType::Infantry, 1);
        assert!(matches!(
            review(&mut world, P, TURN, blocked, drop(cargo)),
            Review::Hold
        ));
        // 空いているなら、積んだまま戻る。
        let (mut free, heli, fighter_there) = blocked_world();
        assert_eq!(fighter, fighter_there);
        free.despawn(fighter_there);
        let cargo = load(&mut free, heli, UnitType::Infantry, 1);
        let Review::Issue(command) = review(&mut free, P, TURN, heli, drop(cargo)) else {
            panic!("空いた空港へ戻る");
        };
        assert_eq!(cell(&command), (1, 0));
    }

    #[test]
    fn orders_that_do_not_cost_the_return_are_kept() {
        let kept = |world: &mut World, entity, x| match review(world, P, TURN, entity, wait(x, 0)) {
            Review::Issue(command) => cell(&command) == (x, 0),
            Review::Hold => false,
        };
        // 近くへ動くだけなら、まだ戻れる。
        let (mut world, heli, _) = blocked_world();
        assert!(kept(&mut world, heli, 4));
        // もう帰れない機体は、任務を続ける。
        world.get_mut::<Fuel>(heli).unwrap().current = 1;
        assert!(kept(&mut world, heli, 4));
        // 移動済みで命令を選び直せない。
        let (mut world, heli, _) = blocked_world();
        world.get_mut::<HasMoved>(heli).unwrap().0 = true;
        assert!(kept(&mut world, heli, 10));
        // 輸送ヘリ以外は対象にしない。
        let (mut world, _, _) = blocked_world();
        let copter = spawn(&mut world, 1, UnitType::Bcopters, 4, 0);
        world.get_mut::<Fuel>(copter).unwrap().current = 6;
        assert!(kept(&mut world, copter, 9));
        assert!(held(&world, P, TURN).is_empty());
    }

    #[test]
    fn hold_lasts_only_for_the_turn() {
        let (mut world, heli, _) = blocked_world();
        review(&mut world, P, TURN, heli, wait(10, 0));
        assert_eq!(held(&world, P, TURN).len(), 1);
        assert!(held(&world, P, TURN + 1).is_empty());
        assert!(held(&world, PlayerId(2), TURN).is_empty());
        assert!(release(&mut world, P, TURN + 1).is_none());
    }
}
