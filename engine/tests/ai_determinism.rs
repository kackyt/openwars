//! 同一seed・同一AI版の対局が、繰り返しても同じ行動列・結果要約になることを検証する。
//!
//! 同一プロセス内での連続実行（状態持ち越し検出）と、独立プロセス2本での並列比較
//! （ahashの鍵・ASLR・ECSアーキタイプ列挙順による差異検出）の両方を通常テストに含める。
//! 長時間の30ターン再現性は `#[ignore]` のまま手動確認用として残す。

use bevy_ecs::prelude::*;
use engine::ai::ai_version::{AiVersion, PlayerAiSettings};
use engine::ai::execute_ai_turn;
use engine::components::*;
use engine::resources::master_data::MasterDataRegistry;
use engine::resources::*;

/// 1ターン内で許容するAIステップ数の上限（無限ループ検出用）
const MAX_STEPS_PER_TURN: usize = 400;
/// 同一プロセス内の状態持ち越し検出で進める手番数
const SAME_PROCESS_REPLAY_TURNS: u32 = 3;
/// 独立プロセス間の再現性検証で進める手番数
const CROSS_PROCESS_REPLAY_TURNS: u32 = 3;

/// 対戦し、行動列と終局状態（勝者・ターン・各playerの物件数とunit価値）を返す。
fn play_with_outcome(
    map_name: &str,
    seed: u64,
    p1: AiVersion,
    p2: AiVersion,
    turns: u32,
) -> (Vec<String>, String) {
    let master_data = MasterDataRegistry::load().expect("マスターデータの読み込みに失敗");
    let (mut world, mut schedule) = engine::setup::initialize_world_from_master_data_with_topology(
        &master_data,
        map_name,
        GridTopology::Hex,
    )
    .expect("ワールド初期化に失敗");
    world.insert_resource(GameRng::new(seed));
    let mut ai_settings = PlayerAiSettings::default();
    ai_settings.set_version(PlayerId(1), p1);
    ai_settings.set_version(PlayerId(2), p2);
    world.insert_resource(ai_settings);

    let mut actions = Vec::new();
    loop {
        let (turn, active, game_over) = {
            let ms = world.resource::<MatchState>();
            let players = world.resource::<Players>();
            (
                ms.current_turn_number.0,
                players.0[ms.active_player_index.0].id,
                ms.game_over.is_some(),
            )
        };
        if game_over || turn > turns {
            let over = format!("{:?}", world.resource::<MatchState>().game_over);
            let summary = outcome_summary(&mut world);
            let outcome = format!("turn={} over={over} {summary}", turn.min(turns));
            return (actions, outcome);
        }
        for step in 0.. {
            assert!(step < MAX_STEPS_PER_TURN, "T{turn} がステップ上限を超過");
            let action = execute_ai_turn(&mut world, active);
            schedule.run(&mut world);
            match action {
                Some(action) => actions.push(format!("T{turn} P{} {action}", active.0)),
                None => break,
            }
        }
    }
}

/// 各playerの所有物件数とunit価値（生産費×HP比）の要約。
fn outcome_summary(world: &mut World) -> String {
    let mut parts = Vec::new();
    for player in [PlayerId(1), PlayerId(2)] {
        let properties = world
            .query::<&Property>()
            .iter(world)
            .filter(|property| property.owner_id == Some(player))
            .count();
        let value: u32 = world
            .query::<(&Faction, &UnitStats, &Health)>()
            .iter(world)
            .filter(|(faction, _, _)| faction.0 == player)
            .map(|(_, stats, health)| stats.cost * health.current / health.max.max(1))
            .sum();
        parts.push(format!("P{}:props={properties},value={value}", player.0));
    }
    parts.join(" ")
}

/// 2局の行動列と終局状態要約を比べ、最初に分岐した手または要約差を示して失敗させる。
fn assert_replays_identically(map_name: &str, seed: u64, p1: AiVersion, p2: AiVersion, turns: u32) {
    let (first_actions, first_outcome) = play_with_outcome(map_name, seed, p1, p2, turns);
    let (second_actions, second_outcome) = play_with_outcome(map_name, seed, p1, p2, turns);
    if first_actions != second_actions {
        let index = first_actions
            .iter()
            .zip(&second_actions)
            .position(|(a, b)| a != b)
            .unwrap_or(first_actions.len().min(second_actions.len()));
        panic!(
            "{map_name} seed={seed}: 同一条件の2局目が {index} 手目で分岐\n  1局目: {}\n  2局目: {}",
            first_actions.get(index).map_or("<end>", String::as_str),
            second_actions.get(index).map_or("<end>", String::as_str),
        );
    }
    assert_eq!(
        first_outcome, second_outcome,
        "{map_name} seed={seed}: 行動列は一致したが結果要約が異なる"
    );
}

#[test]
#[ignore = "長時間のAIシミュレーション・リプレイ再現性試験"]
fn standard_map_v4_first_replays_identically() {
    assert_replays_identically("map_6", 1, AiVersion::V4, AiVersion::V200, 30);
}

#[test]
#[ignore = "長時間のAIシミュレーション・リプレイ再現性試験"]
fn standard_map_v4_second_replays_identically() {
    assert_replays_identically("map_6", 1, AiVersion::V200, AiVersion::V4, 30);
}

#[test]
#[ignore = "長時間のAIシミュレーション・リプレイ再現性試験"]
fn standard_map_25_replays_identically() {
    assert_replays_identically("map_25", 2, AiVersion::V4, AiVersion::V200, 30);
}

#[test]
fn small_map_replays_identically_in_same_process() {
    assert_replays_identically(
        "map_1",
        1,
        AiVersion::V4,
        AiVersion::V200,
        SAME_PROCESS_REPLAY_TURNS,
    );
}

/// 独立した2プロセスで同一局面を実行し、行動列ハッシュと結果要約が一致することを検証する。
#[test]
fn small_map_replays_identically_across_processes() {
    let exe = std::env::current_exe().expect("現在のテストバイナリパスを取得できること");
    let spawn_fingerprint = || {
        let mut command = std::process::Command::new(&exe);
        command
            .args([
                "--exact",
                "print_decision_fingerprints",
                "--ignored",
                "--nocapture",
            ])
            .env("OPENWARS_FINGERPRINT", "1")
            .env("OPENWARS_FINGERPRINT_MAPS", "map_1")
            .env("OPENWARS_FINGERPRINT_SEEDS", "1")
            .env("OPENWARS_FINGERPRINT_ORDER", "as-given")
            .env(
                "OPENWARS_FINGERPRINT_TURNS",
                CROSS_PROCESS_REPLAY_TURNS.to_string(),
            )
            .env_remove("OPENWARS_FINGERPRINT_AI")
            .env_remove("OPENWARS_FINGERPRINT_DUMP")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        command.spawn().expect("指紋比較用の子プロセス起動に失敗")
    };

    let first_child = spawn_fingerprint();
    let second_child = spawn_fingerprint();
    let extract_fingerprint = |label: &str, child: std::process::Child| {
        let output = child
            .wait_with_output()
            .expect("指紋比較用の子プロセス待機に失敗");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "{label} 子プロセスが失敗: status={}\nstdout:\n{stdout}\nstderr:\n{stderr}",
            output.status
        );
        let lines: Vec<String> = stdout
            .lines()
            .filter(|line| line.starts_with("FINGERPRINT "))
            .map(str::to_owned)
            .collect();
        assert_eq!(
            lines.len(),
            1,
            "{label} 子プロセスからちょうど1件の FINGERPRINT 行が出力されること: stdout=\n{stdout}"
        );
        lines.into_iter().next().unwrap()
    };

    let first = extract_fingerprint("1本目", first_child);
    let second = extract_fingerprint("2本目", second_child);
    assert_eq!(
        first, second,
        "独立プロセス間で行動列ハッシュまたは結果要約が食い違った"
    );
}

/// 対戦スイープと同じ条件の行動列指紋を出力する（`OPENWARS_FINGERPRINT=1` のときだけ実行）。
///
/// 旧新の実装で同じ指紋になれば、その条件で判断・順序・出力が一致している。
#[test]
#[ignore = "OPENWARS_FINGERPRINT環境変数指定時のみ手動実行"]
fn print_decision_fingerprints() {
    if std::env::var_os("OPENWARS_FINGERPRINT").is_none() {
        return;
    }
    use std::hash::{Hash, Hasher};
    let maps = std::env::var("OPENWARS_FINGERPRINT_MAPS")
        .unwrap_or_else(|_| "map_1,map_2,map_6,map_25".to_string());
    for map in maps.split(',') {
        let seeds: Vec<u64> = std::env::var("OPENWARS_FINGERPRINT_SEEDS")
            .map(|v| v.split(',').filter_map(|s| s.parse().ok()).collect())
            .unwrap_or_else(|_| vec![1, 2]);
        // 検査対象のAI（既定V4）。V1〜V3の旧経路を確かめるときは `OPENWARS_FINGERPRINT_AI` で選ぶ。
        let subject = match std::env::var("OPENWARS_FINGERPRINT_AI").as_deref() {
            Ok("V1") => AiVersion::V1,
            Ok("V2") => AiVersion::V2,
            Ok("V3") => AiVersion::V3,
            _ => AiVersion::V4,
        };
        let orders = match std::env::var("OPENWARS_FINGERPRINT_ORDER").as_deref() {
            Ok("swapped") => vec![(AiVersion::V200, subject)],
            Ok("as-given") => vec![(subject, AiVersion::V200)],
            _ => vec![(subject, AiVersion::V200), (AiVersion::V200, subject)],
        };
        let turns = std::env::var("OPENWARS_FINGERPRINT_TURNS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(30);
        for seed in seeds.iter().copied() {
            for (p1, p2) in orders.iter().copied() {
                let (actions, outcome) = play_with_outcome(map, seed, p1, p2, turns);
                if let Some(dir) = std::env::var_os("OPENWARS_FINGERPRINT_DUMP") {
                    let path = std::path::PathBuf::from(dir).join(format!(
                        "{map}_s{seed}_{p1:?}-{p2:?}_{}.txt",
                        std::process::id()
                    ));
                    std::fs::write(path, actions.join("\n")).unwrap();
                }
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                actions.hash(&mut hasher);
                println!(
                    "FINGERPRINT {map} seed={seed} {p1:?}-{p2:?} actions={} hash={:016x} {outcome}",
                    actions.len(),
                    hasher.finish()
                );
            }
        }
    }
}
