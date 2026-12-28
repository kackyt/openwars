//! 前衛の足元を行き先にする砲台の運搬。
//!
//! 人間ログ（map_20）の砲台の運び方を、ユーザーの判断基準から組み立てたもの
//! （1 段目の試験で 15 回中 14 回、
//! 前線の見積もりを使わず今の盤面だけで判断した版で 11〜12 回、人間の降ろし先から 1 マス以内）。
//!
//! - 方面: 最初に選んだ迎え撃つ要衝を方面の起点にし、そこから敵の首都への道の帯（輸送車の迂回 3 以内。
//!   `rollout_oracle.py` の `ROUTE_DETOUR`）の前衛と行き先だけを使う。別の方面の前線へは運ばない
//!   （map_20 の P2 なら、起点 (10,18) から見て西の道は迂回 0〜3、東の前線は迂回 22〜24）。
//! - 前線ができる前（方面の帯に前衛が居ない）は、迎え撃つ要衝（敵がこちらの首都へ向かう道の上の、橋や拠点の
//!   近くで、敵より先に着けるマス。`rollout.py` の `model_target`）とその隣へ降ろす。
//! - 行き先は「前衛（前線の敵から 2 マス以内に居る自軍の直接攻撃部隊）が立っているマス」を先に選ぶ。
//!   その場所から前衛を動かして砲台を据える、を 1 組で考える（判断基準 3）。
//! - 一度決めた行き先は、まだ据えられる見込みがある間は持ち続ける（毎手番選び直すと、前線と一緒に
//!   動く行き先を追いかけて降ろせない）。
//!   行き先を捨てるのは、敵が入った・前線の敵の隣になった・1 手番で倒される位置になったときだけ。
//!   前線が進んで前衛の盾の後ろでなくなった・まだ動けない味方が立っているだけなら、前の行き先から
//!   5 マス以内（同じ方面）で選び直す。そこに候補が無ければ前の行き先に最も近い前衛（10 マス以内）から
//!   5 マス以内で選び直し（同じ方面の前線について行く）、それも無ければ（前線に置き場が無い）積んだまま前の行き先の
//!   近くで待つ（方面を勝手に替えない。人間も前線が詰まっている間は積んだまま待つ）。
//! - 行き先にできるマスが前線のどこにも無いときも、その場に降ろさず、積んだまま前衛へ近づく。
//!   前衛のマスへの道が無くても（山の上の歩兵、隣が味方でふさがる）、輸送車が止まれるマスのうち
//!   「この手番の後に着くまでかかる手番＋前衛までの距離」が最も小さい所へ向かう。
//! - それでも近づけない（前衛の隣に居る・寄るマスがどれも撃たれる・地形で寄れない）ときは、
//!   受け持ちの範囲（前線）で射程に敵が入るマスがあれば降ろし、無ければ敵に撃たれないマスのうち
//!   前衛に近い所で積んだまま待つ。従来の運び方（前線と関係なく遠くの陣地や要衝を探す）には任せない。
//!   従来の運び方に任せるのは、前衛が居ず迎え撃つ要衝も決まらないときだけ。
//! - 行き先から 1 マス以内の降ろすマスや、輸送車が止まるマスに、まだ動ける味方（前衛を含む）が
//!   立っていて降ろせないなら、その 2 マスを砲台の置き場として予約する。立っている味方は通常の
//!   戦術より先に動いて置き場を空け（`gun_site_blockers`）、ほかの部隊も置き場には入らない
//!   （`reserved_gun_sites`）。空いたら輸送車がその手番に降ろす。空かなければ、手番の終わりに
//!   行き先から 1 マス以内へ降ろすか、隣で待つ（判断基準 C）。
//!   前線の後ろが空くかは手番の終わりの占有で決まるので、まだ動ける味方が立つマスも候補にし、
//!   従来の受け持ちの範囲（in_zone）では絞らない。他の輸送車が行き先に決めたマスは選ばない。
//! - 候補は「着いて撃ち始められる手番が早い順、その中で敵の首都に近い順」に並べる（「撃ち続けられる所」）。
//!   行き先を選び直すときは、前の行き先に近い候補を先に選ぶ（方面を往復しない）。
//! - 持ち越した行き先へ近づけない（隣でもない）手番は、待っても進まないので、今降ろせる所のうち
//!   最も前へ降ろす。
//! - 今の手番に降ろせる候補があるのに先の候補を選ぶのは、その候補の射程に中戦車・重自走砲が
//!   居るときだけ（ユーザー指摘「1 手番遅らせて 3 歩くらい進むなら非合理ではない。ただし
//!   中戦車や重自走砲が射程に収まっていることが前提」）。
//! - 前線を作る敵に、山の上の歩兵は数えない（判断基準 A。中央の山の歩兵は砲台で 1 体ずつ片付ければよい）。
//! - 前線の敵の隣には降ろさない（判断基準 B。前衛が攻めに入るマスを砲台と輸送車で塞がない）。
//! - 1 手番で倒される位置には降ろさない（判断基準 1「着く前に取られず、撃ち続けられる所」）。
//! - 降ろす所は、前衛から 2 マス以内で、近くの前衛より敵の首都に近くない所（前衛の盾の後ろ）。

use super::{
    ArtilleryFerry, Cell, FAR_SITE_SEARCH_TURNS, StopDelay, is_artillery_carrier, is_ferried_gun,
};
use crate::ai::command::AiCommand;
use crate::ai::context::board::BoardUnit;
use crate::collections::{HashMap, HashSet};
use crate::components::EntityId;
use crate::components::{GridPosition, PlayerId};
use crate::resources::{Map, MovementType, Terrain, UnitType, master_data::MasterDataRegistry};
use crate::systems::movement::{
    OccupantInfo, calculate_reachable_tile_costs, get_valid_movement_cost, is_enemy_zoc,
};
use bevy_ecs::prelude::*;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// 地形のみ（部隊占有なし）で求めた移動コスト表のキャッシュキー。
type TerrainCostKey = (PlayerId, Cell, MovementType, UnitType);

/// 地形とマップ寸法は対局中に不変なため、部隊占有なしの全マップ移動コスト表（首都コスト・方面帯コスト・
/// 迎撃要衝計算用の到達コスト）をキャッシュして手番内・手番間の重複 Dijkstra 計算を省く。
#[derive(Resource, Default, Clone)]
pub(crate) struct FerryTerrainCostCache {
    map_signature: (usize, usize, u8, u64),
    by_origin: HashMap<TerrainCostKey, Arc<HashMap<Cell, u32>>>,
}

impl FerryTerrainCostCache {
    /// マップの寸法・トポロジ・地形配列の指紋を計算し、変更があればキャッシュを破棄する。
    fn sync_map(&mut self, map: &Map) {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for terrain in &map.tiles {
            (*terrain as u8).hash(&mut hasher);
        }
        let topology_id = match map.topology {
            crate::resources::grid::GridTopology::Square => 0_u8,
            crate::resources::grid::GridTopology::Hex => 1_u8,
        };
        let sig = (map.width, map.height, topology_id, hasher.finish());
        if self.map_signature != sig {
            self.map_signature = sig;
            self.by_origin.clear();
        }
    }

    /// 占有なしの全マップ移動コスト表をキャッシュから取得（未登録なら計算して登録）する。
    pub(super) fn get_or_compute(
        &mut self,
        map: &Map,
        registry: &MasterDataRegistry,
        player: PlayerId,
        origin: Cell,
        movement_type: MovementType,
        unit_type: UnitType,
    ) -> Arc<HashMap<Cell, u32>> {
        self.sync_map(map);
        let key = (player, origin, movement_type, unit_type);
        if let Some(cached) = self.by_origin.get(&key) {
            return Arc::clone(cached);
        }
        let computed: HashMap<Cell, u32> = calculate_reachable_tile_costs(
            map,
            &HashMap::default(),
            origin,
            movement_type,
            u32::MAX / 2,
            u32::MAX,
            player,
            unit_type,
            registry,
        )
        .into_iter()
        .collect();
        let arc = Arc::new(computed);
        self.by_origin.insert(key, Arc::clone(&arc));
        arc
    }
}

/// 降ろす所と、計画上の前衛との距離の上限（マス）。人間の降ろし先は前衛から 1〜2 マス。
pub(super) const FRONT_SCREEN_DISTANCE: u32 = 2;
/// 前衛とみなす、前線の敵との距離の上限（マス）。
const VANGUARD_CONTACT_DISTANCE: u32 = 2;
/// 行き先を選び直すとき、前の行き先からの距離をこのマス数＋1 刻みの段に分け、近い段から選ぶ。前線が少し動いただけで
/// 別の方面へ行き先が移り、輸送車が往復するのを防ぐ。
const REPLAN_NEAR_DISTANCE: u32 = 3;
/// 同じ方面とみなす、前の行き先からの距離の上限（マス）。前線が進んだだけのときは、この範囲で行き先を移す。
const SECTOR_DISTANCE: u32 = 5;
/// 方面の帯の幅: 方面の起点（最初に選んだ迎え撃つ要衝）から敵の首都への道に対する迂回の上限
/// （輸送車の移動コスト）。`rollout_oracle.py` の `ROUTE_DETOUR` と同じ値（1 段目の試験で 15 回中 14 回）。
const ROUTE_BAND_DETOUR: u32 = 3;

/// 輸送車ごとに決めた行き先（手番をまたいで持ち続ける）。
#[derive(Resource, Default, Clone)]
pub(crate) struct FerryFootPlans {
    pub(super) plans: HashMap<PlayerId, HashMap<Entity, Cell>>,
    /// 方面の起点（最初に選んだ迎え撃つ要衝。手番をまたいで持ち続ける）。
    pub(super) anchors: HashMap<PlayerId, Cell>,
}

/// この呼び出しで判断を保留した輸送車（前衛が行き先を空けるのを待つ）。手番の通常の戦術は
/// これらを動かさない。`final_pass` の手番は保留しない（手番の終わりに必ず判断させる）。
#[derive(Resource, Default, Clone)]
pub(crate) struct FerryDeferred {
    pub(super) player_id: Option<PlayerId>,
    pub(super) turn: u32,
    pub(super) carriers: HashSet<Entity>,
    pub(super) final_pass: bool,
    /// 砲台の置き場として予約したマス（降ろすマスと、輸送車が止まるマス）。立っている味方は
    /// 通常の戦術より先にどき、ほかの部隊もこの手番は入らない。
    pub(super) sites: HashSet<Cell>,
    /// 置き場からどかそうとした部隊（同じ手番に 2 度は試さない）。
    pub(super) tried: HashSet<Entity>,
}

/// この手番に判断を保留している輸送車（通常の戦術から外す）。
pub(crate) fn deferred_carriers(world: &World, player_id: PlayerId, turn: u32) -> HashSet<Entity> {
    world
        .get_resource::<FerryDeferred>()
        .filter(|deferred| deferred.player_id == Some(player_id) && deferred.turn == turn)
        .map(|deferred| deferred.carriers.clone())
        .unwrap_or_default()
}

/// 砲台の置き場として予約したマス（この手番の、このプレイヤーの分）。通常の戦術は移動先から外す。
pub(crate) fn reserved_gun_sites(world: &World, player_id: PlayerId) -> HashSet<Cell> {
    let turn = world
        .get_resource::<crate::resources::MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    world
        .get_resource::<FerryDeferred>()
        .filter(|state| state.player_id == Some(player_id) && state.turn == turn)
        .map(|state| state.sites.clone())
        .unwrap_or_default()
}

/// テスト用: この手番の砲台の置き場を予約済みにする。
#[cfg(test)]
pub(crate) fn reserve_gun_sites_for_test(
    world: &mut World,
    player_id: PlayerId,
    sites: impl IntoIterator<Item = Cell>,
) {
    let turn = world
        .get_resource::<crate::resources::MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    world.insert_resource(FerryDeferred {
        player_id: Some(player_id),
        turn,
        sites: sites.into_iter().collect(),
        ..Default::default()
    });
}

/// 砲台の置き場に立っていて、まだ動ける自軍の部隊（先にどかす）。まだ試していないものだけ。
pub(crate) fn gun_site_blockers(
    world: &World,
    player_id: PlayerId,
    skip: &HashSet<Entity>,
) -> Vec<Entity> {
    let turn = world
        .get_resource::<crate::resources::MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    let Some(state) = world
        .get_resource::<FerryDeferred>()
        .filter(|state| state.player_id == Some(player_id) && state.turn == turn)
    else {
        return Vec::new();
    };
    if state.sites.is_empty() {
        return Vec::new();
    }
    let mut blockers = Vec::new();
    for entity in world.iter_entities() {
        let (Some(faction), Some(position), Some(done)) = (
            entity.get::<crate::components::Faction>(),
            entity.get::<GridPosition>(),
            entity.get::<crate::components::ActionCompleted>(),
        ) else {
            continue;
        };
        if faction.0 == player_id
            && !done.0
            && entity.get::<crate::components::Transporting>().is_none()
            && state.sites.contains(&(position.x, position.y))
            && !skip.contains(&entity.id())
            && !state.carriers.contains(&entity.id())
            && !state.tried.contains(&entity.id())
        {
            blockers.push(entity.id());
        }
    }
    blockers.sort_by_key(|blocker| blocker.id_bits());
    blockers
}

/// 置き場からどかそうとした部隊を記録する（同じ手番に 2 度は試さない）。
pub(crate) fn mark_gun_site_blocker_tried(world: &mut World, entity: Entity) {
    if let Some(mut state) = world.get_resource_mut::<FerryDeferred>() {
        state.tried.insert(entity);
    }
}

/// 保留した輸送車が残っていれば、保留を解いて運搬の判断をもう一度させる（手番の終わりの1回）。
pub(crate) fn final_ferry_pass(
    world: &mut World,
    player_id: PlayerId,
    skip: &HashSet<Entity>,
) -> Option<(Entity, AiCommand)> {
    let turn = world
        .get_resource::<crate::resources::MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    let pending = world
        .get_resource::<FerryDeferred>()
        .is_some_and(|deferred| {
            deferred.player_id == Some(player_id)
                && deferred.turn == turn
                && !deferred.final_pass
                && !deferred.carriers.is_empty()
        });
    if !pending {
        return None;
    }
    if let Some(mut deferred) = world.get_resource_mut::<FerryDeferred>() {
        deferred.final_pass = true;
        deferred.carriers.clear();
    }
    super::decide_artillery_ferry(world, player_id, skip)
}

/// 手番の終わりの1回か（保留しない）。
pub(super) fn is_final_pass(world: &World, player_id: PlayerId, turn: u32) -> bool {
    world
        .get_resource::<FerryDeferred>()
        .is_some_and(|deferred| {
            deferred.player_id == Some(player_id) && deferred.turn == turn && deferred.final_pass
        })
}

/// 敵の首都の位置。
pub(super) fn enemy_capital(
    board: &crate::ai::context::board::PlayerBoard,
) -> Option<GridPosition> {
    board
        .properties
        .iter()
        .find(|property| {
            property.terrain == Terrain::Capital
                && property.owner.is_some()
                && property.owner != Some(board.player)
        })
        .map(|property| property.position)
}

/// 敵の首都から各マスへの、補給輸送車の移動コスト（部隊は無視）。「前」の物差し。
/// 地形キャッシュを使って対局中に同じマップ・同じ輸送車型では 1 回だけ求める。
pub(super) fn capital_costs_cached(
    cache: &mut FerryTerrainCostCache,
    board: &crate::ai::context::board::PlayerBoard,
) -> Arc<HashMap<Cell, u32>> {
    let Some(carrier) = board
        .units
        .iter()
        .find(|unit| unit.owner == board.player && is_artillery_carrier(&unit.stats))
    else {
        return Arc::default();
    };
    let Some(capital) = enemy_capital(board) else {
        return Arc::default();
    };
    cache.get_or_compute(
        &board.map,
        &board.registry,
        board.player,
        (capital.x, capital.y),
        carrier.stats.movement_type,
        carrier.stats.unit_type,
    )
}

/// 行き先の候補。
#[derive(Clone, Copy)]
struct Candidate {
    cell: Cell,
    /// 輸送車が隣へ着くまでの、この手番より後の手番数。
    turns: u32,
    /// 前衛が立っているマス。
    foot: bool,
    /// この手番に降ろせる見込みがある（着けて、空いているか前衛がこの手番に空けられる）。
    now: bool,
    /// 射程に入る中戦車・重自走砲・重戦車の数。
    heavy: usize,
}

impl ArtilleryFerry<'_> {
    /// 前線を作る敵か。山の上の歩兵は数えない（判断基準 A）。
    fn front_enemy(&self, enemy: &BoardUnit) -> bool {
        !(matches!(enemy.stats.unit_type, UnitType::Infantry | UnitType::Mech)
            && self
                .board
                .map
                .get_terrain(enemy.position.x, enemy.position.y)
                == Some(Terrain::Mountain))
    }

    /// 自軍の直接攻撃部隊（輸送専用と運ぶ砲台を除く）か。
    fn direct_combat(unit: &BoardUnit) -> bool {
        unit.stats.min_range <= 1
            && !crate::ai::v4::rolling_plan::is_non_combat_transport(&unit.stats)
            && !is_ferried_gun(&unit.stats)
    }

    /// 前衛: 前線の敵から [`VANGUARD_CONTACT_DISTANCE`] マス以内に居る自軍の直接攻撃部隊のうち、
    /// 方面の帯（[`Self::in_route_band`]）に居るもの。別の方面の前線は、砲台の前線として扱わない
    /// （人間ログ map_20 の P2 は砲台を西の道で前へ出し、東の前線へは運ばない）。
    pub(super) fn vanguard(&self) -> Vec<&BoardUnit> {
        let enemies = self
            .enemies()
            .filter(|enemy| self.front_enemy(enemy))
            .collect::<Vec<_>>();
        self.own()
            .filter(|unit| {
                Self::direct_combat(unit)
                    && enemies.iter().any(|enemy| {
                        self.distance(Self::cell(unit.position), enemy.position)
                            <= VANGUARD_CONTACT_DISTANCE
                    })
                    && self.in_route_band(Self::cell(unit.position))
            })
            .collect()
    }

    /// 方面の帯の中か: 方面の起点から敵の首都への道に対する輸送車の迂回
    /// （起点からそのマスまでのコスト＋そのマスから敵の首都までのコスト−起点から敵の首都までのコスト）が
    /// [`ROUTE_BAND_DETOUR`] 以内。起点がまだ無い（迎え撃つ要衝を選んでいない）・コストが求まらないときは
    /// 絞らない。
    pub(super) fn in_route_band(&self, cell: Cell) -> bool {
        let Some(anchor) = self.route_anchor.get() else {
            return true;
        };
        let base = self.to_capital(anchor);
        let costs = self.band_costs.get_or_init(|| self.costs_from(anchor));
        if base == u32::MAX || costs.is_empty() {
            return true;
        }
        match (costs.get(&cell), self.capital_costs.get(&cell)) {
            (Some(via), Some(rest)) => {
                via.saturating_add(*rest).saturating_sub(base) <= ROUTE_BAND_DETOUR
            }
            _ => false,
        }
    }

    /// あるマスから各マスへの、補給輸送車の移動コスト（部隊は無視）。輸送車が居なければ空。
    fn costs_from(&self, start: Cell) -> Arc<HashMap<Cell, u32>> {
        let Some(carrier) = self.own().find(|unit| is_artillery_carrier(&unit.stats)) else {
            return Arc::default();
        };
        self.terrain_cache.borrow_mut().get_or_compute(
            &self.board.map,
            &self.board.registry,
            self.board.player,
            start,
            carrier.stats.movement_type,
            carrier.stats.unit_type,
        )
    }

    /// 前線ができる前（方面の帯に前衛が居ない）の行き先: 迎え撃つ要衝（方面の帯の中）。帯の中に
    /// 無ければ方面の起点。最初に選んだ要衝を方面の起点にする（以後は変えない）。
    pub(super) fn sector_site(&self, carrier: &BoardUnit, gun: &BoardUnit) -> Option<Cell> {
        let site = self
            .intercept_site(carrier, gun)
            .or_else(|| self.route_anchor.get());
        if self.route_anchor.get().is_none() {
            self.route_anchor.set(site);
        }
        site
    }

    /// 敵の首都までの輸送車の移動コスト（小さいほど前）。
    pub(super) fn to_capital(&self, cell: Cell) -> u32 {
        self.capital_costs.get(&cell).copied().unwrap_or(u32::MAX)
    }

    /// 前衛の盾の後ろか: 前衛から [`FRONT_SCREEN_DISTANCE`] マス以内で、近くの前衛より前に出ない。
    fn behind_vanguard(&self, cell: Cell, vanguard: &[&BoardUnit]) -> bool {
        if !vanguard
            .iter()
            .any(|unit| self.distance(cell, unit.position) <= FRONT_SCREEN_DISTANCE)
        {
            return false;
        }
        let nearest_front = vanguard
            .iter()
            .filter(|unit| self.distance(cell, unit.position) <= FRONT_SCREEN_DISTANCE + 1)
            .map(|unit| self.to_capital(Self::cell(unit.position)))
            .min()
            .unwrap_or(u32::MAX);
        self.to_capital(cell) >= nearest_front
    }

    /// その位置の射程に入る中戦車・重自走砲・重戦車の数。
    fn heavy_in_range(&self, gun: &BoardUnit, cell: Cell) -> usize {
        self.enemies()
            .filter(|enemy| {
                matches!(
                    enemy.stats.unit_type,
                    UnitType::MdTank | UnitType::HeavySpGun | UnitType::TankZ
                ) && (gun.stats.min_range..=gun.stats.max_range)
                    .contains(&self.distance(cell, enemy.position))
            })
            .count()
    }

    /// マスに居る自軍の前衛（行き先の足元に立つ部隊）。
    fn vanguard_on<'v>(&self, cell: Cell, vanguard: &[&'v BoardUnit]) -> Option<&'v BoardUnit> {
        vanguard
            .iter()
            .copied()
            .find(|unit| Self::cell(unit.position) == cell)
    }

    /// マスに立っていて、この手番にまだ動ける自軍の部隊（行き先を空けられる）。前衛に限らない。
    fn movable_own_on(&self, cell: Cell) -> Option<&BoardUnit> {
        self.own().find(|unit| {
            !unit.transported && Self::cell(unit.position) == cell && self.may_still_move(unit)
        })
    }

    /// その部隊がこの手番にまだ動けるか（行き先を空けられる）。
    fn may_still_move(&self, unit: &BoardUnit) -> bool {
        unit.action_completed == Some(false)
            && !self.skip.contains(&unit.entity)
            && !self.moved.contains(&unit.entity)
    }

    /// 砲台を積んだまま動く輸送車の止まるマスの順位（小さいほど良い）: 撃たれないマスを先に、
    /// その中で行き先へ近いマス（[`Self::stop_delay`]）、受ける損害の少ないマスの順。
    ///
    /// 輸送車が撃たれると、積んだ砲台の HP は輸送車の HP まで下がり（`sync_cargo_health_system`）、
    /// 輸送車が倒されれば砲台も失う。輸送車が倒されないマスでも、砲台（20000）はほとんどの HP を
    /// 失いうる（重自走砲の 1 発で 100→4 になった例がある）。人間の対局では、砲台を積んだ輸送車は
    /// 一度も撃たれていない（積んだ輸送車の 63 手番で被弾 0）。
    fn laden_stop_rank(
        &self,
        carrier: &BoardUnit,
        stop: Cell,
        costs: &HashMap<Cell, u32>,
    ) -> (bool, StopDelay, u32, Cell) {
        let threat = self.threat.damage_hp(carrier, stop);
        (
            threat > 0,
            self.stop_delay(carrier, stop, costs.get(&stop).copied().unwrap_or(u32::MAX)),
            threat,
            stop,
        )
    }

    /// 行き先にできるマスか。`allow_foot` なら、前衛が立っているマスも認める（空けるのを待つ）。
    fn foot_site_ok(
        &self,
        gun: &BoardUnit,
        cell: Cell,
        current: Cell,
        vanguard: &[&BoardUnit],
        allow_foot: bool,
    ) -> bool {
        self.foot_site_reject(gun, cell, current, vanguard, allow_foot)
            .is_none()
    }

    /// 行き先にできないマスなら、その理由（最初に当たった条件）。
    fn foot_site_reject(
        &self,
        gun: &BoardUnit,
        cell: Cell,
        current: Cell,
        vanguard: &[&BoardUnit],
        allow_foot: bool,
    ) -> Option<&'static str> {
        // 空いているか、`allow_foot` なら前衛かこの手番にまだ動ける味方が立っている（空くのを待つ）。
        // 前線の後ろは手番の終わりの占有で決まるので、受け持ちの範囲（in_zone）では絞らない。
        let free = cell == current || !self.occupancy.contains_key(&cell);
        let vacatable = allow_foot
            && (self.vanguard_on(cell, vanguard).is_some() || self.movable_own_on(cell).is_some());
        let gun_hp = gun.health.unwrap_or(100).max(1);
        if !(free || vacatable) {
            Some("occupied")
        } else if !self.passable(&gun.stats, cell) || !self.reboardable(gun, cell) {
            Some("impassable")
        } else if self.on_bridge(cell) {
            Some("bridge")
        } else if self.on_own_facility(cell)
            || self.on_unowned_property(cell)
            || self.is_city_reserved_for_repair(cell, gun)
        {
            Some("property")
        } else if !self.behind_vanguard(cell, vanguard) {
            Some("not_behind")
        } else if self.threat.damage_hp(gun, cell) >= gun_hp {
            // 1 手番で倒される位置には降ろさない
            Some("threat")
        } else if self
            .enemies()
            .any(|enemy| self.front_enemy(enemy) && self.distance(cell, enemy.position) <= 1)
        {
            // 前線の敵の隣（前衛が攻めに入るマス）には降ろさない
            Some("enemy_adjacent")
        } else {
            None
        }
    }

    /// 前の行き先を捨てる理由か。敵が入った・敵の隣になった・1 手番で倒される位置になった、
    /// のように据えられなくなったときだけ捨てる。前線が進んだ（not_behind）・味方が立っている
    /// （occupied）だけなら、同じ方面の中で行き先を移す（方面を勝手に替えない）。
    fn plan_lost(&self, cell: Cell, why: &str) -> bool {
        match why {
            "not_behind" => false,
            "occupied" => self
                .occupancy
                .get(&cell)
                .is_some_and(|occupant| occupant.player_id != self.board.player),
            _ => true,
        }
    }

    /// 前線の帯の行き先の値: [`FAR_SITE_SEARCH_TURNS`] 手番以内に着ける行き先のうち、着くまでの手番で
    /// 割り引いた評価（[`Self::site_value`]）が最も大きいもの。行き先が無ければ 0。
    pub(super) fn front_site_score(&self, carrier: &BoardUnit, gun: &BoardUnit) -> i64 {
        let vanguard = self.vanguard();
        let current = Self::cell(carrier.position);
        let left = self.hp_left_by_other_guns(gun);
        self.drop_costs(carrier, current, FAR_SITE_SEARCH_TURNS)
            .into_iter()
            .filter(|(cell, _)| {
                self.in_route_band(*cell) && self.foot_site_ok(gun, *cell, current, &vanguard, true)
            })
            .map(|(cell, cost)| {
                Self::discounted_value(
                    self.site_value(gun, cell, &left),
                    Self::turns_to_drop(carrier, cost),
                )
            })
            .max()
            .unwrap_or(0)
    }

    /// 行き先を選ぶ（[`FAR_SITE_SEARCH_TURNS`] 手番以内に着けるマスから）。`sector` があれば、
    /// そのマスから [`SECTOR_DISTANCE`] マス以内の候補だけから選ぶ（同じ方面で選び直す）。
    fn choose_foot_site(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
        vanguard: &[&BoardUnit],
        previous: Option<Cell>,
        sector: Option<Cell>,
    ) -> Option<Candidate> {
        let current = Self::cell(carrier.position);
        let drop_cost = self.drop_costs(carrier, current, FAR_SITE_SEARCH_TURNS);
        // 他の輸送車が行き先に決めたマスは選ばない（同じマスを取り合わない）。
        let taken = self
            .foot_plans
            .borrow()
            .iter()
            .filter(|(other, _)| **other != carrier.entity)
            .map(|(_, cell)| *cell)
            .collect::<HashSet<_>>();
        let mut candidates = drop_cost
            .into_iter()
            .filter(|(cell, _)| {
                !taken.contains(cell)
                    && sector.is_none_or(|center| {
                        self.distance(
                            *cell,
                            GridPosition {
                                x: center.0,
                                y: center.1,
                            },
                        ) <= SECTOR_DISTANCE
                    })
                    && self.in_route_band(*cell)
                    && self.foot_site_ok(gun, *cell, current, vanguard, true)
            })
            .map(|(cell, cost)| {
                let turns = Self::turns_to_drop(carrier, cost);
                let foot = self.vanguard_on(cell, vanguard).is_some();
                let occupied = cell != current && self.occupancy.contains_key(&cell);
                let now = turns == 0 && (!occupied || self.movable_own_on(cell).is_some());
                Candidate {
                    cell,
                    turns,
                    foot,
                    now,
                    heavy: self.heavy_in_range(gun, cell),
                }
            })
            .collect::<Vec<_>>();
        // 今降ろせる候補があるなら、先へ送る候補は中戦車・重自走砲が射程に入るものだけにする。
        if candidates.iter().any(|candidate| candidate.now) {
            candidates.retain(|candidate| candidate.now || candidate.heavy > 0);
        }
        // 前の行き先があれば、その近くの候補を先に選ぶ（4 マス刻みで近い段から。同じ方面で選び直す）。
        let chosen = candidates.iter().max_by_key(|candidate| {
            (
                Reverse(previous.map_or(0, |cell| {
                    self.distance(
                        candidate.cell,
                        GridPosition {
                            x: cell.0,
                            y: cell.1,
                        },
                    ) / (REPLAN_NEAR_DISTANCE + 1)
                })),
                candidate.foot,
                Reverse(candidate.turns),
                Reverse(self.to_capital(candidate.cell)),
                candidate.heavy,
                self.emplacement_value(gun, candidate.cell),
                Reverse(candidate.cell),
            )
        });
        if super::drop_diagnostics_enabled()
            && let Some(chosen) = chosen
        {
            self.report_cities_near_site(carrier, gun, vanguard, chosen, &candidates);
        }
        chosen.copied()
    }

    /// 診断: 選んだ行き先の近く（3 マス以内）の自軍の都市が、行き先にならなかった理由。
    fn report_cities_near_site(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
        vanguard: &[&BoardUnit],
        chosen: &Candidate,
        candidates: &[Candidate],
    ) {
        let current = Self::cell(carrier.position);
        let describe = |candidate: &Candidate| {
            format!(
                "turns={} foot={} now={} to_cap={} heavy={} value={}",
                candidate.turns,
                candidate.foot,
                candidate.now,
                self.to_capital(candidate.cell),
                candidate.heavy,
                self.emplacement_value(gun, candidate.cell)
            )
        };
        let cities = self
            .board
            .properties
            .iter()
            .filter(|property| {
                property.owner == Some(self.board.player)
                    && property.terrain == Terrain::City
                    && self.distance(chosen.cell, property.position) <= 3
            })
            .map(|property| {
                let cell = Self::cell(property.position);
                let why = match candidates.iter().find(|candidate| candidate.cell == cell) {
                    Some(candidate) => format!("candidate {}", describe(candidate)),
                    None => self
                        .foot_site_reject(gun, cell, current, vanguard, true)
                        .unwrap_or("unreachable_or_filtered")
                        .to_string(),
                };
                format!("{cell:?}:{why}")
            })
            .collect::<Vec<_>>();
        eprintln!(
            "FERRY-CITY id={} chosen={:?} {} cities=[{}]",
            carrier.entity.id_bits(),
            chosen.cell,
            describe(chosen),
            cities.join("; "),
        );
    }

    /// 診断用: 前衛から [`FRONT_SCREEN_DISTANCE`] マス以内のマスを、行き先にできない理由ごとに数える。
    fn foot_rejects(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
        vanguard: &[&BoardUnit],
    ) -> Vec<(&'static str, usize)> {
        let current = Self::cell(carrier.position);
        let mut counts = HashMap::<&'static str, usize>::default();
        let map = &self.board.map;
        let cells = (0..map.height)
            .flat_map(|y| (0..map.width).map(move |x| (x, y)))
            .filter(|cell| {
                vanguard
                    .iter()
                    .any(|unit| self.distance(*cell, unit.position) <= FRONT_SCREEN_DISTANCE)
            })
            .collect::<Vec<_>>();
        for cell in cells {
            let reason = self
                .foot_site_reject(gun, cell, current, vanguard, true)
                .unwrap_or("ok_but_unreachable");
            *counts.entry(reason).or_default() += 1;
        }
        let mut counts = counts.into_iter().collect::<Vec<_>>();
        counts.sort();
        counts
    }

    /// 前衛の足元を行き先にする運搬の1手。この方式で判断しないとき（前衛が居ない、行き先が無い）は
    /// None を返し、従来の運び方に任せる。`Some(None)` は、前衛が行き先を空けるのを待つため
    /// この呼び出しでは判断を保留する。
    pub(super) fn deliver_by_foot_plan(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
    ) -> Option<Option<AiCommand>> {
        let vanguard = self.vanguard();
        // 前線ができる前（方面の帯に前衛が居ない）は、迎え撃つ要衝へ運ぶ。
        if vanguard.is_empty()
            && !self.capital_costs.is_empty()
            && let Some(target) = self.sector_site(carrier, gun)
        {
            return Some(self.deliver_to_intercept(carrier, gun, target));
        }
        if vanguard.is_empty() || self.capital_costs.is_empty() {
            if super::drop_diagnostics_enabled() {
                eprintln!(
                    "FERRY-FOOT id={} gun_at={:?} fallback(no vanguard={} no capital={})",
                    carrier.entity.id_bits(),
                    Self::cell(carrier.position),
                    vanguard.is_empty(),
                    self.capital_costs.is_empty(),
                );
            }
            return None;
        }
        let current = Self::cell(carrier.position);
        let fresh = !self.moved.contains(&carrier.entity);
        let previous = self.foot_plans.borrow().get(&carrier.entity).copied();
        // 前の行き先が据えられなくなった理由（据えられるなら None）。
        let previous_reject = previous.map(|cell| {
            (
                cell,
                self.foot_site_reject(gun, cell, current, &vanguard, true),
            )
        });
        // 前線が進んだ・味方が立っているだけなら、同じ方面で移すか、前の行き先を持ち続ける。
        let soft = previous_reject
            .filter(|(cell, why)| why.is_some_and(|why| !self.plan_lost(*cell, why)));
        let (target, reason) = match (previous_reject, soft) {
            (Some((cell, None)), _) => (cell, "kept"),
            (_, Some((cell, why))) => {
                // 前の行き先の近くに候補が無ければ（前線が先へ進んだ）、前の行き先に最も近い前衛の
                // 近くで探す（同じ方面の前線について行く）。
                let shifted = self
                    .choose_foot_site(carrier, gun, &vanguard, previous, Some(cell))
                    .or_else(|| {
                        let anchor = vanguard
                            .iter()
                            .filter(|unit| {
                                // その方面の前線が消えたなら、別の方面の前衛は追わない
                                self.distance(cell, unit.position) <= 2 * SECTOR_DISTANCE
                            })
                            .min_by_key(|unit| {
                                (
                                    self.distance(cell, unit.position),
                                    Self::cell(unit.position),
                                )
                            })
                            .map(|unit| Self::cell(unit.position))?;
                        self.choose_foot_site(carrier, gun, &vanguard, previous, Some(anchor))
                    });
                if super::drop_diagnostics_enabled() {
                    eprintln!(
                        "FERRY-SHIFT id={} gun_at={:?} prev={:?} why={} -> {}",
                        carrier.entity.id_bits(),
                        current,
                        cell,
                        why.unwrap_or("-"),
                        shifted.as_ref().map_or_else(
                            || {
                                // 前衛の後ろのマスが行き先にならない理由（前の行き先に近い前衛の方面）
                                format!(
                                    "hold rejects={:?}",
                                    self.foot_rejects(carrier, gun, &vanguard)
                                )
                            },
                            |candidate| format!(
                                "new={:?} foot={} turns={} heavy={}",
                                candidate.cell, candidate.foot, candidate.turns, candidate.heavy
                            ),
                        ),
                    );
                }
                match shifted {
                    Some(candidate) => (
                        candidate.cell,
                        if candidate.foot {
                            "shift-foot"
                        } else {
                            "shift"
                        },
                    ),
                    // 同じ方面に候補が無ければ、前の行き先へ向かい続け、その近くへ降ろす。
                    None => (cell, "hold"),
                }
            }
            _ => {
                let Some(candidate) =
                    self.choose_foot_site(carrier, gun, &vanguard, previous, None)
                else {
                    if super::drop_diagnostics_enabled() {
                        eprintln!(
                            "FERRY-FOOT id={} gun_at={:?} fallback(no candidate, vanguard={}) rejects={:?}",
                            carrier.entity.id_bits(),
                            current,
                            vanguard.len(),
                            self.foot_rejects(carrier, gun, &vanguard),
                        );
                    }
                    // 前線に置き場が無い: 積んだまま最寄りの前衛へ近づく（その場に降ろさない）。
                    // 近づけなければ（前衛の隣に居る・寄るマスがどれも撃たれる・地形で寄れない）、
                    // 射程に敵が入るマスがあれば降ろし、無ければ前線の近くで積んだまま待つ。
                    // 従来の運び方には任せない（前線と関係なく遠くの陣地へ向かうため）。
                    // 前の行き先は残す（次に選び直すとき、同じ方面を先に探す）。
                    return Some(
                        self.approach_vanguard(carrier, &vanguard, fresh)
                            .or_else(|| {
                                self.drop_or_hold_near_front(carrier, gun, &vanguard, fresh)
                            }),
                    );
                };
                if super::drop_diagnostics_enabled()
                    && let Some(prev) = previous
                {
                    // 前の行き先を捨てた理由（方面の入れ替わりを調べる）
                    eprintln!(
                        "FERRY-REPLAN id={} gun_at={:?} prev={:?} why={} new={:?} foot={} turns={} heavy={}",
                        carrier.entity.id_bits(),
                        current,
                        prev,
                        self.foot_site_reject(gun, prev, current, &vanguard, true)
                            .unwrap_or("-"),
                        candidate.cell,
                        candidate.foot,
                        candidate.turns,
                        candidate.heavy,
                    );
                }
                (
                    candidate.cell,
                    if candidate.foot { "new-foot" } else { "new" },
                )
            }
        };
        self.foot_plans.borrow_mut().insert(carrier.entity, target);
        let stops = if fresh {
            self.stops(carrier)
        } else {
            vec![current]
        };
        let hp = carrier.health.unwrap_or(100).max(1);
        let safe_stops = stops
            .iter()
            .copied()
            .filter(|stop| self.threat.damage_hp(carrier, *stop) < hp)
            .collect::<Vec<_>>();
        let target_pos = GridPosition {
            x: target.0,
            y: target.1,
        };
        // 今の手番に止まれるマスと、その隣の降ろせるマスの組。
        let drops = safe_stops
            .iter()
            .flat_map(|stop| {
                self.board
                    .map
                    .get_adjacent(stop.0, stop.1)
                    .into_iter()
                    .map(move |cell| (*stop, cell))
            })
            .filter(|(stop, cell)| {
                cell != stop && self.foot_site_ok(gun, *cell, current, &vanguard, false)
            })
            .collect::<Vec<_>>();
        // 行き先と、その隣の今降ろせるマスへ降ろす（射程の中戦車・重自走砲、射撃の価値の順）。
        let near = drops
            .iter()
            .copied()
            .filter(|(_, cell)| self.distance(*cell, target_pos) <= 1)
            .max_by_key(|(stop, cell)| {
                (
                    self.heavy_in_range(gun, *cell),
                    self.emplacement_value(gun, *cell),
                    self.on_own_property(*cell),
                    Reverse(self.distance(*cell, target_pos)),
                    Reverse(self.threat.damage_hp(carrier, *stop)),
                    Reverse((*stop, *cell)),
                )
            });
        // 味方がどけば降ろせる組（行き先の足元を先に）。予約して、立っている味方を先に動かす。
        // 行き先の足元に味方が立っているときは、隣へ今降ろせても足元を待つ（判断基準 3）。
        let vacate = (fresh && !self.final_pass)
            .then(|| self.vacate_pair(carrier, gun, target, &vanguard))
            .flatten();
        let foot_waiting = vacate.is_some_and(|(_, cell)| cell == target);
        if let Some((stop, cell)) = near
            && !foot_waiting
        {
            return Some(Some(
                self.foot_drop(carrier, gun, target, reason, "drop", stop, cell),
            ));
        }
        if let Some((stop, cell)) = vacate {
            self.deferred.borrow_mut().insert(carrier.entity);
            let mut sites = self.reserved_sites.borrow_mut();
            sites.insert(stop);
            sites.insert(cell);
            if super::drop_diagnostics_enabled() {
                let blockers = [stop, cell]
                    .iter()
                    .filter_map(|site| self.vacatable_own_on(*site))
                    .map(|unit| format!("{:?}", unit.stats.unit_type))
                    .collect::<Vec<_>>();
                eprintln!(
                    "FERRY-FOOT id={} gun_at={:?} plan={:?} {reason} -> reserve stop={:?} cell={:?} blockers={blockers:?}",
                    carrier.entity.id_bits(),
                    current,
                    target,
                    stop,
                    cell,
                );
            }
            return Some(None);
        }
        if fresh && super::drop_diagnostics_enabled() {
            self.diagnose_no_drop(carrier, gun, target, &vanguard, &safe_stops);
        }
        // 降ろせなければ行き先へ近づく。行き先の隣まで来ていれば、そこで待つ（前衛が未着）。
        // 砲台を積んだままなので、撃たれないマスを先に選ぶ（[`Self::laden_stop_rank`]）。
        let costs = self.travel_costs(carrier, target);
        let next = safe_stops
            .iter()
            .copied()
            .filter(|stop| *stop != target)
            .min_by_key(|stop| self.laden_stop_rank(carrier, *stop, &costs))
            .unwrap_or(current);
        // 前の手番から持ち越した行き先へ近づけない（隣でもない）なら、待っても進まないので、
        // 今降ろせる所のうち最も前へ降ろす（決めた手番は 1 手番だけ待つ）。
        if fresh
            && matches!(reason, "kept" | "hold")
            && next == current
            && self.distance(current, target_pos) > 1
        {
            let stuck = drops.iter().copied().max_by_key(|(stop, cell)| {
                (
                    self.heavy_in_range(gun, *cell),
                    Reverse(self.to_capital(*cell)),
                    self.emplacement_value(gun, *cell),
                    Reverse(self.threat.damage_hp(carrier, *stop)),
                    Reverse((*stop, *cell)),
                )
            });
            if let Some((stop, cell)) = stuck {
                return Some(Some(self.foot_drop(
                    carrier,
                    gun,
                    target,
                    reason,
                    "drop-stuck",
                    stop,
                    cell,
                )));
            }
        }
        if super::drop_diagnostics_enabled() {
            eprintln!(
                "FERRY-FOOT id={} gun_at={:?} plan={:?} {reason} -> {} to={:?}",
                carrier.entity.id_bits(),
                current,
                target,
                if next == current { "wait" } else { "move" },
                next,
            );
        }
        if !fresh {
            return Some(None);
        }
        Some(Some(AiCommand::Wait {
            target_pos: GridPosition {
                x: next.0,
                y: next.1,
            },
        }))
    }

    /// 前線に置き場が無いとき、砲台を積んだまま最寄りの前衛へ近づく 1 手（`Wait`）。
    /// この手番にもう動いた・近づけない・手番の終わりなら None（従来の運び方に任せる）。
    pub(super) fn approach_vanguard(
        &self,
        carrier: &BoardUnit,
        vanguard: &[&BoardUnit],
        fresh: bool,
    ) -> Option<AiCommand> {
        let current = Self::cell(carrier.position);
        // 診断用: 近づけなかった理由を出す
        let give_up = |why: String| {
            if super::drop_diagnostics_enabled() {
                eprintln!(
                    "FERRY-FOOT id={} gun_at={:?} no-site -> cannot-approach {why}",
                    carrier.entity.id_bits(),
                    current,
                );
            }
        };
        if !fresh || self.final_pass {
            give_up(format!("fresh={fresh} final={}", self.final_pass));
            return None;
        }
        // 輸送車が実際に行ける所から前衛へ近づく（山の上の歩兵のように、そのマスにも隣にも輸送車が
        // 入れない前衛や、隣が味方でふさがった前衛もある）。輸送車が止まれるマスのうち、
        // 「この手番の後に着くまでかかる手番＋最寄りの前衛までの距離」が最も小さい所へ向かう。
        let reach = calculate_reachable_tile_costs(
            &self.board.map,
            self.occupancy,
            current,
            carrier.stats.movement_type,
            carrier
                .stats
                .max_movement
                .saturating_mul(FAR_SITE_SEARCH_TURNS.saturating_mul(4)),
            u32::MAX,
            self.board.player,
            carrier.stats.unit_type,
            &self.board.registry,
        );
        let Some((_, _, anchor)) = reach
            .iter()
            .filter(|(cell, _)| **cell == current || !self.occupancy.contains_key(*cell))
            .filter_map(|(cell, cost)| {
                let to_vanguard = vanguard
                    .iter()
                    .map(|unit| self.distance(*cell, unit.position))
                    .min()?;
                // この手番のうちに着けるマスは 0 手番と数える（現在地と同じ）。切り上げで 1 手番と数えると、
                // 1 マスしか寄れない場面で「その場」と「1 マス寄る」が同点になり、寄らなくなる。
                let turns = cost.saturating_sub(1) / carrier.stats.max_movement.max(1);
                Some((turns + to_vanguard, *cost, *cell))
            })
            .min()
        else {
            give_up(format!("unreachable vanguard={}", vanguard.len()));
            return None;
        };
        let costs = self.travel_costs(carrier, anchor);
        let here = costs.get(&current).copied().unwrap_or(u32::MAX);
        let stops = self.stops(carrier);
        let closer = stops
            .iter()
            .copied()
            .filter(|stop| costs.get(stop).copied().unwrap_or(u32::MAX) < here)
            .collect::<Vec<_>>();
        // 砲台を積んだまま近づくので、撃たれないマスだけへ進む。撃たれずに近づけるマスが無ければ
        // 近づかない（前線の近くで降ろすか、撃たれないマスで待つ: `drop_or_hold_near_front`）。
        let Some(next) = closer
            .iter()
            .copied()
            .filter(|stop| self.threat.damage_hp(carrier, *stop) == 0)
            .min_by_key(|stop| self.laden_stop_rank(carrier, *stop, &costs))
        else {
            // 最寄りの前衛と、この手番に止まれるマスから前衛までの最短距離（診断用）
            let nearest = vanguard
                .iter()
                .min_by_key(|unit| self.distance(current, unit.position))
                .map(|unit| {
                    (
                        Self::cell(unit.position),
                        unit.stats.unit_type,
                        self.distance(current, unit.position),
                    )
                });
            let best_stop = stops
                .iter()
                .filter_map(|stop| {
                    vanguard
                        .iter()
                        .map(|unit| self.distance(*stop, unit.position))
                        .min()
                })
                .min();
            give_up(format!(
                "goal={anchor:?} here_cost={} stops={} closer={} (all closer unsafe={}) nearest_vanguard={nearest:?} best_stop_to_vanguard={best_stop:?}",
                if here == u32::MAX { -1 } else { here as i64 },
                stops.len(),
                closer.len(),
                !closer.is_empty(),
            ));
            return None;
        };
        if super::drop_diagnostics_enabled() {
            eprintln!(
                "FERRY-FOOT id={} gun_at={:?} no-site -> approach vanguard={:?} to={:?}",
                carrier.entity.id_bits(),
                current,
                anchor,
                next,
            );
        }
        Some(AiCommand::Wait {
            target_pos: GridPosition {
                x: next.0,
                y: next.1,
            },
        })
    }

    /// 前線に置き場が無く、前衛へ近づけもしないとき: 受け持ちの範囲（前線）で射程に敵が入るマスに降ろす。
    /// 降ろせなければ積んだまま待つ（前線と関係なく遠くの陣地や要衝へ向かう動きはしない）。
    /// 待つマスは、敵に撃たれない所のうち前衛に近く、なるべく動かない所。
    fn drop_or_hold_near_front(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
        vanguard: &[&BoardUnit],
        fresh: bool,
    ) -> Option<AiCommand> {
        let current = Self::cell(carrier.position);
        let hp = carrier.health.unwrap_or(100).max(1);
        let stops = if fresh {
            self.stops(carrier)
        } else {
            vec![current]
        };
        // (道路・橋上を避ける, 降ろす位置の評価, 輸送車の被弾が少ない, 座標) が最大の降ろし方。
        let drop = stops
            .iter()
            .copied()
            .filter(|stop| self.threat.damage_hp(carrier, *stop) < hp)
            .flat_map(|stop| {
                self.board
                    .map
                    .get_adjacent(stop.0, stop.1)
                    .into_iter()
                    .map(move |cell| (stop, cell))
            })
            .filter(|(_, cell)| self.can_emplace_at(gun, *cell, current))
            .filter_map(|(stop, cell)| {
                let value = self.emplacement_value(gun, cell);
                (value > 0).then_some((
                    !self.is_corridor_tile(cell),
                    value,
                    Reverse(self.threat.damage_hp(carrier, stop)),
                    Reverse((stop, cell)),
                ))
            })
            .max();
        if let Some((_, value, _, Reverse((stop, cell)))) = drop {
            if super::drop_diagnostics_enabled() {
                eprintln!(
                    "FERRY-FOOT id={} gun_at={:?} near-front -> drop stop={:?} cell={:?} value={value}",
                    carrier.entity.id_bits(),
                    current,
                    stop,
                    cell,
                );
            }
            return Some(AiCommand::Drop {
                transport_target_pos: GridPosition {
                    x: stop.0,
                    y: stop.1,
                },
                cargo_drop_pos: GridPosition {
                    x: cell.0,
                    y: cell.1,
                },
                cargo_entity: gun.entity,
            });
        }
        let to_vanguard = |cell: Cell| {
            vanguard
                .iter()
                .map(|unit| self.distance(cell, unit.position))
                .min()
                .unwrap_or(u32::MAX)
        };
        // 積んだままでは砲台は撃てないので、撃たれるマスに居座っても得るものが無い。
        // 撃たれないマスを先に、その中で自軍の生産施設を塞がず、前衛に近い所を選ぶ（撃たれないマスが
        // 無ければ被弾の少ない所）。
        let hold = stops.iter().copied().min_by_key(|stop| {
            let threat = self.threat.damage_hp(carrier, *stop);
            (
                threat >= hp,
                threat > 0,
                self.on_own_facility(*stop),
                to_vanguard(*stop),
                self.distance(
                    *stop,
                    GridPosition {
                        x: current.0,
                        y: current.1,
                    },
                ),
                threat,
                *stop,
            )
        })?;
        if super::drop_diagnostics_enabled() {
            eprintln!(
                "FERRY-FOOT id={} gun_at={:?} near-front -> hold at={:?} threat={}",
                carrier.entity.id_bits(),
                current,
                hold,
                self.threat.damage_hp(carrier, hold),
            );
        }
        // その場で待つなら命令は出さない（従来の運び方と同じ）
        (hold != current).then_some(AiCommand::Wait {
            target_pos: GridPosition {
                x: hold.0,
                y: hold.1,
            },
        })
    }
}

/// `intercept_site` が全輸送車・全呼出内で共有する迎撃要衝計算の結果。
pub(super) struct InterceptShared {
    own_capital: Cell,
    /// 橋の 2 マス以内または拠点の 1 マス以内で、敵進軍路上（またはその隣）にあり、
    /// 自軍直接攻撃部隊が敵より遅れずに着ける候補マスの集合。
    eligible: HashSet<Cell>,
}

/// 同じ移動種別を持つ複数の自軍部隊からの最小移動コスト（敵マスの位置と ZOC を含む）を、
/// 多点始発 Dijkstra 1 回で求める。各部隊ごとに `calculate_reachable_tile_costs(..., u32::MAX / 2, u32::MAX, ...)`
/// を呼んで最小値を取るのと数学的に同値（すべての有効地形コスト >= 1 のため、`cost == 0` は始点のみ）。
pub(super) fn multi_source_own_costs(
    map: &Map,
    enemy_cells: &HashMap<Cell, OccupantInfo>,
    starts: &[Cell],
    movement_type: MovementType,
    player_id: PlayerId,
    registry: &MasterDataRegistry,
) -> HashMap<Cell, u32> {
    if starts.is_empty() {
        return HashMap::default();
    }
    #[derive(Copy, Clone, Eq, PartialEq)]
    struct State {
        cost: u32,
        position: Cell,
    }
    impl Ord for State {
        fn cmp(&self, other: &Self) -> std::cmp::Ordering {
            other
                .cost
                .cmp(&self.cost)
                .then_with(|| self.position.cmp(&other.position))
        }
    }
    impl PartialOrd for State {
        fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(other))
        }
    }

    let max_mp = u32::MAX / 2;
    let mut heap = BinaryHeap::new();
    let mut min_cost = vec![u32::MAX; map.width * map.height];
    for &start in starts {
        if start.0 >= map.width || start.1 >= map.height {
            continue;
        }
        let idx = start.1 * map.width + start.0;
        if min_cost[idx] == u32::MAX {
            min_cost[idx] = 0;
            heap.push(State {
                cost: 0,
                position: start,
            });
        }
    }

    while let Some(State { cost, position }) = heap.pop() {
        let idx = position.1 * map.width + position.0;
        if cost > min_cost[idx] {
            continue;
        }
        // `cost == 0` は自軍部隊の開始位置そのものなので、敵 ZOC に接していても 1 歩目を出せる。
        // `cost > 0` は途中経過（`position != start` 相当）なので敵 ZOC・敵占有マスで拡張を止める。
        if cost > 0 && is_enemy_zoc(map, enemy_cells, player_id, position.0, position.1) {
            continue;
        }
        if cost > 0 && enemy_cells.contains_key(&position) {
            continue;
        }
        for (nx, ny) in map.get_adjacent(position.0, position.1) {
            if enemy_cells.contains_key(&(nx, ny)) {
                continue;
            }
            let Some(terrain_cost) = map
                .get_terrain(nx, ny)
                .and_then(|t| get_valid_movement_cost(registry, movement_type, t))
            else {
                continue;
            };
            debug_assert!(terrain_cost >= 1);
            let next_cost = cost.saturating_add(terrain_cost);
            let n_idx = ny * map.width + nx;
            if next_cost <= max_mp && next_cost < min_cost[n_idx] {
                min_cost[n_idx] = next_cost;
                heap.push(State {
                    cost: next_cost,
                    position: (nx, ny),
                });
            }
        }
    }
    let mut result = HashMap::default();
    for y in 0..map.height {
        for x in 0..map.width {
            let cost = min_cost[y * map.width + x];
            if cost != u32::MAX {
                result.insert((x, y), cost);
            }
        }
    }
    result
}

impl ArtilleryFerry<'_> {
    /// `intercept_site` 用の輸送車非依存データ（敵進軍路・敵味方到着手番・迎撃候補集合）を 1 回だけ構築する。
    fn build_intercept_shared(&self) -> Option<InterceptShared> {
        let map = &self.board.map;
        let own_capital = self.board.properties.iter().find(|property| {
            property.terrain == Terrain::Capital && property.owner == Some(self.board.player)
        })?;
        let own_capital = Self::cell(own_capital.position);
        let empty = HashMap::default();
        // 敵の進む道（首都への最短の道の上のマス）と、敵が着くまでの手番。
        let mut flow = HashSet::<Cell>::default();
        let mut enemy_turns = HashMap::<Cell, u32>::default();
        // `own_capital` からの逆算コストは地形専用キャッシュで敵兵種ごとに共有する。
        for enemy in self.enemies() {
            let from_enemy = calculate_reachable_tile_costs(
                map,
                &empty,
                Self::cell(enemy.position),
                enemy.stats.movement_type,
                u32::MAX / 2,
                u32::MAX,
                enemy.owner,
                enemy.stats.unit_type,
                &self.board.registry,
            );
            let to_capital = self.terrain_cache.borrow_mut().get_or_compute(
                map,
                &self.board.registry,
                enemy.owner,
                own_capital,
                enemy.stats.movement_type,
                enemy.stats.unit_type,
            );
            let total = from_enemy.get(&own_capital).copied();
            let movement = enemy.stats.max_movement.max(1);
            for (cell, cost) in &from_enemy {
                let turns = cost.div_ceil(movement);
                let entry = enemy_turns.entry(*cell).or_insert(u32::MAX);
                *entry = (*entry).min(turns);
                if let (Some(total), Some(rest)) = (total, to_capital.get(cell))
                    && cost + rest <= total
                {
                    flow.insert(*cell);
                }
            }
        }
        // 自軍の直接攻撃部隊が着くまでの手番（敵のマスは通れない）。移動種別＋移動力ごとに多点始発で一括計算する。
        let enemy_cells = self
            .occupancy
            .iter()
            .filter(|(_, info)| info.player_id != self.board.player)
            .map(|(cell, info)| (*cell, info.clone()))
            .collect::<HashMap<_, _>>();
        let mut own_starts_by_profile: HashMap<(MovementType, u32), Vec<Cell>> = HashMap::default();
        for unit in self.own().filter(|unit| Self::direct_combat(unit)) {
            own_starts_by_profile
                .entry((unit.stats.movement_type, unit.stats.max_movement.max(1)))
                .or_default()
                .push(Self::cell(unit.position));
        }
        let mut own_turns = HashMap::<Cell, u32>::default();
        for ((movement_type, movement), starts) in own_starts_by_profile {
            let costs = multi_source_own_costs(
                map,
                &enemy_cells,
                &starts,
                movement_type,
                self.board.player,
                &self.board.registry,
            );
            for (cell, cost) in costs {
                let entry = own_turns.entry(cell).or_insert(u32::MAX);
                *entry = (*entry).min(cost.div_ceil(movement));
            }
        }
        let bridges = (0..map.height)
            .flat_map(|y| (0..map.width).map(move |x| (x, y)))
            .filter(|(x, y)| map.get_terrain(*x, *y) == Some(Terrain::Bridge))
            .collect::<Vec<_>>();
        let properties = self
            .board
            .properties
            .iter()
            .map(|property| Self::cell(property.position))
            .collect::<Vec<_>>();
        let at = |cell: Cell| GridPosition {
            x: cell.0,
            y: cell.1,
        };
        // `flow` またはその隣接マスだけを走査して迎撃要衝の基本条件を満たすマス集合を作る。
        let mut near_flow = HashSet::<Cell>::default();
        for &cell in &flow {
            near_flow.insert(cell);
            for neighbor in map.get_adjacent(cell.0, cell.1) {
                near_flow.insert(neighbor);
            }
        }
        let eligible = near_flow
            .into_iter()
            .filter(|cell| {
                bridges
                    .iter()
                    .any(|bridge| self.distance(*cell, at(*bridge)) <= 2)
                    || properties
                        .iter()
                        .any(|property| self.distance(*cell, at(*property)) <= 1)
            })
            .filter(|cell| {
                own_turns.get(cell).copied().unwrap_or(u32::MAX)
                    <= enemy_turns.get(cell).copied().unwrap_or(u32::MAX)
            })
            .collect();
        Some(InterceptShared {
            own_capital,
            eligible,
        })
    }

    /// 迎え撃つ要衝（前線ができる前の行き先）。`rollout.py` の `model_target` と同じ:
    /// 輸送車が行けるマスのうち、
    /// - 橋から 2 マス以内か、拠点（都市・工場・首都）の隣で、
    /// - 敵がこちらの首都へ向かう最短の道の上か、その隣にあり、
    /// - 自軍の直接攻撃部隊が敵より遅れずに着ける
    ///
    /// マスを、拠点の上を先に、自軍の首都から遠い（前の）順、輸送車から近い順に選ぶ。
    pub(super) fn intercept_site(&self, carrier: &BoardUnit, gun: &BoardUnit) -> Option<Cell> {
        let shared = self
            .intercept_shared
            .get_or_init(|| self.build_intercept_shared())
            .as_ref()?;
        let map = &self.board.map;
        let empty = HashMap::default();
        let own_capital_costs = self.terrain_cache.borrow_mut().get_or_compute(
            map,
            &self.board.registry,
            carrier.owner,
            shared.own_capital,
            carrier.stats.movement_type,
            carrier.stats.unit_type,
        );
        let from_carrier = calculate_reachable_tile_costs(
            map,
            &empty,
            Self::cell(carrier.position),
            carrier.stats.movement_type,
            u32::MAX / 2,
            u32::MAX,
            carrier.owner,
            carrier.stats.unit_type,
            &self.board.registry,
        );
        let property_terrain = |cell: Cell| {
            matches!(
                map.get_terrain(cell.0, cell.1),
                Some(Terrain::City | Terrain::Factory | Terrain::Capital)
            )
        };
        from_carrier
            .iter()
            .filter(|(cell, _)| {
                shared.eligible.contains(cell)
                    && self.passable(&gun.stats, **cell)
                    && self.in_route_band(**cell)
            })
            .max_by_key(|(cell, cost)| {
                (
                    property_terrain(**cell),
                    own_capital_costs.get(cell).copied().unwrap_or(0),
                    Reverse(**cost),
                    Reverse(**cell),
                )
            })
            .map(|(cell, _)| *cell)
    }

    /// 前線ができる前の運搬: 迎え撃つ要衝 `target` とその隣へ降ろし、降ろせなければ近づく。
    /// None は、この手番にもう動いた輸送車の判断を保留する。
    fn deliver_to_intercept(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
        target: Cell,
    ) -> Option<AiCommand> {
        let current = Self::cell(carrier.position);
        let fresh = !self.moved.contains(&carrier.entity);
        let stops = if fresh {
            self.stops(carrier)
        } else {
            vec![current]
        };
        let hp = carrier.health.unwrap_or(100).max(1);
        let gun_hp = gun.health.unwrap_or(100).max(1);
        let target_pos = GridPosition {
            x: target.0,
            y: target.1,
        };
        let safe_stops = stops
            .into_iter()
            .filter(|stop| self.threat.damage_hp(carrier, *stop) < hp)
            .collect::<Vec<_>>();
        // 要衝とその隣の、今降ろせるマス（要衝の上、拠点の上、射程の中戦車・重自走砲の順）。
        let drop = safe_stops
            .iter()
            .flat_map(|stop| {
                self.board
                    .map
                    .get_adjacent(stop.0, stop.1)
                    .into_iter()
                    .map(move |cell| (*stop, cell))
            })
            .filter(|(stop, cell)| {
                cell != stop
                    && self.distance(*cell, target_pos) <= 1
                    && (*cell == current || !self.occupancy.contains_key(cell))
                    && self.passable(&gun.stats, *cell)
                    && self.reboardable(gun, *cell)
                    && !self.on_own_facility(*cell)
                    && !self.on_bridge(*cell)
                    && !self.on_unowned_property(*cell)
                    && !self.is_city_reserved_for_repair(*cell, gun)
                    && self.threat.damage_hp(gun, *cell) < gun_hp
            })
            .max_by_key(|(stop, cell)| {
                (
                    *cell == target,
                    self.on_own_property(*cell),
                    self.heavy_in_range(gun, *cell),
                    self.emplacement_value(gun, *cell),
                    Reverse(self.threat.damage_hp(carrier, *stop)),
                    Reverse((*stop, *cell)),
                )
            });
        if let Some((stop, cell)) = drop {
            return Some(self.foot_drop(carrier, gun, target, "intercept", "drop", stop, cell));
        }
        // 砲台を積んだままなので、撃たれないマスを先に選ぶ（[`Self::laden_stop_rank`]）。
        let costs = self.travel_costs(carrier, target);
        let next = safe_stops
            .iter()
            .copied()
            .filter(|stop| *stop != target)
            .min_by_key(|stop| self.laden_stop_rank(carrier, *stop, &costs))
            .unwrap_or(current);
        if super::drop_diagnostics_enabled() {
            eprintln!(
                "FERRY-FOOT id={} gun_at={:?} plan={:?} intercept -> {} to={:?}",
                carrier.entity.id_bits(),
                current,
                target,
                if next == current { "wait" } else { "move" },
                next,
            );
        }
        if !fresh {
            return None;
        }
        Some(AiCommand::Wait {
            target_pos: GridPosition {
                x: next.0,
                y: next.1,
            },
        })
    }

    /// 置き場から先にどかせる自軍の部隊: まだ動けて、運ぶ砲台・砲台を積んだ輸送車・判断を
    /// 保留中の輸送車ではないもの。
    fn vacatable_own_on(&self, cell: Cell) -> Option<&BoardUnit> {
        self.movable_own_on(cell).filter(|unit| {
            !is_ferried_gun(&unit.stats)
                && !self.cargo_of.contains_key(&unit.entity)
                && !self.deferred.borrow().contains(&unit.entity)
        })
    }

    /// 味方がどけば、この手番に行き先から 1 マス以内へ降ろせる（止まるマス, 降ろすマス）の組。
    /// どかす味方が 1 体も要らない組は返さない（それは今降ろせる）。行き先の足元を先に選ぶ。
    fn vacate_pair(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
        target: Cell,
        vanguard: &[&BoardUnit],
    ) -> Option<(Cell, Cell)> {
        let current = Self::cell(carrier.position);
        let target_pos = GridPosition {
            x: target.0,
            y: target.1,
        };
        // どかせる味方を除いた占有で、輸送車が今手番に止まれるマス
        let relaxed = self
            .occupancy
            .iter()
            .filter(|(cell, _)| self.vacatable_own_on(**cell).is_none())
            .map(|(cell, info)| (*cell, info.clone()))
            .collect::<HashMap<_, _>>();
        let hp = carrier.health.unwrap_or(100).max(1);
        let stops = super::stops(self.board, &relaxed, carrier)
            .into_iter()
            .filter(|stop| self.threat.damage_hp(carrier, *stop) < hp)
            .collect::<Vec<_>>();
        let blocked = |cell: Cell| cell != current && self.vacatable_own_on(cell).is_some();
        stops
            .iter()
            .flat_map(|stop| {
                self.board
                    .map
                    .get_adjacent(stop.0, stop.1)
                    .into_iter()
                    .map(move |cell| (*stop, cell))
            })
            .filter(|(stop, cell)| {
                cell != stop
                    && self.distance(*cell, target_pos) <= 1
                    && (blocked(*stop) || blocked(*cell))
                    && match self.foot_site_reject(gun, *cell, current, vanguard, false) {
                        None => true,
                        Some("occupied") => blocked(*cell),
                        Some(_) => false,
                    }
            })
            .max_by_key(|(stop, cell)| {
                (
                    *cell == target,
                    self.heavy_in_range(gun, *cell),
                    self.emplacement_value(gun, *cell),
                    self.on_own_property(*cell),
                    Reverse(self.distance(*cell, target_pos)),
                    Reverse(self.threat.damage_hp(carrier, *stop)),
                    Reverse((*stop, *cell)),
                )
            })
    }

    /// 診断用: 行き先の近くに降ろせない理由を出す（`FERRY-BLOCK`）。行き先と隣のマスごとに、
    /// 降ろせない条件・立っている部隊・隣の止まれるマスの状態を並べ、味方の部隊が居なければ
    /// 降ろせたか（`cf_no_own`）も出す。
    fn diagnose_no_drop(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
        target: Cell,
        vanguard: &[&BoardUnit],
        safe_stops: &[Cell],
    ) {
        let current = Self::cell(carrier.position);
        let map = &self.board.map;
        let occupant = |cell: Cell| {
            self.board.units.iter().find(|unit| {
                unit.is_deployed()
                    && Self::cell(unit.position) == cell
                    && unit.entity != carrier.entity
            })
        };
        let describe = |unit: &BoardUnit| {
            let side = if unit.owner == self.board.player {
                if self.moved.contains(&unit.entity) {
                    "own-moved"
                } else if self.may_still_move(unit) {
                    "own-unmoved"
                } else {
                    "own-acted"
                }
            } else {
                "enemy"
            };
            format!("{side}:{:?}", unit.stats.unit_type)
        };
        // 輸送車が今手番に通れるマス（味方は通り抜けられる）
        let reach = calculate_reachable_tile_costs(
            map,
            self.occupancy,
            current,
            carrier.stats.movement_type,
            carrier.stats.max_movement,
            carrier.fuel.unwrap_or(carrier.stats.max_fuel),
            carrier.owner,
            carrier.stats.unit_type,
            &self.board.registry,
        );
        let mut near = vec![target];
        near.extend(map.get_adjacent(target.0, target.1));
        let mut parts = Vec::new();
        for cell in &near {
            let reason = self
                .foot_site_reject(gun, *cell, current, vanguard, false)
                .unwrap_or("ok");
            let who = occupant(*cell).map(describe).unwrap_or_default();
            let stops = map
                .get_adjacent(cell.0, cell.1)
                .into_iter()
                .filter(|stop| stop != cell)
                .map(|stop| {
                    if safe_stops.contains(&stop) {
                        "S".to_string()
                    } else if let Some(unit) = occupant(stop) {
                        if reach.contains_key(&stop) {
                            format!("[{}]", describe(unit))
                        } else {
                            format!("[far {}]", describe(unit))
                        }
                    } else if reach.contains_key(&stop) {
                        "unsafe".to_string()
                    } else {
                        "far".to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(",");
            parts.push(format!("{cell:?}:{reason}{{{who}}}<{stops}>"));
        }
        // 味方の部隊が居なければ（敵だけ）、行き先の近くへ降ろせたか
        let enemy_only = self
            .occupancy
            .iter()
            .filter(|(_, info)| info.player_id != self.board.player)
            .map(|(cell, info)| (*cell, info.clone()))
            .collect::<HashMap<_, _>>();
        let hp = carrier.health.unwrap_or(100).max(1);
        let stops_cf = super::stops(self.board, &enemy_only, carrier)
            .into_iter()
            .filter(|stop| self.threat.damage_hp(carrier, *stop) < hp)
            .collect::<Vec<_>>();
        let cf_no_own = near.iter().any(|cell| {
            let reason = self.foot_site_reject(gun, *cell, current, vanguard, false);
            let own_occupied = occupant(*cell).is_some_and(|unit| unit.owner == self.board.player);
            (reason.is_none() || (reason == Some("occupied") && own_occupied))
                && stops_cf
                    .iter()
                    .any(|stop| stop != cell && map.get_adjacent(stop.0, stop.1).contains(cell))
        });
        eprintln!(
            "FERRY-BLOCK id={} gun_at={:?} plan={:?} final={} cf_no_own={} near={}",
            carrier.entity.id_bits(),
            current,
            target,
            self.final_pass,
            cf_no_own,
            parts.join(" "),
        );
    }

    /// 砲台を降ろす命令（行き先は使い終わるので消す）。
    #[allow(clippy::too_many_arguments)]
    fn foot_drop(
        &self,
        carrier: &BoardUnit,
        gun: &BoardUnit,
        target: Cell,
        reason: &str,
        kind: &str,
        stop: Cell,
        cell: Cell,
    ) -> AiCommand {
        if super::drop_diagnostics_enabled() {
            eprintln!(
                "FERRY-FOOT id={} gun_at={:?} plan={:?} {reason} -> {kind} stop={:?} cell={:?} heavy={}",
                carrier.entity.id_bits(),
                Self::cell(carrier.position),
                target,
                stop,
                cell,
                self.heavy_in_range(gun, cell),
            );
        }
        self.foot_plans.borrow_mut().remove(&carrier.entity);
        AiCommand::Drop {
            transport_target_pos: GridPosition {
                x: stop.0,
                y: stop.1,
            },
            cargo_drop_pos: GridPosition {
                x: cell.0,
                y: cell.1,
            },
            cargo_entity: gun.entity,
        }
    }
}
