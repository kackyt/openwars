//! 撃ち合いだけで決着する盤面の判定と、その地形の事実。
//!
//! 両軍の首都がどの地上部隊の陸路でもつながらず、港も空港も無い盤面では、部隊を対岸へ運ぶ
//! 手段が無い。敵の首都は占領できないので、勝つには対岸の敵を間接攻撃で全滅させるしかない。
//! マップの名前ではなく、この構造だけで判定する。

use crate::components::{GridPosition, PlayerId};
use crate::resources::master_data::{MasterDataRegistry, supply_types};
use crate::resources::{Map, MovementType, TERRAIN_MAP, Terrain};
use crate::systems::movement::terrain_valid_movement_cost_table;
use std::collections::{BTreeSet, VecDeque};

/// 盤面のセル座標。
pub(super) type Cell = (usize, usize);

/// 地上部隊の移動タイプ。
const GROUND_MOVEMENTS: [MovementType; 4] = [
    MovementType::Infantry,
    MovementType::Tank,
    MovementType::ArmoredCar,
    MovementType::Artillery,
];

/// 撃ち合いの盤面の地形。
#[derive(Debug, Clone)]
pub(super) struct DuelField {
    /// 自軍の首都と陸続きのセル。
    pub(super) own_land: BTreeSet<Cell>,
}

impl DuelField {
    /// 撃ち合いだけで決着する盤面なら、その地形を求める。`capitals` は首都の所有者と位置。
    ///
    /// 手番の1手ごとに全マップで呼ばれるので、地形の種類ごとの表だけを使い、盤面を写し取る前に
    /// 対象外の盤面を外す。
    pub(super) fn observe(
        map: &Map,
        registry: &MasterDataRegistry,
        capitals: &[(PlayerId, GridPosition)],
        player: PlayerId,
    ) -> Option<Self> {
        if !builds_only_ground_units(map, registry) {
            return None;
        }
        let of = |mine: bool| {
            capitals
                .iter()
                .filter(move |(owner, _)| (*owner == player) == mine)
                .map(|(_, position)| (position.x, position.y))
        };
        let own_land = ground_connected(map, registry, of(true));
        let mut enemy = of(false).peekable();
        if own_land.is_empty()
            || enemy.peek().is_none()
            || enemy.any(|cell| own_land.contains(&cell))
        {
            return None;
        }
        Some(Self { own_land })
    }
}

/// 港も空港も無い（地上部隊以外を作れる拠点が無い）盤面か。
fn builds_only_ground_units(map: &Map, registry: &MasterDataRegistry) -> bool {
    let mut others = [false; Terrain::COUNT];
    for (terrain, name) in TERRAIN_MAP {
        others[terrain.as_index()] = registry
            .get_landscape_by_name(name)
            .and_then(|landscape| landscape.supply_type.as_deref())
            .is_some_and(|supply| supply != supply_types::GROUND);
    }
    (0..map.height).all(|y| {
        (0..map.width).all(|x| {
            map.get_terrain(x, y)
                .is_none_or(|terrain| !others[terrain.as_index()])
        })
    })
}

/// `sources` から、いずれかの地上部隊が通れるセルだけをたどって着けるセル。
fn ground_connected(
    map: &Map,
    registry: &MasterDataRegistry,
    sources: impl Iterator<Item = Cell>,
) -> BTreeSet<Cell> {
    let tables =
        GROUND_MOVEMENTS.map(|movement| terrain_valid_movement_cost_table(registry, movement));
    let passable = |x: usize, y: usize| {
        map.get_terrain(x, y).is_some_and(|terrain| {
            tables
                .iter()
                .any(|table| table[terrain.as_index()].is_some())
        })
    };
    let mut found: BTreeSet<Cell> = sources.collect();
    let mut queue: VecDeque<Cell> = found.iter().copied().collect();
    while let Some((x, y)) = queue.pop_front() {
        for (nx, ny) in map.get_adjacent(x, y) {
            if !found.contains(&(nx, ny)) && passable(nx, ny) {
                found.insert((nx, ny));
                queue.push_back((nx, ny));
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::v4::maritime::test_support::map_from_rows;
    use crate::components::Property;
    use crate::resources::GridTopology;

    const P1: PlayerId = PlayerId(1);
    const P2: PlayerId = PlayerId(2);

    /// 左端に先攻、右端に後攻の首都がある1行の盤面。
    fn observe(row: &str) -> Option<DuelField> {
        let capital = |owner, x| (owner, GridPosition { x, y: 0 });
        DuelField::observe(
            &map_from_rows(&[row]),
            &MasterDataRegistry::load().unwrap(),
            &[capital(P1, 0), capital(P2, row.len() - 1)],
            P1,
        )
    }

    #[test]
    fn a_strait_without_ports_or_airports_is_a_duel_field() {
        let field = observe("HC~CH").expect("撃ち合いの盤面");
        assert_eq!(field.own_land, BTreeSet::from([(0, 0), (1, 0)]));
    }

    #[test]
    fn boards_where_units_can_cross_are_not_duel_fields() {
        // 陸続き・山道（歩兵が通れる）・港・空港のどれかがあれば、対岸へ攻め込める。
        for row in ["HC.CH", "HC^CH", "HP~CH", "HC~AH"] {
            assert!(observe(row).is_none(), "{row} は渡れる盤面");
        }
    }

    /// 専用の判断が効くのは map_29 だけで、ほかの組み込みマップの判断には一切関わらない。
    #[test]
    fn only_map_29_is_a_duel_field_among_the_bundled_maps() {
        let master = MasterDataRegistry::load().unwrap();
        for topology in [GridTopology::Hex, GridTopology::Square] {
            for name in master.map_names() {
                let (mut world, _) = crate::setup::initialize_world_from_master_data_with_topology(
                    &master, &name, topology,
                )
                .unwrap();
                let capitals: Vec<_> = world
                    .query::<(&GridPosition, &Property)>()
                    .iter(&world)
                    .filter(|(_, property)| property.terrain == Terrain::Capital)
                    .filter_map(|(position, property)| Some((property.owner_id?, *position)))
                    .collect();
                for player in [P1, P2] {
                    let field =
                        DuelField::observe(world.resource::<Map>(), &master, &capitals, player);
                    assert_eq!(
                        field.is_some(),
                        name == "map_29",
                        "{name} {topology:?} P{}",
                        player.0
                    );
                }
            }
        }
    }
}
