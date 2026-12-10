#!/bin/bash
# 使い方: SEEDS="$(seq -s' ' 1 16)" runs.sh <出力名> <bin名> [追加の --env ...]
# 評価条件: map_20, P2, 人間の購入を両軍に固定, SEEDS の seed（既定 1〜8）, T34 まで, 4 並列
out=$1; bin=$2; shift 2
cd "$(git rev-parse --show-toplevel)"
for s in ${SEEDS:-1 2 3 4 5 6 7 8}; do
  echo "uv run python scripts/run_branch_sim.py --logs .tmp/art20/logs --out-dir .tmp/art20/$out/s$s --from 1 --turns 34 --warmup 0 --map map_20 --player 2 --jobs 1 --seed $s --bin .tmp/art20/bin/$bin --env OPENWARS_FERRY_FOOT_PLAN=1 --env OPENWARS_ACTION_LOG=1 --env BRANCH_FORCED_PURCHASES=$PWD/.tmp/art20/forced_purchases.json --env BRANCH_FORCED_PLAYERS=1,2 $*"
done | xargs -P 4 -I{} sh -c '{} > /dev/null 2>&1'
