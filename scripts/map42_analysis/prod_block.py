"""敵（P1）の生産施設が、P1 の手番開始時に誰に塞がれていたかを、人間戦と V4 の対局で比べる。

使い方: python3 prod_block.py <人間ログ.jsonl> <対局ディレクトリ>...
生産施設は対局 JSON の start_properties の地形（Factory/Airport/Capital）から取る。
"""
import collections
import glob
import json
import sys

FACIL = ("Factory", "Airport", "Capital")


def facilities(game):
    # P1 の手番開始時の盤面から、P1 所有の生産施設のマスを返す（地形はマップ固定）
    terr = {}
    for e in game["action_history"]:
        for p in e["start_properties"]:
            terr[(p["x"], p["y"])] = p["terrain_type"]
        break
    return {k for k, v in terr.items() if v in FACIL}, terr


def count(units, props_p1, facil):
    # P1 所有の生産施設のうち、P2 の部隊・P1 の部隊がいるマスの数
    tiles = facil & props_p1
    occ = {(u["x"], u["y"]): u["player"] for u in units}
    p2 = sum(1 for t in tiles if occ.get(t) == 2)
    p1 = sum(1 for t in tiles if occ.get(t) == 1)
    return len(tiles), p2, p1


def human(path, facil):
    ev = [json.loads(l) for l in open(path)]
    out = {}
    prod = collections.Counter()
    for e in ev:
        if e["event"] == "UnitProduced" and e["player"] == 1:
            prod[e["turn"]] += 1
        if e["event"] == "TurnSnapshot" and e["player"] == 1:
            props = {(p["x"], p["y"]) for p in e["properties"] if p["owner"] == 1}
            out[e["turn"]] = count(e["units"], props, facil)
    return out, prod


def v4(path, facil):
    g = json.load(open(path))["results"][0]
    out = {}
    prod = collections.Counter()
    for e in g["action_history"]:
        if e["player_id"] != 1:
            continue
        props = {(p["x"], p["y"]) for p in e["start_properties"] if p["owner"] == 1}
        units = [{"x": u["x"], "y": u["y"], "player": u["player_id"]} for u in e["start_units"]]
        out[e["turn"]] = count(units, props, facil)
        prod[e["turn"]] += sum(1 for a in e["actions"] if str(a).startswith("Produce"))
    return out, prod


def main():
    hl, dirs = sys.argv[1], sys.argv[2:]
    files = sorted(glob.glob(f"{dirs[0]}/**/seed*.json", recursive=True))
    facil, _ = facilities(json.load(open(files[0]))["results"][0])
    h, hp = human(hl, facil)
    print("turn | human: 施設 P2占有 P1占有 生産 | " + " | ".join(f"{d.split('/')[-1]}: 施設 P2占有 P1占有 生産" for d in dirs))
    stats = []
    for d in dirs:
        fs = sorted(glob.glob(f"{d}/**/seed*.json", recursive=True))
        stats.append([v4(f, facil) for f in fs])
    for t in range(6, 15):
        row = f"T{t:2} | {h.get(t, ('-',) * 3)} {hp[t]}"
        for s in stats:
            n = len(s)
            m = [sum(x[0].get(t, (0, 0, 0))[i] for x in s) / n for i in range(3)]
            pr = sum(x[1][t] for x in s) / n
            row += f" | {m[0]:.1f} {m[1]:.2f} {m[2]:.2f} {pr:.1f}"
        print(row)


main()
