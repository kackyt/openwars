//! 歩兵と装甲車だけが渡れる隘路（map_37 の橋）を、戦艦が支援することを実マップで検証する（#130）。
//!
//! map_37 は左右の島が橋 (7,11) だけで結ばれ、橋の両端は山 (5,11)(6,10) と (9,11)(9,10) に
//! 塞がれている。戦車も砲台も渡れないので、対岸の敵は手前から撃って減らすしかない。
use super::force_balance::{BATTLESHIPS_PER_PORT, LandingForceBalance};
use super::front::NarrowFront;
use super::landmass::label_landmasses;
use super::test_support::spawn;
use super::theater::MaritimeTheater;
use super::{decide_naval_action, has_foot_pass};
use crate::ai::context::board::PlayerBoard;
use crate::ai::engine::AiCommand;
use crate::collections::HashSet;
use crate::components::{GridPosition, PlayerId, UnitStats};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{GridTopology, UnitType};
use bevy_ecs::prelude::*;

const P1: PlayerId = PlayerId(1);
/// 敵の首都。ここの砲台（射程3〜6）は橋の出口 (8,11) を撃てる。
const ENEMY_CAPITAL: (usize, usize) = (11, 8);

/// 初期部隊を除いた実マップの World。
pub(super) fn empty_map(name: &str) -> World {
    let data = MasterDataRegistry::load().unwrap();
    let (mut world, _) = crate::setup::initialize_world_from_master_data_with_topology(
        &data,
        name,
        GridTopology::Hex,
    )
    .unwrap();
    let initial = world
        .query_filtered::<Entity, With<UnitStats>>()
        .iter(&world)
        .collect::<Vec<_>>();
    for unit in initial {
        world.despawn(unit);
    }
    world
}

fn distance(a: GridPosition, b: (usize, usize)) -> u32 {
    GridTopology::Hex.distance((a.x, a.y), b)
}

/// 移動して待機する戦艦の行き先。
fn station(world: &mut World) -> GridPosition {
    match decide_naval_action(world, P1, &HashSet::default()) {
        Some((_, AiCommand::Wait { target_pos })) => target_pos,
        other => panic!("撃てる敵が居ないので持ち場へ移るはず: {other:?}"),
    }
}

#[test]
fn only_a_short_pass_closed_to_tanks_is_a_foot_pass() {
    let mut world = empty_map("map_37");
    for player in [P1, PlayerId(2)] {
        let board = PlayerBoard::observe(&mut world, player);
        let front = NarrowFront::observe_foot_pass(&board, player).unwrap();
        let mut corridor: Vec<_> = front.corridor.into_iter().collect();
        corridor.sort_unstable();
        assert_eq!(corridor, [(6, 11), (7, 11), (8, 11)]);
        // 歩兵が陸路で攻め込めるので、陸塊は分けない（揚陸作戦へ回さない）。
        let land = label_landmasses(&board);
        assert_eq!(
            land.at(GridPosition { x: 4, y: 8 }),
            land.at(GridPosition { x: 11, y: 8 })
        );
        assert!(NarrowFront::observe_split(&board, player, &land).is_none());
        // 敵が艦船を持たなくても、橋の支援に戦艦を使う。
        assert!(MaritimeTheater::observe(&board, player).naval_combat_is_useful());
    }
    // 戦車の陸路でつながる盤面は対象外（map_49 は戦車の隘路、map_20・map_47 は広い陸路）。
    for name in ["map_20", "map_47", "map_49"] {
        assert!(!has_foot_pass(&mut empty_map(name), P1), "{name}");
    }
}

#[test]
fn battleship_goes_for_the_gun_that_covers_the_bridge_exit() {
    let mut world = empty_map("map_37");
    spawn(&mut world, 1, UnitType::Battleship, 1, 8);
    spawn(
        &mut world,
        2,
        UnitType::Artillery,
        ENEMY_CAPITAL.0,
        ENEMY_CAPITAL.1,
    );
    // 出口のすぐ外を塞ぐ歩兵。砲台を残したまま歩兵だけを撃っても、渡った部隊が撃たれ続ける。
    spawn(&mut world, 2, UnitType::Infantry, 9, 11);
    // 何手番かかけて着く持ち場が、砲台を撃てる所になる。
    let mut at = GridPosition { x: 1, y: 8 };
    for _ in 0..6 {
        if (2..=6).contains(&distance(at, ENEMY_CAPITAL)) {
            return;
        }
        let next = station(&mut world);
        assert_ne!(next, at, "砲台を撃てる所へ着くまで進み続けるはず");
        let ship = world
            .query::<(Entity, &UnitStats)>()
            .iter(&world)
            .find(|(_, stats)| stats.unit_type == UnitType::Battleship)
            .map(|(ship, _)| ship)
            .unwrap();
        *world.get_mut::<GridPosition>(ship).unwrap() = next;
        at = next;
        if let Some((_, AiCommand::Attack { .. })) =
            decide_naval_action(&mut world, P1, &HashSet::default())
        {
            break;
        }
    }
    assert!(
        (2..=6).contains(&distance(at, ENEMY_CAPITAL)),
        "橋の出口を射程に収める砲台を撃てる所へ着くはず: {at:?}"
    );
}

#[test]
fn battleships_for_the_bridge_are_bought_past_the_landing_cap_until_they_outpace_the_enemy() {
    let mut world = empty_map("map_37");
    // 揚陸作戦での上限（港1つにつき4隻）まで戦艦を持ち、対岸には敵が集まっている。
    for x in 0..BATTLESHIPS_PER_PORT {
        spawn(&mut world, 1, UnitType::Battleship, x, 0);
    }
    for (x, y) in [
        ENEMY_CAPITAL,
        (12, 8),
        (10, 9),
        (11, 9),
        (10, 10),
        (10, 11),
        (11, 10),
    ] {
        spawn(&mut world, 2, UnitType::Artillery, x, y);
    }
    let balance = |world: &mut World| {
        let board = PlayerBoard::observe(world, P1);
        let front = NarrowFront::observe_foot_pass(&board, P1).unwrap();
        LandingForceBalance::observe_foot_pass(world, &board, &front, P1)
    };
    let short = balance(&mut world);
    assert!(short.battleship_limit as usize > BATTLESHIPS_PER_PORT);
    assert!(short.battleship_needed(), "{short:?}");
    // 敵が減り、敵の補充を上回って削れるようになれば買い足さない。
    let enemies = world
        .query::<(Entity, &UnitStats)>()
        .iter(&world)
        .filter(|(_, stats)| stats.unit_type == UnitType::Artillery)
        .map(|(enemy, _)| enemy)
        .collect::<Vec<_>>();
    for enemy in &enemies[1..] {
        world.despawn(*enemy);
    }
    for x in 0..BATTLESHIPS_PER_PORT {
        spawn(&mut world, 1, UnitType::Battleship, x, 1);
    }
    let enough = balance(&mut world);
    assert!(!enough.battleship_needed(), "{enough:?}");
}
