# V4 生産ロジック改善：3分割アーキテクチャ設計と評価計画

- 作成日: 2026-12-02
- 対象ブランチ: `wip/work-20261202`（ベース: `codex/map42-produce-plan`）
- 対象モジュール: `engine/src/ai/v4/unified_production/`
- ルール前提: 生産は自軍首都からグリッド距離 3 マス以内の拠点のみ可能（`PRODUCTION_RANGE = 3`）。戦闘は同時解決（撃破する攻撃にも攻撃前 HP 基準の反撃が発生する）。

---

## 1. 背景：現行 V4 の購入実態と 4 つの根本原因（手順 1〜3 の結果）

### 手順 1（実態計測：`map_42`, hex, P2 後攻, 人間 1 局 vs 現行 V4 12 seed 平均）

| 指標 | 人間 (1 局) | 現行 V4 (12 seed 平均) | 特徴的なギャップ |
|---|---:|---:|---|
| 総購入金額 / 支出率 | 249,000 / 73.4% | 266,383 / 95.3% | V4 は毎ターンほぼ全額使い切る（繰越 646 vs 5,473） |
| 施設稼働率（生産/空き） | 80/127 (63.0%) | 111.9/130.6 (85.7%) | V4 は全空き工場を埋める（計 111.9 体 vs 80 体） |
| 主力高価兵器 | 重自走砲 2, 対空ミサイル 2, 中戦車 2, 爆撃機 2, ロケット 4 | **重自走砲 0, 対空ミサイル 0**, 中戦車 0.25, 爆撃機 0.17 | 高価な決戦兵器が買えず装甲車 (17.25)・重歩兵 (5.92) に偏重 |
| 未稼働率 / リードタイム | 18.8% / +1.45 T | 31.5% / +1.91 T | 過剰生産により遊兵が増大（重歩兵は未稼働 69%） |

### 手順 3（`scoring.rs` コード診断で特定した 4 つの根本原因）

1. **重自走砲（16,500）が 0 体**: `allocate_indirect_phase`（`scoring.rs` L1332-1338）で敵にコスト 10,000 以上の直接車両がいない限り `stats.cost * 2 > alloc.rem_funds` を拒否しており、25,000 収入帯では常に 33,000 未満のため候補から除外される。
2. **対空ミサイル（12,000）が 0 体**: `allocate_anti_air_phase`（L615-629）が「敵航空損害 + 購入額」のみを最小化しており、自軍対空が前線で受ける反撃・1T 被弾損耗（対空戦車の戦死率 69%）をコストに算入していない。また反撃計算（L595-612）が攻撃後 HP `post_hp` 基準になっている。
3. **中戦車・爆撃機が買えず貯蓄ゼロ**: `allocate_direct_combat_phase`（L1644-1676）で全空き工場分の `reserve` を差し引くため `max_spend` が圧迫されて 18,000〜22,000 帯が候補に入らず、さらに `has_mobile_ground_combat` 未配備時の予約解除により T1〜T3 から装甲車を購入して資金を使い切る。「今ターン買わずに貯蓄する」選択肢がない。
4. **装甲車（4,200）過剰量産＆局面切り替え不可**: 直接戦闘スコア（L1883-1897）が敵単価を掛けない HP% 差 `deal - 0.75 * counter_dmg` であり、敵戦車への打撃より歩兵への高打撃（装甲車）が高く評価される。

---

## 2. 手順 4：3 分割アーキテクチャ設計（`OPENWARS_V4_PROD_3PHASE=1`, 既定オフ）

`scoring.rs` 内の混在した制約・予算予約・兵種採点・施設割当を以下の 3 つの責務へ分離する。マップ固有の座標・手番・重み定数は一切使用しない。

```text
BoardScan / UnifiedBoardExtras / ThreatContext
  │
  ▼ [責務1] budget: 支出量と頭数の決定
  │   → BudgetPlan { spend_budget, savings_reserve, capture_slots,
  │                  aa_needed, heavy_slots, max_ground_units, push_phase }
  ▼ [責務2] composition: 兵種構成の決定（施設座標に非依存）
  │   → Vec<RequestedUnit { unit_type, role, domain_air, desired_anchor, ... }>
  ▼ [責務3] placement: 施設と配置の決定（首都3マス以内・占有と退去考慮）
      → (Vec<PlannedProduction>, ProductionPlanTrace)
```

### 各責務の入出力と役割（枠数ハードコード全廃・限界純価値モデル v3）

1. **責務 1：`budget`（支出量）**
   - **入力**: `scan.funds`, `expected_income`, 空き施設数（`free_ground`, `free_air`）, 接敵有無, 敵戦闘航空機有無, 生産可能間接火力の最高コスト
   - **出力**: `BudgetPlan { spend_budget, savings_reserve, free_ground, free_air, allow_structural_slots }`（枠数ハードコード全廃）
   - **役割**: 未接敵序盤の占領分限定支出と、接敵時 `expected_income < target_heavy_cost && funds + expected_income >= target_heavy_cost` の不足分貯蓄だけを決定。何体・どの割合で買うかは責務 2 の限界純価値と機会費用に委ねる。
2. **責務 2：`composition`（兵種構成：`NetGain + FillValue` 貪欲選択）**
   - **入力**: `BudgetPlan`, `damage_chart`, `available_types`, `WeaponProfileTable`, `ThreatContext`
   - **出力**: `Vec<RequestedUnit>`
   - **役割**: すべて **4 ターン評価窓 (`EVAL_HORIZON = 4`)**・Gold 価値（`ダメージ% × 単価`）・**同時解決ルール（攻撃前 HP 基準の反撃）** で各兵種の限界純価値 `NetGain(u) = capture_gold + combat_gold - unit_loss_gold` を算出。
     - 毎回 `NetGain(u) + FillValue(残り予算・施設で買える歩兵価値)` が最大のユニットを 1 体ずつ選び、主目標への 1 撃分を `enemy_rem_hp` から減算（占領物件も除去）することで、枠数固定なしに重複購入と前線歩兵不足の双方を防ぐ。
     - 間接射程は `pos_proj` への射程内（1.0 倍）＋ 1 歩踏み込み待ち伏せ圏 `max_range + 1`（0.7 倍）を評価する。
3. **責務 3：`placement`（施設と配置）**
   - **入力**: `Vec<RequestedUnit>`, `scan.free_facilities`（首都 3 マス以内）, `TurnDistCache`
   - **出力**: `(Vec<PlannedProduction>, ProductionPlanTrace)`
   - **役割**: 間接は安全射点へ最速到達の施設、航空は目標最寄りの空き空港、直接・占領は `desired_anchor` への実移動ターン最小施設へ割り当て、`optimize_unified_facility_assignments` でねじれを解消する。占有により出せない場合は安全にスキップし、トレースへ記録する。

### 弱点解消対応表

| 特定した弱点 | 3 分割での解消箇所 |
|---|---|
| ① 重自走砲 0 体（`cost * 2` 制限） | **責務 1** で貯蓄・主力予算を確保し、**責務 2** で一律半額制限を撤廃。 |
| ② 対空ミサイル 0 体（戦死コスト無視） | **責務 2** に同時解決反撃＋1T 被弾損耗（Gold）を導入。 |
| ③ 中戦車・爆撃機不可＆貯蓄ゼロ（全空き工場 `reserve`・強制装甲車） | **責務 1** で `reserve` を必要頭数ベースへ分離し、貯蓄（見送り）を導入。 |
| ④ 装甲車・重歩兵過剰（HP% 採点・端数買い） | **責務 2** を Gold 交換÷到着ターン数に統一し、端数での非主力買いを停止。 |

---

## 3. 良し悪しの判定計画（`HANDOFF.md` 準拠・3 段階評価）

同一バイナリで **OFF（現行 V4）vs ON（`OPENWARS_V4_PROD_3PHASE=1`）** を A/B 比較する。

### Stage 1：オフライン分岐評価（77 盤面: 人間 11 ＋ AI 66 / 3〜4 手番後）
[eval_production_branches.py](file:///d:/kakizaki/My_Documents/Program/openmahjong/openwars/.tmp/wt-20261202/scripts/map42_analysis/eval_production_branches.py) を用いて、`HANDOFF.md` 準拠の詳細メトリクスを比較する：
- **殲滅力（主指標）**: 敵残存数（平均・最大・対 V4 差）→ **減少すること**
- **自軍健全性**: 自軍生存数・自軍 HP 合計・HP50 未満の自軍数 → 損耗過多で戦線が痩せないこと
- **防衛・陣地線**: 森（`y == 7`）の自軍数・自陣侵入（`y <= 6`）の敵数 → 陣地維持・侵入非増加
- **押し上げ・占領**: 進出（`y >= 8`）の自軍数・所有拠点数・収入差 → 中〜終盤の押し上げが維持/改善
- **戦力収支（補助）**: 部隊価値差（`P2 - P1`）・生産実態（支出率・購入兵種）

### Stage 2：`map_42` 12 seed 通し対局（自前生産・`OPENWARS_FORCED_PURCHASES` なし）
- **合格ライン**: 勝率 **12/12 維持**、T14 敵残存数 **14.00 体未満へ改善**、T14 部隊価値差（平均 +40,182 / 最小 +3,678）改善、思考時間同等以下。
- あわせて [measure_v4_production.py](file:///d:/kakizaki/My_Documents/Program/openmahjong/openwars/.tmp/wt-20261202/scripts/map42_analysis/measure_v4_production.py) で支出率・施設稼働率・兵種多様性・未稼働率の改善を確認。

### Stage 3：他マップ汎用性チェック
- `map_6`, `map_20` 等（各 2〜4 seed、先攻・後攻）でパニックゼロ・勝率と最終価値差に重大退行がないことを確認。

---

## 4. 実験結果と方針転換（2026-12-03）

### 3 分割試作（v1〜v3）の Stage 1 検証結果と不採用の結論
- `three_phase/` としてゼロから 3 分割（v1: 枠数制限、v2: 物理貯蓄+4T窓、v3: 枠数ハードコード全廃+`NetGain+FillValue`）を実装し、77 盤面で Stage 1 評価を行った。
- いずれも 3T 敵残存が `18.81 → 21.66〜21.81`、進出 `y>=8` が `6.88 → 3.55〜4.14` へと退行した（単一 Gold 式では `MdTank` 1強になり対空・間接・航空が選ばれず、枠数決め打ちでは前線歩兵が不足した）。
- これを受け、`three_phase/` は削除し、**現行 `scoring.rs` の役割別フェーズ構造をベースに、手順 3 で特定した 4 つの欠陥を 1 つずつ最小差分で修正・Stage 1 検証する方針**へ切り替えた。

### 最小修正第 1 弾：`OPENWARS_V4_AA_LOSS_COST=1`（既定オフ）
- `allocate_anti_air_phase` にて、購入額のみではなく「同時解決反撃（攻撃前 HP 基準）＋射撃位置 1T 被弾による実質資産損耗額（80% 以上損耗は再展開不能ペナルティ加算）」で評価するよう修正。
- **Stage 1 結果（77 盤面）**:
  - 人間盤面 (11): 3T 敵残存 `14.73 → 14.55`、敵侵入 `0.18 → 0.00`、価値差 `+83,767 → +88,641`（全面改善）。
  - AI 盤面 (66): 3T 価値差 `+14,827 → +16,714`（4T `+18,794 → +23,439`）、敵侵入 `0.17 → 0.14` と改善する一方、`AntiAir (5,500)` → `Missiles (12,000)` への置換で地上買いが減り、3T 敵残存は `19.48 → 21.42` となった。

