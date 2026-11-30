"""通し対局（sweep_rec.py の出力）を、手番の終わりごとに人間ログと並べる（12 seed 平均）。

使い方: python -X utf8 scripts/map42_analysis/reverse_turn/full_game_table.py <sweep出力のgamesディレクトリ> <人間の手番終わりの盤面json> <版> ...
人間の盤面は human_to_sweep.py の出力。項目: 敵数・敵HP・自軍数・自軍HP・HP50未満・自所有・敵所有・y>=8。
"""
import json,glob,statistics as st,sys
def m(sh):
    U=sh['units']; P=sh['properties']
    e=[u for u in U if u['player_id']==1 and not u.get('transporting_by')]
    o=[u for u in U if u['player_id']==2 and not u.get('transporting_by')]
    return [len(e), sum(u['hp'] for u in e), len(o), sum(u['hp'] for u in o), sum(u['hp']<50 for u in o),
            sum(p['owner']==2 for p in P), sum(p['owner']==1 for p in P), sum(u['y']>=8 for u in o)]
names=['敵数','敵HP','自軍数','自軍HP','HP50未満','自所有','敵所有','y>=8']
h=json.load(open(sys.argv[2]))['results'][0]['strategic_history']
H={x['turn']:m(x) for x in h}
vs=sys.argv[3:]
R={}
for v in vs:
    per={}
    for f in sorted(glob.glob(f'{sys.argv[1]}/{v}/*/seed*.json')):
        r=json.load(open(f))['results'][0]
        for x in r['strategic_history']: per.setdefault(x['turn'],[]).append(m(x))
    R[v]=per
print('手番 版            '+''.join(f'{n:>9}' for n in names))
for t in range(1,15):
    if t in H: print(f'T{t:<3} 人間          '+''.join(f'{x:9.0f}' for x in H[t]))
    else: print(f'T{t:<3} 人間          (T14 で敵全滅・決着)')
    for v in vs:
        rows=R[v].get(t,[])
        if rows: print(f'     {v:13}'+''.join(f'{st.mean(r[i] for r in rows):9.2f}' for i in range(8)))
