# 直近の実際の削り合いを延ばす近似: 手番 T の西の部隊（ROUTE_UNIT O route=1 予備でない）が、
# 直近 W 手番（P2: T-W..T-1, P1: T-W+1..T）に実際に削った量・削られた量を 8/W 倍し、
# 次の8手番（P2: T..T+7, P1: T+1..T+7）の実際の値と比べる。
import json,sys,statistics as st,os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import prod_split2 as S
R=json.load(open('.tmp/route_posture/prod_split_r6.json')); est={(s,T):o for s,T,o in R}
for W in (2,3,4):
    rows=[]
    for s in range(1,17):
        boards,buy,ru,frs,atk=S.parse(s)
        for T in sorted(ru):
            if (s,T) not in est: continue
            ids=set(est[(s,T)]['1']['acting'])
            if not ids or T-W<1: continue
            fd,fl=S.actual(atk,ids,set(range(T,T+8)),set(range(T+1,T+8)))
            pd,pl=S.actual(atk,ids,set(range(T-W,T)),set(range(T-W+1,T+1)))
            k=8/W
            rows.append((sum(pd.values())*k,sum(pl.values())*k,sum(fd.values()),sum(fl.values()),est[(s,T)]['1']['base_d'],est[(s,T)]['1']['base_l']))
    def rep(nm,e,a): print(f'   {nm:12s} 平均 {st.mean(e)/1000:6.1f}k 実際 {st.mean(a)/1000:6.1f}k 平均誤差 {st.mean(abs(x-y) for x,y in zip(e,a))/1000:5.1f}k 相関 {st.correlation(e,a):.2f}')
    print(f'直近 {W} 手番を延ばす（{len(rows)}件）')
    rep('削った量',[r[0] for r in rows],[r[2] for r in rows])
    rep('削られた量',[r[1] for r in rows],[r[3] for r in rows])
    rep('差し引き',[r[0]-r[1] for r in rows],[r[2]-r[3] for r in rows])
    print(f'   （同じ件の細かい見積もり 差し引き 相関 {st.correlation([r[4]-r[5] for r in rows],[r[2]-r[3] for r in rows]):.2f}）')
    # 向き（得か損か）が合う割合
    print(f'   差し引きの向きが合う {sum((r[0]-r[1]>0)==(r[2]-r[3]>0) for r in rows)}/{len(rows)}  実際に得だった件 {sum(r[2]-r[3]>0 for r in rows)}')
