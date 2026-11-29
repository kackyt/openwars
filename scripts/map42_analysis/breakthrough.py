"""局所突破の見逃しの分類（診断用）。

V200（P1）が手番 T+1 に生産した 1 体ごとに、その直前の V4（P2）手番 T で
生産マスを塞げたかを、手番 T 開始時の実盤面から判定する。

分類:
  O  : 手番 T の開始盤面のまま、未行動の V4 ユニットがそのマスへ入れた（敵を倒す必要なし）
  A  : 手番 T に倒せる敵 1 体を除けば、撃破に使わない V4 ユニットがそのマスへ入れた
  B  : そのマスの近く（距離 2 以内）に倒せる敵はいたが、除いても入れる後続がいなかった
  N  : そのマスの近くに倒せる敵がいない、または入る経路が 1 体の撃破では開かない
  C  : V4 は手番 T 終了時にそのマスを塞いでいたが、敵手番で排除されて生産された
（O/A/B/N はマスが手番 T 終了時に空いていた場合。C は塞いでいた場合。）

近似（確認済みでない前提）:
  - 撃破判定は乱数補正なしの期待ダメージの和（保守側）。弾薬は残っている前提。
  - 攻撃に使う直接攻撃役は攻撃マスを取り合わない程度に、隣接の空きマス数までしか数えない。
  - 1 体の撃破で開くかだけを見る（2 体以上の同時撃破は数えない）。
  - 燃料は足りる前提。
移動判定は engine の calculate_reachable_tile_costs と同じ規則（ZOC で停止・敵マス通過不可）で、
記録したサーバーの到達可能マスと照合して一致を確認してから使う。
"""

import csv
import glob
import heapq
import json
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
MD = REPO / "engine/src/resources/master_data"
W, H = 12, 14
CAPITAL_P1 = (5, 11)
PRODUCTION_RANGE = 3

# --- マスターデータ ---------------------------------------------------------
land = {int(r["ID"]): r for r in csv.DictReader(open(MD / "landscape.csv", encoding="utf-8"))}
grid = [[int(c) for c in line.split(",")] for line in open(MD / "map/map_42.csv", encoding="utf-8") if line.strip()]
terrain = {(x, y): land[grid[y][x] % 100]["名前"] for y in range(len(grid)) for x in range(len(grid[y]))}
defense = {n: int(r["地形効果"]) for r in land.values() for n in [r["名前"]]}
mv_rows = list(csv.reader(open(MD / "movement.csv", encoding="utf-8")))
mv_head = mv_rows[0][1:]
move_cost = {r[0]: dict(zip(mv_head, map(int, r[1:]))) for r in mv_rows[1:]}
units_md = {r["名前"]: r for r in csv.DictReader(open(MD / "unit.csv", encoding="utf-8"))}
w_rows = list(csv.reader(open(MD / "weapon.csv", encoding="utf-8")))
w_head = w_rows[0]
weapons = {}
for r in w_rows[1:]:
    dm = {}
    for name, v in zip(w_head[5:], r[5:]):
        if name and v not in ("", "-"):
            dm[name] = int(v)
    weapons[r[0]] = (int(r[3]), int(r[4]), dm)


def neighbors(x, y):
    """hex odd-r の近傍（engine の HexGrid::neighbors と同じ）。"""
    even = [(1, 0), (-1, 0), (0, -1), (-1, -1), (0, 1), (-1, 1)]
    odd = [(1, 0), (-1, 0), (1, -1), (0, -1), (1, 1), (0, 1)]
    for dx, dy in (even if y % 2 == 0 else odd):
        nx, ny = x + dx, y + dy
        if 0 <= nx < W and 0 <= ny < H:
            yield nx, ny


def cube(x, y):
    q = x - (y - (y & 1)) // 2
    return q, y, -q - y


def dist(a, b):
    a, b = cube(*a), cube(*b)
    return (abs(a[0] - b[0]) + abs(a[1] - b[1]) + abs(a[2] - b[2])) // 2


def reachable(unit, occ):
    """到達可能マス（engine の calculate_reachable_tile_costs と同じ規則）。occ: pos -> unit。"""
    md = units_md[unit["unit_type"]]
    mtype, mp = md["移動タイプ"], int(md["移動力"])
    start = (unit["x"], unit["y"])
    pid = unit["player_id"]
    best = {start: 0}
    heap = [(0, start)]
    seen = {}
    while heap:
        c, p = heapq.heappop(heap)
        if best.get(p, 1e9) < c:
            continue
        seen[p] = c
        if p != start:
            # ZOC: 敵に隣接するマスに入ったら停止
            if any(occ.get(n) and occ[n]["player_id"] != pid for n in neighbors(*p)):
                continue
        for n in neighbors(*p):
            o = occ.get(n)
            if o and o["player_id"] != pid:
                continue
            tc = move_cost[mtype].get(terrain[n], 99)
            if tc >= 99:
                continue
            nc = c + tc
            if nc <= mp and nc < best.get(n, 1e9):
                best[n] = nc
                heapq.heappush(heap, (nc, n))
    out = set()
    for p in seen:
        o = occ.get(p)
        if p == start or o is None:
            out.add(p)
        elif o["player_id"] == pid and (
            o["unit_type"] == unit["unit_type"]
            or (
                o.get("max_cargo", 0) > len(o.get("cargo_ids", []))
                and unit["unit_type"] in o.get("loadable_unit_types", [])
            )
        ):
            # 合流先、または空きのある自軍輸送ユニットへの搭載
            out.add(p)
    return out


def base_damage(att_type, def_type, d, moved):
    """選ばれる武器の基礎ダメージ（engine の select_weapon と同じ優先順。弾薬は残っている前提）。"""
    md = units_md[att_type]
    for wname in (md["武器1"], md["武器2"]):
        if not wname or wname not in weapons:
            continue
        lo, hi, dm = weapons[wname]
        if lo <= d <= hi and dm.get(def_type, 0) > 0:
            if moved and d > 1:
                return 0  # 間接攻撃は移動後に撃てない
            return dm[def_type]
    return 0


def damage(att, dfn, d, moved):
    b = base_damage(att["unit_type"], dfn["unit_type"], d, moved)
    if b == 0:
        return 0
    return (b * att["hp"] + 105) // (100 + defense[terrain[(dfn["x"], dfn["y"])]])


def kill_plan(target, own, occ, reach):
    """target を倒すのに使う V4 ユニットの組（貪欲）。倒せなければ None。"""
    tpos = (target["x"], target["y"])
    free_adj = [n for n in neighbors(*tpos) if n not in occ]
    options = []
    for u in own:
        upos = (u["x"], u["y"])
        # 動かずに撃つ
        d0 = damage(u, target, dist(upos, tpos), False)
        # 隣接の空きマス（または今いるマス）へ動いて撃つ
        tiles = [t for t in free_adj if t in reach[u["unit_id"]]]
        d1 = damage(u, target, 1, True) if tiles else 0
        if dist(upos, tpos) == 1:
            d1 = max(d1, damage(u, target, 1, False))
        if max(d0, d1) > 0:
            options.append((max(d0, d1), d0 >= d1, u))
    options.sort(key=lambda o: -o[0])
    total, used, direct_slots = 0, [], len(free_adj)
    for dmg, stationary, u in options:
        if not stationary and dist((u["x"], u["y"]), tpos) != 1:
            if direct_slots == 0:
                continue
            direct_slots -= 1
        total += dmg
        used.append(u["unit_id"])
        if total >= target["hp"]:
            return used
    return None


def produced_positions(actions):
    out = []
    for s in actions:
        m = re.match(r"ProduceUnitCommand \{ player_id: PlayerId\(1\), target_x: (\d+), target_y: (\d+)", s)
        if m:
            out.append((int(m.group(1)), int(m.group(2))))
    return out


def load_ai_game(path, rounds):
    """sweep の対局ログから (seed, T, 手番T開始盤面, 手番T終了盤面, T+1 の敵生産マス, 記録到達マス) を返す。"""
    g = json.load(open(path))["results"][0]
    ah = {(a["round"], a["player_id"]): a for a in g["action_history"]}
    seed = Path(path).stem
    for t in rounds:
        a2 = ah.get((t, 2))
        a1n = ah.get((t + 1, 1))
        if not a2 or not a1n:
            continue
        yield seed, t, a2["start_units"], a1n["start_units"], produced_positions(a1n["actions"]), a2["reach"]


EN2JA = {
    "Infantry": "軽歩兵", "Mech": "重歩兵", "Recon": "装甲車", "Tank": "軽戦車", "MdTank": "中戦車",
    "TankZ": "重戦車", "Artillery": "砲台", "LightSpGun": "軽自走砲", "HeavySpGun": "重自走砲",
    "Rockets": "ロケットランチャー", "AntiAir": "対空戦車", "Missiles": "対空ミサイル",
    "Fighter": "軽戦闘機", "HeavyFighter": "重戦闘機", "Bomber": "爆撃機", "Bcopters": "戦闘ヘリ",
    "TransportHelicopter": "輸送ヘリ", "SupplyTruck": "補給輸送車",
}


def load_human_game(path, rounds):
    """人間ログ（jsonl）から同じ形の盤面列を作る。手番開始は TurnSnapshot、終了はイベント再生。"""
    es = [json.loads(line) for line in open(path, encoding="utf-8")]

    def conv(eid, player, x, y, utype, hp):
        ja = EN2JA.get(utype, utype)
        # 輸送力はスナップショットに無いので、装甲車は歩兵 1 体を載せられるとみなす（近似）
        cargo = 1 if ja == "装甲車" else 0
        return {"unit_id": eid, "player_id": player, "x": x, "y": y, "unit_type": ja, "hp": hp,
                "max_cargo": cargo, "cargo_ids": [], "loadable_unit_types": ["軽歩兵", "重歩兵"] if cargo else []}

    starts, ends, produced = {}, {}, defaultdict(list)
    units, cur = {}, None
    for e in es:
        k = e["event"]
        if k == "TurnSnapshot":
            if cur:
                ends[cur] = [dict(u) for u in units.values()]
            cur = (e["turn"], e["player"])
            units = {u["entity_index"]: conv(u["entity_index"], u["player"], u["x"], u["y"], u["unit_type"], u["hp"]) for u in e["units"]}
            starts[cur] = [dict(u) for u in units.values()]
        elif k == "UnitProduced":
            units[e["entity"]] = conv(e["entity"], e["player"], e["x"], e["y"], e["unit_type"], 100)
            if e["player"] == 1:
                produced[e["turn"]].append((e["x"], e["y"]))
        elif k == "UnitMoved" and e["entity"] in units:
            units[e["entity"]]["x"], units[e["entity"]]["y"] = e["to"]
        elif k == "UnitDestroyed":
            units.pop(e["entity"], None)
        elif k == "UnitMerged":
            units.pop(e["source"], None)
    if cur:
        ends[cur] = [dict(u) for u in units.values()]
    for t in rounds:
        if (t, 2) in starts and (t, 2) in ends:
            yield "human", t, starts[(t, 2)], ends[(t, 2)], produced.get(t + 1, []), {}


def analyze(rows, stats, details, check):
    for seed, t, start, end_units, produced, rec_reach in rows:
        occ = {(u["x"], u["y"]): u for u in start if u.get("transporting_by") is None}
        own = [u for u in start if u["player_id"] == 2 and u.get("transporting_by") is None]
        foes = [u for u in start if u["player_id"] == 1 and u.get("transporting_by") is None]
        reach = {u["unit_id"]: reachable(u, occ) for u in own}
        # 記録した到達可能マスとの照合
        for u in own:
            rec = rec_reach.get(str(u["unit_id"]))
            if isinstance(rec, list):
                check["n"] += 1
                if {tuple(p) for p in rec} != reach[u["unit_id"]]:
                    check["mismatch"] += 1
        end_occ = {(u["x"], u["y"]): u for u in end_units if u.get("transporting_by") is None}
        end_own = [u for u in end_units if u["player_id"] == 2]
        # 手番 T 終了時に敵首都の生産範囲（距離 3 以内）にいる V4 ユニット数
        stats[(t, "own_in_range")] += sum(1 for u in end_own if dist((u["x"], u["y"]), CAPITAL_P1) <= PRODUCTION_RANGE)
        stats[(t, "rounds")] += 1
        killable = {}
        for f in foes:
            plan = kill_plan(f, own, occ, reach)
            if plan:
                killable[f["unit_id"]] = (f, plan)
        for p in produced:
            blocker = end_occ.get(p)
            if blocker and blocker["player_id"] == 2:
                # 塞いでいたが排除された（end 盤面は V200 手番前なので、ここに居たのに生産された＝排除）
                cat = "C"
                why = f"{blocker['unit_type']} hp{blocker['hp']}"
            else:
                why = ""
                cat = None
                for u in own:
                    if p in reach[u["unit_id"]] and occ.get(p) is None:
                        cat, why = "O", f"{u['unit_type']}@{u['x']},{u['y']}"
                        break
                if cat is None:
                    near = [k for k in killable.values() if dist((k[0]["x"], k[0]["y"]), p) <= 2]
                    for f, plan in near:
                        occ2 = {q: u for q, u in occ.items() if u["unit_id"] != f["unit_id"]}
                        for u in own:
                            if u["unit_id"] in plan:
                                continue
                            if p in reachable(u, occ2) and occ2.get(p) is None:
                                cat = "A"
                                why = f"kill {f['unit_type']}@{f['x']},{f['y']} hp{f['hp']} by {len(plan)} -> {u['unit_type']}@{u['x']},{u['y']}"
                                break
                        if cat:
                            break
                    if cat is None:
                        cat = "B" if near else "N"
                        if near:
                            why = ",".join(f"{f['unit_type']}@{f['x']},{f['y']}" for f, _ in near)
            # 手番 T 開始時に、そのマスに最も近い V4 ユニットまでの距離
            mind = min((dist((u["x"], u["y"]), p) for u in own), default=99)
            stats[(t, cat)] += 1
            stats[(t, "mind")] += mind
            details.append((seed, t, p, cat, mind, why))


def main():
    src = sys.argv[1]
    rounds = range(9, 13)
    stats, details, check = Counter(), [], Counter()
    if src.endswith(".jsonl"):
        analyze(load_human_game(src, rounds), stats, details, check)
    else:
        for path in sorted(glob.glob(f"{src}/seed*.json"), key=lambda s: int(re.search(r"seed(\d+)", s).group(1))):
            analyze(load_ai_game(path, rounds), stats, details, check)
        print(f"到達可能マスの照合: {check['n']} ユニット中 不一致 {check['mismatch']}")
    cats = ["O", "A", "B", "N", "C"]
    print("V4手番T | 局数 | 敵生産(T+1)/局 | " + " | ".join(cats) + " | 生産マスへの最短距離(平均) | 終了時に敵首都3マス内の自軍/局")
    for t in rounds:
        r = stats[(t, "rounds")] or 1
        n = sum(stats[(t, c)] for c in cats)
        print(f"T{t} | {r} | {n / r:.1f} | " + " | ".join(f"{stats[(t, c)] / r:.1f}" for c in cats)
              + f" | {stats[(t, 'mind')] / max(n, 1):.1f} | {stats[(t, 'own_in_range')] / r:.1f}")
    out = Path(sys.argv[2]) if len(sys.argv) > 2 else None
    if out:
        with open(out, "w", encoding="utf-8") as f:
            f.write("seed\tT\tpos\tcat\tmin_dist\tdetail\n")
            for d in details:
                f.write("\t".join(map(str, d)) + "\n")


if __name__ == "__main__":
    main()
