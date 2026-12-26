use bevy_ecs::prelude::*;
use std::collections::BTreeMap;
use wasm_bindgen::prelude::*;

use crate::advisor::MoveRequest;
use crate::ai::{AiVersion, PlayerAiSettings, resolve_player_ai_version};
use crate::components::{
    ActionCompleted, Ammo, CargoCapacity, Faction, Fuel, GridPosition, Health, PlayerId, Property,
    UnitStats,
};
use crate::events::{
    AttackUnitCommand, CapturePropertyCommand, LoadUnitCommand, MergeUnitCommand, MoveUnitCommand,
    ProduceUnitCommand, SupplyUnitCommand, UnloadUnitCommand, WaitUnitCommand,
};
use crate::resources::master_data::MasterDataRegistry;
use crate::resources::{Map, MatchState, Phase, Players, Terrain};
use crate::session::command::GameCommand;
use crate::session::{GameSession, active_player};

/// 画面から受け取った部隊 ID を読む。壊れた値は None（`from_bits` と違い panic しない）。
fn parse_unit(id: &str) -> Option<Entity> {
    Entity::try_from_bits(id.parse().ok()?).ok()
}

#[wasm_bindgen]
pub struct WasmEngine {
    session: GameSession,
}

#[wasm_bindgen]
impl WasmEngine {
    #[wasm_bindgen(constructor)]
    pub fn new(map_name: &str, topology_str: &str) -> Result<WasmEngine, JsValue> {
        let master_data = MasterDataRegistry::load()
            .map_err(|e| JsValue::from_str(&format!("Failed to load master data: {:?}", e)))?;

        let topology = match topology_str {
            "hex" => crate::resources::GridTopology::Hex,
            _ => crate::resources::GridTopology::Square,
        };

        let session = GameSession::new(&master_data, map_name, topology, None)
            .map_err(|e| JsValue::from_str(&format!("Failed to init world: {:?}", e)))?;

        Ok(WasmEngine { session })
    }

    /// フロントエンドから選択可能な公開バージョンはV1/V3/V4/V100/V200に限定します。
    /// V2は旧セーブの読み込み互換性のためgetterでは返しますが、新規設定は拒否します。
    pub fn set_player_ai_version(
        &mut self,
        player_id: u32,
        version_str: &str,
    ) -> Result<(), JsValue> {
        let version = match version_str {
            "V1" => AiVersion::V1,
            "V3" => AiVersion::V3,
            "V4" => AiVersion::V4,
            "V100" => AiVersion::V100,
            "V200" => AiVersion::V200,
            "V2" => {
                return Err(JsValue::from_str(
                    "AI version V2 is load-only and cannot be selected",
                ));
            }
            _ => {
                return Err(JsValue::from_str(
                    "Invalid AI version. Expected 'V1', 'V3', 'V4', 'V100' or 'V200'",
                ));
            }
        };

        let player_exists = self
            .session
            .world()
            .get_resource::<Players>()
            .is_some_and(|players| players.0.iter().any(|player| player.id.0 == player_id));
        if !player_exists {
            return Err(JsValue::from_str(&format!(
                "Player {player_id} does not exist"
            )));
        }

        if !self.session.world().contains_resource::<PlayerAiSettings>() {
            self.session
                .world_mut()
                .insert_resource(PlayerAiSettings::default());
        }
        self.session
            .world_mut()
            .resource_mut::<PlayerAiSettings>()
            .set_version(PlayerId(player_id), version);
        Ok(())
    }

    /// 全プレイヤーの実効AIバージョンをプレイヤーID順のJSONオブジェクトで返します。
    pub fn get_player_ai_versions(&self) -> Result<String, JsValue> {
        let players = self
            .session
            .world()
            .get_resource::<Players>()
            .ok_or_else(|| JsValue::from_str("Players resource is missing"))?;
        let versions = players
            .0
            .iter()
            .map(|player| {
                (
                    player.id.0,
                    resolve_player_ai_version(self.session.world(), player.id),
                )
            })
            .collect::<BTreeMap<_, _>>();

        serde_json::to_string(&versions).map_err(|error| {
            JsValue::from_str(&format!("Failed to serialize AI versions: {error}"))
        })
    }

    pub fn get_turn_info(&self) -> JsValue {
        let mut turn = 1;
        let mut phase_str = "P1".to_string();
        let mut funds = 0;
        let mut active_player_index = 0;

        if let Some(match_state) = self.session.world().get_resource::<MatchState>() {
            turn = match_state.current_turn_number.0;
            active_player_index = match_state.active_player_index.0;
            phase_str = match match_state.current_phase {
                Phase::Main => format!("P{}", active_player_index + 1),
                _ => format!("{:?}", match_state.current_phase),
            };
        }

        if let Some(players) = self
            .session
            .world()
            .get_resource::<crate::resources::Players>()
        {
            if let Some(p) = players.0.get(active_player_index) {
                funds = p.funds;
            }
        }

        let json = format!(
            r#"{{"turn": {}, "phase": "{}", "funds": {}}}"#,
            turn, phase_str, funds
        );
        JsValue::from_str(&json)
    }

    pub fn get_map(&self) -> JsValue {
        if let Some(map) = self.session.world().get_resource::<Map>() {
            let width = map.width;
            let height = map.height;

            let mut rows = Vec::new();
            for y in 0..height {
                let mut row = Vec::new();
                for x in 0..width {
                    let terrain = map.get_terrain(x, y).unwrap_or(Terrain::Plains);
                    let terrain_name = format!("{:?}", terrain).to_lowercase();
                    row.push(format!("\"{}\"", terrain_name));
                }
                rows.push(format!("[{}]", row.join(",")));
            }
            let json = format!("[{}]", rows.join(",\n"));
            return JsValue::from_str(&json);
        }
        JsValue::from_str("[]")
    }

    pub fn get_units(&mut self) -> JsValue {
        struct TempUnit {
            id: u64,
            unit_type: crate::resources::UnitType,
            faction_str: &'static str,
            x: usize,
            y: usize,
            hp: u32,
            is_loaded: bool,
            is_exhausted: bool,
            has_moved: bool,
            fuel_curr: u32,
            fuel_max: u32,
            ammo: Option<Ammo>,
        }

        let mut temp_units = Vec::new();
        {
            let mut query = self.session.world_mut().query::<(
                Entity,
                &GridPosition,
                &Faction,
                &UnitStats,
                Option<&Health>,
                Option<&Fuel>,
                Option<&Ammo>,
                Option<&ActionCompleted>,
                Option<&crate::components::HasMoved>,
                Option<&crate::components::Transporting>,
                Option<&crate::components::CargoCapacity>,
            )>();

            for (
                entity,
                pos,
                faction,
                stats,
                hp_opt,
                fuel_opt,
                ammo_opt,
                action_opt,
                has_moved_opt,
                trans_opt,
                cargo_opt,
            ) in query.iter(self.session.world())
            {
                if trans_opt.is_some() {
                    continue; // 搭載されているユニットは除外
                }

                let faction_str = match faction.0.0 {
                    1 => "green", // Map P1 to green
                    2 => "blue",  // Map P2 to blue
                    _ => "unknown",
                };
                let hp = if let Some(h) = hp_opt {
                    (h.current.saturating_add(9)) / 10
                } else {
                    10
                };
                let is_loaded = cargo_opt.map_or(false, |c| !c.loaded.is_empty());

                let fuel_curr = fuel_opt.map_or(stats.max_fuel, |f| f.current);
                let fuel_max = stats.max_fuel;
                let is_exhausted = action_opt.map_or(false, |a| a.0);
                let has_moved = has_moved_opt.is_some_and(|h| h.0);
                let ammo = ammo_opt.cloned();

                temp_units.push(TempUnit {
                    id: entity.to_bits(),
                    unit_type: stats.unit_type,
                    faction_str,
                    x: pos.x,
                    y: pos.y,
                    hp,
                    is_loaded,
                    is_exhausted,
                    has_moved,
                    fuel_curr,
                    fuel_max,
                    ammo,
                });
            }
        } // Bevy query borrow ends here

        let master_data = self
            .session
            .world()
            .get_resource::<crate::resources::MasterDataRegistry>();

        let mut units = Vec::new();
        for u in temp_units {
            let mut weapons_json = Vec::new();
            if let Some(registry) = master_data {
                let unit_name_str = u.unit_type.as_str();
                if let Some(unit_rec) = registry.units.get(
                    &crate::resources::master_data::UnitName(unit_name_str.to_string()),
                ) {
                    if let Some(w1_name) = &unit_rec.weapon1 {
                        if let Some(w1_rec) = registry
                            .weapons
                            .get(&crate::resources::master_data::UnitName(w1_name.clone()))
                        {
                            let ammo_curr = u.ammo.as_ref().map_or(w1_rec.ammo, |a| a.ammo1);
                            weapons_json.push(format!(
                                r#"{{"name": "{}", "ammo": {}, "max_ammo": {}, "min_range": {}, "max_range": {}}}"#,
                                w1_name, ammo_curr, w1_rec.ammo, w1_rec.range_min, w1_rec.range_max
                            ));
                        }
                    }
                    if let Some(w2_name) = &unit_rec.weapon2 {
                        if let Some(w2_rec) = registry
                            .weapons
                            .get(&crate::resources::master_data::UnitName(w2_name.clone()))
                        {
                            let ammo_curr = u.ammo.as_ref().map_or(w2_rec.ammo, |a| a.ammo2);
                            weapons_json.push(format!(
                                r#"{{"name": "{}", "ammo": {}, "max_ammo": {}, "min_range": {}, "max_range": {}}}"#,
                                w2_name, ammo_curr, w2_rec.ammo, w2_rec.range_min, w2_rec.range_max
                            ));
                        }
                    }
                }
            }
            let weapons_str = format!("[{}]", weapons_json.join(","));
            let unit_type_str = format!("{:?}", u.unit_type).to_lowercase();

            let unit_json = format!(
                r#"{{"id": "{}", "type": "{}", "faction": "{}", "x": {}, "y": {}, "hp": {}, "is_loaded": {}, "is_exhausted": {}, "has_moved": {}, "fuel": {{"current": {}, "max": {}}}, "weapons": {}}}"#,
                u.id,
                unit_type_str,
                u.faction_str,
                u.x,
                u.y,
                u.hp,
                u.is_loaded,
                u.is_exhausted,
                u.has_moved,
                u.fuel_curr,
                u.fuel_max,
                weapons_str
            );
            units.push(unit_json);
        }

        let json = format!("[{}]", units.join(","));
        JsValue::from_str(&json)
    }

    pub fn get_properties(&mut self) -> JsValue {
        let mut properties = Vec::new();
        let mut query = self
            .session
            .world_mut()
            .query::<(&GridPosition, &crate::components::Property)>();

        for (pos, property) in query.iter(self.session.world()) {
            let owner_str = match property.owner_id {
                Some(crate::components::PlayerId(1)) => "green",
                Some(crate::components::PlayerId(2)) => "blue",
                _ => "neutral",
            };
            let terrain_str = format!("{:?}", property.terrain).to_lowercase();

            let json = format!(
                r#"{{"x": {}, "y": {}, "type": "{}", "owner": "{}", "capture_points": {}, "max_capture_points": {}}}"#,
                pos.x,
                pos.y,
                terrain_str,
                owner_str,
                property.capture_points,
                property.max_capture_points
            );
            properties.push(json);
        }

        let json = format!("[{}]", properties.join(","));
        JsValue::from_str(&json)
    }

    pub fn get_terrain_defs(&self) -> JsValue {
        if let Some(master) = self
            .session
            .world()
            .get_resource::<crate::resources::MasterDataRegistry>()
        {
            let mut defs = Vec::new();
            for &(terrain, _) in crate::resources::TERRAIN_MAP {
                let def = master.get_terrain_defense_bonus(terrain);
                let terrain_str = format!("{:?}", terrain).to_lowercase();
                defs.push(format!(r#""{}": {}"#, terrain_str, def));
            }
            let json = format!("{{{}}}", defs.join(","));
            JsValue::from_str(&json)
        } else {
            JsValue::from_str("{}")
        }
    }

    /// AIの1アクションを実行する。行動結果と、破壊されたユニットIDリストをJSONで返す。
    pub fn execute_ai_turn(&mut self) -> JsValue {
        let step = self.session.step_ai();
        let destroyed = id_array_json(&step.outcome.destroyed);
        let json = format!(r#"{{"acted": {}, "destroyed": {}}}"#, step.acted, destroyed);
        JsValue::from_str(&json)
    }

    pub fn submit_end_turn_command(&mut self) -> JsValue {
        self.submit(GameCommand::NextPhase)
    }

    pub fn check_game_over(&self) -> JsValue {
        if let Some(match_state) = self.session.world().get_resource::<MatchState>() {
            if let Some(game_over) = &match_state.game_over {
                match game_over {
                    crate::resources::GameOverCondition::Winner(player_id) => {
                        return JsValue::from_str(&format!(r#"{{"winner": {}}}"#, player_id.0));
                    }
                    crate::resources::GameOverCondition::Draw => {
                        return JsValue::from_str(r#"{"draw": true}"#);
                    }
                }
            }
        }
        JsValue::from_str("null")
    }

    pub fn get_reachable_cells(&mut self, unit_id_str: &str) -> JsValue {
        let Some(unit) = parse_unit(unit_id_str) else {
            return JsValue::from_str("[]");
        };
        let coords: Vec<_> =
            crate::systems::movement::reachable_tiles_for(self.session.world_mut(), unit)
                .into_iter()
                .map(|(x, y)| format!(r#"{{"x": {}, "y": {}}}"#, x, y))
                .collect();
        JsValue::from_str(&format!("[{}]", coords.join(",")))
    }

    /// 指定ユニットを現在のプレイヤーが操作対象として選択できるかを返します。
    pub fn is_unit_selectable(&self, unit_id_str: &str) -> bool {
        parse_unit(unit_id_str).is_some_and(|unit| {
            crate::systems::action::is_unit_selectable(self.session.world(), unit)
        })
    }

    /// 指定ユニットが新たな移動先を選択できるかを返します。
    pub fn can_unit_move(&self, unit_id_str: &str) -> bool {
        parse_unit(unit_id_str)
            .is_some_and(|unit| crate::systems::action::can_unit_move(self.session.world(), unit))
    }

    pub fn get_available_actions(
        &mut self,
        unit_id_str: &str,
        dest_x: i32,
        dest_y: i32,
    ) -> JsValue {
        let Some(unit_entity) = parse_unit(unit_id_str) else {
            return JsValue::from_str("[]");
        };

        let is_moved = crate::systems::action::is_unit_moved_at(
            self.session.world(),
            unit_entity,
            GridPosition {
                x: dest_x as usize,
                y: dest_y as usize,
            },
        );

        let actions = crate::systems::action::get_available_actions_at(
            self.session.world_mut(),
            unit_entity,
            crate::components::GridPosition {
                x: dest_x as usize,
                y: dest_y as usize,
            },
            is_moved,
        );

        let mut options = Vec::new();
        if actions.can_wait {
            options.push("\"Wait\"");
        }
        if actions.can_attack {
            options.push("\"Attack\"");
        }
        if actions.can_capture {
            options.push("\"Capture\"");
        }
        if actions.can_repair {
            options.push("\"Repair\"");
        }
        if actions.can_supply {
            options.push("\"Supply\"");
        }
        if actions.can_merge {
            options.push("\"Merge\"");
        }
        if actions.can_load {
            options.push("\"Load\"");
        }
        if actions.can_drop {
            options.push("\"Drop\"");
        }

        let json = format!("[{}]", options.join(","));
        JsValue::from_str(&json)
    }

    pub fn get_producible_units(&mut self, x: i32, y: i32) -> JsValue {
        let active_player_id =
            active_player(self.session.world()).unwrap_or(crate::components::PlayerId(0));

        let master_data_opt = self
            .session
            .world()
            .get_resource::<crate::resources::master_data::MasterDataRegistry>()
            .cloned();

        let mut producible = Vec::new();
        if let Some(master_data) = &master_data_opt {
            if crate::systems::production::can_produce_at_tile(
                self.session.world_mut(),
                active_player_id,
                x as usize,
                y as usize,
                master_data,
            )
            .is_ok()
            {
                let mut target_prop = None;
                let mut q_prop = self
                    .session
                    .world_mut()
                    .query::<(&GridPosition, &Property)>();
                for (pos, prop) in q_prop.iter(self.session.world()) {
                    if pos.x == x as usize && pos.y == y as usize {
                        target_prop = Some(prop.clone());
                        break;
                    }
                }

                if let Some(prop) = target_prop {
                    // マスターデータの定義順（unit.csvの並び順）に従って、生産可能なユニットの一覧を構築します。
                    for name in &master_data.unit_order {
                        if let Some(record) = master_data.units.get(name) {
                            if let Ok(u_type) = master_data.unit_type_for_name(&name.0) {
                                if master_data.can_produce_unit(prop.terrain.as_str(), u_type) {
                                    producible.push(format!(
                                        r#"{{"type": "{}", "name": "{}", "cost": {}}}"#,
                                        format!("{:?}", u_type).to_lowercase(),
                                        record.name.0,
                                        record.cost
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }

        let json = format!("[{}]", producible.join(","));
        JsValue::from_str(&json)
    }

    pub fn get_attackable_targets(
        &mut self,
        unit_id_str: &str,
        dest_x: i32,
        dest_y: i32,
    ) -> JsValue {
        let Some(unit_entity) = parse_unit(unit_id_str) else {
            return JsValue::from_str("[]");
        };

        let is_moved = crate::systems::action::is_unit_moved_at(
            self.session.world(),
            unit_entity,
            GridPosition {
                x: dest_x as usize,
                y: dest_y as usize,
            },
        );

        let dest_pos = GridPosition {
            x: dest_x as usize,
            y: dest_y as usize,
        };
        let targets = crate::systems::combat::get_attackable_targets_at(
            self.session.world_mut(),
            unit_entity,
            dest_pos,
            !is_moved,
        );

        let mut target_list = Vec::new();
        for target_entity in targets {
            if let Some(pos) = self.session.world().get::<GridPosition>(target_entity) {
                target_list.push(format!(
                    r#"{{"id": "{}", "x": {}, "y": {}}}"#,
                    target_entity.to_bits(),
                    pos.x,
                    pos.y
                ));
            }
        }

        let json = format!("[{}]", target_list.join(","));
        JsValue::from_str(&json)
    }

    /// 指定した移動先から補給可能な対象ユニット一覧を取得します。
    pub fn get_suppliable_targets(
        &mut self,
        unit_id_str: &str,
        dest_x: i32,
        dest_y: i32,
    ) -> JsValue {
        let Some(unit_entity) = parse_unit(unit_id_str) else {
            return JsValue::from_str("[]");
        };
        let destination = GridPosition {
            x: dest_x as usize,
            y: dest_y as usize,
        };
        let targets = crate::systems::supply::get_suppliable_targets_at(
            self.session.world_mut(),
            unit_entity,
            destination,
        );

        let target_list: Vec<_> = targets
            .into_iter()
            .filter_map(|target| {
                self.session
                    .world()
                    .get::<GridPosition>(target)
                    .map(|position| {
                        format!(
                            r#"{{"id": "{}", "x": {}, "y": {}}}"#,
                            target.to_bits(),
                            position.x,
                            position.y
                        )
                    })
            })
            .collect();
        JsValue::from_str(&format!("[{}]", target_list.join(",")))
    }

    pub fn submit_move_command(&mut self, unit_id_str: &str, x: i32, y: i32) -> JsValue {
        let Some(unit_entity) = parse_unit(unit_id_str) else {
            return JsValue::from_str("{}");
        };
        self.submit(GameCommand::Move(MoveUnitCommand {
            unit_entity,
            target_x: x as usize,
            target_y: y as usize,
        }))
    }

    pub fn submit_wait_command(&mut self, unit_id_str: &str) -> JsValue {
        let Some(unit_entity) = parse_unit(unit_id_str) else {
            return JsValue::from_str("{}");
        };
        self.submit(GameCommand::Wait(WaitUnitCommand { unit_entity }))
    }

    pub fn submit_attack_command(&mut self, unit_id_str: &str, target_id_str: &str) -> JsValue {
        let (Some(attacker_entity), Some(defender_entity)) =
            (parse_unit(unit_id_str), parse_unit(target_id_str))
        else {
            return JsValue::from_str("[]");
        };
        let outcome = self
            .session
            .submit(&[GameCommand::Attack(AttackUnitCommand {
                attacker_entity,
                defender_entity,
            })]);
        JsValue::from_str(&id_array_json(&outcome.destroyed))
    }

    /// 補給輸送車から指定ユニットへの補給コマンドを送信します。
    pub fn submit_supply_command(&mut self, supplier_id_str: &str, target_id_str: &str) -> JsValue {
        let (Some(supplier_entity), Some(target_entity)) =
            (parse_unit(supplier_id_str), parse_unit(target_id_str))
        else {
            return JsValue::from_str("{}");
        };
        self.submit(GameCommand::Supply(SupplyUnitCommand {
            supplier_entity,
            target_entity,
        }))
    }

    pub fn submit_capture_command(&mut self, unit_id_str: &str) -> JsValue {
        let Some(unit_entity) = parse_unit(unit_id_str) else {
            return JsValue::from_str("{}");
        };
        self.submit(GameCommand::Capture(CapturePropertyCommand { unit_entity }))
    }

    /// 自軍拠点の修復コマンドを送信します。
    /// 内部では `CapturePropertyCommand` を再利用し、自軍拠点の capture_points を回復させます。
    /// # Arguments
    /// * `unit_id_str` - 修復を実行するユニットのエンティティIDの文字列表現
    pub fn submit_repair_command(&mut self, unit_id_str: &str) -> JsValue {
        let Some(unit_entity) = parse_unit(unit_id_str) else {
            return JsValue::from_str(r#"{"error": "invalid unit id"}"#);
        };
        self.submit(GameCommand::Capture(CapturePropertyCommand { unit_entity }))
    }

    pub fn submit_load_command(&mut self, unit_id_str: &str, target_id_str: &str) -> JsValue {
        let (Some(unit_entity), Some(transport_entity)) =
            (parse_unit(unit_id_str), parse_unit(target_id_str))
        else {
            return JsValue::from_str("{}");
        };
        self.submit(GameCommand::Load(LoadUnitCommand {
            transport_entity,
            unit_entity,
        }))
    }

    pub fn submit_produce_command(&mut self, unit_type_str: &str, x: i32, y: i32) -> JsValue {
        let unit_type = crate::resources::UnitType::from_english_str(unit_type_str)
            .unwrap_or(crate::resources::UnitType::Infantry);
        let player_id =
            active_player(self.session.world()).unwrap_or(crate::components::PlayerId(0));
        self.submit(GameCommand::Produce(ProduceUnitCommand {
            player_id,
            unit_type,
            target_x: x as usize,
            target_y: y as usize,
        }))
    }

    /// 指定された輸送ユニットに積載されているユニットの一覧を返します。
    /// 降車メニューの選択肢を表示するために使用します。
    pub fn get_loaded_units(&mut self, transport_id_str: &str) -> JsValue {
        let Some(transport_entity) = parse_unit(transport_id_str) else {
            return JsValue::from_str("[]");
        };

        // まず積載ユニットのエンティティIDリストを取得する（借用の分離）
        let passengers: Vec<Entity> = {
            let mut q = self.session.world_mut().query::<&CargoCapacity>();
            q.get(self.session.world(), transport_entity)
                .map(|c| c.loaded.clone())
                .unwrap_or_default()
        };

        let mut result = Vec::new();
        for passenger in passengers {
            let mut q_stats = self.session.world_mut().query::<&UnitStats>();
            if let Ok(stats) = q_stats.get(self.session.world(), passenger) {
                let unit_type_str = format!("{:?}", stats.unit_type).to_lowercase();
                result.push(format!(
                    r#"{{"id": "{}", "type": "{}"}}"#,
                    passenger.to_bits(),
                    unit_type_str
                ));
            }
        }

        let json = format!("[{}]", result.join(","));
        JsValue::from_str(&json)
    }

    /// 指定された輸送ユニットから指定された積載ユニットを降車させることが可能なマス一覧を返します。
    pub fn get_droppable_tiles(&mut self, transport_id_str: &str, cargo_id_str: &str) -> JsValue {
        let (Some(transport_entity), Some(cargo_entity)) =
            (parse_unit(transport_id_str), parse_unit(cargo_id_str))
        else {
            return JsValue::from_str("[]");
        };

        let tiles = crate::systems::transport::get_droppable_tiles(
            self.session.world_mut(),
            transport_entity,
            cargo_entity,
        );

        let mut coords = Vec::new();
        for (x, y) in tiles {
            coords.push(format!(r#"{{"x": {}, "y": {}}}"#, x, y));
        }
        let json = format!("[{}]", coords.join(","));
        JsValue::from_str(&json)
    }

    /// 輸送ユニットから指定されたユニットを指定のマスへ降車させるコマンドを送信します。
    pub fn submit_unload_command(
        &mut self,
        transport_id_str: &str,
        cargo_id_str: &str,
        target_x: i32,
        target_y: i32,
    ) -> JsValue {
        let (Some(transport_entity), Some(cargo_entity)) =
            (parse_unit(transport_id_str), parse_unit(cargo_id_str))
        else {
            return JsValue::from_str("{}");
        };
        self.submit(GameCommand::Unload(UnloadUnitCommand {
            transport_entity,
            cargo_entity,
            target_x: target_x as usize,
            target_y: target_y as usize,
        }))
    }

    /// ユニット同士を合流させるコマンドを送信します。
    /// source ユニットが target ユニットに吸収される形で合流します。
    pub fn submit_merge_command(&mut self, unit_id_str: &str, target_id_str: &str) -> JsValue {
        let (Some(source_entity), Some(target_entity)) =
            (parse_unit(unit_id_str), parse_unit(target_id_str))
        else {
            return JsValue::from_str("{}");
        };
        self.submit(GameCommand::Merge(MergeUnitCommand {
            source_entity,
            target_entity,
        }))
    }

    /// セーブデータを文字列としてエクスポートします。
    pub fn export_save_data(&mut self, map_name: &str) -> Result<String, JsValue> {
        crate::serialize::export_save_data(self.session.world_mut(), map_name)
            .map_err(|e| JsValue::from_str(&format!("セーブデータの書き出しに失敗しました: {}", e)))
    }

    /// セーブデータ文字列からワールドをロードします。
    pub fn import_save_data(&mut self, save_str: &str) -> Result<(), JsValue> {
        let master_data = MasterDataRegistry::load().map_err(|e| {
            JsValue::from_str(&format!("マスターデータの読み込みに失敗しました: {:?}", e))
        })?;
        self.session = GameSession::from_save(save_str, &master_data).map_err(|e| {
            JsValue::from_str(&format!("セーブデータの読み込みに失敗しました: {}", e))
        })?;
        Ok(())
    }

    /// 手番の軍から見た盤面の分析を JSON で返す。
    pub fn advisor_analyze(&mut self) -> String {
        let (real, advisor) = self.session.advisor_mut();
        advisor.analysis_json(real)
    }

    /// V4 がこの手番に立てている、数手番先までの方針を JSON で返す。
    pub fn advisor_strategy(&mut self) -> String {
        let (real, advisor) = self.session.advisor_mut();
        advisor.strategy_json(real)
    }

    /// 上位の候補を JSON で返す。1 番目が V4 の提案。`limit` は 1〜10 に丸める。
    pub fn advisor_candidates(&mut self, limit: u32) -> String {
        let (real, advisor) = self.session.advisor_mut();
        advisor.candidates_json(real, limit as usize)
    }

    /// 手の配列（`move_id` か手そのもの、4 手まで）を比べた結果を JSON で返す。
    pub fn advisor_compare(&mut self, moves_json: &str) -> String {
        let (real, advisor) = self.session.advisor_mut();
        advisor.compare_json(real, moves_json)
    }

    /// 兵種の性能と相性を JSON で返す。`{"types": [...], "against": [...]}` を受け取る。
    pub fn advisor_units(&mut self, request_json: &str) -> String {
        crate::advisor::unit_catalog_json(self.session.world(), request_json)
    }

    /// `{"move": 手, "board_version": 版}` の手を実行し、結果を JSON で返す。
    pub fn advisor_execute(&mut self, request_json: &str) -> String {
        let outcome = MoveRequest::parse(request_json).and_then(|request| {
            self.session
                .execute_move(&request.mv, request.board_version)
        });
        self.session.advisor_mut().1.execution_json(outcome)
    }
}

impl WasmEngine {
    /// 命令を 1 つ実行し、画面向けの空の結果を返す。
    fn submit(&mut self, command: GameCommand) -> JsValue {
        self.session.submit(&[command]);
        JsValue::from_str("{}")
    }
}

/// 部隊 ID の文字列配列を JSON にする。
fn id_array_json(units: &[Entity]) -> String {
    let ids: Vec<_> = units
        .iter()
        .map(|unit| format!(r#""{}""#, unit.to_bits()))
        .collect();
    format!("[{}]", ids.join(","))
}
