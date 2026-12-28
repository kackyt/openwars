//! 人間戦の盤面で、後続の攻撃に必要な先行手を実行する診断。
//! 後続の目標と射点はテストデータから与える。先行手は盤面から選ぶ。

use super::{MasterDataRegistry, place_p2_start};
use bevy_ecs::prelude::*;
use engine::ai::pruning::evaluate_attack_exchange;
use engine::ai::{AiCommand, AiVersion, PlayerAiSettings, execute_ai_command};
use engine::collections::HashMap;
use engine::components::*;
use engine::resources::*;
use engine::systems::merge::get_mergable_targets_at;
use engine::systems::movement::{OccupantInfo, calculate_reachable_tiles};

#[derive(Clone, Copy)]
struct FollowUp {
    attacker: Entity,
    firing_tile: GridPosition,
    target: Entity,
    support: Option<Entity>,
}

#[derive(Debug)]
enum Preparation {
    Ready,
    Act(Entity, AiCommand),
    Blocked,
}

type Occupancy = HashMap<(usize, usize), (Entity, OccupantInfo)>;

fn occupancy(world: &mut World) -> Occupancy {
    world
        .query_filtered::<(Entity, &GridPosition, &Faction, &UnitStats), Without<Transporting>>()
        .iter(world)
        .map(|(entity, pos, faction, stats)| {
            (
                (pos.x, pos.y),
                (
                    entity,
                    OccupantInfo {
                        player_id: faction.0,
                        is_transport: stats.max_cargo > 0,
                        unit_type: stats.unit_type,
                        loadable_types: Vec::new(),
                        free_slots: 0,
                    },
                ),
            )
        })
        .collect()
}

fn available(world: &World, entity: Entity) -> bool {
    world.get::<Health>(entity).is_some_and(|hp| hp.current > 0)
        && !world.get::<HasMoved>(entity).is_some_and(|moved| moved.0)
        && !world
            .get::<ActionCompleted>(entity)
            .is_some_and(|done| done.0)
}

fn reachable(world: &World, board: &Occupancy, entity: Entity, dest: GridPosition) -> bool {
    let stats = world.get::<UnitStats>(entity).unwrap();
    let pos = world.get::<GridPosition>(entity).unwrap();
    let fuel = world.get::<Fuel>(entity).unwrap().current;
    let player = world.get::<Faction>(entity).unwrap().0;
    let occupied = board
        .iter()
        .map(|(pos, (_, info))| (*pos, info.clone()))
        .collect();
    calculate_reachable_tiles(
        world.resource::<Map>(),
        &occupied,
        (pos.x, pos.y),
        stats.movement_type,
        stats.max_movement,
        fuel,
        player,
        stats.unit_type,
        world.resource::<MasterDataRegistry>(),
    )
    .contains(&(dest.x, dest.y))
}

fn damage(world: &World, actor: Entity, from: GridPosition, target: Entity) -> u32 {
    if !available(world, actor) {
        return 0;
    }
    evaluate_attack_exchange(world, actor, target, from, world.resource::<DamageChart>())
        .map_or(0, |exchange| exchange.expected_damage)
}

/// この射点と支援役で、対象を倒せる見込みがあるか。
fn can_finish(world: &World, board: &Occupancy, plan: FollowUp) -> bool {
    let tile = plan.firing_tile;
    let Some(target) = world.get::<GridPosition>(plan.target) else {
        return false;
    };
    if world
        .resource::<Map>()
        .distance(tile.x, tile.y, target.x, target.y)
        != 1
        || board
            .get(&(tile.x, tile.y))
            .is_some_and(|(entity, _)| *entity != plan.attacker)
        || !reachable(world, board, plan.attacker, tile)
    {
        return false;
    }
    let direct = damage(world, plan.attacker, tile, plan.target);
    let support = plan.support.map_or(0, |gun| {
        damage(
            world,
            gun,
            *world.get::<GridPosition>(gun).unwrap(),
            plan.target,
        )
    });
    direct > 0 && direct + support >= world.get::<Health>(plan.target).unwrap().current
}

/// 障害を1体除いた場合だけ射点が使えるなら、その障害を解消する現在の合法手を選ぶ。
fn prepare(world: &mut World, plan: FollowUp) -> Preparation {
    let board = occupancy(world);
    if can_finish(world, &board, plan) {
        return Preparation::Ready;
    }
    let side = world.get::<Faction>(plan.attacker).unwrap().0;
    let mut blockers = board
        .iter()
        .filter_map(|(&pos, &(entity, _))| {
            (entity != plan.attacker && entity != plan.target && Some(entity) != plan.support)
                .then_some((pos, entity))
        })
        .collect::<Vec<_>>();
    blockers.sort_unstable_by_key(|(pos, _)| *pos);

    for (pos, blocker) in blockers {
        let mut opened = board.clone();
        opened.remove(&pos);
        if !can_finish(world, &opened, plan) {
            continue;
        }
        if world.get::<Faction>(blocker).unwrap().0 != side {
            // 支援役は本来の攻撃に残す。先行射撃は、その1発で倒せる見込みがある場合に限る。
            let hp = world.get::<Health>(blocker).unwrap().current;
            let shot = board
                .iter()
                .filter_map(|(&(x, y), (entity, info))| {
                    if info.player_id != side
                        || *entity == plan.attacker
                        || Some(*entity) == plan.support
                        || world.get::<UnitStats>(*entity)?.min_range <= 1
                    {
                        return None;
                    }
                    let from = GridPosition { x, y };
                    (damage(world, *entity, from, blocker) >= hp).then_some((from, *entity))
                })
                .min_by_key(|(from, _)| (from.y, from.x));
            if let Some((from, gun)) = shot {
                return Preparation::Act(
                    gun,
                    AiCommand::Attack {
                        target_pos: from,
                        target_entity: blocker,
                    },
                );
            }
        } else if available(world, blocker) {
            // 合流先の行動も消費するため、後続の攻撃役と支援役は合流先から外す。
            let source_hp = world.get::<Health>(blocker).unwrap().current;
            let destination = board
                .iter()
                .filter_map(|(&(x, y), (entity, info))| {
                    if info.player_id != side
                        || *entity == blocker
                        || *entity == plan.attacker
                        || Some(*entity) == plan.support
                    {
                        return None;
                    }
                    let target_hp = world.get::<Health>(*entity)?;
                    let to = GridPosition { x, y };
                    (source_hp + target_hp.current <= target_hp.max
                        && reachable(world, &board, blocker, to))
                    .then_some((target_hp.current, to, *entity))
                })
                .collect::<Vec<_>>();
            let mut destination = destination;
            destination.sort_unstable_by_key(|(hp, pos, _)| (std::cmp::Reverse(*hp), pos.y, pos.x));
            for (_, to, receiver) in destination {
                if get_mergable_targets_at(world, blocker, to).contains(&receiver) {
                    return Preparation::Act(
                        blocker,
                        AiCommand::Merge {
                            target_pos: to,
                            target_entity: receiver,
                        },
                    );
                }
            }
        }
    }
    Preparation::Blocked
}

fn human_board(turn: u32, seed: u64) -> (World, Schedule) {
    let path = std::env::var("PROBE_LOG").expect("PROBE_LOG");
    let log: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let result = &log["results"][0];
    let md = MasterDataRegistry::load().unwrap();
    let (mut world, schedule) = engine::setup::initialize_world_from_master_data_with_topology(
        &md,
        "map_42",
        GridTopology::Hex,
    )
    .unwrap();
    let mut settings = PlayerAiSettings::default();
    settings.set_version(PlayerId(1), AiVersion::V200);
    settings.set_version(PlayerId(2), AiVersion::V4);
    world.insert_resource(settings);
    world.insert_resource(GameRng::new(seed));
    assert!(place_p2_start(
        &mut world,
        &md,
        result["strategic_history"].as_array().unwrap(),
        result["metrics"].as_array().unwrap(),
        turn,
        &mut std::collections::HashMap::new(),
    ));
    (world, schedule)
}

fn at(world: &mut World, x: usize, y: usize) -> Entity {
    occupancy(world)[&(x, y)].0
}

fn issue(world: &mut World, schedule: &mut Schedule, actor: Entity, command: AiCommand) {
    execute_ai_command(world, actor, command);
    schedule.run(world);
}

fn attack(
    world: &mut World,
    schedule: &mut Schedule,
    actor: Entity,
    to: GridPosition,
    target: Entity,
) {
    issue(
        world,
        schedule,
        actor,
        AiCommand::Attack {
            target_pos: to,
            target_entity: target,
        },
    );
}

/// 基準比較で重自走砲の標的が分かれた直前まで、連携攻撃版の6手を再現する。
fn replay_t12_prefix(world: &mut World, schedule: &mut Schedule, blocker: Entity) {
    let chip = at(world, 5, 5);
    let second = at(world, 4, 6);
    let second_target = at(world, 3, 8);
    let line = at(world, 2, 6);
    let capturer = at(world, 1, 9);
    let first_rocket = at(world, 8, 5);
    let first_rocket_target = at(world, 8, 7);
    let second_rocket = at(world, 9, 5);
    let second_rocket_target = at(world, 8, 8);
    attack(world, schedule, chip, GridPosition { x: 4, y: 7 }, blocker);
    attack(
        world,
        schedule,
        second,
        GridPosition { x: 2, y: 7 },
        second_target,
    );
    issue(
        world,
        schedule,
        line,
        AiCommand::Wait {
            target_pos: GridPosition { x: 1, y: 7 },
        },
    );
    issue(
        world,
        schedule,
        capturer,
        AiCommand::Capture {
            target_pos: GridPosition { x: 1, y: 9 },
        },
    );
    attack(
        world,
        schedule,
        first_rocket,
        GridPosition { x: 8, y: 5 },
        first_rocket_target,
    );
    attack(
        world,
        schedule,
        second_rocket,
        GridPosition { x: 9, y: 5 },
        second_rocket_target,
    );
}

#[test]
#[ignore = "PROBE_LOG と V4 の試験スイッチを指定"]
fn v4_chooses_a_follow_up_after_the_t12_prefix() {
    let (mut world, mut schedule) = human_board(12, 1);
    let blocker = at(&mut world, 5, 8);
    let target = at(&mut world, 6, 9);
    replay_t12_prefix(&mut world, &mut schedule, blocker);
    for _ in 0..3 {
        let action = engine::ai::execute_ai_turn(&mut world, PlayerId(2)).unwrap();
        schedule.run(&mut world);
        println!("{action}");
    }
    assert!(world.get::<Health>(blocker).is_none());
    assert!(world.get::<Health>(target).is_none());
}

#[test]
#[ignore = "PROBE_LOG と V4 の試験スイッチを指定"]
fn v4_chooses_an_open_firing_tile_in_t9() {
    let (mut world, mut schedule) = human_board(9, 1);
    let target = at(&mut world, 8, 8);
    let (actions, _) = super::run_p2_turn(&mut world, &mut schedule);
    assert!(world.get::<Health>(target).is_none());
    assert!(actions.iter().any(|action| {
        action["actor"]
            .as_array()
            .unwrap()
            .iter()
            .any(|unit| unit["from"] == serde_json::json!([8, 7]))
            && action["hit"]
                .as_array()
                .unwrap()
                .iter()
                .any(|hit| hit["pos"] == serde_json::json!([8, 8]) && hit["hp"][1] == 0)
    }));
}

#[test]
#[ignore = "人間ログの P2 開始盤面を PROBE_LOG に指定"]
fn t12_clearing_fire_unlocks_the_anti_air_attack() {
    let mut kills = 0;
    for seed in 1..=12 {
        let (mut world, mut schedule) = human_board(12, seed);
        let blocker = at(&mut world, 5, 8);
        let scout = at(&mut world, 5, 3);
        let gun = at(&mut world, 7, 5);
        let target = at(&mut world, 6, 9);
        let tile = GridPosition { x: 6, y: 8 };
        let plan = FollowUp {
            attacker: scout,
            firing_tile: tile,
            target,
            support: Some(gun),
        };

        // 先に削っても障害は残り、同じ先行射撃が必要になる。
        let Preparation::Act(_, AiCommand::Attack { target_entity, .. }) =
            prepare(&mut world, plan)
        else {
            panic!("削る前から進路を塞ぐ敵がいる");
        };
        assert_eq!(target_entity, blocker);
        replay_t12_prefix(&mut world, &mut schedule, blocker);
        assert!(world.get::<Health>(blocker).unwrap().current < 68);
        if seed == 1 {
            assert_eq!(world.get::<Health>(blocker).unwrap().current, 15);
            assert_eq!(world.get::<Health>(target).unwrap().current, 100);
        }
        let Preparation::Act(rocket, command @ AiCommand::Attack { target_entity, .. }) =
            prepare(&mut world, plan)
        else {
            panic!("削った後も先行射撃が必要")
        };
        assert_eq!(target_entity, blocker);
        issue(&mut world, &mut schedule, rocket, command);
        assert!(world.get::<Health>(blocker).is_none(), "seed {seed}");
        assert!(matches!(prepare(&mut world, plan), Preparation::Ready));

        // 開通しても後続が移動力を失った場合、成立しない手を予約しない。
        let fuel = world.get::<Fuel>(scout).unwrap().current;
        world.get_mut::<Fuel>(scout).unwrap().current = 0;
        assert!(matches!(prepare(&mut world, plan), Preparation::Blocked));
        world.get_mut::<Fuel>(scout).unwrap().current = fuel;

        let gun_pos = *world.get::<GridPosition>(gun).unwrap();
        attack(&mut world, &mut schedule, gun, gun_pos, target);
        let hp_after_support = world.get::<Health>(target).unwrap().current;
        let finish_estimate = damage(&world, scout, tile, target);
        attack(&mut world, &mut schedule, scout, tile, target);
        assert_eq!(world.get::<GridPosition>(scout), Some(&tile), "seed {seed}");
        if let Some(health) = world.get::<Health>(target) {
            assert!(health.current < hp_after_support);
            println!(
                "T12 seed {seed}: 支援後HP{hp_after_support}、装甲車の期待{finish_estimate}、撃破できず残りHP{}",
                health.current
            );
        } else {
            kills += 1;
        }
    }
    assert!(kills > 0, "この射点から撃破まで成立する例がある");
    println!("T12: 進路解放と連携射撃 12/12、撃破 {kills}/12");
}

#[test]
#[ignore = "人間ログの P2 開始盤面を PROBE_LOG に指定"]
fn t9_merge_unlocks_the_infantry_finisher() {
    let mut finished_with_merge = 0;
    let mut finished_with_rocket = 0;
    for seed in 1..=12 {
        let (mut world, mut schedule) = human_board(9, seed);
        let blocker = at(&mut world, 7, 7);
        let infantry = at(&mut world, 6, 6);
        let receiver = at(&mut world, 6, 7);
        let rocket = at(&mut world, 8, 5);
        let target = at(&mut world, 8, 8);
        let tile = GridPosition { x: 7, y: 7 };
        let plan = FollowUp {
            attacker: infantry,
            firing_tile: tile,
            target,
            support: None,
        };

        // 射点を空けるだけでは倒せないうちは、合流をこの撃破の先行手にしない。
        assert!(matches!(prepare(&mut world, plan), Preparation::Blocked));
        // 基準プローブの1手目を再現してから同じロケットを撃つ。
        let missiles = at(&mut world, 2, 5);
        let helicopter = at(&mut world, 0, 7);
        attack(
            &mut world,
            &mut schedule,
            missiles,
            GridPosition { x: 2, y: 5 },
            helicopter,
        );
        attack(
            &mut world,
            &mut schedule,
            rocket,
            GridPosition { x: 8, y: 5 },
            target,
        );
        if world.get::<Health>(target).is_none() {
            // 砲撃で決着した場合、この撃破のために合流する必要はなくなる。
            assert_ne!(seed, 1, "人間との比較に使った seed 1 では敵が残る");
            assert!(matches!(prepare(&mut world, plan), Preparation::Blocked));
            assert!(available(&world, blocker));
            finished_with_rocket += 1;
            continue;
        }
        let preparation = prepare(&mut world, plan);
        let Preparation::Act(source, command @ AiCommand::Merge { target_entity, .. }) =
            preparation
        else {
            panic!(
                "seed {seed}: 射点を開ければ歩兵が仕上げられる: {preparation:?}, HP={:?}",
                world.get::<Health>(target)
            )
        };
        assert_eq!((source, target_entity), (blocker, receiver));
        issue(&mut world, &mut schedule, source, command);
        assert!(world.get::<Health>(blocker).is_none());
        assert!(matches!(prepare(&mut world, plan), Preparation::Ready));
        attack(&mut world, &mut schedule, infantry, tile, target);
        assert_eq!(
            world.get::<GridPosition>(infantry),
            Some(&tile),
            "seed {seed}"
        );
        assert!(world.get::<Health>(target).is_none(), "seed {seed}");
        finished_with_merge += 1;
    }
    println!("T9: 合流後の撃破 {finished_with_merge} / ロケットだけで撃破 {finished_with_rocket}");
}
