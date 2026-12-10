# 生産の振り向け先の比較: その手番の P2 の生産（実際の購入）を、西へ送った場合と北東へ送った場合で、
# 手番ごとに「届く敵」とだけ戦う見積もり（layered.py）を H 手番進め、進軍路ごとの
# 「削った量 − 削られた量」が生産を足すことでどれだけ増えるか（限界の価値）を比べる。
# 進軍路 r の見積もり: 動くのは r に数えた自軍（ROUTE_UNIT O route=r 予備でない）と、足す生産。
# 生産した部隊は手番 T の終わりに実際の生産地点に置き、T+1 から r の敵（ROUTE_UNIT E route=r）へ向かう。
# 敵の生産は収入ぶんを首都から3マス以内の空き枠に置く（兵種は盤上の P1 で価値が最大の兵種）。
import json,re,sys,os,collections
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import layered as L
H=int(os.environ.get('PROD_H','8'))
import heapq
_FIELD={}
def field(mt,goals):
    # 地形だけの移動コストで、各マスから目標のどれかへ着くまでのコスト（部隊は無視）
    key=(mt,tuple(sorted(goals)))
    if key in _FIELD: return _FIELD[key]
    d={g:0 for g in goals}; pq=[(0,g) for g in goals]
    while pq:
        c,q=heapq.heappop(pq)
        if c>d[q]: continue
        k=L.mcost(mt,q)
        if k>=99: k=99
        for p in L.nb(*q):
            nc=c+k
            if nc<d.get(p,1e9): d[p]=nc; heapq.heappush(pq,(nc,p))
    _FIELD[key]=d; return d
class RouteSim(L.Sim):
    def __init__(s,units,acting,goals,fronts):
        super().__init__(units,acting); s.goals=goals; s.fronts=fronts
    def phase(s,side,movers,hold=False):
        # 攻撃は親と同じ。近づく先だけ、進軍路の敵へ向ける。
        if side==1 or hold:
            return super().phase(side,movers,hold=True) if hold else super().phase(side,movers,hold)
        super().phase(side,movers,hold=True)
        foe=1
        occ_enemy={s.u[i]['pos'] for i in s.alive(foe)}
        for i in movers:
            me=s.u[i]
            if me['hp']<=0 or me.get('fresh') or me.get('acted'): continue
            goal=[s.u[j]['pos'] for j in s.goals if j in s.u and s.u[j]['hp']>0] or list(s.fronts)
            if not goal: continue
            occ_all={s.u[k]['pos'] for k in s.u if s.u[k]['hp']>0 and not s.u[k].get('carried')}
            ind=L.is_indirect_unit(me['type'])
            rmin=min((w['rmin'] for w in L.weapons(me['type'])),default=1)
            f=field(L.UNIT[me['type']]['移動タイプ'],goal)
            def key(p):
                d=min(L.dist(p,e) for e in goal)
                return (d<rmin,f.get(p,1e9)) if ind else (0,f.get(p,1e9))
            tiles=L.reach(me['pos'],me['type'],occ_enemy,occ_all)
            if tiles: me['pos']=min(tiles,key=key)
def p1_prod(board):
    inc=sum(1000 if q['terrain']!='Capital' else 4000 for q in board['properties'] if q['owner']==1)
    vals=collections.Counter()
    for u in board['units']:
        if u['player_id']==1 and L.weapons(u['unit_type']): vals[u['unit_type']]+=u['cost']*u['hp']//100
    if not vals: return None,0
    typ=vals.most_common(1)[0][0]; return typ,max(1,inc//int(L.UNIT[typ]['コスト']))
def simulate(board,acting,goals,package,slots,T,fronts):
    units={}
    for u in board['units']:
        if u['transporting_by'] is not None or u['x']>=9000: continue
        units[u['unit_id']]=dict(side=u['player_id'],type=u['unit_type'],pos=(u['x'],u['y']),hp=float(u['hp']))
    acting={i for i in acting if i in units}
    s=RouteSim(units,acting,goals,fronts)
    typ,n=p1_prod(board)
    nid=-1
    for k in range(H):
        s.phase(2,[i for i in s.acting if s.u[i]['hp']>0])
        if k==0:
            occ={u['pos'] for u in s.u.values() if u['hp']>0}
            # 実際の生産地点。盤上では動かない他の P2 部隊が残っていることがあるので、埋まっていれば最も近い空きマスに置く。
            for t,site in package:
                cand=[(x,y) for x in range(L.WW) for y in range(L.HH) if (x,y) not in occ and L.mcost(L.UNIT[t]['移動タイプ'],(x,y))<99]
                if not cand: continue
                p=min(cand,key=lambda q:(L.dist(q,site),q))
                s.u[nid]=dict(side=2,type=t,pos=p,hp=100.0); s.acting.add(nid); occ.add(p); nid-=1
        if k==H-1: break
        for u in s.u.values(): u.pop('fresh',None)
        occ={u['pos'] for u in s.u.values() if u['hp']>0}
        if typ:
            free=[p for p in slots if p not in occ]
            for p in free[:n]:
                s.u[nid]=dict(side=1,type=typ,pos=p,hp=100.0,fresh=True); nid-=1
        s.phase(1,s.alive(1),hold=True)
    return s.dealt-s.lost
def decisions(run,s):
    log=f'{run}/s{s}/seed0.log'
    boards={}; buy=collections.defaultdict(list); out=[]; units=[]; fr=None
    for l in open(log):
        m=re.match(r'BOARD T(\d+) P2 (.*)',l)
        if m: boards[int(m.group(1))]=json.loads(m.group(2)); continue
        m=re.match(r'FORCED-PURCHASE T(\d+) P2 (\w+) site=\S+ -> \((\d+),(\d+)\)',l)
        if m: buy[int(m.group(1))].append((L.EN_TO_JA.get(m.group(2),m.group(2)),(int(m.group(3)),int(m.group(4)))))
        if l.startswith('ROUTE_POSTURE_INPUT'): units=[]
        if l.startswith('ROUTE_POSTURE_FRONTS'):
            part=l.split('guards=')[0].split('fronts=')[1]
            fr=[[(int(a),int(b)) for a,b in re.findall(r'x: (\d+), y: (\d+)',grp)] for grp in part.split('], [')]
        m=re.match(r'ROUTE_UNIT (\w) id=(\d+) pos=\d+,\d+ value=\d+ route=(\d+) reserve=(\w+)',l)
        if m: units.append((m.group(1),int(m.group(2)),int(m.group(3)),m.group(4)=='true'))
        m=re.match(r'ROUTE_ORDERS P2 T(\d+)',l)
        if m: out.append((int(m.group(1)),list(units),fr))
    return [(T,u,boards[T],buy.get(T,[]),f) for T,u,f in out if T in boards and f]
def evaluate(args):
    run,s,T,units,board,package,fronts=args
    cap=(11,4)
    slots=[(q['x'],q['y']) for q in board['properties'] if q['owner']==1 and q['terrain'] in ('Capital','City','Factory') and L.dist((q['x'],q['y']),cap)<=3]
    res={}
    for r,name in ((1,'W'),(0,'N')):
        acting={i for sd,i,rr,rs in units if sd=='O' and rr==r and not rs}
        goals={i for sd,i,rr,rs in units if sd=='E' and rr==r and not rs} or {i for sd,i,rr,rs in units if sd=='E' and rr==r}
        fr=fronts[r] if r<len(fronts) else []
        base=simulate(board,acting,goals,[],slots,T,fr)
        withp=simulate(board,acting,goals,package,slots,T,fr)
        res[name]=(base,withp)
    return s,T,res
if __name__=='__main__':
    from multiprocessing import Pool
    run=sys.argv[1]; tmin=int(sys.argv[2]); tmax=int(sys.argv[3])
    jobs=[]
    for s in range(1,17):
        for T,units,board,package,fronts in decisions(run,s):
            if tmin<=T<=tmax and package: jobs.append((run,s,T,units,board,package,fronts))
    with Pool(4) as p:
        out=p.map(evaluate,jobs,chunksize=1)
    json.dump([[s,T,res] for s,T,res in out],open(f'.tmp/route_posture/prod_cmp_H{H}.json','w'))
    print(len(out),'件')
