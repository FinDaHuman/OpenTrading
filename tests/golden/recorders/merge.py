# Merge recorded calls into one file per module; drop functions that gave two results for the same arguments.
import json,glob,os,sys,collections
src,out=sys.argv[1:3]
by=collections.defaultdict(dict); bad=collections.Counter()
for f in glob.glob(src+'/*/*.jsonl'):
    for line in open(f):
        try: r=json.loads(line)
        except ValueError: continue
        a=json.dumps(r['args'],ensure_ascii=False); res={k:r[k] for k in('result','throws') if k in r}
        old=by[r['fn']].get(a)
        if old is not None and old!=res: bad[r['fn']]+=1
        by[r['fn']][a]=res
import re
host=re.compile(r'/tmp/|/root/|scratchpad')
os.makedirs(out,exist_ok=True); mods=collections.defaultdict(dict); hostdep=0; lone=collections.Counter()
sur=re.compile('[\ud800-\udfff]')
for fn,cases in by.items():
    if bad[fn]: continue
    keep=[]
    for a,res in cases.items():
        if host.search(a) or host.search(json.dumps(res,ensure_ascii=False)): hostdep+=1; continue
        if sur.search(a) or sur.search(json.dumps(res,ensure_ascii=False)): lone[fn]+=1; continue
        keep.append((len(a),a,res))
    keep.sort(key=lambda x:(x[0],x[1])); size=0; sel=[]
    step=max(1,len(keep)//120)
    for n,a,res in keep[::step]:
        size+=n+len(json.dumps(res))
        if size>120_000: break
        sel.append({'args':json.loads(a),**res})
    if sel: mods[fn.rsplit('.',1)[0]][fn.rsplit('.',1)[1]]=sel
tot=0
for m,fs in mods.items():
    p=os.path.join(out,m.replace('/','__')+'.json')
    with open(p,'w') as fh:
        fh.write('{\n'+',\n'.join(json.dumps(k)+': [\n'+',\n'.join(json.dumps(c,ensure_ascii=False,separators=(',',':')) for c in v)+'\n]' for k,v in sorted(fs.items()))+'\n}\n')
    tot+=sum(map(len,fs.values()))
print('modules',len(mods),'functions',sum(map(len,mods.values())),'cases',tot,'| nondeterministic',len(bad),'host-specific cases dropped',hostdep)
print('nondeterministic:',', '.join(sorted(bad))[:1500])
print('lone-surrogate cases dropped:',dict(lone))
