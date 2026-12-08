# 砲台の運搬先を人間ログと突き合わせる解析（map_20）

Issue #115 の調査用。V4 の砲台（`砲台`、射程 3〜6、移動力 1）を補給輸送車で運ぶとき、
人間がどこへ運んで降ろしたかを再現できる評価・ロジックを探す。

## データ

**人間ログはリポジトリに含めない（Google ドライブの `openwars/map_20` に置く）。** 実行前に、次の 2 ファイルを `data/` へ置くこと。`data/` は `.gitignore` 済み。
ドライブにあるのは `.jsonl` だけ。`seed0.json` はリポジトリ直下で次のように作る。

```bash
uv run python scripts/convert_human_log.py --input scripts/artillery_destination/data/battle_map20_v200_vs_human.jsonl \
  --output scripts/artillery_destination/data/human_map20_seed0.json --map map_20
```

| ファイル | 内容 |
|---|---|
| `data/battle_map20_v200_vs_human.jsonl` | 人間（P2）対 V200（P1）の対局ログ。T34 で人間が全滅勝ち。**991 行目以降が本局**（それより前はやり直した記録） |
| `data/human_map20_seed0.json` | 上のログを分岐シミュレーター用に変換したもの（`branch_vs_human.py` が使う） |

`TurnSnapshot(t, p)` はプレイヤー p の手番 t の**初め**の盤面。`TurnSnapshot(t+1, 1)` は人間（P2）の手番 t を終えた盤面に当たる。
積荷の部隊はスナップショットに含まれない（`UnitProduced` から種類を引く）。

## 実行のしかた（リポジトリ直下から）

中間データは `.tmp/artillery_destination/` に書く（Git 管理外）。

```bash
D=scripts/artillery_destination
python -X utf8 $D/dest_features.py              # 積んだ手番の全候補マスの特徴 → dest_features.json
python -X utf8 $D/dest_features.py --all-turns  # 運搬中の全手番 → dest_features_all.json
python -X utf8 $D/dest_features.py --at-drop    # 降ろした手番の盤面（候補は積んだ手番の位置から） → dest_features_atdrop.json
python -X utf8 $D/dest_phase.py                 # 静的評価: 接触なし→Z2／あり→A（現時点の最良）
python -X utf8 $D/dest_accuracy.py              # 静的評価の当たりを運搬の段階ごとに集計
python -X utf8 $D/rollout.py                    # 手番を進める試験（式で輸送車だけ動かし、他は人間ログどおり）
python -X utf8 $D/rollout_oracle.py             # 同、前線の計画を人間ログの実現値で与える（1段目の検証）
python -X utf8 $D/rollout_criteria.py           # 1段目にユーザーの判断基準（3/C・B・A）を1つずつ足した表（-v で経過、--all-detours で方面の帯を変える）
```

`dest_features.py` は 1 回あたり数分かかる。

## スクリプト

| ファイル | 役割 |
|---|---|
| `hexlib.py` | odd-r の六角距離 |
| `site_features.py` | 共通部品。ログ読み込み（`ev`・`snaps`・`utype`）、`board_at`（手番の途中までの人間の行動を再生した盤面）、移動コスト付きの到達（`reach`）、射撃価値（`shot_value`）、脅威の近似 |
| `multi_turn_site.py` | 運搬の一覧 `trips`（砲台・積んだ手番・降ろした手番・輸送車・降ろし先） |
| `dest_features.py` | 候補マスごとの特徴（経路の迂回量、敵・前衛との距離、射撃価値、敵の進路、要衝、取られないか等） |
| `dest_spread.py` / `dest_unify2.py` / `dest_phase.py` | 静的評価の式（要衝 Z2、経路上の最初の接触 A、局面の切り替え）。後ろのファイルが前のファイルを `exec` で読む |
| `dest_accuracy.py` | 静的評価の段階別の当たり |
| `rollout.py` | 手番を進める試験。輸送車と対象の砲台だけを式で動かし、他の部隊は人間ログの位置を使う |
| `rollout_oracle.py` | 上に「前線の計画（人間の手番の終わりの前衛の位置）」を与える版。ロジックの良し悪しを見込みの誤差と切り分ける |
| `rollout_criteria.py` | `rollout_oracle.py` にユーザーの判断基準（決めて待つ・前衛の足元・散らす・方面）を入れた版。基準を1つずつ足した当たりの表を出す |
| `front_track.py` | 経路上の自軍の最前線（敵首都までのコスト）を手番ごとに出す |
| `move_step_safe.py` | 手番ごとの輸送車の進め方の当たり（人間の位置から 1 手番だけ） |
| `heavy_hits.py` | 対局結果から、砲台が中戦車・重自走砲を撃った数を数える（主な物差し） |
| `branch_vs_human.py` | 人間の盤面から分岐した結果の降ろし先を、人間の降ろし先と並べる |
| `branch_foot_plan.py` | 人間が砲台を積んだ直後の盤面 15 か所から分岐させ、V4 が同じ砲台をどこへいつ降ろすかを記録する（`on` で `OPENWARS_FERRY_FOOT_PLAN=1`） |
| `branch_foot_summary.py` | `branch_foot_plan.py` の結果を seed をまとめて集計する |
| `branch_foot_block.py` | 同じ分岐ログの `FERRY-BLOCK`（降ろさなかった手番。味方が居なければ降ろせたか）と `FERRY-REPLAN`（行き先の選び直しの理由）を集計する |

## これまでの結果（2026-12-08 更新）

| 物差し | 最良 | 内容 |
|---|---|---|
| 積んだ手番の盤面で、人間の降ろし先（1 マス以内）が 1 位 | 9/15 | 接触なし→要衝の上（Z2）／あり→経路上で最初に敵と接するマス（A）。3 手番以内の運搬は 9/10、4 手番以上は 0/5 |
| 降ろす手番に、輸送車から 1 手番で届く範囲で降ろすマス | 14/15 | 射程内の中戦車・重自走砲の数で選ぶ |
| 手番を進めて人間と同じ所へ降ろせるか（式だけ） | 5/15（1 マス以内） | `rollout.py` |
| 同、前線の計画を正解で与える | 7/15（1 マス以内）、10〜12/15（2 マス以内） | `rollout_oracle.py` |
| 同、ユーザーの判断基準を入れる | 14/15（1 マス以内、方面の帯 迂回≤3）、13/15（迂回≤2・帯なし） | `rollout_criteria.py` |

詳しい経緯・否定した仮説・ユーザーの判断基準は、リポジトリ直下の `HANDOFF.md` を参照。
