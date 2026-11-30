"""全項目の降順比較: 各手番（T14〜T1）の 12 seed 平均を人間の再生と並べ、人間より悪い項目を列挙する。

使い方（リポジトリ直下）: python -X utf8 scripts/map42_analysis/reverse_turn/full_table.py <作業ディレクトリ> <版> [<版> ...]
項目: 敵残存、自軍HP、HP50未満の自軍、自軍の所有拠点、占領量（この手番に減らした占領の残りの合計。占領を
終えた拠点は手番開始の残りを全部数える）、y>=8 の自軍、敵の生産拠点の上の自軍。手番中に生産した部隊は除く。
"""
import json,sys,statistics as st
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1])); import breakthrough as b
WORK=sys.argv[1]
g=json.load(open(f'{WORK}/p2start.json'))['results'][0]; sh={h['turn']:h for h in g['strategic_history']}
PROD={'首都','都市','工場','空港','港'}
names=['敵残存','自軍HP','HP50未満','所有','占領量','y>=8','生産拠点']
def row(path,t):
    ep={(p['x'],p['y']) for p in sh[t]['properties'] if p['owner']==1 and b.terrain[(p['x'],p['y'])] in PROD and b.dist((p['x'],p['y']),b.CAPITAL_P1)<=b.PRODUCTION_RANGE}
    before={(p['x'],p['y']):(p['owner'] or 0,p['capture_points']) for p in sh[t]['properties']}
    R=[]
    for s in range(1,13):
        r=json.load(open(f'{WORK}/{path}/t{t}-s{s}.json'))
        made=set()
        for a in r['actions']:
            c=str(a.get('command',''))
            if 'ProduceUnit' in c: made.add((int(c.split('target_x: ')[1].split(',')[0]),int(c.split('target_y: ')[1].split(',')[0])))
        us=[u for u in r['units_after'] if u[0]==2 and (u[2],u[3]) not in made]
        props=r['properties_after']
        # 占領量: この手番に減らした占領の残りの合計（占領を終えた拠点は手番開始の残りを全部数える）
        work=sum(before[(p[0],p[1])][1] if (p[2]==2 and before[(p[0],p[1])][0]!=2) else max(0,before[(p[0],p[1])][1]-p[3]) for p in props if not (p[2]==2 and before[(p[0],p[1])][0]==2))
        R.append((r['enemies_after'], sum(u[4] for u in us), sum(u[4]<50 for u in us), sum(p[2]==2 for p in props), work, sum(u[3]>=8 for u in us), sum((u[2],u[3]) in ep for u in us)))
    return [st.mean(x[i] for x in R) for i in range(7)]
vs=sys.argv[2:]
flags={v:[] for v in vs}
print('手番 版          '+' '.join(f"{n:>8}" for n in names))
for t in range(14,0,-1):
    h=row('human-replay',t)
    print(f"T{t:<3} 人間         "+' '.join(f"{x:8.2f}" for x in h))
    for v in vs:
        x=row(f'runs/{v}',t)
        print(f"     {v:12}"+' '.join(f"{y:8.2f}" for y in x))
        worse=[]
        for i,n in enumerate(names):
            bad = x[i]>h[i]+1e-9 if n in ('敵残存','HP50未満') else x[i]<h[i]-1e-9
            if bad: worse.append(f"{n} {h[i]:.2f}→{x[i]:.2f}")
        if worse: flags[v].append(f"T{t}: "+', '.join(worse))
for v in vs:
    print(f'\n{v} が人間より悪い項目:')
    for f in flags[v]: print('  ',f)
