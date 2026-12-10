# 60件の判断で、手番ごとの見積もり（layered.py）と、今の見積もり（二乗則）と、実際を比べる。
import json,sys,math,collections,statistics as st,os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import layered as L, est_vs_act as ea, breakdown as b
run=sys.argv[1]; PROD=sys.argv[2] if len(sys.argv)>2 else 'oracle'
W=4; rows=[]
for s in range(1,17):
    import os
    if not os.path.exists(f"{run}/s{s}/seed0.json"): continue
    boards,prod=L.load(run,s)
    js=json.load(open(f'{run}/s{s}/seed0.json'))['results'][0]
    H={h['turn']:h for h in js['strategic_history']}; A=js['attacks']
    for T,line,units in ea.decisions(f'{run}/s{s}/seed0.log'):
        if T<20 or T+W-1 not in H or T not in boards: continue
        P,B,V,ch=b.parse(line); p=P[1]
        dep=sum(q['enemy'] for q in P); share=B['enemy']*p['enemy']//dep if dep else 0
        O={u['id']:u for u in units if u['side']=='O' and u['route']==1 and not u['reserve']}
        Ov=sum(u['value'] for u in O.values()); est=p['enemy']+share
        if not O or Ov<=est: continue
        board=boards[T]
        cap=(11,4)
        slots=[(q['x'],q['y']) for q in board['properties'] if q['owner']==1 and q['terrain'] in ('Capital','City','Factory') and L.dist((q['x'],q['y']),cap)<=3]
        if PROD=='oracle': pb=prod
        elif PROD=='none': pb={}
        else:
            # 収入ぶん、盤上の P1 の戦闘部隊で価値の最も大きい兵種を作る（兵種は判断時に分からないので）
            inc=sum(1000 if q['terrain']!='Capital' else 4000 for q in board['properties'] if q['owner']==1)
            vals=collections.Counter()
            for u in board['units']:
                if u['player_id']==1 and L.weapons(u['unit_type']): vals[u['unit_type']]+=u['cost']*u['hp']//100
            typ=vals.most_common(1)[0][0]; c=int(L.UNIT[typ]['コスト'])
            pb={T+k:[(typ,cap)]*max(1,inc//c) for k in (1,2,3)}
        dealt,lost,left,su=L.run_decision(board,set(O),pb,T,slots)
        win=[a for a in A if (a['player']==2 and T<=a['round']<T+W) or (a['player']==1 and T<a['round']<T+W)]
        a_dealt=sum(ea.cost_en(a['defender_type'])*(a['defender_hp_before']-a['defender_hp_after'])//100 for a in win if a['player']==2 and a['attacker'] in O)
        a_lost=sum(ea.cost_en(a['attacker_type'])*(a['attacker_hp_before']-a['attacker_hp_after'])//100 for a in win if a['player']==2 and a['attacker'] in O)
        a_lost+=sum(ea.cost_en(a['defender_type'])*(a['defender_hp_before']-a['defender_hp_after'])//100 for a in win if a['player']==1 and a['defender'] in O)
        # 砲台(14,4) が4手番後に残るか: 見積もりと実際
        bat=[u['unit_id'] for u in board['units'] if u['player_id']==1 and u['unit_type']=='砲台' and (u['x'],u['y'])==(14,4)]
        end={u['unit_id'] for u in H[T+W-1]['units']}
        rows.append(dict(s=s,T=T,O=Ov,est=est,old_dealt=est,old_lost=Ov-math.sqrt(Ov*Ov-est*est),new_dealt=dealt,new_lost=lost,dealt=a_dealt,lost=a_lost,
            bat_new=bool(bat) and bat[0] in left, bat_act=bool(bat) and bat[0] in end, has_bat=bool(bat)))
k=lambda x:f'{x/1000:.0f}k'
print(f'判断 {len(rows)} 件（敵の生産: {PROD}）')
for name,key in (('与えた損害','dealt'),('自軍の被害','lost')):
    act=[r[key] for r in rows]; old=[r['old_'+key] for r in rows]; new=[r['new_'+key] for r in rows]
    mae=lambda xs:st.mean(abs(x-y) for x,y in zip(xs,act))
    print(f'{name}: 実際 平均{k(st.mean(act))} | 今の見積もり 平均{k(st.mean(old))} 誤差の平均{k(mae(old))} | 新しい見積もり 平均{k(st.mean(new))} 誤差の平均{k(mae(new))}')
    for x,y,lab in ((old,act,'今'),(new,act,'新')):
        if len(set(x))>1: print(f'   相関({lab}) {st.correlation(x,y):.2f}')
hb=[r for r in rows if r['has_bat']]
print('砲台(14,4)が4手番後に残る: 実際',sum(r['bat_act'] for r in hb),'/',len(hb),' 新しい見積もり',sum(r['bat_new'] for r in hb),'/',len(hb),' 一致',sum(r['bat_act']==r['bat_new'] for r in hb))
json.dump(rows,open(f'.tmp/route_posture/layered_{PROD}.json','w'))
for r in rows[:12]: print(r['s'],r['T'],'実際',k(r['dealt']),k(r['lost']),'新',k(r['new_dealt']),k(r['new_lost']),'今',k(r['old_dealt']),k(r['old_lost']))
