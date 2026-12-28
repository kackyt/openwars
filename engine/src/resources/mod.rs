pub mod board_entities;
pub mod grid;
pub mod master_data;
pub use grid::{AdjacentTiles, GridGeometry, GridTopology, HexGrid, SquareGrid};
pub use master_data::{AI_UNIT_CATEGORY_COUNT, AiUnitCategory, MasterDataRegistry};

use crate::components::PlayerId;
use bevy_ecs::prelude::*;

pub fn init_master_data(world: &mut World) -> Result<(), master_data::MasterDataError> {
    let registry = master_data::MasterDataRegistry::load()?;
    world.insert_resource(registry);
    Ok(())
}
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

#[derive(Resource, Debug, Clone)]
pub struct GameRng {
    pub seed: u64,
}

impl Default for GameRng {
    fn default() -> Self {
        let mut h = DefaultHasher::new();

        #[cfg(target_arch = "wasm32")]
        {
            let now = js_sys::Date::now();
            (now as u64).hash(&mut h);
        }

        #[cfg(not(target_arch = "wasm32"))]
        {
            std::time::SystemTime::now()
                .duration_since(std::time::SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .subsec_nanos()
                .hash(&mut h);
        }

        Self { seed: h.finish() }
    }
}

impl GameRng {
    pub fn new(seed: u64) -> Self {
        Self { seed }
    }
    pub fn next_bonus(&mut self) -> u32 {
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((self.seed >> 33) % 11) as u32
    }
}
use crate::collections::HashMap;
#[derive(Debug, thiserror::Error)]
pub enum DomainError {
    #[error("座標 ({x}, {y}) がマップ境界外です")]
    OutOfBounds { x: usize, y: usize },
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
pub enum UnitType {
    #[default]
    Infantry,
    Mech,
    Recon,
    Tank,
    MdTank,
    TankZ,
    Artillery,
    LightSpGun,
    HeavySpGun,
    Rockets,
    AntiAir,
    Missiles,
    Fighter,
    HeavyFighter,
    Bomber,
    Bcopters,
    TransportHelicopter,
    Battleship,
    Carrier,
    Lander,
    SupplyTruck,
}

pub(crate) const UNIT_TYPE_MAP: &[(UnitType, &str)] = &[
    (UnitType::Infantry, "軽歩兵"),
    (UnitType::Mech, "重歩兵"),
    (UnitType::Recon, "装甲車"),
    (UnitType::Tank, "軽戦車"),
    (UnitType::MdTank, "中戦車"),
    (UnitType::TankZ, "重戦車"),
    (UnitType::Artillery, "砲台"),
    (UnitType::LightSpGun, "軽自走砲"),
    (UnitType::HeavySpGun, "重自走砲"),
    (UnitType::Rockets, "ロケットランチャー"),
    (UnitType::AntiAir, "対空戦車"),
    (UnitType::Missiles, "対空ミサイル"),
    (UnitType::Fighter, "軽戦闘機"),
    (UnitType::HeavyFighter, "重戦闘機"),
    (UnitType::Bomber, "爆撃機"),
    (UnitType::Bcopters, "戦闘ヘリ"),
    (UnitType::TransportHelicopter, "輸送ヘリ"),
    (UnitType::Battleship, "戦艦"),
    (UnitType::Carrier, "空母"),
    (UnitType::Lander, "輸送船"),
    (UnitType::SupplyTruck, "補給輸送車"),
];

impl UnitType {
    pub fn as_str(&self) -> &'static str {
        UNIT_TYPE_MAP
            .iter()
            .find(|(t, _)| t == self)
            .map(|(_, s)| *s)
            .unwrap_or("不明")
    }

    pub fn from_english_str(s: &str) -> Option<Self> {
        match s.to_lowercase().as_str() {
            "infantry" => Some(UnitType::Infantry),
            "mech" | "mech_infantry" => Some(UnitType::Mech),
            "recon" | "armored_vehicle" => Some(UnitType::Recon),
            "tank" | "light_tank" => Some(UnitType::Tank),
            "mdtank" | "medium_tank" => Some(UnitType::MdTank),
            "tankz" | "heavy_tank" => Some(UnitType::TankZ),
            "artillery" => Some(UnitType::Artillery),
            "lightspgun" | "light_artillery" => Some(UnitType::LightSpGun),
            "heavyspgun" | "heavy_artillery" => Some(UnitType::HeavySpGun),
            "rockets" | "rocket" => Some(UnitType::Rockets),
            "antiair" | "anti_air_tank" => Some(UnitType::AntiAir),
            "missiles" | "anti_air_missile" => Some(UnitType::Missiles),
            "fighter" => Some(UnitType::Fighter),
            "heavyfighter" | "heavy_fighter" => Some(UnitType::HeavyFighter),
            "bomber" => Some(UnitType::Bomber),
            "bcopters" | "battle_copter" => Some(UnitType::Bcopters),
            "transporthelicopter" | "transport_copter" => Some(UnitType::TransportHelicopter),
            "battleship" => Some(UnitType::Battleship),
            "carrier" => Some(UnitType::Carrier),
            "lander" => Some(UnitType::Lander),
            "supplytruck" | "supply_truck" => Some(UnitType::SupplyTruck),
            _ => None,
        }
    }

    pub fn symbol(&self) -> &'static str {
        use UnitType::*;
        match self {
            Infantry => "i",
            Mech => "I",
            Recon => "R",
            Tank => "T",
            MdTank => "M",
            TankZ => "Z",
            Artillery => "a",
            LightSpGun => "g",
            HeavySpGun => "G",
            Rockets => "r",
            AntiAir => "A",
            Missiles => "m",
            Fighter => "F",
            HeavyFighter => "H",
            Bomber => "B",
            Bcopters => "b",
            TransportHelicopter => "h",
            Battleship => "S",
            Carrier => "C",
            Lander => "l",
            SupplyTruck => "t",
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        UNIT_TYPE_MAP
            .iter()
            .find(|(_, name)| *name == s)
            .map(|(t, _)| *t)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MovementType {
    #[default]
    Infantry,
    Tank,
    Artillery,
    ArmoredCar,
    Air,
    Ship,
}

pub(crate) const MOVEMENT_TYPE_MAP: &[(MovementType, &str)] = &[
    (MovementType::Infantry, "歩兵"),
    (MovementType::Tank, "戦車"),
    (MovementType::Artillery, "砲台"),
    (MovementType::ArmoredCar, "装甲車"),
    (MovementType::Air, "航空"),
    (MovementType::Ship, "艦船"),
];

impl MovementType {
    /// 密な配列添字の個数。
    pub const COUNT: usize = 6;

    /// 移動コスト配列などで O(1) 参照するための密な添字（0..COUNT）。
    #[inline]
    pub const fn as_index(self) -> usize {
        match self {
            MovementType::Infantry => 0,
            MovementType::Tank => 1,
            MovementType::Artillery => 2,
            MovementType::ArmoredCar => 3,
            MovementType::Air => 4,
            MovementType::Ship => 5,
        }
    }

    pub fn as_str(&self) -> &'static str {
        MOVEMENT_TYPE_MAP
            .iter()
            .find(|(t, _)| t == self)
            .map(|(_, s)| *s)
            .unwrap_or("不明")
    }
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        MOVEMENT_TYPE_MAP
            .iter()
            .find(|(_, name)| *name == s)
            .map(|(t, _)| *t)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Terrain {
    Plains,
    Road,
    River,
    Bridge,
    Mountain,
    Forest,
    Sea,
    Shoal,
    City,
    Factory,
    Airport,
    Port,
    Capital,
}

pub(crate) const TERRAIN_MAP: &[(Terrain, &str)] = &[
    (Terrain::Plains, "平地"),
    (Terrain::Road, "道路"),
    (Terrain::River, "川"),
    (Terrain::Bridge, "橋"),
    (Terrain::Mountain, "山"),
    (Terrain::Forest, "森"),
    (Terrain::Sea, "海"),
    (Terrain::Shoal, "浅瀬"),
    (Terrain::City, "都市"),
    (Terrain::Factory, "工場"),
    (Terrain::Airport, "空港"),
    (Terrain::Port, "港"),
    (Terrain::Capital, "首都"),
];

impl Terrain {
    /// 密な配列添字の個数。
    pub const COUNT: usize = 13;

    /// 移動コスト・防御力配列などで O(1) 参照するための密な添字（0..COUNT）。
    #[inline]
    pub const fn as_index(self) -> usize {
        match self {
            Terrain::Plains => 0,
            Terrain::Road => 1,
            Terrain::River => 2,
            Terrain::Bridge => 3,
            Terrain::Mountain => 4,
            Terrain::Forest => 5,
            Terrain::Sea => 6,
            Terrain::Shoal => 7,
            Terrain::City => 8,
            Terrain::Factory => 9,
            Terrain::Airport => 10,
            Terrain::Port => 11,
            Terrain::Capital => 12,
        }
    }

    pub fn as_str(&self) -> &'static str {
        TERRAIN_MAP
            .iter()
            .find(|(t, _)| t == self)
            .map(|(_, s)| *s)
            .unwrap_or("不明")
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        TERRAIN_MAP
            .iter()
            .find(|(_, name)| *name == s)
            .map(|(t, _)| *t)
    }

    pub fn symbol(&self) -> &'static str {
        match self {
            Terrain::Plains => ".",
            Terrain::Road => "=",
            Terrain::River => "~",
            Terrain::Bridge => "=",
            Terrain::Mountain => "^",
            Terrain::Forest => "\"",
            Terrain::Sea => "≈",
            Terrain::Shoal => ",",
            Terrain::City => "C",
            Terrain::Factory => "F",
            Terrain::Airport => "A",
            Terrain::Port => "P",
            Terrain::Capital => "H",
        }
    }
}

#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct Map {
    pub width: usize,
    pub height: usize,
    pub tiles: Vec<Terrain>,
    pub topology: GridTopology,
}

impl Map {
    pub fn new(
        width: usize,
        height: usize,
        default_terrain: Terrain,
        topology: GridTopology,
    ) -> Self {
        Self {
            width,
            height,
            tiles: vec![default_terrain; width * height],
            topology,
        }
    }

    pub fn get_terrain(&self, x: usize, y: usize) -> Option<Terrain> {
        if x < self.width && y < self.height {
            Some(self.tiles[y * self.width + x])
        } else {
            None
        }
    }

    pub fn set_terrain(&mut self, x: usize, y: usize, terrain: Terrain) -> Result<(), DomainError> {
        if x < self.width && y < self.height {
            self.tiles[y * self.width + x] = terrain;
            Ok(())
        } else {
            Err(DomainError::OutOfBounds { x, y })
        }
    }

    /// トポロジー（スクエア/ヘックス）に応じた隣接セルをヒープ確保なしで返す。
    #[inline]
    pub fn adjacent_tiles(&self, x: usize, y: usize) -> AdjacentTiles {
        self.topology.neighbors_array(x, y, self.width, self.height)
    }

    /// トポロジー（スクエア/ヘックス）に応じた隣接セルを返す
    pub fn get_adjacent(&self, x: usize, y: usize) -> Vec<(usize, usize)> {
        self.topology.neighbors(x, y, self.width, self.height)
    }

    /// トポロジーに応じた2点間のグリッド距離（最短ステップ数）を返す
    pub fn distance(&self, x1: usize, y1: usize, x2: usize, y2: usize) -> u32 {
        self.topology.distance((x1, y1), (x2, y2))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
    pub id: PlayerId,
    pub name: String,
    pub funds: u32,
}

impl Player {
    /// プレイヤーが保持できる資金の最大値（所持金上限）。
    /// ターン開始時に収入が入った際に100,000以上ある場合は強制的にこの値に切り詰められます。
    pub const MAX_FUNDS: u32 = 99_999;

    pub fn new(id: u32, name: String) -> Self {
        Self {
            id: PlayerId(id),
            name,
            funds: 0,
        }
    }
}

#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct Players(pub Vec<Player>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    Main,
    EndTurn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameOverCondition {
    Winner(PlayerId),
    Draw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnNumber(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayerIndex(pub usize);

#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct MatchState {
    pub current_turn_number: TurnNumber,
    pub active_player_index: PlayerIndex,
    pub current_phase: Phase,
    pub game_over: Option<GameOverCondition>,
}

/// ユニットの移動を一時的に記録し、キャンセル（Undo）を可能にするためのリソース
#[derive(Resource, Debug, Clone)]
pub struct PendingMove {
    pub unit_entity: Entity,
    pub original_pos: crate::components::GridPosition,
    pub original_fuel: crate::components::Fuel,
}

impl Default for MatchState {
    fn default() -> Self {
        Self {
            current_turn_number: TurnNumber(1),
            active_player_index: PlayerIndex(0),
            current_phase: Phase::Main,
            game_over: None,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct DamageChartInner {
    // attacker -> defender -> base damage
    table: HashMap<UnitType, HashMap<UnitType, u32>>,
    secondary_table: HashMap<UnitType, HashMap<UnitType, u32>>,
}

/// 攻撃側・防御側ごとの基礎ダメージ表。`Arc` 共有により探索中の `clone()` を O(1) に抑える。
#[derive(Resource, Debug, Clone, Default)]
pub struct DamageChart(std::sync::Arc<DamageChartInner>);

impl DamageChart {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert_damage(&mut self, attacker: UnitType, defender: UnitType, damage: u32) {
        std::sync::Arc::make_mut(&mut self.0)
            .table
            .entry(attacker)
            .or_default()
            .insert(defender, damage);
    }

    pub fn insert_secondary_damage(&mut self, attacker: UnitType, defender: UnitType, damage: u32) {
        std::sync::Arc::make_mut(&mut self.0)
            .secondary_table
            .entry(attacker)
            .or_default()
            .insert(defender, damage);
    }

    pub fn get_base_damage(&self, attacker: UnitType, defender: UnitType) -> Option<u32> {
        self.0
            .table
            .get(&attacker)
            .and_then(|row| row.get(&defender))
            .copied()
    }

    pub fn get_base_damage_secondary(&self, attacker: UnitType, defender: UnitType) -> Option<u32> {
        self.0
            .secondary_table
            .get(&attacker)
            .and_then(|row| row.get(&defender))
            .copied()
    }
}

#[derive(Resource, Debug, Clone)]
pub struct UnitRegistry(pub crate::collections::HashMap<UnitType, crate::components::UnitStats>);

impl UnitRegistry {
    pub fn get_stats(&self, unit_type: UnitType) -> Option<&crate::components::UnitStats> {
        self.0.get(&unit_type)
    }
}

#[derive(Resource, Debug, Clone, Default)]
pub struct ProductionDiagnostic {
    pub last_error: Option<String>,
    pub last_event: Option<String>,
    pub income_log: Vec<String>,
}

/// 輸送部隊から降ろした部隊の記録（AIの揚陸の評価・検証用）。
#[derive(Resource, Debug, Clone, Default)]
pub struct LandingLog {
    pub entries: Vec<LandingRecord>,
}

/// 1回の降車。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LandingRecord {
    pub turn: u32,
    pub player_id: PlayerId,
    pub unit_type: UnitType,
    pub x: usize,
    pub y: usize,
}

/// プレイヤーごとの戦闘損益（ゴールド換算）の累計。
/// ROI（戦闘効率 = 与ダメージ価値 / 被ダメージ価値）の計測に使用する。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CombatRecord {
    /// 敵ユニットに与えたダメージのゴールド換算価値 (cost × ダメージ / 最大HP)
    pub value_dealt: i64,
    /// 自軍ユニットが受けたダメージのゴールド換算価値
    pub value_received: i64,
}

#[derive(Resource, Debug, Clone, Default)]
pub struct CombatLedger {
    pub records: HashMap<crate::components::PlayerId, CombatRecord>,
}

impl CombatLedger {
    /// 攻撃1回分の損益を両陣営に記録する
    pub fn record_attack(
        &mut self,
        attacker: crate::components::PlayerId,
        defender: crate::components::PlayerId,
        dealt_value: i64,
        counter_value: i64,
    ) {
        let a = self.records.entry(attacker).or_default();
        a.value_dealt += dealt_value;
        a.value_received += counter_value;
        let d = self.records.entry(defender).or_default();
        d.value_dealt += counter_value;
        d.value_received += dealt_value;
    }
}
