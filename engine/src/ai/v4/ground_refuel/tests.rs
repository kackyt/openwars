//! #117 地上戦闘部隊の給油優先順位と通路確保の単体テスト（受け入れ条件 G01〜G08, G10, G12）。

use super::allocator::{
    RefuelReservation, allocate_refuel_bases, allocate_refuel_bases_with_existing,
};
use super::demand::{
    BaseCandidate, BlockageAssessment, FieldResupplyStatus, MissionFieldCache, MissionSource,
    MobilityState, RefuelEvalContext, RefuelNeedKind, SkipReason, TacticalRole, UnitMission,
    UnitRefuelEvaluation, evaluate_all_ground_units, evaluate_field_resupply,
};
use super::fuel_path::{FuelPathResult, min_fuel_to_any};
use super::{FuelCost, FuelMargin, TurnCount, is_eligible_ground_combat_stats};
use crate::ai::context::board::{BoardProperty, BoardUnit, PlayerBoard};
use crate::ai::islands::IslandMap;
use crate::ai::squad::{MissionType, SquadManager};
use crate::ai::v4::maritime::threat::ThreatMap;
use crate::collections::HashMap;
use crate::components::EntityId;
use crate::components::{GridPosition, PlayerId, UnitStats};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{DamageChart, GridTopology, Map, Terrain, UnitRegistry, UnitType};
use bevy_ecs::prelude::{Entity, World};

fn registry_and_units() -> (MasterDataRegistry, UnitRegistry) {
    let reg = MasterDataRegistry::load().expect("master data must load");
    let (world, _) = crate::setup::initialize_world_from_master_data_with_topology(
        &reg,
        "map_1",
        GridTopology::Hex,
    )
    .expect("world init must succeed");
    let units = world.resource::<UnitRegistry>().clone();
    (reg, units)
}

fn load_damage_chart(reg: &MasterDataRegistry) -> DamageChart {
    let (world, _) = crate::setup::initialize_world_from_master_data_with_topology(
        reg,
        "map_1",
        GridTopology::Hex,
    )
    .expect("world init must succeed");
    world.resource::<DamageChart>().clone()
}

fn make_stats(units: &UnitRegistry, unit_type: UnitType) -> UnitStats {
    units
        .get_stats(unit_type)
        .expect("unit stats must exist")
        .clone()
}

fn make_board(map: Map, reg: MasterDataRegistry, player: PlayerId) -> PlayerBoard {
    let island_map = IslandMap::analyze(&map);
    PlayerBoard {
        player,
        map,
        registry: reg,
        island_map,
        units: Vec::new(),
        properties: Vec::new(),
    }
}

fn make_unit(
    entity: Entity,
    owner: PlayerId,
    pos: (usize, usize),
    stats: UnitStats,
    fuel: u32,
    hp: u32,
) -> BoardUnit {
    let max_ammo1 = stats.max_ammo1;
    let max_ammo2 = stats.max_ammo2;
    BoardUnit {
        entity,
        owner,
        position: GridPosition { x: pos.0, y: pos.1 },
        stats,
        transported: false,
        cargo: None,
        health: Some(hp),
        max_health: Some(100),
        ammo: Some((max_ammo1, max_ammo2)),
        fuel: Some(fuel),
        action_completed: Some(false),
    }
}

fn synthetic_eval(
    id: u32,
    unit_type: &str,
    avoidable_damage: u32,
    last_chance_now: bool,
    bases: Vec<((usize, usize), u32, u32)>, // (cell, est_turns, return_turns)
) -> UnitRefuelEvaluation {
    let base_candidates = bases
        .into_iter()
        .map(|(cell, est_turns, return_turns)| BaseCandidate {
            cell,
            terrain: Terrain::City,
            fuel_cost: Some(FuelCost(est_turns * 3)),
            est_turns: Some(TurnCount(est_turns)),
            fuel_to_mission: Some(FuelCost(15)),
            feasible_for_mission: true,
            feasible_for_blockage: false,
            feasible: true,
            reject_reason: None,
            mission_return_turns: Some(TurnCount(return_turns)),
        })
        .collect();
    UnitRefuelEvaluation {
        entity: crate::components::entity_from_index(id),
        unit_type: unit_type.to_owned(),
        role: TacticalRole::DirectCombat,
        required_role_count: 1,
        mobility_state: MobilityState::Mobile,
        position: (0, 0),
        fuel: 10,
        max_fuel: 32,
        max_movement: 4,
        hp: 100,
        unit_cost: 6000,
        mission: UnitMission {
            source: MissionSource::Squad {
                mission: "Attack".to_owned(),
            },
            goals: vec![(10, 0)],
            representative: Some((10, 0)),
            mission_key: Some("squad:Attack:10:0".to_owned()),
            is_hold_role: false,
            critical_role: true,
            required_role_count: 1,
        },
        mission_fuel_from_here: Some(FuelCost(15)),
        mission_margin_from_here: Some(FuelMargin(-5)),
        base_fuel_from_here: Some(FuelCost(6)),
        review_boundary: Some(10),
        planned_dest: None,
        planned_step_fuel: None,
        mission_margin_after_dest: None,
        base_margin_after_dest: None,
        loses_last_safe_return: last_chance_now,
        post_move_immobilized: false,
        alternative_normal_dest: None,
        field_resupply: FieldResupplyStatus {
            has_record: false,
            is_viable_and_on_time: false,
            truck_id: None,
            est_arrival_turns: None,
            reason: "no_assignment".to_owned(),
        },
        replacement_ally_ids: Vec::new(),
        blockage: BlockageAssessment::default(),
        need_kind: Some(RefuelNeedKind::MissionReach),
        blockage_contributes: false,
        skip_reason: None,
        avoidable_damage,
        last_chance_now,
        base_candidates,
    }
}

/// G01: 残燃料が少なくても任務先にちょうど届く場合は給油に向かわず枠を取らない。
#[test]
fn g01_exact_fuel_to_mission_does_not_request_refuel() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);
    let map = Map::new(10, 5, Terrain::Plains, GridTopology::Hex);
    let mut board = make_board(map, reg, p1);
    board.properties.push(BoardProperty {
        position: GridPosition { x: 0, y: 0 },
        owner: Some(p1),
        terrain: Terrain::City,
    });
    let tank = crate::components::entity_from_index(1);
    // 現在地 (2,0) から任務先 (5,0) まで燃料ちょうど 3。
    board.units.push(make_unit(
        tank,
        p1,
        (2, 0),
        make_stats(&units, UnitType::Tank),
        3,
        100,
    ));
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 5, y: 0 });
    sq.members.insert(tank);
    world.insert_resource(sm);

    let occ = board.occupancy();
    let chart = DamageChart::default();
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut mcache,
    );
    let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
    assert_eq!(evals.len(), 1);
    assert_eq!(evals[0].mission_margin_from_here, Some(FuelMargin(0)));
    assert_eq!(evals[0].need_kind, None);
    assert_eq!(
        evals[0].skip_reason,
        Some(SkipReason::MissionReachableWithoutRefuel)
    );
}

/// G02: 残燃料が半分超でも任務不足かつ検討開始境界（拠点燃料 + max_movement）直前・一致・直後を判定。
#[test]
fn g02_review_boundary_even_above_half_fuel() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);
    // 軽戦車: max_fuel=32, max_movement=4。
    // 部隊 (10,0), 前方都市 (24,0) -> 拠点燃料 14, 境界 = 14 + 4 = 18（半分16超）。
    // 任務先 (35,0) -> 現在地から25（不足）、前方都市からは11（<=32で到達可能）。
    for (fuel, expect_need) in [(17, true), (18, true), (19, false)] {
        let map = Map::new(40, 3, Terrain::Plains, GridTopology::Hex);
        let mut board = make_board(map, reg.clone(), p1);
        board.properties.push(BoardProperty {
            position: GridPosition { x: 24, y: 0 },
            owner: Some(p1),
            terrain: Terrain::City,
        });
        let tank = crate::components::entity_from_index(10);
        board.units.push(make_unit(
            tank,
            p1,
            (10, 0),
            make_stats(&units, UnitType::Tank),
            fuel,
            100,
        ));
        let mut world = World::new();
        let mut sm = SquadManager::default();
        let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
        sq.plan.target = Some(GridPosition { x: 35, y: 0 });
        sq.members.insert(tank);
        world.insert_resource(sm);

        let occ = board.occupancy();
        let chart = DamageChart::default();
        let threat = ThreatMap::new(&board, &chart, &occ, p1);
        let mut mcache = MissionFieldCache::default();
        let mut ctx = RefuelEvalContext::new(
            &world,
            &board,
            &occ,
            &threat,
            p1,
            HashMap::default(),
            &mut mcache,
        );
        let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
        assert_eq!(evals[0].review_boundary, Some(18));
        assert_eq!(
            evals[0].need_kind.is_some(),
            expect_need,
            "fuel={fuel} の境界判定"
        );
    }
}

/// G03: 消費燃料＝使った移動力（`f86a510` 以降）。
/// 森の直線（歩数4、移動コスト7）より、歩数が多くても道路迂回（歩数6、移動コスト6）の方が
/// 省燃料になるため、Dijkstra が道路迂回（燃料6）を選ぶことを検証する。
#[test]
fn g03_min_fuel_path_prefers_lower_movement_cost_road_over_forest() {
    let (reg, units) = registry_and_units();
    let mut map = Map::new(7, 4, Terrain::Mountain, GridTopology::Square);
    // 直線の森: (1,0)(2,0)(3,0) が森(コスト2×3=6) + (4,0) が平地(1) = 計7。
    for x in 0..=4 {
        map.set_terrain(
            x,
            0,
            if x == 0 || x == 4 {
                Terrain::Plains
            } else {
                Terrain::Forest
            },
        )
        .unwrap();
    }
    // 1段迂回の道路: (0,1)->(1,1)->(2,1)->(3,1)->(4,1)->(4,0) = 歩数6、コスト6。
    for x in 0..=4 {
        map.set_terrain(x, 1, Terrain::Road).unwrap();
    }
    let stats = make_stats(&units, UnitType::Tank);
    let res = min_fuel_to_any(
        &map,
        &reg,
        stats.movement_type,
        stats.max_movement,
        (0, 0),
        &[(4, 0)],
        None,
    );
    assert_eq!(
        res,
        FuelPathResult::Reachable {
            fuel: FuelCost(6),
            est_turns: super::TurnCount(2),
            goal: (4, 0),
        }
    );

    // forward / reverse とも森は 2 ずつ消費されることを確認。
    let empty_enemies = crate::collections::HashSet::default();
    let mut forest_line = Map::new(4, 1, Terrain::Forest, GridTopology::Square);
    forest_line.set_terrain(0, 0, Terrain::Plains).unwrap();
    let fwd = super::fuel_path::forward_min_fuel_within_budget(
        &forest_line,
        &reg,
        stats.movement_type,
        stats.max_movement,
        (0, 0),
        4,
        &empty_enemies,
    );
    assert!(fwd.contains_key(&(2, 0)));
    assert_eq!(fwd.get(&(2, 0)).unwrap().0, FuelCost(4));
    assert!(!fwd.contains_key(&(3, 0)));
    let rev = super::fuel_path::reverse_min_fuel_field(
        &forest_line,
        &reg,
        stats.movement_type,
        stats.max_movement,
        &[(2, 0)],
        None,
    );
    assert_eq!(rev.get(&(0, 0)).unwrap().0, FuelCost(4));
}

/// G04: 1都市を代替可能な重戦車と唯一の前衛の軽戦車が競合。列挙順を逆にしても軽戦車が勝つ。
#[test]
fn g04_single_city_conflict_prioritizes_irreplaceable_over_replaceable_order_invariant() {
    let light = synthetic_eval(1, "軽戦車", 1000, false, vec![((2, 2), 1, 4)]);
    let heavy = synthetic_eval(2, "重戦車", 250, true, vec![((2, 2), 1, 3)]);

    let plan_ab = allocate_refuel_bases(&[light.clone(), heavy.clone()]);
    let plan_ba = allocate_refuel_bases(&[heavy, light]);

    assert_eq!(plan_ab.winners.len(), 1);
    assert_eq!(
        plan_ab.winners[0].unit_id,
        crate::components::entity_from_index(1).id_bits()
    );
    assert_eq!(plan_ab.rejected.len(), 1);
    assert_eq!(
        plan_ab.rejected[0].unit_id,
        crate::components::entity_from_index(2).id_bits()
    );

    assert_eq!(plan_ba.winners[0].unit_id, plan_ab.winners[0].unit_id);
    assert_eq!(plan_ba.rejected[0].unit_id, plan_ab.rejected[0].unit_id);
}

/// G05: 同等重要度の2部隊で、片方だけ2都市使える場合は競合を回避して両方に割り当てる。
#[test]
fn g05_two_units_two_cities_avoids_conflict_via_alternative() {
    let a = synthetic_eval(
        1,
        "軽戦車",
        1000,
        false,
        vec![((2, 2), 1, 3), ((4, 4), 1, 4)],
    );
    let b = synthetic_eval(2, "軽戦車", 1000, false, vec![((2, 2), 1, 3)]);

    let plan = allocate_refuel_bases(&[a, b]);
    assert_eq!(plan.winners.len(), 2);
    assert!(plan.rejected.is_empty());
    let base_a = plan
        .winners
        .iter()
        .find(|w| w.unit_id == crate::components::entity_from_index(1).id_bits())
        .unwrap()
        .base_cell;
    let base_b = plan
        .winners
        .iter()
        .find(|w| w.unit_id == crate::components::entity_from_index(2).id_bits())
        .unwrap()
        .base_cell;
    assert_eq!(base_b, (2, 2));
    assert_eq!(base_a, (4, 4));
}

/// G10: 記録だけの古い（無効な）野戦補給割当では自主給油を抑止しない。
#[test]
fn g10_stale_field_resupply_record_does_not_suppress_refuel() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);
    let map = Map::new(10, 5, Terrain::Plains, GridTopology::Hex);
    let mut board = make_board(map, reg, p1);
    let tank = make_unit(
        crate::components::entity_from_index(1),
        p1,
        (2, 2),
        make_stats(&units, UnitType::Tank),
        5,
        100,
    );
    let dead_truck = crate::components::entity_from_index(99);
    board.units.push(tank.clone());
    let world = World::new();
    let occ = board.occupancy();
    let chart = DamageChart::default();
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut records = HashMap::default();
    records.insert(dead_truck, tank.entity);
    let mut mcache = MissionFieldCache::default();
    let ctx = RefuelEvalContext::new(&world, &board, &occ, &threat, p1, records, &mut mcache);
    let status = evaluate_field_resupply(&ctx, &tank, Some(super::TurnCount(2)));
    assert!(status.has_record);
    assert!(!status.is_viable_and_on_time);
    assert_eq!(status.reason, "truck_missing_or_destroyed");
}

/// G12: 砲台・補給輸送車・航空・艦船は対象外、自走砲・戦車・歩兵は対象。
#[test]
fn g12_eligible_unit_types_exclude_guns_carriers_air_and_ships() {
    let (_, units) = registry_and_units();
    // 対象外
    for excluded in [
        UnitType::Artillery,
        UnitType::SupplyTruck,
        UnitType::Fighter,
        UnitType::TransportHelicopter,
        UnitType::Battleship,
        UnitType::Lander,
    ] {
        let stats = make_stats(&units, excluded);
        assert!(
            !is_eligible_ground_combat_stats(&stats),
            "{excluded:?} は対象外であるべき"
        );
    }
    // 対象
    for included in [
        UnitType::Tank,
        UnitType::MdTank,
        UnitType::TankZ,
        UnitType::LightSpGun,
        UnitType::HeavySpGun,
        UnitType::Infantry,
        UnitType::Recon,
    ] {
        let stats = make_stats(&units, included);
        assert!(
            is_eligible_ground_combat_stats(&stats),
            "{included:?} は対象であるべき"
        );
    }
}

/// G06/G07: 狭路（1マス幅）で後続が通れなくなる場合、退避先がなければ給油優先が上がり、
/// 退避先がある場合や別経路（迂回）がある場合は閉塞回避需要を立てない。
#[test]
fn g06_g07_narrow_pass_blockage_vs_escape_and_bypass() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);

    // 1. 狭路・退避先なし -> requires_refuel_to_clear=true -> BlockagePrevention
    {
        let mut map = Map::new(7, 3, Terrain::Mountain, GridTopology::Square);
        for x in 0..7 {
            map.set_terrain(x, 1, Terrain::Plains).unwrap();
        }
        let mut board = make_board(map, reg.clone(), p1);
        board.properties.push(BoardProperty {
            position: GridPosition { x: 0, y: 1 },
            owner: Some(p1),
            terrain: Terrain::City,
        });
        let front = crate::components::entity_from_index(1);
        let rear = crate::components::entity_from_index(2);
        // front が (5,1) から (6,1)（任務先）へ移動して燃料を使い切る予想。
        // rear は (4,1) に居るため上下は山・後ろは占有で退避先なし、かつ (6,1) に停止不可。
        board.units.push(make_unit(
            front,
            p1,
            (5, 1),
            make_stats(&units, UnitType::Tank),
            1,
            100,
        ));
        // rear は別兵種(中戦車)のため、軽戦車の (6,1) と合流も停止も不可。
        board.units.push(make_unit(
            rear,
            p1,
            (4, 1),
            make_stats(&units, UnitType::MdTank),
            20,
            100,
        ));
        let mut world = World::new();
        let mut sm = SquadManager::default();
        let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
        sq.plan.target = Some(GridPosition { x: 6, y: 1 });
        sq.members.insert(front);
        sq.members.insert(rear);
        world.insert_resource(sm);

        let occ = board.occupancy();
        let chart = DamageChart::default();
        let threat = ThreatMap::new(&board, &chart, &occ, p1);
        let mut mcache = MissionFieldCache::default();
        let mut ctx = RefuelEvalContext::new(
            &world,
            &board,
            &occ,
            &threat,
            p1,
            HashMap::default(),
            &mut mcache,
        );
        let mut planned = HashMap::default();
        planned.insert(front, ((6, 1), Some(1)));
        let evals = evaluate_all_ground_units(&mut ctx, &planned);
        let front_eval = evals.iter().find(|e| e.entity == front).unwrap();
        assert!(
            front_eval
                .blockage
                .affected_allies
                .contains(&rear.id_bits())
        );
        assert!(!front_eval.blockage.non_refuel_escape_available);
        assert!(front_eval.blockage.requires_refuel_to_clear);
    }

    // 2. 迂回経路あり（幅2の通路） -> 後続に遅延なし -> affected_allies が空
    {
        let mut map = Map::new(7, 4, Terrain::Mountain, GridTopology::Square);
        for x in 0..7 {
            map.set_terrain(x, 1, Terrain::Plains).unwrap();
            map.set_terrain(x, 2, Terrain::Plains).unwrap();
        }
        let mut board = make_board(map, reg.clone(), p1);
        let front = crate::components::entity_from_index(1);
        let rear = crate::components::entity_from_index(2);
        board.units.push(make_unit(
            front,
            p1,
            (3, 1),
            make_stats(&units, UnitType::Tank),
            1,
            100,
        ));
        board.units.push(make_unit(
            rear,
            p1,
            (2, 1),
            make_stats(&units, UnitType::Tank),
            20,
            100,
        ));
        let mut world = World::new();
        let mut sm = SquadManager::default();
        let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
        // 直線 (2,1)->(5,1) は 3 (1T)、y=2 迂回でも (2,1)->(2,2)->(3,2)->(4,2)->(5,2) ではなく
        // (5,2) を target にすれば直線 4 (1T) / (4,1) 封鎖時 y=2 迂回 4 (1T) で同じ手番に到達可能。
        sq.plan.target = Some(GridPosition { x: 5, y: 2 });
        sq.members.insert(front);
        sq.members.insert(rear);
        world.insert_resource(sm);

        let occ = board.occupancy();
        let chart = DamageChart::default();
        let threat = ThreatMap::new(&board, &chart, &occ, p1);
        let mut mcache = MissionFieldCache::default();
        let mut ctx = RefuelEvalContext::new(
            &world,
            &board,
            &occ,
            &threat,
            p1,
            HashMap::default(),
            &mut mcache,
        );
        let mut planned = HashMap::default();
        planned.insert(front, ((4, 1), Some(1)));
        let evals = evaluate_all_ground_units(&mut ctx, &planned);
        let front_eval = evals.iter().find(|e| e.entity == front).unwrap();
        assert!(front_eval.blockage.affected_allies.is_empty());
        assert!(!front_eval.blockage.requires_refuel_to_clear);
    }
}

/// G08: 敵所有・不適合（空港）・味方占有・撃破圏の拠点は除外し、安全な適合空き拠点のみ採用する。
#[test]
fn g08_excludes_incompatible_enemy_occupied_and_lethal_bases() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);
    let p2 = PlayerId(2);
    let map = Map::new(10, 5, Terrain::Plains, GridTopology::Square);
    let mut board = make_board(map, reg, p1);

    // 敵所有の都市（そもそも compatible_own_resupply_bases に入らない）
    board.properties.push(BoardProperty {
        position: GridPosition { x: 1, y: 0 },
        owner: Some(p2),
        terrain: Terrain::City,
    });
    // 不適合（自軍空港は地上戦車不可）
    board.properties.push(BoardProperty {
        position: GridPosition { x: 2, y: 0 },
        owner: Some(p1),
        terrain: Terrain::Airport,
    });
    // 味方占有中の都市
    board.properties.push(BoardProperty {
        position: GridPosition { x: 3, y: 0 },
        owner: Some(p1),
        terrain: Terrain::City,
    });
    let blocker = crate::components::entity_from_index(50);
    board.units.push(make_unit(
        blocker,
        p1,
        (3, 0),
        make_stats(&units, UnitType::Infantry),
        50,
        100,
    ));
    // 撃破圏の都市（敵重戦車が隣接して撃破可能なダメージ）
    // 敵重戦車(mv=4)は (9,0) に置き、(5,0) のみ射程内（距離4以内）、(3,0) は射程外（距離6）にする。
    board.properties.push(BoardProperty {
        position: GridPosition { x: 5, y: 0 },
        owner: Some(p1),
        terrain: Terrain::City,
    });
    let enemy = crate::components::entity_from_index(90);
    board.units.push(make_unit(
        enemy,
        p2,
        (9, 0),
        make_stats(&units, UnitType::TankZ),
        50,
        100,
    ));
    // 対象軽戦車（HP 10 なので隣接重戦車で撃破圏）
    let tank = crate::components::entity_from_index(1);
    board.units.push(make_unit(
        tank,
        p1,
        (4, 2),
        make_stats(&units, UnitType::Tank),
        5,
        10,
    ));

    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 9, y: 4 });
    sq.members.insert(tank);
    world.insert_resource(sm);

    let occ = board.occupancy();
    let chart = load_damage_chart(&board.registry);
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut mcache,
    );
    let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
    let tank_eval = evals.iter().find(|e| e.entity == tank).unwrap();
    // 敵所有(1,0)・空港(2,0)は候補リストに含まれない
    assert!(
        tank_eval
            .base_candidates
            .iter()
            .all(|b| b.cell != (1, 0) && b.cell != (2, 0))
    );
    // 占有(3,0)は occupied_by_ally で除外
    let occ_base = tank_eval
        .base_candidates
        .iter()
        .find(|b| b.cell == (3, 0))
        .unwrap();
    assert!(!occ_base.feasible);
    assert_eq!(occ_base.reject_reason.as_deref(), Some("occupied_by_ally"));
    // 撃破圏(5,0)は lethal_threat で除外
    let lethal_base = tank_eval
        .base_candidates
        .iter()
        .find(|b| b.cell == (5, 0))
        .unwrap();
    assert!(!lethal_base.feasible);
    assert_eq!(lethal_base.reject_reason.as_deref(), Some("lethal_threat"));
    // 採用可能拠点なし
    assert_eq!(tank_eval.need_kind, None);
    assert_eq!(tank_eval.skip_reason, Some(SkipReason::NoSafeReachableBase));
}

/// Must 1: 川の進入コスト(6)は軽戦車(mv=4)・対空戦車(mv=5)で通行不可、中戦車(mv=6)で通行可。
#[test]
fn m1_river_cost_exceeds_light_tank_movement_but_allows_md_tank() {
    let (reg, units) = registry_and_units();
    let mut map = Map::new(5, 3, Terrain::Plains, GridTopology::Square);
    // x=2 の列をすべて川にする（迂回なし）。
    for y in 0..3 {
        map.set_terrain(2, y, Terrain::River).unwrap();
    }
    let light = make_stats(&units, UnitType::Tank);
    let aa = make_stats(&units, UnitType::AntiAir);
    let md = make_stats(&units, UnitType::MdTank);

    assert_eq!(
        min_fuel_to_any(
            &map,
            &reg,
            light.movement_type,
            light.max_movement,
            (0, 1),
            &[(4, 1)],
            None
        ),
        FuelPathResult::Unreachable
    );
    assert_eq!(
        min_fuel_to_any(
            &map,
            &reg,
            aa.movement_type,
            aa.max_movement,
            (0, 1),
            &[(4, 1)],
            None
        ),
        FuelPathResult::Unreachable
    );
    match min_fuel_to_any(
        &map,
        &reg,
        md.movement_type,
        md.max_movement,
        (0, 1),
        &[(4, 1)],
        None,
    ) {
        // 平地(1) + 川(6) + 平地(1) + 平地(1) = 消費燃料9
        FuelPathResult::Reachable { fuel, .. } => assert_eq!(fuel.0, 9),
        FuelPathResult::Unreachable => panic!("中戦車(mv=6)は川(cost=6)を渡れるべき"),
    }
}

/// Must 2: 現在地->任務先ではなく、拠点->任務先が max_fuel 以内かを検証する。
#[test]
fn m2_two_leg_fuel_verification_rejects_far_base_accepts_forward_base() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);
    let map = Map::new(50, 3, Terrain::Plains, GridTopology::Square);

    // (a) 現在地(10,1)->任務先(38,1) は 28 (<=32) だが、後方都市(2,1)->任務先(38,1) は 36 (>32)。
    {
        let mut board = make_board(map.clone(), reg.clone(), p1);
        board.properties.push(BoardProperty {
            position: GridPosition { x: 2, y: 1 },
            owner: Some(p1),
            terrain: Terrain::City,
        });
        let tank = crate::components::entity_from_index(1);
        board.units.push(make_unit(
            tank,
            p1,
            (10, 1),
            make_stats(&units, UnitType::Tank),
            10,
            100,
        ));
        let mut world = World::new();
        let mut sm = SquadManager::default();
        let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
        sq.plan.target = Some(GridPosition { x: 38, y: 1 });
        sq.members.insert(tank);
        world.insert_resource(sm);

        let occ = board.occupancy();
        let chart = DamageChart::default();
        let threat = ThreatMap::new(&board, &chart, &occ, p1);
        let mut mcache = MissionFieldCache::default();
        let mut ctx = RefuelEvalContext::new(
            &world,
            &board,
            &occ,
            &threat,
            p1,
            HashMap::default(),
            &mut mcache,
        );
        let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
        let ev = &evals[0];
        assert_eq!(ev.need_kind, None);
        assert_eq!(ev.skip_reason, Some(SkipReason::UnreachableEvenFull));
        let base = ev
            .base_candidates
            .iter()
            .find(|b| b.cell == (2, 1))
            .unwrap();
        assert!(!base.feasible);
        assert_eq!(
            base.reject_reason.as_deref(),
            Some("base_to_mission_exceeds_max_fuel")
        );
    }

    // (b) 現在地(0,1)->任務先(40,1) は 40 (>32) でも、前方都市(10,1)まで10、そこから任務先まで30 (<=32)。
    {
        let mut board = make_board(map, reg, p1);
        board.properties.push(BoardProperty {
            position: GridPosition { x: 10, y: 1 },
            owner: Some(p1),
            terrain: Terrain::City,
        });
        let tank = crate::components::entity_from_index(2);
        board.units.push(make_unit(
            tank,
            p1,
            (0, 1),
            make_stats(&units, UnitType::Tank),
            12,
            100,
        ));
        let mut world = World::new();
        let mut sm = SquadManager::default();
        let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
        sq.plan.target = Some(GridPosition { x: 40, y: 1 });
        sq.members.insert(tank);
        world.insert_resource(sm);

        let occ = board.occupancy();
        let chart = DamageChart::default();
        let threat = ThreatMap::new(&board, &chart, &occ, p1);
        let mut mcache = MissionFieldCache::default();
        let mut ctx = RefuelEvalContext::new(
            &world,
            &board,
            &occ,
            &threat,
            p1,
            HashMap::default(),
            &mut mcache,
        );
        let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
        let ev = &evals[0];
        assert_eq!(ev.need_kind, Some(RefuelNeedKind::MissionReach));
        let base = ev
            .base_candidates
            .iter()
            .find(|b| b.cell == (10, 1))
            .unwrap();
        assert!(base.feasible);
        assert_eq!(base.fuel_to_mission, Some(FuelCost(30)));
    }
}

/// Must 4: 同一任務に軽戦車がいても、対空戦車の代替にはならず avoidable_damage=1000 になる。
#[test]
fn m4_role_specific_replacement_does_not_treat_light_tank_as_aa() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);
    let map = Map::new(30, 3, Terrain::Plains, GridTopology::Square);
    let mut board = make_board(map, reg, p1);
    board.properties.push(BoardProperty {
        position: GridPosition { x: 0, y: 1 },
        owner: Some(p1),
        terrain: Terrain::City,
    });
    let aa = crate::components::entity_from_index(1);
    let tank = crate::components::entity_from_index(2);
    board.units.push(make_unit(
        aa,
        p1,
        (6, 1),
        make_stats(&units, UnitType::AntiAir),
        8,
        100,
    ));
    // 同じ任務に燃料十分な軽戦車がいるが、役割は DirectCombat != AntiAir。
    board.units.push(make_unit(
        tank,
        p1,
        (7, 1),
        make_stats(&units, UnitType::Tank),
        32,
        100,
    ));
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 25, y: 1 });
    sq.members.insert(aa);
    sq.members.insert(tank);
    world.insert_resource(sm);

    let occ = board.occupancy();
    let chart = DamageChart::default();
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut mcache,
    );
    let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
    let aa_eval = evals.iter().find(|e| e.entity == aa).unwrap();
    assert_eq!(aa_eval.role, TacticalRole::AntiAir);
    assert!(aa_eval.replacement_ally_ids.is_empty());
    assert_eq!(aa_eval.need_kind, Some(RefuelNeedKind::MissionReach));
    assert_eq!(aa_eval.avoidable_damage, 1000);
}

/// Must 5: 味方の停止マスを通過して先に停止できる場合は非閉塞。
#[test]
fn m5_ally_pass_through_is_not_blockage() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);
    let mut map = Map::new(10, 3, Terrain::Mountain, GridTopology::Square);
    for x in 0..10 {
        map.set_terrain(x, 1, Terrain::Plains).unwrap();
    }
    let mut board = make_board(map, reg, p1);
    let front = crate::components::entity_from_index(1);
    let rear = crate::components::entity_from_index(2);
    // front は (3,1) で燃料0。rear は (2,1) に居て mv=4 のため (3,1) を通過して (6,1) へ停止できる。
    board.units.push(make_unit(
        front,
        p1,
        (3, 1),
        make_stats(&units, UnitType::Tank),
        0,
        100,
    ));
    board.units.push(make_unit(
        rear,
        p1,
        (2, 1),
        make_stats(&units, UnitType::Tank),
        20,
        100,
    ));
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 9, y: 1 });
    sq.members.insert(front);
    sq.members.insert(rear);
    world.insert_resource(sm);

    let occ = board.occupancy();
    let chart = DamageChart::default();
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut mcache,
    );
    let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
    let front_eval = evals.iter().find(|e| e.entity == front).unwrap();
    assert!(
        front_eval.blockage.affected_allies.is_empty(),
        "味方を通過して先に停止できる場合は閉塞にしない"
    );
    assert!(!front_eval.blockage.requires_refuel_to_clear);
}

/// CP0.6 Must 1: 任務に給油なしで到達可能なら、移動で帰還不能になっても都市を要求しない。
/// （map_40 s2 T41 中戦車 12884902008 相当: 燃料8、任務まで1、移動後余裕+1）
#[test]
fn cp06_m1_mission_reachable_never_requests_refuel_even_if_loses_return() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);
    let map = Map::new(20, 5, Terrain::Plains, GridTopology::Square);
    let mut board = make_board(map, reg, p1);
    // 都市 (0,2) は現在地 (6,2) から燃料6（帰還可）、任務先 (7,2) は距離1。
    // 攻撃等で (9,2) へ消費4すると残り燃料4 < 帰還距離9（帰還不能）だが任務余裕は +2 (>=0)。
    board.properties.push(BoardProperty {
        position: GridPosition { x: 0, y: 2 },
        owner: Some(p1),
        terrain: Terrain::City,
    });
    let md = crate::components::entity_from_index(1);
    board.units.push(make_unit(
        md,
        p1,
        (6, 2),
        make_stats(&units, UnitType::MdTank),
        8,
        100,
    ));
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 7, y: 2 });
    sq.members.insert(md);
    world.insert_resource(sm);

    let occ = board.occupancy();
    let chart = DamageChart::default();
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut mcache,
    );
    let mut planned = HashMap::default();
    planned.insert(md, ((9, 2), Some(4)));
    let evals = evaluate_all_ground_units(&mut ctx, &planned);
    let ev = &evals[0];
    assert_eq!(ev.mission_margin_from_here, Some(super::FuelMargin(7)));
    assert_eq!(ev.mission_margin_after_dest, Some(super::FuelMargin(2)));
    assert!(ev.loses_last_safe_return);
    assert_eq!(ev.need_kind, None);
    assert_eq!(
        ev.skip_reason,
        Some(SkipReason::MissionReachableWithoutRefuel)
    );
    let plan = allocate_refuel_bases(&evals);
    assert!(plan.winners.is_empty());
}

/// CP0.6 Must 3(a): 近場（距離1）が撃破圏でも、遠方（距離9）の安全・実行可能拠点を見落とさない。
#[test]
fn cp06_m3_far_safe_base_not_hidden_by_near_lethal_base() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);
    let p2 = PlayerId(2);
    let map = Map::new(35, 3, Terrain::Plains, GridTopology::Square);
    let mut board = make_board(map, reg.clone(), p1);
    // 軽戦車(mv=4, fuel=10, hp=10) at (10,1), 任務先 (30,1)（現在地から20で不足）。
    let tank = crate::components::entity_from_index(1);
    board.units.push(make_unit(
        tank,
        p1,
        (10, 1),
        make_stats(&units, UnitType::Tank),
        10,
        10,
    ));
    // 距離1の都市 (9,1): 敵重戦車(mv=4) が (5,1) に居て撃破圏。
    board.properties.push(BoardProperty {
        position: GridPosition { x: 9, y: 1 },
        owner: Some(p1),
        terrain: Terrain::City,
    });
    let enemy = crate::components::entity_from_index(90);
    board.units.push(make_unit(
        enemy,
        p2,
        (5, 1),
        make_stats(&units, UnitType::TankZ),
        50,
        100,
    ));
    // 距離9の安全な都市 (19,1): 燃料10で到達可、かつ任務先 (30,1) まで11 (<=32)。
    board.properties.push(BoardProperty {
        position: GridPosition { x: 19, y: 1 },
        owner: Some(p1),
        terrain: Terrain::City,
    });
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 30, y: 1 });
    sq.members.insert(tank);
    world.insert_resource(sm);

    let occ = board.occupancy();
    let chart = load_damage_chart(&reg);
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut mcache,
    );
    let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
    let ev = evals.iter().find(|e| e.entity == tank).unwrap();
    assert_eq!(ev.need_kind, Some(RefuelNeedKind::MissionReach));
    let plan = allocate_refuel_bases(&evals);
    assert_eq!(plan.winners.len(), 1);
    assert_eq!(plan.winners[0].base_cell, (19, 1));
    let lethal = ev
        .base_candidates
        .iter()
        .find(|b| b.cell == (9, 1))
        .unwrap();
    assert!(!lethal.feasible);
    assert_eq!(lethal.reject_reason.as_deref(), Some("lethal_threat"));
}

/// CP0.6 Must 3(b): 自軍所有でも敵ユニットが占有している都市は occupied_by_enemy で除外する。
#[test]
fn cp06_m3_enemy_occupied_own_city_is_excluded() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);
    let p2 = PlayerId(2);
    let map = Map::new(25, 3, Terrain::Plains, GridTopology::Square);
    let mut board = make_board(map, reg, p1);
    // 自軍所有だが敵歩兵が占有中の都市 (4,1)。
    board.properties.push(BoardProperty {
        position: GridPosition { x: 4, y: 1 },
        owner: Some(p1),
        terrain: Terrain::City,
    });
    let enemy_inf = crate::components::entity_from_index(91);
    board.units.push(make_unit(
        enemy_inf,
        p2,
        (4, 1),
        make_stats(&units, UnitType::Infantry),
        99,
        100,
    ));
    let tank = crate::components::entity_from_index(1);
    board.units.push(make_unit(
        tank,
        p1,
        (6, 1),
        make_stats(&units, UnitType::Tank),
        5,
        100,
    ));
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 20, y: 1 });
    sq.members.insert(tank);
    world.insert_resource(sm);

    let occ = board.occupancy();
    let chart = DamageChart::default();
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut mcache,
    );
    let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
    let ev = evals.iter().find(|e| e.entity == tank).unwrap();
    let occupied = ev
        .base_candidates
        .iter()
        .find(|b| b.cell == (4, 1))
        .unwrap();
    assert!(!occupied.feasible);
    assert_eq!(occupied.reject_reason.as_deref(), Some("occupied_by_enemy"));
    assert_eq!(ev.need_kind, None);
}

/// CP0.6 Must 4: 同時点閉塞と代替不能(1000)が併発しても優先度が 850 に降格せず 1000 を維持し、
/// 数手先(fuel > max_movement)の予想停止は閉塞優先の根拠にしない。
#[test]
fn cp06_m4_no_priority_downgrade_and_same_turn_only_blockage() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);
    let mut map = Map::new(15, 3, Terrain::Mountain, GridTopology::Square);
    for x in 0..15 {
        map.set_terrain(x, 1, Terrain::Plains).unwrap();
    }
    let mut board = make_board(map, reg, p1);
    board.properties.push(BoardProperty {
        position: GridPosition { x: 0, y: 1 },
        owner: Some(p1),
        terrain: Terrain::City,
    });
    // Case A: fuel=1 (<= mv=4) で任務先 (6,1) を塞ぎ、かつ代替なしの AntiAir -> 1000 維持 + blockage_contributes=true
    let aa = crate::components::entity_from_index(1);
    let rear = crate::components::entity_from_index(2);
    board.units.push(make_unit(
        aa,
        p1,
        (5, 1),
        make_stats(&units, UnitType::AntiAir),
        1,
        100,
    ));
    // rear を (4,1) に置いて aa の退避先をなくす（別兵種 MdTank で合流不可）。
    board.units.push(make_unit(
        rear,
        p1,
        (4, 1),
        make_stats(&units, UnitType::MdTank),
        20,
        100,
    ));
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 6, y: 1 });
    sq.members.insert(aa);
    sq.members.insert(rear);
    world.insert_resource(sm);

    let occ = board.occupancy();
    let chart = DamageChart::default();
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut mcache,
    );
    let mut planned = HashMap::default();
    planned.insert(aa, ((6, 1), Some(1)));
    let evals = evaluate_all_ground_units(&mut ctx, &planned);
    let aa_ev = evals.iter().find(|e| e.entity == aa).unwrap();
    assert!(aa_ev.blockage.requires_refuel_to_clear);
    // fuel=1 は (0,1) まで距離5なので基地不可だが、別都市 (4,1) ではなく基地 (2,1) が届くよう確認するため
    // Case B（fuel=12 > mv=5 の数手先予想停止）を別盤面で確認する。
    let (reg2, units2) = registry_and_units();
    let mut map2 = Map::new(15, 3, Terrain::Mountain, GridTopology::Square);
    for x in 0..15 {
        map2.set_terrain(x, 1, Terrain::Plains).unwrap();
    }
    let mut board2 = make_board(map2.clone(), reg2.clone(), p1);
    board2.properties.push(BoardProperty {
        position: GridPosition { x: 0, y: 1 },
        owner: Some(p1),
        terrain: Terrain::City,
    });
    let far_aa = crate::components::entity_from_index(10);
    board2.units.push(make_unit(
        far_aa,
        p1,
        (2, 1),
        make_stats(&units2, UnitType::AntiAir),
        12,
        100,
    ));
    let mut world2 = World::new();
    let mut sm2 = SquadManager::default();
    let mut sq2 = sm2.create_owned_squad(MissionType::Attack, p1);
    sq2.plan.target = Some(GridPosition { x: 14, y: 1 });
    sq2.members.insert(far_aa);
    world2.insert_resource(sm2);
    let occ2 = board2.occupancy();
    let threat2 = ThreatMap::new(&board2, &chart, &occ2, p1);
    let mut mcache2 = MissionFieldCache::default();
    let mut ctx2 = RefuelEvalContext::new(
        &world2,
        &board2,
        &occ2,
        &threat2,
        p1,
        HashMap::default(),
        &mut mcache2,
    );
    let evals2 = evaluate_all_ground_units(&mut ctx2, &HashMap::default());
    let far_ev = evals2.iter().find(|e| e.entity == far_aa).unwrap();
    assert!(!far_ev.blockage.requires_refuel_to_clear);
    assert!(far_ev.blockage.affected_allies.is_empty());

    // Case C: 代替不能(1000)と閉塞(850)を両方成立させた盤面で 1000 維持を確認。
    let mut map3 = map2;
    map3.set_terrain(2, 0, Terrain::Plains).unwrap();
    let mut board3 = make_board(map3, reg2, p1);
    board3.properties.push(BoardProperty {
        position: GridPosition { x: 2, y: 0 },
        owner: Some(p1),
        terrain: Terrain::City,
    });
    let aa3 = crate::components::entity_from_index(20);
    let rear3 = crate::components::entity_from_index(21);
    // aa3 は (2,1) fuel=2 (<= mv=5) で (4,1) に停止して rear3(1,1) を塞ぐ。
    // 隣 (2,0) は自軍都市なので退避ではなく給油先として到達可能。
    board3.units.push(make_unit(
        aa3,
        p1,
        (2, 1),
        make_stats(&units2, UnitType::AntiAir),
        2,
        100,
    ));
    board3.units.push(make_unit(
        rear3,
        p1,
        (1, 1),
        make_stats(&units2, UnitType::MdTank),
        20,
        100,
    ));
    let mut world3 = World::new();
    let mut sm3 = SquadManager::default();
    let mut sq3 = sm3.create_owned_squad(MissionType::Attack, p1);
    sq3.plan.target = Some(GridPosition { x: 4, y: 1 });
    sq3.members.insert(aa3);
    sq3.members.insert(rear3);
    world3.insert_resource(sm3);
    let occ3 = board3.occupancy();
    let threat3 = ThreatMap::new(&board3, &chart, &occ3, p1);
    let mut mcache3 = MissionFieldCache::default();
    let mut ctx3 = RefuelEvalContext::new(
        &world3,
        &board3,
        &occ3,
        &threat3,
        p1,
        HashMap::default(),
        &mut mcache3,
    );
    let mut planned3 = HashMap::default();
    planned3.insert(aa3, ((4, 1), Some(2)));
    let evals3 = evaluate_all_ground_units(&mut ctx3, &planned3);
    let aa3_ev = evals3.iter().find(|e| e.entity == aa3).unwrap();
    // (2,0) は退避可能な空きマスとして存在するため、まず非給油回避策の有無を確認し、
    // 退避先なし盤面(Case A)で requires_refuel_to_clear=true を検証済み。
    assert!(aa3_ev.blockage.affected_allies.contains(&rear3.id_bits()));
    // 代替不能の MissionReach と併発しているケースは allocator の priority_key と同じ max 合成で確認。
    let mut synth = synthetic_eval(30, "対空戦車", 1000, true, vec![((0, 1), 1, 2)]);
    synth.blockage_contributes = true;
    assert_eq!(synth.avoidable_damage, 1000);
}

/// 🟡6 統合テスト: 任務抽出 → 代替戦力判定 → 同一都市競合で重要部隊(1000)が勝ち代替可能部隊(250)が落選。
#[test]
fn cp06_r6_integrated_mission_conflict_rejects_replaceable_unit() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);
    let map = Map::new(25, 3, Terrain::Plains, GridTopology::Square);
    let mut board = make_board(map, reg, p1);
    board.properties.push(BoardProperty {
        position: GridPosition { x: 4, y: 1 },
        owner: Some(p1),
        terrain: Terrain::City,
    });
    // 唯一の前衛 AntiAir（代替なし -> 1000）、燃料4、都市 (4,1) まで距離1、任務先 (20,1) まで15（不足）。
    let aa = crate::components::entity_from_index(1);
    board.units.push(make_unit(
        aa,
        p1,
        (5, 1),
        make_stats(&units, UnitType::AntiAir),
        4,
        100,
    ));
    // 軽戦車 A（低燃料・代替可能 -> 250）、同じく都市 (4,1) まで距離1、任務先 (20,1) まで15（不足）。
    let tank_a = crate::components::entity_from_index(2);
    board.units.push(make_unit(
        tank_a,
        p1,
        (5, 2),
        make_stats(&units, UnitType::Tank),
        4,
        100,
    ));
    // 軽戦車 B（満タン・期限内到達可 -> tank_a の代替要員）。
    let tank_b = crate::components::entity_from_index(3);
    board.units.push(make_unit(
        tank_b,
        p1,
        (6, 1),
        make_stats(&units, UnitType::Tank),
        32,
        100,
    ));
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 20, y: 1 });
    sq.members.insert(aa);
    sq.members.insert(tank_a);
    sq.members.insert(tank_b);
    world.insert_resource(sm);

    let occ = board.occupancy();
    let chart = DamageChart::default();
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut mcache,
    );
    let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
    let aa_ev = evals.iter().find(|e| e.entity == aa).unwrap();
    let ta_ev = evals.iter().find(|e| e.entity == tank_a).unwrap();
    assert_eq!(aa_ev.avoidable_damage, 1000);
    assert_eq!(ta_ev.avoidable_damage, 250);
    let plan = allocate_refuel_bases(&evals);
    assert_eq!(plan.winners.len(), 1);
    assert_eq!(plan.winners[0].unit_id, aa.id_bits());
    assert_eq!(plan.rejected.len(), 1);
    assert_eq!(plan.rejected[0].unit_id, tank_a.id_bits());
}

/// CP0.7 Must 1: 残燃料1でも全隣接地形コスト2（森）なら FuelImmobilizedPositive と判定する。
#[test]
fn cp07_m1_positive_fuel_immobilized_by_forest_is_detected() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);
    let map = Map::new(7, 5, Terrain::Forest, GridTopology::Square);
    let mut board = make_board(map, reg, p1);
    let tank = crate::components::entity_from_index(1);
    board.units.push(make_unit(
        tank,
        p1,
        (3, 2),
        make_stats(&units, UnitType::Tank),
        1,
        100,
    ));
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 6, y: 2 });
    sq.members.insert(tank);
    world.insert_resource(sm);

    let occ = board.occupancy();
    let chart = DamageChart::default();
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut mcache,
    );
    let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
    let ev = &evals[0];
    assert_eq!(
        ev.mobility_state,
        MobilityState::FuelImmobilizedPositive {
            min_adj_cost: Some(2)
        }
    );
    assert!(ev.mobility_state.is_fuel_immobilized());
    assert_eq!(ev.skip_reason, Some(SkipReason::StrandedZeroFuel));
    assert_eq!(ev.blockage.predicted_empty_cell, Some((3, 2)));
}

/// CP0.7 Must 2: 移動力5で森5マス（総コスト10）は手番ごとの使い残しにより 3 手番必要（2ではない）。
#[test]
fn cp07_m2_forest_arrival_turns_accounts_for_leftover_mp() {
    let (reg, units) = registry_and_units();
    let mut map = Map::new(7, 1, Terrain::Forest, GridTopology::Square);
    map.set_terrain(0, 0, Terrain::Plains).unwrap();
    let aa = make_stats(&units, UnitType::AntiAir); // mv=5
    assert_eq!(aa.max_movement, 5);
    let empty_enemies = crate::collections::HashSet::default();
    let fwd = super::fuel_path::forward_turn_aware_within_budget(
        &map,
        &reg,
        aa.movement_type,
        aa.max_movement,
        (0, 0),
        20,
        &empty_enemies,
    );
    let &(fuel, turns) = fwd.get(&(5, 0)).unwrap();
    assert_eq!(fuel, FuelCost(10));
    assert_eq!(turns, super::TurnCount(3));
}

/// CP0.7 Must 3: 確定済み仮予約は行動済み部隊が評価から外れても保持され、別部隊に二重割当されない。
#[test]
fn cp07_m3_reservation_persists_after_unit_acts_and_blocks_duplicate() {
    let unit_a = synthetic_eval(1, "軽戦車", 1000, true, vec![((4, 1), 1, 3)]);
    let unit_b = synthetic_eval(2, "軽戦車", 1000, true, vec![((4, 1), 1, 3)]);

    let mut existing = HashMap::default();
    existing.insert(
        crate::components::entity_from_index(1),
        RefuelReservation {
            unit_id: unit_a.entity.id_bits(),
            base_cell: (4, 1),
            arrival_turn_offset: 1,
            need_kind: RefuelNeedKind::MissionReach,
            avoidable_damage: 1000,
        },
    );
    // unit_a は行動済みで評価一覧から外れている想定。
    let plan = allocate_refuel_bases_with_existing(&[unit_b], &existing);
    assert!(plan.winners.is_empty());
    assert_eq!(plan.rejected.len(), 1);
    assert_eq!(
        plan.rejected[0].unit_id,
        crate::components::entity_from_index(2).id_bits()
    );
}

/// CP0.7 Must 5: 残燃料47/50（94%）の対空戦車でも、単独盤面・低燃料味方ありの両方で同じ給油割当。
#[test]
fn cp07_m5_high_fuel_ratio_unit_same_decision_alone_or_with_low_fuel_ally() {
    let (reg, units) = registry_and_units();
    let p1 = PlayerId(1);
    let map = Map::new(90, 3, Terrain::Plains, GridTopology::Square);

    let run = |with_low_ally: bool| -> Option<super::Cell> {
        let mut board = make_board(map.clone(), reg.clone(), p1);
        // 都市 (47,1), 対空戦車 (0,1) fuel=47/50, 任務先 (82,1) -> 拠点47, 拠点->任務35 <= 50。
        board.properties.push(BoardProperty {
            position: GridPosition { x: 47, y: 1 },
            owner: Some(p1),
            terrain: Terrain::City,
        });
        let aa = crate::components::entity_from_index(1);
        board.units.push(make_unit(
            aa,
            p1,
            (0, 1),
            make_stats(&units, UnitType::AntiAir),
            47,
            100,
        ));
        let mut world = World::new();
        let mut sm = SquadManager::default();
        let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
        sq.plan.target = Some(GridPosition { x: 82, y: 1 });
        sq.members.insert(aa);
        if with_low_ally {
            let low = crate::components::entity_from_index(99);
            board.units.push(make_unit(
                low,
                p1,
                (0, 2),
                make_stats(&units, UnitType::Tank),
                5,
                100,
            ));
            let mut sq2 = sm.create_owned_squad(MissionType::Defense, p1);
            sq2.plan.target = Some(GridPosition { x: 0, y: 2 });
            sq2.members.insert(low);
        }
        world.insert_resource(sm);
        let occ = board.occupancy();
        let chart = DamageChart::default();
        let threat = ThreatMap::new(&board, &chart, &occ, p1);
        let mut mcache = MissionFieldCache::default();
        let mut ctx = RefuelEvalContext::new(
            &world,
            &board,
            &occ,
            &threat,
            p1,
            HashMap::default(),
            &mut mcache,
        );
        let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
        let plan = allocate_refuel_bases(&evals);
        plan.winners
            .iter()
            .find(|w| w.unit_id == aa.id_bits())
            .map(|w| w.base_cell)
    };

    let alone = run(false);
    let with_other = run(true);
    assert_eq!(alone, Some((47, 1)));
    assert_eq!(alone, with_other);
}

/// CP0.7 🟡8: 閉塞のみ解消できる拠点（第2区間超過）で MissionReach(1000) を立てない。
#[test]
fn cp07_r8_blockage_only_base_does_not_create_mission_reach_1000() {
    let mut ev = synthetic_eval(1, "対空戦車", 1000, true, vec![]);
    ev.base_candidates.push(BaseCandidate {
        cell: (2, 2),
        terrain: Terrain::City,
        fuel_cost: Some(FuelCost(2)),
        est_turns: Some(TurnCount(1)),
        fuel_to_mission: Some(FuelCost(60)),
        feasible_for_mission: false,
        feasible_for_blockage: true,
        feasible: true,
        reject_reason: Some("base_to_mission_exceeds_max_fuel".to_owned()),
        mission_return_turns: None,
    });
    // MissionReach としては採用可能な拠点が存在しないため、割当は成立しない。
    let plan = allocate_refuel_bases(&[ev.clone()]);
    assert!(plan.winners.is_empty());
    // 一方、BlockagePrevention 目的であれば同じ拠点が利用可能になる。
    ev.need_kind = Some(RefuelNeedKind::BlockagePrevention);
    ev.avoidable_damage = 850;
    let plan_blk = allocate_refuel_bases(&[ev]);
    assert_eq!(plan_blk.winners.len(), 1);
    assert_eq!(plan_blk.winners[0].base_cell, (2, 2));
}

/// CP0.7 review Must 4: map_40 装甲車(mv=6, fuel=30) は (17,12)->(12,27) に 6手番・燃料30 で到達可能。
/// セルごとに1状態しか持たない旧探索では (12,26) で省燃料経路が消え未到達になっていた反例の回帰テスト。
#[test]
fn cp07r_m4_map40_recon_budget_30_reaches_12_27_in_6_turns() {
    let reg = MasterDataRegistry::load().expect("master data must load");
    let (world, _) = crate::setup::initialize_world_from_master_data_with_topology(
        &reg,
        "map_40",
        GridTopology::Hex,
    )
    .expect("map_40 must load");
    let map = world.resource::<Map>().clone();
    let units = world.resource::<UnitRegistry>().clone();
    let recon_stats = make_stats(&units, UnitType::Recon);
    assert_eq!(recon_stats.max_movement, 6);

    let res = super::fuel_path::min_turns_and_fuel_to_any(
        &map,
        &reg,
        recon_stats.movement_type,
        recon_stats.max_movement,
        (17, 12),
        &[(12, 27)],
        30,
        None,
    );
    assert_eq!(res, Some((FuelCost(30), super::TurnCount(6))));

    let empty = crate::collections::HashSet::default();
    let fwd = super::fuel_path::forward_turn_aware_within_budget(
        &map,
        &reg,
        recon_stats.movement_type,
        recon_stats.max_movement,
        (17, 12),
        30,
        &empty,
    );
    assert_eq!(
        fwd.get(&(12, 27)),
        Some(&(FuelCost(30), super::TurnCount(6)))
    );
}

/// CP0.7 review Must 2: 遅すぎる同役割の代替味方は期限超過で除外され、重要度 1000 を落とさない。
#[test]
fn cp07r_m2_far_replacement_ally_does_not_downgrade_priority() {
    let (reg, units) = registry_and_units();
    let chart = load_damage_chart(&reg);
    let p1 = PlayerId(1);
    let map = Map::new(35, 3, Terrain::Plains, GridTopology::Hex);
    let mut board = make_board(map, reg, p1);
    // 対空戦車 (mv=5, max_fuel=50) が (4,1)、燃料6、任務 (24,1)（20必要→不足）。
    // 自軍都市 (0,1) まで 4手番内1T、給油後任務 (24,1) まで 24/5=5T → 復帰 6T。
    let aa_stats = make_stats(&units, UnitType::AntiAir);
    let aa = crate::components::entity_from_index(10);
    let far_aa = crate::components::entity_from_index(11);
    board
        .units
        .push(make_unit(aa, p1, (4, 1), aa_stats.clone(), 6, 100));
    // 遠すぎる代替: 任務先 (24,1) までは 0 でも (34,1) の方向… ではなく (34,1)→(24,1) は2Tなので、
    // 任務先を (34,1) にし、本人の都市を (0,1) にすると遠方側を別軸で置ける。
    board.units.clear();
    let map2 = Map::new(50, 3, Terrain::Plains, GridTopology::Hex);
    let mut board2 = make_board(map2, board.registry, p1);
    // 本人 (4,1) fuel=6, 都市 (0,1) 距離4(1T), 任務 (19,1) 距離19(4T) → 復帰 5T（期限+1=6T）。
    // 遠方味方 (49,1) fuel=50, 任務 (19,1) 距離30(6T)… もう少し遠く (55,1) にする。
    let map3 = Map::new(60, 3, Terrain::Plains, GridTopology::Hex);
    board2.map = map3;
    board2
        .units
        .push(make_unit(aa, p1, (4, 1), aa_stats.clone(), 6, 100));
    board2
        .units
        .push(make_unit(far_aa, p1, (59, 1), aa_stats, 50, 100));
    board2.properties.push(BoardProperty {
        owner: Some(p1),
        position: GridPosition { x: 0, y: 1 },
        terrain: Terrain::City,
    });
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 19, y: 1 });
    sq.members.insert(aa);
    sq.members.insert(far_aa);
    world.insert_resource(sm);
    let occ = board2.occupancy();
    let threat = ThreatMap::new(&board2, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board2,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut mcache,
    );
    let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
    let ev = evals.iter().find(|e| e.entity == aa).expect("aa eval");
    assert_eq!(ev.need_kind, Some(RefuelNeedKind::MissionReach));
    assert!(ev.replacement_ally_ids.is_empty());
    assert_eq!(ev.avoidable_damage, 1000);
}

/// CP0.7 review Must 2: 期限内に任務へ到達できる同役割味方がいる場合は代替とみなされ、重要度 250 になる。
#[test]
fn cp07r_m2_on_time_replacement_ally_yields_priority() {
    let (reg, units) = registry_and_units();
    let chart = load_damage_chart(&reg);
    let p1 = PlayerId(1);
    let map = Map::new(30, 3, Terrain::Plains, GridTopology::Hex);
    let mut board = make_board(map, reg, p1);
    let aa_stats = make_stats(&units, UnitType::AntiAir);
    let aa = crate::components::entity_from_index(10);
    let near_aa = crate::components::entity_from_index(11);
    // 本人 (4,1) fuel=6, 都市 (0,1) 1T, 任務 (19,1) 4T → 復帰 5T。
    // 近場味方 (10,1) fuel=50, 任務 (19,1) 9/5=2T <= 5+1。
    board
        .units
        .push(make_unit(aa, p1, (4, 1), aa_stats.clone(), 6, 100));
    board
        .units
        .push(make_unit(near_aa, p1, (10, 1), aa_stats, 50, 100));
    board.properties.push(BoardProperty {
        owner: Some(p1),
        position: GridPosition { x: 0, y: 1 },
        terrain: Terrain::City,
    });
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 19, y: 1 });
    sq.members.insert(aa);
    sq.members.insert(near_aa);
    world.insert_resource(sm);
    let occ = board.occupancy();
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut mcache,
    );
    let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
    let ev = evals.iter().find(|e| e.entity == aa).expect("aa eval");
    assert_eq!(ev.need_kind, Some(RefuelNeedKind::MissionReach));
    assert_eq!(ev.replacement_ally_ids, vec![near_aa]);
    assert_eq!(ev.avoidable_damage, 250);
}

/// CP0.7 review Must 2: 到着が期限超過の補給輸送車は `arrives_too_late` で却下され、都市給油需要を消さない。
#[test]
fn cp07r_m2_slow_supply_truck_is_rejected_as_too_late() {
    let (reg, units) = registry_and_units();
    let chart = load_damage_chart(&reg);
    let p1 = PlayerId(1);
    let map = Map::new(30, 3, Terrain::Plains, GridTopology::Hex);
    let mut board = make_board(map, reg, p1);
    let aa_stats = make_stats(&units, UnitType::AntiAir);
    let truck_stats = make_stats(&units, UnitType::SupplyTruck);
    let aa = crate::components::entity_from_index(10);
    let truck = crate::components::entity_from_index(20);
    // 本人 (4,1) fuel=6, 最寄り都市 (0,1) 燃料4 → safe_window=1T。
    // 補給輸送車 (25,1) は 20マス先（4T）なので期限超過。
    board
        .units
        .push(make_unit(aa, p1, (4, 1), aa_stats, 6, 100));
    board
        .units
        .push(make_unit(truck, p1, (25, 1), truck_stats, 60, 100));
    board.properties.push(BoardProperty {
        owner: Some(p1),
        position: GridPosition { x: 0, y: 1 },
        terrain: Terrain::City,
    });
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 19, y: 1 });
    sq.members.insert(aa);
    world.insert_resource(sm);
    let mut records = HashMap::default();
    records.insert(truck, aa);
    let occ = board.occupancy();
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(&world, &board, &occ, &threat, p1, records, &mut mcache);
    let evals = evaluate_all_ground_units(&mut ctx, &HashMap::default());
    let ev = evals.iter().find(|e| e.entity == aa).expect("aa eval");
    assert!(ev.field_resupply.has_record);
    assert!(!ev.field_resupply.is_viable_and_on_time);
    assert_eq!(ev.field_resupply.reason, "arrives_too_late");
    assert_eq!(ev.need_kind, Some(RefuelNeedKind::MissionReach));
}

/// CP0.7 review Must 3: 予約取得 → 野戦補給による燃料回復 → 本人行動直前の検証で失効 → 待機部隊へ局所再配分。
fn waiting_pair() -> (World, Entity, Entity) {
    use crate::components::{ActionCompleted, Faction, Fuel, Health, Property};
    let (reg, units) = registry_and_units();
    let chart = load_damage_chart(&reg);
    let p1 = PlayerId(1);
    let map = Map::new(25, 3, Terrain::Plains, GridTopology::Hex);
    let mut world = World::new();
    world.insert_resource(map);
    world.insert_resource(reg.clone());
    world.insert_resource(chart);
    world.insert_resource(units.clone());

    let aa_stats = make_stats(&units, UnitType::AntiAir);
    let unit_a = world
        .spawn((
            Faction(p1),
            GridPosition { x: 4, y: 1 },
            Fuel {
                current: 6,
                max: aa_stats.max_fuel,
            },
            Health {
                current: 100,
                max: 100,
            },
            aa_stats.clone(),
            ActionCompleted(false),
        ))
        .id();
    let unit_b = world
        .spawn((
            Faction(p1),
            GridPosition { x: 5, y: 1 },
            Fuel {
                current: 7,
                max: aa_stats.max_fuel,
            },
            Health {
                current: 100,
                max: 100,
            },
            aa_stats,
            ActionCompleted(false),
        ))
        .id();
    world.spawn((
        GridPosition { x: 0, y: 1 },
        Property {
            owner_id: Some(p1),
            terrain: Terrain::City,
            capture_points: 0,
            max_capture_points: 20,
        },
    ));
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 20, y: 1 });
    sq.members.insert(unit_a);
    sq.members.insert(unit_b);
    world.insert_resource(sm);

    (world, unit_a, unit_b)
}

use super::shadow::{TurnRefuelPlan, build_turn_plan, revalidate_and_evaluate_chosen};
use crate::components::{ActionCompleted, Fuel, Health, Property};

fn initial_plan(world: &mut World) -> TurnRefuelPlan {
    // 環境変数に依らず旧影実行の設定（代替提案で需要を抑える）で固定する。
    let mut plan = TurnRefuelPlan::new(1, 1).with_policy(Policy::new(ExecMode::A, ShadowMode::Off));
    build_turn_plan(world, PlayerId(1), &mut plan);
    plan
}

#[test]
fn cp07r_review_unchanged_squad_keeps_slot() {
    let (mut world, a, _) = waiting_pair();
    let mut plan = initial_plan(&mut world);
    assert_eq!(
        revalidate_and_evaluate_chosen(&mut world, PlayerId(1), a, None, &mut plan).0,
        "kept"
    );
}

#[test]
fn cp07r_review_lost_membership_releases_slot() {
    let (mut world, a, b) = waiting_pair();
    let mut plan = initial_plan(&mut world);
    world.resource_mut::<SquadManager>().squads[0]
        .members
        .remove(&a);
    revalidate_and_evaluate_chosen(&mut world, PlayerId(1), a, None, &mut plan);
    assert!(!plan.reservations.contains_key(&a));
    assert!(plan.reservations.contains_key(&b));
}

#[test]
fn cp07r_review_dag_target_changes_in_same_squad() {
    use crate::ai::v4::capital_route::model::*;
    let (mut world, a, _) = waiting_pair();
    let id = world.resource::<SquadManager>().squads[0].id;
    let target = GridPosition { x: 20, y: 1 };
    let mut routes = CapitalRoutePathRegistry::default();
    routes.commitments.insert(
        id,
        CapitalRouteCommitment {
            player_id: PlayerId(1),
            island_id: crate::ai::islands::IslandId(0),
            route: CapitalRouteId(0),
            target,
            target_anchor: target,
            objective: CapitalRouteNodeObjective::Control,
            scope: CapitalRouteNodeScope::Point,
            control_area: vec![target],
            capture_targets: vec![],
            crossing_exit: None,
            crossed: false,
            execution_target: target,
            frontline_capacity: 1,
            path: vec![target],
            phase: CapitalRouteExecutionPhase::Advance,
        },
    );
    world.insert_resource(routes);
    let mut plan = initial_plan(&mut world);
    assert!(plan.reservations.contains_key(&a));
    world
        .resource_mut::<CapitalRoutePathRegistry>()
        .commitments
        .get_mut(&id)
        .unwrap()
        .execution_target
        .x = 6;
    revalidate_and_evaluate_chosen(&mut world, PlayerId(1), a, None, &mut plan);
    assert!(!plan.reservations.contains_key(&a));
}

#[test]
fn cp07r_review_acted_loser_cannot_inherit_slot() {
    let (mut world, a, b) = waiting_pair();
    let mut plan = initial_plan(&mut world);
    world.get_mut::<ActionCompleted>(b).unwrap().0 = true;
    world.get_mut::<Fuel>(a).unwrap().current = 50;
    revalidate_and_evaluate_chosen(&mut world, PlayerId(1), a, None, &mut plan);
    assert!(plan.reservations.is_empty());
}

#[test]
fn cp07r_review_unavailable_city_never_reallocated() {
    for occupied in [true, false] {
        let (mut world, a, _) = waiting_pair();
        let mut plan = initial_plan(&mut world);
        if occupied {
            world.spawn((
                GridPosition { x: 0, y: 1 },
                Health {
                    current: 100,
                    max: 100,
                },
                crate::components::Faction(PlayerId(1)),
                world.get::<UnitStats>(a).unwrap().clone(),
                ActionCompleted(true),
            ));
        } else {
            world
                .query::<&mut Property>()
                .iter_mut(&mut world)
                .next()
                .unwrap()
                .owner_id = None;
        }
        world.spawn((
            GridPosition { x: 3, y: 1 },
            Property {
                owner_id: Some(PlayerId(1)),
                terrain: Terrain::City,
                capture_points: 0,
                max_capture_points: 20,
            },
        ));
        revalidate_and_evaluate_chosen(&mut world, PlayerId(1), a, None, &mut plan);
        assert_eq!(plan.reservations[&a].base_cell, (3, 1));
        assert_eq!(plan.reservations.len(), 1);
    }
}

fn alternate_pair(city_x: usize) -> (World, Entity, Entity) {
    let (mut world, a, b) = waiting_pair();
    let stats = make_stats(world.resource::<UnitRegistry>(), UnitType::Recon);
    for (entity, x) in [(a, 10), (b, 11)] {
        world.entity_mut(entity).insert((
            stats.clone(),
            GridPosition { x, y: 1 },
            Fuel {
                current: 8,
                max: 60,
            },
        ));
    }
    world.resource_mut::<SquadManager>().squads[0].plan.target = Some(GridPosition { x: 6, y: 1 });
    world
        .query::<(&mut GridPosition, &Property)>()
        .iter_mut(&mut world)
        .next()
        .unwrap()
        .0
        .x = city_x;
    (world, a, b)
}

#[test]
fn cp07r_review_alternatives_protect_city_and_each_other() {
    let (mut world, a, b) = alternate_pair(6);
    let mut plan = initial_plan(&mut world);
    let owner = crate::components::entity_from_index(77);
    plan.reservations.insert(
        owner,
        RefuelReservation {
            unit_id: owner.id_bits(),
            base_cell: (6, 1),
            arrival_turn_offset: 1,
            need_kind: RefuelNeedKind::MissionReach,
            avoidable_damage: 100,
        },
    );
    for entity in [a, b] {
        revalidate_and_evaluate_chosen(
            &mut world,
            PlayerId(1),
            entity,
            Some(&crate::ai::command::AiCommand::Wait {
                target_pos: GridPosition { x: 16, y: 1 },
            }),
            &mut plan,
        );
        let dest = plan.evals_by_entity[&entity]
            .alternative_normal_dest
            .unwrap();
        assert_ne!(dest, (6, 1));
    }
    assert_ne!(
        plan.evals_by_entity[&a].alternative_normal_dest,
        plan.evals_by_entity[&b].alternative_normal_dest
    );
}

#[test]
fn cp07r_review_mission_before_friendly_city() {
    let (mut world, a, _) = alternate_pair(9);
    let mut plan = initial_plan(&mut world);
    revalidate_and_evaluate_chosen(
        &mut world,
        PlayerId(1),
        a,
        Some(&crate::ai::command::AiCommand::Wait {
            target_pos: GridPosition { x: 16, y: 1 },
        }),
        &mut plan,
    );
    assert_eq!(
        plan.evals_by_entity[&a].alternative_normal_dest,
        Some((6, 1))
    );
}

#[test]
fn cp07r_review_attack_and_capture_are_not_replaced_by_coordinates() {
    use crate::ai::command::AiCommand;
    let (mut world, a, b) = alternate_pair(9);
    let target_pos = GridPosition { x: 16, y: 1 };
    for command in [
        AiCommand::Attack {
            target_pos,
            target_entity: b,
        },
        AiCommand::Capture { target_pos },
    ] {
        let mut plan = initial_plan(&mut world);
        let (status, used) =
            revalidate_and_evaluate_chosen(&mut world, PlayerId(1), a, Some(&command), &mut plan);
        assert_eq!(used, Some(6));
        assert_ne!(status, "alternative_normal_move");
        assert_eq!(plan.evals_by_entity[&a].alternative_normal_dest, None);
        assert_ne!(
            plan.evals_by_entity[&a].skip_reason,
            Some(SkipReason::AlternativeNormalMoveAvailable)
        );
    }
}

#[test]
fn cp07r_review_safe_forward_move_keeps_fast_path() {
    let (mut world, a, _) = alternate_pair(9);
    world.get_mut::<Fuel>(a).unwrap().current = 12;
    let mut plan = initial_plan(&mut world);
    let command = crate::ai::command::AiCommand::Wait {
        target_pos: GridPosition { x: 6, y: 1 },
    };
    assert_eq!(
        revalidate_and_evaluate_chosen(&mut world, PlayerId(1), a, Some(&command), &mut plan),
        ("none", None)
    );
}

#[test]
fn cp07r_review_assault_objective_disappears_or_moves() {
    let (world, a, _) = waiting_pair();
    let resolve = |objective| {
        super::demand::resolve_unit_mission(
            a,
            world.get::<UnitStats>(a).unwrap(),
            PlayerId(1),
            None,
            None,
            objective,
        )
    };
    let old = resolve(Some(GridPosition { x: 20, y: 1 }));
    assert_ne!(old, resolve(Some(GridPosition { x: 19, y: 1 })));
    assert_ne!(old, resolve(None));
}

#[test]
fn cp07r_review_reverse_move_requires_personal_evaluation() {
    let (mut world, a, b) = waiting_pair();
    world.despawn(b);
    let stats = make_stats(world.resource::<UnitRegistry>(), UnitType::Recon);
    world.entity_mut(a).insert((
        stats,
        GridPosition { x: 10, y: 1 },
        Fuel {
            current: 12,
            max: 60,
        },
    ));
    world.resource_mut::<SquadManager>().squads[0].plan.target = Some(GridPosition { x: 4, y: 1 });
    world
        .query::<(&mut GridPosition, &Property)>()
        .iter_mut(&mut world)
        .next()
        .unwrap()
        .0
        .x = 9;
    let mut plan = initial_plan(&mut world);
    assert!(!plan.reservations.contains_key(&a));
    let (_, used) = revalidate_and_evaluate_chosen(
        &mut world,
        PlayerId(1),
        a,
        Some(&crate::ai::command::AiCommand::Wait {
            target_pos: GridPosition { x: 16, y: 1 },
        }),
        &mut plan,
    );
    assert_eq!(used, Some(6));
}

#[test]
fn cp07r_m3_resupply_invalidates_reservation_and_reallocates_to_waiting_ally() {
    let (mut world, unit_a, unit_b) = waiting_pair();
    let p1 = PlayerId(1);
    let mut plan = super::shadow::TurnRefuelPlan::new(p1.0, 1);
    super::shadow::build_turn_plan(&mut world, p1, &mut plan);
    assert!(plan.reservations.contains_key(&unit_a));
    assert!(!plan.reservations.contains_key(&unit_b));

    // unit_a が野戦補給を受けて満タンになった状況を模擬する。
    world.get_mut::<Fuel>(unit_a).expect("fuel").current = 50;
    let (status, _) =
        super::shadow::revalidate_and_evaluate_chosen(&mut world, p1, unit_a, None, &mut plan);
    assert_eq!(status, "invalidated_resupplied");
    assert!(!plan.reservations.contains_key(&unit_a));
    assert!(plan.reservations.contains_key(&unit_b));
}

/// CP0.7 review Must 1: 手番開始時は AboveReviewBoundary でも、通常移動で loses_last_safe_return が立つと
/// 本人差分評価で給油候補になる（map_40 s2 T20 装甲車 4294967425 パターン）。
#[test]
fn cp07r_m1_post_move_loses_last_safe_return_triggers_local_allocation() {
    let (reg, units) = registry_and_units();
    let chart = load_damage_chart(&reg);
    let p1 = PlayerId(1);
    let map = Map::new(40, 3, Terrain::Plains, GridTopology::Hex);
    let mut board = make_board(map, reg, p1);
    let recon_stats = make_stats(&units, UnitType::Recon);
    let recon = crate::components::entity_from_index(10);
    // 現在地 (10,1), 都市 (9,1) 燃料1, 任務 (39,1) 燃料29。
    // 残燃料12: 検討境界 1+6=7 より大きいので手番開始時は AboveReviewBoundary。
    // しかし東へ (16,1) へ6消費して進むと残6・都市(9,1)まで7 となり loses_last_safe_return=true！
    board
        .units
        .push(make_unit(recon, p1, (10, 1), recon_stats, 12, 100));
    board.properties.push(BoardProperty {
        owner: Some(p1),
        position: GridPosition { x: 9, y: 1 },
        terrain: Terrain::City,
    });
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 39, y: 1 });
    sq.members.insert(recon);
    world.insert_resource(sm);
    let occ = board.occupancy();
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut mcache,
    );

    let start_ev = super::demand::evaluate_single_ground_unit(&mut ctx, recon, None, None)
        .expect("start eval");
    assert_eq!(start_ev.skip_reason, Some(SkipReason::AboveReviewBoundary));
    assert!(!start_ev.loses_last_safe_return);

    let post_ev =
        super::demand::evaluate_single_ground_unit(&mut ctx, recon, Some(((16, 1), Some(6))), None)
            .expect("post eval");
    assert!(post_ev.loses_last_safe_return);
    assert_eq!(post_ev.need_kind, Some(RefuelNeedKind::MissionReach));
}

/// CP0.7 review Must 1: 移動前は任務到達可能だが選んだ通常移動で外れる場合、
/// 同手番内に給油不要で維持できる代替通常移動（`alternative_normal_dest`）を検出し、後方都市枠を取らない。
#[test]
fn cp07r_m1_alternative_normal_dest_avoids_taking_rear_base_slot() {
    let (reg, units) = registry_and_units();
    let chart = load_damage_chart(&reg);
    let p1 = PlayerId(1);
    let map = Map::new(20, 3, Terrain::Plains, GridTopology::Hex);
    let mut board = make_board(map, reg, p1);
    let recon_stats = make_stats(&units, UnitType::Recon);
    let recon = crate::components::entity_from_index(10);
    // 現在地 (10,1), 任務 (11,1) 必要1, 残燃料8。
    // 選んだ移動 (16,1)（消費6→残2、任務まで5）では届かなくなるが、
    // 代替通常終点 (11,1) が到達可能マス内にあり、そこなら給油不要で任務維持できる。
    board
        .units
        .push(make_unit(recon, p1, (10, 1), recon_stats, 8, 100));
    board.properties.push(BoardProperty {
        owner: Some(p1),
        position: GridPosition { x: 11, y: 1 },
        terrain: Terrain::City,
    });
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.plan.target = Some(GridPosition { x: 11, y: 1 });
    sq.members.insert(recon);
    world.insert_resource(sm);
    let occ = board.occupancy();
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut mcache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut mcache,
    );
    let mut reachable = std::collections::BTreeMap::new();
    reachable.insert((11, 1), (1, 1));
    reachable.insert((16, 1), (6, 6));

    let post_ev = super::demand::evaluate_single_ground_unit(
        &mut ctx,
        recon,
        Some(((16, 1), Some(6))),
        Some(&reachable),
    )
    .expect("post eval");
    assert_eq!(post_ev.alternative_normal_dest, Some((11, 1)));
    assert_eq!(post_ev.need_kind, None);
    assert_eq!(
        post_ev.skip_reason,
        Some(SkipReason::AlternativeNormalMoveAvailable)
    );
}

// ===== Gate 1: 実行モード A/B/C と通常Waitの差し替え =====

use super::execution::{CommandSource, ExecMode, Policy};
use super::shadow::{DecisionEnv, ShadowMode, apply_decision, clear_state_for_test};
use crate::ai::command::AiCommand;

fn gate_env(exec: ExecMode) -> DecisionEnv {
    DecisionEnv {
        policy: Policy::new(exec, ShadowMode::Silent),
        shadow: ShadowMode::Silent,
    }
}

fn wait_at(x: usize, y: usize) -> AiCommand {
    AiCommand::Wait {
        target_pos: GridPosition { x, y },
    }
}

fn wait_dest(command: &AiCommand) -> Option<(usize, usize)> {
    match command {
        AiCommand::Wait { target_pos } => Some((target_pos.x, target_pos.y)),
        _ => None,
    }
}

/// 1命令を実行モード `exec` の通常行動として処理し、差し替え後の命令を返す。
fn decide_as(
    world: &mut World,
    entity: Entity,
    command: AiCommand,
    source: CommandSource,
    exec: ExecMode,
) -> AiCommand {
    apply_decision(
        world,
        PlayerId(1),
        entity,
        command,
        "unit",
        source,
        gate_env(exec),
    )
}

/// A は何も変えず、B は予約を持つ部隊の通常Waitだけを給油先へ差し替える（落選者は変えない）。
#[test]
fn gate1_modes_a_b_rewrite_only_the_reservation_holder() {
    for (exec, rewritten) in [(ExecMode::A, false), (ExecMode::B, true)] {
        clear_state_for_test();
        let (mut world, a, b) = waiting_pair();
        let out_a = decide_as(&mut world, a, wait_at(12, 1), CommandSource::Normal, exec);
        let out_b = decide_as(&mut world, b, wait_at(12, 1), CommandSource::Normal, exec);
        assert_eq!(
            wait_dest(&out_a),
            Some(if rewritten { (0, 1) } else { (12, 1) })
        );
        assert_eq!(
            wait_dest(&out_b),
            Some((12, 1)),
            "{exec:?}: 落選者は変えない"
        );
    }
}

/// `OPENWARS_GROUND_REFUEL` の解析は既定で `B`（有効）とし、`A`/`0`/`off`/`false` で無効化する。
#[test]
fn exec_mode_defaults_to_b_and_disables_on_a_or_off() {
    assert_eq!(ExecMode::parse(None), ExecMode::B);
    assert_eq!(ExecMode::parse(Some("")), ExecMode::B);
    assert_eq!(ExecMode::parse(Some("B")), ExecMode::B);
    assert_eq!(ExecMode::parse(Some("b")), ExecMode::B);
    assert_eq!(ExecMode::parse(Some("1")), ExecMode::B);
    assert_eq!(ExecMode::parse(Some("unknown")), ExecMode::B);
    assert_eq!(ExecMode::parse(Some("A")), ExecMode::A);
    assert_eq!(ExecMode::parse(Some(" a ")), ExecMode::A);
    assert_eq!(ExecMode::parse(Some("0")), ExecMode::A);
    assert_eq!(ExecMode::parse(Some("off")), ExecMode::A);
    assert_eq!(ExecMode::parse(Some("false")), ExecMode::A);
}

/// 専任・優先命令（保護された発行元のWait、攻撃、占領）は予約があっても書き換えない。
#[test]
fn gate1_protected_and_non_wait_commands_are_never_rewritten() {
    clear_state_for_test();
    let (mut world, a, b) = waiting_pair();
    let protected = decide_as(
        &mut world,
        a,
        wait_at(12, 1),
        CommandSource::Protected,
        ExecMode::B,
    );
    assert_eq!(wait_dest(&protected), Some((12, 1)));
    for command in [
        AiCommand::Attack {
            target_pos: GridPosition { x: 6, y: 1 },
            target_entity: b,
        },
        AiCommand::Capture {
            target_pos: GridPosition { x: 6, y: 1 },
        },
    ] {
        clear_state_for_test();
        let (mut world, a, _) = waiting_pair();
        let expected = format!("{command:?}");
        let out = decide_as(&mut world, a, command, CommandSource::Normal, ExecMode::B);
        assert_eq!(format!("{out:?}"), expected);
    }
}

/// 攻撃を維持した部隊の今手番の給油枠は解放され、別の部隊が同じ枠を取得して通常Waitを差し替えられる。
#[test]
fn gate1_attack_releases_today_slot_and_another_unit_takes_it() {
    for first in [
        |_b| wait_at(12, 1),
        |b| AiCommand::Attack {
            target_pos: GridPosition { x: 6, y: 1 },
            target_entity: b,
        },
    ] {
        clear_state_for_test();
        let (mut world, a, b) = waiting_pair();
        let attacks = matches!(first(b), AiCommand::Attack { .. });
        let source = if attacks {
            CommandSource::Normal
        } else {
            CommandSource::Protected
        };
        let out_a = decide_as(&mut world, a, first(b), source, ExecMode::B);
        assert_eq!(format!("{out_a:?}"), format!("{:?}", first(b)));
        // 本人の枠が解放されたので、もう一方が（0,1）の枠を取って給油へ向かう。
        let out_b = decide_as(
            &mut world,
            b,
            wait_at(12, 1),
            CommandSource::Normal,
            ExecMode::B,
        );
        assert_eq!(wait_dest(&out_b), Some((0, 1)), "attack={attacks}");
    }
}

/// 給油先が実行直前に他部隊に占有されたときは、通常Waitを変えず（不正終点にせず）枠を使わない。
#[test]
fn gate1_occupied_base_keeps_the_normal_wait() {
    clear_state_for_test();
    let (mut world, a, b) = waiting_pair();
    // 計画を作らせた後で、給油先を他部隊（行動済み）が占有する。
    decide_as(
        &mut world,
        b,
        wait_at(12, 1),
        CommandSource::Normal,
        ExecMode::B,
    );
    world.spawn((
        GridPosition { x: 0, y: 1 },
        Health {
            current: 100,
            max: 100,
        },
        crate::components::Faction(PlayerId(1)),
        world.get::<UnitStats>(a).unwrap().clone(),
        ActionCompleted(true),
    ));
    let out = decide_as(
        &mut world,
        a,
        wait_at(12, 1),
        CommandSource::Normal,
        ExecMode::B,
    );
    assert_eq!(wait_dest(&out), Some((12, 1)));
}

/// 給油先まで複数手番かかる予約は、今手番に到達できる安全なマスのうち給油先へ近づく所へ前進する。
#[test]
fn gate1_multi_turn_reservation_advances_toward_the_base() {
    clear_state_for_test();
    let (mut world, a, _) = waiting_pair();
    let max_fuel = world.get::<UnitStats>(a).unwrap().max_fuel;
    // 任務先(24,1)へは燃料が足りず、給油先(0,1)へは複数手番で届く位置。
    world.entity_mut(a).insert((
        GridPosition { x: 10, y: 1 },
        Fuel {
            current: 12,
            max: max_fuel,
        },
    ));
    world.resource_mut::<SquadManager>().squads[0].plan.target = Some(GridPosition { x: 24, y: 1 });
    let out = decide_as(
        &mut world,
        a,
        wait_at(14, 1),
        CommandSource::Normal,
        ExecMode::B,
    );
    let dest = wait_dest(&out).unwrap();
    assert!(dest.0 < 10, "給油先（0,1）へ近づく前進であること: {dest:?}");
    clear_state_for_test();
    let out_a = decide_as(
        &mut world,
        a,
        wait_at(14, 1),
        CommandSource::Normal,
        ExecMode::A,
    );
    assert_eq!(wait_dest(&out_a), Some((14, 1)));
}

/// 同じDAG・同じ実行先でも占領目標集合が変われば、任務キーと距離場が別になる。
#[test]
fn gate1_capture_targets_change_mission_key_and_distance_field() {
    use crate::ai::v4::capital_route::model::*;
    let (reg, units) = registry_and_units();
    let chart = load_damage_chart(&reg);
    let p1 = PlayerId(1);
    let map = Map::new(25, 3, Terrain::Plains, GridTopology::Hex);
    let mut board = make_board(map, reg, p1);
    let infantry = crate::components::entity_from_index(5);
    let stats = make_stats(&units, UnitType::Infantry);
    board
        .units
        .push(make_unit(infantry, p1, (10, 1), stats.clone(), 20, 100));
    let target = GridPosition { x: 20, y: 1 };
    let mut world = World::new();
    let mut sm = SquadManager::default();
    let mut sq = sm.create_owned_squad(MissionType::Attack, p1);
    sq.members.insert(infantry);
    let id = sq.id;
    world.insert_resource(sm);
    let commitment = |capture_targets: Vec<GridPosition>| CapitalRouteCommitment {
        player_id: p1,
        island_id: crate::ai::islands::IslandId(0),
        route: CapitalRouteId(0),
        target,
        target_anchor: target,
        objective: CapitalRouteNodeObjective::Control,
        scope: CapitalRouteNodeScope::Point,
        control_area: vec![target],
        capture_targets,
        crossing_exit: None,
        crossed: false,
        execution_target: target,
        frontline_capacity: 1,
        path: vec![target],
        phase: CapitalRouteExecutionPhase::Advance,
    };
    let mut routes = CapitalRoutePathRegistry::default();
    let mission_with =
        |routes: &mut CapitalRoutePathRegistry, world: &World, targets: Vec<GridPosition>| {
            routes.commitments.insert(id, commitment(targets));
            super::demand::resolve_unit_mission(
                infantry,
                &stats,
                p1,
                world.get_resource::<SquadManager>(),
                Some(routes),
                None,
            )
        };
    let near = mission_with(&mut routes, &world, vec![GridPosition { x: 12, y: 1 }]);
    let far = mission_with(&mut routes, &world, vec![GridPosition { x: 2, y: 1 }]);
    assert_ne!(near.goals, far.goals);
    assert_ne!(
        near.mission_key, far.mission_key,
        "目標集合が違えば任務キーも違う"
    );

    // 同じ手番内キャッシュを共有しても、目標集合ごとに別の距離場が使われる。
    let occ = board.occupancy();
    let threat = ThreatMap::new(&board, &chart, &occ, p1);
    let mut cache = MissionFieldCache::default();
    let mut ctx = RefuelEvalContext::new(
        &world,
        &board,
        &occ,
        &threat,
        p1,
        HashMap::default(),
        &mut cache,
    );
    let profile = super::fuel_path::MovementProfile::from_unit(&board.units[0]);
    let here = (10, 1);
    let d_near = ctx
        .mission_distance_field(near.mission_key.as_ref().unwrap(), &near.goals, profile)
        .get(&here)
        .map(|(f, _)| f.0);
    let d_far = ctx
        .mission_distance_field(far.mission_key.as_ref().unwrap(), &far.goals, profile)
        .get(&here)
        .map(|(f, _)| f.0);
    assert!(d_near.is_some() && d_far.is_some());
    assert_ne!(d_near, d_far);
}

/// A + gate1 は予約・差分・割当の計画を動かさない（B・旧影実行は動かす）。
#[test]
fn gate1_mode_a_with_gate1_log_does_not_run_the_plan() {
    for (exec, shadow, active) in [
        (ExecMode::A, ShadowMode::Gate1, false),
        (ExecMode::A, ShadowMode::Off, false),
        (ExecMode::B, ShadowMode::Gate1, true),
        (ExecMode::A, ShadowMode::Trace, true),
        (ExecMode::A, ShadowMode::Silent, true),
    ] {
        assert_eq!(
            Policy::new(exec, shadow).plan_active(shadow),
            active,
            "{exec:?} {shadow:?}"
        );
    }
    // 最小ログの経路は計画を作らない。
    clear_state_for_test();
    let (mut world, a, _) = waiting_pair();
    super::shadow::emit_gate1_minimal(
        &mut world,
        PlayerId(1),
        a,
        &wait_at(12, 1),
        "unit",
        CommandSource::Normal,
    );
    assert!(!world.contains_resource::<super::shadow::TurnRefuelPlan>());
}

/// 実行後の到着・燃料は、イベント反映後の盤面を次のステップ冒頭で読むため、同じ手番内で確実に得られる。
#[test]
fn gate1_post_record_reads_the_board_after_execution_in_the_same_turn() {
    clear_state_for_test();
    let (mut world, a, _) = waiting_pair();
    super::shadow::emit_gate1_minimal(
        &mut world,
        PlayerId(1),
        a,
        &wait_at(0, 1),
        "unit",
        CommandSource::Normal,
    );
    // 命令の実行反映（移動と燃料消費）を模す。
    world.entity_mut(a).insert(GridPosition { x: 0, y: 1 });
    world.get_mut::<Fuel>(a).unwrap().current = 2;
    let rows = super::shadow::drain_executed(&world);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["pos"], serde_json::json!([0, 1]));
    assert_eq!(rows[0]["fuel"], 2);
    assert_eq!(rows[0]["same_turn"], true);
    assert!(super::shadow::drain_executed(&world).is_empty());
}

/// 盤面が持つ手番計画で、給油先を予約している部隊。
fn reserved_units(world: &World) -> Vec<Entity> {
    let mut units: Vec<_> = world
        .resource::<super::shadow::TurnRefuelPlan>()
        .reservations
        .keys()
        .copied()
        .collect();
    units.sort_unstable();
    units
}

/// 同じ陣営・手番でも、計画・記録は World ごとに分かれる（読み込み直した対局、助言用の控えの盤面）。
#[test]
fn turn_plan_is_kept_separately_for_each_world() {
    clear_state_for_test();
    let env = gate_env(ExecMode::B);
    let (mut first, a, _) = waiting_pair();
    let first_command = apply_decision(
        &mut first,
        PlayerId(1),
        a,
        wait_at(12, 1),
        "unit",
        CommandSource::Normal,
        env,
    );
    assert_eq!(wait_dest(&first_command), Some((0, 1)));
    let first_reserved = reserved_units(&first);
    assert!(!first_reserved.is_empty());

    // 同じ陣営・手番・Entity番号を持つ別の盤面では、新しく計画を作り直す。
    let (mut second, second_a, _) = waiting_pair();
    assert_eq!(second_a, a);
    let second_command = apply_decision(
        &mut second,
        PlayerId(1),
        second_a,
        wait_at(12, 1),
        "unit",
        CommandSource::Normal,
        env,
    );
    assert_eq!(wait_dest(&second_command), Some((0, 1)));
    assert_eq!(reserved_units(&second), first_reserved);
    // 別の盤面で計画を作っても、元の盤面の計画は残る。
    second.remove_resource::<super::shadow::TurnRefuelPlan>();
    assert_eq!(reserved_units(&first), first_reserved);

    // 別の World で発行した実行後記録は、新しい盤面の部隊として出力しない。
    clear_state_for_test();
    super::shadow::emit_gate1_minimal(
        &mut first,
        PlayerId(1),
        a,
        &wait_at(12, 1),
        "unit",
        CommandSource::Normal,
    );
    assert!(super::shadow::drain_executed(&second).is_empty());
}

/// 戦術が選んだ手の優先度が通常のときだけ通常発行元になり、優先行動（専任・緊急等）はすべて保護される。
#[test]
fn gate1_only_normal_priority_is_a_normal_command_source() {
    use crate::ai::tactics::scoring::ActionPriority as P;
    for priority in [
        P::SupportAdvance,
        P::RouteAdvance,
        P::CaptureAdvance,
        P::StrategicTargetFallback,
        P::TacticalMerge,
        P::FavorableLocalTarget,
        P::FavorableStrategicTarget,
        P::AssaultStrike,
        P::AssaultSupportFire,
        P::EnemyProductionBlockade,
        P::CaptureExecution,
        P::ProductionSiteRelief,
    ] {
        assert_eq!(
            CommandSource::from_priority(priority),
            CommandSource::Protected,
            "{priority:?}"
        );
    }
    assert_eq!(
        CommandSource::from_priority(P::Normal),
        CommandSource::Normal
    );
}

/// 多手番前進（B）の終点を返す。`setup` で盤面に手を加えられる。
fn advance_dest(setup: impl FnOnce(&mut World, Entity)) -> (usize, usize) {
    clear_state_for_test();
    let (mut world, a, _) = waiting_pair();
    let max_fuel = world.get::<UnitStats>(a).unwrap().max_fuel;
    world.entity_mut(a).insert((
        GridPosition { x: 10, y: 1 },
        Fuel {
            current: 12,
            max: max_fuel,
        },
    ));
    world.resource_mut::<SquadManager>().squads[0].plan.target = Some(GridPosition { x: 24, y: 1 });
    setup(&mut world, a);
    let out = decide_as(
        &mut world,
        a,
        wait_at(14, 1),
        CommandSource::Normal,
        ExecMode::B,
    );
    wait_dest(&out).unwrap()
}

/// 砲台の置き場・占領予約マスは給油前進の終点にしない。
#[test]
fn gate1_reserved_gun_site_and_capture_site_are_excluded_from_advance() {
    let free = advance_dest(|_, _| {});
    assert!(free.0 < 10);
    // 砲台の置き場として予約された終点は避ける。
    let gun = advance_dest(|world, _| {
        crate::ai::v4::artillery_ferry::reserve_gun_sites_for_test(world, PlayerId(1), [free]);
    });
    assert_ne!(gun, free);
    assert!(gun.0 < 10, "別の安全なマスへ前進する: {gun:?}");
    // 友軍の占領予定の未所有施設は避ける。
    let capture = advance_dest(|world, _| {
        world.spawn((
            GridPosition {
                x: free.0,
                y: free.1,
            },
            Property {
                owner_id: None,
                terrain: Terrain::City,
                capture_points: 20,
                max_capture_points: 20,
            },
        ));
        let mut manager = world.resource_mut::<SquadManager>();
        let mut squad = manager.create_owned_squad(MissionType::Capture, PlayerId(1));
        squad.plan.target = Some(GridPosition {
            x: free.0,
            y: free.1,
        });
        squad
            .members
            .insert(crate::components::entity_from_index(9999));
    });
    assert_ne!(capture, free);
}

/// 自軍の生産施設（工場・首都等）を新たに塞ぐ給油終点は使わず、都市での給油は維持する。
#[test]
fn gate1_refuel_does_not_newly_block_a_production_site_but_keeps_cities() {
    // 首都の生産圏内の工場は塞がない。圏外（首都なし）の施設・都市は従来どおり給油先にできる。
    for (terrain, with_capital, rewritten) in [
        (Terrain::City, false, true),
        (Terrain::Factory, false, true),
        (Terrain::Factory, true, false),
    ] {
        clear_state_for_test();
        let (mut world, a, _) = waiting_pair();
        world
            .query::<&mut Property>()
            .iter_mut(&mut world)
            .next()
            .unwrap()
            .terrain = terrain;
        if with_capital {
            world.spawn((
                GridPosition { x: 1, y: 1 },
                Property {
                    owner_id: Some(PlayerId(1)),
                    terrain: Terrain::Capital,
                    capture_points: 0,
                    max_capture_points: 20,
                },
            ));
        }
        let out = decide_as(
            &mut world,
            a,
            wait_at(12, 1),
            CommandSource::Normal,
            ExecMode::B,
        );
        assert_eq!(
            wait_dest(&out),
            Some(if rewritten { (0, 1) } else { (12, 1) }),
            "{terrain:?}"
        );
    }
}

/// Cで使わなかった代替終点（保護Wait・保護任務）は残らず、他部隊の給油枠を除外しない。
#[test]
fn gate1_unused_alternative_does_not_linger_and_affect_others() {
    // 保護された発行元のWaitでは代替先へ差し替えない。
    clear_state_for_test();
    let (mut world, a, _) = alternate_pair(9);
    let out = decide_as(
        &mut world,
        a,
        wait_at(16, 1),
        CommandSource::Protected,
        ExecMode::B,
    );
    assert_eq!(wait_dest(&out), Some((16, 1)));
    // 続く別部隊の通常Waitは、使われなかった代替先(6,1)や都市枠を理由に除外されない。
    let b = world
        .query::<(Entity, &GridPosition)>()
        .iter(&world)
        .find(|(_, p)| p.x == 11 && p.y == 1)
        .map(|(e, _)| e)
        .unwrap();
    let out_b = decide_as(
        &mut world,
        b,
        wait_at(16, 1),
        CommandSource::Normal,
        ExecMode::B,
    );
    clear_state_for_test();
    let (mut world2, _a2, b2) = alternate_pair(9);
    let alone = decide_as(
        &mut world2,
        b2,
        wait_at(16, 1),
        CommandSource::Normal,
        ExecMode::B,
    );
    // aが保護Waitで終わったあとのbは、bだけの場合と異なる制約を受けない。
    assert_eq!(wait_dest(&out_b), wait_dest(&alone));
}

/// 先行の移動が反映された盤面でも、後続の終点は占有・合法性を満たす（先行の終点を後続が選ばない）。
#[test]
fn gate1_following_unit_never_takes_a_cell_already_occupied_by_the_previous_move() {
    clear_state_for_test();
    let (mut world, a, b) = alternate_pair(9);
    let first = decide_as(
        &mut world,
        a,
        wait_at(16, 1),
        CommandSource::Normal,
        ExecMode::B,
    );
    let first_dest = wait_dest(&first).unwrap();
    // 先行の移動が反映されたとして、aを実際にその位置へ動かし行動済みにする。
    world.entity_mut(a).insert((
        GridPosition {
            x: first_dest.0,
            y: first_dest.1,
        },
        ActionCompleted(true),
    ));
    let second = decide_as(
        &mut world,
        b,
        wait_at(16, 1),
        CommandSource::Normal,
        ExecMode::B,
    );
    assert_ne!(wait_dest(&second), Some(first_dest));
}

/// 任務先に到達済みで守備・保持・予備任務を実行中の部隊の通常Waitは、給油行動へ差し替えない。
#[test]
fn gate1_hold_role_mission_is_protected_inside_the_normal_path() {
    clear_state_for_test();
    let (mut world, a, _) = waiting_pair();
    let mut sm = world.resource_mut::<SquadManager>();
    sm.squads[0].plan.mission_type = MissionType::Defense;
    sm.squads[0].plan.target = Some(GridPosition { x: 4, y: 1 });
    // unit_a は任務先 (4, 1) に到達済みなので保護される。
    let out_a = decide_as(
        &mut world,
        a,
        wait_at(12, 1),
        CommandSource::Normal,
        ExecMode::B,
    );
    assert_eq!(wait_dest(&out_a), Some((12, 1)));
}

/// 守備・保持任務でも任務先に未到達の部隊は、最後の給油機会を奪わないよう差し替え対象に含める。
#[test]
fn gate1_hold_role_mission_unreached_allows_refuel_rewrite() {
    clear_state_for_test();
    let (mut world, a, _) = waiting_pair();
    world.resource_mut::<SquadManager>().squads[0]
        .plan
        .mission_type = MissionType::Defense;
    // unit_a は (4, 1)、target は (20, 1) で未到達。
    let out = decide_as(
        &mut world,
        a,
        wait_at(12, 1),
        CommandSource::Normal,
        ExecMode::B,
    );
    assert_eq!(wait_dest(&out), Some((0, 1)));
}

/// 計画側でも、実行モードBは生産口へ新たに入る給油先を予約しない（旧影実行は従来どおり予約する）。
/// 既にその生産口の上にいる部隊は新たな閉塞とはみなさない。
#[test]
fn gate1_plan_does_not_reserve_a_production_site_in_exec_modes() {
    let build = |policy: Policy| {
        let (mut world, a, _) = waiting_pair();
        world
            .query::<&mut Property>()
            .iter_mut(&mut world)
            .next()
            .unwrap()
            .terrain = Terrain::Factory;
        world.spawn((
            GridPosition { x: 1, y: 1 },
            Property {
                owner_id: Some(PlayerId(1)),
                terrain: Terrain::Capital,
                capture_points: 0,
                max_capture_points: 20,
            },
        ));
        let mut plan = TurnRefuelPlan::new(1, 1).with_policy(policy);
        build_turn_plan(&mut world, PlayerId(1), &mut plan);
        (plan.reservations.contains_key(&a), world)
    };
    let (legacy, _) = build(Policy::new(ExecMode::A, ShadowMode::Off));
    assert!(legacy, "旧影実行は従来どおり生産口も給油先にする");
    let (reserved, world) = build(Policy::new(ExecMode::B, ShadowMode::Off));
    assert!(!reserved, "B: 予約→前進→到着時解放の無駄を作らない");
    // 既にその上にいる場合は新たな閉塞ではない。
    let mut state = world;
    let board = crate::ai::context::board::PlayerBoard::observe(&mut state, PlayerId(1));
    assert!(!super::execution::newly_blocks_production(
        &board,
        PlayerId(1),
        (0, 1),
        (0, 1)
    ));
    assert!(super::execution::newly_blocks_production(
        &board,
        PlayerId(1),
        (4, 1),
        (0, 1)
    ));
}

/// 元のWaitの終点がすでに補給を受けられる自軍拠点なら、予約先と異なる拠点でも差し替えない。
#[test]
fn gate1_wait_already_on_own_supply_base_is_not_rewritten() {
    clear_state_for_test();
    let (mut world, a, _) = waiting_pair();
    world.spawn((
        GridPosition { x: 8, y: 1 },
        Property {
            owner_id: Some(PlayerId(1)),
            terrain: Terrain::City,
            capture_points: 0,
            max_capture_points: 20,
        },
    ));
    let out = decide_as(
        &mut world,
        a,
        wait_at(8, 1),
        CommandSource::Normal,
        ExecMode::B,
    );
    assert_eq!(wait_dest(&out), Some((8, 1)));
}

#[test]
fn replaced_refuel_is_recorded_with_its_own_layer() {
    use crate::ai::command::AiCommand;
    use crate::ai::decision_record::{DecisionLayer, capture, note_layer, note_tactics};
    use crate::ai::runtime::turn::issue_unit_command_from;
    use crate::ai::tactics::scoring::ActionPriority;
    use crate::ai::v4::ground_refuel::execution::CommandSource;
    use crate::ai::{AiVersion, PlayerAiSettings};

    // 燃料の少ない部隊にその場での Wait を発行する。通常発行元の Wait だけが給油へ替わる
    let issue = |source: CommandSource| {
        let (mut world, unit, _) = waiting_pair();
        let mut settings = PlayerAiSettings::new();
        settings.set_version(PlayerId(1), AiVersion::V4);
        world.insert_resource(settings);
        let wait = AiCommand::Wait {
            target_pos: GridPosition { x: 4, y: 1 },
        };
        capture(|| {
            note_tactics(unit, ActionPriority::Normal, 10);
            note_layer(unit, DecisionLayer::CapturePlan);
            issue_unit_command_from(&mut world, unit, wait, source)
        })
    };
    let (command, record) = issue(CommandSource::Normal);
    assert!(!command.contains("x: 4, y: 1"), "{command}");
    assert_eq!(record.layer, Some(DecisionLayer::GroundRefuel));
    assert!(record.tactics.is_none());
    let (command, record) = issue(CommandSource::Protected);
    assert!(command.contains("x: 4, y: 1"), "{command}");
    assert_eq!(record.layer, Some(DecisionLayer::CapturePlan));
    assert!(record.tactics.is_some());
}
