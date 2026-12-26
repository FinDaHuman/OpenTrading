# Builds the terminal screens of the redesign as .dc.html artboards on a strict character grid.
import html,json,re,datetime
C=dict(t="#E6ECF3",d="#A9B6C6",f="#8898AC",u="#8AB4FF",g="#3DD68C",r="#FF7373",y="#F2C94C",p="#D596FF",c="#4AD9E4",k="#0B0F14")
BG,PANEL,RAISE,LINE="#0B0F14","#131A23","#1C2632","#2C3949"
RH=20
def seg(s):
    out=[];n=0
    for m in re.finditer(r"\{([a-z]+):((?:[^{}])*)\}|([^{}]+)",s):
        k,tx,pl=m.groups(); tx=tx if k else pl; n+=len(tx)
        if not k: out.append(html.escape(tx)); continue
        st="".join(f"color:{C[x]};" if x in C else {"b":"font-weight:700;","s":f"background:{RAISE};"}.get(x,"") for x in k)
        out.append(f'<span style="{st}">{html.escape(tx)}</span>')
    return "".join(out),n
class T:
    def __init__(s,cols,rows): s.cols,s.rows,s.o,s.n=cols,rows,[],0
    def row(s,l="",r="",bg=None,pad=2):
        a,n=seg(l); b,m=seg(r); gap=s.cols-2*pad-n-m
        assert gap>=0,(s.cols,n,m,l,r)
        s.o.append(f'<div style="height:{RH}px;white-space:pre;{f"background:{bg};" if bg else ""}">{" "*pad}{a}{" "*gap}{b}</div>'); s.n+=1
    def raw(s,h,rows,bg=None): s.o.append(f'<div style="height:{rows*RH}px;{f"background:{bg};" if bg else ""}">{h}</div>'); s.n+=rows
    def fill(s,to):
        while s.n<to: s.row()
    def done(s,title,name):
        assert s.n==s.rows,(name,s.n,s.rows)
        w=round(s.cols*8.204)+48; h=s.rows*RH+40
        doc=f'''<!doctype html>
<html lang="vi">
<head>
<meta charset="utf-8">
<title>{title}</title>
<script src="./support.js"></script>
</head>
<body>
<x-dc>
<helmet>
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Cascadia+Mono:wght@400;700&amp;display=swap">
<style>body{{margin:0}}a{{color:#8AB4FF}}a:hover{{color:#B7D0FF}}</style>
</helmet>
<div style="width:{w}px;height:{h}px;box-sizing:border-box;padding:20px 24px;background:{BG};color:{C['t']};font:400 14px/{RH}px 'Cascadia Mono',Consolas,monospace;overflow:hidden">
{chr(10).join(s.o)}
</div>
</x-dc>
<script type="text/x-dc" data-dc-script data-props='{{"$preview":{{"width":{w},"height":{h}}}}}'>
class Component extends DCLogic {{ renderVals() {{ return {{}}; }} }}
</script>
</body>
</html>
'''
        open(f"project/{name}.dc.html","w",encoding="utf8",newline="\n").write(doc); SIZE[name]=(w,h,title)
SIZE={}
def head(t,title,right="{f:HOSE nghỉ · mở lại thứ Hai}"): t.row("{b:OpenTrading}"+(f"  {{d:{title}}}" if title else ""),right)
def foot(t,ph,mode="Chỉ đọc",ctx="2%",hint="{f:?} {f:phím tắt}",right=None):
    t.row(bg=PANEL); t.row("{bu:›} "+ph,bg=PANEL); t.row(bg=PANEL)
    t.row("{u:"+mode+"} {f:shift+tab}   {d:DeepSeek V4.1 Flash}   {f:bộ nhớ "+ctx+"}",right or hint)
v=json.load(open("ohlc.json",encoding="utf8"))["output"]["value"]
bars=json.loads(v[v.index("{"):v.rindex("}")+1])["data"]["bars"]
vn=lambda x,n=2:f"{x:,.{n}f}".replace(",","_").replace(".",",").replace("_",".")
def chart(cols,rows=11,vol=2):
    cw=8.204; W=cols*cw; H=rows*RH; ph=(rows-vol-1)*RH; L=7*cw; R=W-9*cw
    lo,hi=min(b["low"] for b in bars),max(b["high"] for b in bars); y=lambda p:round(8+(hi-p)/(hi-lo)*(ph-16),1)
    st=(R-L)/len(bars); vm=max(b["volume"] for b in bars); o=[]
    for p in (44,46,48): o.append(f'<line x1="{L:.0f}" x2="{R:.0f}" y1="{y(p)}" y2="{y(p)}" stroke="{LINE}"/><text x="{L-10:.0f}" y="{y(p)+5}" text-anchor="end" fill="{C["f"]}">{p},00</text>')
    for i,b in enumerate(bars):
        x=L+st*(i+.5); up=b["close"]>=b["open"]; c=C["g"] if up else C["r"]; a,z=sorted((y(b["open"]),y(b["close"])))
        o.append(f'<line x1="{x:.1f}" x2="{x:.1f}" y1="{y(b["high"])}" y2="{y(b["low"])}" stroke="{c}" stroke-width="1.5"/><rect x="{x-cw*.75:.1f}" y="{a}" width="{cw*1.5:.1f}" height="{max(2,z-a):.1f}" fill="{c}"/>')
        h=b["volume"]/vm*(vol*RH-4); o.append(f'<rect x="{x-cw*.75:.1f}" y="{ph+vol*RH-h:.1f}" width="{cw*1.5:.1f}" height="{h:.1f}" fill="{c}" opacity=".45"/>')
    last=bars[-1]; yy=y(last["close"]); o.append(f'<line x1="{L:.0f}" x2="{R:.0f}" y1="{yy}" y2="{yy}" stroke="{C["y"]}" stroke-dasharray="3 5" opacity=".7"/><rect x="{R+4:.0f}" y="{yy-10}" width="{cw*7:.0f}" height="20" fill="{C["g"]}"/><text x="{R+4+cw*3.5:.0f}" y="{yy+5}" text-anchor="middle" fill="{C["k"]}" font-weight="700">47,10</text>')
    lowi=min(range(len(bars)),key=lambda i:bars[i]["low"]); o.append(f'<text x="{L+st*(lowi+1.4):.0f}" y="{y(bars[lowi]["low"])+4}" fill="{C["d"]}">đáy {vn(bars[lowi]["low"])}</text>')
    for i in (0,10,20,29):
        d=datetime.date.fromisoformat(bars[i]["time"][:10]); o.append(f'<text x="{L+st*(i+.5):.0f}" y="{H-5}" text-anchor="middle" fill="{C["f"]}">{d:%d/%m}</text>')
    o.append(f'<text x="{L-10:.0f}" y="{ph+vol*RH-8}" text-anchor="end" fill="{C["f"]}">KL</text>')
    return f'<svg role="img" aria-label="Nến ngày FPT 30 phiên, giá cuối 47,10 nghìn đồng" width="{W:.0f}" height="{H}" viewBox="0 0 {W:.0f} {H}" style="display:block;font:14px \'Cascadia Mono\',Consolas,monospace">{"".join(o)}</svg>'
def answer(t,cols,rail=None):
    t.row(bg=RAISE); t.row("Vẽ biểu đồ nến giá FPT 30 phiên gần nhất, nhận xét 2 câu.",bg=RAISE); t.row(bg=RAISE); t.row()
    t.row("{f:▸ Đã lấy 30 phiên giá và tính 3 chỉ số}","{f:11 giây · ctrl+o xem 6 bước}"); t.row()
    t.row("{b:FPT đi ngang quanh 47 nghìn đồng gần một tháng, sau khi hồi 9,38% từ đáy 23/11.}"); t.row()
    t.row("{b:FPT}  {bg:47,10}  {g:▲ +1,60  +3,52%}","{f:nghìn đồng · nến ngày · 13/11–25/12}",bg=PANEL)
    t.raw(f'<div style="padding-left:16px">{chart(cols-4)}</div>',11,bg=PANEL); t.row()
    t.row("So với 13/11, giá giảm {r:3,82%}. Khối lượng teo dần: trung bình 11,52 triệu cp mỗi phiên, từ 11/12 chỉ còn 6–8 triệu.")
    t.row("Phiên 25/12 bật lên với 8,43 triệu cp, chưa đủ xác nhận xu hướng tăng. {u:[1]}"); t.row()
    t.row("{f:Nguồn}  {u:[1]} {d:vnstock, dữ liệu đến 25/12/2026}")
# 1 answer
t=T(120,34); head(t,"Biểu đồ nến FPT 30 phiên"); t.row(); answer(t,120); t.fill(30); foot(t,"{f:Hỏi tiếp, hoặc gõ / để xem lệnh}"); t.done("Câu trả lời có biểu đồ","Main")
exec(open("screens.py",encoding="utf8").read()) if __import__("os").path.exists("screens.py") else None
x=y=0; B={}; order=[]
rows=[["Main","Start"],["Working","Approval"],["Desk","Settings"],["Wide"],["Rules"]]
for r in rows:
    x=0;hh=0
    for n in r:
        if n not in SIZE: continue
        w,h,ti=SIZE[n]; B[f"{n}.dc.html"]={"x":x,"y":y,"w":w,"h":h,"title":ti}; order.append(f"{n}.dc.html"); x+=w+80; hh=max(hh,h)
    if hh: y+=hh+120
json.dump({"v":3,"createdOnFiles":{"v":1,"at":"2026-12-26T18:20:00Z"},"title":"OpenTrading terminal redesign","launch":{"view":"canvas"},"pages":[],"boards":B,"order":order,"notes":{},"designSystems":[]},open("project/canvas.json","w",encoding="utf8"),ensure_ascii=False,indent=1)
print(SIZE)
def L(h):
    v=[int(h[i:i+2],16)/255 for i in(1,3,5)]; v=[q/12.92 if q<=.04045 else((q+.055)/1.055)**2.4 for q in v]; return .2126*v[0]+.7152*v[1]+.0722*v[2]
print({k:round((L(C[k])+.05)/(L(RAISE)+.05),1) for k in C})
