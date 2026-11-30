import json,sys,glob,os,statistics as st
cost={'軽歩兵':1000,'重歩兵':2000,'装甲車':4200,'対空戦車':5500,'爆撃機':22000,'対空ミサイル':None}
import csv
for r in csv.DictReader(open(sys.argv[2],encoding='utf8')): cost[r['名前']]=int(r['コスト'])
d0=sys.argv[1]
for turn in sys.argv[3].split(','):
  rows=[]
  for s in range(1,13):
    r=[]
    for m in '01':
      p=f'{d0}/t{turn}-s{s}-m{m}.txt'
      d=json.loads(open(p,encoding='utf8').read()[6:])
      v=sum(cost[h['type']]*(h['hp'][0]-h['hp'][1]) for a in d['actions'] for h in a['hit'])/100
      r.append((d['enemies_after'],v,d['thinking_ms']))
    rows.append(r)
    print(f'T{turn} s{s}: OFF {r[0][0]} {r[0][1]:.0f} | ON {r[1][0]} {r[1][1]:.0f}')
  for m in 0,1:
    print(f'T{turn} mode{m}: enemies mean {st.mean(x[m][0] for x in rows):.2f} value mean {st.mean(x[m][1] for x in rows):.0f} ms median {st.median(x[m][2] for x in rows):.1f}')
