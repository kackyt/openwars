# 西の戦況の推移: P2 が持つ西の拠点数(x<=11,y>=6 の P1 初期拠点 7,9/7,10/8,7/8,8/9,6/11,7)、西の両軍戦力、P1中央の戦力
import json,sys,collections
cost={}
for h in json.load(open('.tmp/art20/rp2_def/s1/seed0.json'))['results'][0]['strategic_history']:
    for u in h['units']: cost[u['unit_type']]=u['cost']
WEST={(7,9),(7,10),(8,7),(8,8),(9,6),(11,7)}
def zone(u):
    x,y=u['x'],u['y']
    if x>=9000: return '輸送'
    if x<=10: return '西'
    if y<=9 and x<=17: return '中央'
    if x>=18 and y<=11: return '北東'
    return '自陣'
def rows(path):
    H=sorted(json.load(open(path))['results'][0]['strategic_history'],key=lambda h:h['turn'])
    out={}
    for h in H:
        own=sum(1 for p in h['properties'] if (p['x'],p['y']) in WEST and p['owner']==2)
        v=collections.Counter(); e=collections.Counter()
        for u in h['units']:
            val=cost.get(u['unit_type'],0)*u['hp']//100
            (v if u['player_id']==2 else e)[zone(u)]+=val
        out[h['turn']]=(own,v['西']//1000,e['西']//1000,v['中央']//1000,e['中央']//1000,e['北東']//1000,v['自陣']//1000)
    return out
if __name__=='__main__':
    r=rows(sys.argv[1])
    print('手番 西拠点(P2) 西P2 西P1 中央P2 中央P1 北東P1 自陣P2')
    for t,x in r.items(): print(f'T{t:2d}',x)
