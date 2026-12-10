# P1 の生産（P2 の手番 T の後、P1 の手番 T+1..T+7 の購入）を、P2 が手番 T に知り得る情報で見込む方法を比べる。
# 実際の購入: FORCED-PURCHASE P1 行（置けたものだけ）。P2 から見ると、新しく現れた P1 部隊にあたる。
import json,re,sys,collections,statistics as st,os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import layered as L, layered_prod as P
RUN='.tmp/art20/kc1b_dbg'
COST={k:int(v['コスト']) for k,v in L.UNIT.items()}
TYPES=['軽歩兵','重歩兵','装甲車','軽戦車','中戦車','重自走砲','ロケットランチャー','砲台']
def vec(lst):  # 兵種ごとの金額
    v=collections.Counter()
    for t in lst: v[t]+=COST[t]
    return v
def scale(v,f): return collections.Counter({k:x*f for k,x in v.items()})
res=collections.defaultdict(list)
for s in range(1,17):
    boards={}; buy=collections.defaultdict(list)
    for l in open(f'{RUN}/s{s}/seed0.log'):
        m=re.match(r'BOARD T(\d+) P2 (.*)',l)
        if m: boards[int(m.group(1))]=json.loads(m.group(2))
        m=re.match(r'FORCED-PURCHASE T(\d+) P1 (\w+) site=\S+ -> \(',l)
        if m: buy[int(m.group(1))].append(L.EN_TO_JA.get(m.group(2),m.group(2)))
    for T in range(10,28):
        if T not in boards: continue
        act=vec([t for r in range(T+1,T+8) for t in buy.get(r,[])])
        typ,n=P.p1_prod(boards[T])
        A=collections.Counter({typ:COST[typ]*n*7}) if typ else collections.Counter()
        last3=vec([t for r in range(T-2,T+1) for t in buy.get(r,[])])
        last6=vec([t for r in range(T-5,T+1) for t in buy.get(r,[])])
        inc=sum(1000 if q['terrain']!='Capital' else 4000 for q in boards[T]['properties'] if q['owner']==1)
        B=scale(last3,7/3); D=scale(last6,7/6)
        tot3=sum(last3.values()) or 1
        C=collections.Counter({k:inc*7*x/tot3 for k,x in last3.items()})
        for name,pred in (('今の見積もり（最多金額の兵種を収入ぶん）',A),('直近3手番の購入をそのまま7手番',B),('直近6手番の購入をそのまま7手番',D),('収入×7を直近3手番の兵種比で配分',C)):
            res[name].append((pred,act))
print('件数',len(res[next(iter(res))]),'（seed1-16, P2手番 T=10..27, 見込む範囲 P1 の T+1..T+7）')
for name,rows in res.items():
    tot_e=[sum(p.values()) for p,a in rows]; tot_a=[sum(a.values()) for p,a in rows]
    l1=[sum(abs(p.get(t,0)-a.get(t,0)) for t in set(p)|set(a)) for p,a in rows]
    print(f'\n{name}')
    print(f'  7手番の生産額: 見込み平均 {st.mean(tot_e)/1000:.0f}k 実際平均 {st.mean(tot_a)/1000:.0f}k 平均誤差 {st.mean(abs(x-y) for x,y in zip(tot_e,tot_a))/1000:.0f}k')
    print(f'  兵種別の金額のずれ（合計の絶対差）平均 {st.mean(l1)/1000:.0f}k  実際の生産額に対する比 {st.mean(l1)/st.mean(tot_a):.2f}')
    for t in ('軽歩兵','中戦車','重自走砲','砲台'):
        pe=st.mean(p.get(t,0) for p,a in rows)/COST[t]; pa=st.mean(a.get(t,0) for p,a in rows)/COST[t]
        print(f'  {t}: 見込み {pe:.1f}体 実際 {pa:.1f}体 1件あたり平均誤差 {st.mean(abs(p.get(t,0)-a.get(t,0)) for p,a in rows)/COST[t]:.1f}体')
