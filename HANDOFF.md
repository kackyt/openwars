# Handoff: map_20 V4 の砲台を、人間と同じ所へ先を見越して運ぶ（Issue #115）

**作成**: 2026-12-08 09:40
**ブランチ**: `feature/115-narrow-pass-frontline-breakthrough`（HEAD `78376fb`）
**状態**: 作業中。解析は途中で、Rust への実装はまだ。コミットはユーザーの指示があってから行う（ファイルを個別に指定し、`git add .` は使わない）。

## Goal

V4 の砲台（`砲台`、射程 3〜6、移動力 1、弾数 5、補給輸送車で運ぶ）を、人間ログ（map_20、P2 人間が T34 に全滅勝ち）と同じ所へ運んで据えられるようにする。
ユーザーが重視する物差しは、**砲台が中戦車・重自走砲を撃った数**。運搬先の再現は、その手段として進めている。

## Completed

- [x] 修正 A〜D（前回のセッション）。詳細は下の「前回までの経緯」。全テスト 1351 件・clippy・fmt は通過済み（2026-12-08、fmt を当て直した）。
- [x] 人間の砲台運用の解析。スクリプトとデータを `scripts/artillery_destination/` に移し、`.tmp` が無くても再現できるようにした。使い方は同じディレクトリの `README.md`。
- [x] 「積んだ手番の盤面で、人間の降ろし先を当てる」静的な評価を 30 通り以上試した。最良は 9/15（下表）。
- [x] 物差しを「**積んだ後に手番を進めて、人間と同じ所へ降ろせるか**」に切り替えた（ユーザー同意）。その試験の仕組みとして `rollout.py` と `rollout_oracle.py` を作った。
- [x] ユーザーから判断基準を聞き取った（下の「ユーザーの判断基準」）。

## Not Yet Done

- [ ] **1 段目: 前線の計画を正解で与えたとき、ロジックが人間と同じ所に降ろせるか**（`rollout_oracle.py`）。
  - 今は 1 マス以内が 7/15、2 マス以内が 10〜12/15。目標は 9 割（14/15）。
  - ユーザーの判断基準 A〜C がロジックにまだ入っていない。次はこれを入れる。
- [ ] **2 段目: 積んだ時点の情報から、着くころの前線を見積もる**。見積もりで 1 段目の正解を置き換えても 9 割を保てるかを確かめる。AI 側では、部隊計画（砲台の攻めの要衝 `routes`、`SquadManager.route_operation_members`）から見積もる設計にする予定。今の部隊計画は時間つきの位置を持っていない。
- [ ] 1・2 段目が 9 割に届いたら、Rust（`engine/src/ai/v4/artillery_ferry.rs`）に実装する。人間の盤面からの分岐と、4 seed の通し対局で、中戦車・重自走砲への射撃数を比べる（基準は修正 A＋B の 39.0）。
- [ ] 前回から保留のまま（ユーザーの了承待ち）。
  - 変更 1: 撃てる砲台でも、運ぶ得が大きければ運ぶ。人間は手番ごとに「運ぶ価値 − 残る価値」が最大の砲台から積んでおり、15 回中 14 回が 1 位だった（`move_decision.py` 相当の解析。今回は移していない）。
  - 変更 2: 補給は弾が 0 のときだけにする。
- [ ] 修正 C（行き先を「評価 ÷ 着く手番」で選ぶ）は効果がなかった。外すかどうかをユーザーと決める。新しいロジックで置き換える見込み。
- [ ] 生産の作りすぎ（後方の通り道をロケット砲・装甲車・軽戦車が塞ぐ。砲台が 3 基しかない）。

## ユーザーの判断基準（人間の運搬の考え方。ユーザーが明言）

1. 敵はどのみち自分の首都へ向かって進んでくる。その道と、自分が迎え撃つ所が交わる所を選び、なるべく前の要衝を押さえる。
   - 迎え撃つ所: 橋の手前の都市の周り
   - 要衝: 橋と、その周りの都市や平地
   - 前の上限: 砲台が着く前に取られず、撃ち続けられる所
2. 「複数台を並べて据える」のは最初の地点だけ。ほかは 1 台ずつ散らして置く。
3. 積む時点で行き先のマスはある程度決めている。「その場所から前衛を動かして砲台を据える」を 1 セットで考える。ずっと空けておくと敵に取られる。
4. 先を見越して運ぶべき（着くころの前線を見込む）。
5. **A** 中央の山にいる敵は歩兵だけで、移動に手番を使う。砲台で 1 体ずつ片付ければ問題ない。それよりも、首都付近に足場を築けるかが重要。
6. **B** 集めて降ろすと、砲台と補給輸送車が邪魔をして戦車が前へ進めなくなる。それを懸念して散らす。
7. **C** 輸送車を止めて待つのは、前衛がまだその場所を取っていないから。

## Failed Approaches (Don't Repeat These)

**静的評価（積んだ手番の盤面だけで、最終的な降ろし先を当てる）。** 根本の限界は、長い運搬の行き先が「人間が立てた前線の計画」で決まることにある。3 手番以内の運搬は 9/10 当たるが、4 手番以上は 0/5。

- 射撃価値の上位 K 発の合計、「評価 ÷（手番＋1）」（修正 C）、上位 5 体 × 自軍戦力: 長い運搬の行き先は、積んだ時点ではまだ敵がいるマスか前線の先にあり、候補に入らない。
- 自軍の拠点を脅かす敵を狙う: 序盤 4 回のうち 1 回しか当たらない。
- 他の砲台がまだ撃てていない敵を狙う: 後半 9 回のうち 8 回で候補外になる（人間は同じ集団へ重ねて据える）。
- 「要衝 = 敵の進路が最も集まるマス」: 敵の進路は自軍の首都へ集まるので、首都の手前ばかり選ばれる。
- 敵の進路の上で「最も前」を、前衛が着けるかだけで縛る: 敵陣の奥や別の方面まで行き過ぎる。
- 押さえ済みの要衝を候補から除く: ユーザーが「言い過ぎ」と指摘し、データでも悪化した。
- 「空きマスが 2 つ以上（複数台を据えられる）」: 条件を厳しくするほど当たりが減る（ユーザー: 最初の地点だけの話）。
- 射程内の拠点の数、道幅（森も戦車が通れるので区別できない）、敵の生産拠点から自軍首都への最短経路（V200 は東回りの最短経路でなく、西の都市を取りに来た）、先頭の砲台の少し先（蛙跳び）、敵の主力の近く: どれも基準（9/15）を超えない。
- 前線の進む速さから着くころの前線を予測する: 自軍の最前線を「最も前の 1 体」で測ると、偵察の装甲車に引っ張られて当たらない（0〜5/15）。
- 「1 局では詰められない」という説明は誤り（ユーザー指摘）。同じ相手（V200）は同じ盤面で同じ手を返すので、局数を増やしても情報は増えない。外れは特徴の不足が原因。

**手番を進める試験。**
- 毎手番「今の接触点」へ向かう式（`rollout.py`）: 1 マス以内 5/15。前線と一緒に動く行き先を追いかけて、最大 4 手番遅れる。方面も、中央の歩兵の接触点を選んでしまう。
- 前線の計画を正解で与えた版（`rollout_oracle.py`）で、うまくいかなかった点。
  - 「計画上の前衛」に、手番の初めの位置を使う: 人間は手番の中で前衛を動かしてから降ろすので、ずれる。手番の終わりの盤面を使うと、同じマスに降ろせたのが 2 回から 5 回に増えた。
  - 自軍の直接攻撃部隊を全部「前線」に数える: 後方の部隊の隣で早く降ろしてしまう。敵から 2 マス以内の部隊だけにした。
  - 「重戦力の数」を第一に選ぶ: 遠い行き先を追い続けて降ろさない。
  - 候補を盤面全体から取る: 別の方面（東）の空いた足元を選ぶ。

**前回までのセッション。**
- 「弾切れが主因」は前提が誤りだった。V4 は 1 発ごとにほぼ補給しており、むしろ補給しすぎで輸送車が張り付いていた。
- 「前線の直後ろが混んでいて降ろせない」は外れ。空きマスは AI のほうが多い。
- 人間の盤面からの分岐でウォームアップを短くすると偏る。必ず `--warmup <from-1>` にする。

## Key Decisions

| 決定 | 理由 |
|---|---|
| 物差しは「手番を進めて、人間と同じ所に降ろせるか」 | ユーザーが「ターンを進めたら同じ所へ運べる自信はあるのか」と問い、同意した。1 局面の順位では先の見越しと誤差の蓄積を測れない |
| ロジックは着くころの前線を見越す | ユーザーの指摘。データでも、降ろし先は降ろした手番の前線から 0〜3 後ろ（開幕を除く 13/13）で、積んだ時点では 8/15 が自軍のどの部隊よりも前にあった |
| 検証を 2 段に分ける（1: 前線の計画を正解で与える、2: 見積もる） | 外れたときに、ロジックの誤りか見積もりの誤りかを切り分ける（ユーザーが「その順で」と了承） |
| 当たりの判定は「人間の降ろし先から 1 マス以内」、目標は 9 割（14/15） | ユーザーの要求 |
| 手番・座標を決め打ちしない。橋・都市などは地形の種類から求める | 規約と、メモリ「No Parameter Sprawl」 |
| 解析は Python の近似（ZOC なし、脅威は簡易計算） | 速く回すため。最終確認は Rust の分岐シミュレーターで行う |

## Current State

**動いているもの**:
- 修正 A〜D の入った Rust のコード（テスト・clippy・fmt は通過済み）
- `scripts/artillery_destination/` の解析一式（README の手順で、下の数字が再現する）

**現時点の数字（map_20 の人間の運搬 15 回）**:

| 物差し | 最良 |
|---|---|
| 積んだ手番の盤面で、1 位が人間の降ろし先から 1 マス以内 | 9/15（接触なし → 要衝の上 Z2 ／ 接触あり → 経路上で最初に敵と接するマス A） |
| 降ろす手番に、輸送車から 1 手番で届く範囲で降ろすマス | 14/15（射程内の中戦車・重自走砲の数） |
| 手番を進める（式だけ） | 1 マス以内 5/15 |
| 手番を進める（前線の計画を正解で与える） | 1 マス以内 7/15、2 マス以内 10〜12/15 |

**未コミットの変更**:
- Rust 13 ファイル（修正 A〜D、Plan A、Fix1〜Fix7）。前回の HANDOFF の内容を引き継いでいる。
- 新規: `scripts/artillery_destination/`（スクリプト 14 本、README。`data/` は Git 管理外）。
- 人間ログはコミットしない（ユーザーが Google ドライブに置く）。実行前に `scripts/artillery_destination/data/` へ `battle_map20_v200_vs_human.jsonl` と `human_map20_seed0.json` を置く。無いとスクリプトは動かない。

## Files to Know

| ファイル | 内容 |
|---|---|
| `scripts/artillery_destination/README.md` | 解析の使い方・スクリプトの一覧・結果 |
| `scripts/artillery_destination/rollout_oracle.py` | 1 段目の試験。次に直すのはここ |
| `scripts/artillery_destination/rollout.py` | 手番を進める試験の土台（`model_target`、`heavy_key`） |
| `scripts/artillery_destination/site_features.py` | ログ読み込み・盤面再生・到達・射撃価値の共通部品 |
| `engine/src/ai/v4/artillery_ferry.rs` | 砲台の運搬。判断の順は `supply → supply_low_fuel_carrier → fire → refuel_carrier → deliver → pre_step_for_boarding → board → meet → tend → supply_neighbors → vacate_facility → hold`（`decide_artillery_ferry`） |
| 同 `update_gun_routes`（418 行目付近） | 砲台を攻めの要衝（`RoutePostureMemory` の `key_point`）に割り当てる。方面の決め手になる |
| 同 `deliver_one`・`best_site_by_time`・`emplacement_value` | 今の行き先の選び方（修正 C を含む） |
| `engine/src/ai/planning/assignment/squad_model.rs` の `SquadManager` | `route_operation_members`（部隊 → 所属する要衝）。時間つきの計画はない |
| `engine/tests/branch_sim.rs`、`scripts/run_branch_sim.py` | 人間の盤面から分岐する（ignored テスト） |
| `scripts/convert_human_log.py` | 人間プレイログ（`.jsonl`）を `branch_sim` 用 `seed0.json` へ変換 |

## Code Context

`rollout_oracle.py` の骨格。前線の計画は「人間の手番 τ を終えた盤面で、敵から 2 マス以内にいる自軍の直接攻撃部隊」で与える。

```python
EXCLUDE=set()          # 対象の砲台と輸送車（手番の終わりの盤面から除く。除かないと人間の降ろし先が「埋まっている」扱いになる）
FRONT_ONLY=True        # 前線＝敵から2マス以内の自軍の直接攻撃部隊
ROUTE_DETOUR=None      # 方面の代わりに使う経路の帯（None で制限なし）

def end_of_turn(tau)            # snaps[(tau+1,1)] から (前線の位置のリスト, 占有の集合)
def behind_planned_front(D,tau) # D が計画上の前衛から1マス以内で、近くの前衛より前に出ない
def free_at_end(D,tau)          # 手番の終わりに D が空いている
def vacated(D,tau)              # 手番の初めに前衛が居て、終わりに空いた（前衛を前へ出した足元）
def choose(score,enemies,truck,t,...)  # 着くまでの手番 k を求め、τ=t+k の計画上の前線の後ろの候補を score で選ぶ
def rollout_oracle(gun,lt,ut,tr,drop,score,extra=6) -> (降ろしたマス, 手番, 経過)
SCORES = {'前衛を出した足元＞最も前': ..., '最も前（手番の終わりの前線の後ろ）': ..., ...}
```

盤面の記録の読み方（間違えやすい）:
- `TurnSnapshot(t, p)` はプレイヤー p の手番 t の**初め**の盤面。
- `snaps[(t+1,1)]` が、人間（P2）の手番 t を終えた盤面。
- 積荷はスナップショットに含まれない。種類は `utype`（`UnitProduced`）で引く。
- ログは何度かやり直されている。`site_features.py` は **991 行目以降**だけを読む。

## Resume Instructions

0. Google ドライブから人間ログ 2 ファイルを `scripts/artillery_destination/data/` に置く。
1. 再現する（リポジトリ直下から）。
   ```bash
   D=scripts/artillery_destination
   python -X utf8 $D/dest_features.py && python -X utf8 $D/dest_features.py --all-turns && python -X utf8 $D/dest_features.py --at-drop
   python -X utf8 $D/dest_accuracy.py
   python -X utf8 $D/rollout_oracle.py | grep "=====\|マス以内"
   ```
   - 期待: `dest_accuracy.py` が「積んだ手番 15局面: … 1位が1マス以内 9」。
   - 期待: `rollout_oracle.py` の各版の「1マス以内」が 5〜7/15。
   - `dest_features.py` は 1 回あたり数分かかる。
2. `rollout_oracle.py` に、ユーザーの判断基準を入れる。
   - **C（待つ）**: 計画上の前線が、まだ行き先に着いていない手番は、輸送車を止めて待つ。今は着けば降ろし、着かなければ前へ進むだけ。
   - **B（散らす）**: 砲台・輸送車が戦車の通り道を塞がないマスに降ろす。Rust にある `is_corridor_tile`（道路・橋）を参考に、他の砲台や輸送車と並べて道を塞がないことを条件にする。
   - **A（方面）**: 敵が歩兵だけで、山にいる前線は優先しない。首都付近に足場を築ける方面（敵首都までのコストが小さい側）を優先する。
   - 判断基準ごとに 1 つずつ入れて、`rollout_oracle.py` で 1 マス以内の数を測る。
   - 期待: 14/15 以上。届かなければ、外れた運搬の経過（`経過:` の列）を読んで原因を特定する。条件を足して合わせ込むのではなく、ユーザーの判断基準のどれが効いていないかを確かめる。
3. 2 段目の、前線を見積もる方法を設計する。AI の部隊計画（`update_gun_routes` の要衝と、部隊の移動）から「k 手番後の前線」を出す。`rollout_oracle.py` の `own_direct_at` を見積もりに置き換えて測る。
4. 9 割に届いたら、Rust に実装する。先にテストを書く（`engine/src/ai/v4/artillery_ferry/tests.rs`）。
   - 分岐で確かめる（**1 本ずつ実行する**。並列はメモリ不足になる）:
     ```bash
     # 事前に人間ログ（.jsonl）を分岐シミュレーター用の seed0.json に変換する
     uv run python scripts/convert_human_log.py --input battle_map20_v200_vs_human.jsonl --output .tmp/human_map20/seed0.json --map map_20

     uv run python scripts/run_branch_sim.py --logs .tmp/human_map20 --out-dir .tmp/art20/h_from24s --from 24 --turns 6 --warmup 23 --map map_20 --player 2 --env OPENWARS_FERRY_DROP_DIAG=1
     python -X utf8 scripts/artillery_destination/branch_vs_human.py .tmp/art20/h_from24s
     ```
     `scripts/convert_human_log.py` は最終ラン（序盤のやり直しがあれば最後の開始以降）の `TurnSnapshot`・積載・破壊イベントから各ラウンド終了盤面を復元し、ユニット名を日本語化して出力する。`--logs` には `seed0.json` を置いたディレクトリ（または `data/human_map20_seed0.json` を `seed0.json` という名前で置いたディレクトリ）を渡す。
   - 通し対局で比べる:
     ```bash
     cargo build --release -p mcp-server && cp target/release/mcp-server.exe .tmp/art20/bin/mcp-new.exe
     python -X utf8 scripts/run_matchup_sweep.py --variant new=.tmp/art20/bin/mcp-new.exe --map map_20 --seeds 1,2,3,4 --p1 V4 --p2 V200 --player-order swapped --max-turns 60 --grid-type hex --jobs 4 --out-dir .tmp/art20/sweep_new
     python -X utf8 scripts/artillery_destination/heavy_hits.py .tmp/art20/sweep_new/games/new/map_20_V200-V4_r0
     ```
     中戦車・重自走砲への射撃数が 39.0（修正 A＋B）を上回るかを見る。
5. `cargo test -p engine --lib`、`cargo clippy --all-targets --all-features -- -D warnings`、`cargo fmt --all -- --check` を通す。

## Warnings

- **戦闘ルール**: 撃破する攻撃にも反撃は来る。間接攻撃は移動した手番には撃てない。前提にする前に `engine/src/systems/combat.rs` を読む（CLAUDE.md）。
- **報告は日本語で書く**（ユーザーの指示）。
- **証拠のない提案は承認されない。** 「これでいいですか」と聞く前に、人間ログで当たりを測った数字を出す。
- **言い訳をしない。** 「1 局のデータでは足りない」は誤りだった（同じ相手は同じ手を返す）。
- **調整定数を積み増さない**（メモリ「No Parameter Sprawl」）。手番や座標の決め打ちも禁止。
- 分岐シミュレーターは 1 本ずつ実行する。`--bin` に古い `target\release\deps\branch_sim-*.exe` を渡さない。
- ステージは個別に指定する。`.tmp/`、`HANDOFF*.md` 以外の古い引き継ぎ文書、ユーザーの未追跡ファイル（`.claude/skills/` など多数）はステージしない。

## 前回までの経緯（要約）

- 修正 A（`artillery_ferry.rs` の `idle_guns`・`has_ammo`・`awaits_resupply`・`board`）: 弾切れの砲台も運ぶ対象にする。
- 修正 B（`deliver_one`）: 受け持ちの範囲にいる輸送車は、要衝へ直接向かう（足踏みの解消）。
- 修正 C（`best_site_by_time`・`turns_to_drop`・`discounted_value`）: 効果なし。中戦車・重自走砲への射撃が 39.0 から 35.25 に減った。
- 修正 D（`squad.rs` の `campaign_combat_responsibilities` と `squad/combat_responsibilities.rs`）: 到達できない部隊が残ると、空の責務を積み続ける無限ループ（数百 GB のメモリ確保）になっていた。解消済み。テストを各 1 件追加した。
- Plan A・Fix1〜Fix7（`objective_allocation.rs`、`route_operations.rs`、`force_demand.rs`、`combat_input.rs`、`mobilization.rs`、`slot_allocation.rs`、`production_tests.rs`、`rolling_plan.rs`）: 西の `(7,10)` を主戦場に選ぶ、歩兵の作りすぎを止める、装甲車を盾として扱う、など。

4 局平均（map_20、P2=V4、seed 1〜4、60 手番）:

| 指標 | 修正前 | A＋B | A＋B＋C |
|---|---:|---:|---:|
| 中戦車・重自走砲への射撃 | 36.25 | **39.0** | 35.25 |
| 砲台の射撃（総数） | 91.5 | 109.75 | 108.25 |
| 終局の敵の部隊数 | 33 | 30.25 | 45.5 |

人間（34 手番）: 砲台の射撃 122、中戦車＋重自走砲への射撃 34（撃破 14）、補給 12 回。
