# Handoff: map_42 後攻 V4 — 人間ログとの比較と改善（2026-11-29）

**Branch**: `claude/vigilant-hamilton-bcsg0h`（HEAD `879549c`、元は `feature/v4-map42-annihilation` の `6c6ddeb`）
**Status**: In Progress。試験スイッチ `OPENWARS_V4_CAPTURE_COMPLETION_FIRST=1` の下に変更を積んでいる（既定オフ）。
**前回の HANDOFF**: Google ドライブ `openwars/HANDOFF.md`（前セッション、Windows 機）。その stash@{0} は「放置」とユーザー判断。

## Goal

map_42 後攻（V4 が P2）で、人間の正本 `battle_map42_v200_vs_human.jsonl`（T14 に敵全滅）に近い決定的な勝ちを取る。
人間の購入列を強制（`OPENWARS_FORCED_PURCHASES`）して、部隊の動かし方の差だけを見ている。

## 現状の数字（12 局、seed 1〜12、T14、hex）

| 指標 | 人間 | ベースライン `6c6ddeb` | HEAD `879549c`（スイッチ ON） |
|---|---:|---:|---:|
| T5 開始時の所有拠点 | 15 | 13 | 15 |
| T5 にロケットを生産 | 1 | 0/12 | 12/12 |
| 撃破（T7〜T11） | 37 | 27.2 | 約 30〜31 |
| T11 の敵残存 | 16 | 25.4 | 約 23 |
| T14 の敵残存 | 0 | 17.6 | 約 19 |

勝敗は全局 T14 の判定勝ち（全滅勝ちは 0）。最終結果は人間に届いていない。

## Completed（HEAD までにコミット済み、すべてスイッチの下）

1. **占領の段**（`engine/src/ai/v4/capture_completion.rs`、`turn.rs` から最初に呼ぶ）: 1 手番の歩兵の仕事を、
   完了できる占領（入れ替え含む）> 急ぎの陣地線 > 占領開始（完了手番の少ない順）> 急がない陣地線 の重みで
   ハンガリー法（`engine/src/ai/assignment_solver.rs`）で割当。T5 の拠点 13→15、T5 のロケットが買えるようになった。
2. **自陣防衛の誤作動修正**（`home_defense.rs` の `threats`）: 敵の到着手番を空の盤面で計算していたため、
   森の陣地線の向こうの敵も全員「すぐ来る脅威」となり、撃てる間接部隊を射点へ動かし続けていた。
   実際の盤面（自軍・ZOC）で計算するようにした。ロケットの射撃 5.9→9.9。
3. 陣地線の保持役（その場にいる歩兵）は他の層の後に動き、倒しきれるか有利な交換のときだけ攻撃。
4. 間接部隊の標的選び: 直接攻撃の部隊だけでは倒せないが、この 1 発を足せば倒せる敵を優先（`decide_softening_shot`）。
5. 直接攻撃の部隊による削り（保持役が仕上げられる敵、有利な交換、自分で倒せる敵がいない部隊だけ）。
6. `da6d708`: 直接攻撃の「倒しきれる攻撃」を優先度 `AssaultSupportFire` 以上へ上げる。
   **一般論として正しい条件ではない**（ユーザー指摘。下の Key Decisions 参照）。置き換え予定のまま残っている。
7. 診断: `OPENWARS_TRACE_INDIRECT=1`（間接部隊の手の出どころ、`TRACE_HOME_DEFENSE`）、
   `engine/tests/v200_production_probe.rs`、**`engine/tests/v4_turn_probe.rs`**（人間戦の P2 手番開始の盤面を置き、
   V4 に 1 手番だけ指させ、1 手ごとの攻撃役と相手の HP 変化を出す）。

## 確認済みの知見

- **同じ盤面からの 1 手番比較**（`v4_turn_probe`、温めなし）: T14 は人間と同じく全滅できる。差の合計（T5〜T14 の
  「手番後の敵残存の差」）はベースライン 13.0 → HEAD 8.8。分岐シミュレーション（`branch_sim`）で
  「T14 から始めても 3〜4 体残る」と見えたのは、AI が指す前に入る敵の手番がずれていたため（V200 の内部状態を温めていない）。
- 同じ盤面で、**歩兵の直接攻撃の回数が人間の約半分**（T5〜T14: 人間 63 回、AI 33 回）。人間が攻撃に使い AI が
  使わなかった 40 回のうち 22 回は「森（陣地線）へ移動して待機」（占領の段は陣地線へ入る歩兵に Wait しか出さない）。
- 「陣地線へ入るときに、そのマスから倒しきれる/有利なら攻撃」にすると 1 手番比較の差の合計は 8.8 → **1.0**。
  しかし 12 局では森の陣地線が T7 以降に崩れ（森の自軍 人間 7〜8 体に対し 2〜3 体）、最終結果は変わらない（戻した）。
- 1 手番後に森に残る歩兵の HP: 人間は元気な歩兵を残す（HP50 未満 平均 0.9 体）、AI は殴って弱った歩兵が残る（2.2〜2.7 体）。
- 人間の T8〜T9 の手番が決定的: 分岐を T8 から始めると AI と同じ結果、T9〜T10 から始めると人間に近い。
  T10 の人間の盤面では自軍が敵の生産マスの近く（y≥8 に 6 体）にいて、敵の生産が毎手番 2〜4 体に落ちる。
- ロケット・重自走砲の行動は HEAD ではほぼ人間と同じ（射程内に敵がいればほぼ毎回撃つ）。

## Failed Approaches（繰り返さない）

1. 推測で直してから 12 局で測る、の繰り返し。**先に同じ盤面の 1 手番比較か物差しの検証をする。**
2. 敵の手番を挟む比較（branch_sim の 2 手番以上）は V200 の内部状態を温めていないので信用できない
   （V200 の生産数のプローブも AI 戦 60 手番中 24 手番しか一致しなかった）。
3. 陣地線へ入るのを手番の最後に回す（2 回試して 2 回とも森に穴が空いた）。
4. 占領先の割当を「占領完了手番の合計最小」にするだけ（同点が多く、元の割当と同じになった）。契約どおりに占領させるだけ（悪化）。
5. 攻撃の価値を「次の手番の脅威の減少 − 反撃」にする（ログでは人間の標的選びと 55% 一致で最良だったが、
   実装すると撃破が減り 1 手番比較の差の合計 8.8→18.8）。AI の攻撃 1 回あたりの撃破率はもともと人間並みだった。
6. 歩兵の攻撃を「攻撃した場合と攻撃しない場合の差分」で判定（攻撃回数がほとんど増えず、結果悪化）。
7. 人間ログのユニット ID は再利用される。兵種や生死を ID で引くと取り違える（攻撃した時点の兵種で引くこと）。
   前セッションの「人間のロケット 15 回・911HP」「歩兵の反撃が倍」は誤りで、正しくはロケット 12 回・850HP、反撃 1.3 倍。

## Key Decisions（ユーザー方針）

- 探索・全組合せ列挙はしない。計算量が多項式の割当（ハンガリー法・貪欲）は可。思考時間は増やさない（現状 V4 1 手番 55〜80ms）。
- 座標・拠点の並び順・新しい調整定数をハードコードしない。
- 「倒しきれる攻撃を一律に優先」は誤り（削りの大きい敵を狙ったほうが有利な場合がある）。条件付けを考える。
- 差は最後の手番から一つずつ埋める（T14 → T13 → …）。
- 試行は既定オフのスイッチの下。結果が悪い変更は戻してパッチを保存する。

## Resume Instructions

1. `git log --oneline -1` が `879549c`、作業ツリーがクリーンであること。
2. 診断スクリプトは **`scripts/map42_analysis/`**（説明は同ディレクトリの `README.md`）。試して戻した変更のパッチは
   `scripts/map42_analysis/wip/`。作業ディレクトリ（例: `.tmp/annihilation/`）に、Google ドライブ `openwars/map_42/` の
   人間ログ（`battle_map42_v200_vs_human.jsonl`）と購入列（`purchases.json`）を置き、そこから実行する。主なスクリプト:
   - `breakthrough.py`: engine と同じ移動規則（ZOC・敵マス通過不可・合流・搭載）の到達計算と期待ダメージ。
     サーバーの `get_reachable_tiles` と 1022/1022 一致を確認済み。他のスクリプトはこれを import する。
   - `sweep_rec.py`: `run_matchup_sweep.py` を、手番開始盤面（`start_units`）と到達マスを記録する形で動かすラッパー。
   - `human_to_sweep.py`（手番の終わりの盤面）/ `human_p2start.py`（P2 手番開始の盤面）: 人間ログを branch_sim 形式へ。
   - `tools/version_summary.py`, `tools/probe_table.py`（1 手番比較の表）, `scripts/map42_analysis/line_vulnerability.py`（下記）。
3. 12 局の基準（Linux、jobs 4）:
   ```bash
   cargo build --release -p mcp-server
   p=$(realpath .tmp/lean/hold-line-jit-t12/purchases.json)
   python3 -X utf8 scripts/map42_analysis/sweep_rec.py --variant v=target/release/mcp-server \
     --env v:OPENWARS_V4_CAPTURE_COMPLETION_FIRST=1 --env v:OPENWARS_UNIFIED_PRODUCTION=1 --env v:OPENWARS_V4_FORCE_LINE_HOLD=1 \
     --env v:OPENWARS_PRODUCTION_BLOCK_TRIAL=1 --env v:OPENWARS_V4_HOLD_HOME_CAPTURES_ONLY=1 --env v:OPENWARS_V4_CAPTURE_NEAREST_FRONT_FIRST=1 \
     --env v:OPENWARS_V4_KEY_TERRAIN_PLAN=1 --env "v:OPENWARS_FORCED_PURCHASES=$p" --env v:OPENWARS_FORCED_PLAYER=2 \
     --map map_42 --seeds 1,2,3,4,5,6,7,8,9,10,11,12 --p1 V4 --p2 V200 --player-order swapped --max-turns 14 --grid-type hex --jobs 4 --out-dir <out>
   ```
   ベースライン `6c6ddeb` はスイッチなしで同じコマンド（Linux でも Windows の数値と小数 1 桁まで一致した）。
4. 1 手番比較: `cargo test --release -p engine --test v4_turn_probe --no-run` の後、
   `PROBE_LOG=<p2start.json> PROBE_TURN=<t> PROBE_SEED=<s> PROBE_WARMUP=0` と上の環境変数で
   `<binary> --ignored --nocapture`（`engine/` で実行）。**`PROBE_WARMUP` は 0**（人間ログの ID 再利用で、前の手番を置くと盤面が壊れる）。

## 次の一手（未着手・ユーザー判断待ち）

物差し「自分の手番の終わりの盤面から、次の敵手番に森の自軍が何体倒されるか」を規則だけで予測する
（`scripts/map42_analysis/line_vulnerability.py`、敵の実際の到達範囲・各敵 1 回・倒せる自軍から貪欲に割当）。検証結果:

| 対象 | 予測/実際の平均 | 相関 |
|---|---|---:|
| AI 12 局（HEAD） | 4.08 / 2.84 | 0.66 |
| AI 12 局（森へ入って攻撃の版） | 3.18 / 2.45 | 0.88 |
| 人間戦（8 手番） | 4.00 / 2.00 | 0.52 |

AI の判断どうしの比較には使えるが、人間の盤面との比較には誤差が大きい。人間戦で外れる理由の候補:
(1) 人間ログの ID 再利用で実際の損耗を少なく数えている、(2) 人間戦の V200 が今より攻撃が鋭くない、
(3) 攻撃マスの取り合いを無視した近似が人間の配置で外れる。**(1) と (3) から確かめる**（(1) は `UnitDestroyed` から数え直す）。

## Warnings

- `da6d708`（撃破優先）は誤った条件のまま入っている。
- 保存パッチ（`scripts/map42_analysis/wip/`）: `line-move-attack-wip.patch`, `finish-wip.patch`, `threat-value-wip.patch`,
  `line-attack-survive-wip.patch`, `attack-risk-wip.patch`, `capture-matching-wip.patch`。作成時の HEAD に対する差分なので、今の HEAD にはそのまま当たらないものがある。
- 報告は日本語・結論先・確認済みと推測を分ける。測定は同じ数え方で、どの版の数字かを明記する。
