import json,statistics as st,sys
label=sys.argv[1] if len(sys.argv)>1 else 'sk'
d=sys.argv[2] if len(sys.argv)>2 else 'sk'
for t in range(14,8,-1):
  off=[json.loads(open(f'seeds/t{t}-s{s}-m0.txt',encoding='utf8').read()[6:]) for s in range(1,13)]
  sk=[json.loads(open(f'{d}/t{t}-s{s}-{label}.txt',encoding='utf8').read()[6:]) for s in range(1,13)]
  hu=[json.loads(open(f'human-replay/t{t}-s{s}.json',encoding='utf8').read()) for s in range(1,13)]
  f=lambda r:st.mean(x['enemies_after'] for x in r)
  ms=lambda r:st.median(x['thinking_ms'] for x in r)
  print(f"T{t}: human {f(hu):.2f} OFF {f(off):.2f} NEW {f(sk):.2f} | NEW per seed {[x['enemies_after'] for x in sk]} | ms OFF {ms(off):.1f} NEW {ms(sk):.1f}")
