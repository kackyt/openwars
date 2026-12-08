"""各運搬について、積んだ砲台の位置から敵首都への経路上で、自軍の最前線（直接攻撃部隊が居る最も前のマス）の
敵首都までのコストを手番ごとに求める。人間の降ろし先の敵首都までのコストと比べる。"""
import os as _os, sys as _sys
HERE = _os.path.dirname(_os.path.abspath(__file__))
OUT = _os.path.join(_os.getcwd(), '.tmp', 'artillery_destination')
_os.makedirs(OUT, exist_ok=True)
if HERE not in _sys.path:
    _sys.path.insert(0, HERE)
import sys,json
from hexlib import dist
from site_features import ev,snaps,board_at,reach,units
NONDIRECT=('砲台','補給輸送車','重自走砲','ロケットランチャー')
ENEMY_HQ=(11,4)
hq=reach(ENEMY_HQ,'補給輸送車',10**6,set())
L=json.load(open(_os.path.join(OUT,'dest_features.json'),encoding='utf8'))
def front(t,origin,route):
    s=snaps.get((t,2))
    if not s: return None
    pos=board_at(t,ev.index(s)+1)
    own=[u for u in pos.values() if u['pl']==2 and not u['loaded'] and u['t'] not in NONDIRECT]
    on=[c for c in route if any(dist(c,u['p'])<=0 for u in own)]
    return min((hq[c] for c in on),default=None)
out=[]
for s in L:
    origin=tuple(s['origin']); drop=tuple(s['drop'])
    fo=reach(origin,'補給輸送車',10**6,set()); base=hq[origin]
    route=[c for c in fo if fo[c]+hq.get(c,10**6)-base<=1]
    hist={t:front(t,origin,route) for t in range(max(2,s['lt']-6),s['ut']+1)}
    print(f"gun{s['gun']} 積むT{s['lt']} 降ろすT{s['ut']} 人間の先{drop} 敵首都まで{hq[drop]} | 最前線の敵首都までのコスト: "+' '.join(f"T{t}:{v}" for t,v in hist.items()))
