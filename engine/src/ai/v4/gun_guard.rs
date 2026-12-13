//! 砲台の守り役（V4）。
//!
//! 据え付けた砲台（補給輸送車で運ぶ、自力ではほとんど動けない間接砲）は、隣のマスへ入られると
//! 直接攻撃を受け、反撃もできない。人間の対局ログでは、砲台は「重い敵（中戦車・軽戦車・重歩兵など、
//! 砲台への基礎ダメージが大きい直接攻撃の部隊）が次の手番に隣へ来られない」ように置かれ、
//! 隣に来られる敵が歩兵や装甲車（基礎ダメージ 5）だけのときは許していた。塞ぐ役は軽歩兵・装甲車・
//! 中戦車など、その手番に攻撃のない部隊だった。
//!
//! この層は、敵が次の手番に到達できる砲台の隣の空きマスを探し、自軍の部隊をそのマスへ動かす
//! （1 回の呼び出しで 1 部隊）。塞ぐ相手は砲台の居るマスで変える:
//! - 修理の効く自軍の拠点（都市・工場・首都）の上: 重い敵だけ（軽い敵の削りは次の手番の初めに直る）。
//! - それ以外のマス: 砲台に損害を与えられる全ての直接攻撃の部隊（削られた HP が戻らない）。
//!   人間の対局ログでは、敵が砲台の隣へ来られた 15 手番は全て修理の効く拠点の上だった。
use crate::ai::command::AiCommand;
use crate::collections::{HashMap, HashSet};
use crate::components::{
    ActionCompleted, Ammo, CargoCapacity, Faction, Fuel, GridPosition, HasMoved, Health, PlayerId,
    Property, Transporting, UnitStats,
};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{DamageChart, Map};
use crate::systems::combat::{get_base_damage, get_expected_damage};
use crate::systems::movement::{OccupantInfo, calculate_reachable_tiles};
use bevy_ecs::prelude::*;
use std::collections::BTreeSet;

/// 砲台への基礎ダメージがこの値以上の直接攻撃の部隊を「重い敵」とする（修理の効く拠点の上の
/// 砲台は、重い敵だけを塞ぐ）。人間の対局ログでは、拠点の上の砲台の隣へ軽歩兵・装甲車（基礎
/// ダメージ 5）が来られる手番は許し、重歩兵（35）以上が来られる手番はほとんど作らなかった。
const HEAVY_DAMAGE_TO_GUN: u32 = 30;

/// 比較用: 砲台の居るマスによらず重い敵だけを塞ぎ、弱った味方も壁に数え、守り役が倒されうるかを
/// 見ない（`OPENWARS_GUN_GUARD_BASIC=1`）。既定は使わない。
fn basic_rules() -> bool {
    std::env::var("OPENWARS_GUN_GUARD_BASIC").is_ok_and(|v| v == "1")
}

/// 守り役も戦わせるか（既定で使う。`OPENWARS_GUN_GUARD_FIGHT=0` で切る）。
///
/// 損害の価値で攻撃を選ぶと、中戦車が軽歩兵を撃つ攻撃は、反撃（乱数の平均 +5 を含む）で
/// 失う中戦車の価値が軽歩兵に与える価値を上回り、得にならない。そのため守り役は、隣に
/// 撃てる敵が居ても待機していた（map_20 で中戦車の守りの待機は1局に約13回。うち約4回は
/// 守りのマスから、約7回はほかのマスから撃てた）。人間は守り役の半分ほどがそのマスから
/// 攻撃している。守りのマスから損害を与えられる敵が居れば撃ち、ほかのマスからしか撃てない
/// 部隊は守り役にせず通常の戦術で戦わせる。
fn fight_first() -> bool {
    std::env::var("OPENWARS_GUN_GUARD_FIGHT").map_or(true, |value| value != "0")
}

/// 守り役の層を使うか（既定で使う。`OPENWARS_GUN_GUARD=0` で切る）。
pub(crate) fn gun_guard_enabled() -> bool {
    std::env::var("OPENWARS_GUN_GUARD").map_or(true, |value| value != "0")
}

/// 盤面上の 1 部隊。
struct Piece {
    entity: Entity,
    position: GridPosition,
    owner: PlayerId,
    stats: UnitStats,
    hp: u32,
    ammo: (u32, u32),
    fuel: u32,
    /// この手番にまだ動ける自軍の部隊か（敵では常に false）。
    available: bool,
}

impl Piece {
    fn cell(&self) -> (usize, usize) {
        (self.position.x, self.position.y)
    }

    fn occupant(&self) -> OccupantInfo {
        OccupantInfo {
            player_id: self.owner,
            is_transport: self.stats.max_cargo > 0,
            unit_type: self.stats.unit_type,
            loadable_types: self.stats.loadable_unit_types.clone(),
            free_slots: 0,
        }
    }

    /// 直接攻撃（隣接）ができる部隊か。
    fn is_direct(&self) -> bool {
        self.stats.min_range <= 1 && self.stats.max_range >= 1
    }
}

/// 盤面上の部隊（輸送中・撃破済みを除く）。`skip` の自軍部隊は動かせないものとして扱う。
fn pieces(world: &World, player: PlayerId, skip: &HashSet<Entity>) -> Vec<Piece> {
    let mut result = world
        .iter_entities()
        .filter_map(|entity| {
            if entity.contains::<Transporting>() {
                return None;
            }
            let stats = entity.get::<UnitStats>()?.clone();
            let hp = entity.get::<Health>()?.current;
            if hp == 0 {
                return None;
            }
            let owner = entity.get::<Faction>()?.0;
            let available = owner == player
                && !skip.contains(&entity.id())
                && !entity.get::<HasMoved>().is_some_and(|moved| moved.0)
                && !entity
                    .get::<ActionCompleted>()
                    .is_some_and(|completed| completed.0)
                && !entity
                    .get::<CargoCapacity>()
                    .is_some_and(|cargo| !cargo.loaded.is_empty());
            Some(Piece {
                entity: entity.id(),
                position: *entity.get::<GridPosition>()?,
                owner,
                ammo: entity.get::<Ammo>().map_or((0, 0), |a| (a.ammo1, a.ammo2)),
                fuel: entity
                    .get::<Fuel>()
                    .map_or(stats.max_fuel, |fuel| fuel.current),
                available,
                stats,
                hp,
            })
        })
        .collect::<Vec<_>>();
    // 同点の決着を生成順によらず盤面の位置（行・列の順）で決めるため、位置で並べる
    result.sort_unstable_by_key(|piece| (piece.position.y, piece.position.x));
    result
}

/// 部隊の到達マス（ZOC・燃料・地形・占有を考える）。
fn reach(
    map: &Map,
    registry: &MasterDataRegistry,
    occupied: &HashMap<(usize, usize), OccupantInfo>,
    piece: &Piece,
) -> BTreeSet<(usize, usize)> {
    calculate_reachable_tiles(
        map,
        occupied,
        piece.cell(),
        piece.stats.movement_type,
        piece.stats.max_movement,
        piece.fuel,
        piece.owner,
        piece.stats.unit_type,
        registry,
    )
}

/// 敵の次の手番の到達（直接攻撃の部隊ごとの止まれるマスを、必要な敵だけ遅延計算する）。
struct EnemyReach {
    reach_of: std::cell::RefCell<HashMap<Entity, BTreeSet<(usize, usize)>>>,
    occupied_map: HashMap<(usize, usize), OccupantInfo>,
    /// 到達を求めたときに置いた部隊のマス（敵が止まれないマス）。
    occupied: HashSet<(usize, usize)>,
}

impl EnemyReach {
    /// `occupied` を置いた盤面を表す遅延到達キャッシュを構築する（この時点では Dijkstra を走らせない）。
    fn new(occupied: HashMap<(usize, usize), OccupantInfo>) -> Self {
        let occupied_keys = occupied.keys().copied().collect();
        Self {
            reach_of: std::cell::RefCell::new(HashMap::default()),
            occupied_map: occupied,
            occupied: occupied_keys,
        }
    }

    fn reaches(
        &self,
        foe: &Piece,
        tile: (usize, usize),
        map: &Map,
        registry: &MasterDataRegistry,
    ) -> bool {
        // 幾何距離が移動力・残燃料の上限を超えていれば絶対に到達しない。
        if map.distance(foe.position.x, foe.position.y, tile.0, tile.1)
            > foe.stats.max_movement.min(foe.fuel)
        {
            return false;
        }
        let mut cache = self.reach_of.borrow_mut();
        let tiles = cache
            .entry(foe.entity)
            .or_insert_with(|| reach(map, registry, &self.occupied_map, foe));
        tiles.contains(&tile)
    }

    /// `target` が `cell` に立つとき、次の敵の手番に受ける損害の見積もり（HP）。全ての敵が
    /// `target` を狙う上限の見積もりで、`target` の HP で頭打ちにする。直接攻撃の部隊は `cell` の
    /// 隣へ届けば、間接攻撃の部隊は動かずに射程へ入っていれば数える。
    fn focus_damage(
        &self,
        target: &Piece,
        cell: (usize, usize),
        all: &[Piece],
        map: &Map,
        registry: &MasterDataRegistry,
        chart: &DamageChart,
    ) -> u32 {
        let neighbors = map.get_adjacent(cell.0, cell.1);
        let total: u32 = all
            .iter()
            .filter(|foe| foe.owner != target.owner)
            .map(|foe| {
                if foe.is_direct() {
                    if neighbors
                        .iter()
                        .any(|tile| self.reaches(foe, *tile, map, registry))
                    {
                        expected_damage(foe, target, cell, map, registry, chart, false)
                    } else {
                        0
                    }
                } else {
                    let distance = map.distance(foe.position.x, foe.position.y, cell.0, cell.1);
                    if (foe.stats.min_range..=foe.stats.max_range).contains(&distance) {
                        expected_damage_at(foe, target, cell, distance, map, registry, chart, false)
                    } else {
                        0
                    }
                }
            })
            .sum();
        total.min(target.hp)
    }

    /// 守り役 `guard` が `cell`（砲台の隣）に立つとき、敵がそれを倒したうえで、まだ攻撃していない
    /// `attackers`（そのマスへ来られる敵、`all` の添字）の 1 部隊がそのマスへ入れるか。
    ///
    /// 敵の 1 部隊が攻撃できるのは 1 回だけで、直接攻撃の部隊は守り役の隣の空きマスに 1 部隊ずつ
    /// しか立てない。そこで、マスへ入る 1 部隊を除いた敵が、守り役の隣の空きマスに 1 部隊ずつ
    /// 立って（損害の大きい順に割り当てる）、射程に入る間接攻撃の部隊と合わせて守り役の HP 以上の
    /// 損害を与えられるかを見る。守り役を倒せても、マスへ入る部隊が残らなければ砲台は撃たれない。
    #[allow(clippy::too_many_arguments)]
    fn breaks_guard(
        &self,
        guard: &Piece,
        cell: (usize, usize),
        attackers: &[usize],
        all: &[Piece],
        map: &Map,
        registry: &MasterDataRegistry,
        chart: &DamageChart,
    ) -> bool {
        // 守り役の隣で、敵が止まれるマス
        let open = map
            .get_adjacent(cell.0, cell.1)
            .into_iter()
            .filter(|tile| !self.occupied.contains(tile))
            .collect::<Vec<_>>();
        // 守り役を撃てる敵: (添字, 損害, 立てる隣のマス)。間接攻撃の部隊はマスを使わない
        let hitters = all
            .iter()
            .enumerate()
            .filter(|(_, foe)| foe.owner != guard.owner)
            .filter_map(|(index, foe)| {
                if foe.is_direct() {
                    let tiles = open
                        .iter()
                        .copied()
                        .filter(|tile| self.reaches(foe, *tile, map, registry))
                        .collect::<Vec<_>>();
                    let damage = expected_damage(foe, guard, cell, map, registry, chart, false);
                    (!tiles.is_empty() && damage > 0).then_some((index, damage, tiles))
                } else {
                    let distance = map.distance(foe.position.x, foe.position.y, cell.0, cell.1);
                    let damage = if (foe.stats.min_range..=foe.stats.max_range).contains(&distance)
                    {
                        expected_damage_at(foe, guard, cell, distance, map, registry, chart, false)
                    } else {
                        0
                    };
                    (damage > 0).then_some((index, damage, Vec::new()))
                }
            })
            .collect::<Vec<_>>();
        attackers.iter().any(|&spare| {
            let mut used = HashSet::default();
            let mut total = 0u32;
            let mut ordered = hitters
                .iter()
                .filter(|(index, _, _)| *index != spare)
                .collect::<Vec<_>>();
            ordered.sort_by_key(|(index, damage, _)| (std::cmp::Reverse(*damage), *index));
            for (index, damage, tiles) in ordered {
                if all[*index].is_direct() {
                    // 直接攻撃: まだ誰も立っていない隣のマスへ割り当てる
                    let Some(tile) = tiles.iter().find(|tile| !used.contains(*tile)) else {
                        continue;
                    };
                    used.insert(*tile);
                }
                total = total.saturating_add(*damage);
            }
            total >= guard.hp
        })
    }
}

/// 塞ぐべきマス。重い敵が次の手番に入って砲台を直接攻撃できる、砲台の隣のマス。
struct Threat {
    /// 守る砲台の価格（高い砲台から塞ぐ）。
    gun_cost: u32,
    tile: (usize, usize),
    /// そのマスへ来られる重い敵（`all` の添字）。
    attackers: Vec<usize>,
    /// そのマスから最も強い重い敵が撃ったときの、砲台の損失の見積もり（価格 × 失う HP / 100）。
    loss: i64,
}

/// 地形の防御ボーナス。
fn defense(map: &Map, registry: &MasterDataRegistry, (x, y): (usize, usize)) -> u32 {
    map.get_terrain(x, y)
        .map_or(0, |terrain| registry.get_terrain_defense_bonus(terrain))
}

/// 隣からの攻撃（反撃を含む）の見積もりダメージ（[`expected_damage_at`] の距離 1）。
fn expected_damage(
    attacker: &Piece,
    defender: &Piece,
    defender_cell: (usize, usize),
    map: &Map,
    registry: &MasterDataRegistry,
    chart: &DamageChart,
    is_counter: bool,
) -> u32 {
    expected_damage_at(
        attacker,
        defender,
        defender_cell,
        1,
        map,
        registry,
        chart,
        is_counter,
    )
}

/// 攻撃（反撃を含む）の見積もりダメージ。乱数（0〜10）の平均として 5 を足し、相手の HP で頭打ちにする。
/// 相手の地形防御は `defender_cell` のもの（相手がこれから立つマスでもよい）。`distance` は
/// 攻撃する距離（間接攻撃は 2 以上）。
#[allow(clippy::too_many_arguments)]
fn expected_damage_at(
    attacker: &Piece,
    defender: &Piece,
    defender_cell: (usize, usize),
    distance: u32,
    map: &Map,
    registry: &MasterDataRegistry,
    chart: &DamageChart,
    is_counter: bool,
) -> u32 {
    let damage = get_expected_damage(
        &attacker.stats,
        attacker.hp,
        attacker.ammo,
        &defender.stats,
        defense(map, registry, defender_cell),
        distance,
        registry,
        chart,
        is_counter,
    );
    if damage == 0 {
        0
    } else {
        (damage + 5).min(defender.hp)
    }
}

/// 損害の価値（価格 × 失う HP / 100）。
fn value_of(piece: &Piece, damage: u32) -> i64 {
    i64::from(piece.stats.cost) * i64::from(damage) / 100
}

/// 動かない部隊のマスと、それを置いた盤面での敵の到達。
///
/// 敵の到達は、敵と「この手番にもう動かない自軍の部隊」（行動済みの部隊と砲台）だけを置いて求める。
/// まだ動ける自軍の部隊はどこへ動くか分からないので、敵の通り道を塞ぐものとして数えない。
/// 行動済みでも、次の敵の手番に倒されうる部隊は数えない。
fn walls(
    map: &Map,
    registry: &MasterDataRegistry,
    chart: &DamageChart,
    player: PlayerId,
    all: &[Piece],
    own_guns: &[usize],
    basic: bool,
) -> (HashSet<(usize, usize)>, EnemyReach) {
    let settled = all
        .iter()
        .filter(|piece| {
            piece.owner != player
                || !piece.available
                || crate::ai::v4::artillery_ferry::is_ferried_gun(&piece.stats)
        })
        .collect::<Vec<_>>();
    // いずれかの自軍砲台から `max_movement.min(fuel) + 2` 以内に居る敵直接攻撃部隊だけを関連敵として数える
    // （範囲外の敵は `gun_threats` にも `breaks_guard` にも決して届かない）。
    let relevant_foes = all
        .iter()
        .filter(|foe| {
            foe.owner != player && foe.is_direct() && {
                let limit = foe.stats.max_movement.min(foe.fuel).saturating_add(2);
                own_guns.iter().any(|&gi| {
                    map.distance(
                        foe.position.x,
                        foe.position.y,
                        all[gi].position.x,
                        all[gi].position.y,
                    ) <= limit
                })
            }
        })
        .collect::<Vec<_>>();
    let occupancy = |pieces: &[&Piece]| {
        pieces
            .iter()
            .map(|piece| (piece.cell(), piece.occupant()))
            .collect::<HashMap<_, _>>()
    };
    // 次の敵の手番に倒されうる自軍の部隊（砲台以外）は、敵の通り道を塞ぐものとして数えない。
    // 敵は先にそれを倒してから砲台の隣へ入れる（人間の対局と比べて、V4 の砲台が重い敵に撃たれた
    // 多くは、隣の弱った味方を先に倒されてからだった）。
    let first = EnemyReach::new(occupancy(&settled));
    let fixed = occupancy(
        &settled
            .iter()
            .copied()
            .filter(|piece| {
                if piece.owner != player
                    || crate::ai::v4::artillery_ferry::is_ferried_gun(&piece.stats)
                    || basic
                {
                    return true;
                }
                // 砲台から 2 マス以内でなく、かつ関連敵の移動圏（＋1 マス余裕）外にある味方は
                // 砲台脅威および守り突破の経路判定で一切参照されないため倒されうるかの判定を省く。
                let near_gun_or_foe = own_guns.iter().any(|&gi| {
                    map.distance(
                        piece.position.x,
                        piece.position.y,
                        all[gi].position.x,
                        all[gi].position.y,
                    ) <= 2
                }) || relevant_foes.iter().any(|foe| {
                    map.distance(
                        piece.position.x,
                        piece.position.y,
                        foe.position.x,
                        foe.position.y,
                    ) <= foe.stats.max_movement.min(foe.fuel).saturating_add(1)
                });
                !near_gun_or_foe
                    || first.focus_damage(piece, piece.cell(), all, map, registry, chart) < piece.hp
            })
            .collect::<Vec<_>>(),
    );
    let fixed_cells = fixed.keys().copied().collect();
    let enemy = EnemyReach::new(fixed);
    (fixed_cells, enemy)
}

/// 守り役の候補か。砲台・補給輸送車（砲台の運搬と補給に使う）・間接攻撃の部隊は使わない。
/// 装甲車は重歩兵を積めるが、人間は空の装甲車を守り役によく使っていたので候補にする
/// （荷を積んだ部隊は `available` で外れる）。
fn may_guard(piece: &Piece, player: PlayerId) -> bool {
    piece.owner == player
        && piece.available
        && piece.is_direct()
        && !piece.stats.can_supply
        && !crate::ai::v4::artillery_ferry::is_artillery_carrier(&piece.stats)
        && !crate::ai::v4::artillery_ferry::is_ferried_gun(&piece.stats)
}

/// `tile` から隣の敵を攻撃したときの最良の手（標的と、与える損害の価値 − 受ける反撃の価値）。
/// 反撃は攻撃を受ける前の相手の HP で計算されるので、倒す攻撃にも反撃を数える。
fn best_attack_from<'a>(
    piece: &Piece,
    tile: (usize, usize),
    all: &'a [Piece],
    enemy_at: &HashMap<(usize, usize), usize>,
    map: &Map,
    registry: &MasterDataRegistry,
    chart: &DamageChart,
) -> Option<(i64, &'a Piece)> {
    map.get_adjacent(tile.0, tile.1)
        .into_iter()
        .filter_map(|cell| {
            enemy_at
                .get(&cell)
                .map(|&index| &all[index])
                .filter(|foe| foe.owner != piece.owner)
        })
        .filter_map(|foe| {
            let dealt = expected_damage(piece, foe, foe.cell(), map, registry, chart, false);
            if dealt == 0 {
                return None;
            }
            // 攻撃する部隊は tile に立つので、反撃の地形防御は tile のもの
            let counter = expected_damage(foe, piece, tile, map, registry, chart, true);
            Some((value_of(foe, dealt) - value_of(piece, counter), foe))
        })
        .max_by_key(|(value, foe)| (*value, std::cmp::Reverse((foe.position.y, foe.position.x))))
}

/// 守り役の候補 1 部隊ぶんの見積もり。
struct Candidate {
    /// `GuardView::all` の添字。
    index: usize,
    tiles: BTreeSet<(usize, usize)>,
    /// この手番に占領できる拠点へ届く（占領を優先し、守り役にしない）。
    captures: bool,
    /// この手番の最良の攻撃の価値（攻撃しないなら 0）。守ると、これを手放すことがある。
    best_attack: i64,
    /// この手番に、届くマスのどこかから損害を与えられる敵が居る（価値の損得は問わない）。
    can_strike: bool,
}

/// 守り役を 1 部隊、塞ぐマスへ動かす案。
struct GuardOption<'a> {
    /// 守る価値（防げる砲台の損失 − 自分が受ける損害 ＋ そのマスからの攻撃 − 手放す最良の攻撃）。
    gain: i64,
    piece: &'a Piece,
    command: AiCommand,
}

/// 砲台の守りを決める盤面の見積もり（部隊、動かない部隊、敵の到達、守り役の候補）。
/// 守り役の層（[`decide_gun_guard`]）が使う。
struct GuardView {
    player: PlayerId,
    all: Vec<Piece>,
    enemy_at: HashMap<(usize, usize), usize>,
    /// 修理の効く自軍の拠点（砲台が手番の初めに修理・補給を受けられるマス）。
    repair_cells: HashSet<(usize, usize)>,
    /// 動かない部隊のマス（[`walls`]）。
    fixed: HashSet<(usize, usize)>,
    enemy: EnemyReach,
    basic: bool,
    fights: bool,
    log_enabled: bool,
    candidates: Vec<Candidate>,
}

impl GuardView {
    /// `skip` の自軍部隊は動かせないものとして扱い、脅威が 1 つ以上ある盤面だけ見積もりと脅威一覧を返す。
    /// 資源（地図・マスタ・ダメージ表）が無い・砲台が無い・脅威が無いときは None。
    fn build(
        world: &World,
        player: PlayerId,
        skip: &HashSet<Entity>,
        map: &Map,
        registry: &MasterDataRegistry,
        chart: &DamageChart,
    ) -> Option<(Self, Vec<Threat>)> {
        let all = pieces(world, player, skip);
        let own_guns = all
            .iter()
            .enumerate()
            .filter(|(_, piece)| {
                piece.owner == player
                    && crate::ai::v4::artillery_ferry::is_ferried_gun(&piece.stats)
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        if own_guns.is_empty() {
            return None;
        }
        let log_enabled = crate::ai::runtime::action_log::enabled();
        if !log_enabled && !all.iter().any(|piece| may_guard(piece, player)) {
            return None;
        }
        let basic = basic_rules();
        let fights = fight_first();
        let properties = world
            .iter_entities()
            .filter_map(|entity| {
                let property = entity.get::<Property>()?;
                let position = entity.get::<GridPosition>()?;
                Some((
                    property.owner_id,
                    property.terrain,
                    (position.x, position.y),
                ))
            })
            .collect::<Vec<_>>();
        let repair_cells = properties
            .iter()
            .filter(|(owner, terrain, _)| {
                *owner == Some(player)
                    && crate::systems::can_resupply_on_terrain(
                        registry,
                        crate::resources::UnitType::Artillery,
                        *terrain,
                    )
            })
            .map(|(_, _, cell)| *cell)
            .collect::<HashSet<_>>();
        // 幾何距離だけで脅威が 0 と分かるなら、壁や到達の Dijkstra を走らせずに終了する。
        let has_geometric_threat = own_guns.iter().any(|&gi| {
            let gun = &all[gi];
            let cell = gun.cell();
            let least_damage = if basic || repair_cells.contains(&cell) {
                HEAVY_DAMAGE_TO_GUN
            } else {
                1
            };
            all.iter().any(|foe| {
                foe.owner != player
                    && foe.is_direct()
                    && get_base_damage(foe.stats.unit_type, gun.stats.unit_type, chart)
                        >= least_damage
                    && map.distance(foe.position.x, foe.position.y, cell.0, cell.1)
                        <= foe.stats.max_movement.min(foe.fuel).saturating_add(1)
            })
        });
        if !has_geometric_threat {
            return None;
        }
        let (fixed, enemy) = walls(map, registry, chart, player, &all, &own_guns, basic);
        let mut enemy_at = HashMap::default();
        for (index, piece) in all.iter().enumerate() {
            if piece.owner != player {
                enemy_at.entry(piece.cell()).or_insert(index);
            }
        }
        let mut view = Self {
            player,
            all,
            enemy_at,
            repair_cells,
            fixed,
            enemy,
            basic,
            fights,
            log_enabled,
            candidates: Vec::new(),
        };
        let threats = view.threats(&own_guns, map, registry, chart);
        if threats.is_empty() {
            return None;
        }
        // 自軍のものでない拠点（占領できるマス）
        let capturable = properties
            .iter()
            .filter(|(owner, _, _)| *owner != Some(player))
            .map(|(_, _, cell)| *cell)
            .collect::<HashSet<_>>();
        let occupied = view
            .all
            .iter()
            .map(|piece| (piece.cell(), piece.occupant()))
            .collect::<HashMap<_, _>>();
        view.candidates = view
            .all
            .iter()
            .enumerate()
            .filter(|(_, piece)| may_guard(piece, player))
            .filter(|(_, piece)| {
                let limit = piece.stats.max_movement.min(piece.fuel);
                threats.iter().any(|threat| {
                    map.distance(
                        piece.position.x,
                        piece.position.y,
                        threat.tile.0,
                        threat.tile.1,
                    ) <= limit
                })
            })
            .map(|(index, piece)| {
                // 止まれるマス: 空きマスと自分の居るマス（到達には味方の居る通り抜けるだけのマスも入る）
                let tiles = reach(map, registry, &occupied, piece)
                    .into_iter()
                    .filter(|tile| *tile == piece.cell() || !occupied.contains_key(tile))
                    .collect::<BTreeSet<_>>();
                let captures =
                    piece.stats.can_capture && tiles.iter().any(|tile| capturable.contains(tile));
                let attacks = tiles
                    .iter()
                    .filter_map(|&tile| {
                        best_attack_from(
                            piece,
                            tile,
                            &view.all,
                            &view.enemy_at,
                            map,
                            registry,
                            chart,
                        )
                    })
                    .map(|(value, _)| value)
                    .collect::<Vec<_>>();
                let best_attack = attacks.iter().copied().max().unwrap_or(0).max(0);
                Candidate {
                    index,
                    tiles,
                    captures,
                    best_attack,
                    can_strike: !attacks.is_empty(),
                }
            })
            .collect();
        Some((view, threats))
    }

    /// 砲台 `gun` が `cell` に居るとき、敵が次の手番に到達して直接攻撃できる隣の空きマス（自軍の
    /// 動ける部隊が立つマスを含む）。修理の効く自軍の拠点の上の砲台は重い敵だけを、それ以外は
    /// 損害を与えられる全ての直接攻撃の部隊を数える。
    fn gun_threats(
        &self,
        gun: &Piece,
        cell: (usize, usize),
        map: &Map,
        registry: &MasterDataRegistry,
        chart: &DamageChart,
    ) -> Vec<Threat> {
        let least_damage = if self.basic || self.repair_cells.contains(&cell) {
            HEAVY_DAMAGE_TO_GUN
        } else {
            1
        };
        map.get_adjacent(cell.0, cell.1)
            .into_iter()
            // 動かない部隊が立つマスは塞がっている
            .filter(|tile| !self.fixed.contains(tile))
            .filter_map(|tile| {
                let attackers = self
                    .all
                    .iter()
                    .enumerate()
                    .filter(|(_, foe)| {
                        foe.owner != self.player
                            && foe.is_direct()
                            && get_base_damage(foe.stats.unit_type, gun.stats.unit_type, chart)
                                >= least_damage
                            && self.enemy.reaches(foe, tile, map, registry)
                    })
                    .map(|(index, _)| index)
                    .collect::<Vec<_>>();
                let loss = attackers
                    .iter()
                    .map(|&index| {
                        let damage = expected_damage(
                            &self.all[index],
                            gun,
                            cell,
                            map,
                            registry,
                            chart,
                            false,
                        );
                        value_of(gun, damage)
                    })
                    .max()?;
                Some(Threat {
                    gun_cost: gun.stats.cost,
                    tile,
                    attackers,
                    loss,
                })
            })
            .collect()
    }

    /// 据えてある自軍の砲台の全ての塞ぐべきマス（価格の高い砲台、損失の大きいマスの順。同点は位置の順）。
    fn threats(
        &self,
        own_guns: &[usize],
        map: &Map,
        registry: &MasterDataRegistry,
        chart: &DamageChart,
    ) -> Vec<Threat> {
        let mut result = own_guns
            .iter()
            .map(|&index| &self.all[index])
            .flat_map(|gun| self.gun_threats(gun, gun.cell(), map, registry, chart))
            .collect::<Vec<_>>();
        sort_threats(&mut result);
        result
    }

    /// マス `threat.tile` を塞げる守り役の案（`used` の部隊を除く）。占領できる部隊と、敵に
    /// 倒されたあとにまだ攻撃していない敵がマスへ入れる部隊（[`EnemyReach::breaks_guard`]）は使わない。
    fn options(
        &self,
        threat: &Threat,
        used: &HashSet<Entity>,
        map: &Map,
        registry: &MasterDataRegistry,
        chart: &DamageChart,
    ) -> Vec<GuardOption<'_>> {
        let all = &self.all;
        self.candidates
            .iter()
            .filter(|candidate| {
                !candidate.captures
                    && candidate.tiles.contains(&threat.tile)
                    && !used.contains(&all[candidate.index].entity)
            })
            .filter(|candidate| {
                self.basic
                    || !self.enemy.breaks_guard(
                        &all[candidate.index],
                        threat.tile,
                        &threat.attackers,
                        all,
                        map,
                        registry,
                        chart,
                    )
            })
            .filter_map(|candidate| {
                let piece = &all[candidate.index];
                // 守り役も戦う: 守りのマスから損害を与えられる敵が居れば、価値の損得によらず撃つ。
                let from_tile = best_attack_from(
                    piece,
                    threat.tile,
                    all,
                    &self.enemy_at,
                    map,
                    registry,
                    chart,
                )
                .filter(|(value, _)| self.fights || *value > 0);
                // ほかのマスからしか撃てない部隊は守り役にせず、通常の戦術で戦わせる。
                if self.fights && candidate.can_strike && from_tile.is_none() {
                    return None;
                }
                let exposure = threat
                    .attackers
                    .iter()
                    .map(|&index| {
                        // 守り役は threat.tile に立つので、地形防御はそのマスのもの
                        let damage = expected_damage(
                            &all[index],
                            piece,
                            threat.tile,
                            map,
                            registry,
                            chart,
                            false,
                        );
                        value_of(piece, damage)
                    })
                    .max()
                    .unwrap_or(0);
                let gain = threat.loss - exposure + from_tile.map_or(0, |(value, _)| value)
                    - candidate.best_attack;
                let target_pos = GridPosition {
                    x: threat.tile.0,
                    y: threat.tile.1,
                };
                let command = match from_tile {
                    Some((_, foe)) => AiCommand::Attack {
                        target_pos,
                        target_entity: foe.entity,
                    },
                    None => AiCommand::Wait { target_pos },
                };
                Some(GuardOption {
                    gain,
                    piece,
                    command,
                })
            })
            .collect()
    }

    /// 案のうち、価値が正で最も大きいもの（同点は安い部隊、近い部隊、位置の順）。
    fn best<'a>(
        options: &'a [GuardOption<'a>],
        tile: (usize, usize),
        map: &Map,
    ) -> Option<&'a GuardOption<'a>> {
        options
            .iter()
            .filter(|option| option.gain > 0)
            .min_by_key(|option| {
                let piece = option.piece;
                (
                    std::cmp::Reverse(option.gain),
                    piece.stats.cost,
                    map.distance(piece.position.x, piece.position.y, tile.0, tile.1),
                    piece.position.y,
                    piece.position.x,
                )
            })
    }
}

/// 価格の高い砲台、損失の大きいマスから塞ぐ（同点は位置の順）。
fn sort_threats(threats: &mut [Threat]) {
    threats.sort_by(|a, b| {
        b.gun_cost
            .cmp(&a.gun_cost)
            .then(b.loss.cmp(&a.loss))
            .then((a.tile.1, a.tile.0).cmp(&(b.tile.1, b.tile.0)))
    });
}

/// 敵が次の手番に入れる砲台の隣のマス（[`GuardView::threats`]）へ、自軍の部隊を 1 つ動かす。
///
/// 人間の対局ログでは、守り役の半分ほどは、そのマスから隣の敵を攻撃していた。そこで、守り役は
/// そのマスから攻撃できれば攻撃し、できなければ待機する。この手番のほかの攻撃を手放す部隊は、
/// 防げる砲台の損失が、手放す攻撃の価値と自分が受ける損害の見積もりを上回るときだけ使う。
/// 塞げるマスがなければ None。
pub(crate) fn decide_gun_guard(
    world: &World,
    player: PlayerId,
    skip: &HashSet<Entity>,
) -> Option<(Entity, AiCommand)> {
    let map = world.get_resource::<Map>()?;
    let registry = world.get_resource::<MasterDataRegistry>()?;
    let chart = world.get_resource::<DamageChart>()?;
    let (view, threats) = GuardView::build(world, player, skip, map, registry, chart)?;
    let none_used = HashSet::default();
    for threat in &threats {
        let options = view.options(threat, &none_used, map, registry, chart);
        let Some(chosen) = GuardView::best(&options, threat.tile, map) else {
            if view.log_enabled {
                open_diag(world, &view, threat, &options, map, registry, chart);
            }
            continue;
        };
        if view.log_enabled {
            let piece = chosen.piece;
            eprintln!(
                "GUN-GUARD unit={} type={:?} from=({},{}) to=({},{}) attackers={} loss={} gain={} cmd={:?}",
                piece.entity.to_bits(),
                piece.stats.unit_type,
                piece.position.x,
                piece.position.y,
                threat.tile.0,
                threat.tile.1,
                threat.attackers.len(),
                threat.loss,
                chosen.gain,
                chosen.command,
            );
        }
        return Some((chosen.piece.entity, chosen.command.clone()));
    }
    None
}

/// 診断で出し終えた（手番, 勢力, マス）。
type ShownOpenTiles = std::cell::RefCell<HashSet<(u32, u32, (usize, usize))>>;

/// 診断: 塞げなかったマスを、手番・マスごとに 1 回だけ出す（`OPENWARS_ACTION_LOG=1` のとき）。
/// `OPENWARS_GUN_GUARD_DIAG=1` なら、そのマスへ届く候補ごとの不採用理由も出す。
fn open_diag(
    world: &World,
    view: &GuardView,
    threat: &Threat,
    options: &[GuardOption<'_>],
    map: &Map,
    registry: &MasterDataRegistry,
    chart: &DamageChart,
) {
    thread_local! {
        static SHOWN: ShownOpenTiles = std::cell::RefCell::new(HashSet::default());
    }
    let turn = world
        .get_resource::<crate::resources::MatchState>()
        .map_or(0, |state| state.current_turn_number.0);
    let reaching = view
        .candidates
        .iter()
        .filter(|candidate| candidate.tiles.contains(&threat.tile))
        .collect::<Vec<_>>();
    let capturers = reaching
        .iter()
        .filter(|candidate| candidate.captures)
        .count();
    if SHOWN.with(|shown| {
        shown
            .borrow_mut()
            .insert((turn, view.player.0, threat.tile))
    }) {
        eprintln!(
            "GUN-GUARD-OPEN turn={turn} player={} tile=({},{}) attackers={} loss={} reachers={} capturers={capturers}",
            view.player.0,
            threat.tile.0,
            threat.tile.1,
            threat.attackers.len(),
            threat.loss,
            reaching.len(),
        );
    }
    if std::env::var("OPENWARS_GUN_GUARD_DIAG").is_err() {
        return;
    }
    for candidate in reaching {
        let piece = &view.all[candidate.index];
        let broken = view.enemy.breaks_guard(
            piece,
            threat.tile,
            &threat.attackers,
            &view.all,
            map,
            registry,
            chart,
        );
        let gain = options
            .iter()
            .find(|option| option.piece.entity == piece.entity)
            .map(|option| option.gain);
        eprintln!(
            "GUN-GUARD-REJECT tile=({},{}) unit={:?} at=({},{}) hp={} broken={broken} captures={} best_attack={} gain={gain:?}",
            threat.tile.0,
            threat.tile.1,
            piece.stats.unit_type,
            piece.position.x,
            piece.position.y,
            piece.hp,
            candidate.captures,
            candidate.best_attack,
        );
    }
}

#[cfg(test)]
mod tests;
