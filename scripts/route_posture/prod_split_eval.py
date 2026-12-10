# prod_split.json（見積もり）を、実際の対局の値と並べる。
import json,sys,collections,statistics as st
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import prod_split as S
import os
R=json.load(open(os.environ.get('IN','.tmp/route_posture/prod_split.json')))
est={(s,T):o for s,T,o in R}
def corr(a,b):
    if len(a)<3 or st.pstdev(a)==0 or st.pstdev(b)==0: return float('nan')
    return st.correlation(a,b)
def summ(name,pairs):
    if not pairs: print(name,'0件'); return
    e=[p[0] for p in pairs]; a=[p[1] for p in pairs]
    mae=sum(abs(x-y) for x,y in pairs)/len(pairs)
    print(f'{name}: {len(pairs)}件  見積もり平均 {st.mean(e)/1000:.1f}k  実際平均 {st.mean(a)/1000:.1f}k  平均誤差 {mae/1000:.1f}k  相関 {corr(e,a):.2f}')
ex=collections.defaultdict(list)   # 既にいる部隊（進軍路ごと）
pk=collections.defaultdict(list)   # 生産した部隊（実際に向かった進軍路ごと）
zero=collections.Counter()
cache={}
for s in range(1,17):
    boards,buy,ru,frs,atk=S.parse(s)
    for T in sorted(ru):
        if (s,T) not in est: continue
        o=est[(s,T)]
        p2=set(range(T,T+8)); p1=set(range(T+1,T+8))
        for r in ('1','0'):
            ids=set(o[r]['acting'])
            if not ids: continue
            d,l=S.actual(atk,ids,p2,p1)
            ad=sum(d.values()); al=sum(l.values())
            ex[(r,'d')].append((o[r]['base_d'],ad)); ex[(r,'l')].append((o[r]['base_l'],al))
        # 生産した部隊の id: T+1 の盤面で、購入した位置にいる同じ兵種の新しい P2 部隊
        old={u['unit_id'] for u in boards[T]['units']}
        new=[u for u in boards[T+1]['units'] if u['player_id']==2 and u['unit_id'] not in old]
        later={i:(rr,rs) for sd,i,rr,rs in (ru.get(T+4) or []) if sd=='O'}
        for idx,(t,site) in enumerate(buy[T]):
            m=[u for u in new if (u['x'],u['y'])==site and S.ja(u['unit_type'])==t]
            if not m: zero['id不明']+=1; continue
            uid=m[0]['unit_id']
            if uid not in later: zero['T+4に経路なし']+=1; continue
            rr,rs=later[uid]
            dest='予備' if rs else ('西' if rr==1 else '北東')
            d,l=S.actual(atk,{uid},set(range(T+1,T+8)),set(range(T+1,T+8)))
            ad=d[uid]; al=l[uid]
            if rs: pk[(dest,'d')].append((float('nan'),ad)); pk[(dest,'l')].append((float('nan'),al)); continue
            e=o[str(rr)]['pkg'].get(str(idx))
            if e is None: zero['見積もりで置けず']+=1; continue
            pk[(dest,'d')].append((e[0],ad)); pk[(dest,'l')].append((e[1],al))
            pk[(dest,'n')].append((e[0]>0 or e[1]>0, ad>0 or al>0))
print('== (1) 既にいる部隊の8手番（生産なしの見積もり）==')
for r,nm in (('1','西'),('0','北東')):
    summ(f'{nm} 削った量',ex[(r,'d')]); summ(f'{nm} 削られた量',ex[(r,'l')])
print('== (2) 生産した部隊1体ずつの7手番 ==')
print('数えられなかった:',dict(zero))
for dest in ('西','北東'):
    summ(f'{dest}へ 削った量',pk[(dest,'d')]); summ(f'{dest}へ 削られた量',pk[(dest,'l')])
    n=pk[(dest,'n')]
    if n:
        print(f'  戦闘に加わった体数: 見積もり {sum(e for e,a in n)}/{len(n)}  実際 {sum(a for e,a in n)}/{len(n)}')
for nm in ('予備',):
    a=pk[(nm,'d')]; b=pk[(nm,'l')]
    if a: print(f'予備に数えられた生産部隊 {len(a)}体: 実際 削った量平均 {st.mean(x[1] for x in a)/1000:.1f}k 削られた量平均 {st.mean(x[1] for x in b)/1000:.1f}k')
