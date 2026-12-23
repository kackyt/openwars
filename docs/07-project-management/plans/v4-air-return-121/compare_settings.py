"""航空機の帰投の版を比べる：帰れなくなった一手の型ごとの機数、給油後の任務復帰、攻撃の損害、輸送、勝ち。

observe.patch を当てた mcp-server に OPENWARS_TRACE_AIR_RETURN=1 と OPENWARS_ACTION_LOG=1 を付け、
1局ごとに RUNS/<版>/<map>_<as-given|swapped>_<seed>/ へ run_matchup_sweep.py で出力しておく（as-given＝V4先手）。

使い方: RUNS=<出力先> VS=base,m2a0o1 python -X utf8 compare_settings.py seed下限 seed上限 [map,...]
版の1つは base（基準）にする。1局の集計は各出力先の fr.pkl に残す。
"""
import sys,os,glob,json,random,pickle,hashlib
from collections import Counter,defaultdict
RUNS=os.environ.get('RUNS','runs')
import crash_history as T, audit
from audit import distance as dist
LOST=('NoRouteWithinFuel','CrashAtUpdate','NoSite','Unavailable')
AIR={'戦闘ヘリ','輸送ヘリ','軽戦闘機','重戦闘機','爆撃機'}
st=lambda e:'可' if 'Ok' in e else e['Err']
VS=tuple(os.environ.get('VS','base,m2a0o1').split(','))
def one(root):
    """1局の指標。結果は root/fr.pkl に残す"""
    c=root+'/fr.pkl'
    if os.path.exists(c): return pickle.load(open(c,'rb'))
    (name,events,row),=T.units(root); s=T.side(name); o=dict(name=name,turns=row['turns'],result=row['result'],side=s)
    tl=defaultdict(list); ev=row['invasion_events']
    for e in ev:
        if e['type']=='air121': tl[e['turn'],e['player_id']].append(e)
    planes=lambda x:{u[0]:u for u in x['units'] if u[1]==s and u[7]>0 and u[8] and not u[9]}
    H=defaultdict(list)
    for e in events:
        u=e['unit'] if e['tag']=='ACTION' else e.get('unit')
        if u is not None: H[u].append(e)
    crash=[]
    for (tc,p),steps in sorted(tl.items()):
        if p!=2 or (tc+1,1) not in tl: continue
        ports={tuple(q[:2]) for q in steps[-1]['ports']}; aft=planes(tl[tc+1,1][0])
        for uid,u in planes(steps[-1]).items():
            if u[5] or tuple(u[3:5]) in ports or uid in aft: continue
            h=T.history(H[uid],uid); kind=None; t0=None; layer='-'
            if tc in h and h[tc]['start']:
                ts=[tc]
                while ts[-1]-1 in h and h[ts[-1]-1]['start']: ts.append(ts[-1]-1)
                seq=[]
                for t in sorted(ts):
                    seq.append((t,'開始',st(h[t]['start']['now']),h[t]['start']))
                    for x in h[t]['cmds']:
                        if x['kind']!='ReplacedWait': seq.append((t,x['kind'],st(x['next']),x))
                good=[k for k,x in enumerate(seq) if x[2] not in LOST]
                if not good: kind='生産時から帰れない'
                elif good[-1]+1>=len(seq): kind='最後まで帰れる見積り'
                else:
                    i=good[-1]+1; t0,k,_,e=seq[i]; bt=seq[i-1]
                    if k=='開始':
                        kind='命令なし' if bt[1]=='開始' else '命令後'
                    else: kind=k
                    state=st(e['now']) if k!='開始' and st(e['now']) not in LOST else bt[2]
                    layer=(h[t0]['layers'] or ['-'])[0]
                    kind=(kind,state)
            crash.append((tc,uid,u[2],kind,t0,layer))
    o['crash']=crash
    # 航空機の攻撃：与えた損害・反撃の損害
    o['atk']=[(e['turn'],e['attacker_id'],e['attacker_unit_type'],e['damage_value_dealt'],e['counter_value_received']) for e in ev if e['type']=='unit_attacked' and e['attacker_player_id']==s and e['attacker_unit_type'] in AIR]
    o['atkall']=[(e['turn'],e['damage_value_dealt'],e['counter_value_received'],e['attacker_player_id']==s) for e in ev if e['type']=='unit_attacked']
    o['prod']=[(e['turn'],e['unit_type'],e['cost'],e['unit_id']) for e in ev if e['type']=='unit_produced' and e['player_id']==s]
    kinds={e['unit_id']:e['unit_type'] for e in ev if e['type']=='unit_produced'}
    o['drop']=[e['turn'] for e in ev if e['type']=='unit_unloaded' and e['player_id']==s and kinds.get(e['transport_id'])=='輸送ヘリ']
    o['cap']=[e['turn'] for e in ev if e['type']=='property_capture_progressed' and e['player_id']==s and e['completed']]
    # keep_return が帰した機体（輸送ヘリ以外）：着陸・給油・その後の攻撃・最期
    kr=[(e['turn'],e['unit']) for e in events if e['tag']=='ACTION' and e['layer']=='keep_return']
    pos={}
    for (t,p),steps in tl.items():
        if p==s:
            for uid,u in planes(steps[0]).items(): pos[uid,t]=u
    typ={u:x[2] for (u,_),x in pos.items()}
    o['kr']=[(t,u,typ.get(u)) for t,u in kr]
    o['pos']={k:(v[3],v[4],v[5],v[6]) for k,v in pos.items()}
    refuel=[]
    for (u,t),v in pos.items():
        w=pos.get((u,t-1))
        if w and v[5]>w[5]: refuel.append((t,u,v[2]))
    o['refuel']=refuel
    f={m['turn']:(m['p1_funds'],m['p2_funds']) for m in row['metrics']}; o['asset']={}; o['props']={}
    for x in row['strategic_history']:
        v={1:0,2:0}
        for u in x['units']: v[u['player_id']]+=u['cost']*u['hp']/100
        g=f.get(x['turn'],(0,0)); v[1]+=g[0]; v[2]+=g[1]; o['asset'][x['turn']]=v[s]-v[3-s]
        q=Counter(z['owner'] for z in x['properties']); o['props'][x['turn']]=q[s]-q[3-s]
    o['hist']=hashlib.sha256(json.dumps(row['action_history'],sort_keys=True).encode()).hexdigest()
    pickle.dump(o,open(c,'wb')); return o
def load(lo,hi,maps=None):
    d={v:{} for v in VS}
    for v in VS:
        for p in glob.glob(f'{RUNS}/{v}/*/summary.json'):
            k=os.path.basename(os.path.dirname(p)); m,o,s=k.rsplit('_',2)
            if lo<=int(s)<=hi and (not maps or m in maps): d[v][k]=os.path.dirname(p)
    return d
def boot(d,n=3000):
    ks=sorted(d); r=random.Random(1); m=lambda q:sum(sum(d[k]) for k in q)/max(1,sum(len(d[k]) for k in q))
    b=sorted(m(r.choices(ks,k=len(ks))) for _ in range(n)); return m(ks),b[int(n*.025)],b[int(n*.975)]
win=lambda g:g['result']==f"P{g['side']}_Win"
if __name__=='__main__':
    from concurrent.futures import ProcessPoolExecutor
    lo,hi=int(sys.argv[1]),int(sys.argv[2]); maps=sys.argv[3].split(',') if len(sys.argv)>3 else None
    d=load(lo,hi,maps); vs=[v for v in VS if d[v]]; ks=sorted(set.intersection(*(set(d[v]) for v in vs)))
    with ProcessPoolExecutor(2) as ex: G={v:dict(zip(ks,ex.map(one,[d[v][k] for k in ks]))) for v in vs}
    cl=lambda k:k.rsplit('_',1)[0]; n=len(ks); print('組',n,dict(Counter(k.rsplit('_',2)[0] for k in ks)))
    cap=lambda k:min(G[v][k]['turns'] for v in vs)-1   # 全版が続いていた最後の手番
    F=lambda x:x[2]!='輸送ヘリ'
    def line(nm,f,fmt='{:.2f}'):
        o=[f'{nm:<14}']; b={k:f(G['base'][k],cap(k)) for k in ks}; o.append(fmt.format(sum(b.values())/n))
        for v in vs[1:]:
            x={k:f(G[v][k],cap(k)) for k in ks}; z=defaultdict(list)
            for k in ks: z[cl(k)].append(x[k]-b[k])
            m,l,h=boot(z); a=sum(z.values(),[]); o.append(f"{v} {fmt.format(sum(x.values())/n)} ({m:+,.2f} [{l:+,.2f}〜{h:+,.2f}] 増{sum(i>0 for i in a)}減{sum(i<0 for i in a)})")
        print(' | '.join(o))
    print('\n命令列が base と同じ局',{v:sum(G[v][k]['hist']==G['base'][k]['hist'] for k in ks) for v in vs[1:]})
    print('\n== 1局あたり（全版がともに続いていた最後の手番まで）')
    for nm,q in (('命令なし',lambda c:c[3] and c[3][0]=='命令なし'),('待機・移動',lambda c:c[3] and c[3][0]=='Wait'),('　うち塞がり',lambda c:c[3] and c[3][0]=='Wait' and c[3][1]=='Occupied'),('攻撃',lambda c:c[3] and c[3][0]=='Attack'),('命令後',lambda c:c[3] and c[3][0]=='命令後'),('その他',lambda c:not isinstance(c[3],tuple) or c[3][0] not in('命令なし','Wait','Attack','命令後'))):
        line('墜落:'+nm,lambda g,t,q=q:sum(c[0]<=t and F(c) and bool(q(c)) for c in g['crash']))
    line('戦闘機類の墜落',lambda g,t:sum(c[0]<=t and F(c) for c in g['crash'])); line('輸送ヘリの墜落',lambda g,t:sum(c[0]<=t and not F(c) for c in g['crash']))
    line('給油(戦闘機類)',lambda g,t:sum(x[0]<=t and x[2]!='輸送ヘリ' for x in g['refuel'])); line('給油(輸送ヘリ)',lambda g,t:sum(x[0]<=t and x[2]=='輸送ヘリ' for x in g['refuel']))
    line('航空攻撃の回数',lambda g,t:sum(x[0]<=t for x in g['atk'])); line('航空 与損害',lambda g,t:sum(x[3] for x in g['atk'] if x[0]<=t),'{:,.0f}'); line('航空 与−反撃',lambda g,t:sum(x[3]-x[4] for x in g['atk'] if x[0]<=t),'{:,.0f}')
    line('全軍 与損害',lambda g,t:sum(x[1] for x in g['atkall'] if x[0]<=t and x[3]),'{:,.0f}'); line('敵の与損害',lambda g,t:sum(x[1] for x in g['atkall'] if x[0]<=t and not x[3]),'{:,.0f}')
    line('戦闘機類の生産',lambda g,t:sum(x[0]<=t and x[1] in AIR and x[1]!='輸送ヘリ' for x in g['prod'])); line('輸送ヘリの生産',lambda g,t:sum(x[0]<=t and x[1]=='輸送ヘリ' for x in g['prod']))
    line('輸送ヘリの降車',lambda g,t:sum(x<=t for x in g['drop'])); line('占領の完了',lambda g,t:sum(x<=t for x in g['cap']))
    for t0 in(10,20,30,99): line(f'純資産差 T{t0}' if t0<99 else '純資産差 共通最後',lambda g,t,t0=t0:g['asset'].get(min(t,t0),g['asset'][max(g['asset'])]),'{:,.0f}')
    line('拠点差 共通最後',lambda g,t:g['props'].get(t,0))
    print('\n== keep_return が動かした戦闘機類（その版の全手番）')
    for v in vs[1:]:
        c=Counter()
        for k in ks:
            g=G[v][k]; dead={x[1]:x[0] for x in g['crash']}; at=defaultdict(list)
            for x in g['atk']: at[x[1]].append(x[0])
            seen=set()
            for t,u,ty in g['kr']:
                if ty in(None,'輸送ヘリ'): continue
                c['命令']+=1
                if u in seen and (u,t-1) in seen: seen.add((u,t)); continue
                seen|={u,(u,t)}; c['機会']+=1
                r=[x[0] for x in g['refuel'] if x[1]==u and t<x[0]<=t+4]
                if r:
                    c['4手番以内に給油']+=1
                    if any(a>=min(r) for a in at[u]): c['給油後に攻撃']+=1
                elif dead.get(u,99)<=t+4: c['4手番以内に墜落']+=1
        print(v,dict(c))
    print('\n勝ち（50ラウンド以内）',{v:sum(win(G[v][k]) for k in ks) for v in vs},{v:f"新{sum(win(G[v][k]) and not win(G['base'][k]) for k in ks)}失{sum(win(G['base'][k]) and not win(G[v][k]) for k in ks)}" for v in vs[1:]},'結果',{v:dict(Counter(G[v][k]['result'] for k in ks)) for v in vs})
    for m in sorted({k.rsplit('_',2)[0] for k in ks}):
        q=[k for k in ks if k.rsplit('_',2)[0]==m]
        print(f'  {m:7} n{len(q)}',' '.join(f"{v}:戦墜{sum(c[0]<=cap(k) and F(c) for k in q for c in G[v][k]['crash'])/len(q):.1f} 勝{sum(win(G[v][k]) for k in q)} 資産{sum(G[v][k]['asset'].get(cap(k),0) for k in q)/len(q)/1000:.0f}千" for v in vs))
