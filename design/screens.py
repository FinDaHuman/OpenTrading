def wave(cols):
    import math
    W=cols*8.204; p=" ".join(f"{'M' if i==0 else 'L'}{i*W/60:.0f},{34+18*math.sin(i*.21)+7*math.sin(i*.53+1):.1f}" for i in range(61))
    return f'<svg aria-hidden="true" width="{W:.0f}" height="80" viewBox="0 0 {W:.0f} 80" style="display:block"><path d="{p}" fill="none" stroke="{C["u"]}" stroke-width="2" stroke-dasharray="2 5" opacity=".55"/></svg>'
# 2 start
t=T(120,34); t.row("","{f:HOSE nghỉ · mở lại thứ Hai}"); t.raw(wave(120),4); t.row()
I=" "*20
t.row(I+"{b:OpenTrading}  {f:0.8.0}"); t.row(I+"{d:Phân tích chứng khoán Việt Nam cùng AI. Không phải tư vấn đầu tư.}"); t.row(); t.row()
t.row(I+"{f:Tiếp tục}")
for i,(a,b) in enumerate((("Biểu đồ nến FPT 30 phiên","hôm nay 00:34 · 3 lượt"),("Tranh biện mua HPG lúc này","hôm nay 00:48 · 2 lượt"),("So sánh P/E, P/B của VCB và BID","hôm qua 23:38 · 1 lượt"))):
    s=(" {bu:›} {b:"+a+"}" if i==0 else "   "+a); n=seg(s)[1]
    g=" "*(76-n-len(b)-1)
    t.o.append(f'<div style="height:{RH}px;white-space:pre">{" "*21}<span style="{f"background:{RAISE}" if i==0 else ""}">{seg(s+g+"{f:"+b+"} ")[0]}</span></div>'); t.n+=1
t.row(I+"   {u:Xem cả 114 phiên}"); t.row()
t.row(I+"{f:Hỏi thử}")
for q in ("Phân tích cơ bản HPG, nêu 3 rủi ro lớn nhất","Lọc cổ phiếu ngân hàng P/B dưới 1, ROE trên 15%","Hôm nay khối ngoại mua bán gì?"): t.row(I+"   {d:"+q+"}")
t.row(); t.row(I+"{y:Chưa có nguồn dữ liệu.} {d:Giá và báo cáo tài chính sẽ thiếu.}  {u:Kết nối bằng /mcp}")
t.fill(29); t.row(I+"{f:↑↓ chọn · enter mở · gõ để hỏi câu mới}"); foot(t,"{f:Hỏi về một mã, một ngành, hoặc gõ / để xem lệnh}",ctx="trống"); t.done("Màn hình mở, người đã dùng","Start")
# 3 working
t=T(120,34); head(t,"So sánh VCB và BID"); t.row()
t.row(bg=RAISE); t.row("So sánh P/E, P/B của VCB và BID, dùng 2 subagent.",bg=RAISE); t.row(bg=RAISE); t.row()
t.row("{b:Đang làm}  {d:bước 3 trong khoảng 5}","{f:18 giây · esc dừng}"); t.row()
t.row("{g:✓} {d:Tìm công cụ phù hợp}","{f:0,1 giây}"); t.row("{g:✓} {d:Subagent VCB: P/E 8,81 · P/B 1,45}","{f:12 giây · 4 request}")
t.row("{u:•} {b:Subagent BID}  {d:đang đọc chỉ số tài chính}","{f:14 giây · 3 request}"); t.row("    {f:Lấy từ Vietstock: tổng quan cổ phiếu BID}"); t.row("{f:○ Tính chênh lệch}"); t.row("{f:○ Viết câu trả lời}"); t.row(); t.row()
t.row("{f:Khi xong, cả khối này gập còn một dòng:}"); t.row(); t.row("{f:▸ Đã dùng 2 subagent, lấy 6 chỉ số, tính 2 phép}","{f:37 giây · ctrl+o xem 8 bước}")
t.fill(27); t.row("{f:Câu tiếp theo, tự gửi khi xong}","{f:↑ sửa · del bỏ}",bg=PANEL); t.row("Thêm CTG vào bảng",bg=PANEL); t.row()
foot(t,"{f:Gõ câu tiếp theo để xếp hàng}",hint="{f:esc dừng}"); t.done("Đang làm việc","Working")
# 4 approval
t=T(120,34); head(t,"Biểu đồ nến FPT 30 phiên"); t.row(); t.row(bg=RAISE); t.row("Ghi nhận xét đó vào file fpt.md",bg=RAISE); t.row(bg=RAISE); t.row()
t.row("{f:▸ Đã soạn nội dung và kiểm tra file chưa tồn tại}","{f:4 giây · ctrl+o xem 3 bước}"); t.fill(12)
t.row(bg=PANEL); t.row("{by:Tạo file fpt.md?}","{f:5 dòng mới · trong thư mục đang làm}",bg=PANEL); t.row("{f:~\\Dau-tu\\fpt.md}",bg=PANEL); t.row(bg=PANEL)
for i,l in enumerate(("# FPT: nhận xét 30 phiên gần nhất","","Nguồn: vnstock, dữ liệu đến 25/12/2026 (nến ngày 13/11–25/12, nghìn đồng).","","FPT giảm từ 48,97 (13/11) xuống 47,10 (25/12), tức −3,82%, sau khi chạm đáy 43,06","ngày 23/11 rồi hồi lại 9,38%.")): t.row((f"{{f:{i+1 if i<5 else ' ':>3}}}  " if i<5 else "     ")+"{g:"+("+ " if i<5 else "  ")+l+"}",bg=PANEL)
t.row(bg=PANEL); t.row(" {sbt: Y  Tạo file } {f:enter}   {d:A  Tạo, và cho sửa file cả phiên này}   {d:N  Không}   {d:S  Không, và nói lý do}",bg=PANEL); t.row(bg=PANEL)
t.row(); t.row("{f:Chưa có gì được ghi. Không trả lời thì file không được tạo.}"); t.fill(30)
foot(t,"{f:Trả lời câu hỏi ở trên trước}",hint="{f:esc = không}"); t.done("Xin phép ghi file","Approval")
# 5 desk
t=T(120,34); head(t,"Tranh biện mua HPG lúc này"); t.row(); t.row(bg=RAISE); t.row("{u:ultradesk} tranh biện: có nên mua HPG lúc này không?",bg=RAISE); t.row(bg=RAISE); t.row()
t.row(bg=PANEL); t.row("{b:Tranh biện HPG}  {d:cỡ nhỏ, 6 agent}","{d:1 phút 38 giây · 16 request · 386 nghìn token}",bg=PANEL); t.row(bg=PANEL)
t.row("{b:Phân tích}  {g:xong 3/3}"+" "*17+"{b:Tranh luận}  {u:1/2}"+" "*21+"{f:Trọng tài}  {f:chờ}",bg=PANEL)
w=8.204
t.raw(f'<svg aria-hidden="true" width="{120*w:.0f}" height="20" style="display:block"><rect x="{2*w:.0f}" y="6" width="{36*w:.0f}" height="8" fill="{C["g"]}"/><rect x="{40*w:.0f}" y="6" width="{36*w:.0f}" height="8" fill="{LINE}"/><rect x="{40*w:.0f}" y="6" width="{18*w:.0f}" height="8" fill="{C["u"]}"/><rect x="{78*w:.0f}" y="6" width="{36*w:.0f}" height="8" fill="{LINE}"/></svg>',1,PANEL)
t.row(bg=PANEL)
for a,b,c in (("{g:✓} Cơ bản","{d:Lợi nhuận hồi phục, biên gộp quý III 19,2%}","{f:6 request · 58 giây}"),("{g:✓} Định giá","{d:P/E 5,27 lần, P/B 1,04 lần}","{f:5 request · 19 giây}"),("{g:✓} Tin tức","{d:3 nhà môi giới có báo cáo, đều khuyến nghị mua}","{f:6 request · 1 phút 15}"),("{g:✓} Phe thận trọng","{d:Giá dưới cả ba đường trung bình 20, 50, 200 phiên}","{f:4 request · 44 giây}"),("{u:•} {b:Phe lạc quan}","{d:đang tính dư địa định giá}","{f:59 giây}"),("{f:○ Trọng tài}","{f:chờ hai phe}","")):
    n=seg(a)[1]; t.row(a+" "*(20-n)+b,c,bg=PANEL)
t.row(bg=PANEL); t.row("{f:enter xem từng agent · ctrl+p tạm dừng · ctrl+x dừng, giữ phần đã xong}",bg=PANEL); t.row(bg=PANEL); t.row()
t.row("Mình đang cho hai phe tranh biện về HPG. Bạn cứ hỏi việc khác, kết quả sẽ hiện ở đây khi xong."); t.fill(30)
foot(t,"{f:Hỏi tiếp trong lúc chờ}",hint="{u:Ultradesk 4/6} {f:· ↓ mở}"); t.done("Ultradesk đang chạy","Desk")
# 6 settings
t=T(120,34); head(t,"Biểu đồ nến FPT 30 phiên"); t.row(); t.row(bg=PANEL); t.row("{b:Cài đặt}","{f:gõ để lọc 21 mục}",bg=PANEL); t.row(bg=PANEL)
left=["{sb: Hiển thị          }","{d: Model và suy luận }","{d: Quyền             }","{d: Bộ nhớ hội thoại  }","{d: Subagent          }","{d: Tìm kiếm          }","{d: Thông báo         }"]
right=[("Các bước làm việc","Gập thành một dòng",1),("Suy luận của model","Gập",0),("Biểu tượng","Tự nhận: đầy đủ",0),("Độ rộng nội dung","Tối đa 120 cột",0),("Chuyển động","Chỉ ở màn hình mở",0),("Tốc độ lăn chuột","5 dòng",0),("Mẹo khi chờ","Bật",0)]
for i in range(7):
    a,b,sel=right[i]; s=("{bu:› }{b:"+a+"}" if sel else "  "+a); n=seg(s)[1]; t.row(left[i]+"    "+s+" "*(30-n)+("{bu:◂ "+b+" ▸}" if sel else "{d:"+b+"}"),bg=PANEL)
t.row(bg=PANEL); t.row(" "*23+"{d:Các bước làm việc}",bg=PANEL)
for l in ("Khi trả lời xong, mọi lần gọi công cụ gập thành một dòng tóm tắt.","ctrl+o mở lại bất cứ lúc nào. Lỗi và việc cần bạn duyệt luôn hiện đủ.","","Lựa chọn khác: từng bước một dòng · từng bước kèm kết quả"): t.row(" "*23+"{f:"+l+"}" if l else "",bg=PANEL)
t.row(bg=PANEL); t.row("{f:←→ đổi giá trị · tab đổi nhóm · esc đóng, đã lưu ngay}",bg=PANEL); t.row(bg=PANEL); t.fill(30)
foot(t,"{f:Hỏi tiếp, hoặc gõ / để xem lệnh}"); t.done("Cài đặt theo nhóm","Settings")
# 7 wide: chat + rail
t=T(120,34); t.row(); answer(t,120); t.fill(34); chat="\n".join(t.o)
r=T(44,34); r.row()
def sec(x): r.row(bg=PANEL); r.row("{b:"+x+"}",bg=PANEL)
sec("Mã trong phiên này")
for a,b,c in (("FPT","47,10","{g:+3,52%}"),("VCB","43,95","{f:chưa có % ngày}"),("BID","23,00","{f:chưa có % ngày}"),("HPG","18,35","{f:chưa có % ngày}")): r.row("{d:"+a+"}   "+f"{b:>7}",c,bg=PANEL)
r.row("{f:Giá đóng cửa 25/12, nghìn đồng}",bg=PANEL); r.row(bg=PANEL); r.row()
sec("Đang chạy"); r.row("{u:•} Tranh biện HPG","{f:4/6 agent}",bg=PANEL); r.row("  {f:Phe lạc quan đang tính định giá}",bg=PANEL); r.row(bg=PANEL); r.row()
sec("Nguồn của câu trả lời"); r.row("{u:[1]} {d:vnstock}","{f:đến 25/12/2026}",bg=PANEL); r.row("    {f:nến ngày FPT, 30 phiên}",bg=PANEL); r.row(bg=PANEL); r.row()
sec("File đã đổi"); r.row("{g:+} {d:fpt.md}","{f:5 dòng}",bg=PANEL); r.row(bg=PANEL); r.fill(34); rail="\n".join(r.o)
t=T(168,40); head(t,"Biểu đồ nến FPT 30 phiên"); t.raw(f'<div style="display:flex"><div style="width:{120*w:.0f}px">{chat}</div><div style="width:{4*w:.0f}px"></div><div style="width:{44*w:.0f}px">{rail}</div></div>',34); t.row(); foot(t,"{f:Hỏi tiếp, hoặc gõ / để xem lệnh}"); t.done("Màn hình rộng, từ 150 cột: thêm cột phải","Wide")
# 8 rules
def cell(a,b,sw=None):
    s=f'<div style="width:28px;height:28px;flex:none;background:{sw}"></div>' if sw else ""
    return f'<div style="display:flex;gap:14px;align-items:center;min-height:36px">{s}<div style="width:{150 if sw else 170}px;flex:none;font-weight:700">{a}</div><div style="color:{C["d"]}">{b}</div></div>'
col=lambda h,x:f'<div style="display:flex;flex-direction:column;gap:6px"><h2 style="margin:0 0 10px;font-size:20px;line-height:28px;font-weight:700">{h}</h2>{x}</div>'
roles="".join(cell(*x) for x in (("Blue","Cursor, links, focus, work in progress. Never a price.",C["u"]),("Green, red","Up and down only. A tick or an error also carries its sign or word.",C["g"]),("Yellow","Reference price, and anything waiting for you.",C["y"]),("Purple, cyan","Ceiling and floor only. No longer thinking or modes.",C["p"]),("Text","Three levels: main 12.9, second 7.4, quiet 5.2 to 1 on the lightest panel.",C["d"])))
def g(a,b,c): return f'<div style="display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:8px;min-height:36px;align-items:center"><div style="color:{C["d"]}">{a}</div><div>{b[0]}</div><div>{b[1]}</div><div>{c}</div></div>'
gl=f'<div style="display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:8px;color:{C["f"]}"><div></div><div>Full</div><div>Safe</div><div>ASCII</div></div>'+"".join(g(a,(b,c),d) for a,b,c,d in (("Done, error","✓ ✘","√ ×","ok loi"),("Working","⠋ ⠙ ⠹","| / – \\","| / - \\"),("Pick, fold","› ▸ ▾","› ► ▼","&gt; + -"),("Step","• ○","• ○","* o"),("Bars, eighths","▁▂▃▄▅▆▇█","▄ █","#"),("Logo","plain text","plain text","plain text")))
rowsx="".join(cell(*x) for x in (("Frame","6 rows, was 7: header 1, prompt 3, status 1, gap 1."),("Brand","Once, in the header. The status row holds mode, model, memory."),("Steps","Folded to one line when the answer is done. Errors stay open."),("Words","No tool names, JSON, exit codes or paths unless opened with ctrl+o."),("Figures","Comma decimals, dates as 25/12, unit said once in the title."),("Motion","Start screen only. Stops on the first key. Off with one setting.")))
wd="".join(cell(*x) for x in (("Under 80","Rail and right-hand notes go. Charts keep the last 30 bars that fit."),("80 to 149","One column, text at most 120 wide."),("150 and up","Right column: tickers, runs, sources, changed files.")))
doc=f'''<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Rules</title>
<script src="./support.js"></script>
</head>
<body>
<x-dc>
<helmet>
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Cascadia+Mono:wght@400;700&amp;display=swap">
<style>body{{margin:0}}a{{color:#8AB4FF}}a:hover{{color:#B7D0FF}}</style>
</helmet>
<div style="width:1426px;height:900px;box-sizing:border-box;padding:48px;background:{BG};color:{C['t']};font:400 14px/22px 'Cascadia Mono',Consolas,monospace;overflow:hidden;display:flex;flex-direction:column;gap:36px">
<h1 style="margin:0;font-size:32px;line-height:40px;font-weight:700">Rules behind the screens</h1>
<div style="display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:56px">{col("Colour has one job each",roles)}{col("Characters, by what the terminal can draw",gl)}</div>
<div style="display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:56px">{col("What fills the screen",rowsx)}{col("Widths, in columns",wd)}</div>
</div>
</x-dc>
<script type="text/x-dc" data-dc-script data-props='{{"$preview":{{"width":1426,"height":900}}}}'>
class Component extends DCLogic {{ renderVals() {{ return {{}}; }} }}
</script>
</body>
</html>
'''
open("project/Rules.dc.html","w",encoding="utf8",newline="\n").write(doc); SIZE["Rules"]=(1426,900,"Rules")
