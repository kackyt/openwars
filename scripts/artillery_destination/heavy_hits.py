"""砲台の射撃の標的を兵種別に数える（中戦車・重自走砲を重視）。人間ログ(jsonl)と通し対局(seed json)の両方。"""
import os as _os, sys as _sys
HERE = _os.path.dirname(_os.path.abspath(__file__))
OUT = _os.path.join(_os.getcwd(), '.tmp', 'artillery_destination')
_os.makedirs(OUT, exist_ok=True)
if HERE not in _sys.path:
    _sys.path.insert(0, HERE)
import json,re,sys,glob,os,collections
HEAVY={'MdTank','HeavySpGun','中戦車','重自走砲'}
def human(path):
    ev=[json.loads(l) for l in open(path,encoding='utf8')]
    alive={}; c=collections.Counter(); kill=collections.Counter(); seen=set()
    for e in ev:
        if e['event']=='UnitProduced': alive[e['entity']]=e['unit_type']
        if e['event']=='UnitAttacked' and alive.get(e['attacker'])=='Artillery' and e['player']==2:
            key=(e['turn'],e['attacker'],e['defender'])
            if key in seen: continue
            seen.add(key); t=alive.get(e['defender'],'?'); c[t]+=1
            if e['defender_hp_after']==0: kill[t]+=1
    return c,kill
def ai(path):
    d=json.load(open(path,encoding='utf8'))['results'][0]
    sh={s['turn']:s for s in d['strategic_history']}
    c=collections.Counter()
    for a in d['action_history']:
        if a['player_id']!=2: continue
        prev=sh.get(a['round']-1)
        if not prev: continue
        types={u['unit_id']:u['unit_type'] for u in prev['units']}
        gp={(u['x'],u['y']) for u in prev['units'] if u['player_id']==2 and u['unit_type']=='砲台' and not u.get('transporting_by')}
        for act in a['actions']:
            m=re.match(r'Attack \{ target_pos: GridPosition \{ x: (\d+), y: (\d+) \}, target_entity: \d+v\d+#(\d+)',act)
            if m and (int(m[1]),int(m[2])) in gp: c[types.get(int(m[3]),'?')]+=1
    return c
c,k=human('battle_map20_v200_vs_human.jsonl')
print('human 34T: 射撃',sum(c.values()),'中戦車+重自走砲',sum(v for t,v in c.items() if t in HEAVY),dict(c),'撃破',dict(k))
for dirp in sys.argv[1:]:
    tot=[];hv=[]
    for f in sorted(glob.glob(f'{dirp}/seed*.json')):
        c=ai(f); h=sum(v for t,v in c.items() if t in HEAVY); tot.append(sum(c.values())); hv.append(h)
        print(dirp.split('/')[-2], os.path.basename(f),'射撃',sum(c.values()),'中戦車+重自走砲',h,dict(c))
