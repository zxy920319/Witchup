from pathlib import Path
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent
SOURCE = ROOT / "workspace-current-original.png"
OUTPUT = ROOT / "workspace-current-annotated.png"

REGULAR = r"C:\Windows\Fonts\msyh.ttc"
BOLD = r"C:\Windows\Fonts\msyhbd.ttc"


def font(size: int, bold: bool = False) -> ImageFont.FreeTypeFont:
    return ImageFont.truetype(BOLD if bold else REGULAR, size)


img = Image.open(SOURCE).convert("RGB")
sw, sh = img.size

canvas_w = 1540
canvas_h = 1534
bg = "#F5F2FA"
canvas = Image.new("RGB", (canvas_w, canvas_h), bg)
draw = ImageDraw.Draw(canvas)

ink = "#211A30"
muted = "#675F79"
red = "#BF3F3F"
amber = "#BB6B12"
purple = "#6142B8"

# Header
draw.text((48, 30), "Workspace 管理：现状交互标注", font=font(34, True), fill=ink)
draw.text((49, 82), "基于 1443 × 1097 的真实窗口截图  ·  红框 = 结构性阻断，橙框 = 决策与信息层级问题", font=font(16), fill=muted)

# Screenshot
ox, oy = 48, 130
canvas.paste(img, (ox, oy))

# Translucent overlays
overlay = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
od = ImageDraw.Draw(overlay)

boxes = [
    # (x1, y1, x2, y2, color, fill, number)
    (3, 257, 232, 1086, red, (191, 63, 63, 20), "1"),
    (233, 53, 630, 117, amber, (187, 107, 18, 16), "2"),
    (235, 420, 682, 472, red, (191, 63, 63, 18), "3"),
    (238, 742, 1389, 982, amber, (187, 107, 18, 14), "4"),
]

for x1, y1, x2, y2, color, fill, number in boxes:
    rect = (ox + x1, oy + y1, ox + x2, oy + y2)
    od.rounded_rectangle(rect, radius=10, fill=fill)
    od.rounded_rectangle(rect, radius=10, outline=color, width=4)
    # Number badge sits just outside the box's top-left corner.
    cx = ox + x1 + 4
    cy = oy + y1 - 2
    r = 19
    od.ellipse((cx - r, cy - r, cx + r, cy + r), fill=color, outline="white", width=3)
    nf = font(21, True)
    tb = od.textbbox((0, 0), number, font=nf)
    od.text((cx - (tb[2] - tb[0]) / 2, cy - (tb[3] - tb[1]) / 2 - 4), number, font=nf, fill="white")

canvas = Image.alpha_composite(canvas.convert("RGBA"), overlay).convert("RGB")
draw = ImageDraw.Draw(canvas)

# Legend
legend_top = oy + sh + 28
draw.rounded_rectangle((48, legend_top, 1492, legend_top + 284), radius=18, fill="white", outline="#E2DCEC", width=2)
draw.text((78, legend_top + 22), "四处问题，一条根因链", font=font(23, True), fill=ink)
draw.text((78, legend_top + 58), "不是“信息还不够”，而是状态、证据与后果同时挤进了第一层。", font=font(16), fill=muted)

items = [
    (red, "1", "布局失守", "AI 分析继承了全局 aside 样式：固定 200px 贴左并盖住正文，每行只剩约 6 个字。"),
    (amber, "2", "上下文丢失", "滚到列表中段后，页面标题、当前标签和选中数量全部离开视口，没有持续的位置提示。"),
    (red, "3", "动作没有主次", "“保护 / 暂时保留”与不可逆的“删除工作树”同排同权；圆形“?”实际触发的是 AI 分析。"),
    (amber, "4", "证据没有分层", "路径、提交、文件类型计数全部展开；回答“为什么保留、下一步做什么”的信息被压在底部。"),
]
y = legend_top + 98
for color, number, heading, body in items:
    draw.ellipse((80, y + 1, 112, y + 33), fill=color)
    nf = font(15, True)
    tb = draw.textbbox((0, 0), number, font=nf)
    draw.text((96 - (tb[2] - tb[0]) / 2, y + 16 - (tb[3] - tb[1]) / 2 - 2), number, font=nf, fill="white")
    draw.text((126, y - 1), heading, font=font(17, True), fill=ink)
    draw.text((256, y), body, font=font(16), fill="#4C465B")
    y += 43

canvas.save(OUTPUT, optimize=True)
print(OUTPUT, canvas.size)
