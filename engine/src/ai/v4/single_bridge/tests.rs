//! `single_bridge` モジュールの単体テスト（`rebuild_v2`）。
//!
//! - 地形検出（`map_5` Hex/Square 検出、他小規模マップ・大規模 `map_47` 非検出）
//! - 生産タイムライン（T1 Inf×2 → T5 Art#1 (1,5) → T7 Art#2 (1,4)/(1,6) → T8 HSG#1 → T10 MdTank#1、
//!   P2 T5 緊急迎撃配置、ゼロ遅延歩兵補充、中盤再発火防止、渋滞キャップ）
//! - 戦術フェーズ（Phase 0 首都明け渡し、Phase 1 後方優先、不動砲台保護、Phase 3.5 交代、
//!   Phase 4 敵砲台射程内の餌殴り禁止と安全発射台待機・死角ジャンプ、Phase 4.5 橋プラグ・門前死守、
//!   Phase 5 封鎖時脇砲座展開）

use std::sync::Arc;

use bevy_ecs::prelude::*;

use crate::ai::command::AiCommand;
use crate::ai::v4::board_scan::BoardScan;
use crate::ai::v4::production_model::UnitSnapshot;
use crate::ai::v4::single_bridge::{SingleBridgeFront, decide_action};
use crate::ai::v4::unified_production::UnifiedBoardExtras;
use crate::collections::{HashMap, HashSet};
use crate::components::{
    ActionCompleted, Ammo, Faction, Fuel, GridPosition, HasMoved, Health, PlayerId, Property,
    UnitStats,
};
use crate::resources::master_data::{MasterDataRegistry, UnitName};
use crate::resources::{DamageChart, GridTopology, Map, Terrain, UnitRegistry, UnitType};
use crate::setup::initialize_world_from_master_data_with_topology;

const P1: PlayerId = PlayerId(1);
const P2: PlayerId = PlayerId(2);

fn load_map5_world(topology: GridTopology) -> (World, MasterDataRegistry) {
    let master = MasterDataRegistry::load().expect("master data should load");
    let (world, _) = initialize_world_from_master_data_with_topology(&master, "map_5", topology)
        .expect("map_5 should initialize");
    (world, master)
}

fn spawn_unit(
    world: &mut World,
    player_id: PlayerId,
    unit_type: UnitType,
    x: usize,
    y: usize,
    hp: u32,
) -> Entity {
    let stats = world
        .resource::<UnitRegistry>()
        .0
        .get(&unit_type)
        .cloned()
        .expect("unit type should exist in registry");
    let fuel = stats.max_fuel;
    let ammo1 = stats.max_ammo1;
    let ammo2 = stats.max_ammo2;
    world
        .spawn((
            GridPosition { x, y },
            Faction(player_id),
            stats,
            Health {
                current: hp,
                max: 100,
            },
            Fuel {
                current: fuel,
                max: fuel,
            },
            Ammo {
                ammo1,
                ammo2,
                max_ammo1: ammo1,
                max_ammo2: ammo2,
            },
            HasMoved(false),
            ActionCompleted(false),
        ))
        .id()
}

fn set_property_owner(world: &mut World, x: usize, y: usize, owner: Option<PlayerId>) {
    let mut query = world.query::<(&GridPosition, &mut Property)>();
    for (pos, mut prop) in query.iter_mut(world) {
        if pos.x == x && pos.y == y {
            prop.owner_id = owner;
            if owner.is_some() {
                prop.capture_points = prop.max_capture_points;
            }
            return;
        }
    }
    panic!("property not found at ({x}, {y})");
}

fn p1_full_extras() -> UnifiedBoardExtras {
    UnifiedBoardExtras {
        friendly_properties: vec![
            (GridPosition { x: 0, y: 3 }, Terrain::City),
            (GridPosition { x: 0, y: 4 }, Terrain::Factory),
            (GridPosition { x: 0, y: 5 }, Terrain::Capital),
            (GridPosition { x: 0, y: 6 }, Terrain::City),
            (GridPosition { x: 1, y: 4 }, Terrain::City),
            (GridPosition { x: 1, y: 5 }, Terrain::City),
            (GridPosition { x: 1, y: 6 }, Terrain::City),
        ],
        ..Default::default()
    }
}

fn p2_full_extras() -> UnifiedBoardExtras {
    UnifiedBoardExtras {
        friendly_properties: vec![
            (GridPosition { x: 7, y: 5 }, Terrain::City),
            (GridPosition { x: 8, y: 4 }, Terrain::City),
            (GridPosition { x: 8, y: 5 }, Terrain::City),
            (GridPosition { x: 8, y: 6 }, Terrain::City),
            (GridPosition { x: 9, y: 4 }, Terrain::Factory),
            (GridPosition { x: 9, y: 5 }, Terrain::Capital),
            (GridPosition { x: 9, y: 6 }, Terrain::City),
        ],
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn build_scan_from_world(
    world: &World,
    capital: GridPosition,
    turn: u32,
    funds: u32,
    my_income: u32,
    free_facilities: Vec<(GridPosition, Terrain)>,
    neutral_props: Vec<GridPosition>,
    my_units: Vec<(UnitType, GridPosition)>,
    enemy_units: Vec<(UnitType, GridPosition)>,
) -> BoardScan {
    let map = Arc::new(world.resource::<Map>().clone());
    let master_data = Arc::new(world.resource::<MasterDataRegistry>().clone());
    let damage_chart = Arc::new(world.resource::<DamageChart>().clone());
    let unit_reg = world.resource::<UnitRegistry>();
    let available_types: Vec<(UnitType, UnitStats)> =
        unit_reg.0.iter().map(|(ut, s)| (*ut, s.clone())).collect();
    let to_snap = |ut: UnitType, pos: GridPosition| UnitSnapshot {
        entity: None,
        pos,
        stats: unit_reg.0.get(&ut).cloned().unwrap(),
        hp: 100,
        free_cargo: 0,
    };
    BoardScan {
        map,
        master_data,
        damage_chart,
        current_turn: turn,
        owned_cities: Vec::new(),
        economy_anchors: Vec::new(),
        route_posture: None,
        opening_policy: None,
        funds,
        capital_position: Some(capital),
        free_facilities: free_facilities.clone(),
        production_facilities: free_facilities,
        available_types,
        my_units: my_units.into_iter().map(|(ut, p)| to_snap(ut, p)).collect(),
        ferried_units: Vec::new(),
        enemy_units: enemy_units
            .into_iter()
            .map(|(ut, p)| to_snap(ut, p))
            .collect(),
        owned_airport_count: 0,
        property_entities: HashMap::default(),
        open_properties: neutral_props.clone(),
        neutral_properties: neutral_props,
        neutral_property_count: 0,
        enemy_income: 5_000,
        enemy_production_slots: 2,
        enemy_facilities: Vec::new(),
        my_income,
        campaign_objectives: Vec::new(),
        capital_assault_authorized: false,
        capital_staging_anchor: None,
        enemy_production_forecast: Default::default(),
    }
}

fn unit_stats(master: &MasterDataRegistry, ut: UnitType) -> UnitStats {
    master
        .create_unit_stats(&UnitName(ut.as_str().to_string()))
        .unwrap()
}

fn standard_avail(master: &MasterDataRegistry) -> Vec<(UnitType, UnitStats)> {
    [
        UnitType::Infantry,
        UnitType::Tank,
        UnitType::MdTank,
        UnitType::Rockets,
        UnitType::HeavySpGun,
        UnitType::Artillery,
    ]
    .into_iter()
    .map(|ut| (ut, unit_stats(master, ut)))
    .collect()
}

#[test]
fn detects_map_5_on_hex_and_square() {
    let (world_hex, _) = load_map5_world(GridTopology::Hex);
    let hex_front = SingleBridgeFront::observe_world(&world_hex, P1)
        .expect("map_5 hex should be detected as single bridge");
    assert_eq!(
        hex_front.corridor.len(),
        5,
        "hex corridor: {:?}",
        hex_front.corridor
    );
    assert_eq!(hex_front.near_entry(), GridPosition { x: 2, y: 5 });
    assert_eq!(
        hex_front.corridor.last().copied(),
        Some(GridPosition { x: 6, y: 5 })
    );
    assert_eq!(hex_front.front_city, Some(GridPosition { x: 1, y: 5 }));
    assert!(
        hex_front
            .enemy_bridgehead_set
            .contains(&GridPosition { x: 7, y: 5 })
    );
    assert!(!hex_front.flank_batteries.is_empty());

    let (world_sq, _) = load_map5_world(GridTopology::Square);
    let sq_front = SingleBridgeFront::observe_world(&world_sq, P1)
        .expect("map_5 square should be detected as single bridge");
    assert_eq!(
        sq_front.corridor.len(),
        6,
        "square corridor: {:?}",
        sq_front.corridor
    );
    assert_eq!(
        sq_front.corridor.first().copied(),
        Some(GridPosition { x: 2, y: 5 })
    );
    assert_eq!(
        sq_front.corridor.last().copied(),
        Some(GridPosition { x: 7, y: 5 })
    );
}

#[test]
fn excludes_other_small_maps_and_large_map_47() {
    let master = MasterDataRegistry::load().expect("master data should load");
    for map_name in ["map_1", "map_2", "map_3", "map_4", "map_47"] {
        let (world, _) =
            initialize_world_from_master_data_with_topology(&master, map_name, GridTopology::Hex)
                .expect("map should initialize");
        assert!(
            SingleBridgeFront::observe_world(&world, P1).is_none(),
            "{map_name} should not match small single bridge"
        );
        let map = world.resource::<Map>();
        let mut ours = Vec::new();
        let mut theirs = Vec::new();
        for entity in world.iter_entities() {
            if let (Some(pos), Some(prop)) =
                (entity.get::<GridPosition>(), entity.get::<Property>())
                && prop.terrain == Terrain::Capital
            {
                if prop.owner_id == Some(P1) {
                    ours.push(*pos);
                } else if prop.owner_id.is_some() {
                    theirs.push(*pos);
                }
            }
        }
        if !ours.is_empty() && !theirs.is_empty() {
            assert!(
                !SingleBridgeFront::is_single_bridge_cut(map, &master, &ours, &theirs),
                "{map_name} should not trigger is_single_bridge_cut"
            );
        }
    }
}

#[test]
fn tiny_near_side_allows_one_mobile_purchase_without_removing_congestion_limit() {
    let (world, master) = load_map5_world(GridTopology::Hex);
    let mut front = SingleBridgeFront::observe_world(&world, P1).unwrap();
    let cap = GridPosition { x: 0, y: 5 };
    let second = GridPosition { x: 0, y: 4 };
    front.near_side = [cap, second].into_iter().collect();
    front.flank_batteries.clear();
    let facs = vec![(cap, Terrain::Capital), (second, Terrain::Factory)];
    let avail = standard_avail(&master);
    let avail_refs: Vec<_> = avail.iter().map(|(ut, stats)| (*ut, stats)).collect();
    let scan = build_scan_from_world(
        &world,
        cap,
        1,
        20_000,
        5_000,
        facs.clone(),
        vec![second],
        vec![],
        vec![],
    );
    let purchases = front.decide_purchases(&scan, &p1_full_extras(), &facs, &avail_refs, 20_000);
    assert_eq!(purchases.len(), 1);
    assert_eq!(purchases[0].unit_type, UnitType::Infantry);

    let occupied_scan = build_scan_from_world(
        &world,
        cap,
        1,
        20_000,
        5_000,
        vec![(second, Terrain::Factory)],
        vec![second],
        vec![(UnitType::Infantry, cap)],
        vec![],
    );
    assert!(
        front
            .decide_purchases(
                &occupied_scan,
                &p1_full_extras(),
                &[(second, Terrain::Factory)],
                &avail_refs,
                20_000
            )
            .is_empty()
    );
}

#[test]
fn tiny_near_side_allows_emergency_mobile_gun() {
    let (world, master) = load_map5_world(GridTopology::Hex);
    let mut front = SingleBridgeFront::observe_world(&world, P1).unwrap();
    let cap = GridPosition { x: 0, y: 5 };
    front.near_side = [cap].into_iter().collect();
    front.flank_batteries.clear();
    let facs = vec![(cap, Terrain::Capital)];
    let avail = [(
        UnitType::LightSpGun,
        unit_stats(&master, UnitType::LightSpGun),
    )];
    let avail_refs: Vec<_> = avail.iter().map(|(ut, stats)| (*ut, stats)).collect();
    let scan = build_scan_from_world(
        &world,
        cap,
        6,
        20_000,
        5_000,
        facs.clone(),
        vec![],
        vec![],
        vec![(UnitType::Tank, front.near_entry())],
    );
    let purchases = front.decide_purchases(&scan, &p1_full_extras(), &facs, &avail_refs, 20_000);
    assert_eq!(purchases.len(), 1);
    assert_eq!(purchases[0].unit_type, UnitType::LightSpGun);
}

#[test]
fn production_timeline_builds_batteries_then_hsg_then_md_tank() {
    let (world, master) = load_map5_world(GridTopology::Hex);
    let front = SingleBridgeFront::observe_world(&world, P1).unwrap();
    let extras = p1_full_extras();
    let avail = standard_avail(&master);
    let avail_refs: Vec<(UnitType, &UnitStats)> = avail.iter().map(|(ut, s)| (*ut, s)).collect();
    let facs = vec![
        (GridPosition { x: 0, y: 4 }, Terrain::Factory),
        (GridPosition { x: 0, y: 5 }, Terrain::Capital),
        (GridPosition { x: 0, y: 6 }, Terrain::City),
        (GridPosition { x: 1, y: 4 }, Terrain::City),
        (GridPosition { x: 1, y: 5 }, Terrain::City),
        (GridPosition { x: 1, y: 6 }, Terrain::City),
    ];
    let cap = GridPosition { x: 0, y: 5 };

    // T1: 5,000G -> Inf x2
    let scan_t1 = build_scan_from_world(
        &world,
        cap,
        1,
        5_000,
        5_000,
        facs.clone(),
        vec![GridPosition { x: 1, y: 5 }],
        vec![],
        vec![],
    );
    let p_t1 = front.decide_purchases(&scan_t1, &extras, &facs, &avail_refs, 5_000);
    assert_eq!(
        p_t1.iter().map(|p| p.unit_type).collect::<Vec<_>>(),
        vec![UnitType::Infantry, UnitType::Infantry]
    );

    // T3: 11,000G (Inf x4 済) -> Art#1 貯金（購入なし）
    let inf4 = vec![
        (UnitType::Infantry, GridPosition { x: 1, y: 4 }),
        (UnitType::Infantry, GridPosition { x: 1, y: 5 }),
        (UnitType::Infantry, GridPosition { x: 1, y: 6 }),
        (UnitType::Infantry, GridPosition { x: 0, y: 3 }),
    ];
    let scan_t3 = build_scan_from_world(
        &world,
        cap,
        3,
        11_000,
        7_000,
        facs.clone(),
        vec![GridPosition { x: 0, y: 6 }],
        inf4.clone(),
        vec![],
    );
    let p_t3 = front.decide_purchases(&scan_t3, &extras, &facs, &avail_refs, 11_000);
    assert!(p_t3.is_empty(), "T3 should save for Artillery #1");

    // T5: 27,000G -> Artillery #1 at (1,5)（橋3+敵橋頭堡3を最大カバー）
    let scan_t5 = build_scan_from_world(
        &world,
        cap,
        5,
        27_000,
        10_000,
        facs.clone(),
        vec![],
        inf4.clone(),
        vec![],
    );
    let p_t5 = front.decide_purchases(&scan_t5, &extras, &facs, &avail_refs, 27_000);
    assert_eq!(p_t5.len(), 1);
    assert_eq!(p_t5[0].unit_type, UnitType::Artillery);
    assert_eq!(p_t5[0].fac, GridPosition { x: 1, y: 5 });

    // T7: 20,000G (Art#1 at (1,5) 済) -> Artillery #2 at (1,4)/(1,6)
    let mut with_art1 = inf4.clone();
    with_art1.push((UnitType::Artillery, GridPosition { x: 1, y: 5 }));
    let facs_no_15: Vec<_> = facs
        .iter()
        .copied()
        .filter(|(p, _)| *p != GridPosition { x: 1, y: 5 })
        .collect();
    let scan_t7 = build_scan_from_world(
        &world,
        cap,
        7,
        20_000,
        10_000,
        facs_no_15.clone(),
        vec![],
        with_art1.clone(),
        vec![],
    );
    let p_t7 = front.decide_purchases(&scan_t7, &extras, &facs_no_15, &avail_refs, 20_000);
    assert_eq!(p_t7.len(), 1);
    assert_eq!(p_t7[0].unit_type, UnitType::Artillery);
    assert!(
        p_t7[0].fac == GridPosition { x: 1, y: 4 } || p_t7[0].fac == GridPosition { x: 1, y: 6 },
        "Art#2 should cover offensive kill zone from (1,4)/(1,6), got {:?}",
        p_t7[0].fac
    );

    // T8: 17,000G (Art x2 済) -> Art#3 貯金（脆い HeavySpGun は買わない）
    let mut with_art2 = with_art1.clone();
    with_art2.push((UnitType::Artillery, GridPosition { x: 1, y: 4 }));
    let facs_no_15_14: Vec<_> = facs_no_15
        .iter()
        .copied()
        .filter(|(p, _)| *p != GridPosition { x: 1, y: 4 })
        .collect();
    let scan_t8 = build_scan_from_world(
        &world,
        cap,
        8,
        17_000,
        10_000,
        facs_no_15_14.clone(),
        vec![],
        with_art2.clone(),
        vec![],
    );
    let p_t8 = front.decide_purchases(&scan_t8, &extras, &facs_no_15_14, &avail_refs, 17_000);
    assert!(
        p_t8.is_empty(),
        "T8 should save for Artillery #3 instead of fragile HeavySpGun"
    );

    // T9: 27,000G (Art x2 済・橋入口安全) -> Art#3 at (1,6)
    let scan_t9 = build_scan_from_world(
        &world,
        cap,
        9,
        27_000,
        10_000,
        facs_no_15_14.clone(),
        vec![],
        with_art2.clone(),
        vec![],
    );
    let p_t9 = front.decide_purchases(&scan_t9, &extras, &facs_no_15_14, &avail_refs, 27_000);
    assert_eq!(p_t9.len(), 1);
    assert_eq!(p_t9[0].unit_type, UnitType::Artillery);
    assert_eq!(p_t9[0].fac, GridPosition { x: 1, y: 6 });

    // T11: 20,000G (Art x3 済) -> MdTank（中盤都市喪失でも序盤歩兵は再発火しない）
    let mut with_art3 = with_art2.clone();
    with_art3.push((UnitType::Artillery, GridPosition { x: 1, y: 6 }));
    let facs_no_front3: Vec<_> = facs_no_15_14
        .iter()
        .copied()
        .filter(|(p, _)| *p != GridPosition { x: 1, y: 6 })
        .collect();
    let scan_t11 = build_scan_from_world(
        &world,
        cap,
        11,
        20_000,
        10_000,
        facs_no_front3.clone(),
        vec![GridPosition { x: 0, y: 6 }],
        with_art3,
        vec![],
    );
    let p_t11 = front.decide_purchases(&scan_t11, &extras, &facs_no_front3, &avail_refs, 20_000);
    assert_eq!(
        p_t11.iter().map(|p| p.unit_type).collect::<Vec<_>>(),
        vec![UnitType::MdTank],
        "T11 must build MdTank and never re-trigger opening Infantry spam"
    );

    // ゼロ遅延歩兵補充: Inf 1体、資金12,000G、収入10,000G（Art#1まで貯金ターンでも遅らせない）
    let scan_zd = build_scan_from_world(
        &world,
        cap,
        6,
        12_000,
        10_000,
        facs.clone(),
        vec![],
        vec![(UnitType::Infantry, GridPosition { x: 2, y: 5 })],
        vec![],
    );
    let p_zd = front.decide_purchases(&scan_zd, &extras, &facs, &avail_refs, 12_000);
    assert_eq!(
        p_zd.iter().map(|p| p.unit_type).collect::<Vec<_>>(),
        vec![UnitType::Infantry]
    );
}

#[test]
fn production_p1_t7_enemy_at_3_5_still_places_art2_at_1_4_or_1_6() {
    let (world, master) = load_map5_world(GridTopology::Hex);
    let front = SingleBridgeFront::observe_world(&world, P1).unwrap();
    let extras = p1_full_extras();
    let avail = standard_avail(&master);
    let avail_refs: Vec<(UnitType, &UnitStats)> = avail.iter().map(|(ut, s)| (*ut, s)).collect();
    let facs = vec![
        (GridPosition { x: 0, y: 3 }, Terrain::City),
        (GridPosition { x: 0, y: 4 }, Terrain::Factory),
        (GridPosition { x: 0, y: 5 }, Terrain::Capital),
        (GridPosition { x: 0, y: 6 }, Terrain::City),
        (GridPosition { x: 1, y: 4 }, Terrain::City),
        (GridPosition { x: 1, y: 6 }, Terrain::City),
    ];
    let scan = build_scan_from_world(
        &world,
        GridPosition { x: 0, y: 5 },
        7,
        20_000,
        10_000,
        facs.clone(),
        vec![],
        vec![(UnitType::Artillery, GridPosition { x: 1, y: 5 })],
        vec![(UnitType::Tank, GridPosition { x: 3, y: 5 })],
    );
    let purchases = front.decide_purchases(&scan, &extras, &facs, &avail_refs, 20_000);
    assert_eq!(purchases.len(), 1);
    assert_eq!(purchases[0].unit_type, UnitType::Artillery);
    assert!(
        purchases[0].fac == GridPosition { x: 1, y: 4 }
            || purchases[0].fac == GridPosition { x: 1, y: 6 },
        "Art#2 must not be misplaced at (0,3) when enemy is at (3,5), got {:?}",
        purchases[0].fac
    );
}

#[test]
fn production_p2_t3_counter_builds_light_sp_gun_then_t5_artillery() {
    let (world, master) = load_map5_world(GridTopology::Hex);
    let front = SingleBridgeFront::observe_world(&world, P2).unwrap();
    let extras = p2_full_extras();
    let mut avail = standard_avail(&master);
    avail.push((
        UnitType::LightSpGun,
        unit_stats(&master, UnitType::LightSpGun),
    ));
    let avail_refs: Vec<(UnitType, &UnitStats)> = avail.iter().map(|(ut, s)| (*ut, s)).collect();
    let facs = vec![
        (GridPosition { x: 9, y: 4 }, Terrain::Factory),
        (GridPosition { x: 9, y: 5 }, Terrain::Capital),
    ];
    let inf4 = vec![
        (UnitType::Infantry, GridPosition { x: 7, y: 5 }),
        (UnitType::Infantry, GridPosition { x: 8, y: 4 }),
        (UnitType::Infantry, GridPosition { x: 8, y: 5 }),
        (UnitType::Infantry, GridPosition { x: 8, y: 6 }),
    ];

    // T03 (11,000G): P1 軽戦車が橋上 (4,5) に来ている -> LightSpGun at (9,4)
    let scan_t3 = build_scan_from_world(
        &world,
        GridPosition { x: 9, y: 5 },
        3,
        11_000,
        5_000,
        facs.clone(),
        vec![],
        inf4.clone(),
        vec![(UnitType::Tank, GridPosition { x: 4, y: 5 })],
    );
    let p_t3 = front.decide_purchases(&scan_t3, &extras, &facs, &avail_refs, 11_000);
    assert_eq!(p_t3.len(), 1);
    assert_eq!(p_t3[0].unit_type, UnitType::LightSpGun);
    assert_eq!(p_t3[0].fac, GridPosition { x: 9, y: 4 });

    // T05 (20,400G, LightSpGun 済): 遅れずに Artillery #1 を購入
    let mut with_lsg = inf4;
    with_lsg.push((UnitType::LightSpGun, GridPosition { x: 9, y: 4 }));
    let facs_t5 = vec![
        (GridPosition { x: 7, y: 5 }, Terrain::City),
        (GridPosition { x: 8, y: 4 }, Terrain::City),
        (GridPosition { x: 8, y: 5 }, Terrain::City),
        (GridPosition { x: 8, y: 6 }, Terrain::City),
        (GridPosition { x: 9, y: 5 }, Terrain::Capital),
        (GridPosition { x: 9, y: 6 }, Terrain::City),
    ];
    let scan_t5 = build_scan_from_world(
        &world,
        GridPosition { x: 9, y: 5 },
        5,
        20_400,
        10_000,
        facs_t5.clone(),
        vec![],
        with_lsg,
        vec![(UnitType::Tank, GridPosition { x: 6, y: 5 })],
    );
    let p_t5 = front.decide_purchases(&scan_t5, &extras, &facs_t5, &avail_refs, 20_400);
    assert_eq!(p_t5.len(), 1);
    assert_eq!(p_t5[0].unit_type, UnitType::Artillery);
}

#[test]
fn production_never_builds_artillery_on_bridgehead_blind_tiles() {
    let (world, master) = load_map5_world(GridTopology::Hex);
    let avail = standard_avail(&master);
    let avail_refs: Vec<(UnitType, &UnitStats)> = avail.iter().map(|(ut, s)| (*ut, s)).collect();

    // Test A (P1): 砲台3門が (1,5),(1,4),(1,6) に配備済なら (0,5) 首都へ4門目を建てず MdTank を生産
    let front_p1 = SingleBridgeFront::observe_world(&world, P1).unwrap();
    let extras_p1 = p1_full_extras();
    let facs_p1 = vec![
        (GridPosition { x: 0, y: 3 }, Terrain::City),
        (GridPosition { x: 0, y: 4 }, Terrain::Factory),
        (GridPosition { x: 0, y: 5 }, Terrain::Capital),
        (GridPosition { x: 0, y: 6 }, Terrain::City),
    ];
    let scan_p1 = build_scan_from_world(
        &world,
        GridPosition { x: 0, y: 5 },
        18,
        25_000,
        10_000,
        facs_p1.clone(),
        vec![],
        vec![
            (UnitType::Artillery, GridPosition { x: 1, y: 5 }),
            (UnitType::Artillery, GridPosition { x: 1, y: 4 }),
            (UnitType::Artillery, GridPosition { x: 1, y: 6 }),
            (UnitType::MdTank, GridPosition { x: 2, y: 4 }),
            (UnitType::MdTank, GridPosition { x: 2, y: 5 }),
            (UnitType::MdTank, GridPosition { x: 2, y: 6 }),
        ],
        vec![(UnitType::Artillery, GridPosition { x: 9, y: 5 })],
    );
    let purchases_p1 =
        front_p1.decide_purchases(&scan_p1, &extras_p1, &facs_p1, &avail_refs, 25_000);
    assert_eq!(
        purchases_p1.first().map(|p| p.unit_type),
        Some(UnitType::MdTank),
        "P1 must build MdTank first instead of a 4th Artillery on (0,5), got {purchases_p1:?}"
    );
    assert!(
        purchases_p1
            .iter()
            .all(|p| p.unit_type != UnitType::Artillery),
        "P1 must not build Artillery on bridgehead-blind (0,5), got {purchases_p1:?}"
    );

    // Test B (P2): (8,4),(8,6) が砲台済かつ (7,5) が非空きなら (8,5) を壁化せず MdTank を生産
    let front_p2 = SingleBridgeFront::observe_world(&world, P2).unwrap();
    let extras_p2 = p2_full_extras();
    let facs_p2 = vec![
        (GridPosition { x: 8, y: 5 }, Terrain::City),
        (GridPosition { x: 9, y: 4 }, Terrain::Factory),
        (GridPosition { x: 9, y: 5 }, Terrain::Capital),
        (GridPosition { x: 9, y: 6 }, Terrain::City),
    ];
    let scan_p2 = build_scan_from_world(
        &world,
        GridPosition { x: 9, y: 5 },
        18,
        25_000,
        10_000,
        facs_p2.clone(),
        vec![],
        vec![
            (UnitType::Artillery, GridPosition { x: 8, y: 4 }),
            (UnitType::Artillery, GridPosition { x: 8, y: 6 }),
            (UnitType::Infantry, GridPosition { x: 7, y: 5 }),
        ],
        vec![(UnitType::Tank, GridPosition { x: 6, y: 5 })],
    );
    let purchases_p2 =
        front_p2.decide_purchases(&scan_p2, &extras_p2, &facs_p2, &avail_refs, 25_000);
    assert_eq!(
        purchases_p2.first().map(|p| p.unit_type),
        Some(UnitType::MdTank),
        "P2 must build MdTank first instead of walling (8,5), got {purchases_p2:?}"
    );
    assert!(
        purchases_p2
            .iter()
            .all(|p| p.unit_type != UnitType::Artillery),
        "P2 must not wall bridgehead-blind (8,5) with Artillery, got {purchases_p2:?}"
    );
}

#[test]
fn production_respects_gridlock_cap() {
    let (world, master) = load_map5_world(GridTopology::Hex);
    let front = SingleBridgeFront::observe_world(&world, P1).unwrap();
    let extras = p1_full_extras();
    let avail = standard_avail(&master);
    let avail_refs: Vec<(UnitType, &UnitStats)> = avail.iter().map(|(ut, s)| (*ut, s)).collect();
    let facs = vec![(GridPosition { x: 0, y: 4 }, Terrain::Factory)];

    let crowded: Vec<(UnitType, GridPosition)> = front
        .near_side
        .iter()
        .copied()
        .filter(|p| !front.flank_batteries.contains(p))
        .map(|p| (UnitType::Infantry, p))
        .collect();
    let scan = build_scan_from_world(
        &world,
        GridPosition { x: 0, y: 5 },
        10,
        50_000,
        10_000,
        facs.clone(),
        vec![],
        crowded,
        vec![],
    );
    let purchases = front.decide_purchases(&scan, &extras, &facs, &avail_refs, 50_000);
    assert!(
        purchases.is_empty(),
        "crowded near_side must halt production"
    );
}

#[test]
fn immobile_artillery_always_fires_and_never_moves() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    let art = spawn_unit(&mut world, P1, UnitType::Artillery, 1, 5, 100);
    // 隣接敵がいても不動砲台は射撃をスキップしない
    let _adj_enemy = spawn_unit(&mut world, P2, UnitType::Tank, 2, 5, 100);
    let target = spawn_unit(&mut world, P2, UnitType::MdTank, 5, 5, 100);
    let (entity, cmd) = decide_action(&mut world, P1, &HashSet::default()).unwrap();
    assert_eq!(entity, art);
    assert!(matches!(
        cmd,
        AiCommand::Attack { target_pos, target_entity }
        if target_pos == GridPosition { x: 1, y: 5 } && target_entity == target
    ));

    // 射程内ターゲットなしの場合でも不動砲台はその場から動かない
    let (mut world2, _) = load_map5_world(GridTopology::Hex);
    let art2 = spawn_unit(&mut world2, P1, UnitType::Artillery, 1, 5, 100);
    let (entity2, cmd2) = decide_action(&mut world2, P1, &HashSet::default()).unwrap();
    assert_eq!(entity2, art2);
    assert!(matches!(
        cmd2,
        AiCommand::Wait { target_pos } if target_pos == GridPosition { x: 1, y: 5 }
    ));
}

#[test]
fn phase0_tank_vacates_enemy_capital_for_adjacent_infantry() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    let tank = spawn_unit(&mut world, P1, UnitType::MdTank, 9, 5, 100);
    let _inf = spawn_unit(&mut world, P1, UnitType::Infantry, 8, 5, 100);
    let (entity, cmd) = decide_action(&mut world, P1, &HashSet::default()).unwrap();
    assert_eq!(entity, tank);
    match cmd {
        AiCommand::Wait { target_pos } | AiCommand::Attack { target_pos, .. } => {
            assert_ne!(target_pos, GridPosition { x: 9, y: 5 });
        }
        other => panic!("expected tank to vacate enemy capital, got {other:?}"),
    }
}

#[test]
fn phase1_p2_prioritizes_bridge_mouth_city_and_saves_front_infantry() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    let front_inf = spawn_unit(&mut world, P2, UnitType::Infantry, 7, 5, 100);
    let rear_inf = spawn_unit(&mut world, P2, UnitType::Infantry, 8, 5, 100);
    set_property_owner(&mut world, 7, 5, Some(P2));
    set_property_owner(&mut world, 8, 5, Some(P2));
    set_property_owner(&mut world, 8, 6, Some(P2));
    set_property_owner(&mut world, 9, 6, Some(P2));
    let (entity, cmd) = decide_action(&mut world, P2, &HashSet::default()).unwrap();
    assert_eq!(
        entity, rear_inf,
        "rear infantry should take rear city instead of front_inf {front_inf:?}"
    );
    assert!(
        matches!(cmd, AiCommand::Capture { target_pos } if target_pos == GridPosition { x: 8, y: 4 })
    );
}

#[test]
fn phase4_5_p2_infantry_holds_front_city_when_enemy_at_bridge_mouth() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    for (x, y) in [(7, 5), (8, 4), (8, 5), (8, 6), (9, 6)] {
        set_property_owner(&mut world, x, y, Some(P2));
    }
    let inf = spawn_unit(&mut world, P2, UnitType::Infantry, 7, 5, 100);
    let _enemy_tank = spawn_unit(&mut world, P1, UnitType::Tank, 6, 5, 100);
    let (entity, cmd) = decide_action(&mut world, P2, &HashSet::default()).unwrap();
    assert_eq!(entity, inf);
    assert!(matches!(
        cmd,
        AiCommand::Wait { target_pos } if target_pos == GridPosition { x: 7, y: 5 }
    ));
}

#[test]
fn phase4_5_runs_before_phase5_so_hsg_deploys_to_flank_battery() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    for (x, y) in [(0, 3), (1, 4), (1, 5), (1, 6), (0, 6)] {
        set_property_owner(&mut world, x, y, Some(P1));
    }
    let inf = spawn_unit(&mut world, P1, UnitType::Infantry, 1, 5, 100);
    let hsg = spawn_unit(&mut world, P1, UnitType::HeavySpGun, 0, 4, 100);
    let _enemy_tank = spawn_unit(&mut world, P2, UnitType::Tank, 5, 5, 100);

    // 1手目: Phase 4.5 が歩兵を橋上プラグへ前進させる（Phase 5 の間接より先）
    let (e1, c1) = decide_action(&mut world, P1, &HashSet::default()).unwrap();
    assert_eq!(
        e1, inf,
        "bridge plug infantry must act before mobile indirect"
    );
    let plug_pos = match c1 {
        AiCommand::Wait { target_pos } => target_pos,
        other => panic!("expected Wait on bridge plug, got {other:?}"),
    };
    assert!(matches!(plug_pos.x, 2..=4) && plug_pos.y == 5);

    // 歩兵が橋上へ移動した状態を反映すると、2手目に重自走砲が脇砲座 (2,4)/(2,6) へ展開できる
    *world.get_mut::<GridPosition>(inf).unwrap() = plug_pos;
    let mut skip = HashSet::default();
    skip.insert(inf);
    let (e2, c2) = decide_action(&mut world, P1, &skip).unwrap();
    assert_eq!(e2, hsg);
    match c2 {
        AiCommand::Wait { target_pos } => {
            assert!(
                target_pos == GridPosition { x: 2, y: 4 }
                    || target_pos == GridPosition { x: 2, y: 6 },
                "HSG should deploy onto flank battery once plugged, got {target_pos:?}"
            );
        }
        other => panic!("expected Wait on flank battery, got {other:?}"),
    }
}

#[test]
fn phase3_5_only_vacates_when_armor_wants_tile() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    let inf = spawn_unit(&mut world, P1, UnitType::Infantry, 3, 5, 100);
    let _tank = spawn_unit(&mut world, P1, UnitType::MdTank, 1, 5, 100);
    let _enemy = spawn_unit(&mut world, P2, UnitType::Tank, 4, 5, 100);
    let (entity, cmd) = decide_action(&mut world, P1, &HashSet::default()).unwrap();
    assert_eq!(entity, inf, "plug infantry should step aside when safe");
    assert!(
        matches!(cmd, AiCommand::Wait { target_pos } if target_pos != GridPosition { x: 3, y: 5 })
    );
}

#[test]
fn phase4_md_tank_skips_bait_infantry_under_enemy_artillery_and_waits_at_launch_pad() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    let tank = spawn_unit(&mut world, P1, UnitType::MdTank, 2, 5, 100);
    // 敵歩兵が (5,5) に餌配置、敵砲台が (9,5) から (3,5)-(6,5) をカバー
    let _bait = spawn_unit(&mut world, P2, UnitType::Infantry, 5, 5, 100);
    let _enemy_art = spawn_unit(&mut world, P2, UnitType::Artillery, 9, 5, 100);
    let (entity, cmd) = decide_action(&mut world, P1, &HashSet::default()).unwrap();
    assert_eq!(entity, tank);
    match cmd {
        AiCommand::Wait { target_pos } => {
            assert!(
                target_pos == GridPosition { x: 2, y: 4 }
                    || target_pos == GridPosition { x: 2, y: 5 }
                    || target_pos == GridPosition { x: 2, y: 6 },
                "MdTank must wait on safe launch pad outside enemy Artillery range, got {target_pos:?}"
            );
        }
        other => panic!("MdTank must not attack bait under Artillery cover, got {other:?}"),
    }
}

#[test]
fn phase4_md_tank_jumps_from_launch_pad_into_deep_enemy_facility() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    let tank = spawn_unit(&mut world, P1, UnitType::MdTank, 2, 5, 100);
    let (entity, cmd) = decide_action(&mut world, P1, &HashSet::default()).unwrap();
    assert_eq!(entity, tank);
    match cmd {
        AiCommand::Wait { target_pos } => {
            assert_eq!(
                target_pos.x, 8,
                "MdTank from (2,5) should jump into enemy island x=8 facility, got {target_pos:?}"
            );
        }
        other => panic!("expected Wait on deep enemy facility, got {other:?}"),
    }
}

#[test]
fn phase4_damaged_vanguard_unclogs_corridor_for_healthy_follower() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    let front = spawn_unit(&mut world, P1, UnitType::MdTank, 2, 5, 30);
    let _back = spawn_unit(&mut world, P1, UnitType::MdTank, 1, 5, 100);
    let _enemy = spawn_unit(&mut world, P2, UnitType::MdTank, 4, 5, 100);
    let (entity, cmd) = decide_action(&mut world, P1, &HashSet::default()).unwrap();
    assert_eq!(entity, front);
    match cmd {
        AiCommand::Wait { target_pos } => {
            assert!(!matches!(target_pos, GridPosition { x: 2..=6, y: 5 }));
        }
        AiCommand::Merge { .. } => {}
        other => panic!("expected unclog Wait/Merge, got {other:?}"),
    }
}

#[test]
fn phase4_5_preserves_infantry_when_md_tank_is_ready() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    for (x, y) in [(0, 3), (1, 4), (1, 5), (1, 6), (0, 6)] {
        set_property_owner(&mut world, x, y, Some(P1));
    }
    let inf = spawn_unit(&mut world, P1, UnitType::Infantry, 1, 5, 100);
    let tank = spawn_unit(&mut world, P1, UnitType::MdTank, 2, 5, 100);
    let _enemy_art = spawn_unit(&mut world, P2, UnitType::Artillery, 9, 5, 100);

    // 行動済みとして tank をスキップしても、中戦車が存在し自陣脅威がないなら歩兵は橋へ出ない
    let mut skip = HashSet::default();
    skip.insert(tank);
    let (entity, cmd) = decide_action(&mut world, P1, &skip).unwrap();
    assert_eq!(entity, inf);
    match cmd {
        AiCommand::Wait { target_pos } => {
            assert!(
                !matches!(target_pos, GridPosition { x: 2..=6, y: 5 }),
                "infantry must not march onto bridge under enemy artillery when MdTank is ready, got {target_pos:?}"
            );
        }
        other => panic!("expected rear Wait, got {other:?}"),
    }
}

#[test]
fn phase3_light_sp_gun_on_factory_fires_at_bridge_enemy_without_skipping() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    let lsg = spawn_unit(&mut world, P2, UnitType::LightSpGun, 9, 4, 100);
    let enemy = spawn_unit(&mut world, P1, UnitType::Tank, 6, 5, 100);
    let (entity, cmd) = decide_action(&mut world, P2, &HashSet::default()).unwrap();
    assert_eq!(entity, lsg);
    assert!(matches!(
        cmd,
        AiCommand::Attack { target_pos, target_entity }
        if target_pos == GridPosition { x: 9, y: 4 } && target_entity == enemy
    ));
}

#[test]
fn phase4_second_md_tank_at_6_5_assaults_bridgehead_when_ally_on_far() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    let ally_far = spawn_unit(&mut world, P1, UnitType::MdTank, 7, 5, 100);
    let second = spawn_unit(&mut world, P1, UnitType::MdTank, 6, 5, 100);
    let enemy_bh = spawn_unit(&mut world, P2, UnitType::Tank, 7, 4, 100);
    let enemy_bh2 = spawn_unit(&mut world, P2, UnitType::MdTank, 7, 6, 100);
    let _enemy_art = spawn_unit(&mut world, P2, UnitType::Artillery, 9, 5, 100);

    let mut skip = HashSet::default();
    skip.insert(ally_far);
    let (entity, cmd) = decide_action(&mut world, P1, &skip).unwrap();
    assert_eq!(entity, second);
    assert!(matches!(
        cmd,
        AiCommand::Attack { target_pos, target_entity }
        if target_pos == GridPosition { x: 6, y: 5 }
            && (target_entity == enemy_bh || target_entity == enemy_bh2)
    ));
}

#[test]
fn phase4_second_tank_smashes_corridor_blocker_to_reinforce_far_ally() {
    // 敵島に味方中戦車がいるときは、敵砲台射程内の橋マスであっても2両目が橋上の邪魔者を殴って増援突破する
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    let ally_far = spawn_unit(&mut world, P1, UnitType::MdTank, 7, 5, 100);
    let second = spawn_unit(&mut world, P1, UnitType::MdTank, 2, 5, 100);
    let blocker = spawn_unit(&mut world, P2, UnitType::Infantry, 5, 5, 100);
    let _enemy_art = spawn_unit(&mut world, P2, UnitType::Artillery, 9, 5, 100);

    let mut skip = HashSet::default();
    skip.insert(ally_far);
    let (entity, cmd) = decide_action(&mut world, P1, &skip).unwrap();
    assert_eq!(entity, second);
    assert!(
        matches!(cmd, AiCommand::Attack { target_entity, .. } if target_entity == blocker),
        "second MdTank must smash corridor blocker to reinforce ally on far_side, got {cmd:?}"
    );
}

#[test]
fn production_zero_delay_infantry_uses_exact_turn_math_and_breakthrough_escort() {
    let (world, master) = load_map5_world(GridTopology::Hex);
    let front = SingleBridgeFront::observe_world(&world, P1).unwrap();
    let extras = p1_full_extras();
    let avail = standard_avail(&master);
    let avail_refs: Vec<(UnitType, &UnitStats)> = avail.iter().map(|(ut, s)| (*ut, s)).collect();

    // Test A: Art x3 済、資金 20,000G、収入 10,000G、Inf 1体 -> MdTank(18,000G) 後に残2,000Gでも
    // ceil(16k/10k)==ceil(17k/10k)==2 となるため同ターンにゼロ遅延歩兵(1,000G)も購入する。
    let facs_a = vec![
        (GridPosition { x: 0, y: 4 }, Terrain::Factory),
        (GridPosition { x: 0, y: 5 }, Terrain::Capital),
    ];
    let scan_a = build_scan_from_world(
        &world,
        GridPosition { x: 0, y: 5 },
        15,
        20_000,
        10_000,
        facs_a.clone(),
        vec![],
        vec![
            (UnitType::Artillery, GridPosition { x: 1, y: 5 }),
            (UnitType::Artillery, GridPosition { x: 1, y: 4 }),
            (UnitType::Artillery, GridPosition { x: 1, y: 6 }),
            (UnitType::Infantry, GridPosition { x: 2, y: 5 }),
        ],
        vec![],
    );
    let purchases_a = front.decide_purchases(&scan_a, &extras, &facs_a, &avail_refs, 20_000);
    assert_eq!(
        purchases_a.iter().map(|p| p.unit_type).collect::<Vec<_>>(),
        vec![UnitType::MdTank, UnitType::Infantry],
        "must buy MdTank plus exact-turn zero-delay Infantry, got {purchases_a:?}"
    );

    // Test B: 敵島上に味方中戦車2両・歩兵0体・空き施設3 -> MdTank + 連続ゼロ遅延歩兵補充
    let facs_b = vec![
        (GridPosition { x: 0, y: 3 }, Terrain::City),
        (GridPosition { x: 0, y: 4 }, Terrain::Factory),
        (GridPosition { x: 0, y: 5 }, Terrain::Capital),
    ];
    let scan_b = build_scan_from_world(
        &world,
        GridPosition { x: 0, y: 5 },
        35,
        20_000,
        10_000,
        facs_b.clone(),
        vec![],
        vec![
            (UnitType::Artillery, GridPosition { x: 1, y: 5 }),
            (UnitType::Artillery, GridPosition { x: 1, y: 4 }),
            (UnitType::Artillery, GridPosition { x: 1, y: 6 }),
            (UnitType::MdTank, GridPosition { x: 7, y: 5 }),
            (UnitType::MdTank, GridPosition { x: 8, y: 5 }),
        ],
        vec![],
    );
    let purchases_b = front.decide_purchases(&scan_b, &extras, &facs_b, &avail_refs, 20_000);
    assert_eq!(
        purchases_b.iter().map(|p| p.unit_type).collect::<Vec<_>>(),
        vec![UnitType::MdTank, UnitType::Infantry, UnitType::Infantry],
        "after breakthrough with 2 tanks on far_side, must replenish multiple zero-delay Infantry, got {purchases_b:?}"
    );
}

#[test]
fn phase6_infantry_sprints_across_bridge_toward_capital_when_two_tanks_on_far() {
    // v7 P2 s1 再現: 敵島に味方中戦車2両がいるなら、敵ロケット射程内でも歩兵が橋を全力疾走する
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    for (x, y) in [(0, 3), (0, 4), (0, 5), (0, 6)] {
        set_property_owner(&mut world, x, y, Some(P1));
    }
    for (x, y) in [(7, 5), (8, 4), (8, 5), (8, 6), (9, 6)] {
        set_property_owner(&mut world, x, y, Some(P2));
    }
    let t1 = spawn_unit(&mut world, P2, UnitType::MdTank, 1, 4, 100);
    let t2 = spawn_unit(&mut world, P2, UnitType::MdTank, 2, 5, 100);
    let inf = spawn_unit(&mut world, P2, UnitType::Infantry, 5, 5, 100);
    let _enemy_rockets = spawn_unit(&mut world, P1, UnitType::Rockets, 0, 6, 100);
    let _enemy_inf = spawn_unit(&mut world, P1, UnitType::Infantry, 0, 5, 100);

    let mut skip = HashSet::default();
    skip.insert(t1);
    skip.insert(t2);
    let (entity, cmd) = decide_action(&mut world, P2, &skip).unwrap();
    assert_eq!(entity, inf);
    match cmd {
        AiCommand::Wait { target_pos } => {
            assert!(
                target_pos.x <= 3,
                "escorted Infantry must sprint toward enemy capital instead of bouncing, got {target_pos:?}"
            );
        }
        other => panic!("expected sprint Wait toward enemy capital, got {other:?}"),
    }
}

#[test]
fn phase2_tank_at_dist_1_sweeps_backline_and_hunts_enemy_indirect() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    for (x, y) in [(0, 3), (0, 4), (0, 5), (0, 6)] {
        set_property_owner(&mut world, x, y, Some(P1));
    }
    let t1 = spawn_unit(&mut world, P2, UnitType::MdTank, 1, 4, 100);
    let t2 = spawn_unit(&mut world, P2, UnitType::MdTank, 1, 5, 100);
    let rockets = spawn_unit(&mut world, P1, UnitType::Rockets, 0, 3, 100);
    let art = spawn_unit(&mut world, P1, UnitType::Artillery, 0, 4, 100);
    let _inf = spawn_unit(&mut world, P1, UnitType::Infantry, 0, 5, 100);

    let (entity, cmd) = decide_action(&mut world, P2, &HashSet::default()).unwrap();
    assert!(entity == t1 || entity == t2);
    match cmd {
        AiCommand::Attack { target_entity, .. } => {
            assert!(
                target_entity == rockets || target_entity == art,
                "MdTank at dist(cap)==1 must hunt enemy indirect, got {target_entity:?}"
            );
        }
        AiCommand::Wait { target_pos } => {
            assert_eq!(
                target_pos.x, 0,
                "MdTank at dist(cap)==1 must sweep deeper backline, not freeze at {target_pos:?}"
            );
        }
        other => panic!("expected indirect hunt or backline sweep, got {other:?}"),
    }
}

#[test]
fn phase4_5_infantry_holds_threatened_near_city_under_invasion() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    for (x, y) in [(8, 4), (8, 5), (8, 6), (9, 4), (9, 5), (9, 6)] {
        set_property_owner(&mut world, x, y, Some(P2));
    }
    let inf = spawn_unit(&mut world, P2, UnitType::Infantry, 8, 5, 80);
    let _enemy = spawn_unit(&mut world, P1, UnitType::Tank, 7, 5, 100);

    let (entity, cmd) = decide_action(&mut world, P2, &HashSet::default()).unwrap();
    assert_eq!(entity, inf);
    assert!(
        matches!(cmd, AiCommand::Wait { target_pos } if target_pos == GridPosition { x: 8, y: 5 }),
        "infantry on threatened near-side city (8,5) must hold instead of fleeing, got {cmd:?}"
    );
}

#[test]
fn phase1_does_not_freeze_infantry_on_own_prod_when_city_enemy_occupied() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    for (x, y) in [(8, 4), (8, 5), (8, 6), (9, 4), (9, 5), (9, 6)] {
        set_property_owner(&mut world, x, y, Some(P2));
    }
    set_property_owner(&mut world, 7, 5, Some(P1));
    let _art1 = spawn_unit(&mut world, P2, UnitType::Artillery, 8, 4, 100);
    let _art2 = spawn_unit(&mut world, P2, UnitType::Artillery, 8, 6, 100);
    let inf = spawn_unit(&mut world, P2, UnitType::Infantry, 8, 5, 100);
    let _tank = spawn_unit(&mut world, P2, UnitType::MdTank, 9, 5, 100);
    let _enemy = spawn_unit(&mut world, P1, UnitType::Tank, 7, 5, 100);

    let (entity, cmd) = decide_action(&mut world, P2, &HashSet::default()).unwrap();
    if entity == inf {
        assert!(
            !matches!(
                cmd,
                AiCommand::Wait { target_pos } if target_pos == GridPosition { x: 8, y: 5 }
            ),
            "infantry must not freeze in place on own_prod (8,5) when enemy occupies (7,5), got {cmd:?}"
        );
    }
}

#[test]
fn phase5_light_sp_gun_vacates_flank_launch_pad_when_md_tank_exists() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    let lsg = spawn_unit(&mut world, P1, UnitType::LightSpGun, 2, 4, 100);
    let tank = spawn_unit(&mut world, P1, UnitType::MdTank, 0, 5, 100);

    let mut skip = HashSet::default();
    skip.insert(tank);
    let (entity, cmd) = decide_action(&mut world, P1, &skip).unwrap();
    assert_eq!(entity, lsg);
    match cmd {
        AiCommand::Wait { target_pos } => {
            assert!(
                target_pos != GridPosition { x: 2, y: 4 }
                    && target_pos != GridPosition { x: 2, y: 6 }
                    && !(matches!(target_pos.x, 2..=6) && target_pos.y == 5),
                "LightSpGun must vacate launch pads and corridor when MdTank exists, got {target_pos:?}"
            );
        }
        other => panic!("expected Wait on rear non-launch tile, got {other:?}"),
    }
}

#[test]
fn production_p2_t7_enemy_infantry_at_7_5_still_builds_artillery_at_8_6() {
    // 軽歩兵の隣接予想ダメージは都市上で3と低く、(8,6)への砲台#2配備を妨げてはならない。
    // 一方、中戦車（予想ダメージ57 >= 40）が隣接しているときは(8,6)への据付を回避する。
    let (world, master) = load_map5_world(GridTopology::Hex);
    let front = SingleBridgeFront::observe_world(&world, P2).unwrap();
    let extras = p2_full_extras();
    let avail = standard_avail(&master);
    let avail_refs: Vec<(UnitType, &UnitStats)> = avail.iter().map(|(ut, s)| (*ut, s)).collect();
    let facs = vec![
        (GridPosition { x: 8, y: 5 }, Terrain::City),
        (GridPosition { x: 8, y: 6 }, Terrain::City),
        (GridPosition { x: 9, y: 4 }, Terrain::Factory),
        (GridPosition { x: 9, y: 5 }, Terrain::Capital),
        (GridPosition { x: 9, y: 6 }, Terrain::City),
    ];

    let scan_inf = build_scan_from_world(
        &world,
        GridPosition { x: 9, y: 5 },
        7,
        20_000,
        10_000,
        facs.clone(),
        vec![],
        vec![(UnitType::Artillery, GridPosition { x: 8, y: 4 })],
        vec![
            (UnitType::Infantry, GridPosition { x: 7, y: 5 }),
            (UnitType::Tank, GridPosition { x: 6, y: 5 }),
        ],
    );
    let p_inf = front.decide_purchases(&scan_inf, &extras, &facs, &avail_refs, 20_000);
    assert_eq!(p_inf.len(), 1);
    assert_eq!(
        p_inf[0].unit_type,
        UnitType::Artillery,
        "P2 must still build Artillery #2 at (8,6) when only Infantry is at (7,5), got {p_inf:?}"
    );
    assert_eq!(p_inf[0].fac, GridPosition { x: 8, y: 6 });

    let scan_md = build_scan_from_world(
        &world,
        GridPosition { x: 9, y: 5 },
        7,
        20_000,
        10_000,
        facs.clone(),
        vec![],
        vec![(UnitType::Artillery, GridPosition { x: 8, y: 4 })],
        vec![(UnitType::MdTank, GridPosition { x: 7, y: 5 })],
    );
    let p_md = front.decide_purchases(&scan_md, &extras, &facs, &avail_refs, 20_000);
    assert!(
        p_md.iter()
            .all(|p| !(p.unit_type == UnitType::Artillery && p.fac == GridPosition { x: 8, y: 6 })),
        "P2 must avoid building Artillery at (8,6) when enemy MdTank is adjacent at (7,5), got {p_md:?}"
    );
}

#[test]
fn phase5_light_sp_gun_never_parks_on_corridor_even_after_breakthrough() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    for (x, y) in [(0, 3), (0, 4), (0, 5), (0, 6), (1, 4), (1, 5), (1, 6)] {
        set_property_owner(&mut world, x, y, Some(P1));
    }
    let lsg = spawn_unit(&mut world, P1, UnitType::LightSpGun, 3, 5, 100);
    let far_tank = spawn_unit(&mut world, P1, UnitType::MdTank, 7, 5, 100);
    let _enemy = spawn_unit(&mut world, P2, UnitType::MdTank, 9, 5, 100);

    let mut skip = HashSet::default();
    skip.insert(far_tank);
    let (entity, cmd) = decide_action(&mut world, P1, &skip).unwrap();
    assert_eq!(entity, lsg);
    match cmd {
        AiCommand::Wait { target_pos } => {
            assert!(
                !(matches!(target_pos.x, 2..=6) && target_pos.y == 5),
                "LightSpGun must not park on corridor even after breakthrough, got {target_pos:?}"
            );
        }
        other => panic!("expected Wait off corridor, got {other:?}"),
    }
}

#[test]
fn phase2_prefers_deeper_empty_production_blockade_over_plain_chip() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    for (x, y) in [(7, 5), (8, 4), (8, 5), (8, 6), (9, 4), (9, 5), (9, 6)] {
        set_property_owner(&mut world, x, y, Some(P2));
    }
    let tank = spawn_unit(&mut world, P1, UnitType::MdTank, 7, 5, 100);
    let _far_ally = spawn_unit(&mut world, P1, UnitType::MdTank, 7, 4, 100);
    let _enemy_tank = spawn_unit(&mut world, P2, UnitType::Tank, 8, 6, 100);
    let _enemy_ind = spawn_unit(&mut world, P2, UnitType::Rockets, 9, 4, 100);

    let mut skip = HashSet::default();
    skip.insert(_far_ally);
    let (entity, cmd) = decide_action(&mut world, P1, &skip).unwrap();
    assert_eq!(entity, tank);
    match cmd {
        AiCommand::Wait { target_pos } | AiCommand::Attack { target_pos, .. } => {
            assert!(
                target_pos == GridPosition { x: 8, y: 5 }
                    || target_pos == GridPosition { x: 8, y: 4 },
                "MdTank must advance onto deeper enemy production facility instead of plain chip, got {target_pos:?}"
            );
        }
        other => panic!("expected deeper blockade Wait/Attack, got {other:?}"),
    }
}

#[test]
fn production_p1_does_not_seal_last_exit_with_art3_while_enemy_at_near_entry() {
    // 敵が橋入口 (2,5) に張り付き、自軍直接戦車が0両のときに (1,6) へ砲台#3を建てると
    // 首都 (0,5) 側から橋入口へ出る全経路が塞がれるため、砲台据付を見送って中戦車を生産する。
    let (world, master) = load_map5_world(GridTopology::Hex);
    let front = SingleBridgeFront::observe_world(&world, P1).unwrap();
    let extras = p1_full_extras();
    let avail = standard_avail(&master);
    let avail_refs: Vec<(UnitType, &UnitStats)> = avail.iter().map(|(ut, s)| (*ut, s)).collect();
    let facs = vec![
        (GridPosition { x: 0, y: 3 }, Terrain::City),
        (GridPosition { x: 0, y: 4 }, Terrain::Factory),
        (GridPosition { x: 0, y: 5 }, Terrain::Capital),
        (GridPosition { x: 0, y: 6 }, Terrain::City),
        (GridPosition { x: 1, y: 6 }, Terrain::City),
    ];
    let scan = build_scan_from_world(
        &world,
        GridPosition { x: 0, y: 5 },
        9,
        20_000,
        10_000,
        facs.clone(),
        vec![],
        vec![
            (UnitType::Artillery, GridPosition { x: 1, y: 5 }),
            (UnitType::Artillery, GridPosition { x: 1, y: 4 }),
        ],
        vec![(UnitType::Tank, GridPosition { x: 2, y: 5 })],
    );
    let purchases = front.decide_purchases(&scan, &extras, &facs, &avail_refs, 20_000);
    assert_eq!(
        purchases.first().map(|p| p.unit_type),
        Some(UnitType::MdTank),
        "must build MdTank instead of sealing last exit (1,6) with Artillery #3, got {purchases:?}"
    );
    assert!(
        purchases.iter().all(|p| p.unit_type != UnitType::Artillery),
        "must not build Artillery #3 when it seals last exit during bridge-mouth threat, got {purchases:?}"
    );
}

#[test]
fn production_square_builds_third_artillery_on_front_city() {
    // Square 盤面は橋頭堡をカバーできる非首都施設が2つしかないため、
    // 3門目を (1,5) へ配備できるよう strict_bridgehead_sites を緩和する。
    let (world, master) = load_map5_world(GridTopology::Square);
    let front = SingleBridgeFront::observe_world(&world, P1).unwrap();
    let extras = p1_full_extras();
    let avail = standard_avail(&master);
    let avail_refs: Vec<(UnitType, &UnitStats)> = avail.iter().map(|(ut, s)| (*ut, s)).collect();
    let facs = vec![
        (GridPosition { x: 0, y: 3 }, Terrain::City),
        (GridPosition { x: 0, y: 4 }, Terrain::Factory),
        (GridPosition { x: 0, y: 5 }, Terrain::Capital),
        (GridPosition { x: 0, y: 6 }, Terrain::City),
        (GridPosition { x: 1, y: 5 }, Terrain::City),
    ];
    let scan = build_scan_from_world(
        &world,
        GridPosition { x: 0, y: 5 },
        9,
        20_000,
        10_000,
        facs.clone(),
        vec![],
        vec![
            (UnitType::Artillery, GridPosition { x: 1, y: 4 }),
            (UnitType::Artillery, GridPosition { x: 1, y: 6 }),
        ],
        vec![],
    );
    let purchases = front.decide_purchases(&scan, &extras, &facs, &avail_refs, 20_000);
    assert_eq!(purchases.len(), 1);
    assert_eq!(purchases[0].unit_type, UnitType::Artillery);
    assert_eq!(purchases[0].fac, GridPosition { x: 1, y: 5 });
}

#[test]
fn phase3_prioritizes_exposed_enemy_artillery_on_plain_over_corridor_infantry_chip() {
    let (mut world, _) = load_map5_world(GridTopology::Hex);
    for (x, y) in [(7, 5), (8, 4), (8, 5), (8, 6), (9, 4), (9, 5), (9, 6)] {
        set_property_owner(&mut world, x, y, Some(P2));
    }
    let art = spawn_unit(&mut world, P2, UnitType::Artillery, 7, 5, 100);
    let exposed_enemy_art = spawn_unit(&mut world, P1, UnitType::Artillery, 2, 4, 100);
    let _corridor_mech = spawn_unit(&mut world, P1, UnitType::Mech, 4, 5, 100);

    let (entity, cmd) = decide_action(&mut world, P2, &HashSet::default()).unwrap();
    assert_eq!(entity, art);
    assert!(
        matches!(cmd, AiCommand::Attack { target_entity, .. } if target_entity == exposed_enemy_art),
        "Artillery must prioritize exposed enemy Artillery on plain (2,4) over non-lethal corridor Mech chip, got {cmd:?}"
    );
}

#[test]
fn production_p2_builds_art3_when_entry_enemy_is_covered_by_light_sp_gun() {
    // 橋入口 (6,5) の敵戦車が味方軽自走砲 (9,4)（射程2..3）の射程内なら、
    // 死角侵入ではないため (8,6) への砲台#3据付を見送らない。
    let (world, master) = load_map5_world(GridTopology::Hex);
    let front = SingleBridgeFront::observe_world(&world, P2).unwrap();
    let extras = p2_full_extras();
    let mut avail = standard_avail(&master);
    avail.push((
        UnitType::LightSpGun,
        unit_stats(&master, UnitType::LightSpGun),
    ));
    let avail_refs: Vec<(UnitType, &UnitStats)> = avail.iter().map(|(ut, s)| (*ut, s)).collect();
    let facs = vec![
        (GridPosition { x: 8, y: 5 }, Terrain::City),
        (GridPosition { x: 8, y: 6 }, Terrain::City),
        (GridPosition { x: 9, y: 5 }, Terrain::Capital),
        (GridPosition { x: 9, y: 6 }, Terrain::City),
    ];
    let scan = build_scan_from_world(
        &world,
        GridPosition { x: 9, y: 5 },
        10,
        20_000,
        10_000,
        facs.clone(),
        vec![],
        vec![
            (UnitType::Artillery, GridPosition { x: 8, y: 4 }),
            (UnitType::Artillery, GridPosition { x: 7, y: 5 }),
            (UnitType::LightSpGun, GridPosition { x: 9, y: 4 }),
        ],
        vec![(UnitType::Tank, GridPosition { x: 6, y: 5 })],
    );
    let purchases = front.decide_purchases(&scan, &extras, &facs, &avail_refs, 20_000);
    assert_eq!(purchases.len(), 1);
    assert_eq!(purchases[0].unit_type, UnitType::Artillery);
    assert_eq!(purchases[0].fac, GridPosition { x: 8, y: 6 });
}
