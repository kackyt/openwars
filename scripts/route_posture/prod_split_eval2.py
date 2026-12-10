# 生産した部隊の行き先を「T+1..T+7 で最後に予備以外に数えられた進軍路」で決め、見積もりと実際を並べる。
import json,sys,collections,statistics as st
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import prod_split as S
import os
R=json.load(open(os.environ.get('IN','.tmp/route_posture/prod_split.json'))); est={(s,T):o for s,T,o in R}
rows=[]; dec=collections.defaultdict(list)
for s in range(1,17):
    boards,buy,ru,frs,atk=S.parse(s)
    for T in sorted(ru):
        if (s,T) not in est: continue
        o=est[(s,T)]
        old={u['unit_id'] for u in boards[T]['units']}
        new=[u for u in boards[T+1]['units'] if u['player_id']==2 and u['unit_id'] not in old]
        tot=collections.defaultdict(lambda:[0,0,0,0])
        for idx,(t,site) in enumerate(buy[T]):
            m=[u for u in new if (u['x'],u['y'])==site and S.ja(u['unit_type'])==t]
            if not m: continue
            uid=m[0]['unit_id']; dest=None; seen=False
            for k in range(1,8):
                for sd,i,rr,rs in ru.get(T+k) or []:
                    if sd=='O' and i==uid:
                        seen=True
                        if not rs: dest=rr
            d,l=S.actual(atk,{uid},set(range(T+1,T+8)),set(range(T+1,T+8)))
            if dest is None: rows.append(('予備のまま' if seen else '記録なし',t,None,None,d[uid],l[uid])); continue
            e=o[str(dest)]['pkg'].get(str(idx))
            if e is None: continue
            nm='西' if dest==1 else '北東'
            rows.append((nm,t,e[0],e[1],d[uid],l[uid]))
            tot[nm][0]+=e[0]; tot[nm][1]+=e[1]; tot[nm][2]+=d[uid]; tot[nm][3]+=l[uid]
        for nm,v in tot.items(): dec[nm].append(v)
def corr(a,b):
    return st.correlation(a,b) if len(a)>2 and st.pstdev(a)>0 and st.pstdev(b)>0 else float('nan')
for dest in ('西','北東','予備のまま','記録なし'):
    rr=[r for r in rows if r[0]==dest]
    if not rr: continue
    ad=st.mean(r[4] for r in rr)/1000; al=st.mean(r[5] for r in rr)/1000
    if dest in ('予備のまま','記録なし'):
        print(f'{dest} {len(rr)}体 実際 削った {ad:.2f}k 削られた {al:.2f}k'); continue
    ed=st.mean(r[2] for r in rr)/1000; el=st.mean(r[3] for r in rr)/1000
    print(f'{dest} {len(rr)}体  見積もり 削った {ed:.2f}k 削られた {el:.2f}k 差引 {ed-el:+.2f}k | 実際 削った {ad:.2f}k 削られた {al:.2f}k 差引 {ad-al:+.2f}k  相関 削った {corr([r[2] for r in rr],[r[4] for r in rr]):.2f} 削られた {corr([r[3] for r in rr],[r[5] for r in rr]):.2f}')
    bt=collections.defaultdict(list)
    for r in rr: bt[r[1]].append(r)
    for t,v in sorted(bt.items(),key=lambda x:-len(x[1])):
        print(f'   {t} {len(v)}体 見積もり {st.mean(x[2] for x in v)/1000:.2f}/{st.mean(x[3] for x in v)/1000:.2f}k 実際 {st.mean(x[4] for x in v)/1000:.2f}/{st.mean(x[5] for x in v)/1000:.2f}k  戦闘なし 見積もり {sum(1 for x in v if x[2]==0 and x[3]==0)} 実際 {sum(1 for x in v if x[4]==0 and x[5]==0)}')
for nm,v in dec.items():
    print(f'判断ごとの生産部隊合計（{nm}, {len(v)}件）: 見積もり差引 {st.mean(x[0]-x[1] for x in v)/1000:+.1f}k 実際差引 {st.mean(x[2]-x[3] for x in v)/1000:+.1f}k  負になった件数 見積もり {sum(x[0]-x[1]<0 for x in v)} 実際 {sum(x[2]-x[3]<0 for x in v)}  相関 {corr([x[0]-x[1] for x in v],[x[2]-x[3] for x in v]):.2f}')
