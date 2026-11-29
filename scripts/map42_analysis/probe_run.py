"""v200_production_probe を並列に回し、V200 の生産数（プローブ）と対局での実際の生産数を並べる（診断用）。"""
import json, subprocess, sys, glob, os, re
from concurrent.futures import ThreadPoolExecutor
sys.path.insert(0, os.path.dirname(__file__))
import breakthrough as b
REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "../.."))
BIN = sorted(glob.glob(REPO + "/target/release/deps/v200_production_probe-*"), key=os.path.getmtime)[-1]


def probe(log, frm, k=None, warm=2):
    env = dict(os.environ, PROBE_LOG=os.path.abspath(log), PROBE_FROM=str(frm), PROBE_WARMUP=str(warm))
    if k is not None:
        env["PROBE_REMOVE_P2_WITHIN"] = str(k)
    out = subprocess.run([BIN, "--ignored", "--nocapture"], cwd=REPO + "/engine", env=env, capture_output=True, text=True).stdout
    line = next(l for l in out.splitlines() if l.startswith("PROBE "))
    return json.loads(line[6:])


def actual_ai(log, frm):
    g = json.load(open(log))["results"][0]
    a = next(a for a in g["action_history"] if a["round"] == frm and a["player_id"] == 1)
    return len(b.produced_positions(a["actions"]))


if __name__ == "__main__":
    mode = sys.argv[1]
    if mode == "ai":
        logs = sorted(glob.glob(sys.argv[2] + "/seed*.json"), key=lambda s: int(re.search(r"seed(\d+)", s).group(1)))
        jobs = [(l, f) for l in logs for f in range(10, 15)]
        with ThreadPoolExecutor(4) as ex:
            res = list(ex.map(lambda j: (j, probe(*j), actual_ai(*j)), jobs))
        agree = sum(1 for _, p, a in res if len(p["produced"]) == a)
        print(f"AI戦 {len(res)} 手番: プローブ生産数 = 実際の生産数 の一致 {agree}")
        for (l, f), p, a in res:
            if len(p["produced"]) != a:
                print("  不一致", os.path.basename(l), f, "probe", len(p["produced"]), "actual", a)
    else:
        log = sys.argv[2]
        for f in range(10, 15):
            row = [len(probe(log, f, k)["produced"]) for k in (None, 2, 3)]
            print(f"人間戦 T{f}: そのまま {row[0]} / 首都2マス内の自軍を除く {row[1]} / 3マス内を除く {row[2]}")
