import json,re,urllib.request,sys
s=open(sys.argv[1],encoding="utf8").read(); P=re.findall(r'\[\[package\]\]\nname = "([^"]+)"\nversion = "([^"]+)"\nsource',s)
def post(u,b): return json.load(urllib.request.urlopen(urllib.request.Request(u,json.dumps(b).encode(),{"Content-Type":"application/json"}),timeout=60))
hit=0
for i in range(0,len(P),500):
    for (n,v),r in zip(P[i:i+500],post("https://api.osv.dev/v1/querybatch",{"queries":[{"package":{"ecosystem":"crates.io","name":n},"version":v} for n,v in P[i:i+500]]})["results"]):
        for x in r.get("vulns",[]):
            d=json.load(urllib.request.urlopen("https://api.osv.dev/v1/vulns/"+x["id"],timeout=60)); hit+=1
            fx=[e["fixed"] for a in d.get("affected",[]) for g in a.get("ranges",[]) for e in g["events"] if "fixed" in e]; print(n,v,x["id"],d.get("summary","")[:90],"| fixed:",sorted(set(fx)),"|",(d.get("affected",[{}])[0].get("database_specific") or {}).get("informational"))
print(len(P),"crates checked,",hit,"advisories")
