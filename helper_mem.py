import sys,os,json,time,threading,subprocess,ctypes
from ctypes import wintypes as w
class M(ctypes.Structure): _fields_=[("cb",w.DWORD),("pf",w.DWORD)]+[(n,ctypes.c_size_t) for n in ("peakws","ws","a","b","c","d","page","peakpage")]
def mem(h):
    m=M(); m.cb=ctypes.sizeof(m); ctypes.windll.psapi.GetProcessMemoryInfo(w.HANDLE(h),ctypes.byref(m),m.cb); return m.page,m.peakpage
exe,d=sys.argv[1:3]; CAP=2500<<20; LIM=20
for f in sys.argv[3:]:
    ask={"pdf":'"Pdf"',"ocx":'"Docx"',"lsx":'{"Xlsx":{"sheet":null}}'}[f[-3:]]
    data=open(os.path.join(d,f),"rb").read(); t=time.time()
    p=subprocess.Popen([exe,"--read-document"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL)
    out=[b""]
    def feed():
        try: p.stdin.write(ask.encode()+b"\n"+data); p.stdin.close()
        except OSError: pass
    def rd(): out[0]=p.stdout.read(200<<20)
    ts=[threading.Thread(target=x,daemon=True) for x in (feed,rd)]; [x.start() for x in ts]
    end="ended"
    while p.poll() is None:
        if mem(int(p._handle))[0]>CAP: end="CUT AT 2.5 GB"; p.kill(); break
        if time.time()-t>LIM: end="CUT AT 20 s"; p.kill(); break
        time.sleep(.01)
    p.wait(); ts[1].join(5); pk=mem(int(p._handle))[1]
    print(f"{f:15} {time.time()-t:5.1f}s peak {pk>>20:5} MB  {end} code {p.returncode & 0xffffffff:#x} answer {len(out[0])} B {out[0][:60]!r}",flush=True)
