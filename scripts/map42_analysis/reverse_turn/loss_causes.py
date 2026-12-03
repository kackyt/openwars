"""自手番＋敵手番の比較（enemy_turn.py の出力）で、敵手番に倒された自軍の部隊ごとに、
倒される前の状態（P2 手番後の位置・HP、敵側の空いた隣接マス）と、撃った敵（直接/間接、撃った位置）を集計する（診断用）。

使い方: python3 scripts/map42_analysis/reverse_turn/loss_causes.py <作業ディレクトリ> <手番> <行名,...>
  行名は enemy/<行名>.txt（例 human-o-w3,ivkBReSCPcLST_cpRWP-o-w3）。
"""
import collections
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
from breakthrough import neighbors  # noqa: E402

INDIRECT = {"ロケットランチャー", "軽自走砲", "重自走砲", "砲台", "対空ミサイル"}


def analyze(path, turn):
    runs = [json.loads(line[6:]) for line in open(path, encoding="utf-8")]
    runs = [d for d in runs if d["job"]["turn"] == turn]
    stat = collections.Counter()
    for d in runs:
        occ = {(u[3], u[4]): u for u in d["after_p2"]}
        p1_after = {(u[3], u[4]): u for u in d["after_p1"] if u[1] == 1}
        # 自軍の部隊ごとに、受けた攻撃を記録する
        hits = collections.defaultdict(list)
        for step in d["p1_trace"]:
            m = re.search(r"target_pos: GridPosition \{ x: (\d+), y: (\d+) \}", step["command"])
            if not m or not step["command"].startswith("Attack"):
                continue
            tile = (int(m.group(1)), int(m.group(2)))
            attacker = p1_after.get(tile)
            kind = "間接" if attacker and attacker[2] in INDIRECT else "直接"
            for c in step["changed"]:
                if c["side"] == 2:
                    hits[tuple(c["from"])].append((kind, tile[1], c["hp"][1] == 0))
        for pos, u in occ.items():
            if u[1] != 2 or u[2] in ("爆撃機",):
                continue
            killed = any(k for _, _, k in hits[pos])
            free = sum(1 for n in neighbors(*pos) if n not in occ and n[1] > pos[1])
            key = "倒された" if killed else "生存"
            stat[(key, "数")] += 1
            stat[(key, "HP")] += u[5]
            stat[(key, "敵側の空き隣接")] += free
            stat[(key, "受けた攻撃")] += len(hits[pos])
            for kind, y, _ in hits[pos]:
                stat[(key, f"{kind}から")] += 1
                if kind == "直接":
                    stat[(key, f"直接 y={y}")] += 1
    n = len(runs)
    out = {}
    for key in ("倒された", "生存"):
        cnt = stat[(key, "数")]
        out[key] = {"数": round(cnt / n, 2)}
        if cnt:
            out[key].update({k: round(stat[(key, k)] / cnt, 2) for k in ("HP", "敵側の空き隣接", "受けた攻撃")})
            out[key].update({k: round(v / n, 2) for (kk, k), v in sorted(stat.items()) if kk == key and ("から" in k or "y=" in k)})
    return out


def main():
    work, turn, rows = sys.argv[1], int(sys.argv[2]), sys.argv[3].split(",")
    for row in rows:
        print(row, json.dumps(analyze(Path(work) / "enemy" / f"{row}.txt", turn), ensure_ascii=False))


if __name__ == "__main__":
    main()
