import os as _os, sys as _sys
HERE = _os.path.dirname(_os.path.abspath(__file__))
OUT = _os.path.join(_os.getcwd(), '.tmp', 'artillery_destination')
_os.makedirs(OUT, exist_ok=True)
if HERE not in _sys.path:
    _sys.path.insert(0, HERE)
import sys,json
exec(open(_os.path.join(HERE,'dest_phase.py'),encoding='utf8').read().split("print('== 積んだ手番'); evaluate2(FORMS")[0])
def contact(s): return any(f['de']<=1 and f['dd']<=1 for f in s['feats'].values())
model=lambda s: switch(A,none)(s) if contact(s) else switch(Z2,none)(s)
S=json.load(open(_os.path.join(OUT,'dest_features_all.json'),encoding='utf8'))
def top_hit(s,tol):
    items=model(s)
    if not items: return False
    best=max(items)[0]; tops=[c for v,c in items if v==best]
    return any(dist(c,tuple(s['drop']))<=tol for c in tops)
def rank(s):
    items=model(s); drop=tuple(s['drop'])
    h=[v for v,c in items if dist(c,drop)<=1]
    return (sum(1 for v,c in items if v>max(h))+1) if h else None
groups={'積んだ手番':[s for s in S if s['t']==s['lt']],
        '運搬の途中':[s for s in S if s['lt']<s['t']<s['ut']-1],
        '降ろす前の手番':[s for s in S if s['t']==s['ut']-1 and s['t']!=s['lt']],
        '1手番の運搬（積んだ手番＝降ろす前の手番）':[s for s in S if s['t']==s['lt']==s['ut']-1]}
for g,xs in groups.items():
    n=len(xs)
    r=[rank(s) for s in xs]
    print(f"{g} {n}局面: 1位が一致 {sum(top_hit(s,0) for s in xs)}  1位が1マス以内 {sum(top_hit(s,1) for s in xs)}  1位が2マス以内 {sum(top_hit(s,2) for s in xs)}  1マス以内が3位以内 {sum(1 for x in r if x and x<=3)}")
