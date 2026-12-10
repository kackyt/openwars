# 粗い近似の試し: 西の既にいる部隊が8手番で「削った量・削られた量」を、手番 T に分かる集計値だけから当てる。
# 説明変数: 自軍の価値 O（ROUTE_UNIT O route=1 予備でない）、敵の価値 E（同 E）、敵の予備 Er、
#            P1 の直近3手番の生産額 Pp。モデル: y = a*O + b*E + c*Er + d*Pp + e*sqrt(O*E)（最小二乗）。
# seed ごとに抜いて当てる（他の15 seed で係数を決め、残り1 seed を予測）。今の細かい見積もりと同じ380件で比べる。
import json,re,sys,collections,statistics as st,os
import numpy as np
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import layered as L, prod_split2 as S
COST={k:int(v['コスト']) for k,v in L.UNIT.items()}
R=json.load(open('.tmp/route_posture/prod_split_r6.json')); est={(s,T):o for s,T,o in R}
R0=json.load(open('.tmp/route_posture/prod_split.json')); est0={(s,T):o for s,T,o in R0}
rows=[]
for s in range(1,17):
    boards,buy,ru,frs,atk=S.parse(s); p1=S.parse.p1buy
    vals={}
    for l in open(f'{S.RUN}/s{s}/seed0.log'):
        m=re.match(r'ROUTE_UNIT (\w) id=(\d+) pos=\d+,\d+ value=(\d+) route=(\d+) reserve=(\w+)',l)
        if m: vals[int(m.group(2))]=int(m.group(3))
    for T in sorted(ru):
        if (s,T) not in est: continue
        o=est[(s,T)]['1']; ids=set(o['acting'])
        if not ids: continue
        u=ru[T]
        O=sum(vals.get(i,0) for sd,i,rr,rs in u if sd=='O' and rr==1 and not rs)
        E=sum(vals.get(i,0) for sd,i,rr,rs in u if sd=='E' and rr==1 and not rs)
        Er=sum(vals.get(i,0) for sd,i,rr,rs in u if sd=='E' and rr==1 and rs)
        Pp=sum(COST[t] for r in range(T-2,T+1) for t,_ in p1.get(r,[]))
        d,l=S.actual(atk,ids,set(range(T,T+8)),set(range(T+1,T+8)))
        rows.append(dict(s=s,T=T,O=O,E=E,Er=Er,Pp=Pp,ad=sum(d.values()),al=sum(l.values()),
                         sd=o['base_d'],sl=o['base_l'],sd0=est0[(s,T)]['1']['base_d'],sl0=est0[(s,T)]['1']['base_l']))
def X(r): return [r['O'],r['E'],r['Er'],r['Pp'],(r['O']*r['E'])**0.5,1.0]
def cv(target):
    pred={}
    for s in range(1,17):
        tr=[r for r in rows if r['s']!=s]; te=[r for r in rows if r['s']==s]
        if not te: continue
        A=np.array([X(r) for r in tr]); y=np.array([r[target] for r in tr])
        w,*_=np.linalg.lstsq(A,y,rcond=None)
        for r in te: pred[(r['s'],r['T'])]=float(np.dot(X(r),w))
    return pred
def rep(name,e,a):
    mae=st.mean(abs(x-y) for x,y in zip(e,a)); print(f'  {name:28s} 平均 {st.mean(e)/1000:5.1f}k  平均誤差 {mae/1000:5.1f}k  相関 {st.correlation(e,a):.2f}')
print(len(rows),'件')
for tgt,simk,simk0,nm in (('ad','sd','sd0','削った量'),('al','sl','sl0','削られた量')):
    a=[r[tgt] for r in rows]; p=cv(tgt)
    print(f'{nm}: 実際の平均 {st.mean(a)/1000:.1f}k')
    rep('細かい見積もり（前）',[r[simk0] for r in rows],a)
    rep('細かい見積もり（今回）',[r[simk] for r in rows],a)
    rep('粗い近似（seed抜き）',[p[(r['s'],r['T'])] for r in rows],a)
a=[r['ad']-r['al'] for r in rows]; pd=cv('ad'); pl=cv('al')
print(f'差し引き: 実際の平均 {st.mean(a)/1000:.1f}k')
rep('細かい見積もり（前）',[r['sd0']-r['sl0'] for r in rows],a)
rep('細かい見積もり（今回）',[r['sd']-r['sl'] for r in rows],a)
rep('粗い近似（seed抜き）',[pd[(r['s'],r['T'])]-pl[(r['s'],r['T'])] for r in rows],a)
