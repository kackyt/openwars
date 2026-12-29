//! 自軍の生産施設を塞いでいる編成中（Forming）・待機中ユニットの隣接タイルへの退避判断。
use crate::ai::command::AiCommand;
use crate::ai::context::tactical::has_capturable_property_at;
use crate::ai::squad::{MissionPhase, MissionType, SquadManager};
use crate::collections::{HashMap, HashSet};
use crate::components::EntityId;
use crate::components::{
    ActionCompleted, Faction, GridPosition, HasMoved, PlayerId, Property, UnitStats,
};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{Map, Terrain};
use crate::systems::movement::{OccupantInfo, calculate_reachable_tiles};
use bevy_ecs::prelude::*;

/// Forming中または割当待ちの空輸送役が自軍生産施設を塞いだ場合、隣へ退避する。
pub(crate) fn decide_forming_campaign_site_relief(
    world: &mut World,
    player_id: PlayerId,
    skip_entities: &HashSet<Entity>,
    include_active_missions: bool,
) -> Option<(Entity, AiCommand)> {
    // 遅い退避は通常行動を試した後の fallback なので、退避先が未所有物件なら
    // 占領まで進めて手番を無駄にしない（早い退避と同じ規則）。
    let capture_on_arrival = captures_on_relief_destination(world, player_id);
    site_relief(
        world,
        player_id,
        skip_entities,
        include_active_missions,
        false,
        capture_on_arrival,
    )
}

/// 作戦行動より前に行う早い退避。標準V4では、任務目標から遠ざかる退避はせず、先に動く
/// 味方が目標側のマスを空けた後の遅い退避へ回す。
pub(crate) fn decide_early_campaign_site_relief(
    world: &mut World,
    player_id: PlayerId,
    skip_entities: &HashSet<Entity>,
    include_active_missions: bool,
) -> Option<(Entity, AiCommand)> {
    let require_progress = !crate::ai::code_path::is_extended()
        && crate::ai::resolve_player_ai_version(world, player_id)
            == crate::ai::ai_version::AiVersion::V4;
    site_relief(
        world,
        player_id,
        skip_entities,
        include_active_missions,
        require_progress,
        captures_on_relief_destination(world, player_id),
    )
}

/// 退避先が占領可能な物件なら、移動と同時に占領を始めるか。
///
/// 拡張経路は従来から行う。標準経路のV4も行う（`map_22` のように陸地は狭いが
/// 総セル数が小規模判定を超える盤面では、生産口を空ける一歩が中立都市への進入に
/// なるため、`Wait` にすると初動の占領が1手番遅れる）。
///
/// V3は対戦評価の基準線なので挙動を変えない。V3も relief 経路には入る
/// （`turn.rs` の `uses_v3_tactics`）。退避対象には `include_active_missions` に
/// 関係なく Transport Forming Squad の cargo（歩兵を含みうる）が含まれるため、
/// 経路を単純に広げるとV3の `Wait` が `Capture` に変わりうる。よって版で明示的に囲う。
fn captures_on_relief_destination(world: &World, player_id: PlayerId) -> bool {
    crate::ai::code_path::is_extended()
        || crate::ai::resolve_player_ai_version(world, player_id)
            == crate::ai::ai_version::AiVersion::V4
}

fn site_relief(
    world: &mut World,
    player_id: PlayerId,
    skip_entities: &HashSet<Entity>,
    include_active_missions: bool,
    require_progress: bool,
    capture_on_arrival: bool,
) -> Option<(Entity, AiCommand)> {
    // 拡張経路では、首都攻略DAGの指令先・セル列を加える。
    // 退避対象の収集・候補順・通常の退避先選択は両経路で共通。
    let is_extended_path = crate::ai::code_path::is_extended();

    let production_positions = {
        let map = world.get_resource::<Map>()?;
        let registry = world.get_resource::<MasterDataRegistry>()?;
        owned_production_positions(world, player_id, map, registry)
    };
    if production_positions.is_empty() {
        return None;
    }

    let forming_groups = collect_relief_groups(
        world,
        player_id,
        &production_positions,
        include_active_missions,
        is_extended_path,
    )?;
    // 生産施設上に退避可能な自軍部隊が1体も居なければ、全ユニット占有マップ構築や検索を行わずに終了する。
    let has_candidate_on_facility = forming_groups.iter().any(|(group, _)| {
        group.iter().any(|&entity| {
            !skip_entities.contains(&entity)
                && world
                    .get::<Faction>(entity)
                    .is_some_and(|faction| faction.0 == player_id)
                && world.get::<HasMoved>(entity).is_some_and(|moved| !moved.0)
                && world
                    .get::<ActionCompleted>(entity)
                    .is_some_and(|action| !action.0)
                && world
                    .get::<crate::components::Transporting>(entity)
                    .is_none()
                && world
                    .get::<GridPosition>(entity)
                    .is_some_and(|pos| production_positions.contains(&(pos.x, pos.y)))
        })
    });
    if !has_candidate_on_facility {
        return None;
    }

    let map = world.get_resource::<Map>()?;
    let registry = world.get_resource::<MasterDataRegistry>()?;
    let (occupied, unit_positions) = collect_unit_occupancy(world);

    for (group, mission_target) in forming_groups {
        let group_positions: Vec<_> = group
            .iter()
            .filter_map(|entity| world.get::<GridPosition>(*entity).copied())
            .collect();
        for entity in &group {
            if let Some(action) = select_relief_action_for_unit(
                world,
                player_id,
                *entity,
                mission_target,
                require_progress,
                &group_positions,
                skip_entities,
                &production_positions,
                &occupied,
                &unit_positions,
                map,
                registry,
                is_extended_path,
                capture_on_arrival,
            ) {
                return Some(action);
            }
        }
    }
    None
}

/// 自軍首都の生産圏内にある自軍生産施設の座標一覧を返す。
fn owned_production_positions(
    world: &World,
    player_id: PlayerId,
    map: &Map,
    registry: &MasterDataRegistry,
) -> HashSet<(usize, usize)> {
    let capital_positions: Vec<_> = world
        .iter_entities()
        .filter_map(|entity| {
            let position = entity.get::<GridPosition>()?;
            let property = entity.get::<Property>()?;
            (property.owner_id == Some(player_id) && property.terrain == Terrain::Capital)
                .then_some(*position)
        })
        .collect();
    world
        .iter_entities()
        .filter_map(|entity| {
            let position = entity.get::<GridPosition>()?;
            let property = entity.get::<Property>()?;
            (property.owner_id == Some(player_id)
                && registry.is_production_facility(property.terrain.as_str())
                && crate::systems::production::is_within_production_range(
                    &capital_positions,
                    position.x,
                    position.y,
                    map.topology,
                ))
            .then_some((position.x, position.y))
        })
        .collect()
}

/// 生産施設から退避させる対象グループ（構成Entity群と目標座標）を優先順に収集する。
fn collect_relief_groups(
    world: &mut World,
    player_id: PlayerId,
    production_positions: &HashSet<(usize, usize)>,
    include_active_missions: bool,
    is_extended_path: bool,
) -> Option<Vec<(Vec<Entity>, Option<GridPosition>)>> {
    let manager = world.get_resource::<SquadManager>()?;
    let mut forming_groups: Vec<(Vec<Entity>, Option<GridPosition>)> = manager
        .squads
        .iter()
        .filter(|squad| {
            squad.plan.owner_id == Some(player_id)
                && squad.plan.mission_type == MissionType::Transport
                && squad.plan.phase == MissionPhase::Forming
        })
        .map(|squad| {
            let mut entities: Vec<_> = squad
                .transport_entity
                .iter()
                .chain(squad.cargo_entities.iter())
                .copied()
                .collect();
            entities.sort_by_key(|entity| entity.id_bits());
            entities.dedup();
            (entities, squad.plan.target)
        })
        .collect();
    // 局地護衛待ちの占領兵も、生産施設上では待たせない。任務目標へは進めず、
    // 隣接する非生産マスへ1歩退避して、次手番の護衛生産枠を開ける。
    forming_groups.extend(
        manager
            .squads
            .iter()
            .filter(|squad| {
                squad.plan.owner_id == Some(player_id)
                    && squad.plan.mission_type == MissionType::Capture
                    && !squad.plan.departure_authorized
            })
            .map(|squad| {
                (
                    squad.members.iter().copied().collect::<Vec<_>>(),
                    squad.plan.target,
                )
            }),
    );
    if include_active_missions {
        forming_groups.extend(
            manager
                .squads
                .iter()
                .filter(|squad| {
                    squad.plan.owner_id == Some(player_id)
                        && squad.plan.mission_type != MissionType::Transport
                        && (squad.plan.mission_type != MissionType::Capture
                            || squad.plan.departure_authorized)
                })
                .map(|squad| {
                    // 通常executorより先に工場を空ける場合も、DAG orderがあれば
                    // 古いSquad.targetではなく現在Nodeの指令先を使う。
                    let route_target = is_extended_path
                        .then(|| {
                            squad.members.iter().find_map(|entity| {
                                crate::ai::v4::capital_route::tactical::capital_route_tactical_target(
                                    world, player_id, *entity,
                                )
                            })
                        })
                        .flatten();
                    (
                        squad.members.iter().copied().collect::<Vec<_>>(),
                        route_target.unwrap_or(squad.plan.target),
                    )
                }),
        );
    }
    let squad_entities = manager
        .squads
        .iter()
        .flat_map(|squad| {
            squad
                .members
                .iter()
                .chain(squad.cargo_entities.iter())
                .chain(squad.delivered_cargo.iter())
                .copied()
        })
        .collect::<HashSet<_>>();
    // portfolioから外れた直後など、owner解放とSquad再構築の境界にいる空輸送役も
    // 空港上で永久停止させない。退避だけなら別前線への任務変更にはならない。
    let mut unassigned_blockers = world
        .query::<(
            Entity,
            &Faction,
            &GridPosition,
            &UnitStats,
            Option<&crate::components::CargoCapacity>,
            Option<&crate::components::Transporting>,
        )>()
        .iter(world)
        .filter_map(|(entity, faction, position, stats, cargo, transporting)| {
            (faction.0 == player_id
                && stats.max_cargo > 0
                && transporting.is_none()
                && cargo.is_some_and(|capacity| capacity.loaded.is_empty())
                && production_positions.contains(&(position.x, position.y))
                && !squad_entities.contains(&entity))
            .then_some(entity)
        })
        .collect::<Vec<_>>();
    unassigned_blockers.sort_by_key(|entity| entity.id_bits());
    forming_groups.extend(
        unassigned_blockers
            .into_iter()
            .map(|entity| (vec![entity], None)),
    );
    // 退避の順（先に動く部隊が良い退避先を取る）を部隊の番号ではなく位置の順にする
    let rank = |entity: &Entity| {
        world
            .get::<GridPosition>(*entity)
            .map_or(u64::MAX, |p| ((p.y as u64) << 32) | p.x as u64)
    };
    // 分隊の部隊の集合はハッシュ集合で、走査順が部隊の番号で決まるので、グループの中も位置の順にする
    for (entities, _) in forming_groups.iter_mut() {
        entities.sort_by_key(|entity| rank(entity));
    }
    forming_groups.sort_by_key(|(entities, _)| entities.first().map_or(u64::MAX, rank));
    Some(forming_groups)
}

/// 移動計算用の占有マップ（座標 → 占有ユニット情報）。
type OccupantMap = HashMap<(usize, usize), OccupantInfo>;

/// 盤面上の非搭載ユニットの占有座標集合と移動計算用の占有マップを構築する。
fn collect_unit_occupancy(world: &World) -> (HashSet<(usize, usize)>, OccupantMap) {
    let mut occupied = HashSet::default();
    let mut unit_positions = HashMap::default();
    for entity_ref in world.iter_entities() {
        if entity_ref
            .get::<crate::components::Transporting>()
            .is_some()
        {
            continue;
        }
        let (Some(position), Some(faction), Some(stats)) = (
            entity_ref.get::<GridPosition>(),
            entity_ref.get::<Faction>(),
            entity_ref.get::<UnitStats>(),
        ) else {
            continue;
        };
        let free_slots = entity_ref
            .get::<crate::components::CargoCapacity>()
            .map(|capacity| {
                capacity
                    .max
                    .saturating_sub(u32::try_from(capacity.loaded.len()).unwrap_or(u32::MAX))
            })
            .unwrap_or(0);
        occupied.insert((position.x, position.y));
        unit_positions.insert(
            (position.x, position.y),
            OccupantInfo {
                player_id: faction.0,
                is_transport: stats.max_cargo > 0,
                unit_type: stats.unit_type,
                loadable_types: stats.loadable_unit_types.clone(),
                free_slots,
            },
        );
    }
    (occupied, unit_positions)
}

/// 1体のユニットが生産施設を塞いでいる場合、退避先タイルとコマンドを選択する。
#[allow(clippy::too_many_arguments)]
fn select_relief_action_for_unit(
    world: &World,
    player_id: PlayerId,
    entity: Entity,
    mission_target: Option<GridPosition>,
    require_progress: bool,
    group_positions: &[GridPosition],
    skip_entities: &HashSet<Entity>,
    production_positions: &HashSet<(usize, usize)>,
    occupied: &HashSet<(usize, usize)>,
    unit_positions: &OccupantMap,
    map: &Map,
    registry: &MasterDataRegistry,
    is_extended_path: bool,
    capture_on_arrival: bool,
) -> Option<(Entity, AiCommand)> {
    if skip_entities.contains(&entity)
        || world
            .get::<Faction>(entity)
            .is_none_or(|faction| faction.0 != player_id)
        || world.get::<HasMoved>(entity).is_none_or(|moved| moved.0)
        || world
            .get::<ActionCompleted>(entity)
            .is_none_or(|action| action.0)
        || world
            .get::<crate::components::Transporting>(entity)
            .is_some()
    {
        return None;
    }
    let position = *world.get::<GridPosition>(entity)?;
    if !production_positions.contains(&(position.x, position.y)) {
        return None;
    }
    let stats = world.get::<UnitStats>(entity)?;
    if stats.unit_type == crate::resources::UnitType::HeavySpGun
        && crate::ai::resolve_player_ai_version(world, player_id)
            == crate::ai::ai_version::AiVersion::V4
        && crate::ai::v4::capture_completion::holds_front_battery(world, player_id, position, stats)
    {
        return None;
    }
    let fuel = world
        .get::<crate::components::Fuel>(entity)
        .map_or(u32::MAX, |fuel| fuel.current);
    let reachable = calculate_reachable_tiles(
        map,
        unit_positions,
        (position.x, position.y),
        stats.movement_type,
        stats.max_movement,
        fuel,
        player_id,
        stats.unit_type,
        registry,
    );
    let is_valid_destination = |tile: &(usize, usize)| {
        *tile != (position.x, position.y)
            && !occupied.contains(tile)
            && !production_positions.contains(tile)
            // 自力で先へ進めない兵種は、突破できる占領役の通り道（行き止まりの入口）へ退避しない
            && !crate::ai::dead_end_passage::is_mouth_for(world, player_id, stats, position, *tile)
    };
    // V4のDAG所属unitは、工場退避でも同じセル列を進む。単なる目標距離で
    // 選ぶと、map_25で敵側Nodeとは逆の旧Squad.targetへ初手だけ逸脱する。
    let route_destination = is_extended_path
        .then(|| {
            crate::ai::v4::capital_route::tactical::capital_route_advance_destination(
                world, player_id, entity, &reachable,
            )
        })
        .flatten()
        .map(|target| (target.x, target.y))
        .filter(is_valid_destination);
    let destination = route_destination.or_else(|| {
        reachable
            .iter()
            .copied()
            .filter(is_valid_destination)
            .min_by_key(|(x, y)| {
                let target_distance =
                    mission_target.map_or(0, |target| map.distance(*x, *y, target.x, target.y));
                let group_distance = group_positions.iter().fold(0_u32, |total, member| {
                    total.saturating_add(map.distance(*x, *y, member.x, member.y))
                });
                (target_distance, group_distance, *y, *x)
            })
    })?;
    // 標準V4の早い退避では、任務目標から遠ざかる退避はしない。先に動く味方が目標側の
    // マスを空けた後の退避（遅い退避）で、目標へ近づく向きに工場を空ける。
    if require_progress
        && let Some(target) = mission_target
        && map.distance(destination.0, destination.1, target.x, target.y)
            >= map.distance(position.x, position.y, target.x, target.y)
    {
        return None;
    }
    let target_pos = GridPosition {
        x: destination.0,
        y: destination.1,
    };
    // 退避は生産口を空ける行動であり、退避先が未所有物件なら占領まで進める。
    // 首都攻略DAGの占領許可（capital_route_allows_capture_at）は旧拡張実装も
    // 確認していないため、ここでも追加しない。
    let starts_capture = capture_on_arrival
        && stats.can_capture
        && has_capturable_property_at(world, target_pos, player_id);
    let command = if starts_capture {
        AiCommand::Capture { target_pos }
    } else {
        AiCommand::Wait { target_pos }
    };
    Some((entity, command))
}
