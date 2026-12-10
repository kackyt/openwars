# 既にいる西の部隊（生産なし）の8手番の見積もりを、P1 の生産の見込み方2通り（top / repeat6）で流し、
# 攻撃ごとの記録を保存する。prod_split2.py の sim をそのまま使う。
import json,sys,os,collections
sys.path.insert(0,os.path.dirname(os.path.abspath(__file__)))
import layered as L
import prod_split2 as S
def job(args):
    s,T,units,board,nboard,package,fronts,later,hist=args
    cap=(11,4)
    slots=[(q['x'],q['y']) for q in board['properties'] if q['owner']==1 and q['terrain'] in ('Capital','City','Factory') and L.dist((q['x'],q['y']),cap)<=3]
    r=1
    acting={i for sd,i,rr,rs in units if sd=='O' and rr==r and not rs}
    if not acting: return None
    goals={i for sd,i,rr,rs in units if sd=='E' and rr==r and not rs} or {i for sd,i,rr,rs in units if sd=='E' and rr==r}
    fr=fronts[r] if r<len(fronts) else []
    out={}
    for mode in ('top','repeat6'):
        S.P1PROD=mode
        sm,_=S.sim(board,acting,goals,[],slots,fr,hist)
        # 自軍（acting）が攻撃した記録、自軍が攻撃された記録だけ残す。手番はイベントの順から推定できないので、
        # 生き残り数とあわせて、P1 の部隊数の推移も保存する。
        ev=[e for e in sm.ev if (e['side']==2 and e['i'] in acting) or (e['side']==1 and e['j'] in acting)]
        out[mode]=dict(ev=ev,p1n=sum(1 for u in sm.u.values() if u['side']==1),p1alive=len(sm.alive(1)))
    return s,T,sorted(acting),out
if __name__=='__main__':
    from multiprocessing import Pool
    jobs=S.build()
    with Pool(4) as p: res=[x for x in p.map(job,jobs,chunksize=1) if x]
    json.dump(res,open('.tmp/route_posture/dealt_why.json','w'),default=list)
    print(len(res),'件')
