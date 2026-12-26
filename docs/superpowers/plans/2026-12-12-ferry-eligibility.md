# 砲台運搬の適用条件 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans. Steps use checkbox syntax.

**Goal:** 前衛不在の同一迎撃地点への過剰集中を抑え、map_20 後手の早期全滅を維持する。

**Architecture:** 前線編成の採用をプレイヤー単位で記録し運搬側が読む。進軍路の前衛不在時だけ既存の降車条件を再利用し、収容できない分は従来の deliver_one に任せる。

**Tech Stack:** Rust、bevy_ecs、cargo、run_matchup_sweep.py

**Spec:** [適用条件](../specs/2026-12-12-ferry-eligibility-design.md)

## Global Constraints

購入固定、座標・マップ・手番・先後の分岐、台数の調整値は使わない。既定の前線編成オフは維持。日本語コメント。コミットは依頼時のみ。

## Review Focus

- 前線編成の非対象側に適用しない。
- 明示的なオン・オフ指定を優先する。
- 主攻なしでは自動適用しない。
- 前衛がいる場合に迎撃地点の収容力で拒否しない。
- 同一の降車マスを複数の停車位置から数えない。

---

### Task 1: 運搬の選択と過剰集中の抑制

**Files:** engine/src/ai/v4/{production_pipeline/mod.rs,artillery_ferry.rs,artillery_ferry/foot_plan.rs,artillery_ferry/tests.rs}

- [ ] 自動選択 `use_foot_plan(explicit: Option<bool>, front_force: bool, main_attack: bool) -> bool` のテストを追加。`assert!(!use_foot_plan(None,false,true)); assert!(!use_foot_plan(None,true,false)); assert!(use_foot_plan(None,true,true)); assert!(!use_foot_plan(Some(false),true,true)); assert!(use_foot_plan(Some(true),false,false));`。
- [ ] 前衛不在で同じ降車マスが1つだけの局面を作り、先着1台だけが迎撃を採用し、次は従来運搬に戻ること、前衛ありなら通常の前衛追従に進むことを検証。`cargo test -p engine --lib artillery_ferry` で追加テストの失敗を確認。
- [ ] `front_force_applies` の実際の採否をプレイヤー別に保持し、`RoutePostureMemory` の攻撃命令と合わせて `use_foot_plan` に渡す。明示指定を優先。
- [ ] `deliver_to_intercept` の降車候補判定を共有する。目標と隣接地の有効な降車先を重複なしで数え、同じ目標に向かう輸送車を到着コスト・ID順で割り当てる。超過時は `deliver_by_foot_plan` から外側の `None` を返す。前衛ありならこの制限を通さない。
- [ ] `cargo test -p engine --lib artillery_ferry` で全件成功を確認。`cargo build --release -p mcp-server` の成果物を別名で固定。
- [ ] seed102の両マップ先手で同一地点への集中と搭載残を再計測。変化なしなら不採用。101〜103の先後で判定勝ちへの退行を確認。
- [ ] `python -X utf8 scripts/run_matchup_sweep.py` で map_20、hex、V4対V200、50T、jobs=8、seed101〜112の通常対戦を比較。後手T40全滅12/12維持と先手の退行解消を確認。未達なら採用せず結果を報告。
- [ ] `cargo test`、`cargo fmt --all -- --check`、`cargo clippy --all-targets --all-features -- -D warnings` の成功を確認。
