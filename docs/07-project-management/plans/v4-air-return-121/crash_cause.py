"""全航空機の墜落について、完全に帰れなくなった手番の状態と、その時に届く空港を塞いでいた相手を集計する。

使い方: python -X utf8 crash_cause.py <スイープの出力先>（OPENWARS_TRACE_AIR_RETURN=1 と
OPENWARS_ACTION_LOG=1 を付けた observe.patch 適用版）
"""
import json,sys
from collections import Counter,defaultdict
import crash_history as T
from audit import distance as dist
LOST=('NoRouteWithinFuel','CrashAtUpdate','NoSite','Unavailable')
MV={'軽戦闘機':8,'重戦闘機':9,'爆撃機':7,'戦闘ヘリ':5,'輸送ヘリ':7}
st=lambda e:'可' if 'Ok' in e else e['Err']
def main(root):
    C=Counter();B=Counter();K=Counter();L=Counter();n=0;ever=Counter();cmdc=Counter()
    for name,events,row in T.units(root):
        s=T.side(name);obs=defaultdict(list)
        for e in row['invasion_events']:
            if e['type']=='air121' and e['player_id']==s: obs[e['turn']].append(e)
        tl=defaultdict(list)
        for e in row['invasion_events']:
            if e['type']=='air121': tl[e['turn'],e['player_id']].append(e)
        alive=lambda o:{u[0]:u for u in o['units'] if u[1]==s and u[7]>0 and u[8] and not u[9]}
        for (tc,p),steps in sorted(tl.items()):
            if p!=2 or (tc+1,1) not in tl: continue
            ports={tuple(q[:2]) for q in steps[-1]['ports']}; aft=alive(tl[tc+1,1][0])
            for uid,u in alive(steps[-1]).items():
                if u[5] or tuple(u[3:5]) in ports or uid in aft: continue
                n+=1; typ=u[2]; h=T.history(events,uid); ts=[tc]
                if tc not in h or not h[tc]['start']: C[typ,'記録なし']+=1; continue
                while ts[-1]-1 in h and h[ts[-1]-1]['start']: ts.append(ts[-1]-1)
                seq=[]
                for t in sorted(ts):
                    seq.append((t,'開始',st(h[t]['start']['now']),h[t]['start']))
                    for c in h[t]['cmds']:
                        if c['kind']!='ReplacedWait': seq.append((t,c['kind'],st(c['next']),c))
                good=[k for k,x in enumerate(seq) if x[2] not in LOST]
                if not good: C[typ,'生産時から帰れない']+=1; continue
                i=good[-1]+1
                if i>=len(seq): C[typ,'最後まで帰れる見積り']+=1; continue
                t,kind,_,e=seq[i]; bt=seq[i-1]; before=st(e['now']) if kind!='開始' and st(e['now']) not in LOST else bt[2]
                C[typ,before]+=1; cmdc[before,('命令が無いまま' if bt[1]=='開始' else '命令の後、次の手番までに') if kind=='開始' else kind,h[t]['layers'][0] if h[t]['layers'] else '-']+=1
                if before!='Occupied': 
                    if before=='可':
                        ok=(e.get('now') if kind!='開始' else (bt[3].get('next') or bt[3]['now'])); L[typ,ok['Ok']['turns'] if ok and 'Ok' in ok else '?']+=1
                    continue
                # 直前の観測の占有者
                src=bt if kind=='開始' else (t,kind,None,e); tt=src[0]; r=src[3]; a=(r['after'] if kind=='開始' and 'after' in r else r['before']); f=a['fuel']; pos=a['pos']
                xs=[x for x in obs[tt] if any(v[0]==uid and v[3:5]==pos for v in x['units'])]; o=xs[-1] if xs else obs[tt][-1]
                m=MV[typ]; daily=2 if 'ヘリ' in typ else 5
                who={tuple(v[3:5]):v for v in o['units'] if v[7]>0 and not v[9] and v[0]!=uid}
                r=sorted((dist(pos,p[:2]),tuple(p[:2])) for p in o['ports'] if p[2]==s and tuple(p[:2]) in who and dist(pos,p[:2])+daily*((dist(pos,p[:2])-1)//m)<=f)
                if not r: B['直線では届く塞がった空港なし']+=1; continue
                kinds={'航空機' if who[p][8] else '地上部隊' for _,p in r}; B['すべて地上部隊' if kinds=={'地上部隊'} else 'すべて航空機' if kinds=={'航空機'} else '両方']+=1
                w=who[r[0][1]]; K[w[2]]+=1
    print('墜落',n); g=Counter()
    for (t,k),v in C.items(): g[k]+=v
    print('決定打の直前の状態',g.most_common()); [print('  ',k,v) for k,v in C.most_common()]
    print('命令',cmdc.most_common(12)); print('「可」だった時の着陸手番',L.most_common())
    print('塞いでいた相手（届く空港のすべてで見る）',B.most_common()); print('最寄りの相手',K.most_common(8))
if __name__=="__main__": main(sys.argv[1])
