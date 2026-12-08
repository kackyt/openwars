"""branch_foot_plan.py の結果を seed をまとめて集計する（人間の降ろし先からの距離・手番差、新しい規則で降ろした数）。

印 * は新しい規則（foot_plan.rs）で降ろしたもの。d は人間の降ろし先からの距離。
"""
import json, sys, glob, statistics
sys.path.insert(0, 'scripts/artillery_destination')
from hexlib import dist
for tag in (sys.argv[1:] or ['off', 'pre', 'on']):  # 版の名前（branch_foot_plan.py の TAG）
    per = {}
    allr = []
    for f in sorted(glob.glob(f'.tmp/art20/{tag}_s*_summary.json')):
        for gun, F, dr, h, drop, kinds in json.load(open(f)):
            per.setdefault((gun, F), []).append((dr, tuple(h), drop, kinds))
            allr.append((gun, F, dr, tuple(h), drop, kinds))
    def stat(rows):
        n = len(rows)
        d = [dist(tuple(x[4][1]), x[3]) if x[4] and x[4][1] != 'lost' else None for x in rows]
        w1 = sum(1 for v in d if v is not None and v <= 1)
        w2 = sum(1 for v in d if v is not None and v <= 2)
        none = sum(1 for x in rows if not x[4] or x[4][1] == 'lost')
        lag = [x[4][0] - x[2] for x in rows if x[4] and x[4][1] != 'lost']
        foot = sum(1 for x in rows if x[5]['foot'] > 0)
        return f'n={n} 1マス以内={w1} 2マス以内={w2} 降ろさず/撃破={none} 手番差(中央値)={statistics.median(lag) if lag else "-"} 新しい規則で降ろした={foot}'
    print(f'== {tag}', stat(allr))
    print(f'   R10以降に積んだ分（序盤の3回を除く）', stat([x for x in allr if x[1] >= 10]))
    for (gun, F), rs in per.items():
        ds = []
        for dr, h, drop, kinds in rs:
            if not drop or drop[1] == 'lost':
                ds.append('—')
            else:
                ds.append(f"R{drop[0]}{tuple(drop[1])}d{dist(tuple(drop[1]), h)}{'*' if kinds['foot'] else ''}")
        print(f'   gun{gun} R{F}〜 人間R{rs[0][0]}{rs[0][1]}: ' + ' '.join(ds))
