# map_42 後攻・人間購入列を固定する例（廃止）

このページが説明していた手順は使えない。人間の購入列をAIに強制する環境変数（`OPENWARS_FORCED_PURCHASES`、`OPENWARS_FORCED_PLAYER`）と、実験スイッチ（`OPENWARS_UNIFIED_PRODUCTION`、`OPENWARS_V4_*`、`OPENWARS_PRODUCTION_BLOCK_TRIAL` など）は、実験コードの一本化で engine から削除した。実験スイッチの構成は常時オンの既定挙動になっている。

旧手順が必要なら、一本化の直前のコミットでこのファイルを読む。通常の比較は `SKILL.md` の `run_matchup_sweep.py` の例を使い、環境変数は診断用の `OPENWARS_TRACE_*` だけを渡す。
