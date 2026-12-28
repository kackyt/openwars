//! 結合テストはここにモジュールとして追加し、実行ファイルを共有する。
//! 合否を判定しない調査ツールは engine/examples/ に置く。

#[path = "../support/advisor_game.rs"]
mod advisor_game;

mod advisor_analysis;
mod advisor_candidates;
mod advisor_catalog;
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
mod session_commands;
