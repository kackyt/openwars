//! 行き止まりの入口（地形と移動タイプだけで決まる狭路）。
//!
//! ある兵種が自軍首都から自力では敵首都に着けず、占領役は着けるとき、その兵種が入れるマスの
//! うち、占領役がそこから隣の「その兵種は入れないマス」へ進むと敵首都へ近づき、しかもその先で
//! その兵種の入れるマスへ戻らずに敵首都へ着けるマスを入口と呼ぶ（占領役が前へ進む足場）。
//! 先へ進めない兵種が入口に止まると、突破できる占領役の通り道を塞ぐ。
//! - 本筋と関係ない山の出っ張りのように、越えてもまたその兵種の入れる側へ戻るだけの所は入口にしない
//! - 山に接していても、そこから進むと敵首都から遠ざかるマスは入口にしない（入口のすぐ後ろは、
//!   間接部隊が入口の先を撃つ置き場として残す）
//!
//! 道路・橋という地形名で狭路を決めると、山の手前の都市・平地のような狭路を見落とす。
//! そこで、兵種ごとの通行可否（進入コストが移動力を超える地形には入れない）だけから決める。
//! 全兵種が敵首都へ着ける盤面では入口は空になり、何も変えない。

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use bevy_ecs::prelude::*;

use crate::collections::{HashMap, HashSet};
use crate::components::{Faction, GridPosition, PlayerId, Property, UnitStats};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{Map, MovementType, Terrain};

type Cell = (usize, usize);

/// 移動タイプと移動力の組。1マスの進入コストが移動力を超える地形には入れない
/// （実移動の `move_cost > max_mp` と同じ規則）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Mobility {
    movement_type: MovementType,
    max_movement: u32,
}

impl Mobility {
    pub(crate) fn new(movement_type: MovementType, max_movement: u32) -> Self {
        Self {
            movement_type,
            max_movement,
        }
    }

    fn is_ground(self) -> bool {
        !matches!(self.movement_type, MovementType::Air | MovementType::Ship)
    }

    /// このマスへ入るときの移動コスト。入れなければ None。
    fn entry_cost(self, map: &Map, registry: &MasterDataRegistry, (x, y): Cell) -> Option<u32> {
        let terrain = map.get_terrain(x, y)?;
        crate::systems::movement::get_valid_movement_cost(registry, self.movement_type, terrain)
            .filter(|cost| *cost <= self.max_movement)
    }
}

/// `source` から各マスへ入るまでの移動コストの合計（部隊の占有は無視する地形だけの距離）。
fn costs_from(
    map: &Map,
    registry: &MasterDataRegistry,
    mobility: Mobility,
    source: Cell,
) -> HashMap<Cell, u32> {
    let mut costs = HashMap::default();
    costs.insert(source, 0);
    let mut queue = BinaryHeap::from([Reverse((0, source))]);
    while let Some(Reverse((cost, cell))) = queue.pop() {
        if costs.get(&cell).is_some_and(|best| *best < cost) {
            continue;
        }
        for next in map.get_adjacent(cell.0, cell.1) {
            let Some(step) = mobility.entry_cost(map, registry, next) else {
                continue;
            };
            let total = cost + step;
            if costs.get(&next).is_none_or(|best| total < *best) {
                costs.insert(next, total);
                queue.push(Reverse((total, next)));
            }
        }
    }
    costs
}

/// 各マスから `goal` へ着くまでの残りの移動コスト（入るマスのコストを足す）。`avoid` のマスは通らない。
fn costs_to(
    map: &Map,
    registry: &MasterDataRegistry,
    mobility: Mobility,
    goal: Cell,
    avoid: &HashMap<Cell, u32>,
) -> HashMap<Cell, u32> {
    let mut costs = HashMap::default();
    costs.insert(goal, 0);
    let mut queue = BinaryHeap::from([Reverse((0, goal))]);
    while let Some(Reverse((cost, cell))) = queue.pop() {
        if costs.get(&cell).is_some_and(|best| *best < cost) {
            continue;
        }
        // `cell` へ入るコストを、隣から `cell` へ進む側の残りコストに足す。
        let Some(step) = mobility.entry_cost(map, registry, cell) else {
            continue;
        };
        for previous in map.get_adjacent(cell.0, cell.1) {
            if avoid.contains_key(&previous)
                || mobility.entry_cost(map, registry, previous).is_none()
            {
                continue;
            }
            let total = cost + step;
            if costs.get(&previous).is_none_or(|best| total < *best) {
                costs.insert(previous, total);
                queue.push(Reverse((total, previous)));
            }
        }
    }
    costs
}

/// 1兵種の行き止まり: 自軍首都から自力で入れる範囲と、その入口。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DeadEnd {
    region: HashSet<Cell>,
    mouths: HashSet<Cell>,
}

impl DeadEnd {
    pub(crate) fn mouths(&self) -> &HashSet<Cell> {
        &self.mouths
    }

    pub(crate) fn contains(&self, position: GridPosition) -> bool {
        self.region.contains(&(position.x, position.y))
    }
}

/// `blocked` が `home` から自力では `goal` へ着けず、`crossers` のどれかは `blocked` の範囲へ戻らずに
/// 着けるときの行き止まり。入口が無ければ None。
pub(crate) fn dead_end(
    map: &Map,
    registry: &MasterDataRegistry,
    home: Cell,
    goal: Cell,
    blocked: Mobility,
    crossers: &[Mobility],
) -> Option<DeadEnd> {
    let region = costs_from(map, registry, blocked, home);
    if region.contains_key(&goal) {
        return None;
    }
    let mut mouths = HashSet::default();
    for crosser in crossers {
        let to_goal = costs_to(map, registry, *crosser, goal, &HashMap::default());
        if !to_goal.contains_key(&home) {
            continue;
        }
        // 占領役が、この兵種の入れるマスへ戻らずに敵首都へ着けるマス（行き止まりの先）
        let beyond = costs_to(map, registry, *crosser, goal, &region);
        for cell in region.keys() {
            let Some(here) = to_goal.get(cell) else {
                continue;
            };
            // 隣の行き止まりの先へ進むと敵首都へ近づくなら入口（占領役が前へ進む足場）
            let leads_on = map.get_adjacent(cell.0, cell.1).into_iter().any(|next| {
                beyond.contains_key(&next) && to_goal.get(&next).is_some_and(|there| there < here)
            });
            if leads_on {
                mouths.insert(*cell);
            }
        }
    }
    (!mouths.is_empty()).then(|| DeadEnd {
        region: region.into_keys().collect(),
        mouths,
    })
}

/// プレイヤーごとの、兵種ごとの行き止まり。地形だけで決まるので、首都の組が変わったときだけ求め直す。
#[derive(Resource, Default, Clone)]
pub(crate) struct DeadEndPassages {
    by_player: HashMap<PlayerId, PlayerDeadEnds>,
}

#[derive(Clone)]
struct PlayerDeadEnds {
    capitals: (Cell, Cell),
    by_mobility: HashMap<Mobility, DeadEnd>,
    /// 補給輸送車で運ぶ砲台は自分では歩かないので、運び手の移動で判定する。
    carrier: Option<Mobility>,
}

impl DeadEndPassages {
    /// 部隊の兵種が行き止まりの範囲にいるなら、その入口を返す。
    pub(crate) fn mouths_for(
        &self,
        player: PlayerId,
        stats: &UnitStats,
        position: GridPosition,
    ) -> Option<&HashSet<Cell>> {
        let entry = self.by_player.get(&player)?;
        let mobility = entry.effective_mobility(stats)?;
        entry
            .by_mobility
            .get(&mobility)
            .filter(|dead_end| dead_end.contains(position))
            .map(DeadEnd::mouths)
    }

    /// 補給輸送車（砲台の運び手）にとっての入口。砲台の降ろし先から外す。
    pub(crate) fn carrier_mouths(&self, player: PlayerId) -> Option<&HashSet<Cell>> {
        let entry = self.by_player.get(&player)?;
        entry.by_mobility.get(&entry.carrier?).map(DeadEnd::mouths)
    }
}

impl PlayerDeadEnds {
    fn effective_mobility(&self, stats: &UnitStats) -> Option<Mobility> {
        if stats.movement_type == MovementType::Artillery {
            return self.carrier;
        }
        Some(Mobility::new(stats.movement_type, stats.max_movement))
    }
}

/// `position` に居る `stats` の兵種の部隊にとって、`cell` が行き止まりの入口か。
/// 部隊が自力で先へ進めない範囲に居るときだけ真になる（輸送船で先へ運ばれた部隊などは対象外）。
pub(crate) fn is_mouth_for(
    world: &World,
    player: PlayerId,
    stats: &UnitStats,
    position: GridPosition,
    cell: Cell,
) -> bool {
    world
        .get_resource::<DeadEndPassages>()
        .and_then(|passages| passages.mouths_for(player, stats, position))
        .is_some_and(|mouths| mouths.contains(&cell))
}

/// 行き止まりの入口に立っていて、自力で入口から出られる自軍部隊（自力で先へ進めない兵種のもの）。
/// 入口に立ったまま撃ち続けると、突破できる占領役の通り道を塞ぎ続けるので、その場から撃たせずに
/// 先に入口を空けさせる。移動力1の牽引砲は自分では動けないので含めない。
pub(crate) fn units_to_clear_mouths(world: &mut World, player: PlayerId) -> Vec<Entity> {
    if !world.contains_resource::<DeadEndPassages>() {
        return Vec::new();
    }
    // 入口の表を一時的に借り出し、部隊の問い合わせと重ねずに引く（部隊の情報を複製しない）
    world.resource_scope(|world, passages: Mut<DeadEndPassages>| {
        world
            .query::<(Entity, &Faction, &GridPosition, &UnitStats)>()
            .iter(world)
            .filter(|(_, faction, position, stats)| {
                faction.0 == player
                    && stats.max_movement > 1
                    && passages
                        .mouths_for(player, stats, **position)
                        .is_some_and(|mouths| mouths.contains(&(position.x, position.y)))
            })
            .map(|(entity, ..)| entity)
            .collect()
    })
}

/// 自軍と敵の首都の位置。どちらかが無ければ None。
fn capitals(world: &mut World, player: PlayerId) -> Option<(Cell, Cell)> {
    let mut own = None;
    let mut enemy = None;
    for (position, property) in world.query::<(&GridPosition, &Property)>().iter(world) {
        if property.terrain != Terrain::Capital {
            continue;
        }
        match property.owner_id {
            Some(owner) if owner == player => own = own.or(Some((position.x, position.y))),
            Some(_) => enemy = enemy.or(Some((position.x, position.y))),
            None => {}
        }
    }
    Some((own?, enemy?))
}

/// プレイヤーの行き止まりの登録を消す。
fn forget(world: &mut World, player: PlayerId) {
    if let Some(mut passages) = world.get_resource_mut::<DeadEndPassages>() {
        passages.by_player.remove(&player);
    }
}

/// 手番の初めに、首都の組が変わっていれば行き止まりを求め直す。
///
/// 入口の除外はV4の手番だけに効かせる。V2/V3は対戦評価の基準線として位置取りを変えないので、
/// V4以外のプレイヤーには入口を登録しない（途中でV4でなくなったら登録を消す）。
pub(crate) fn refresh(world: &mut World, player: PlayerId) {
    if crate::ai::resolve_player_ai_version(world, player) != crate::ai::ai_version::AiVersion::V4 {
        forget(world, player);
        return;
    }
    let Some(capitals) = capitals(world, player) else {
        forget(world, player);
        return;
    };
    if world
        .get_resource::<DeadEndPassages>()
        .and_then(|passages| passages.by_player.get(&player))
        .is_some_and(|entry| entry.capitals == capitals)
    {
        return;
    }
    let map = world.resource::<Map>().clone();
    let registry = world.resource::<MasterDataRegistry>().clone();
    let mut crossers = Vec::new();
    let mut ground = Vec::new();
    let mut carrier = None;
    for name in registry.units.keys() {
        let Ok(stats) = registry.create_unit_stats(name) else {
            continue;
        };
        let mobility = Mobility::new(stats.movement_type, stats.max_movement);
        if !mobility.is_ground() || stats.movement_type == MovementType::Artillery {
            continue;
        }
        if crate::ai::v4::artillery_ferry::is_artillery_carrier(&stats) {
            carrier = Some(mobility);
        }
        if stats.can_capture {
            crossers.push(mobility);
        } else {
            ground.push(mobility);
        }
    }
    // 決定的にする（HashMapの走査順に依らない）
    crossers.sort_by_key(|m| (m.movement_type as u8, m.max_movement));
    crossers.dedup();
    ground.sort_by_key(|m| (m.movement_type as u8, m.max_movement));
    ground.dedup();
    let (home, goal) = capitals;
    let by_mobility = ground
        .into_iter()
        .filter(|mobility| !crossers.contains(mobility))
        .filter_map(|mobility| {
            dead_end(&map, &registry, home, goal, mobility, &crossers)
                .map(|dead_end| (mobility, dead_end))
        })
        .collect();
    world
        .get_resource_or_insert_with(DeadEndPassages::default)
        .by_player
        .insert(
            player,
            PlayerDeadEnds {
                capitals,
                by_mobility,
                carrier,
            },
        );
}

/// 診断（`OPENWARS_TRACE_DEAD_END=1`）: 行き止まりの入口と、そこに居る自軍部隊を手番の初めに出す。
pub(crate) fn trace_turn_start(world: &mut World, player: PlayerId, turn: u32) {
    if !std::env::var("OPENWARS_TRACE_DEAD_END").is_ok_and(|value| value == "1") {
        return;
    }
    // 部隊の一覧を先に集める（リソースの借用と盤面の問い合わせを重ねない）
    let units = world
        .query::<(&Faction, &GridPosition, &UnitStats)>()
        .iter(world)
        .filter(|(faction, ..)| faction.0 == player)
        .map(|(_, position, stats)| (*position, stats.clone()))
        .collect::<Vec<_>>();
    let Some(passages) = world.get_resource::<DeadEndPassages>() else {
        return;
    };
    let Some(entry) = passages.by_player.get(&player) else {
        return;
    };
    let mut mouths = entry
        .by_mobility
        .iter()
        .map(|(mobility, dead_end)| {
            let mut cells = dead_end.mouths.iter().copied().collect::<Vec<_>>();
            cells.sort_unstable();
            (
                format!("{:?}{}", mobility.movement_type, mobility.max_movement),
                cells,
            )
        })
        .collect::<Vec<_>>();
    mouths.sort();
    let all_mouths = entry
        .by_mobility
        .values()
        .flat_map(|dead_end| dead_end.mouths.iter().copied())
        .collect::<HashSet<_>>();
    let mut on_mouths = Vec::new();
    for (position, stats) in &units {
        if !all_mouths.contains(&(position.x, position.y)) {
            continue;
        }
        let blocked = passages.mouths_for(player, stats, *position).is_some();
        on_mouths.push(serde_json::json!({
            "type": stats.unit_type.as_str(),
            "pos": [position.x, position.y],
            "dead_end": blocked,
        }));
    }
    eprintln!(
        "DEAD_END {}",
        serde_json::json!({"player": player.0, "turn": turn, "mouths": mouths, "on_mouths": on_mouths})
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::ai_version::{AiVersion, PlayerAiSettings};
    use crate::resources::GridTopology;

    fn registry() -> MasterDataRegistry {
        MasterDataRegistry::load().expect("マスターデータを読む")
    }

    /// 山の帯を歩兵だけが越えられる盤面では、戦車が入れて隣が山（敵首都へ近づく）のマスが入口になる。
    #[test]
    fn mountain_belt_makes_mouths_for_tanks_only() {
        // 5x7 の正方格子。y=3 の行を山にし、x=2 だけ平地の切れ目も作らない（戦車は越えられない）。
        let mut map = Map::new(5, 7, Terrain::Plains, GridTopology::Square);
        for x in 0..5 {
            map.set_terrain(x, 3, Terrain::Mountain).unwrap();
        }
        let registry = registry();
        let tank = Mobility::new(MovementType::Tank, 6);
        let infantry = Mobility::new(MovementType::Infantry, 3);
        let found =
            dead_end(&map, &registry, (2, 6), (2, 0), tank, &[infantry]).expect("入口がある");
        // 山の手前の行（y=4）が入口。山の向こうは戦車の範囲に入らない。
        let mut mouths = found.mouths().iter().copied().collect::<Vec<_>>();
        mouths.sort_unstable();
        assert_eq!(mouths, (0..5).map(|x| (x, 4)).collect::<Vec<_>>());
        assert!(!found.contains(GridPosition { x: 2, y: 2 }));
        assert!(found.contains(GridPosition { x: 2, y: 5 }));
    }

    /// 本筋と関係ない山の出っ張り（越えてもまた戦車の入れる側へ戻るだけ）の隣は入口にしない。
    #[test]
    fn a_mountain_bump_off_the_pass_is_not_a_mouth() {
        let mut map = Map::new(7, 7, Terrain::Plains, GridTopology::Square);
        for x in 0..7 {
            map.set_terrain(x, 3, Terrain::Mountain).unwrap();
        }
        // 自陣側の真ん中にある1マスの山（周りは戦車の入れる平地）
        map.set_terrain(5, 5, Terrain::Mountain).unwrap();
        let registry = registry();
        let tank = Mobility::new(MovementType::Tank, 6);
        let infantry = Mobility::new(MovementType::Infantry, 3);
        let found =
            dead_end(&map, &registry, (3, 6), (3, 0), tank, &[infantry]).expect("入口がある");
        let mut mouths = found.mouths().iter().copied().collect::<Vec<_>>();
        mouths.sort_unstable();
        // 山の帯の手前（y=4）だけが入口。出っ張りの隣（(5,6)・(4,5)・(6,5)）は入口にしない
        assert_eq!(mouths, (0..7).map(|x| (x, 4)).collect::<Vec<_>>());
    }

    /// 戦車も敵首都へ着ける盤面（山に平地の切れ目がある）では入口を作らない。
    #[test]
    fn no_mouths_when_tanks_can_reach_the_enemy_capital() {
        let mut map = Map::new(5, 7, Terrain::Plains, GridTopology::Square);
        for x in 0..5 {
            if x != 4 {
                map.set_terrain(x, 3, Terrain::Mountain).unwrap();
            }
        }
        let registry = registry();
        let tank = Mobility::new(MovementType::Tank, 6);
        let infantry = Mobility::new(MovementType::Infantry, 3);
        assert!(dead_end(&map, &registry, (2, 6), (2, 0), tank, &[infantry]).is_none());
    }

    /// 占領役も敵首都へ着けない盤面（海で隔てた島）では、陸の入口を作らない。
    #[test]
    fn no_mouths_when_capture_units_cannot_reach_either() {
        let mut map = Map::new(5, 7, Terrain::Plains, GridTopology::Square);
        for x in 0..5 {
            map.set_terrain(x, 3, Terrain::Sea).unwrap();
        }
        let registry = registry();
        let tank = Mobility::new(MovementType::Tank, 6);
        let infantry = Mobility::new(MovementType::Infantry, 3);
        assert!(dead_end(&map, &registry, (2, 6), (2, 0), tank, &[infantry]).is_none());
    }

    /// 実マップを hex で初期化し、両プレイヤーの行き止まりを求めた盤面を返す。
    fn real_map_world(name: &str) -> World {
        let master_data = registry();
        let (mut world, _schedule) = crate::setup::initialize_world_from_master_data_with_topology(
            &master_data,
            name,
            GridTopology::Hex,
        )
        .expect("マップを初期化できる");
        let mut settings = PlayerAiSettings::new();
        settings.set_version(PlayerId(1), AiVersion::V4);
        settings.set_version(PlayerId(2), AiVersion::V4);
        world.insert_resource(settings);
        refresh(&mut world, PlayerId(1));
        refresh(&mut world, PlayerId(2));
        world
    }

    /// V2/V3 のプレイヤーには入口を登録しない（対戦評価の基準線を変えない）。V4でなくなったら消す。
    #[test]
    fn only_v4_players_get_dead_ends() {
        let master_data = registry();
        let (mut world, _schedule) = crate::setup::initialize_world_from_master_data_with_topology(
            &master_data,
            "map_38",
            GridTopology::Hex,
        )
        .expect("マップを初期化できる");
        let mut settings = PlayerAiSettings::new();
        settings.set_version(PlayerId(1), AiVersion::V3);
        settings.set_version(PlayerId(2), AiVersion::V4);
        world.insert_resource(settings);
        refresh(&mut world, PlayerId(1));
        refresh(&mut world, PlayerId(2));
        let home_side = GridPosition { x: 15, y: 22 };
        let tank = unit_stats("軽戦車");
        {
            let passages = world.resource::<DeadEndPassages>();
            assert!(!passages.by_player.contains_key(&PlayerId(1)));
            assert!(passages.mouths_for(PlayerId(2), &tank, home_side).is_some());
        }
        // V4 でなくなったプレイヤーの登録は消え、入口の除外は働かなくなる
        world
            .resource_mut::<PlayerAiSettings>()
            .set_version(PlayerId(2), AiVersion::V3);
        refresh(&mut world, PlayerId(2));
        assert!(!is_mouth_for(
            &world,
            PlayerId(2),
            &tank,
            home_side,
            (12, 16)
        ));
        assert!(units_to_clear_mouths(&mut world, PlayerId(2)).is_empty());
    }

    fn unit_stats(name: &str) -> UnitStats {
        registry()
            .create_unit_stats(&crate::resources::master_data::UnitName(name.to_owned()))
            .expect("兵種がある")
    }

    /// map_38 後攻: 戦車系は山を越えられず、山道の手前の7マスが入口になる（補給輸送車も同じ）。
    /// (10,17) は山に接するが、そこから山へ進むと敵首都から遠ざかるので入口にしない
    /// （入口のすぐ後ろの砲台の置き場として残す）。
    #[test]
    fn map38_tank_mouths_are_the_cells_before_the_mountain_pass() {
        let world = real_map_world("map_38");
        let passages = world.resource::<DeadEndPassages>();
        let home_side = GridPosition { x: 15, y: 22 };
        let mut mouths = passages
            .mouths_for(PlayerId(2), &unit_stats("軽戦車"), home_side)
            .expect("戦車は行き止まり")
            .iter()
            .copied()
            .collect::<Vec<_>>();
        mouths.sort_unstable();
        assert_eq!(
            mouths,
            vec![
                (9, 14),
                (9, 15),
                (10, 16),
                (11, 17),
                (12, 15),
                (12, 16),
                (13, 14)
            ]
        );
        let mut carrier = passages
            .carrier_mouths(PlayerId(2))
            .expect("補給輸送車も行き止まり")
            .iter()
            .copied()
            .collect::<Vec<_>>();
        carrier.sort_unstable();
        assert_eq!(carrier, mouths);
        // 歩兵・装甲車は山を越えられるので、入口の制約を受けない
        assert!(
            passages
                .mouths_for(PlayerId(2), &unit_stats("軽歩兵"), home_side)
                .is_none()
        );
        assert!(
            passages
                .mouths_for(PlayerId(2), &unit_stats("装甲車"), home_side)
                .is_none()
        );
    }

    /// 戦車系も自力で敵首都へ着ける盤面（#118 で改善したマップと map_40）では、行き止まりを作らない。
    #[test]
    fn maps_where_vehicles_reach_the_enemy_capital_have_no_dead_end() {
        for name in ["map_17", "map_20", "map_35", "map_39", "map_40"] {
            let world = real_map_world(name);
            let passages = world.resource::<DeadEndPassages>();
            for player in [PlayerId(1), PlayerId(2)] {
                assert!(
                    passages
                        .by_player
                        .get(&player)
                        .is_none_or(|entry| entry.by_mobility.is_empty()),
                    "{name} の P{} に行き止まりがある",
                    player.0
                );
            }
        }
    }

    /// 入口に立つ自走の間接部隊は入口から退かせる。移動力1の牽引砲と、山を越えられる歩兵は対象外。
    #[test]
    fn units_to_clear_mouths_picks_self_propelled_dead_end_units_only() {
        let mut world = real_map_world("map_38");
        let player = PlayerId(2);
        let mut spawn = |name: &str, (x, y): Cell| {
            world
                .spawn((Faction(player), GridPosition { x, y }, unit_stats(name)))
                .id()
        };
        let gun_on_mouth = spawn("重自走砲", (12, 16));
        let towed_on_mouth = spawn("砲台", (12, 15));
        let infantry_on_mouth = spawn("軽歩兵", (9, 15));
        let gun_off_mouth = spawn("重自走砲", (13, 18));
        let picked = units_to_clear_mouths(&mut world, player);
        assert!(picked.contains(&gun_on_mouth));
        assert!(!picked.contains(&towed_on_mouth));
        assert!(!picked.contains(&infantry_on_mouth));
        assert!(!picked.contains(&gun_off_mouth));
        // 入口の判定は部隊が行き止まりの範囲に居るときだけ
        let tank = unit_stats("軽戦車");
        assert!(is_mouth_for(
            &world,
            player,
            &tank,
            GridPosition { x: 15, y: 22 },
            (12, 16)
        ));
        assert!(!is_mouth_for(
            &world,
            player,
            &tank,
            GridPosition { x: 15, y: 22 },
            (13, 18)
        ));
        assert!(!is_mouth_for(
            &world,
            player,
            &unit_stats("軽歩兵"),
            GridPosition { x: 15, y: 22 },
            (12, 16)
        ));
    }
}
