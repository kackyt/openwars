# 進軍路の判断（主戦場・生産の送り先）の照合と、見積もりの調査（map_20）

V4 の進軍路の判断（`engine/src/ai/v4/capital_route/force_demand.rs` の `concentrate_route_efforts`）を、
人間ログから作った正解と照合するスクリプトと、2026-12-10 に行った「削り合いの見積もり」の調査のスクリプト。
結果と経緯は `HANDOFF.md` の「進軍路の判断」の節を見る。

調査のスクリプトは、その場で回した物をそのまま置いている（引数の検査や後片付けはしていない）。
どれもリポジトリ直下から実行し、出力の JSON は `.tmp/route_posture/` に書く。

## 評価条件

- map_20、hex、P2 視点、seed 1〜16、T34 まで。
- 両軍の生産を人間ログの購入に固定する（`BRANCH_FORCED_PURCHASES`、`BRANCH_FORCED_PLAYERS=1,2`）。
- 動かすのは両軍とも V4。結果は seed の分布（平均±標準偏差）で比べる。

## 準備

```bash
mkdir -p .tmp/art20/logs .tmp/art20/bin .tmp/route_posture
# 人間ログを branch_sim の形に変換したもの
cp scripts/artillery_destination/data/human_map20_seed0.json .tmp/art20/logs/seed0.json  # 作り方は HANDOFF.md の Resume Instructions
python3 scripts/route_posture/make_forced_purchases.py      # .tmp/art20/forced_purchases.json
cargo test --release -p engine --test branch_sim --no-run   # 表示された実行ファイルを .tmp/art20/bin/<名前> にコピー
```

## 照合（判断が正解と合っているか）

```bash
SEEDS="$(seq -s' ' 1 16)" bash scripts/route_posture/runs.sh <出力名> <bin名> --env OPENWARS_CONCENTRATE_DEBUG=1
python3 scripts/route_posture/judge.py <出力名>
```

- 正解（`judge.py` の `label_turns`）: 西の P1 初期6拠点のうち P2 が5以上、かつ西の P1 戦力が15k以下になるまでは主戦場=西（西は攻め、北東は守り）。
  なった後は生産を北東へ向け、北東も攻める。西の攻勢は緩めない。
- AI の判断は `ROUTE_ORDERS` 行（`OPENWARS_CONCENTRATE_DEBUG=1`）から読む。手番 T の判断を、手番 T-1 の終わりの盤面から決めた正解と比べる。
- 16 seed で 8〜10 分（4 並列）。

## 見積もりの調査（再現する場合）

調査には、コミットしていない一時的なデバッグ出力（`ROUTE_UNIT` 行と `BOARD` 行）が要る。

```bash
python3 scripts/route_posture/debug_patch.py   # 作業ツリーに入れる（コミットしない）
cargo test --release -p engine --test branch_sim --no-run   # → .tmp/art20/bin/branch_sim_kc1b
SEEDS="$(seq -s' ' 1 16)" bash scripts/route_posture/runs.sh kc1b_dbg branch_sim_kc1b \
  --env OPENWARS_CONCENTRATE_DEBUG=1 --env BRANCH_BOARD_DUMP=1
git checkout engine/src/ai/v4/capital_route/force_demand.rs engine/tests/branch_sim.rs   # 戻す
```

| スクリプト | 中身 |
|---|---|
| `layered.py` | 手番ごとに「届く敵」とだけ戦う見積もり（エンジンと同じ移動・ZOC・ダメージ式＋乱数の期待値5）。`Sim` が本体 |
| `layered_eval.py <run> <oracle\|income\|none>` | 4手番・既にいる部隊で、見積もりと実際を比べる（60判断） |
| `layered_prod.py <run> <Tmin> <Tmax>`、`prod_cmp_eval.py` | 生産を西／北東に足した8手番の見積もりで送り先を選び、正解と照合する |
| `prod_split.py`、`prod_split2.py`（`P1PROD=top\|repeat6`）、`prod_split_eval.py`、`prod_split_eval2.py` | 見積もりと実際を、既にいる部隊（8手番）と生産した部隊（7手番）に分けて比べる |
| `mdtank*.py`、`target_rank.py` | 生産した中戦車の削られた量の内訳。P1 の砲の射程に入った回数と、撃った相手の選び方 |
| `dealt_why.py`、`dealt_why_eval.py` | 既にいる部隊が削った量の内訳（相手の兵種・出どころ・位置） |
| `p1prod_pred.py` | P1 の生産の見込み方の比較 |
| `macro_fit.py` | 集計値から当てる粗い近似（seed を1つずつ抜いて当てる） |
| `trend.py` | 直近の実際の削り合いを延ばす近似 |
| `west_state.py`、`west_keep.py` | 西の拠点数・戦力の手番ごとの集計（`judge.py` が使う） |
