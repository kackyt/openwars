"""V200 の手番をまたぐ状態の影響の集計（engine/tests/v200_turn_probe.rs の出力 PROBE 行を読む）。

使い方: python -X utf8 scripts/map42_analysis/reverse_turn/v200_state_check.py '<出力ファイルのglob>'
各ジョブ（通し対局のログ・手番・温めの手番数・乱数）の V200 の1手番を、実際の対局のその手番と比べる。
"""
import sys
import json,glob,re,statistics as st,collections
norm=lambda c: re.sub(r', target_entity: [^ }]+','',c)
logs={}
def game(path):
    if path not in logs:
        r=json.load(open(path))['results'][0]
        logs[path]=({(a['turn'],a['player_id']):a for a in r['action_history']},{x['turn']:x for x in r['strategic_history']})
    return logs[path]
def overlap(a,b):
    ca,cb=collections.Counter(a),collections.Counter(b)
    return sum((ca&cb).values())/max(len(a),len(b),1)
D={}
for f in glob.glob(sys.argv[1]):
    for line in open(f):
        d=json.loads(line[6:]); j=d['job']
        A,S=game(j['log']); t=j['from']
        start_p2={u['unit_id'] for u in S[t-1]['units'] if u['player_id']==2}
        D[(j['variant'],j['log'],t,j['warmup'],j['seed'])]=dict(
            cmds=[norm(c) for c in d['commands']],
            kill=len(start_p2-{u[0] for u in d['p2']}),
            pos={u[0]:(u[1],u[2]) for u in d['p1'] if u[0] is not None},
            deep=sum(1 for u in d['p1'] if u[2]<=6),
            p2hp=sum(u[3] for u in d['p2'] if u[0] in start_p2))
def actual(log,t):
    A,S=game(log); p2s=A[(t,2)]['start_units']
    start_p2={u['unit_id'] for u in S[t-1]['units'] if u['player_id']==2}
    return dict(cmds=[norm(c) for c in A[(t,1)]['actions']],
                kill=len(start_p2-{u['unit_id'] for u in p2s if u['player_id']==2}),
                pos={u['unit_id']:(u['x'],u['y']) for u in p2s if u['player_id']==1},
                deep=sum(1 for u in p2s if u['player_id']==1 and u['y']<=6))
def posm(a,b):
    ks=[k for k in a['pos'] if k in b['pos']]
    return sum(a['pos'][k]==b['pos'][k] for k in ks)/max(1,len(ks))
keys={(k[0],k[1],k[2]) for k in D}
print('比較                          命令の一致(順不同)  部隊の終了位置一致  撃破数の差|平均|  自陣側の敵の差|平均|')
def line(name,pairs):
    print(f"{name:28} {st.mean(overlap(a['cmds'],b['cmds']) for a,b in pairs):10.2f} {st.mean(posm(a,b) for a,b in pairs):14.2f} {st.mean(abs(a['kill']-b['kill']) for a,b in pairs):14.2f} {st.mean(abs(a['deep']-b['deep']) for a,b in pairs):14.2f}")
for w in (0,1,3,6):
    line(f'温め{w} 対 実際',[(D[(v,l,t,w,s)],actual(l,t)) for v,l,t in keys for s in (1,2)])
for w in (0,6):
    line(f'温め{w}: 乱数1 対 乱数2',[(D[(v,l,t,w,1)],D[(v,l,t,w,2)]) for v,l,t in keys])
line('温め0 対 温め6（同じ乱数）',[(D[(v,l,t,0,s)],D[(v,l,t,6,s)]) for v,l,t in keys for s in (1,2)])
print('\n撃破数の平均（実際 / 温め0 / 温め6）と自陣側の敵の平均、版ごと')
for v in ('ivkBRe','ivkBReSCPcLS'):
    ks=[k for k in keys if k[0]==v]
    a=[actual(l,t) for _,l,t in ks]
    print(v,'撃破', round(st.mean(x['kill'] for x in a),2), round(st.mean(D[(vv,l,t,0,s)]['kill'] for vv,l,t in ks for s in (1,2)),2), round(st.mean(D[(vv,l,t,6,s)]['kill'] for vv,l,t in ks for s in (1,2)),2),
          ' 自陣側の敵', round(st.mean(x['deep'] for x in a),2), round(st.mean(D[(vv,l,t,0,s)]['deep'] for vv,l,t in ks for s in (1,2)),2), round(st.mean(D[(vv,l,t,6,s)]['deep'] for vv,l,t in ks for s in (1,2)),2))
