mod app;
mod logger;
mod ui;

use app::App;
use crossterm::event::Event;
#[cfg(not(feature = "ai-debug"))]
use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use logger::BattleLogger;
#[cfg(not(feature = "ai-debug"))]
use ratatui::backend::CrosstermBackend;
use ratatui::{Terminal, backend::Backend};
use std::{error::Error, io};

fn main() -> Result<(), Box<dyn Error>> {
    #[cfg(feature = "ai-debug")]
    {
        run_ai_debug()?;
        Ok(())
    }

    #[cfg(not(feature = "ai-debug"))]
    {
        let args: Vec<String> = std::env::args().collect();
        let mut load_path = None;
        let mut battle_log_path = None;
        for i in 0..args.len() {
            if args[i] == "--load" && i + 1 < args.len() {
                load_path = Some(args[i + 1].clone());
            }
            if args[i] == "--battle-log" && i + 1 < args.len() {
                battle_log_path = Some(args[i + 1].clone());
            }
        }

        let logger = battle_log_path.map(BattleLogger::new);

        // 1. アプリケーション状態の初期化
        let mut app = App::new()?;

        if let Some(path) = load_path {
            match app.load_game_from_file(&path) {
                Ok(()) => {
                    app.ui_state.current_screen = app::CurrentScreen::InGame;
                    app.ui_state.in_game_state = app::InGameState::Normal;
                    app.ui_state.cursor_pos = (0, 0);
                    app.ui_state
                        .add_log(format!("ファイル {} から局面をロードしました。", path));
                }
                Err(e) => {
                    app.ui_state.add_log(format!("ロード失敗: {}", e));
                }
            }
        }

        // 2. ターミナルのセットアップ
        enable_raw_mode()?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
        let backend = CrosstermBackend::new(stdout);
        let mut terminal = Terminal::new(backend)?;

        // 3. メインイベント/描画ループ
        let get_event = |_timeout: std::time::Duration| -> io::Result<Option<Event>> {
            if event::poll(std::time::Duration::from_millis(50))? {
                Ok(Some(event::read()?))
            } else {
                Ok(None)
            }
        };
        let on_draw = |_terminal: &Terminal<CrosstermBackend<std::io::Stdout>>| {};

        let res = run_app(&mut terminal, &mut app, get_event, on_draw, logger.as_ref());

        // 4. ターミナルの終了処理
        disable_raw_mode()?;
        execute!(
            terminal.backend_mut(),
            LeaveAlternateScreen,
            DisableMouseCapture
        )?;
        terminal.show_cursor()?;

        res.map_err(Into::into)
    }
}

#[cfg(feature = "ai-debug")]
fn run_ai_debug() -> Result<(), Box<dyn Error>> {
    use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
    use ratatui::backend::TestBackend;
    use std::io::{self, BufRead};
    use std::sync::atomic::{AtomicBool, Ordering};

    let args: Vec<String> = std::env::args().collect();
    let mut load_path = None;
    for i in 0..args.len() {
        if args[i] == "--load" && i + 1 < args.len() {
            load_path = Some(args[i + 1].clone());
        }
    }

    let mut app = App::new()?;

    if let Some(path) = load_path {
        if let Err(e) = app.load_game_from_file(&path) {
            println!(
                "Warning: failed to load save file ({}). Starting normally.",
                e
            );
        } else {
            app.ui_state.current_screen = app::CurrentScreen::InGame;
            app.ui_state.in_game_state = app::InGameState::Normal;
            app.ui_state.cursor_pos = (0, 0);
        }
    }

    let backend = TestBackend::new(120, 30);
    let mut terminal = Terminal::new(backend)?;

    println!("--- AI TUI デバッガーが開始されました ---");
    println!(
        "コマンド: 'up', 'down', 'left', 'right', 'enter', 'esc', 'space', 'dump', 'q' (終了), または 'j' や 'T' などの単一文字。"
    );

    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    static SHOULD_DUMP: AtomicBool = AtomicBool::new(false);

    let get_event = |_timeout: std::time::Duration| -> io::Result<Option<Event>> {
        // AIによる入力待ち
        let line = lines.next();
        if let Some(Ok(line_str)) = line {
            let cmd = line_str.trim();
            if cmd == "q" || cmd == "quit" {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "AIによって終了が要求されました",
                ));
            }
            if cmd == "dump" {
                SHOULD_DUMP.store(true, Ordering::SeqCst);
                // 強制的な描画ループを発生させるダミーイベントを送信
                return Ok(Some(Event::Key(KeyEvent {
                    code: KeyCode::Null,
                    modifiers: KeyModifiers::empty(),
                    kind: KeyEventKind::Press,
                    state: KeyEventState::empty(),
                })));
            }
            let key_code = match cmd {
                "up" => Some(KeyCode::Up),
                "down" => Some(KeyCode::Down),
                "left" => Some(KeyCode::Left),
                "right" => Some(KeyCode::Right),
                "enter" => Some(KeyCode::Enter),
                "esc" => Some(KeyCode::Esc),
                "space" => Some(KeyCode::Char(' ')),
                "" => None,
                s if s.chars().count() == 1 => Some(KeyCode::Char(s.chars().next().unwrap())),
                _ => {
                    println!("Unknown command: {}", cmd);
                    None
                }
            };
            if let Some(code) = key_code {
                return Ok(Some(Event::Key(KeyEvent {
                    code,
                    modifiers: KeyModifiers::empty(),
                    kind: KeyEventKind::Press,
                    state: KeyEventState::empty(),
                })));
            }
        } else {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "EOF"));
        }
        Ok(None)
    };

    let on_draw = |term: &Terminal<TestBackend>| {
        if SHOULD_DUMP.swap(false, Ordering::SeqCst) {
            let buffer = term.backend().buffer();
            println!("=== SCREEN BUFFER DUMP ===");
            for y in 0..buffer.area.height {
                let mut line = String::with_capacity(buffer.area.width as usize);
                for x in 0..buffer.area.width {
                    line.push_str(buffer[(x, y)].symbol());
                }
                println!("{}", line.trim_end());
            }
            println!("==========================");
        }
    };

    if let Err(err) = run_app(&mut terminal, &mut app, get_event, on_draw, None) {
        println!("Error: {:?}", err);
    }
    Ok(())
}

fn run_app<B: Backend, E, D>(
    terminal: &mut Terminal<B>,
    app: &mut App,
    mut get_event: E,
    mut on_draw: D,
    logger: Option<&BattleLogger>,
) -> io::Result<()>
where
    E: FnMut(std::time::Duration) -> io::Result<Option<Event>>,
    D: FnMut(&Terminal<B>),
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    loop {
        terminal
            .draw(|f| ui::ui(f, app))
            .map_err(io::Error::other)?;
        on_draw(terminal);

        if let Some(Event::Key(key)) = get_event(std::time::Duration::from_millis(50))?
            && key.kind == crossterm::event::KeyEventKind::Press
        {
            app.handle_key(key);
        }

        if app.should_quit {
            return Ok(());
        }

        // インゲーム中であればシステムを実行
        if app.ui_state.current_screen == app::CurrentScreen::InGame {
            let mut popup_msg = None;
            if let (Some(world), Some(schedule)) = (&mut app.world, &mut app.schedule) {
                use app::{InGameState, PlayerControlType};
                use bevy_ecs::message::Messages;
                use engine::ai::execute_ai_turn;
                use engine::events::{GameOverEvent, GamePhaseChangedEvent, UnitAttackedEvent};
                use engine::resources::{GameOverCondition, MatchState, Players};

                // AIターンの自動進行
                if let InGameState::Normal = app.ui_state.in_game_state {
                    let mut active_player_opt = None;
                    if let Some(match_state) = world.get_resource::<MatchState>()
                        && let Some(players) = world.get_resource::<Players>()
                    {
                        let idx = match_state.active_player_index.0;
                        if let Some(player) = players.0.get(idx) {
                            active_player_opt = Some(player.id);
                        }
                    }

                    if let Some(active_player) = active_player_opt
                        && app.ui_state.player_controls.get(&active_player.0)
                            == Some(&PlayerControlType::Ai)
                        && execute_ai_turn(world, active_player).is_some()
                    {
                        app.ui_state.in_game_state = InGameState::WaitAiAction;
                    }
                }

                schedule.run(world);

                if let Some(l) = logger {
                    let _ = l.process_events(world);
                }

                let attacked_evs = if let Some(mut events) =
                    world.get_resource_mut::<Messages<UnitAttackedEvent>>()
                {
                    events.drain().collect::<Vec<_>>()
                } else {
                    Vec::new()
                };

                for ev in attacked_evs {
                    let a_before_disp = (ev.attacker_hp_before.saturating_add(9)) / 10;
                    let a_after_disp = (ev.attacker_hp_after.saturating_add(9)) / 10;
                    let d_before_disp = (ev.defender_hp_before.saturating_add(9)) / 10;
                    let d_after_disp = (ev.defender_hp_after.saturating_add(9)) / 10;

                    let log_text = format!(
                        "戦闘: 攻撃側 HP {}->{}, 防御側 HP {}->{}",
                        a_before_disp, a_after_disp, d_before_disp, d_after_disp
                    );
                    app.ui_state.add_log(log_text);

                    // 攻撃側・防御側の両方がAIか、または人間プレイヤーが存在しない場合はモーダルを出さない
                    let mut both_ai = false;
                    if !app.ui_state.has_human_player() {
                        both_ai = true;
                    } else {
                        let mut q_faction = world.query::<&engine::components::Faction>();
                        if let Ok(att_f) = q_faction.get(world, ev.attacker)
                            && let Ok(def_f) = q_faction.get(world, ev.defender)
                            && !app.ui_state.is_human(att_f.0.0)
                            && !app.ui_state.is_human(def_f.0.0)
                        {
                            both_ai = true;
                        }
                    }

                    if !both_ai {
                        let text = format!(
                            "戦闘結果\n攻撃側 HP: {} -> {}\n防御側 HP: {} -> {}",
                            a_before_disp, a_after_disp, d_before_disp, d_after_disp
                        );
                        popup_msg = Some(text);
                    }
                }

                let mut phase_popup = None;
                let phase_evs = if let Some(mut phase_events) =
                    world.get_resource_mut::<Messages<GamePhaseChangedEvent>>()
                {
                    phase_events.drain().collect::<Vec<_>>()
                } else {
                    Vec::new()
                };

                for ev in phase_evs {
                    if ev.new_phase == engine::resources::Phase::Main {
                        if let Some(l) = logger {
                            let _ = l.log_snapshot(world);
                        }
                        phase_popup = Some(format!(
                            "プレイヤー {} のターン\n\nSpaceキーで開始...",
                            ev.active_player.0
                        ));
                    }
                }

                if let InGameState::WaitAiAction = app.ui_state.in_game_state {
                    // 一定の遅延やイベント処理を待った後にNormalに戻す
                    // （現在のアニメーションやイベント処理機構がないため即座に戻す）
                    app.ui_state.in_game_state = InGameState::Normal;
                }

                if let Some(events) = world.get_resource::<Messages<GameOverEvent>>() {
                    let mut cursor = events.get_cursor();
                    if let Some(ev) = cursor.read(events).next() {
                        let condition = ev.condition.clone();
                        let msg = match &condition {
                            GameOverCondition::Winner(pid) => {
                                let players = world.resource::<Players>();
                                if let Some(p) = players.0.iter().find(|p| p.id == *pid) {
                                    format!("勝利：{} 勢力", p.name)
                                } else {
                                    format!("勝利：プレイヤー {:?}", pid)
                                }
                            }
                            GameOverCondition::Draw => "引き分け".to_string(),
                        };
                        app.ui_state.in_game_state = InGameState::GameOverPopup {
                            message: msg,
                            condition,
                        };
                    }
                }

                if popup_msg.is_none() {
                    popup_msg = phase_popup;
                }

                // メモリリーク対策: Bevy 0.15.2 はアップデートシステムがないと自動でイベントをクリアしない
                use engine::events::*;
                macro_rules! clear_events {
                    ($($t:ty),*) => {
                        $(
                            if let Some(mut e) = world.get_resource_mut::<Messages<$t>>() {
                                e.clear();
                            }
                        )*
                    };
                }

                clear_events!(
                    ProduceUnitCommand,
                    MoveUnitCommand,
                    AttackUnitCommand,
                    CapturePropertyCommand,
                    MergeUnitCommand,
                    SupplyUnitCommand,
                    LoadUnitCommand,
                    UnloadUnitCommand,
                    WaitUnitCommand,
                    UndoMoveCommand,
                    NextPhaseCommand,
                    GameOverEvent,
                    PropertyCapturedEvent,
                    UnitDestroyedEvent,
                    GamePhaseChangedEvent,
                    UnitMovedEvent,
                    UnitMergedEvent,
                    UnitProducedEvent,
                    UnitSuppliedEvent,
                    UnitLoadedEvent,
                    UnitUnloadedEvent,
                    UnitWaitedEvent,
                    AiActionEvaluatedEvent
                );
            }

            if let Some(msg) = popup_msg
                && !matches!(
                    app.ui_state.in_game_state,
                    app::InGameState::EventPopup { .. } | app::InGameState::GameOverPopup { .. }
                )
            {
                app.ui_state.in_game_state = app::InGameState::EventPopup { message: msg };
            }

            if let app::InGameState::WaitActionMenu { unit_entity } = &app.ui_state.in_game_state {
                app.reopen_unit_action_menu(*unit_entity);
            }
        }
    }
}
