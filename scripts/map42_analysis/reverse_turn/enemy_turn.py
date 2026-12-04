# 廃止: このスクリプトは購入列の強制（OPENWARS_FORCED_PURCHASES）と削除済みの試験スイッチに依存していた。実験フラグ一本化で engine 側が無くなったため動かない。必要ならコミット履歴（一本化の直前）から読む。
raise SystemExit("廃止: OPENWARS_FORCED_PURCHASES と試験スイッチは engine から削除済み。scripts/map42_analysis/README.md を参照")
"""自分の手番＋次の敵（V200）の手番の比較（`engine/tests/enemy_turn_probe.rs` の実行と集計、診断用）。

人間戦の P2 手番開始の盤面から、P2 の1手番（人間の命令の再生 / V4 の各版）と、続く V200 の1手番を指させる。
V200 は直前の手番の盤面で温める（HANDOFF「続き13」）。

使い方（リポジトリ直下、作業ディレクトリは reverse_turn.py と同じ。先に human_boards.py で boards.json を作る）:
  python -X utf8 scripts/map42_analysis/reverse_turn/enemy_turn.py run --work .tmp/rt --boards .tmp/hs/boards.json \\
      --human-log .tmp/human.jsonl --variants off,ivkBRe --turns 13-5 --seeds 1-12 --warmup 3
  python -X utf8 scripts/map42_analysis/reverse_turn/enemy_turn.py table --work .tmp/rt --human-log .tmp/human.jsonl \\
      --rows human-w3,off-w3,ivkBRe-w3
出力: <作業ディレクトリ>/enemy/<版>-w<温め>.txt（PROBE 行）。版 human は人間の命令の再生。
"""
import argparse
import glob
import json
import os
import statistics as st
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(Path(__file__).resolve().parent))
import reverse_turn as rt  # noqa: E402

JOBS = 4


def parse_list(text):
    out = []
    for part in text.split(","):
        if "-" in part:
            a, b = map(int, part.split("-"))
            out += list(range(a, b - 1, -1) if a > b else range(a, b + 1))
        else:
            out.append(int(part))
    return out


def binary():
    subprocess.run(["cargo", "test", "--offline", "--release", "-p", "engine", "--test", "enemy_turn_probe", "--no-run"],
                   cwd=ROOT, check=True, capture_output=True)
    files = [f for f in glob.glob(str(ROOT / "target/release/deps/enemy_turn_probe-*")) if not f.endswith(".d")]
    return max(files, key=os.path.getmtime)


def cmd_run(args):
    exe = binary()
    out = Path(args.work) / "enemy"
    out.mkdir(parents=True, exist_ok=True)
    boards = str(Path(args.boards).resolve())
    for name in args.variants.split(","):
        mode = "human" if name == "human" else "v4"
        switches = dict(rt.BASE_SWITCHES)
        switches.update(rt.VARIANTS.get(name, {}))
        switches["OPENWARS_FORCED_PURCHASES"] = str((Path(args.work) / "purchases.json").resolve())
        jobs = [{"turn": t, "seed": s, "warmup": args.warmup, "mode": mode}
                for t in parse_list(args.turns) for s in parse_list(args.seeds)]
        if args.order:
            for job in jobs:
                job["order"] = job["seed"]
        if args.extra_rounds:
            for job in jobs:
                job["extra_rounds"] = args.extra_rounds
        if args.force:
            for job in jobs:
                job["force"] = json.loads(args.force)
        if args.horizon > 1:
            for job in jobs:
                job["horizon"] = args.horizon
        procs = []
        for i in range(JOBS):
            job_file = out / f".jobs-{name}-{i}.json"
            job_file.write_text(json.dumps(jobs[i::JOBS]))
            env = rt.clean_env(dict(switches, PROBE_BOARDS=boards, PROBE_JOBS=str(job_file.resolve())))
            procs.append(subprocess.Popen([exe, "--ignored", "--nocapture", "--exact", "enemy_turn_probe"],
                                          cwd=ROOT, env=env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True))
        lines = []
        for p in procs:
            lines += [line for line in p.communicate()[0].splitlines() if line.startswith("PROBE ")]
        (out / f"{args.name or (name + ('-o' if args.order else ''))}-w{args.warmup}.txt").write_text("\n".join(lines) + "\n")
        print(name, len(lines), "件")


def metrics(d):
    """1件の指標: 敵手番で失った自軍の数・HP、敵手番の後の自陣側（y<=6）の敵、自軍の拠点の上の敵、
    P2 手番の後の敵の数。"""
    p2a = [u for u in d["after_p2"] if u[1] == 2]
    p2b = [u for u in d["after_p1"] if u[1] == 2]
    p1b = [u for u in d["after_p1"] if u[1] == 1]
    own = {(x, y) for x, y, owner in d["properties_after_p1"] if owner == 2}
    return {
        "lost": len(p2a) - len(p2b),
        "hp_lost": sum(u[5] for u in p2a) - sum(u[5] for u in p2b),
        "deep": sum(1 for u in p1b if u[4] <= 6),
        "on_own": sum(1 for u in p1b if (u[3], u[4]) in own),
        "enemies_after_p2": sum(1 for u in d["after_p2"] if u[1] == 1),
    }


def actual(human_log):
    """人間戦の実際の敵手番: T t+1 の P1 手番開始（敵が動く前）と P2 手番開始（敵が動いた後）の差。"""
    snaps = {}
    for line in open(human_log, encoding="utf-8"):
        e = json.loads(line)
        if e["event"] == "TurnSnapshot":
            snaps[(e["turn"], e["player"])] = e
    out = {}
    for (t, p), before in snaps.items():
        after = snaps.get((t, 2))
        if p != 1 or not after:
            continue
        b2 = [u for u in before["units"] if u["player"] == 2]
        a2 = [u for u in after["units"] if u["player"] == 2]
        own = {(q["x"], q["y"]) for q in after["properties"] if q["owner"] == 2}
        a1 = [u for u in after["units"] if u["player"] == 1]
        out[t - 1] = {"lost": len(b2) - len(a2), "hp_lost": sum(u["hp"] for u in b2) - sum(u["hp"] for u in a2),
                      "deep": sum(1 for u in a1 if u["y"] <= 6), "on_own": sum(1 for u in a1 if (u["x"], u["y"]) in own)}
    return out


def cmd_table(args):
    rows = args.rows.split(",")
    data = {}
    for row in rows:
        for line in open(Path(args.work) / "enemy" / f"{row}.txt"):
            d = json.loads(line[6:])
            data.setdefault(row, {}).setdefault(d["job"]["turn"], []).append(metrics(d))
    real = actual(args.human_log) if args.human_log else {}
    names = [("lost", "敵手番で失った自軍"), ("hp_lost", "失ったHP"), ("deep", "自陣側の敵"), ("on_own", "自軍拠点の上の敵")]
    turns = sorted({t for r in data.values() for t in r}, reverse=True)
    for key, label in names:
        print(f"\n{label}（12 seed 平均。実際 = 人間戦で実際に起きた値、1局）")
        print("手番  " + "".join(f"{r:>16}" for r in rows) + "            実際")
        for t in turns:
            cells = "".join(f"{st.mean(m[key] for m in data[r][t]):16.2f}" if t in data[r] else f"{'':>16}" for r in rows)
            print(f"T{t:<4}" + cells + (f"{real[t][key]:16}" if t in real else ""))
        print("合計  " + "".join(f"{sum(st.mean(m[key] for m in data[r][t]) for t in turns if t in data[r]):16.2f}" for r in rows)
              + (f"{sum(real[t][key] for t in turns if t in real):16}" if real else ""))


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("run")
    p.add_argument("--work", required=True)
    p.add_argument("--boards", required=True)
    p.add_argument("--variants", required=True)
    p.add_argument("--turns", default="13-5")
    p.add_argument("--seeds", default="1-12")
    p.add_argument("--warmup", type=int, default=3)
    p.add_argument("--force", help='対照試験の命令（JSON: [[[x,y],[x,y],[x,y]|null], ...]）')
    p.add_argument("--name", help="出力名（既定は版の名前）")
    p.add_argument("--extra-rounds", type=int, default=0,
                   help="敵手番の後も P2（V4）と P1（V200）をこの回数だけ続けて指させる")
    p.add_argument("--horizon", type=int, default=1, help="自手番＋敵手番を何手番先まで続けるか（2以上で snapshots を出す）")
    p.add_argument("--order", action="store_true", help="seed ごとに部隊を置く順（Entity の番号）も替える。既定の出力名は <版>-o")
    p = sub.add_parser("table")
    p.add_argument("--work", required=True)
    p.add_argument("--rows", required=True)
    p.add_argument("--human-log")
    args = parser.parse_args()
    {"run": cmd_run, "table": cmd_table}[args.cmd](args)


if __name__ == "__main__":
    main()
