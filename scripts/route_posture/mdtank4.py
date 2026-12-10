# 西へ向かった生産の中戦車について、削られた量の内訳を見積もりと実際で並べる。
# 内訳: 自分が攻撃したときの反撃（相手の兵種別）/ P1 に攻撃されたとき（相手の兵種別、直接・間接）/ 手番ごと。
import json,sys,collections,statistics as st,os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import layered as L
import layered_prod as P
import prod_split as S
R=json.load(open('.tmp/route_posture/prod_split.json')); est={(s,T):o for s,T,o in R}
H=8; CAP1=(11,4)
def sim(board,acting,goals,package,slots,fronts):
    units={}
    for u in board['units']:
        if u['transporting_by'] is not None or u['x']>=9000: continue
        units[u['unit_id']]=dict(side=u['player_id'],type=u['unit_type'],pos=(u['x'],u['y']),hp=float(u['hp']))
    acting={i for i in acting if i in units}
    s=P.RouteSim(units,acting,goals,fronts); s.snap=[]
    typ,n=P.p1_prod(board)
    nid=-1; pk={}
    for k in range(H):
        s.k=('P2',k)
        s.phase(2,[i for i in s.acting if s.u[i]['hp']>0])
        if k==0:
            occ={u['pos'] for u in s.u.values() if u['hp']>0}
            for idx,(t,site) in enumerate(package):
                cand=[(x,y) for x in range(L.WW) for y in range(L.HH) if (x,y) not in occ and L.mcost(L.UNIT[t]['移動タイプ'],(x,y))<99]
                if not cand: continue
                p=min(cand,key=lambda q:(L.dist(q,site),q))
                s.u[nid]=dict(side=2,type=t,pos=p,hp=100.0); s.acting.add(nid); occ.add(p); pk[idx]=nid; nid-=1
        if k==H-1: break
        for u in s.u.values(): u.pop('fresh',None)
        occ={u['pos'] for u in s.u.values() if u['hp']>0}
        if typ:
            free=[p for p in slots if p not in occ]
            for p in free[:n]:
                s.u[nid]=dict(side=1,type=typ,pos=p,hp=100.0,fresh=True); nid-=1
        s.k=('P1',k+1)
        # P1 の手番の初めの盤面（集計用）: 足した部隊と P1 の間接攻撃部隊の位置
        s.snap.append((k+1,{n:(s.u[n]['pos'],s.u[n]['hp']) for n in pk.values()},[(u['type'],u['pos'],u['hp']) for i,u in s.u.items() if u['side']==1 and u['hp']>0 and L.is_indirect_unit(u['type'])],[(i,u['type'],u['pos'],u['hp']) for i,u in s.u.items() if u['side']==2 and u['hp']>0] if k+1>=6 else []))
        s.phase(1,s.alive(1),hold=True)
    return s,pk
def job(args):
    s,T,units,board,package,fronts,targets=args
    cap=(11,4)
    slots=[(q['x'],q['y']) for q in board['properties'] if q['owner']==1 and q['terrain'] in ('Capital','City','Factory') and L.dist((q['x'],q['y']),cap)<=3]
    r=1
    acting={i for sd,i,rr,rs in units if sd=='O' and rr==r and not rs}
    goals={i for sd,i,rr,rs in units if sd=='E' and rr==r and not rs} or {i for sd,i,rr,rs in units if sd=='E' and rr==r}
    fr=fronts[r] if r<len(fronts) else []
    sm,pk=sim(board,acting,goals,package,slots,fr)
    out=[]
    for idx,uid in targets:
        n=pk.get(idx)
        if n is None: continue
        ev=[e for e in sm.ev if e['i']==n or e['j']==n]
        out.append((s,T,idx,uid,ev,sm.u[n]['hp'],[(k,a.get(n),b,c) for k,a,b,c in sm.snap]))
    return out
if __name__=='__main__':
    from multiprocessing import Pool
    jobs=[]; actual={}
    for s in range(1,17):
        boards,buy,ru,frs,atk=S.parse(s)
        for T in sorted(ru):
            if (s,T) not in est: continue
            old={u['unit_id'] for u in boards[T]['units']}
            new=[u for u in boards[T+1]['units'] if u['player_id']==2 and u['unit_id'] not in old]
            tg=[]
            for idx,(t,site) in enumerate(buy[T]):
                if t!='中戦車': continue
                m=[u for u in new if (u['x'],u['y'])==site and S.ja(u['unit_type'])==t]
                if not m: continue
                uid=m[0]['unit_id']; dest=None
                for k in range(1,8):
                    for sd,i,rr,rs in ru.get(T+k) or []:
                        if sd=='O' and i==uid and not rs: dest=rr
                if dest!=1: continue
                tg.append((idx,uid))
                actual[(s,T,uid)]=[a for a in atk if T+1<=a['round']<=T+7 and ((a['player']==2 and a['attacker']==uid) or (a['player']==1 and a['defender']==uid))]
            if tg: jobs.append((s,T,ru[T],boards[T],buy[T],frs[T],tg))
    with Pool(4) as p: res=p.map(job,jobs,chunksize=1)
    rows=[x for r in res for x in r]
    json.dump(dict(sim=rows,actual={f'{k[0]}_{k[1]}_{k[2]}':v for k,v in actual.items()}),open('.tmp/route_posture/mdtank4.json','w'),default=list)
    print(len(rows),'体')
