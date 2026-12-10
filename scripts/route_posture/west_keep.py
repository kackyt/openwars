# 切替後も西の攻勢を保っているか: 西(x<=10)にいた P2 の部隊が次の手番にどこへいたか（価値k）。
# 西→中央は攻め込み、西→自陣/北東は引き揚げ・転用とみなす。正解の切替手番以降を集計。
import json,sys,collections,os
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
from west_state import zone,load_costs,rows
def keep(path,start):
    H=sorted(json.load(open(path))['results'][0]['strategic_history'],key=lambda h:h['turn'])
    cost=load_costs(H)
    prev={}; c=collections.Counter()
    for h in H:
        cur={u['unit_id']:u for u in h['units'] if u['player_id']==2}
        if start is not None and h['turn']>start:
            for i,u in prev.items():
                if zone(u)!='西': continue
                w=cur.get(i); val=cost.get(u['unit_type'],0)*u['hp']//100
                c['撃破' if w is None else zone(w)]+=val
        prev=cur
    return c
if __name__=='__main__':
    path=sys.argv[1]; start=int(sys.argv[2])
    c=keep(path,start); tot=sum(c.values())
    print({k:f'{v//1000}k({100*v//max(1,tot)}%)' for k,v in c.items()})
