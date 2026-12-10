# 生産の振り向け先の比較がダメだった原因の切り分け。
# 実際の対局（kc1b_dbg）で、記録した判断（P2 の手番 T）ごとに次の2つを比べる。
#  (1) 既にいる部隊の8手番: 見積もり（生産なし）の進軍路の自軍が削った量・削られた量 と 実際の同じ部隊の値。
#  (2) 生産した部隊の7手番: 手番 T に実際に生産した部隊1体ずつについて、
#      見積もりでその部隊を「実際に向かった進軍路」に足したときの値 と 実際の値。
#      実際に向かった進軍路は、T+4 の ROUTE_UNIT（route と reserve）で決める。
# 窓: P2 の手番 T..T+7（生産した部隊は T+1..T+7）、P1 の手番 T+1..T+7。8手番が対局（T34）に収まる T<=27 だけ。
# 数え方は見積もりと同じ: 削った量 = 自分が攻撃したときに与えた損害（金額）、
# 削られた量 = 攻撃したときの反撃 + 攻撃されたときの損害。攻撃されたときの反撃で与えた分は数えない。
import json,re,sys,os,collections
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import layered as L
import layered_prod as P
H=8
RUN='.tmp/art20/kc1b_dbg'
COST={k:int(v['コスト']) for k,v in L.UNIT.items()}
def ja(t): return L.EN_TO_JA.get(t,t)
def parse(s):
    log=f'{RUN}/s{s}/seed0.log'
    boards={}; buy=collections.defaultdict(list); p1buy=collections.defaultdict(list); ru={}; cur=[]; fr=None; frs={}
    for l in open(log):
        m=re.match(r'BOARD T(\d+) P2 (.*)',l)
        if m: boards[int(m.group(1))]=json.loads(m.group(2)); continue
        m=re.match(r'FORCED-PURCHASE T(\d+) P2 (\w+) site=\S+ -> \((\d+),(\d+)\)',l)
        if m: buy[int(m.group(1))].append((ja(m.group(2)),(int(m.group(3)),int(m.group(4)))))
        m=re.match(r'FORCED-PURCHASE T(\d+) P1 (\w+) site=\((\d+),(\d+)\) -> \(',l)
        if m: p1buy[int(m.group(1))].append((ja(m.group(2)),(int(m.group(3)),int(m.group(4)))))
        if l.startswith('ROUTE_POSTURE_INPUT'): cur=[]
        if l.startswith('ROUTE_POSTURE_FRONTS'):
            part=l.split('guards=')[0].split('fronts=')[1]
            fr=[[(int(a),int(b)) for a,b in re.findall(r'x: (\d+), y: (\d+)',g)] for g in part.split('], [')]
        m=re.match(r'ROUTE_UNIT (\w) id=(\d+) pos=\d+,\d+ value=\d+ route=(\d+) reserve=(\w+)',l)
        if m: cur.append((m.group(1),int(m.group(2)),int(m.group(3)),m.group(4)=='true'))
        m=re.match(r'ROUTE_ORDERS P2 T(\d+)',l)
        if m: ru[int(m.group(1))]=list(cur); frs[int(m.group(1))]=fr
    atk=json.load(open(f'{RUN}/s{s}/seed0.json'))['results'][0]['attacks']
    parse.p1buy=p1buy
    return boards,buy,ru,frs,atk
def actual(atk,ids,p2_rounds,p1_rounds):
    # 実際の対局で ids の部隊が削った量・削られた量（金額）
    d=collections.Counter(); l=collections.Counter()
    for a in atk:
        r=a['round']
        if a['player']==2 and r in p2_rounds and a['attacker'] in ids:
            i=a['attacker']
            d[i]+=COST[ja(a['defender_type'])]*(a['defender_hp_before']-a['defender_hp_after'])/100
            l[i]+=COST[ja(a['attacker_type'])]*(a['attacker_hp_before']-a['attacker_hp_after'])/100
        if a['player']==1 and r in p1_rounds and a['defender'] in ids:
            j=a['defender']
            l[j]+=COST[ja(a['defender_type'])]*(a['defender_hp_before']-a['defender_hp_after'])/100
    return d,l
P1PROD=os.environ.get('P1PROD','top')
OUT=os.environ.get('OUT','.tmp/route_posture/prod_split.json')
def p1_plan(hist,k):
    # 直近6手番（T-5..T）の P1 の購入を、手番ごとに順に繰り返す。k=1 が T+1。
    seq=[hist.get(i,[]) for i in sorted(hist)]
    return seq[(k-1)%len(seq)] if seq else []
def sim(board,acting,goals,package,slots,fronts,hist=None):
    # layered_prod.simulate と同じ進め方。部隊ごとの値を返し、足した部隊は package の順に -1,-2,... の id
    units={}
    for u in board['units']:
        if u['transporting_by'] is not None or u['x']>=9000: continue
        units[u['unit_id']]=dict(side=u['player_id'],type=u['unit_type'],pos=(u['x'],u['y']),hp=float(u['hp']))
    acting={i for i in acting if i in units}
    s=P.RouteSim(units,acting,goals,fronts)
    typ,n=P.p1_prod(board)
    nid=-1; pk={}
    for k in range(H):
        s.k=('P2',k)  # 攻撃記録に手番を付ける（集計用）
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
        if P1PROD=='repeat6':
            # 直近の購入を繰り返す。買った拠点が空いていればそこ、埋まっていれば最も近い空き拠点に置く。
            for t,site in p1_plan(hist,k+1):
                free=[p for p in slots if p not in occ]
                if not free: break
                p=site if site in free else min(free,key=lambda q:(L.dist(q,site),q))
                s.u[nid]=dict(side=1,type=t,pos=p,hp=100.0,fresh=True); occ.add(p); nid-=1
        elif typ:
            free=[p for p in slots if p not in occ]
            for p in free[:n]:
                s.u[nid]=dict(side=1,type=typ,pos=p,hp=100.0,fresh=True); nid-=1
        s.k=('P1',k+1)
        s.phase(1,s.alive(1),hold=True)
    return s,pk
def job(args):
    s,T,units,board,nboard,package,fronts,later,hist=args
    cap=(11,4)
    slots=[(q['x'],q['y']) for q in board['properties'] if q['owner']==1 and q['terrain'] in ('Capital','City','Factory') and L.dist((q['x'],q['y']),cap)<=3]
    out={}
    for r in (1,0):
        acting={i for sd,i,rr,rs in units if sd=='O' and rr==r and not rs}
        goals={i for sd,i,rr,rs in units if sd=='E' and rr==r and not rs} or {i for sd,i,rr,rs in units if sd=='E' and rr==r}
        fr=fronts[r] if r<len(fronts) else []
        sb,_=sim(board,acting,goals,[],slots,fr,hist)
        sp,pk=sim(board,acting,goals,package,slots,fr,hist)
        out[r]=dict(acting=sorted(acting),base_d=sum(sb.pd[i] for i in acting),base_l=sum(sb.pl[i] for i in acting),
                    pkg={idx:(sp.pd[n],sp.pl[n]) for idx,n in pk.items()},
                    with_d=sum(sp.pd[i] for i in acting),with_l=sum(sp.pl[i] for i in acting),
                    pkg_ev={idx:[e for e in sp.ev if e['i']==n or e['j']==n] for idx,n in pk.items()},
                    pkg_hp={idx:sp.u[n]['hp'] for idx,n in pk.items()})
    return s,T,out
def build():
    jobs=[]; meta={}
    for s in range(1,17):
        boards,buy,ru,frs,atk=parse(s)
        for T in sorted(ru):
            if T>27 or T not in boards or T+1 not in boards or not buy.get(T) or not frs.get(T): continue
            hist={i:parse.p1buy.get(i,[]) for i in range(T-5,T+1)}
            jobs.append((s,T,ru[T],boards[T],boards[T+1],buy[T],frs[T],ru.get(T+4),hist))
    return jobs
if __name__=='__main__':
    from multiprocessing import Pool
    jobs=build()
    print(len(jobs),'件',flush=True)
    with Pool(4) as p: out=p.map(job,jobs,chunksize=1)
    json.dump([[s,T,{str(k):v for k,v in o.items()}] for s,T,o in out],open(OUT,'w'))
    print('done')
