use crate::collections::HashSet;
use crate::components::*;
use crate::events::*;
use crate::resources::*;
use bevy_ecs::prelude::*;
/// 拠点の占領・修理コマンド(`CapturePropertyCommand`)を処理するシステム。
///
/// 【処理の流れ】
/// 1. ユニットが占領能力を持ち、行動済みでないことを確認します。
/// 2. ユニットの現在地と同じ座標にある拠点(`Property`)を取得します。
/// 3. すでに自軍の拠点であれば、耐久値（占領ポイント）を回復（修理）します。
/// 4. 敵軍または中立の拠点であれば、ユニットのHPに応じたアクションパワーで占領ポイントを減らします。
/// 5. 占領ポイントが0以下になった場合、拠点の所有者を自軍に変更し、`PropertyCapturedEvent` を発行します。
/// 6. ユニットの `ActionCompleted` を true に設定します。
///
/// 指定されたユニットが現在地で占領可能な拠点エンティティを返します。
pub fn get_capturable_property(world: &mut World, unit: Entity) -> Option<Entity> {
    let (unit_pos, unit_stats, unit_faction) = {
        let mut q_unit = world.query::<(&GridPosition, &UnitStats, &Faction)>();
        let Ok((u_pos, u_stats, u_faction)) = q_unit.get(world, unit) else {
            return None;
        };
        (*u_pos, u_stats.clone(), u_faction.0)
    };

    if !unit_stats.can_capture {
        return None;
    }

    let mut q_properties = world.query::<(Entity, &GridPosition, &Property)>();
    for (p_ent, p_pos, p_prop) in q_properties.iter(world) {
        if p_pos.x == unit_pos.x && p_pos.y == unit_pos.y {
            let max_points = p_prop.max_capture_points;
            // 敵軍・中立拠点、またはダメージを受けている自軍拠点であれば対象とする
            if max_points > 0
                && (p_prop.owner_id != Some(unit_faction) || p_prop.capture_points < max_points)
            {
                return Some(p_ent);
            }
        }
    }

    None
}

#[allow(clippy::too_many_arguments)]
pub fn capture_property_system(
    mut capture_events: MessageReader<CapturePropertyCommand>,
    mut captured_events: MessageWriter<PropertyCapturedEvent>,
    mut capture_progressed_events: MessageWriter<PropertyCaptureProgressedEvent>,
    mut q_units: Query<(
        Entity,
        &GridPosition,
        &Faction,
        &Health,
        &UnitStats,
        &mut ActionCompleted,
    )>,
    mut q_properties: Query<(&GridPosition, &mut Property)>,
    match_state: Res<MatchState>,
    players: Res<Players>,
    _map: Res<Map>,
    mut commands: Commands,
) {
    if match_state.game_over.is_some() || match_state.current_phase != Phase::Main {
        return;
    }
    let active_player_id = players.0[match_state.active_player_index.0].id;

    for event in capture_events.read() {
        let Ok((unit_entity, pos, faction, hp, stats, mut action)) =
            q_units.get_mut(event.unit_entity)
        else {
            continue;
        };

        if faction.0 != active_player_id || action.0 || hp.is_destroyed() || !stats.can_capture {
            continue;
        }

        let action_power = hp.get_display_hp() * 10;
        let pos = *pos;
        let mut captured = false;
        let mut new_owner = None;

        // ユニットと同じ位置にある拠点を探す
        for (prop_pos, mut prop) in q_properties.iter_mut() {
            if prop_pos.x == pos.x && prop_pos.y == pos.y {
                let max_points = prop.max_capture_points;
                if max_points == 0 {
                    continue; // 占領不可能な拠点
                }

                if prop.owner_id == Some(active_player_id) {
                    // 自軍拠点の場合は修理
                    prop.capture_points =
                        std::cmp::min(prop.capture_points + action_power, max_points);
                } else {
                    // 敵軍・中立拠点の場合は占領を進行し、実行ユニット付きの結果を通知する
                    let previous_capture_points = prop.capture_points;
                    let remaining_capture_points;
                    if prop.capture_points <= action_power {
                        // 占領完了
                        prop.owner_id = Some(active_player_id);
                        prop.capture_points = max_points;
                        remaining_capture_points = 0;
                        captured = true;
                        new_owner = Some(active_player_id);
                    } else {
                        // 耐久値を減らす
                        prop.capture_points -= action_power;
                        remaining_capture_points = prop.capture_points;
                    }
                    capture_progressed_events.write(PropertyCaptureProgressedEvent {
                        unit: unit_entity,
                        x: pos.x,
                        y: pos.y,
                        previous_capture_points,
                        remaining_capture_points,
                        completed: captured,
                    });
                }
                action.0 = true;
                break;
            }
        }

        if captured {
            captured_events.write(PropertyCapturedEvent {
                x: pos.x,
                y: pos.y,
                new_owner,
            });
        }
        // アクション確定時に移動履歴を削除
        commands.remove_resource::<PendingMove>();
    }
}

/// 勝敗判定システム。ターン終了時または拠点が占領された後に呼ばれるべきです。
#[allow(clippy::too_many_arguments)]
pub fn victory_check_system(
    mut match_state: ResMut<MatchState>,
    players: Res<Players>,
    mut game_over_events: MessageWriter<GameOverEvent>,
    mut property_captured_events: MessageReader<PropertyCapturedEvent>,
    mut unit_destroyed_events: MessageReader<UnitDestroyedEvent>,
    mut phase_changed_events: MessageReader<GamePhaseChangedEvent>,
    q_properties: Query<&Property>,
    q_units: Query<(&Faction, &Health)>,
) {
    if match_state.game_over.is_some() {
        return;
    }

    // 関連イベントが発生していない場合は早期リターン
    if property_captured_events.is_empty()
        && unit_destroyed_events.is_empty()
        && phase_changed_events.is_empty()
    {
        return;
    }
    // Read events to clear them (actually is_empty is enough, but we should clear readers in some cases)
    // Here we just consume them.
    property_captured_events.clear();
    unit_destroyed_events.clear();
    phase_changed_events.clear();

    // 首都を所有しているプレイヤーを収集 (O(M))
    let mut players_with_capitals = HashSet::default();
    for prop in q_properties.iter() {
        if let (Terrain::Capital, Some(owner_id)) = (prop.terrain, prop.owner_id) {
            players_with_capitals.insert(owner_id);
        }
    }

    // 生存しているユニットを所有しているプレイヤーを収集 (O(N))
    let mut players_with_units = HashSet::default();
    for (u_fac, u_hp) in q_units.iter() {
        if !u_hp.is_destroyed() {
            players_with_units.insert(u_fac.0);
        }
    }

    // 各プレイヤーが生存条件（首都を所有、かつ全滅していない）を満たしているか確認 (O(P))
    let mut alive_players = Vec::new();
    for player in &players.0 {
        let has_capital = players_with_capitals.contains(&player.id);
        let has_units = players_with_units.contains(&player.id);

        // ターン2以降でユニットが1つもない場合は全滅とみなす
        let is_annihilated = match_state.current_turn_number.0 > 1 && !has_units;
        if has_capital && !is_annihilated {
            alive_players.push(player.id);
        }
    }

    // 生存しているプレイヤーが1人の場合は勝利
    if alive_players.len() == 1 {
        let condition = GameOverCondition::Winner(alive_players[0]);
        game_over_events.write(GameOverEvent {
            condition: condition.clone(),
        });
        match_state.game_over = Some(condition);
    } else if alive_players.is_empty() {
        // 全員全滅した場合は引き分け
        let condition = GameOverCondition::Draw;
        game_over_events.write(GameOverEvent {
            condition: condition.clone(),
        });
        match_state.game_over = Some(condition);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_capture_property_system() {
        let mut world = World::new();

        let ms = MatchState {
            current_phase: Phase::Main,
            ..Default::default()
        };
        world.insert_resource(ms);
        world.insert_resource(Players(vec![
            Player::new(1, "P1".to_string()),
            Player::new(2, "P2".to_string()),
        ]));

        world.insert_resource(Map::new(5, 5, Terrain::Plains, GridTopology::Square));
        world.insert_resource(Messages::<CapturePropertyCommand>::default());
        world.insert_resource(Messages::<PropertyCapturedEvent>::default());
        world.insert_resource(Messages::<PropertyCaptureProgressedEvent>::default());

        let unit_entity = world
            .spawn((
                GridPosition { x: 2, y: 2 },
                Faction(PlayerId(1)),
                Health {
                    current: 100,
                    max: 100,
                },
                UnitStats {
                    can_capture: true,
                    ..UnitStats::mock()
                },
                ActionCompleted(false),
            ))
            .id();

        world.spawn((
            GridPosition { x: 2, y: 2 },
            Property {
                terrain: Terrain::City,
                owner_id: None,
                capture_points: 200,
                max_capture_points: 200,
            },
        ));

        // Add dummy capitals so players aren't instantly defeated upon capture
        world.spawn((
            GridPosition { x: 0, y: 0 },
            Property {
                terrain: Terrain::Capital,
                owner_id: Some(PlayerId(1)),
                capture_points: 200,
                max_capture_points: 200,
            },
        ));
        world.spawn((
            GridPosition { x: 4, y: 4 },
            Property {
                terrain: Terrain::Capital,
                owner_id: Some(PlayerId(2)),
                capture_points: 200,
                max_capture_points: 200,
            },
        ));
        world.spawn((
            GridPosition { x: 4, y: 4 },
            Faction(PlayerId(2)),
            Health {
                current: 100,
                max: 100,
            },
        )); // dummy unit for P2

        world.write_message(CapturePropertyCommand { unit_entity });

        let mut schedule = Schedule::default();
        schedule.add_systems(capture_property_system);
        schedule.run(&mut world);

        // Action power is 10 * 10 = 100
        let mut query = world.query::<&Property>();
        let mut iter = query.iter(&world);
        let prop = iter.find(|p| p.terrain == Terrain::City).unwrap();

        assert_eq!(prop.capture_points, 100);
        assert_eq!(prop.owner_id, None);

        let action = world.get::<ActionCompleted>(unit_entity).unwrap();
        assert!(action.0); // Used action

        // Reset action and capture again
        world.get_mut::<ActionCompleted>(unit_entity).unwrap().0 = false;
        world.write_message(CapturePropertyCommand { unit_entity });
        schedule.run(&mut world);

        let mut iter = query.iter(&world);
        let prop = iter.find(|p| p.terrain == Terrain::City).unwrap();

        assert_eq!(prop.capture_points, 200); // Reset after capture
        assert_eq!(prop.owner_id, Some(PlayerId(1)));

        let events = world.resource::<Messages<PropertyCapturedEvent>>();
        let mut cursor = events.get_cursor();
        let evs: Vec<_> = cursor.read(events).collect();
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0].x, 2);
        assert_eq!(evs[0].new_owner, Some(PlayerId(1)));
    }

    #[test]
    fn test_victory_check_winner() {
        let mut world = World::new();
        world.init_resource::<Messages<PropertyCapturedEvent>>();
        world.init_resource::<Messages<UnitDestroyedEvent>>();
        world.init_resource::<Messages<GamePhaseChangedEvent>>();
        world.init_resource::<Messages<GameOverEvent>>();

        let ms = MatchState {
            current_turn_number: TurnNumber(2),
            ..Default::default()
        };
        world.insert_resource(ms);
        world.insert_resource(Players(vec![
            Player::new(1, "P1".to_string()),
            Player::new(2, "P2".to_string()),
        ]));

        world.spawn((
            GridPosition { x: 0, y: 0 },
            Property {
                terrain: Terrain::Capital,
                owner_id: Some(PlayerId(1)),
                capture_points: 200,
                max_capture_points: 200,
            },
        ));
        world.spawn((
            GridPosition { x: 1, y: 1 },
            Faction(PlayerId(1)),
            Health {
                current: 100,
                max: 100,
            },
        ));

        // P2 has no capital and no units -> gets eliminated
        // Trigger manually by sending an event
        world.write_message(GamePhaseChangedEvent {
            active_player: PlayerId(1),
            new_phase: Phase::Main,
        });

        let mut schedule = Schedule::default();
        schedule.add_systems(victory_check_system);
        schedule.run(&mut world);

        let ms = world.resource::<MatchState>();
        assert_eq!(ms.game_over, Some(GameOverCondition::Winner(PlayerId(1))));
    }

    #[test]
    fn test_victory_check_draw() {
        let mut world = World::new();
        world.init_resource::<Messages<PropertyCapturedEvent>>();
        world.init_resource::<Messages<UnitDestroyedEvent>>();
        world.init_resource::<Messages<GamePhaseChangedEvent>>();
        world.init_resource::<Messages<GameOverEvent>>();

        let ms = MatchState {
            current_turn_number: TurnNumber(2),
            ..Default::default()
        };
        world.insert_resource(ms);
        world.insert_resource(Players(vec![
            Player::new(1, "P1".to_string()),
            Player::new(2, "P2".to_string()),
        ]));

        // No players have units or capitals, they all get eliminated -> Draw
        world.write_message(GamePhaseChangedEvent {
            active_player: PlayerId(1),
            new_phase: Phase::Main,
        });

        let mut schedule = Schedule::default();
        schedule.add_systems(victory_check_system);
        schedule.run(&mut world);

        let ms = world.resource::<MatchState>();
        assert_eq!(ms.game_over, Some(GameOverCondition::Draw));
    }

    #[test]
    fn test_victory_check_turn1_exception() {
        let mut world = World::new();
        world.init_resource::<Messages<PropertyCapturedEvent>>();
        world.init_resource::<Messages<UnitDestroyedEvent>>();
        world.init_resource::<Messages<GamePhaseChangedEvent>>();
        world.init_resource::<Messages<GameOverEvent>>();

        let ms = MatchState {
            current_turn_number: TurnNumber(1), // Turn 1!
            ..Default::default()
        };
        world.insert_resource(ms);
        world.insert_resource(Players(vec![
            Player::new(1, "P1".to_string()),
            Player::new(2, "P2".to_string()),
        ]));

        world.spawn((
            GridPosition { x: 0, y: 0 },
            Property {
                terrain: Terrain::Capital,
                owner_id: Some(PlayerId(1)),
                capture_points: 200,
                max_capture_points: 200,
            },
        ));
        world.spawn((
            GridPosition { x: 1, y: 1 },
            Property {
                terrain: Terrain::Capital,
                owner_id: Some(PlayerId(2)),
                capture_points: 200,
                max_capture_points: 200,
            },
        ));
        // No units for either player, but since it's turn 1 they shouldn't be annihilated yet!
        world.write_message(GamePhaseChangedEvent {
            active_player: PlayerId(1),
            new_phase: Phase::Main,
        });

        let mut schedule = Schedule::default();
        schedule.add_systems(victory_check_system);
        schedule.run(&mut world);

        let ms = world.resource::<MatchState>();
        assert_eq!(ms.game_over, None); // Game should not be over yet
    }

    #[test]
    fn test_friendly_property_repair() {
        let mut world = World::new();

        let ms = MatchState {
            current_phase: Phase::Main,
            ..Default::default()
        };
        world.insert_resource(ms);
        world.insert_resource(Players(vec![Player::new(1, "P1".to_string())]));

        world.insert_resource(Map::new(5, 5, Terrain::Plains, GridTopology::Square));
        world.init_resource::<Messages<CapturePropertyCommand>>();
        world.init_resource::<Messages<PropertyCapturedEvent>>();
        world.init_resource::<Messages<PropertyCaptureProgressedEvent>>();

        let unit_entity = world
            .spawn((
                GridPosition { x: 2, y: 2 },
                Faction(PlayerId(1)),
                Health {
                    current: 100,
                    max: 100,
                },
                UnitStats {
                    can_capture: true,
                    ..UnitStats::mock()
                },
                ActionCompleted(false),
            ))
            .id();

        world.spawn((
            GridPosition { x: 2, y: 2 },
            Property {
                terrain: Terrain::City,
                owner_id: Some(PlayerId(1)), // Friendly!
                capture_points: 100,         // Damaged!
                max_capture_points: 200,
            },
        ));

        world.write_message(CapturePropertyCommand { unit_entity });

        let mut schedule = Schedule::default();
        schedule.add_systems(capture_property_system);
        schedule.run(&mut world);

        let mut query = world.query::<&Property>();
        let mut iter = query.iter(&world);
        let prop = iter.find(|p| p.terrain == Terrain::City).unwrap();

        // 10*10 = 100 + original 100 = 200
        assert_eq!(prop.capture_points, 200);
        assert_eq!(prop.owner_id, Some(PlayerId(1)));

        let action = world.get::<ActionCompleted>(unit_entity).unwrap();
        assert!(action.0); // Used action
    }
}
