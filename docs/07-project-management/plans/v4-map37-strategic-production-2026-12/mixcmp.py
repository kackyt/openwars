"""資金の配分を変えた対戦を、先頭の変種と同じ seed どうしで比べる（map_37）。

使い方（リポジトリ直下）: MIX_ROOT=.tmp/mix python -X utf8 <このファイル> 1-12 AI=<実行名>@<変種> m4=<実行名>[,<実行名>]@<変種>
敵の残存（千）、決着数（先頭との増減）、終局手番、1手番の戦果と損失、買い物の内訳を出す。
"""
from pathlib import Path
import json,sys,statistics as st,collections
import os
root=Path(os.environ.get("MIX_ROOT",".tmp/mix"));a,b=map(int,sys.argv[1].split('-'));D={}
S=(('map_37_V4-V200_r0',1),('map_37_V200-V4_r0',2));names=[]
for spec in sys.argv[2:]:
 n,rest=spec.split('=');runs,v=rest.split('@');names.append(n)
 for d,p in S:
  for i in range(a,b+1):
   f=[x for r in runs.split(',') if (x:=root/r/'games'/v/d/f'seed{i}.json').exists()][0]
   r=json.loads(f.read_text(encoding='utf8'))['results'][0];lim=r['result'].endswith('MaxTurns');win=r['result'].startswith(f'P{p}')
   e={h['turn']:sum(u['hp']*u['cost']/100000 for u in h['units'] if u['player_id']!=p) for h in r['strategic_history']}
   buy=collections.Counter();dmg=0;loss=0
   for x in r['invasion_events']:
    if x['type']=='unit_produced' and x['player_id']==p:buy[x['unit_type']]+=x['cost']/1000
    if x['type']=='unit_attacked':
     if x['player_id']==p:dmg+=x['damage_value_dealt']/1000;loss+=x['counter_value_received']/1000
     else:loss+=x['damage_value_dealt']/1000;dmg+=x['counter_value_received']/1000
   D[n,p,i]=dict(e=lambda t,e=e,r=r,w=win and not lim:0 if w and t>=r['turns'] else e.get(t,0),done=win and not lim,lost=not win,turns=r['turns'],buy=buy,dmg=dmg/r['turns'],loss=loss/r['turns'],own=[sum(q['owner']==p for q in h['properties']) for h in r['strategic_history'] if h['turn']==min(30,r['turns'])][0])
K=[(p,i) for _,p in S for i in range(a,b+1)]
for n in names:
 g=[D[n,p,i] for p,i in K];z=[D[names[0],p,i] for p,i in K]
 diff=lambda t:(lambda d:f'{st.mean(d):+.0f}±{st.stdev(d)/len(d)**.5 if len(d)>1 else 0:.0f}')([x['e'](t)-y['e'](t) for x,y in zip(g,z)])
 tot=sum((x['buy'] for x in g),collections.Counter());s=sum(tot.values())
 print(f"{n:6} 敵T10-60",*[round(st.mean(x['e'](t) for x in g)) for t in range(10,61,10)],'| 先頭との差 T30/40/50',diff(30),diff(40),diff(50),f"| 決着{sum(x['done'] for x in g)}/{len(g)}(+{sum(x['done'] and not y['done'] for x,y in zip(g,z))}-{sum(y['done'] and not x['done'] for x,y in zip(g,z))}) 負け{sum(x['lost'] for x in g)} 終局{st.mean(x['turns'] for x in g):.1f} | 1手番の戦果{st.mean(x['dmg'] for x in g):.1f} 損失{st.mean(x['loss'] for x in g):.1f}")
 print('        買い物',' '.join(f'{k}{100*v/s:.0f}%' for k,v in tot.most_common(8)),f'計{s/len(g):.0f}千')
