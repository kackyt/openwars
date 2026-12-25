//! 1回の行動選択で全unitが共有する盤面の事実。

use crate::ai::context::tactical::AiTacticalSnapshot;
use crate::ai::context::tactical::strategic_target_value;

use crate::ai::squad::{MissionType, SquadManager};
use crate::ai::threat::EnemyThreatInfo;
use crate::collections::{HashMap, HashSet};
use crate::components::{
    ActionCompleted, Faction, Fuel, GridPosition, HasMoved, Health, PlayerId, Property,
    Transporting, UnitStats,
};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{DamageChart, Map, MovementType, Terrain};
use crate::systems::movement::OccupantInfo;
use bevy_ecs::prelude::*;

/// 物件の事実（位置・地形・所有者）。
pub(crate) type PropertyFact = (GridPosition, Terrain, Option<PlayerId>);

/// 1回の行動選択で全unitが共有する盤面の事実。
///
/// 命令を1件適用すると盤面が変わるため、次の行動選択では作り直す（step間で再利用しない）。
pub(crate) struct TacticalBoard {
    pub(crate) player_id: PlayerId,
    /// V3以降の戦術評価（地形防御・脅威圏・待ち伏せ）を使うか。
    pub(crate) uses_v3_tactics: bool,
    /// 敵の直接攻撃圏で地形防御の効果を位置取りに加えるか（V4）。
    pub(crate) weighs_direct_threat_terrain: bool,
    /// Squad目標への接近を実経路の残り移動コストで比べるか（V4）。
    pub(crate) approaches_squad_target_by_path: bool,
    pub(crate) map: Map,
    pub(crate) registry: MasterDataRegistry,
    pub(crate) damage_chart: DamageChart,
    /// 輸送中を除く全unitの占有マス（移動・距離計算の通行判定に使う）。
    pub(crate) occupancy: HashMap<(usize, usize), OccupantInfo>,
    pub(crate) properties: Vec<PropertyFact>,
    pub(crate) unit_costs: HashMap<Entity, u32>,
    /// 輸送中を除く生存敵unit（位置・兵種・戦略価値・HP・射程・移動力）。
    pub(crate) enemies: Vec<EnemyThreatInfo>,
    /// 給油の要る（満タンでない）自軍航空機の位置と残燃料。
    pub(crate) refueling_aircraft: Vec<(GridPosition, u32)>,
    /// 生産の枠が足りず、修理や待機に使わない自軍の空港（V4）。
    pub(crate) scarce_airports: HashSet<GridPosition>,
    /// 敵の占領役の位置と移動力。
    pub(crate) enemy_capturers: Vec<(GridPosition, u32)>,
    pub(crate) squads: SquadRoles,
    /// 移動先ごとの攻撃・合流・占領・待機の可否を引く索引。
    pub(crate) action_targets: AiTacticalSnapshot,
}

/// Squad編成から読む、各unitの任務と目標。
pub(crate) struct SquadRoles {
    pub(crate) manager: SquadManager,
    targets: HashMap<Entity, GridPosition>,
    missions: HashMap<Entity, MissionType>,
    solo_fallbacks: HashSet<Entity>,
}

impl SquadRoles {
    pub(crate) fn from_manager(manager: SquadManager) -> Self {
        let mut targets = HashMap::default();
        let mut missions = HashMap::default();
        for squad in &manager.squads {
            for &member in &squad.members {
                missions.insert(member, squad.plan.mission_type.clone());
                if let Some(target) = squad.plan.target {
                    targets.insert(member, target);
                }
            }
        }
        let solo_fallbacks = manager.solo_fallbacks.iter().copied().collect();
        Self {
            manager,
            targets,
            missions,
            solo_fallbacks,
        }
    }

    /// 小規模マップV4: 正規化済みの所属（UnitOperationRegistryの唯一のSquadId）を満たす
    /// Squadだけから任務と目標を読む。SquadManagerをそのまま全走査すると、再編途中に残った
    /// 重複memberが別の目標を上書きできてしまう。目標は首都ルートDAGの指令を優先する。
    pub(crate) fn for_small_map(world: &World, player_id: PlayerId, manager: SquadManager) -> Self {
        let assignments =
            world.get_resource::<crate::ai::operation_assignment::UnitOperationRegistry>();
        let mut targets = HashMap::default();
        let mut missions = HashMap::default();
        for squad in &manager.squads {
            for &member in &squad.members {
                if assignments.is_some_and(|assignments| {
                    assignments
                        .assignment(member)
                        .is_none_or(|assignment| assignment.squad_id != Some(squad.id))
                }) {
                    continue;
                }
                missions.insert(member, squad.plan.mission_type.clone());
                if let Some(target) =
                    crate::ai::v4::capital_route::tactical::capital_route_tactical_target(
                        world, player_id, member,
                    )
                    .unwrap_or(squad.plan.target)
                {
                    targets.insert(member, target);
                }
            }
        }
        let solo_fallbacks = manager.solo_fallbacks.iter().copied().collect();
        Self {
            manager,
            targets,
            missions,
            solo_fallbacks,
        }
    }

    pub(crate) fn target(&self, entity: Entity) -> Option<GridPosition> {
        self.targets.get(&entity).copied()
    }

    pub(crate) fn mission(&self, entity: Entity) -> Option<&MissionType> {
        self.missions.get(&entity)
    }

    pub(crate) fn is_solo_fallback(&self, entity: Entity) -> bool {
        self.solo_fallbacks.contains(&entity)
    }

    /// 評価Event用の任務名（所属Squadの任務、単独行動、未所属）。
    pub(crate) fn mission_label(&self, entity: Entity) -> String {
        self.manager
            .squads
            .iter()
            .find(|squad| squad.members.contains(&entity))
            .map(|squad| format!("{:?}", squad.plan.mission_type))
            .unwrap_or_else(|| {
                if self.manager.solo_fallbacks.contains(&entity) {
                    "SoloFallback".to_string()
                } else {
                    "Unknown".to_string()
                }
            })
    }
}

/// 行動可能な自軍unitと、輸送中を除く全unitの占有マスを集める。
/// `permitted` を渡すと、その集合のunitだけを行動候補にする（Squad単位の指令）。
pub(crate) fn movable_units_and_occupancy(
    world: &mut World,
    player_id: PlayerId,
    skip_entities: &HashSet<Entity>,
    permitted: Option<&HashSet<Entity>>,
) -> (Vec<Entity>, HashMap<(usize, usize), OccupantInfo>) {
    let mut movable_units = Vec::new();
    let mut occupancy = HashMap::default();
    let mut query = world.query::<(
        Entity,
        &GridPosition,
        &Faction,
        &HasMoved,
        &ActionCompleted,
        &UnitStats,
        Option<&crate::components::CargoCapacity>,
        Option<&crate::components::Transporting>,
    )>();
    for (entity, pos, faction, has_moved, action_completed, stats, cargo, transporting) in
        query.iter(world)
    {
        if transporting.is_some() {
            continue;
        }
        if permitted.is_none_or(|permitted| permitted.contains(&entity))
            && !skip_entities.contains(&entity)
            && faction.0 == player_id
            && !has_moved.0
            && !action_completed.0
        {
            movable_units.push((entity, *pos));
        }
        let free_slots = cargo
            .map(|capacity| capacity.max.saturating_sub(capacity.loaded.len() as u32))
            .unwrap_or(0);
        occupancy.insert(
            (pos.x, pos.y),
            OccupantInfo {
                player_id: faction.0,
                is_transport: stats.max_cargo > 0,
                unit_type: stats.unit_type,
                loadable_types: stats.loadable_unit_types.clone(),
                free_slots,
            },
        );
    }
    // 評価の順（同点の決着）を部隊を作った順ではなく位置の順にする
    movable_units.sort_by_key(|(_, pos)| (pos.y, pos.x));
    (
        movable_units
            .into_iter()
            .map(|(entity, _)| entity)
            .collect(),
        occupancy,
    )
}

/// 自軍空港を使う側と奪う側: 給油の要る自軍航空機（位置, 残燃料）と、敵の占領役（位置, 移動力）。
#[allow(clippy::type_complexity)]
fn observe_airport_users(
    world: &mut World,
    player_id: PlayerId,
) -> (Vec<(GridPosition, u32)>, Vec<(GridPosition, u32)>) {
    let mut aircraft = Vec::new();
    let mut capturers = Vec::new();
    let mut units = world
        .query_filtered::<(&GridPosition, &Faction, &UnitStats, &Fuel), Without<Transporting>>();
    for (position, faction, stats, fuel) in units.iter(world) {
        if faction.0 == player_id {
            if stats.movement_type == MovementType::Air && fuel.current < stats.max_fuel {
                aircraft.push((*position, fuel.current));
            }
        } else if stats.can_capture {
            capturers.push((*position, stats.max_movement));
        }
    }
    (aircraft, capturers)
}

impl TacticalBoard {
    pub(crate) fn observe(
        world: &mut World,
        player_id: PlayerId,
        occupancy: HashMap<(usize, usize), OccupantInfo>,
        squads: SquadRoles,
    ) -> Self {
        let ai_version = crate::ai::resolve_player_ai_version(world, player_id);
        let uses_v3_tactics = ai_version.uses_v3_tactics();
        let weighs_direct_threat_terrain = ai_version.weighs_direct_threat_terrain();
        let approaches_squad_target_by_path = ai_version.approaches_squad_target_by_path();
        let map = world.resource::<Map>().clone();
        let registry = world.resource::<MasterDataRegistry>().clone();
        let action_targets = AiTacticalSnapshot::from_world(world, &registry, map.topology);
        let properties: Vec<PropertyFact> = world
            .query::<(&GridPosition, &Property)>()
            .iter(world)
            .map(|(position, property)| (*position, property.terrain, property.owner_id))
            .collect();
        let unit_costs: HashMap<Entity, u32> = world
            .query::<(Entity, &UnitStats)>()
            .iter(world)
            .map(|(entity, stats)| (entity, stats.cost))
            .collect();
        let enemies = observe_enemies(world, player_id, &properties, &unit_costs, &registry);
        let (refueling_aircraft, enemy_capturers) = observe_airport_users(world, player_id);
        let scarce_airports = if ai_version.uses_operation_driven_production() {
            crate::ai::v4::airport_slots::scarce(world, player_id)
        } else {
            HashSet::default()
        };
        let damage_chart = world.resource::<DamageChart>().clone();
        Self {
            player_id,
            uses_v3_tactics,
            weighs_direct_threat_terrain,
            approaches_squad_target_by_path,
            map,
            registry,
            damage_chart,
            occupancy,
            properties,
            unit_costs,
            enemies,
            refueling_aircraft,
            scarce_airports,
            enemy_capturers,
            squads,
            action_targets,
        }
    }

    /// 敵の占有マス（座標順）。同じ配置の間は距離cacheを再利用できる。
    pub(crate) fn enemy_blocker_positions(&self) -> Vec<(usize, usize)> {
        let mut positions = self
            .enemies
            .iter()
            .map(|enemy| (enemy.position.x, enemy.position.y))
            .collect::<Vec<_>>();
        positions.sort_unstable();
        positions
    }

    /// 自軍所有で、この兵種が回復できる物件。
    pub(crate) fn own_repair_sites<'a>(
        &'a self,
        stats: &'a UnitStats,
    ) -> impl Iterator<Item = GridPosition> + 'a {
        self.properties
            .iter()
            .filter(move |(_, terrain, owner)| {
                *owner == Some(self.player_id)
                    && self
                        .registry
                        .can_repair_on_terrain(stats.unit_type, *terrain)
            })
            .map(|(position, ..)| *position)
            .filter(|position| !self.scarce_airports.contains(position))
    }

    /// 生産可能範囲の基準になる自軍所有の首都。
    pub(crate) fn own_capitals(&self) -> Vec<GridPosition> {
        self.properties
            .iter()
            .filter(|(_, terrain, owner)| {
                *terrain == Terrain::Capital && *owner == Some(self.player_id)
            })
            .map(|(position, ..)| *position)
            .collect()
    }

    /// 自軍所有の生産施設。
    pub(crate) fn own_production_sites(&self) -> impl Iterator<Item = GridPosition> + '_ {
        self.properties
            .iter()
            .filter(|(_, terrain, owner)| {
                *owner == Some(self.player_id)
                    && self.registry.is_production_facility(terrain.as_str())
            })
            .map(|(position, ..)| *position)
    }

    /// 自軍が所有していない物件（中立・敵）。
    pub(crate) fn unowned_properties(&self) -> impl Iterator<Item = GridPosition> + '_ {
        self.properties
            .iter()
            .filter(|(_, _, owner)| *owner != Some(self.player_id))
            .map(|(position, ..)| *position)
    }

    pub(crate) fn enemy_positions(&self) -> impl Iterator<Item = GridPosition> + '_ {
        self.enemies.iter().map(|enemy| enemy.position)
    }
}

/// 輸送中の兵は輸送ユニットの価値へ畳み込み、盤外の独立標的にはしない。
fn observe_enemies(
    world: &mut World,
    player_id: PlayerId,
    properties: &[PropertyFact],
    unit_costs: &HashMap<Entity, u32>,
    registry: &MasterDataRegistry,
) -> Vec<EnemyThreatInfo> {
    let mut enemies = world
        .query::<(
            &GridPosition,
            &Faction,
            &UnitStats,
            &Health,
            Option<&crate::components::CargoCapacity>,
            Option<&crate::components::Transporting>,
            Option<&crate::components::Ammo>,
        )>()
        .iter(world)
        .filter(|(_, faction, _, health, _, transporting, _)| {
            faction.0 != player_id && health.current > 0 && transporting.is_none()
        })
        .map(
            |(position, faction, stats, health, cargo, _, ammo)| EnemyThreatInfo {
                position: *position,
                unit_type: stats.unit_type,
                strategic_value: strategic_target_value(
                    stats, *position, faction.0, cargo, unit_costs, properties, registry,
                ),
                hp: health.current,
                min_range: stats.min_range,
                max_range: stats.max_range,
                max_movement: stats.max_movement,
                ammo: ammo.map_or((0, 0), |ammo| (ammo.ammo1, ammo.ammo2)),
            },
        )
        .collect::<Vec<_>>();
    // 敵の並び（最寄りの敵などの同点の決着）を、部隊を作った順ではなく位置の順にする
    enemies.sort_by_key(|enemy| (enemy.position.y, enemy.position.x));
    enemies
}
