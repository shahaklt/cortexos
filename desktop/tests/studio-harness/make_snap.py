import json, time, random
random.seed(4)
now=int(time.time())
models=["claude-sonnet","claude-opus","codex","local-qwen2.5-coder"]
regions=["planning","coding","research","review","testing","memory"]
lanes=[]
for run in (11,12,13):
    base=now-3600*(20-run)
    for i,(aid,reg) in enumerate([("plan","planning"),("a","coding"),("b","coding"),("c","research"),("test","testing"),("review","review")]):
        st=base+i*400+random.randint(0,200); ms=random.randint(20,300)*1000
        lanes.append({"run":run,"agent":aid,"role":"worker","model":random.choice(models),"level":random.randint(1,4),"task":f"{reg} job {aid}","tokens":random.randint(500,40000),"start":st,"end":st+ms//1000,"status":"ok" if random.random()>.12 else "failed","cached":random.random()<.15,"region":reg})
calls=[]; 
for i,l in enumerate([x for x in lanes if x['run']==13]):
    calls.append({"id":l["agent"],"role":"worker","model":l["model"],"level":l["level"],"task":l["task"],"tokens":l["tokens"],"ms":(l["end"]-l["start"])*1000,"status":l["status"],"at":l["end"],"region":l["region"]})
deps={"a":["plan"],"b":["plan"],"c":[],"test":["a","b"],"review":["test","c"],"plan":[]}
files={"a":["src/x.rs","src/y.rs"],"b":["src/y.rs"],"c":[],"test":[],"review":[],"plan":[]}
spend=[]
for d in range(14):
    day=time.strftime("%Y-%m-%d",time.localtime(now-86400*(13-d)))
    for m in models[:3]:
        spend.append({"day":day,"model":m,"cost":round(random.random()*(2.5 if m=="claude-opus" else 1.1),3),"baseline":1,"tokens":random.randint(1000,200000),"calls":random.randint(1,30)})
stars=[{"id":i,"name":n,"entries":e,"last":now-86400*dl,"unfinished":u,"dim":dl>14} for i,(n,e,dl,u) in enumerate([("cortexos",220,0,0),("mochi",90,2,30),("cobalt-landing",40,9,45),("inkwell",25,20,52),("jshs-slides",60,4,0),("velo",75,1,0),("ragdoll",18,30,38),("shahaklt-projects",12,6,0)])]
links=[{"a":0,"b":1,"days":6},{"a":0,"b":5,"days":9},{"a":1,"b":2,"days":4},{"a":4,"b":0,"days":3}]
garden=[{"name":n,"description":"Use when "+n,"auto":n.startswith("auto-"),"versions":v,"uses":u,"last_used":now-86400*d if u else 0,"age_days":a} for n,v,u,d,a in [("security-review",4,18,1,90),("graphify",3,9,3,60),("auto-bump-dependency-fix",1,0,0,2),("essay-panel",2,5,40,120),("reel-writer",2,12,2,45),("auto-release-notes",1,3,6,9)]]
approvals=[{"id":3,"run":13,"kind":"protected_files","title":"⚠ edited protected files: Cargo.lock","detail":"⚠ edited protected files: Cargo.lock (undo with `git checkout -- <file>`)","files":["Cargo.lock"],"at":now-300},{"id":4,"run":13,"kind":"disagreement","title":"A second model disagrees","detail":"codex): The migration drops the index before the backfill finishes; run it after.","files":[],"at":now-900},{"id":5,"run":12,"kind":"tests_failing","title":"✗ tests still failing:","detail":"test parser::tests::roundtrip ... FAILED","files":[],"at":now-4000}]
snap={"now":now,"days":14,"regions":regions,"running":[{"client":"cortex-cli/run13","id":"a","task":"refactor the parser","region":"coding","at":now-30},{"client":"cortex-cli/run13","id":"c","task":"research router designs","region":"research","at":now-20},{"client":"cortex-cli/run13","id":"test","task":"fix the failing tests","region":"testing","at":now-5}],
"recent_calls":[],"lanes":lanes,"runs":[{"id":13,"task":"refactor the parser and add tests","status":"ok","start":now-3000,"end":now-1000,"level":3,"project":"cortexos"},{"id":12,"task":"bump dependencies","status":"ok","start":now-9000,"end":now-8000,"level":2,"project":"cortexos"}],
"graph":{"run":13,"calls":calls,"deps":deps,"files":files,"replay_steps":41},"spend":spend,
"forecast":{"spent_day":3.4,"per_hour":0.55,"remaining":1.6,"empty_at":now+3*3600,"budget":5},
"constellation":{"stars":stars,"links":links},"garden":garden,"approvals":approvals,
"night":{"enabled":True,"recent":[],"report":"","tasks":[{"n":1,"project":"mochi","branch":"night/12-09-mochi","ok":True,"status":"pending","stat":"4 files changed, 120 insertions"},{"n":2,"project":"inkwell","branch":"night/12-09-inkwell","ok":False,"status":"pending","stat":"no changes"}]},
"heat":{"planning":12,"coding":88,"research":40,"review":9,"testing":22,"memory":30},
"cloud":{"configured":True,"bucket":"cortex","last_sync":now-240,"writes_month":4210,"reads_month":15800,"storage_bytes":210000000,"storage_cap":8589934592,"cache_bytes":0,"cache_cap":2147483648,"pinned":0,"peers":[]},
"focus":{"kind":"cloudy","switches_per_hour":5.3,"moments":30}}
# make some lanes land in "night" hours too
json.dump(snap,open("qtest/snap.json","w"))
