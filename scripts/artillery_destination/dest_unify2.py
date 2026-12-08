import os as _os, sys as _sys
HERE = _os.path.dirname(_os.path.abspath(__file__))
OUT = _os.path.join(_os.getcwd(), '.tmp', 'artillery_destination')
_os.makedirs(OUT, exist_ok=True)
if HERE not in _sys.path:
    _sys.path.insert(0, HERE)
import sys,json
exec(open(_os.path.join(HERE,'dest_spread.py'),encoding='utf8').read().split("sec=lambda")[0])
from site_features import reach
OWN_HQ=(21,16)
hqc=reach(OWN_HQ,'補給輸送車',10**6,set())
# 橋の手前の都市: 橋より自軍首都に近い拠点のうち、橋に最も近いもの（橋ごと）
FRONT_CITY=set()
for b in BR:
    near=[p for p in PR if hqc.get(p,999)<hqc.get(b,999)]
    if near:
        d=min(dist(p,b) for p in near)
        FRONT_CITY|={p for p in near if dist(p,b)==d}
print('橋の手前の都市',FRONT_CITY)
def keyrank(c):
    if c in PR: return 2
    if zones(c): return 1
    return 0
def front_city_zone(c): return any(dist(c,p)<=1 for p in FRONT_CITY)
sec=lambda f:f['t_own']<=f['t_en']
FORMS={
 'A  経路上で最初に敵と接する':lambda f,c,h:(-f['progress'],) if f['detour']<=1 and f['de']<=1 else None,
 'U3 押さえる要衝が最も前 > 要衝に立つ > 前':lambda f,c,h:(f['cover_fwd_route'],1 if zones(c) else 0,f['fwd']) if sec(f) and f['cover_fwd_route']>=0 and f['flow1_v']>0 else None,
 'U5 押さえる要衝が最も前 > 拠点に立つ > 要衝に立つ > 前':lambda f,c,h:(f['cover_fwd_route'],keyrank(c),f['fwd']) if sec(f) and f['cover_fwd_route']>=0 and f['flow1_v']>0 else None,
 'U6 U5の候補に「橋の手前の都市の周り」を必ず含める':lambda f,c,h:(f['cover_fwd_route'],keyrank(c),f['fwd']) if sec(f) and (f['cover_fwd_route']>=0 and f['flow1_v']>0 or front_city_zone(c)) else None,
 'Z2 要衝に立つ・取られない・拠点 > 平地 > 前':lambda f,c,h:(keyrank(c),f['fwd']) if zones(c) and f['flow1_v']>0 and sec(f) else None,
 'Z3 要衝に立つ・取られない・前 > 拠点':lambda f,c,h:(f['fwd'],keyrank(c)) if zones(c) and f['flow1_v']>0 and sec(f) else None,
}
print('== 積んだ手番'); evaluate(FORMS,_os.path.join(OUT,'dest_features.json'),True)
print('== 運搬中の全手番'); evaluate(FORMS,_os.path.join(OUT,'dest_features_all.json'),False)
