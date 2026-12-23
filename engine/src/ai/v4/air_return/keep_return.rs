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
//!
//! 早めの帰投（[`EarlyReturn`]、検証中・既定では無効）を有効にすると、輸送ヘリ以外の航空機と、
//! 通常の戦術が出した命令も確かめる。
use super::assessment::assess;
use super::*;
use crate::ai::command::AiCommand;
use crate::ai::v4::maritime::threat::ThreatMap;
use crate::components::{ActionCompleted, GridPosition, PlayerId, UnitStats};
use crate::resources::DamageChart;
use bevy_ecs::prelude::*;

/// 輸送ヘリ以外の航空機も帰し、余裕のあるうちに引き返す規則（#121、検証中）。
///
/// 既定では無効。`OPENWARS_RETURN_MARGIN` を指定したときだけ有効になる。勝ちや敵の兵力への
/// 効果をまだ確かめ終えていないため、比較の対局でだけ使う。
#[derive(Resource, Debug, Clone, Copy)]
struct EarlyReturn {
    /// 命令の後に、あと何手番待っても帰れる余裕を残すか。0なら、帰れなくなる命令だけを止める。
    margin: u32,
    /// 攻撃の扱い。0＝止めない、1＝帰れなくなる攻撃を止める、2＝余裕が `margin` を切る攻撃も止める。
    attack: u32,
    /// 余裕の少ない機体を先に降ろすか。
    order: bool,
}

/// 早めの帰投の設定。盤面に設定があればそれを、無ければ環境変数を使う。無効なら `None`。
fn early_return(world: &World) -> Option<EarlyReturn> {
    static FROM_ENV: std::sync::OnceLock<Option<EarlyReturn>> = std::sync::OnceLock::new();
    world.get_resource::<EarlyReturn>().copied().or_else(|| {
        *FROM_ENV.get_or_init(|| {
            let read = |name: &str| std::env::var(name).ok()?.parse::<u32>().ok();
            Some(EarlyReturn {
                margin: read("OPENWARS_RETURN_MARGIN")?,
                attack: read("OPENWARS_RETURN_ATTACK").unwrap_or(0),
                order: read("OPENWARS_RETURN_ORDER") == Some(1),
            })
        })
    })
}

/// 残す余裕（手番）。無効なら0。
fn spare_turns(world: &World) -> u32 {
    early_return(world).map_or(0, |rule| rule.margin)
}

/// 余裕の少ない機体を先に降ろすか。
fn urgent_first(world: &World) -> bool {
    early_return(world).is_some_and(|rule| rule.order)
}

/// 自軍空港の上の味方が退くと見なした盤面。
fn cleared<'a>(view: &ReturnBoard<'a>) -> ReturnBoard<'a> {
    let mut open = view.clone();
    for property in &view.board.properties {
        let cell = (property.position.x, property.position.y);
        if property.terrain == Terrain::Airport
            && property.owner == Some(view.board.player)
            && open
                .occupied
                .get(&cell)
                .is_some_and(|unit| unit.player_id == view.board.player)
        {
            open.occupied.remove(&cell);
            open.sites.push((cell, None));
        }
    }
    open
}

/// あと何手番待っても自軍空港へ帰れるか。空港の上は制限なし、もう帰れなければ `None`。
fn slack(open: &ReturnBoard, flight: Flight) -> Option<u32> {
    estimate(open, flight)
        .ok()
        .map(|landing| landing.wait.unwrap_or(u32::MAX))
}

/// `flight` で手番を終えると、余裕が `margin` 手番を切るか。
fn runs_short(board: &PlayerBoard, flight: Flight, margin: u32) -> bool {
    margin > 0
        && ReturnBoard::new(board, flight.id)
            .is_some_and(|view| slack(&cleared(&view), flight).is_none_or(|turns| turns < margin))
}

/// 着陸しようとしている機体より余裕が少なく、この手番にその空港にしか降りられない味方がいるか。
fn blocks_urgent_landing(world: &World, board: &PlayerBoard, lander: Flight, site: Cell) -> bool {
    let idle = |flight: Flight| Flight {
        spent: true,
        ..flight
    };
    let Some(own) =
        ReturnBoard::new(board, lander.id).and_then(|view| slack(&cleared(&view), idle(lander)))
    else {
        // 待つと帰れなくなるので、譲らない。
        return false;
    };
    shadow::aircraft(board).any(|other| {
        if other == lander.id
            || world
                .get::<ActionCompleted>(other)
                .is_none_or(|done| done.0)
        {
            return false;
        }
        let Some(view) = ReturnBoard::new(board, other) else {
            return false;
        };
        let Some(flight) = shadow::current(&view) else {
            return false;
        };
        // 今すぐ降りないと余裕が足りなくなる機体だけを優先する。
        let turns = slack(&cleared(&view), idle(flight));
        if turns.is_some_and(|turns| turns >= spare_turns(world).max(1) || turns >= own) {
            return false;
        }
        let moves = view.moves(flight.pos, flight.fuel);
        let mut landings = view
            .sites
            .iter()
            .filter(|(cell, _)| moves.contains_key(cell))
            .map(|(cell, _)| *cell);
        landings.next() == Some(site) && landings.next().is_none()
    })
}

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

/// 命令の無いまま手番を終えると帰れなくなる航空機を保留に加える（[`release`] が帰す）。
///
/// 通常の戦術では、燃料の規則が空港へ近づくマスだけを残し、作戦の規則が目標から遠ざかる
/// マスを外すので、空港が目標と反対側にある機体は選べる行動が無くなり、その場で燃料が尽きる。
/// 輸送ヘリは輸送の判断が扱う。
pub(crate) fn hold_idle(world: &mut World, player: PlayerId, turn: u32) {
    let Some(rule) = early_return(world) else {
        return;
    };
    let board = PlayerBoard::observe(world, player);
    let aircraft: Vec<Entity> = shadow::aircraft(&board).collect();
    for entity in aircraft {
        if world
            .get::<ActionCompleted>(entity)
            .is_none_or(|done| done.0)
            || world
                .get::<UnitStats>(entity)
                .is_none_or(|stats| stats.unit_type == UnitType::TransportHelicopter)
            || held(world, player, turn).contains(&entity)
        {
            continue;
        }
        let Some(position) = world.get::<GridPosition>(entity).copied() else {
            continue;
        };
        let stay = AiCommand::Wait {
            target_pos: position,
        };
        let Some(plan) = assess(world, &board, entity, &stay) else {
            continue;
        };
        if !plan.before.spent
            && matches!(plan.now, Ok(_) | Err(Failure::Occupied))
            && (matches!(
                plan.next,
                Err(Failure::NoRouteWithinFuel | Failure::CrashAtUpdate)
            ) || runs_short(&board, plan.after, rule.margin))
        {
            hold(world, player, turn, entity);
        }
    }
}

/// 通常の戦術が選んだ命令を、出す前に確かめる。早めの帰投が無効なら、そのまま出す。
pub(crate) fn review_tactics(
    world: &mut World,
    player: PlayerId,
    turn: u32,
    entity: Entity,
    command: AiCommand,
) -> Review {
    if early_return(world).is_none() {
        return Review::Issue(command);
    }
    review(world, player, turn, entity, command)
}

/// 選ばれた命令が帰投を失わせないかを確かめる。
pub(crate) fn review(
    world: &mut World,
    player: PlayerId,
    turn: u32,
    entity: Entity,
    command: AiCommand,
) -> Review {
    let rule = early_return(world);
    let attack = rule.map_or(0, |rule| rule.attack);
    // 輸送ヘリは移動と降車、ほかの航空機は（早めの帰投が有効なら）移動と攻撃を確かめる。
    let checked = match world.get::<UnitStats>(entity) {
        Some(stats) if stats.unit_type == UnitType::TransportHelicopter => {
            matches!(command, AiCommand::Wait { .. } | AiCommand::Drop { .. })
        }
        Some(stats) if rule.is_some() && stats.movement_type == MovementType::Air => {
            matches!(command, AiCommand::Wait { .. })
                || (attack > 0 && matches!(command, AiCommand::Attack { .. }))
        }
        _ => false,
    };
    if !checked {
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
    // 早めに帰すのは輸送ヘリ以外。輸送ヘリは今までどおり、帰れなくなる命令だけを止める。
    let margin = match &command {
        _ if world
            .get::<UnitStats>(entity)
            .is_some_and(|stats| stats.unit_type == UnitType::TransportHelicopter) =>
        {
            0
        }
        AiCommand::Attack { .. } if attack < 2 => 0,
        _ => spare_turns(world),
    };
    let short = !loses_return
        && plan.now != Err(Failure::NoRouteWithinFuel)
        && runs_short(&board, plan.after, margin);
    if urgent_first(world)
        && !plan.before.spent
        && let AiCommand::Wait { target_pos } = &command
        && let site = (target_pos.x, target_pos.y)
        && site != plan.before.pos
        && plan
            .next
            .as_ref()
            .is_ok_and(|landing| landing.turns == 0 && landing.pos == site)
        && blocks_urgent_landing(world, &board, plan.before, site)
    {
        // もっと急ぐ機体に空港を譲り、手番の最後にもう一度見る。
        hold(world, player, turn, entity);
        return Review::Hold;
    }
    if plan.before.spent || !(loses_return || short) {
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
        let next = if urgent_first(world) {
            most_urgent(world, player, turn)
        } else {
            0
        };
        let entity = world.resource_mut::<HeldHelicopters>().units.remove(next);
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

/// 保留した機体のうち、余裕が最も少ないものの位置。
fn most_urgent(world: &mut World, player: PlayerId, turn: u32) -> usize {
    let board = PlayerBoard::observe(world, player);
    held(world, player, turn)
        .iter()
        .enumerate()
        .min_by_key(|(index, entity)| {
            let turns = ReturnBoard::new(&board, **entity).and_then(|view| {
                let flight = shadow::current(&view)?;
                slack(
                    &cleared(&view),
                    Flight {
                        spent: true,
                        ..flight
                    },
                )
            });
            // 待つと帰れなくなる機体（None）を最も急ぐものとする。
            (turns, *index)
        })
        .map_or(0, |(index, _)| index)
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
    // 早めに帰す版では、塞がった空港の近くまで寄って待つ。
    let open = (spare_turns(world) > 0 && refuge == Refuge::BlockedAirport).then(|| cleared(&view));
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
                (Ok(_) | Err(Failure::Occupied), Refuge::BlockedAirport) => match &open {
                    Some(open) => estimate(open, after).ok()?.turns,
                    None => 0,
                },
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

    const EARLY: EarlyReturn = EarlyReturn {
        margin: 2,
        attack: 0,
        order: true,
    };

    /// 空いた空港(1,0)から離れた戦闘ヘリ。1手番に6マス動き、待つたびに燃料を消費する。
    fn copter_world(x: usize, fuel: u32) -> (World, Entity) {
        let mut world = naval_world(&[".A.................."]);
        property(&mut world, 1, 1, 0);
        let copter = spawn(&mut world, 1, UnitType::Bcopters, x, 0);
        world.get_mut::<Fuel>(copter).unwrap().current = fuel;
        (world, copter)
    }

    #[test]
    fn early_return_is_off_by_default() {
        let (mut world, copter) = copter_world(4, 5);
        let verdict = review_tactics(&mut world, P, TURN, copter, wait(7, 0));
        assert!(matches!(verdict, Review::Issue(ref c) if cell(c) == (7, 0)));
        hold_idle(&mut world, P, TURN);
        assert!(
            held(&world, P, TURN).is_empty(),
            "命令の無い機体も動かさない"
        );
    }

    #[test]
    fn early_return_turns_back_while_fuel_remains() {
        // 敵から離れる向きの移動でも、あと2手番待てる余裕が残るならそのまま出す。
        let (mut world, copter) = copter_world(4, 40);
        world.insert_resource(EARLY);
        let verdict = review_tactics(&mut world, P, TURN, copter, wait(7, 0));
        assert!(matches!(verdict, Review::Issue(ref c) if cell(c) == (7, 0)));
        // 帰れるが余裕の無い移動は、空港への着陸に替える。
        world.get_mut::<Fuel>(copter).unwrap().current = 12;
        let verdict = review_tactics(&mut world, P, TURN, copter, wait(7, 0));
        assert!(
            matches!(verdict, Review::Issue(ref c) if cell(c) == (1, 0)),
            "{verdict:?}"
        );
    }

    #[test]
    fn early_return_sends_home_an_aircraft_without_orders() {
        let (mut world, copter) = copter_world(4, 4);
        world.insert_resource(EARLY);
        hold_idle(&mut world, P, TURN);
        let (entity, command) = release(&mut world, P, TURN).unwrap();
        assert_eq!((entity, cell(&command)), (copter, (1, 0)));
    }

    #[test]
    fn early_return_stops_attacks_only_when_asked() {
        for (attack, stopped) in [(0, false), (1, true), (2, true)] {
            let (mut world, copter) = copter_world(4, 5);
            let enemy = spawn(&mut world, 2, UnitType::Infantry, 8, 0);
            world.insert_resource(EarlyReturn { attack, ..EARLY });
            let order = AiCommand::Attack {
                target_pos: GridPosition { x: 7, y: 0 },
                target_entity: enemy,
            };
            let verdict = review_tactics(&mut world, P, TURN, copter, order);
            let kept = matches!(verdict, Review::Issue(AiCommand::Attack { .. }));
            assert_eq!(kept, !stopped, "attack={attack}: {verdict:?}");
        }
    }

    #[test]
    fn early_return_lands_the_most_urgent_aircraft_first() {
        let (mut world, roomy) = copter_world(5, 14);
        let urgent = spawn(&mut world, 1, UnitType::Bcopters, 4, 0);
        world.get_mut::<Fuel>(urgent).unwrap().current = 5;
        world.insert_resource(EARLY);
        // 空港が1つなら、余裕のある機体の着陸は後に回す。
        let verdict = review_tactics(&mut world, P, TURN, roomy, wait(1, 0));
        assert!(matches!(verdict, Review::Hold), "{verdict:?}");
        hold_idle(&mut world, P, TURN);
        let (entity, command) = release(&mut world, P, TURN).unwrap();
        assert_eq!((entity, cell(&command)), (urgent, (1, 0)));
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
