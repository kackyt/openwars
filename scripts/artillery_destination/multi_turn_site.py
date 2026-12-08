"""2手番以上かかった人間の運搬で、積んだ手番（と運ぶ途中の各手番）の盤面から、人間の最終的な降ろし先を選べるか。"""
import os as _os, sys as _sys
HERE = _os.path.dirname(_os.path.abspath(__file__))
OUT = _os.path.join(_os.getcwd(), '.tmp', 'artillery_destination')
_os.makedirs(OUT, exist_ok=True)
if HERE not in _sys.path:
    _sys.path.insert(0, HERE)
import json,sys,math
from hexlib import dist
from site_features import ev,snaps,utype,features,board_at,reach,nbrs,movecost,terrain
H=5; MAXT=4
trips=[]
loads={}
for i,e in enumerate(ev):
    if e.get('player')!=2: continue
    if e['event']=='UnitLoaded' and utype.get(e['cargo'])=='Artillery': loads[e['cargo']]=(e['turn'],e['transport'])
    if e['event']=='UnitUnloaded' and e['cargo'] in loads:
        lt,tr=loads.pop(e['cargo']); trips.append((e['cargo'],lt,e['turn'],tr,(e['x'],e['y'])))

def metrics(f,lost):
    k=max(0,H-lost)
    return {'topK(H-lost)':sum(f['vals'][:k]),'top1/(T+1)':f['vals'][0]//(lost-1+1) if f['vals'] else 0,
            '重戦力数':f['heavy'],'top1':f['vals'][0] if f['vals'] else 0}

def evaluate(t,origin,gun,drop,extra_lost,screened_only):
    s=snaps[(t,2)]; pos=board_at(t,ev.index(s)+1)
    enemies=[u for u in pos.values() if u['pl']==1]
    occ={u['p'] for u in pos.values() if not u['loaded']}-{origin}
    blocked={u['p'] for u in enemies}
    own=[u for k,u in pos.items() if u['pl']==2 and not u['loaded'] and k!=gun]
    r=reach(origin,'補給輸送車',5*MAXT,blocked)
    cands={}
    for c,cost in r.items():
        for n in nbrs(c):
            if n in occ or n in blocked or movecost['砲台'][terrain(n)]>=99: continue
            turns=max(1,math.ceil(cost/5))
            if n not in cands or turns<cands[n]: cands[n]=turns
    out={}
    for n,turns in cands.items():
        f=features(n,enemies,own,occ)
        if not f['vals']: continue
        if screened_only and turns>1 and not f['scr']: continue
        out[n]=(metrics(f,extra_lost+turns),turns,f)
    return out

if __name__=='__main__':
    for gun,lt,ut,tr,drop in trips:
        if ut-lt<2: continue
        print(f"== gun{gun} 積む T{lt} → 降ろす T{ut} {drop}")
        for t in range(lt,ut):
            s=snaps[(t,2)]; u={x['entity_index']:x for x in s['units']}
            if t==lt:
                if gun not in u: continue
                origin=(u[gun]['x'],u[gun]['y']); extra=1  # 乗り込む手番
            else:
                origin=(u[tr]['x'],u[tr]['y']); extra=0
            out=evaluate(t,origin,gun,drop,extra,True)
            if not out: print(f"  T{t} 候補なし"); continue
            names=list(next(iter(out.values()))[0].keys())
            line=[]
            for m in names:
                ranked=sorted(out.items(),key=lambda kv:-kv[1][0][m])
                best=ranked[0]
                # 人間の降ろし先から1マス以内で最良の候補の順位
                near=[i for i,(c,_) in enumerate(ranked) if dist(c,drop)<=1]
                rk=near[0]+1 if near else None
                line.append(f"{m}:順位{rk}/{len(out)} 1位{best[0]}(T{best[1][1]})")
            hd=out.get(drop)
            print(f"  T{t} 起点{origin} 人間先:{'T'+str(hd[1]) if hd else '候補外'} n={hd[2]['n'] if hd else '-'} h={hd[2]['heavy'] if hd else '-'} | "+' | '.join(line))
