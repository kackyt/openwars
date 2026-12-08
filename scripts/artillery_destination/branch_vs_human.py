"""人間の盤面から再開した分岐で、P2の砲台の位置（据わった砲台・積載中）と降ろした位置を、人間の同じ手番と並べる。
西の前線（P2直接部隊の最小y, x<=12）と、各砲台からの最寄りの敵の距離も出す。"""
import os as _os, sys as _sys
HERE = _os.path.dirname(_os.path.abspath(__file__))
OUT = _os.path.join(_os.getcwd(), '.tmp', 'artillery_destination')
_os.makedirs(OUT, exist_ok=True)
if HERE not in _sys.path:
    _sys.path.insert(0, HERE)
import json,re,sys
from hexlib import dist,NONDIRECT
H={s['turn']:s for s in json.load(open(_os.path.join(HERE,'data','human_map20_seed0.json'),encoding='utf8'))['results'][0]['strategic_history']}
def summary(s):
    us=s['units']; en=[(u['x'],u['y']) for u in us if u['player_id']==1]
    guns=[]; nl=0
    for u in us:
        if u['player_id']==2 and u['unit_type'] in ('砲台','Artillery'):
            if u.get('transporting_by'): nl+=1
            elif u['x']<=12:
                p=(u['x'],u['y']); guns.append(f"{p}{min(dist(p,e) for e in en) if en else '-'}")
    wd=[u['y'] for u in us if u['player_id']==2 and u['x']<=12 and u['unit_type'] not in NONDIRECT and not u.get('transporting_by')]
    return f"前線y={min(wd) if wd else '-'} 西の砲台(位置+最寄り敵距離)={sorted(guns)} 積載中={nl}"
for d in sys.argv[1:]:
    print('====',d)
    sh=json.load(open(f'{d}/seed0.json',encoding='utf8'))['results'][0]['strategic_history']
    drops={}
    t=0
    for l in open(f'{d}/seed0.log',encoding='utf8',errors='replace'):
        m=re.match(r'BRANCH round (\d+) done',l)
        if m: t=int(m[1])+1; continue
        m=re.match(r'FERRY-DROP-OK id=\d+ at=\([^)]*\) drop=\((\d+), (\d+)\) value=(\d+) target=Some\(\((\w+), (\d+), (\d+), (\d+)\)\) in_range=(\d+)',l)
        if m and t: drops.setdefault(t,[]).append(f"({m[1]},{m[2]})→{m[4]}({m[5]},{m[6]})HP{m[7]} 射程内{m[8]}")
    for s in sh:
        r=s['turn']
        if r not in H: continue
        print(f"R{r} AI   {summary(s)}  降ろし={drops.get(r,[])}")
        print(f"R{r} 人間 {summary(H[r])}")
