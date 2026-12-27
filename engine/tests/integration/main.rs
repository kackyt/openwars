//! 結合テストはここにモジュールとして追加し、実行ファイルを共有する。
//! 外部から名前で起動する branch_sim と assault_probe_scenarios は独立させる。

#[path = "../support/advisor_game.rs"]
mod advisor_game;
#[path = "../support/branch_fixture.rs"]
mod branch_fixture;

mod advisor_analysis;
mod advisor_candidates;
mod advisor_compare;
mod advisor_detail;
mod advisor_execute;
mod advisor_mirror;
mod advisor_moves;
mod advisor_proposal;
mod advisor_strategy;
mod advisor_threat_accuracy;
mod ai_architecture_baseline;
mod ai_decision_contracts;
mod assault_decision_scenarios;
mod assault_go_branch;
mod enemy_turn_probe;
mod session_commands;
mod small_map_probe;
mod v200_production_probe;
mod v200_turn_probe;
mod v4_turn_probe;
