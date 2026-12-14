//! 小規模V4生産が読む盤面snapshot。

use super::capital_route::force_demand::{
    PostureBudgets, PostureValues, ROUTE_CONTEST_WINDOW, RoutePostureDecision, RoutePostureMemory,
    RouteProgress, RouteRegion, concentrate_route_efforts_with_theater, defend_outmatched_routes,
    region_holder, split_bridge_route_objectives, split_route_front_objectives,
};
use crate::ai::v4::capital_route::model::CAPITAL_ROUTE_REGION_RADIUS;
use crate::ai::v4::capital_route::node_operation::{
    capital_route_assault_authorized_from_dag, capital_route_dag_all_properties,
    capital_route_front_properties,
};
use crate::ai::v4::capital_route::topology::{
    armored_entry_bridge_gates, capital_route_topology_for, same_land_capital_front_reached,
};
use crate::resources::MovementType;

/// 進軍路の配分案を比べるとき、拠点や首都の収入を何ターン分の価値とみなすか。
const PROPERTY_VALUE_TURNS: u32 = 10;

use crate::ai::islands::{IslandId, IslandMap};
use crate::ai::v4::{
    AdoptedTurnPortfolio, Arc, CampaignPlanningObjective, CargoCapacity, DamageChart,
    EnemyFacilitySnapshot, EnemyProductionForecastTrace, Entity, Faction, GridPosition, HashMap,
    HashSet, Health, Map, MasterDataRegistry, MatchState, OccupantInfo, OpeningProductionPolicy,
    OperationKind, PlayerId, Players, ProductionPolicy, Property, Terrain, Transporting,
    UnitRegistry, UnitSnapshot, UnitStats, UnitType, World, logistics_plan, strategy_pipeline,
    victory_roadmap,
};

impl BoardScan {
    pub(in crate::ai::v4) fn collect_extended(
        world: &World,
        player_id: PlayerId,
        prepared: Option<&strategy_pipeline::ProductionScanPreparation>,
        queries: &BoardScanQueries,
    ) -> Option<Self> {
        let map = Arc::new(world.get_resource::<Map>()?.clone());
        let unit_registry = world.get_resource::<UnitRegistry>()?.clone();
        let damage_chart = Arc::new(world.get_resource::<DamageChart>()?.clone());
        let master_data = Arc::new(world.get_resource::<MasterDataRegistry>()?.clone());
        let current_turn = world
            .get_resource::<MatchState>()
            .map_or(1, |state| state.current_turn_number.0);
        let prepared = prepared?;
        let opening_policy = prepared.opening_policy;
        let funds = world
            .get_resource::<Players>()?
            .0
            .iter()
            .find(|p| p.id == player_id)
            .map(|p| p.funds)?;
        let logistics_plan = &prepared.logistics_plan;
        let logistics_ranks = logistics_plan
            .as_ref()
            .map(|plan| {
                plan.route_islands
                    .iter()
                    .enumerate()
                    .map(|(rank, island)| (*island, u32::try_from(rank).unwrap_or(u32::MAX)))
                    .collect::<HashMap<_, _>>()
            })
            .unwrap_or_default();
        let pending_capture_replacements = &prepared.pending_capture_replacements;
        let portfolio = &prepared.portfolio;
        let mut campaign_objectives: Vec<CampaignPlanningObjective> = portfolio
            .defenses
            .iter()
            .chain(portfolio.active_offensives.iter())
            .map(|assignment| {
                let eta = portfolio
                    .islands
                    .iter()
                    .find(|assessment| assessment.island_id == assignment.island_id)
                    .and_then(|assessment| assessment.friendly_capture_eta);
                CampaignPlanningObjective {
                    island_id: assignment.island_id,
                    kind: if assignment.decision
                        == crate::ai::island_campaign::IslandCampaignDecision::Defend
                    {
                        OperationKind::Defense
                    } else {
                        OperationKind::Capture
                    },
                    anchor: assignment.target_position,
                    objective_properties: assignment.capture_target_positions.clone(),
                    capture_eta: eta,
                    required_capture_survivors: usize::try_from(
                        assignment.requirement.capture_units,
                    )
                    .unwrap_or(usize::MAX),
                    logistics_rank: logistics_ranks.get(&assignment.island_id).copied(),
                    forced_target_enemies: HashSet::default(),
                    protected_capture_entities: world
                        .get_resource::<crate::ai::planning::decision::AdoptedTurnPortfolio>()
                        .and_then(|cache| {
                            cache.committed_capture_reservations(player_id, assignment.island_id)
                        })
                        .cloned()
                        .unwrap_or_else(|| assignment.capture_entities.iter().copied().collect()),
                    capture_replacement_pending: pending_capture_replacements
                        .contains(&assignment.island_id),
                    staging_anchor: assignment.target_position,
                    execution_authorized: true,
                }
            })
            .collect();

        // 同一ターン内で生産に失敗した施設を除外するためのクールダウン
        let cooldown: HashSet<(usize, usize)> = world
            .get_resource::<crate::ai::runtime::production_queue::AiProductionCooldown>()
            .map(|c| c.0.clone())
            .unwrap_or_default();

        // --- ユニットの走査 ---
        let mut occupied = HashSet::default();
        let mut my_units = Vec::new();
        let mut enemy_units = Vec::new();
        {
            for UnitRow {
                entity,
                pos,
                faction,
                stats,
                health,
                cargo,
                transporting,
            } in unit_rows(world, queries)
            {
                // 輸送中のユニットは盤面を占有しない
                if transporting.is_some() {
                    continue;
                }
                occupied.insert(*pos);
                let snapshot = UnitSnapshot {
                    entity: Some(entity),
                    pos: *pos,
                    hp: health.map_or(100, |h| h.current),
                    free_cargo: cargo.map_or(stats.max_cargo, |c| {
                        stats.max_cargo.saturating_sub(c.loaded.len() as u32)
                    }),
                    stats: stats.clone(),
                };
                if faction.0 == player_id {
                    my_units.push(snapshot);
                } else {
                    enemy_units.push(snapshot);
                }
            }
        }

        // ECSのテーブル順は部品の追加や登録順で変わる。戦闘予測の攻撃順へ
        // 格納順を持ち込まず、実EntityのID順を計画入力の正規順序とする。
        my_units.sort_unstable_by_key(|unit| unit.entity.map(Entity::to_bits));
        enemy_units.sort_unstable_by_key(|unit| unit.entity.map(Entity::to_bits));

        // --- 拠点の走査 ---
        let mut capital_pos = None;
        let mut open_properties = Vec::new();
        let mut neutral_properties = Vec::new();
        let mut facilities = Vec::new();
        let mut production_facilities = Vec::new();
        let mut enemy_income = 0u32;
        let mut enemy_production_slots = 0u32;
        let mut enemy_facilities = Vec::new();
        let mut my_income = 0u32;
        let mut owned_airport_count = 0u32;
        let mut owned_properties = Vec::new();
        let mut enemy_capital = world
            .get_resource::<victory_roadmap::VictoryRoadmapRegistry>()
            .and_then(|registry| registry.roadmap(player_id))
            .and_then(|roadmap| roadmap.enemy_capital);
        let mut property_entities = HashMap::default();
        {
            let properties = property_rows(world, queries).collect::<Vec<_>>();
            let mut enemy_capitals = HashMap::default();
            for PropertyRow { entity, pos, prop } in properties.iter().copied() {
                property_entities.insert(*pos, entity);
                if prop.owner_id == Some(player_id) && prop.terrain == Terrain::Capital {
                    capital_pos = Some(*pos);
                } else if let Some(owner) = prop.owner_id
                    && prop.terrain == Terrain::Capital
                {
                    enemy_capitals.insert(owner, *pos);
                    enemy_capital.get_or_insert(*pos);
                }
            }
            for PropertyRow { pos, prop, .. } in properties.iter().copied() {
                let income = master_data.landscape_income(prop.terrain.as_str());
                let is_facility = master_data.is_production_facility(prop.terrain.as_str());
                match prop.owner_id {
                    Some(owner) if owner == player_id => {
                        my_income = my_income.saturating_add(income);
                        owned_properties.push((*pos, prop.terrain));
                        if prop.terrain == Terrain::Airport
                            && crate::systems::production::is_within_production_range(
                                capital_pos.as_slice(),
                                pos.x,
                                pos.y,
                                map.topology,
                            )
                        {
                            owned_airport_count = owned_airport_count.saturating_add(1);
                        }
                        let is_in_production_range = is_facility
                            && crate::systems::production::is_within_production_range(
                                capital_pos.as_slice(),
                                pos.x,
                                pos.y,
                                map.topology,
                            );
                        if is_in_production_range {
                            production_facilities.push((*pos, prop.terrain));
                        }
                        // 現在手番に命令できるのは、全生産施設のうち空いているものだけ。
                        if is_in_production_range
                            && !occupied.contains(pos)
                            && !cooldown.contains(&(pos.x, pos.y))
                        {
                            facilities.push((*pos, prop.terrain));
                        }
                    }
                    Some(owner) => {
                        enemy_income = enemy_income.saturating_add(income);
                        let is_usable_enemy_facility = is_facility
                            && enemy_capitals.get(&owner).is_some_and(|capital| {
                                crate::systems::production::is_within_production_range(
                                    std::slice::from_ref(capital),
                                    pos.x,
                                    pos.y,
                                    map.topology,
                                )
                            });
                        if is_usable_enemy_facility {
                            enemy_production_slots += 1;
                            enemy_facilities.push(EnemyFacilitySnapshot {
                                pos: *pos,
                                terrain: prop.terrain,
                            });
                        }
                        open_properties.push(*pos);
                    }
                    None => {
                        open_properties.push(*pos);
                        neutral_properties.push(*pos);
                    }
                }
            }
        }

        if facilities.is_empty() {
            return None;
        }

        let mut available_types: Vec<(UnitType, UnitStats)> = unit_registry
            .0
            .iter()
            .map(|(unit_type, stats)| (*unit_type, stats.clone()))
            .collect();
        // HashMapの走査順で同値候補の採否が変わらないよう、兵種IDも固定する。
        available_types.sort_unstable_by_key(|(unit_type, _)| unit_type.as_str());

        let island_map = crate::ai::islands::IslandMap::analyze(&map);
        let enemy_capital_island = enemy_capital
            .and_then(|position| island_map.get_island_at(&position))
            .map(|island| island.id);
        let home_island = capital_pos
            .and_then(|position| island_map.get_island_at(&position))
            .map(|island| island.id);
        if home_island.is_some()
            && home_island == enemy_capital_island
            && let (Some(home), Some(capital)) = (capital_pos, enemy_capital)
        {
            let gates = armored_entry_bridge_gates(&map, &master_data, home, capital);
            let unit_targets = squad_unit_targets(world, player_id);
            campaign_objectives = split_bridge_route_objectives(
                &map,
                campaign_objectives,
                &gates,
                &my_units,
                &unit_targets,
            );
        }
        let completed_route_island = logistics_plan.as_ref().and_then(|plan| {
            plan.route_islands
                .iter()
                .rev()
                .copied()
                .find(|island| !plan.selected_islands.contains(island))
        });
        let property_positions = owned_properties
            .iter()
            .map(|(position, _)| *position)
            .chain(open_properties.iter().copied())
            .collect::<HashSet<_>>();
        let staging_anchor = enemy_capital.and_then(|capital| {
            let forward_property = owned_properties
                .iter()
                .filter(|(position, _)| {
                    completed_route_island.is_none_or(|expected| {
                        island_map
                            .get_island_at(position)
                            .is_some_and(|island| island.id == expected)
                    })
                })
                .min_by_key(|(position, _)| {
                    map.distance(position.x, position.y, capital.x, capital.y)
                })
                .or_else(|| {
                    owned_properties.iter().min_by_key(|(position, _)| {
                        map.distance(position.x, position.y, capital.x, capital.y)
                    })
                })
                .map(|(position, _)| *position)?;
            let expected_island = island_map
                .get_island_at(&forward_property)
                .map(|island| island.id);
            // 集結地点は施設上へ置かない。前線拠点に隣接する空き地を優先し、
            // 完全編成待ちのCombat Entityが生産口を塞ぐことを防ぐ。
            (0..map.height)
                .flat_map(|y| (0..map.width).map(move |x| GridPosition { x, y }))
                .filter(|position| !property_positions.contains(position))
                .filter(|position| !occupied.contains(position))
                .filter(|position| {
                    island_map.get_island_at(position).map(|island| island.id) == expected_island
                })
                .min_by_key(|position| {
                    (
                        map.distance(
                            position.x,
                            position.y,
                            forward_property.x,
                            forward_property.y,
                        ),
                        map.distance(position.x, position.y, capital.x, capital.y),
                        position.y,
                        position.x,
                    )
                })
                .or(Some(forward_property))
        });
        let capital_assault_authorized = enemy_capital_island.is_some_and(|capital_island| {
            if home_island != Some(capital_island) {
                return logistics_plan
                    .as_ref()
                    .is_some_and(|plan| plan.selected_islands.is_empty());
            }
            let Some(home) = capital_pos else {
                return false;
            };
            let Some(capital) = enemy_capital else {
                return false;
            };
            let route_distance = map.distance(home.x, home.y, capital.x, capital.y).max(1);
            let forward_distance = owned_properties
                .iter()
                .filter(|(position, _)| {
                    island_map
                        .get_island_at(position)
                        .is_some_and(|island| island.id == capital_island)
                })
                .map(|(position, _)| map.distance(position.x, position.y, capital.x, capital.y))
                .min()
                .unwrap_or(u32::MAX);
            // DAGが存在する地図では、側方の所有地ではなく各routeの先頭未確保拠点を
            // 正本にする。Topology未初期化の単体テストなどだけ、従来の距離判定へ
            // フォールバックする。
            capital_route_assault_authorized_from_dag(world, player_id, capital_island)
                .unwrap_or_else(|| {
                    same_land_capital_front_reached(route_distance, forward_distance)
                })
        });
        if let (Some(capital), Some(capital_island), Some(staging_anchor)) =
            (enemy_capital, enemy_capital_island, staging_anchor)
        {
            campaign_objectives.push(CampaignPlanningObjective {
                island_id: capital_island,
                kind: OperationKind::AssaultCapital,
                anchor: capital,
                objective_properties: vec![capital],
                capture_eta: None,
                required_capture_survivors: 0,
                logistics_rank: None,
                // 同じ陸塊の全敵を強制対象にしない。局地Captureと首都のanchorへ
                // 到着できる敵を最寄りOperationへ一意に割り当てる。
                forced_target_enemies: HashSet::default(),
                protected_capture_entities: HashSet::default(),
                capture_replacement_pending: false,
                staging_anchor,
                execution_authorized: capital_assault_authorized,
            });
        }

        Some(BoardScan {
            map,
            master_data,
            damage_chart,
            current_turn,
            economy_anchors: Vec::new(),
            route_posture: None,
            owned_cities: Vec::new(),
            opening_policy: Some(opening_policy),
            funds,
            capital_position: capital_pos,
            free_facilities: facilities,
            production_facilities,
            available_types,
            my_units,
            ferried_units: Vec::new(),
            enemy_units,
            owned_airport_count,
            property_entities,
            open_properties,
            neutral_properties,
            enemy_income,
            enemy_production_slots,
            enemy_facilities,
            my_income,
            campaign_objectives,
            capital_assault_authorized,
            capital_staging_anchor: staging_anchor,
            enemy_production_forecast: EnemyProductionForecastTrace::default(),
        })
    }
}

/// 生産候補の経路計算に必要な、現在の占有マスを組み立てる。
///
/// `BoardScan` は相手のPlayerIdを保持しないため、相手側には自軍と異なるダミーIDを
/// 置く。距離計算が必要とするのは「自軍か否か」だけであり、敵勢力どうしを区別する
/// 必要はない。
pub(in crate::ai::v4) fn scanned_occupants(
    scan: &BoardScan,
    player_id: PlayerId,
) -> HashMap<(usize, usize), OccupantInfo> {
    let opposing_player = PlayerId(player_id.0.saturating_add(1));
    scan.my_units
        .iter()
        .map(|unit| (unit, player_id))
        .chain(scan.enemy_units.iter().map(|unit| (unit, opposing_player)))
        .map(|(unit, owner)| {
            (
                (unit.pos.x, unit.pos.y),
                OccupantInfo {
                    player_id: owner,
                    is_transport: unit.stats.max_cargo > 0,
                    unit_type: unit.stats.unit_type,
                    loadable_types: unit.stats.loadable_unit_types.clone(),
                    free_slots: unit.free_cargo,
                },
            )
        })
        .collect()
}

/// 盤面から生産判断に必要な観測量をすべて取り出したもの。
#[derive(Clone)]
pub(in crate::ai::v4) struct BoardScan {
    /// 同じ手番の複数作戦へ渡す不変盤面。作戦ごとの全量cloneを避ける。
    pub(in crate::ai::v4) map: Arc<Map>,
    pub(in crate::ai::v4) master_data: Arc<MasterDataRegistry>,
    pub(in crate::ai::v4) damage_chart: Arc<DamageChart>,
    pub(in crate::ai::v4) current_turn: u32,
    /// 自軍の都市（砲台の補給先）。標準経路だけが求める。
    pub(in crate::ai::v4) owned_cities: Vec<GridPosition>,
    /// 戦力節約で守る進軍路のDefense作戦地点と、そこへ使ってよい生産額（評価で割り振った
    /// 互角分）。保持できる最も安い編成を買い、保持できなくてもこの額までしか使わない。
    pub(in crate::ai::v4) economy_anchors: Vec<(GridPosition, u32)>,
    /// 遂行する進軍路の配分案（[`crate::ai::v4::RoutePostureMemory`]へ持ち越す）。
    pub(in crate::ai::v4) route_posture: Option<RoutePostureDecision>,
    /// テスト用の直接構築では未指定を標準側として扱う。実盤面走査では必ず設定する。
    pub(in crate::ai::v4) opening_policy: Option<OpeningProductionPolicy>,
    pub(in crate::ai::v4) funds: u32,
    /// 砲台の首都側防衛可否を、作戦名でなく実座標から判定する。
    pub(in crate::ai::v4) capital_position: Option<GridPosition>,
    /// 生産可能な施設（未占有・生産範囲内・クールダウン対象外）
    pub(in crate::ai::v4) free_facilities: Vec<(GridPosition, Terrain)>,
    /// 次ターン以降に空くことを見込める、生産範囲内の全所有施設。
    pub(in crate::ai::v4) production_facilities: Vec<(GridPosition, Terrain)>,
    pub(in crate::ai::v4) available_types: Vec<(UnitType, UnitStats)>,
    pub(in crate::ai::v4) my_units: Vec<UnitSnapshot>,
    /// 補給輸送車に積載中の自軍砲台（盤面占有はしないが、既存戦力・進軍路戦力には含める）。
    pub(in crate::ai::v4) ferried_units: Vec<UnitSnapshot>,
    pub(in crate::ai::v4) enemy_units: Vec<UnitSnapshot>,
    /// 首都の生産範囲内にある所有空港総数（占有中を含む）
    pub(in crate::ai::v4) owned_airport_count: u32,
    /// 盤面上の物件位置から安定ID（Entity）を引く辞書
    pub property_entities: HashMap<GridPosition, Entity>,
    /// 自軍が保有していない拠点（中立・敵）
    pub(in crate::ai::v4) open_properties: Vec<GridPosition>,
    /// まだどの勢力も所有していない拠点。初動の物件レース対象を敵領から分離する。
    pub(in crate::ai::v4) neutral_properties: Vec<GridPosition>,
    pub(in crate::ai::v4) enemy_income: u32,
    pub(in crate::ai::v4) enemy_production_slots: u32,
    pub(in crate::ai::v4) enemy_facilities: Vec<EnemyFacilitySnapshot>,
    pub(in crate::ai::v4) my_income: u32,
    /// 島campaignが実行を決めた作戦。汎用clusterへ事後照合せず、このanchorと
    /// IslandIdをCombat生産計画の入力としてそのまま使う。
    pub(in crate::ai::v4) campaign_objectives: Vec<CampaignPlanningObjective>,
    /// 首都攻略部隊を前進させてよいのは、固定兵站経路の確保後だけである。
    pub(in crate::ai::v4) capital_assault_authorized: bool,
    /// 編成中の首都攻略部隊を、生産施設から退避させて集結する自軍拠点。
    pub(in crate::ai::v4) capital_staging_anchor: Option<GridPosition>,
    /// 敵の実生産履歴から推定した、次手番の生産量。将来脅威の見込み額にだけ使う。
    pub(in crate::ai::v4) enemy_production_forecast: EnemyProductionForecastTrace,
}

impl BoardScan {
    pub(in crate::ai::v4) fn collect(
        world: &World,
        player_id: PlayerId,
        prepared: Option<&strategy_pipeline::ProductionScanPreparation>,
        queries: &BoardScanQueries,
        policy: ProductionPolicy,
    ) -> Option<Self> {
        // 小規模マップのV4は extended 側の実装を使う。
        if policy == ProductionPolicy::SmallMap {
            return Self::collect_extended(world, player_id, prepared, queries);
        }
        let map = Arc::new(world.get_resource::<Map>()?.clone());
        let unit_registry = world.get_resource::<UnitRegistry>()?.clone();
        let damage_chart = Arc::new(world.get_resource::<DamageChart>()?.clone());
        let master_data = Arc::new(world.get_resource::<MasterDataRegistry>()?.clone());
        let funds = world
            .get_resource::<Players>()?
            .0
            .iter()
            .find(|p| p.id == player_id)
            .map(|p| p.funds)?;
        let logistics_plan = world
            .get_resource::<logistics_plan::V4LogisticsPlanRegistry>()
            .and_then(|registry| registry.plan(player_id))
            .cloned();
        let logistics_ranks = logistics_plan
            .as_ref()
            .map(|plan| {
                plan.route_islands
                    .iter()
                    .enumerate()
                    .map(|(rank, island)| (*island, u32::try_from(rank).unwrap_or(u32::MAX)))
                    .collect::<HashMap<_, _>>()
            })
            .unwrap_or_default();
        let mut campaign_objectives: Vec<CampaignPlanningObjective> = world
            .get_resource::<AdoptedTurnPortfolio>()
            .and_then(|cache| cache.campaign_portfolio(player_id))
            .map(|portfolio| {
                portfolio
                    .defenses
                    .iter()
                    .chain(portfolio.active_offensives.iter())
                    .map(|assignment| {
                        let eta = portfolio
                            .islands
                            .iter()
                            .find(|assessment| assessment.island_id == assignment.island_id)
                            .and_then(|assessment| assessment.friendly_capture_eta);
                        CampaignPlanningObjective {
                            capture_replacement_pending: false,
                            island_id: assignment.island_id,
                            kind: if assignment.decision
                                == crate::ai::island_campaign::IslandCampaignDecision::Defend
                            {
                                OperationKind::Defense
                            } else {
                                OperationKind::Capture
                            },
                            anchor: assignment.target_position,
                            objective_properties: assignment.capture_target_positions.clone(),
                            capture_eta: eta,
                            required_capture_survivors: usize::try_from(
                                assignment.requirement.capture_units,
                            )
                            .unwrap_or(usize::MAX),
                            logistics_rank: logistics_ranks.get(&assignment.island_id).copied(),
                            forced_target_enemies: HashSet::default(),
                            protected_capture_entities: world.get_resource::<crate::ai::planning::decision::AdoptedTurnPortfolio>()
                    .and_then(|cache| cache.committed_capture_reservations(player_id, assignment.island_id))
                    .cloned().unwrap_or_else(|| assignment.capture_entities.iter().copied().collect()),
                            staging_anchor: assignment.target_position,
                            execution_authorized: true,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();

        // 同一ターン内で生産に失敗した施設を除外するためのクールダウン
        let cooldown: HashSet<(usize, usize)> = world
            .get_resource::<crate::ai::runtime::production_queue::AiProductionCooldown>()
            .map(|c| c.0.clone())
            .unwrap_or_default();

        // --- ユニットの走査 ---
        let mut occupied = HashSet::default();
        let mut my_units = Vec::new();
        let mut enemy_units = Vec::new();
        {
            for UnitRow {
                entity,
                pos,
                faction,
                stats,
                health,
                cargo,
                transporting,
            } in unit_rows(world, queries)
            {
                // 輸送中のユニットは盤面を占有しない
                if transporting.is_some() {
                    continue;
                }
                occupied.insert(*pos);
                let snapshot = UnitSnapshot {
                    entity: Some(entity),
                    pos: *pos,
                    hp: health.map_or(100, |h| h.current),
                    free_cargo: cargo.map_or(stats.max_cargo, |c| {
                        stats.max_cargo.saturating_sub(c.loaded.len() as u32)
                    }),
                    stats: stats.clone(),
                };
                if faction.0 == player_id {
                    my_units.push(snapshot);
                } else {
                    enemy_units.push(snapshot);
                }
            }
        }
        let mut ferried_units = Vec::new();
        for UnitRow {
            entity,
            faction,
            stats,
            health,
            transporting,
            ..
        } in unit_rows(world, queries)
        {
            let Some(carrier_entity) = transporting.map(|t| t.0) else {
                continue;
            };
            if faction.0 != player_id || !crate::ai::v4::artillery_ferry::is_ferried_gun(stats) {
                continue;
            }
            if let Some(carrier) = my_units
                .iter()
                .find(|u| u.entity == Some(carrier_entity))
                .filter(|u| crate::ai::v4::artillery_ferry::is_artillery_carrier(&u.stats))
            {
                ferried_units.push(UnitSnapshot {
                    entity: Some(entity),
                    pos: carrier.pos,
                    hp: health.map_or(100, |h| h.current),
                    free_cargo: 0,
                    stats: stats.clone(),
                });
            }
        }
        ferried_units.sort_unstable_by_key(|unit| unit.entity.map(Entity::to_bits));

        // --- 拠点の走査 ---
        let mut capital_pos = None;
        let mut open_properties = Vec::new();
        let mut facilities = Vec::new();
        let mut production_facilities = Vec::new();
        let mut enemy_income = 0u32;
        let mut enemy_production_slots = 0u32;
        let mut enemy_facilities = Vec::new();
        let mut my_income = 0u32;
        let mut owned_airport_count = 0u32;
        let mut owned_properties = Vec::new();
        let mut enemy_capital = world
            .get_resource::<victory_roadmap::VictoryRoadmapRegistry>()
            .and_then(|registry| registry.roadmap(player_id))
            .and_then(|roadmap| roadmap.enemy_capital);
        {
            let properties = property_rows(world, queries).collect::<Vec<_>>();
            let mut enemy_capitals = HashMap::default();
            for PropertyRow { pos, prop, .. } in properties.iter().copied() {
                if prop.owner_id == Some(player_id) && prop.terrain == Terrain::Capital {
                    capital_pos = Some(*pos);
                } else if let Some(owner) = prop.owner_id
                    && prop.terrain == Terrain::Capital
                {
                    enemy_capitals.insert(owner, *pos);
                    enemy_capital.get_or_insert(*pos);
                }
            }
            for PropertyRow { pos, prop, .. } in properties.iter().copied() {
                let income = master_data.landscape_income(prop.terrain.as_str());
                let is_facility = master_data.is_production_facility(prop.terrain.as_str());
                match prop.owner_id {
                    Some(owner) if owner == player_id => {
                        my_income = my_income.saturating_add(income);
                        owned_properties.push((*pos, prop.terrain));
                        if prop.terrain == Terrain::Airport
                            && crate::systems::production::is_within_production_range(
                                capital_pos.as_slice(),
                                pos.x,
                                pos.y,
                                map.topology,
                            )
                        {
                            owned_airport_count = owned_airport_count.saturating_add(1);
                        }
                        let is_in_production_range = is_facility
                            && crate::systems::production::is_within_production_range(
                                capital_pos.as_slice(),
                                pos.x,
                                pos.y,
                                map.topology,
                            );
                        if is_in_production_range {
                            production_facilities.push((*pos, prop.terrain));
                        }
                        // 現在手番に命令できるのは、全生産施設のうち空いているものだけ。
                        if is_in_production_range
                            && !occupied.contains(pos)
                            && !cooldown.contains(&(pos.x, pos.y))
                        {
                            facilities.push((*pos, prop.terrain));
                        }
                    }
                    Some(owner) => {
                        enemy_income = enemy_income.saturating_add(income);
                        let is_usable_enemy_facility = is_facility
                            && enemy_capitals.get(&owner).is_some_and(|capital| {
                                crate::systems::production::is_within_production_range(
                                    std::slice::from_ref(capital),
                                    pos.x,
                                    pos.y,
                                    map.topology,
                                )
                            });
                        if is_usable_enemy_facility {
                            enemy_production_slots += 1;
                            enemy_facilities.push(EnemyFacilitySnapshot {
                                pos: *pos,
                                terrain: prop.terrain,
                            });
                        }
                        open_properties.push(*pos);
                    }
                    None => open_properties.push(*pos),
                }
            }
        }

        if facilities.is_empty() {
            return None;
        }

        let available_types: Vec<(UnitType, UnitStats)> = unit_registry
            .0
            .iter()
            .map(|(unit_type, stats)| (*unit_type, stats.clone()))
            .collect();

        let island_map = crate::ai::islands::IslandMap::analyze(&map);
        let enemy_capital_island = enemy_capital
            .and_then(|position| island_map.get_island_at(&position))
            .map(|island| island.id);
        let home_island = capital_pos
            .and_then(|position| island_map.get_island_at(&position))
            .map(|island| island.id);
        // 戦力節約で守る進軍路の地点（OPENWARS_CONCENTRATEのときだけ埋まる）。
        let mut economy_anchors = Vec::new();
        let mut route_posture = None;
        // 同一陸塊の首都戦役では、島単位の一つのCapture目標を首都ルートの進軍路ごとに分け、
        // 生産の作戦を配置側の前線（進軍路）と揃える。敵首都は首都作戦が担う。
        if home_island.is_some()
            && home_island == enemy_capital_island
            && let Some(island) = home_island
            && let Some(fronts) = capital_route_front_properties(world, player_id, island)
        {
            let route_properties =
                route_targets(fronts, enemy_capital, keep_capital_target_enabled());
            let unit_targets = squad_unit_targets(world, player_id);
            campaign_objectives = split_route_front_objectives(
                &map,
                campaign_objectives,
                &route_properties,
                &my_units,
                &unit_targets,
            );
            let own_positions = owned_properties
                .iter()
                .map(|(position, _)| *position)
                .collect::<Vec<_>>();
            let budget_turns = 1;
            // 占領役（最も安い占領可能な地上兵）の足で、移動コストを加味した実ターンを測る。
            let capturer = available_types
                .iter()
                .filter(|(_, stats)| {
                    stats.can_capture
                        && stats.cost > 0
                        && !matches!(stats.movement_type, MovementType::Air | MovementType::Ship)
                })
                .min_by_key(|(unit_type, stats)| (stats.cost, unit_type.as_str()))
                .map(|(_, stats)| stats.clone());
            if let Some(capturer) = capturer {
                // 拠点は拠点あたりの収入を、敵首都は敵の総収入を、数ターン分の価値とみなす。
                let property_count = u32::try_from(owned_properties.len().max(1)).unwrap_or(1);
                let values = PostureValues {
                    property: (my_income / property_count).saturating_mul(PROPERTY_VALUE_TURNS),
                    capital: enemy_income.saturating_mul(PROPERTY_VALUE_TURNS),
                    own_capital: my_income.saturating_mul(PROPERTY_VALUE_TURNS),
                    capturer: capturer.cost,
                };
                // 見積もり期間内に生産から戦場へ届く額（期間の最終手番の生産は間に合わない）。
                let window_income_turns = ROUTE_CONTEST_WINDOW.saturating_sub(1);
                let budgets = PostureBudgets {
                    own: funds.saturating_add(my_income.saturating_mul(window_income_turns)),
                    enemy: enemy_income.saturating_mul(window_income_turns),
                    income: my_income,
                };
                let mut cache = crate::ai::turn_distance::ActionTurnDistanceCache::default();
                let mut enemy_cache = crate::ai::turn_distance::ActionTurnDistanceCache::default();
                let mut turns = |from: GridPosition, to: GridPosition| {
                    crate::ai::v4::property_control::capture_arrival_turns(
                        &map,
                        &master_data,
                        (from.x, from.y),
                        (to.x, to.y),
                        capturer.movement_type,
                        capturer.max_movement,
                        capturer.max_fuel,
                        player_id,
                        &mut cache,
                    )
                };
                // 首都ルートDAGの地域（ノード作戦の拠点群）と、その保持者。
                let regions = route_regions(world, queries, player_id, island);
                let region_state = regions
                    .iter()
                    .map(|region| (region.anchor, region.holder))
                    .collect::<Vec<_>>();
                // 前手番の配分案を引き継ぐ。主戦場を切り替えるかどうかは concentrate_route_efforts 内で
                // 進軍路の目標拠点の確保状況と残敵から判定する。
                let decided = world
                    .get_resource::<RoutePostureMemory>()
                    .and_then(|memory| memory.by_player.get(&player_id))
                    .cloned();
                let all_own_units = my_units
                    .iter()
                    .chain(&ferried_units)
                    .cloned()
                    .collect::<Vec<_>>();
                // 各進軍路の未確保拠点（DAG上の並び全体）。進軍路の見通しを、最も手前の
                // 目標一つではなく前線の拠点の集合で測るのに使う。
                let all_route_properties =
                    capital_route_dag_all_properties(world, player_id, island).unwrap_or_default();
                let route_members = campaign_objectives
                    .iter()
                    .map(|objective| {
                        all_route_properties
                            .iter()
                            .find(|properties| {
                                objective.kind == OperationKind::Capture
                                    && properties.contains(&objective.anchor)
                            })
                            .cloned()
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>();
                let (route_progress, initial_route_targets) = compute_route_progress(
                    world,
                    queries,
                    &map,
                    &island_map,
                    player_id,
                    island,
                    capital_pos,
                    enemy_capital,
                    &campaign_objectives,
                    &route_members,
                    decided.as_ref().map(|d| &d.initial_route_targets),
                );
                let efforts = concentrate_route_efforts_with_theater(
                    &map,
                    campaign_objectives,
                    &all_own_units,
                    &enemy_units,
                    &own_positions,
                    &regions,
                    (capital_pos, enemy_capital),
                    budgets,
                    values,
                    decided.as_ref(),
                    &route_members,
                    &route_progress,
                    crate::ai::v4::capital_route::force_demand::TheaterPlan::from_env(player_id),
                    &mut |unit: &UnitSnapshot, to: GridPosition| {
                        // 敵部隊ごとの足（移動タイプ・移動力・燃料）で要衝への到着手番を測る。
                        crate::ai::v4::property_control::capture_arrival_turns(
                            &map,
                            &master_data,
                            (unit.pos.x, unit.pos.y),
                            (to.x, to.y),
                            unit.stats.movement_type,
                            unit.stats.max_movement,
                            unit.stats.max_fuel,
                            player_id,
                            &mut enemy_cache,
                        )
                    },
                    &mut turns,
                );
                campaign_objectives = efforts.objectives;
                economy_anchors = efforts.economy_anchors;
                route_posture = efforts.posture.map(|main| RoutePostureDecision {
                    main,
                    main_route_key: efforts.main_route_key,
                    initial_route_targets,
                    regions: region_state,
                    orders: efforts.orders,
                });
            }
            // 配分案で各進軍路の攻守を決めた場合は、それに従う。
            if route_posture.is_none() {
                let all_own_units = my_units
                    .iter()
                    .chain(&ferried_units)
                    .cloned()
                    .collect::<Vec<_>>();
                campaign_objectives = defend_outmatched_routes(
                    &map,
                    campaign_objectives,
                    &all_own_units,
                    &enemy_units,
                    &own_positions,
                    funds.saturating_add(my_income.saturating_mul(budget_turns)),
                    // 敵の見込み生産を比較に入れるかは実験中（OPENWARS_ROUTE_ENEMY_BUDGET）。
                    if std::env::var_os("OPENWARS_ROUTE_ENEMY_BUDGET").is_some() {
                        enemy_income.saturating_mul(budget_turns)
                    } else {
                        0
                    },
                );
            }
        }
        let completed_route_island = logistics_plan.as_ref().and_then(|plan| {
            plan.route_islands
                .iter()
                .rev()
                .copied()
                .find(|island| !plan.selected_islands.contains(island))
        });
        let property_positions = owned_properties
            .iter()
            .map(|(position, _)| *position)
            .chain(open_properties.iter().copied())
            .collect::<HashSet<_>>();
        let staging_anchor = enemy_capital.and_then(|capital| {
            let forward_property = owned_properties
                .iter()
                .filter(|(position, _)| {
                    completed_route_island.is_none_or(|expected| {
                        island_map
                            .get_island_at(position)
                            .is_some_and(|island| island.id == expected)
                    })
                })
                .min_by_key(|(position, _)| {
                    map.distance(position.x, position.y, capital.x, capital.y)
                })
                .or_else(|| {
                    owned_properties.iter().min_by_key(|(position, _)| {
                        map.distance(position.x, position.y, capital.x, capital.y)
                    })
                })
                .map(|(position, _)| *position)?;
            let expected_island = island_map
                .get_island_at(&forward_property)
                .map(|island| island.id);
            // 集結地点は施設上へ置かない。前線拠点に隣接する空き地を優先し、
            // 完全編成待ちのCombat Entityが生産口を塞ぐことを防ぐ。
            (0..map.height)
                .flat_map(|y| (0..map.width).map(move |x| GridPosition { x, y }))
                .filter(|position| !property_positions.contains(position))
                .filter(|position| !occupied.contains(position))
                .filter(|position| {
                    island_map.get_island_at(position).map(|island| island.id) == expected_island
                })
                .min_by_key(|position| {
                    (
                        map.distance(
                            position.x,
                            position.y,
                            forward_property.x,
                            forward_property.y,
                        ),
                        map.distance(position.x, position.y, capital.x, capital.y),
                        position.y,
                        position.x,
                    )
                })
                .or(Some(forward_property))
        });
        let logistics_ready = logistics_plan
            .as_ref()
            .is_some_and(|plan| plan.selected_islands.is_empty());
        let capital_assault_authorized = enemy_capital_island.is_some_and(|capital_island| {
            let geography = CapitalAssaultGeography {
                home_island,
                capital_island,
                home_pos: capital_pos,
                enemy_capital_pos: enemy_capital,
            };
            is_capital_assault_authorized(
                geography,
                &map,
                &island_map,
                owned_properties.iter().map(|(position, _)| position),
                open_properties.iter(),
                logistics_ready,
            )
        });
        if let (Some(capital), Some(capital_island), Some(staging_anchor)) =
            (enemy_capital, enemy_capital_island, staging_anchor)
        {
            campaign_objectives.push(CampaignPlanningObjective {
                capture_replacement_pending: false,
                island_id: capital_island,
                kind: OperationKind::AssaultCapital,
                anchor: capital,
                objective_properties: vec![capital],
                capture_eta: None,
                required_capture_survivors: 0,
                logistics_rank: None,
                // 同じ陸塊の全敵を強制対象にしない。局地Captureと首都のanchorへ
                // 到着できる敵を最寄りOperationへ一意に割り当てる。
                forced_target_enemies: HashSet::default(),
                protected_capture_entities: HashSet::default(),
                staging_anchor,
                execution_authorized: capital_assault_authorized,
            });
        }

        Some(BoardScan {
            current_turn: 0,
            economy_anchors,
            route_posture,
            owned_cities: owned_properties
                .iter()
                .filter(|(_, terrain)| *terrain == Terrain::City)
                .map(|(position, _)| *position)
                .collect(),
            opening_policy: None,
            capital_position: capital_pos,
            property_entities: HashMap::default(),
            neutral_properties: Vec::new(),
            enemy_production_forecast: Default::default(),
            map,
            master_data,
            damage_chart,
            funds,
            free_facilities: facilities,
            production_facilities,
            available_types,
            my_units,
            ferried_units,
            enemy_units,
            owned_airport_count,
            open_properties,
            enemy_income,
            enemy_production_slots,
            enemy_facilities,
            my_income,
            campaign_objectives,
            capital_assault_authorized,
            capital_staging_anchor: staging_anchor,
        })
    }

    /// 指定した拠点で `unit_type` を生産できるか。
    pub(in crate::ai::v4) fn can_produce(&self, terrain: Terrain, unit_type: UnitType) -> bool {
        self.master_data
            .can_produce_unit(terrain.as_str(), unit_type)
    }

    /// 生産可能なユニットのうち、占領可能で最も安いものを「基準占領ユニット」とする。
    /// 展開リードタイムや到達可能性はこのユニットの足で測る。
    pub(in crate::ai::v4) fn reference_capture_unit(&self) -> Option<&UnitStats> {
        self.available_types
            .iter()
            .filter(|(unit_type, stats)| {
                stats.can_capture
                    && self
                        .production_facilities
                        .iter()
                        .any(|(_, terrain)| self.can_produce(*terrain, *unit_type))
            })
            .min_by_key(|(_, stats)| stats.cost)
            .map(|(_, stats)| stats)
    }
}

/// 首都攻勢の地理情報。
#[derive(Debug, Clone, Copy)]
pub(crate) struct CapitalAssaultGeography {
    pub home_island: Option<IslandId>,
    pub capital_island: IslandId,
    pub home_pos: Option<GridPosition>,
    pub enemy_capital_pos: Option<GridPosition>,
}

/// 途中の拠点を取り切った進軍路を、敵首都を目標にして残すか。`OPENWARS_ROUTE_KEEP_CAPITAL=0`
/// で残さない（従来の動作）。
fn keep_capital_target_enabled() -> bool {
    std::env::var("OPENWARS_ROUTE_KEEP_CAPITAL").map_or(true, |value| value != "0")
}

/// 各進軍路の目標にする前線拠点。敵首都は首都作戦が担うので除く。
///
/// 進軍路の最終目標は敵首都なので、`keep_capital` なら途中の拠点を取り切った進軍路も消さず、
/// 敵首都を目標に残す。消すと進軍路が一本になって主戦場の比較が無くなり、取り切った進軍路の
/// 部隊が目標を失う（map_20 では西の拠点を取った直後に主戦場が消え、生産が北東へ流れた）。
fn route_targets(
    fronts: Vec<Vec<GridPosition>>,
    enemy_capital: Option<GridPosition>,
    keep_capital: bool,
) -> Vec<Vec<GridPosition>> {
    fronts
        .into_iter()
        .map(|properties| {
            let remaining = properties
                .into_iter()
                .filter(|position| Some(*position) != enemy_capital)
                .collect::<Vec<_>>();
            match enemy_capital {
                Some(capital) if keep_capital && remaining.is_empty() => vec![capital],
                _ => remaining,
            }
        })
        .collect()
}

/// 首都攻勢の地理・兵站認可条件が成立しているかを判定する純粋関数。
///
/// - 渡海（別島）の場合: 兵站計画の選択島がすべて完了（空）していること
/// - 同一陸塊の場合: 自軍所有施設数が敵・中立施設数を上回り、かつ最前線拠点が両首都間の中間地点まで進出していること
pub(crate) fn is_capital_assault_authorized<'a>(
    geography: CapitalAssaultGeography,
    map: &Map,
    island_map: &IslandMap,
    owned_properties: impl IntoIterator<Item = &'a GridPosition>,
    open_properties: impl IntoIterator<Item = &'a GridPosition>,
    logistics_route_ready: bool,
) -> bool {
    if geography.home_island != Some(geography.capital_island) {
        return logistics_route_ready;
    }
    let Some(home) = geography.home_pos else {
        return false;
    };
    let Some(capital) = geography.enemy_capital_pos else {
        return false;
    };
    let mut owned_count = 0;
    let mut forward_distance = u32::MAX;
    for position in owned_properties {
        if island_map
            .get_island_at(position)
            .is_some_and(|island| island.id == geography.capital_island)
        {
            owned_count += 1;
            forward_distance =
                forward_distance.min(map.distance(position.x, position.y, capital.x, capital.y));
        }
    }
    let enemy_count = open_properties
        .into_iter()
        .filter(|position| {
            island_map
                .get_island_at(position)
                .is_some_and(|island| island.id == geography.capital_island)
        })
        .count();
    let route_distance = map.distance(home.x, home.y, capital.x, capital.y).max(1);
    // 同一大陸であること自体はGo条件にしない。局地拠点を奪って所有数で
    // 優位を作り、少なくとも戦線が両首都の中間まで進んだときだけ本隊を解放する。
    owned_count > enemy_count && forward_distance.saturating_mul(2) <= route_distance
}

// QueryStateは入口でだけ準備し、snapshotは同じWorldの登録済みQueryを読み取る。
// Bevyのcomponent index順を使うため、table ID順へ独自に並べ替えない。
type UnitQuery = bevy_ecs::query::QueryState<(
    Entity,
    &'static GridPosition,
    &'static Faction,
    &'static UnitStats,
    Option<&'static Health>,
    Option<&'static CargoCapacity>,
    Option<&'static Transporting>,
)>;
type PropertyQuery =
    bevy_ecs::query::QueryState<(Entity, &'static GridPosition, &'static Property)>;

/// 1回の収集に使うQueryのメタデータ。ゲーム状態や戦略判断は保持しない。
pub(in crate::ai::v4) struct BoardScanQueries {
    units: UnitQuery,
    properties: PropertyQuery,
}

impl BoardScanQueries {
    /// World更新を許す呼出し元でQueryを初期化し、以後の収集は共有参照だけで行う。
    pub(in crate::ai::v4) fn prepare(world: &mut World) -> Self {
        Self {
            units: world.query(),
            properties: world.query(),
        }
    }
}

/// 所有者・位置・能力のそろったユニット行。輸送中かの判断は収集側へ残す。
struct UnitRow<'a> {
    entity: Entity,
    pos: &'a GridPosition,
    faction: &'a Faction,
    stats: &'a UnitStats,
    health: Option<&'a Health>,
    cargo: Option<&'a CargoCapacity>,
    transporting: Option<&'a Transporting>,
}

fn unit_rows<'a>(
    world: &'a World,
    queries: &'a BoardScanQueries,
) -> impl Iterator<Item = UnitRow<'a>> {
    queries.units.iter_manual(world).map(
        |(entity, pos, faction, stats, health, cargo, transporting)| UnitRow {
            entity,
            pos,
            faction,
            stats,
            health,
            cargo,
            transporting,
        },
    )
}

/// 各作戦目標に対応する進軍路の固定識別キーと、中間目標拠点（自首都圏・敵首都圏を除く未所有拠点）の確保状況を集計する。
#[allow(clippy::too_many_arguments)]
fn compute_route_progress(
    world: &World,
    queries: &BoardScanQueries,
    map: &Map,
    island_map: &IslandMap,
    player_id: PlayerId,
    island: IslandId,
    own_capital: Option<GridPosition>,
    enemy_capital: Option<GridPosition>,
    objectives: &[CampaignPlanningObjective],
    route_members: &[Vec<GridPosition>],
    previous_initial_targets: Option<&HashMap<GridPosition, u32>>,
) -> (Vec<RouteProgress>, HashMap<GridPosition, u32>) {
    let mut initial_targets = previous_initial_targets.cloned().unwrap_or_default();
    let topology = capital_route_topology_for(world, player_id, island);
    let Some(topology) = topology else {
        let progress = objectives
            .iter()
            .enumerate()
            .map(|(index, objective)| {
                let count =
                    u32::try_from(route_members.get(index).map_or(0, Vec::len)).unwrap_or(u32::MAX);
                let total = *initial_targets.entry(objective.anchor).or_insert(count);
                RouteProgress {
                    key: objective.anchor,
                    total_targets: total,
                    remaining_targets: count,
                }
            })
            .collect();
        return (progress, initial_targets);
    };
    let mut remaining = vec![0_u32; topology.routes.len()];
    for row in property_rows(world, queries) {
        if row.prop.terrain == Terrain::Capital
            || row.prop.owner_id == Some(player_id)
            || island_map
                .get_island_at(row.pos)
                .is_none_or(|found| found.id != island)
        {
            continue;
        }
        // 自首都圏および敵首都圏の拠点は、進軍路の中間目標から除外する。
        let in_own_capital = own_capital.is_some_and(|cap| {
            map.distance(row.pos.x, row.pos.y, cap.x, cap.y) <= CAPITAL_ROUTE_REGION_RADIUS
        });
        let in_enemy_capital =
            enemy_capital.is_some_and(|cap| map.distance(row.pos.x, row.pos.y, cap.x, cap.y) <= 1);
        if in_own_capital || in_enemy_capital {
            continue;
        }
        let Some(route_id) = topology.property_routes.get(row.pos) else {
            continue;
        };
        if let Some(rem) = remaining.get_mut(route_id.0) {
            *rem = rem.saturating_add(1);
        }
    }
    let mut used_routes = vec![false; topology.routes.len()];
    let progress = objectives
        .iter()
        .enumerate()
        .map(|(index, objective)| {
            if objective.kind != OperationKind::Capture {
                return RouteProgress {
                    key: objective.anchor,
                    total_targets: 0,
                    remaining_targets: 0,
                };
            }
            // 各進軍路に重複しないインデックスを割り当てる（敵首都到達時のキー衝突を防ぐ）。
            let unused = |r: usize| r < topology.routes.len() && !used_routes[r];
            let route_index = objective
                .objective_properties
                .iter()
                .filter(|pos| Some(**pos) != enemy_capital)
                .find_map(|pos| {
                    topology
                        .property_routes
                        .get(pos)
                        .map(|r| r.0)
                        .filter(|&r| unused(r))
                })
                .or_else(|| {
                    route_members.get(index).and_then(|members| {
                        members
                            .iter()
                            .filter(|pos| Some(**pos) != enemy_capital)
                            .find_map(|pos| {
                                topology
                                    .property_routes
                                    .get(pos)
                                    .map(|r| r.0)
                                    .filter(|&r| unused(r))
                            })
                    })
                })
                .or_else(|| {
                    (Some(objective.anchor) != enemy_capital)
                        .then(|| {
                            topology
                                .property_routes
                                .get(&objective.anchor)
                                .map(|r| r.0)
                                .filter(|&r| unused(r))
                        })
                        .flatten()
                })
                .or_else(|| (0..topology.routes.len()).find(|&r| unused(r) && remaining[r] == 0))
                .or_else(|| (0..topology.routes.len()).find(|&r| unused(r)));
            if let Some(r) = route_index {
                used_routes[r] = true;
                let key = topology.routes[r].front;
                let rem = remaining[r];
                let total = *initial_targets.entry(key).or_insert(rem);
                RouteProgress {
                    key,
                    total_targets: total,
                    remaining_targets: rem,
                }
            } else {
                RouteProgress {
                    key: objective.anchor,
                    total_targets: 0,
                    remaining_targets: 0,
                }
            }
        })
        .collect();
    (progress, initial_targets)
}

/// 首都走査と施設走査が同じ順序の不変行を共有する。
/// 首都ルートDAGのノード作戦が受け持つ地域（占領対象の拠点群）と、その保持者。
/// 代表点の順に並べ、決めた配分案を見直す契機（地域の保持者の変化）の比較に使う。
fn route_regions(
    world: &World,
    queries: &BoardScanQueries,
    player_id: PlayerId,
    island: IslandId,
) -> Vec<RouteRegion> {
    let Some(registry) = world
        .get_resource::<crate::ai::v4::capital_route::model::CapitalRouteNodeOperationRegistry>(
    ) else {
        return Vec::new();
    };
    let owners = property_rows(world, queries)
        .map(|row| (*row.pos, row.prop.owner_id))
        .collect::<HashMap<_, _>>();
    let mut regions = registry
        .operations
        .values()
        .filter(|operation| {
            operation.id.topology.player_id == player_id
                && operation.id.topology.island_id == island
                && !operation.capture_targets.is_empty()
        })
        .map(|operation| {
            let owner_of = |target: &GridPosition| owners.get(target).copied().flatten();
            let owned = operation
                .capture_targets
                .iter()
                .filter(|target| owner_of(target) == Some(player_id))
                .count();
            let enemy_owned = operation
                .capture_targets
                .iter()
                .filter(|target| owner_of(target).is_some_and(|owner| owner != player_id))
                .count();
            RouteRegion {
                anchor: operation.anchor,
                properties: u32::try_from(operation.capture_targets.len()).unwrap_or(u32::MAX),
                holder: region_holder(owned, enemy_owned, operation.capture_targets.len()),
            }
        })
        .collect::<Vec<_>>();
    regions.sort_unstable_by_key(|region| (region.anchor.y, region.anchor.x));
    regions
}

#[derive(Clone, Copy)]
struct PropertyRow<'a> {
    entity: Entity,
    pos: &'a GridPosition,
    prop: &'a Property,
}

fn property_rows<'a>(
    world: &'a World,
    queries: &'a BoardScanQueries,
) -> impl Iterator<Item = PropertyRow<'a>> {
    queries
        .properties
        .iter_manual(world)
        .map(|(entity, pos, prop)| PropertyRow { entity, pos, prop })
}

/// 自軍Squadの各構成員が向かっている目標地点。作戦を進軍路へ分けるとき、
/// 既に出発した占領役を元の進軍路の作戦へ残すために使う。
fn squad_unit_targets(world: &World, player_id: PlayerId) -> HashMap<Entity, GridPosition> {
    world
        .get_resource::<crate::ai::squad::SquadManager>()
        .map(|manager| {
            manager
                .squads
                .iter()
                .filter(|squad| squad.plan.owner_id == Some(player_id))
                .flat_map(|squad| {
                    squad.plan.target.into_iter().flat_map(move |target| {
                        squad.members.iter().map(move |entity| (*entity, target))
                    })
                })
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
