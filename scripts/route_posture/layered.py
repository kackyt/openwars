# 手番ごとに「攻撃が届く敵」とだけ戦う見積もりを、記録した判断の盤面で再現する。
# 盤面: BOARD 行（P2 の手番の初め）。西の自軍: ROUTE_UNIT O route=1 reserve=false。
# 進め方: P2(T) → P1(T+1) → P2(T+1) → P1(T+2) → P2(T+2) → P1(T+3) → P2(T+3)。
#  - P2: 西の自軍だけが動く。間接攻撃は動かずに撃つ。直接攻撃はエンジンと同じ移動の規則
#    （地形・ZOC・敵マス通過不可・占有マスに止まれない）で届く敵を、期待損害の大きい順に貪欲に割り当てる。
#    攻撃しない部隊は最も近い敵へ近づく。
#  - P1: 手番の初めに生産（PROD で選ぶ）、生産した部隊はその手番は動かない。他の部隊は届く P2 部隊を
#    同じ貪欲で攻撃し、届かなければその場に留まる。
#  - ダメージ: エンジンの式 (基礎×HP+105)/(100+地形防御) に乱数の期待値 +5。反撃は攻撃前の HP で、
#    撃破した攻撃にも反撃がある。間接攻撃（距離>1）には反撃がない。
import json,re,sys,csv,heapq,collections,os
# 1 なら損得によらず届く敵を攻撃する（実際のAIは反撃で損をする攻撃もしている）
ATTACK_ANY=os.environ.get('LAYERED_ATTACK_ANY')=='1'
_HERE=os.path.dirname(os.path.abspath(__file__)); sys.path.insert(0,os.path.join(_HERE,'..')); sys.path.insert(0,_HERE)
from convert_human_log import EN_TO_JA
R='engine/src/resources/master_data/'
G=[list(map(int,r)) for r in csv.reader(open(R+'map/map_20.csv')) if r]
HH,WW=len(G),len(G[0])
LAND={int(r['ID']):r for r in csv.DictReader(open(R+'landscape.csv'))}
MOVE={r['移動タイプ']:r for r in csv.DictReader(open(R+'movement.csv'))}
UNIT={r['名前']:r for r in csv.DictReader(open(R+'unit.csv'))}
WEAP={}
with open(R+'weapon.csv') as f:
    rd=csv.reader(f); head=next(rd)
    for row in rd:
        if row and row[0]: WEAP[row[0]]=dict(rmin=int(row[3]),rmax=int(row[4]),dmg={head[i]:row[i] for i in range(5,len(head)) if head[i]})
def terr(p): return LAND[G[p[1]][p[0]]%100]
def defense(p): return int(terr(p)['地形効果'])
def mcost(mt,p):
    return int(MOVE[mt][terr(p)['名前']])
def nb(x,y):
    d=[(-1,0),(1,0),(-1,-1),(0,-1),(-1,1),(0,1)] if y%2==0 else [(-1,0),(1,0),(0,-1),(1,-1),(0,1),(1,1)]
    return [(x+a,y+b) for a,b in d if 0<=x+a<WW and 0<=y+b<HH]
def cube(x,y):
    q=x-(y-(y&1))//2; return q,y,-q-y
def dist(a,c):
    A=cube(*a);B=cube(*c);return max(abs(A[i]-B[i]) for i in range(3))
def weapons(t):
    u=UNIT[t]; return [WEAP[w] for w in (u['武器1'],u['武器2']) if w]
def base(att,dfn,d):
    # 射程に入る武器のうち基礎ダメージが最大のもの（エンジンの武器選択の近似）
    best=0
    for w in weapons(att):
        v=w['dmg'].get(dfn,'-')
        if v not in ('-','') and w['rmin']<=d<=w['rmax']: best=max(best,int(v))
    return best
def dmg(att,hp,dfn,dpos,d,counter=False):
    b=base(att,dfn,d)
    if b==0: return 0.0
    return min(100.0,(b*hp+(100 if counter else 105))/(100+defense(dpos))+5)
def is_indirect_unit(t): return any(w['rmax']>1 and w['rmin']>1 for w in weapons(t))
def reach(start,t,occ_enemy,occ_all):
    mt=UNIT[t]['移動タイプ']; mp=int(UNIT[t]['移動力'])
    zoc=set()
    for e in occ_enemy:
        zoc.update(nb(*e))
    best={start:0}; pq=[(0,start)]
    while pq:
        c,p=heapq.heappop(pq)
        if c>best[p]: continue
        if p!=start and p in zoc: continue
        for q in nb(*p):
            if q in occ_enemy: continue
            k=mcost(mt,q)
            if k>=99 or c+k>mp: continue
            if c+k<best.get(q,1e9): best[q]=c+k; heapq.heappush(pq,(c+k,q))
    return [p for p in best if p==start or p not in occ_all]
class Sim:
    def __init__(s,units,acting):
        s.u=units; s.acting=acting  # acting: P2 の動く部隊 id の集合
        s.dealt=0.0; s.lost=0.0; s.log=[]
        # 部隊ごとの削った量・削られた量（集計用。挙動は変えない）
        s.pd=collections.Counter(); s.pl=collections.Counter(); s.ev=[]
    def val(s,i,hp=None):
        u=s.u[i]; return int(UNIT[u['type']]['コスト'])*(u['hp'] if hp is None else hp)/100
    def alive(s,side): return [i for i,u in s.u.items() if u['side']==side and u['hp']>0 and not u.get('carried')]
    def phase(s,side,movers,hold=False):
        foe=2 if side==1 else 1
        done=set()
        for i in movers: s.u[i].pop('acted',None)
        while True:
            occ_enemy={s.u[i]['pos'] for i in s.alive(foe)}
            occ_all={s.u[i]['pos'] for i in s.u if s.u[i]['hp']>0 and not s.u[i].get('carried')}
            best=None
            for i in movers:
                if i in done or s.u[i]['hp']<=0 or s.u[i].get('fresh'): continue
                me=s.u[i]; start=me['pos']
                ind=is_indirect_unit(me['type'])
                tiles=[start] if ind else reach(start,me['type'],occ_enemy,occ_all)
                for p in tiles:
                    for j in s.alive(foe):
                        d=dist(p,s.u[j]['pos'])
                        if d>1 and p!=start: continue
                        a=dmg(me['type'],me['hp'],s.u[j]['type'],s.u[j]['pos'],d)
                        if a<=0: continue
                        a=min(a,s.u[j]['hp'])
                        c=0.0
                        if d==1:
                            c=min(me['hp'],dmg(s.u[j]['type'],s.u[j]['hp'],me['type'],p,1,True))
                        score=s.val(j,a)-s.val(i,c)
                        if best is None or score>best[0]: best=(score,i,p,j,a,c)
            if best is None or (best[0]<=0 and not ATTACK_ANY): break
            _,i,p,j,a,c=best
            va=s.val(j,a); vc=s.val(i,c)
            if side==2: s.pd[i]+=va; s.pl[i]+=vc
            else: s.pl[j]+=va
            # 攻撃ごとの記録（集計用）
            s.ev.append(dict(k=getattr(s,'k',None),side=side,i=i,j=j,ti=s.u[i]['type'],tj=s.u[j]['type'],d=dist(p,s.u[j]['pos']),va=va,vc=vc,ipos=p,jpos=s.u[j]['pos'],ihp=s.u[i]['hp'],jhp=s.u[j]['hp']))
            s.u[i]['pos']=p; s.u[j]['hp']-=a; s.u[i]['hp']-=c; done.add(i); s.u[i]['acted']=True
            if side==2:
                if i in s.acting: s.dealt+=va
                if i in s.acting: s.lost+=vc
            else:
                if j in s.acting: s.lost+=va
            if s.u[i]['hp']<=0.5: s.u[i]['hp']=0
            if s.u[j]['hp']<=0.5: s.u[j]['hp']=0
        if hold: return
        # 攻撃しなかった部隊は、最も近い敵へ近づく（間接攻撃は射程の内側へ入りすぎない）
        occ_enemy={s.u[i]['pos'] for i in s.alive(foe)}
        for i in movers:
            if i in done or s.u[i]['hp']<=0 or s.u[i].get('fresh'): continue
            me=s.u[i]
            occ_all={s.u[k]['pos'] for k in s.u if s.u[k]['hp']>0 and not s.u[k].get('carried')}
            ind=is_indirect_unit(me['type'])
            rmin=min((w['rmin'] for w in weapons(me['type'])),default=1)
            def key(p):
                d=min((dist(p,e) for e in occ_enemy),default=0)
                return (d<rmin, d) if ind else (0,d)
            tiles=reach(me['pos'],me['type'],occ_enemy,occ_all)
            if tiles: me['pos']=min(tiles,key=key)
def run_decision(board,acting,prod_by_turn,T,slots):
    units={}
    for u in board['units']:
        if u['transporting_by'] is not None or u['x']>=9000: continue
        units[u['unit_id']]=dict(side=u['player_id'],type=u['unit_type'],pos=(u['x'],u['y']),hp=float(u['hp']))
    acting={i for i in acting if i in units}
    s=Sim(units,acting)
    nid=-1
    for k in range(4):
        s.phase(2,[i for i in acting])
        if k==3: break
        # P1 の手番 T+k+1: 生産 → 行動
        for u in s.u.values(): u.pop('fresh',None)
        occ={u['pos'] for u in s.u.values() if u['hp']>0}
        for (typ,site) in prod_by_turn.get(T+k+1,[]):
            free=[p for p in slots if p not in occ]
            if not free: continue
            p=site if site in free else min(free,key=lambda q:dist(q,site))
            s.u[nid]=dict(side=1,type=typ,pos=p,hp=100.0,fresh=True); occ.add(p); nid-=1
        s.phase(1,s.alive(1),hold=True)
    left={i:u for i,u in s.u.items() if u['side']==1 and u['hp']>0}
    return s.dealt,s.lost,left,s.u
def load(run,s):
    log=f'{run}/s{s}/seed0.log'
    boards={}; prod=collections.defaultdict(list)
    for l in open(log):
        if l.startswith('BOARD T'):
            m=re.match(r'BOARD T(\d+) P(\d) (.*)',l)
            if m.group(2)=='2': boards[int(m.group(1))]=json.loads(m.group(3))
        m=re.match(r'FORCED-PURCHASE T(\d+) P1 (\w+) site=\S+ -> \((\d+),(\d+)\)',l)
        if m: prod[int(m.group(1))].append((EN_TO_JA.get(m.group(2),m.group(2)),(int(m.group(3)),int(m.group(4)))))
    return boards,prod
