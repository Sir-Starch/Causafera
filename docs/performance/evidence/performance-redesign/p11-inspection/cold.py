import subprocess, time, math, sys, json, re
B='./target/release/causafera'
def timed(args):
    t=time.perf_counter()
    out=subprocess.run([B,'history',*args],capture_output=True,text=True)
    ms=(time.perf_counter()-t)*1000
    assert out.returncode==0,(args,out.stderr)
    return ms,out.stdout
def p95(v):
    v=sorted(v); return v[math.ceil(.95*len(v))-1]
for age,ticks in ((100,[63]),(1000,[63,575,959]),(10000,[63,9983])):
    path=f'target/zz-age/age-{age}'
    for kind in ('tick','evidence'):
        v=[timed([kind,'--path',path,'--tick',str(t)])[0] for t in ticks for _ in range(10)]
        print(json.dumps({'age':age,'query':kind,'ticks':ticks,'samples':len(v),'median_ms':round(sorted(v)[len(v)//2]),'p95_ms':round(p95(v))}))
    first=timed(['tick','--path',path,'--tick',str(ticks[-1]),'--limit','1'])[1]
    event=re.search(r'event=([0-9.]+)',first).group(1)
    v=[]
    for _ in range(10):
        ms,out=timed(['ancestry','--path',path,'--event',event]); v.append(ms)
    print(json.dumps({'age':age,'query':'ancestry','samples':10,'median_ms':round(sorted(v)[5]),'p95_ms':round(p95(v)),'last_line':out.strip().splitlines()[-1][:120]}))
