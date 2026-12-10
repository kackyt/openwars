# 人間ログ（map_20）の購入を、branch_sim の BRANCH_FORCED_PURCHASES の形に書き出す。
# 出力: .tmp/art20/forced_purchases.json（各要素 {"turn","player","unit_type"(英語名),"x","y"}）
# 人間ログの置き場所は scripts/artillery_destination/branch_other_units.py の HUMAN_JSONL。
# リポジトリ直下から実行する。
import json,os,sys,collections
sys.path.insert(0,os.path.join(os.path.dirname(os.path.abspath(__file__)),'..','artillery_destination'))
from branch_other_units import human_events
ev=human_events()
# 生産のイベントだけを、手番・プレイヤー・兵種・位置で並べる
out=[{'turn':e['turn'],'player':e['player'],'unit_type':e['unit_type'],'x':e['x'],'y':e['y']} for e in ev if e['event']=='UnitProduced']
os.makedirs('.tmp/art20',exist_ok=True)
json.dump(out,open('.tmp/art20/forced_purchases.json','w'))
print(len(out),'件',dict(collections.Counter(o['player'] for o in out)))
