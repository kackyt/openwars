# Handoff: V4 生産ロジック改善（2026-12-03）

- **作業ブランチ**: `wip/work-20261202`（ベース: `codex/map42-produce-plan` / `df42759`）
- **対象**: `engine/src/ai/v4/unified_production/scoring.rs` の生産判断改善（`map_42` hex P2 後攻を主軸に、汎用ロジックで改善）

---

## 1. ここまでの実施済み事項と結論

1. **手順 1（現行 V4 の購入実態計測）**: [measure_v4_production.py](scripts/map42_analysis/measure_v4_production.py)
   - 人間（1 局）vs 現行 V4 自前生産（`ivkBReSCPcLST_cp` + `OPENWARS_UNIFIED_PRODUCTION=1`, 12 seed 平均）を比較。
   - **結果**: 人間は支出率 `73.4%`・繰越平均 `5,473`・施設稼働率 `63.0%`（計 80 体）で重自走砲 (2)・対空ミサイル (2)・中戦車 (2)・爆撃機 (2)・ロケット (4) を買う。V4 は支出率 `95.3%`・繰越 `646`・稼働率 `85.7%`（計 111.9 体）で、**重自走砲 0・対空ミサイル 0**、装甲車 `17.25`・重歩兵 `5.92`・軽歩兵 `75.83` に偏り、未稼働率 `31.5%`（人間 `18.8%`）。
2. **手順 2（分岐シミュレーション評価器の作成）**: [eval_production_branches.py](scripts/map42_analysis/eval_production_branches.py)
   - 77 盤面（人間 11 盤面 + AI 同士 66 盤面: Seed 1〜6 × T2〜T12）で 3〜4 手番後を `HANDOFF.md` 準拠メトリクス（敵残存・自軍数・HP<50・森 `y=7`・進出 `y>=8`・敵侵入 `y<=6`・拠点差・価値差）で評価。
   - **注意**: `branch_sim.rs` に AI ログの `metrics[t].p1_funds` をそのまま渡すと P1 収入が二重加算されるため、AI 盤面は T1 から通し再現（`T1..T-1` を `OPENWARS_FORCED_PURCHASES` で固定し、`T` 以降に試験スイッチを適用）する方式を採用。人間盤面のみ `human_to_sweep.py`（資金補正済み）＋ `branch_sim` を使用。
3. **手順 3（`scoring.rs` の 4 つの根本原因の特定）**
   - ① 重自走砲 0 体: `allocate_indirect_phase`（L1332-1338）の `cost * 2 > rem_funds` 一律拒否。
   - ② 対空ミサイル 0 体: `allocate_anti_air_phase`（L615-629）が購入額のみで比較し、反撃（`post_hp` 誤用）＋前線 1T 被弾損耗を無視。
   - ③ 中戦車・爆撃機不可＆貯蓄ゼロ: `allocate_direct_combat_phase`（L1644-1676）の全空き工場 `reserve` と、`has_mobile_ground_combat` 未配備時の装甲車強制解除。
   - ④ 装甲車過剰＆局面切替不可: 直接評価（L1883-1897）が敵単価無視の HP% 差 `deal - 0.75 * counter_dmg`。
4. **手順 4（3 分割試作の不採用 → 最小差分方針への転換）**
   - ゼロからの 3 分割再設計（`three_phase/` v1〜v3）は Stage 1 で 3T 敵残存 `18.81 → 21.66〜21.81` に悪化したため削除・撤回。
   - 現行 `scoring.rs` をベースに、1 点ずつ試験スイッチで修正・検証する方針へ切り替え。
5. **最小修正第 1 弾：`OPENWARS_V4_AA_LOSS_COST=1`（既定オフ、実装済み）**
   - `scoring.rs` の `allocate_anti_air_phase` に「同時解決反撃（攻撃前 HP 基準）＋射撃位置 1T 被弾による実質資産損耗（80% 以上損耗は再展開不能ペナルティ加算）」を実装。
   - Stage 1 結果（77 盤面）:
     - 人間盤面 (11): 3T 敵残存 `14.73 → 14.55`、敵侵入 `0.18 → 0.00`、価値差 `+83,767 → +88,641`。
     - AI 盤面 (66): 3T 価値差 `+14,827 → +16,714`（4T `+18,794 → +23,439`）、敵侵入 `0.17 → 0.14` 改善、3T 敵残存 `19.48 → 21.42`。

---

## 2. クラウドセッションでの再現・継続手順

### 事前準備（クラウド環境）
1. **バイナリのビルド**:
   ```bash
   cargo build --release -p mcp-server
   ```
2. **AI ベースラインログ（Seed 1〜6, 12）の生成**（`.tmp/` はリポジトリに含まれないため初回のみ実行）:
   ```bash
   python -X utf8 scripts/map42_analysis/sweep_rec.py \
     --variant v4_self_prod=target/release/mcp-server \
     --env v4_self_prod:OPENWARS_V4_CAPTURE_COMPLETION_FIRST=1 \
     --env v4_self_prod:OPENWARS_UNIFIED_PRODUCTION=1 \
     --env v4_self_prod:OPENWARS_V4_FORCE_LINE_HOLD=1 \
     --env v4_self_prod:OPENWARS_PRODUCTION_BLOCK_TRIAL=1 \
     --env v4_self_prod:OPENWARS_V4_HOLD_HOME_CAPTURES_ONLY=1 \
     --env v4_self_prod:OPENWARS_V4_CAPTURE_NEAREST_FRONT_FIRST=1 \
     --env v4_self_prod:OPENWARS_V4_KEY_TERRAIN_PLAN=1 \
     --env v4_self_prod:OPENWARS_V4_SURE_KILL=1 \
     --env v4_self_prod:OPENWARS_V4_INDIRECT_VALUE=1 \
     --env v4_self_prod:OPENWARS_V4_INDIRECT_KILLS_FIRST=1 \
     --env v4_self_prod:OPENWARS_V4_INDIRECT_KILLS_EXPECTED=1 \
     --env v4_self_prod:OPENWARS_V4_LINE_ENTRY_AFTER_FIRE=1 \
     --env v4_self_prod:OPENWARS_V4_LINE_RELIEF=1 \
     --env v4_self_prod:OPENWARS_V4_LINE_NEED=1 \
     --env v4_self_prod:OPENWARS_V4_SAFE_ADVANCE=1 \
     --env v4_self_prod:OPENWARS_V4_CLEAR_FOR_CAPTURERS=1 \
     --env v4_self_prod:OPENWARS_V4_CAPTURE_PRODUCTION_FIRST=1 \
     --env v4_self_prod:OPENWARS_V4_LINE_NEED_IGNORE_CAPTURING=1 \
     --env v4_self_prod:OPENWARS_V4_CAPTURE_BEFORE_LINE=1 \
     --env v4_self_prod:OPENWARS_V4_INDIRECT_ADVANCE_TO_SITES=1 \
     --env v4_self_prod:OPENWARS_V4_MEANINGFUL_TIES=1 \
     --env v4_self_prod:OPENWARS_V4_CAPTURE_CONTESTED_FIRST=1 \
     --env v4_self_prod:OPENWARS_V4_PRODUCTION_FACILITY_RELIEF=1 \
     --map map_42 --seeds 1,2,3,4,5,6,7,8,9,10,11,12 \
     --p1 V4 --p2 V200 --player-order swapped --max-turns 14 --grid-type hex --jobs 4 \
     --out-dir .tmp/v4_prod_measure/full_game
   ```
3. **人間ログ（任意）**:
   - Google ドライブ `openwars/map_42/battle_map42_v200_vs_human.jsonl` をリポジトリ直下に配置すれば人間盤面も含めて評価可能。配置しない場合は `--ai-only` で AI 66 盤面のみ評価できる。

### Stage 1 評価コマンド（`OPENWARS_V4_AA_LOSS_COST=1` 等）
```bash
python -X utf8 scripts/map42_analysis/eval_production_branches.py \
  --eval-3phase --ai-only \
  --trial-env OPENWARS_V4_AA_LOSS_COST=1 \
  --jobs 4
```
出力先: `.tmp/prod_branch_eval/stage1_3phase_summary.md`

---

## 3. 次に進めるタスク候補

1. **Stage 2（12 seed 通し対局）で `OPENWARS_V4_AA_LOSS_COST=1` の効果確認**:
   - `sweep_rec.py` に `--env ...:OPENWARS_V4_AA_LOSS_COST=1` を足して 12 seed（T14 上限）を回し、基準（勝率 12/12, T14 敵残存 14.00, 価値差 +40,182）と比較。
2. **第 2 弾（間接フェーズの最小修正・別スイッチ）**:
   - `allocate_indirect_phase` の `cost * 2 > rem_funds` 制限緩和＋敵単価込み Gold 評価を入れ、重自走砲が選ばれるようにして Stage 1 / Stage 2 で検証。
3. **第 3 弾（直接フェーズの最小修正・別スイッチ）**:
   - `reserve` 適正化・序盤装甲車強制枠の撤廃・Gold 価値交換化を検証。

## 制約・注意事項
- ルール前提: 生産は首都から 3 マス以内の拠点のみ可能。戦闘は同時解決（攻撃前 HP 基準の反撃）。
- 複雑性を増やさない（既定オフの最小差分で 1 つずつ効果検証し、効かない案は撤回する）。
- 単体テスト全件実行・内部スコア依存の脆いテスト追加は不要。品質確認は `cargo fmt --all -- --check` と `cargo clippy --all-targets --all-features -- -D warnings` を使用。

---

## 4. Stage 2 結果: `OPENWARS_V4_AA_LOSS_COST=1`（2026-12-03 クラウド）

- **評価条件**: `map_42` hex、P2 後攻 V4 自前生産（`OPENWARS_FORCED_PURCHASES` なし）、12 seed・T14 上限。基準（上記 23 スイッチ）と試験（基準＋`OPENWARS_V4_AA_LOSS_COST=1`）を同じ sweep で回し、seed ごとの対応のある差で比較。出力 `.tmp/v4_prod_measure/stage2_aa/`。
- 基準は資料の値を再現（T14 敵残存 14.00、価値差 +40,182 / 最小 +3,678）。

| 指標（T14、12 seed 平均） | 基準 | AA_LOSS_COST | 差（±標準誤差） |
|---|---|---|---|
| 勝率 | 12/12 | 12/12 | — |
| **敵残存（主指標）** | 14.00 | **15.83** | **+1.83±2.03（改善 4 / 悪化 8）** |
| 自軍数 | 54.33 | 53.42 | −0.92±4.75 |
| 価値差（P2−P1） | +40,182（最小 +3,678） | +70,442（最小 +23,888） | +30,260±10,244（改善 9 / 悪化 3） |

- **結論**: 合格ライン（T14 敵残存 14.00 未満）を満たさない。主指標は悪化方向（有意ではない）。価値差の改善は副次的な結果。
- 購入内訳（1 局平均）: 対空戦車 2.42→0、対空ミサイル 0→1.25、戦闘ヘリ 4.58→6.92、装甲車 17.25→15.83、重歩兵 5.92→4.92。重自走砲は両方 0。
- 方針「効かない案は撤回する」に従えば撤回候補（コードは既定オフのまま残置、採否はユーザー判断）。

## 5. 第 2 弾（間接フェーズ）Stage 2 結果: 不採用・コード撤回（2026-12-03 クラウド）

- **試した変更**（`allocate_indirect_phase`、試験スイッチ `OPENWARS_V4_INDIRECT_GOLD`）:
  - (a) `cost * 2 > rem_funds` の一律拒否 2 か所を外す（`cost + min_ground_cost` と空き地上工場分の予備は残す）。
  - (b) 射撃価値を HP% から「削る HP% × 敵価格」（100G 単位）に変える。足切り（`max_single < 25 && weighted < 45`）は HP% のまま。
- **評価条件**: 第 4 節と同じ（自前生産・12 seed・T14・seed 対応の差）。

| T14（12 seed 平均） | 基準 | (a)+(b) | (a) のみ |
|---|---|---|---|
| 勝率 | 12/12 | 12/12 | 12/12 |
| **敵残存（主指標）** | 14.00 | **16.42（+2.42±1.52、悪化 9）** | **19.42（+5.42±1.86、悪化 9）** |
| 自軍数 | 54.33 | 43.92（−10.42±5.23） | 41.33（−13.00±3.91） |
| 価値差 | +40,182 | +54,511（+14,329±9,937） | +45,983（+5,801±8,501） |
| 購入（1 局平均） | 重自走砲 0・ロケット 3.67・軽歩兵 75.8・装甲車 17.3 | 重自走砲 1.92・ロケット 1.25・軽自走砲 1.08・軽歩兵 68.0・装甲車 12.0 | 重自走砲 2.25・ロケット 2.50・軽歩兵 65.3・装甲車 12.2 |

- **結論**: どちらも主指標が悪化し不採用。コードは撤回した。
- **分かったこと**:
  - 制限を外すと重自走砲は T6〜T7 に集中して買われ（12 局中 T6 に 12 回）、その手番の軽歩兵・装甲車が削られて自軍が 10〜13 体減る。今の V4 で「重自走砲 0 体」は欠陥というより、序盤に 16,500 を 1 門に使わないことで前線の頭数を保っている面がある。
  - 金額評価は、間接 4 門の枠を対装甲の砲（重・軽自走砲）に回し、歩兵を削るロケットを減らす。頭数で測る敵残存には逆効果。
  - 人間が重自走砲をどの手番に買うかは未確認（人間ログがクラウドにない）。次に間接を触るなら、人間の購入手番と、そのときの前線の頭数を先に確かめる。

## 6. 人間の重自走砲の買い方（人間ログ・`purchases.json` より、2026-12-03）

| 手番 | 人間: 手番開始の資金 / 拠点 | 人間の購入 | V4 基準: 拠点 / 収入 | V4 基準の購入（12 seed 平均） |
|---|---|---|---|---|
| T1 | 8,000 / 5 | 軽歩兵 5（5,000） | 5 / 8,000 | 軽歩兵 3・装甲車 1（7,200） |
| T2 | 11,000 / 5 | 軽歩兵 5（5,000） | 5 / 8,000 | 軽歩兵 4・装甲車 1（8,200） |
| T3 | 14,000 / 5 | 軽歩兵 5（5,000） | 8 / 11,000 | 軽歩兵 4・装甲車 1（8,200） |
| T4 | 21,950 / 10 | **重自走砲**・軽歩兵 5（21,500） | 12 / 15,000 | 軽歩兵 7・装甲車 1（11,200） |
| T5 | 18,380 / 15 | 対空ミサイル・ロケット（18,200） | 18 / 21,000 | 対空戦車 1・軽歩兵 3・装甲車 1.5（14,800） |
| T6 | 20,737 / 18 | **重自走砲**・軽歩兵 1（17,500） | 19 / 23,000 | 10.2 体（20,517） |

- 人間は T1〜T3 に毎手番 3,000 を残し（軽歩兵 5 体だけ）、T4 に重自走砲を買う。T5・T6 は 2 体ずつで、頭数より高価な部隊を優先する。T7 以降は 25,000〜33,000 を持ち越す。
- V4 は T1〜T3 に装甲車を足して資金を使い切り、占領は人間より速い（T3 拠点 8 vs 5、T5 18 vs 15）。T4 は 11,200 しか使えず重自走砲に届かない。
- 第 5 節の制限撤廃版は、重自走砲を T6（接敵の手番）に頭数を削って買い、T6 の自軍が 31.8 → 23.4 に落ちた。人間は接敵前（T4）に、序盤の貯蓄で買っている。
- 重自走砲 0 体の根本は「間接の一律拒否」ではなく、③「貯蓄ゼロ」（接敵前に高価な部隊のために貯める判断がない）側にある可能性が高い。

## 7. 強制購入で上限を確認（T4 の重自走砲・序盤の貯金、2026-12-03）

- **目的**: 貯金・予約の仕組みを作る前に、「T4 に重自走砲がいれば今の V4 でも良くなるか」を確かめる。
- **条件**: 自前生産の 12 seed 通し対局（T14）。`OPENWARS_FORCED_PLAYER=2` と `OPENWARS_FORCED_PURCHASES` で列にある手番だけ強制し、以降は V4 自身の生産。T1〜T4 の V4 の購入は全 seed で同じ（T1〜T3 は毎手番 軽歩兵 3〜4＋装甲車 1）。列は `.tmp/forced_heavy/*.json`。
- **注意**: 購入が同じでも、強制した手番があるだけで結果が変わる（V4 自身の T1〜T4 を強制した C: 敵残存 16.50、強制なし 14.00）。比べるのは、同じ手番を強制した対照との差だけ。

| 比較（T14、seed 対応の差） | 敵残存 | 自軍数 | 価値差 |
|---|---|---|---|
| H（T1〜T3 装甲車→軽歩兵で貯金、T4 重自走砲＋軽歩兵 4）vs C（T1〜T4 V4 自身） | 16.33 vs 16.50（−0.17±1.55、改善 5 / 悪化 7） | −8.58±3.88 | +6,589±9,630 |
| S（T1〜T3 装甲車→軽歩兵、T4 以降 V4）vs C3（T1〜T3 V4 自身、T4 以降 V4） | **12.75 vs 14.92（−2.17±1.16、改善 8 / 悪化 4）** | +4.75±1.98 | +3,919±8,792 |

- **T4 の重自走砲に効果はない**（H vs C）。T4 に買えても、今の V4 の動かし方では敵残存は変わらず、自軍が 8.6 体減る。→ 重自走砲のための貯金・予約の仕組みは作らない。
- **序盤の装甲車を軽歩兵に替えると良くなる**（S vs C3）。T4 の拠点 14 vs 12 と占領が速い。S は余った資金を T4 にロケット 1・装甲車 2・重歩兵 1 などに使っており、貯めたままにはなっていない。効いているのが「貯金」か「占領できる歩兵が増えたこと」かは、この比較では分けられない（頭数は同じで、装甲車は占領できない）。
- 序盤の装甲車は、根本原因 ③ の「地上の機動戦闘部隊が未配備なら装甲車を強制する」（`allocate_direct_combat_phase`、`has_mobile_ground_combat`）で毎手番 1 両買われている可能性が高い。次はここを最小差分で試す。

## 8. V4 の行動を cpRWP にして測り直し（2026-12-03）

- 第 4〜7 節の V4 の行動は two_cp（`ivkBReSCPcLST_cp`）。HANDOFF.md の続き7・8 の cpRWP（two_cp＋`PRODUCTION_BEFORE_REPAIR`・`NO_WAIT_ON_PRODUCTION`・`PLUG_ENTRY`）で、自前生産の基準と強制購入（第 7 節と同じ列）を測り直した。12 seed・T14、出力 `.tmp/cprwp_prod/run/`。

| 比較（T14、seed 対応の差） | 敵残存 | 自軍数 | 価値差 |
|---|---|---|---|
| 自前生産: cpRWP vs two_cp | 15.33 vs 14.00（+1.33±1.25、改善 2 / 悪化 10） | +0.58±2.82 | +5,184±5,482 |
| 強制の副作用: C3（T1〜T3 を V4 自身の購入で強制）vs cpRWP 自前 | 19.17 vs 15.33（+3.83±1.25） | −4.83±2.49 | −11,977±8,500 |
| S（T1〜T3 装甲車→軽歩兵）vs C3 | **16.42 vs 19.17（−2.75±1.65、改善 8 / 悪化 4）** | +4.42±3.01 | +21,050±7,684 |
| H（T4 重自走砲）vs C（T1〜T4 V4 自身） | 16.50 vs 15.92（+0.58±1.78） | −9.50±4.33 | −11,068±8,305 |

- **自前生産では cpRWP は two_cp より敵残存が多い**（+1.33、悪化 10 seed）。cpRWP は人間の購入列を強制した条件で評価された構成で、自前生産では主指標の改善が出ていない。
- 序盤の装甲車→軽歩兵（S vs C3）は two_cp と同じ向き（−2.75）。T4 の拠点 14 vs 12。T4 の重自走砲（H vs C）は two_cp と同じく効果なし。
- **強制購入の副作用が大きい**: 同じ購入を強制するだけで敵残存が +3.83（two_cp では +0.92）。S は強制なしの cpRWP 基準（15.33）より悪い（16.42）。強制購入の比較は「同じ手番を強制した対照との差」だけが読める。効果の大きさは、生産ロジックに入れて強制なしで測り直す必要がある。
