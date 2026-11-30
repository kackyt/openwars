"""手番後の自軍の状態（HP合計・部隊数・HP50未満・森）を、人間の再生と V4 の試験版で比べる。手番中に生産した部隊は除く。
使い方: python -X utf8 self_state.py <作業ディレクトリ> off,ivkA,ivkB"""
import json,statistics as st,sys
sys.path.insert(0, __import__('os').path.join(__import__('os').path.dirname(__file__), '..'))
import breakthrough as b
work=sys.argv[1]
variants=sys.argv[2].split(',')
def row(r):
    prod=sum('ProduceUnit' in str(a.get('command','')) for a in r['actions'])
    us=[u for u in r['units_after'] if u[0]==2]
    return (sum(u[4] for u in us)-100*prod, len(us)-prod, sum(u[4]<50 for u in us), sum(b.terrain[(u[2],u[3])]=='森' for u in us), r['enemies_after'])
print('手番 版      自軍HP 自軍数 HP50未満 森   敵残存')
for t in range(14,4,-1):
    for v in ['human']+variants:
        path='human-replay' if v=='human' else f'runs/{v}'
        rs=[row(json.load(open(f'{work}/{path}/t{t}-s{s}.json'))) for s in range(1,13)]
        a=[st.mean(x[i] for x in rs) for i in range(5)]
        print(f"T{t:<3} {v:6} {a[0]:6.0f} {a[1]:6.2f} {a[2]:6.2f} {a[3]:5.2f} {a[4]:6.2f}")
