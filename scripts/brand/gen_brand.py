#!/usr/bin/env python3
"""
Submixr 品牌资产生成器 —— 单一几何源，同时产出 SVG 与全部 PNG 尺寸。（方案 A）

为什么是"代码即源"：
  本机已实测**没有** ImageMagick / Inkscape / resvg / cairosvg，
  但装有 Pillow 11.3 + numpy。与其手抄两套坐标（必然漂移），
  这里用同一份几何描述对象（strokes + circles），同时喂给
  SVG 序列化器和 Pillow 光栅化器 → 两者天然一致、可复现、可调参。

描边实现说明（踩过的坑）：
  Pillow 的 ImageDraw.line(width=...) 对折线是"逐段画四边形 + 关节补圆"，
  段间会有亚像素接缝，超采样降采样后表现为沿笔画垂直的栅格纹。
  因此这里自己算**法线偏移多边形**再 polygon 填充 + 两端补圆帽，
  数学上等价于 SVG 的 stroke-linejoin/linecap round，且无接缝。

用法:
    python scripts/brand/gen_brand.py                # 出全套正式资产
    python scripts/brand/gen_brand.py --candidates   # 出候选方案对比图
    python scripts/brand/gen_brand.py --probe        # 只出 16px 探测稿
"""

import argparse
import math
import os

import numpy as np
from PIL import Image, ImageDraw, ImageFont

# --------------------------------------------------------------------------
# 品牌色板（与 apps/desktop/src/app.css 的 emerald 强调色对齐）
# --------------------------------------------------------------------------
INK_HI = (28, 33, 41)      # #1C2129  磁贴渐变顶部
INK_LO = (13, 16, 20)      # #0D1014  磁贴渐变底部
EMERALD = (52, 211, 153)   # #34D399  主色（= UI 的 .is-on 色）
WHITE = (255, 255, 255)
TRAY_LIGHT_BG = (32, 36, 42)   # 深色任务栏用（白色笔画）

# --------------------------------------------------------------------------
# 几何常量 —— 全部在 1024×1024 设计栅格内定义
# --------------------------------------------------------------------------
G = 1024.0
TILE_X0, TILE_Y0, TILE_X1, TILE_Y1, TILE_R = 44.0, 44.0, 980.0, 980.0, 228.0

SRC = (300.0, 512.0)
R_SRC = 78.0
DEST_X = 776.0
DESTS = (214.0, 512.0, 810.0)
DESTS_COMPACT = (196.0, 512.0, 828.0)
R_DEST = 66.0

STROKE = 104.0
STROKE_COMPACT = 160.0

# 小尺寸（16/24）专用张角：比大尺寸更开，否则三条分支会糊成一个箭头头。
# 这个数值来自 16px 实拍 sweep（见 docs/brand/品牌视觉规范.md 的"小尺寸规则"）。
DESTS_COMPACT = (110.0, 512.0, 914.0)
R_SRC_COMPACT = 60.0


# --------------------------------------------------------------------------
# 几何工具
# --------------------------------------------------------------------------
def bezier(p0, p1, p2, p3, n=128):
    out = []
    for i in range(n + 1):
        t = i / n
        mt = 1.0 - t
        a, b, c, d = mt ** 3, 3 * mt * mt * t, 3 * mt * t * t, t ** 3
        out.append((a * p0[0] + b * p1[0] + c * p2[0] + d * p3[0],
                    a * p0[1] + b * p1[1] + c * p2[1] + d * p3[1]))
    return out


def branch_controls(sy, dy):
    dx = DEST_X - SRC[0]
    return ((SRC[0], sy), (SRC[0] + 0.40 * dx, sy),
            (SRC[0] + 0.62 * dx, dy), (DEST_X, dy))


def arc_pts(cx, cy, r, a0, a1, n=72):
    return [(cx + r * math.cos(a), cy + r * math.sin(a))
            for a in np.linspace(math.radians(a0), math.radians(a1), n)]


def offset_polygon(pts, w):
    """折线 → 描边轮廓多边形（等价于带圆角连接的描边）。"""
    n = len(pts)
    hw = w / 2.0
    left, right = [], []
    for i, p in enumerate(pts):
        if i == 0:
            t = (pts[1][0] - pts[0][0], pts[1][1] - pts[0][1])
        elif i == n - 1:
            t = (pts[-1][0] - pts[-2][0], pts[-1][1] - pts[-2][1])
        else:
            t = (pts[i + 1][0] - pts[i - 1][0], pts[i + 1][1] - pts[i - 1][1])
        L = math.hypot(*t) or 1.0
        nx, ny = -t[1] / L, t[0] / L
        left.append((p[0] + nx * hw, p[1] + ny * hw))
        right.append((p[0] - nx * hw, p[1] - ny * hw))
    return left + right[::-1]


# --------------------------------------------------------------------------
# 候选方案（mark = {"strokes": [...], "circles": [...]}）
# --------------------------------------------------------------------------
def mark_fan(detail):
    """A：一个源节点 → 三条贝塞尔扇出（最终主方案）。

    detail 分档（小尺寸优先原则）：
      0 = 16/24px  —— 加粗、张角拉满、不画端点，只保证"三支可数"
      1 = 32–64px  —— 中张角 + 目标端小圆点
      2 = 128px+   —— 完整几何
    """
    compact = detail == 0
    ys = DESTS_COMPACT if compact else DESTS
    w = STROKE_COMPACT if compact else STROKE
    strokes = []
    for dy in ys:
        p0, p1, p2, p3 = branch_controls(SRC[1], dy)
        strokes.append({"pts": bezier(p0, p1, p2, p3), "w": w})
    circles = [{"c": SRC, "r": R_SRC_COMPACT if compact else R_SRC}]
    if detail >= 1:
        rr = R_DEST + (8 if detail == 1 else 0)
        circles += [{"c": (DEST_X, dy), "r": rr} for dy in DESTS]
    return {"strokes": strokes, "circles": circles}


def mark_speaker(detail):
    """B：喇叭锥体 + 三条弧线（语义最直白，但小尺寸弧线会糊）。"""
    body = [(150, 428), (262, 428), (404, 320), (404, 704),
            (262, 596), (150, 596)]
    m = {"polys": [body], "strokes": [], "circles": []}
    radii = (150, 250, 350) if detail >= 1 else (190, 330)
    for r in radii:
        m["strokes"].append({"pts": arc_pts(430, 512, r, -55, 55), "w": 62})
    return m


def mark_radial(detail):
    """C：源点 + 三条直线放射（更像"分享/网络"，少一点"声音"。"""
    compact = detail == 0
    w = STROKE_COMPACT if compact else STROKE
    length = 520 if not compact else 560
    strokes = []
    for ang in (-38.0, 0.0, 38.0):
        a = math.radians(ang)
        p_end = (SRC[0] + length * math.cos(a), SRC[1] + length * math.sin(a))
        strokes.append({"pts": [SRC, p_end], "w": w})
    circles = [{"c": SRC, "r": R_SRC + (10 if compact else 0)}]
    if detail >= 1:
        for ang in (-38.0, 0.0, 38.0):
            a = math.radians(ang)
            circles.append({"c": (SRC[0] + length * math.cos(a),
                                  SRC[1] + length * math.sin(a)), "r": R_DEST})
    return {"strokes": strokes, "circles": circles}


def mark_wave_fan(detail):
    """D：声波扇（源点 + 三条向外张开的弧）——介于 A/B 之间。"""
    compact = detail == 0
    w = STROKE_COMPACT if compact else STROKE
    strokes = []
    for ang, r in ((-52.0, 560), (0.0, 620), (52.0, 560)):
        a = math.radians(ang)
        cx = SRC[0] + math.cos(a) * 40
        cy = SRC[1] + math.sin(a) * 40
        strokes.append({"pts": arc_pts(cx, cy, r, ang - 26, ang + 26), "w": w})
    circles = [{"c": SRC, "r": R_SRC + (10 if compact else 0)}]
    return {"strokes": strokes, "circles": circles}


CANDIDATES = {
    "A_fan": mark_fan,
    "B_speaker": mark_speaker,
    "C_radial": mark_radial,
    "D_wavefan": mark_wave_fan,
}


# --------------------------------------------------------------------------
# 光栅化
# --------------------------------------------------------------------------
def _tile_layer(c):
    t = np.linspace(0.0, 1.0, c, dtype=np.float32)[:, None] ** 1.15
    top = np.array(INK_HI, dtype=np.float32)
    bot = np.array(INK_LO, dtype=np.float32)
    arr = top[None, None, :] * (1 - t[..., None]) + bot[None, None, :] * t[..., None]
    arr = np.repeat(arr, c, axis=1).astype(np.uint8)
    img = Image.fromarray(arr).convert("RGBA")
    mask = Image.new("L", (c, c), 0)
    k = c / G
    ImageDraw.Draw(mask).rounded_rectangle(
        [TILE_X0 * k, TILE_Y0 * k, TILE_X1 * k, TILE_Y1 * k],
        radius=TILE_R * k, fill=255)
    img.putalpha(mask)
    return img


def render_mark(mark, size, *, tile=False, color=EMERALD, scale=1.0, ss=None):
    if ss is None:
        ss = 8 if size <= 64 else (4 if size <= 256 else 3)
    c = size * ss
    k = c / G

    base = _tile_layer(c) if tile else Image.new("RGBA", (c, c), (0, 0, 0, 0))
    d = ImageDraw.Draw(base)
    fill = color + (255,)

    cx = cy = G / 2.0

    def T(p):
        return (((p[0] - cx) * scale + cx) * k, ((p[1] - cy) * scale + cy) * k)

    for poly in mark.get("polys", []):
        d.polygon([T(p) for p in poly], fill=fill)

    for st in mark["strokes"]:
        pts = [T(p) for p in st["pts"]]
        w = st["w"] * k * scale
        d.polygon(offset_polygon(pts, w), fill=fill)
        r = w / 2.0
        for p in (pts[0], pts[-1]):
            d.ellipse([p[0] - r, p[1] - r, p[0] + r, p[1] + r], fill=fill)

    for ci in mark["circles"]:
        p = T(ci["c"])
        r = ci["r"] * k * scale
        d.ellipse([p[0] - r, p[1] - r, p[0] + r, p[1] + r], fill=fill)

    return base.resize((size, size), Image.LANCZOS)


def render_icon(size, detail=2, mark_fn=mark_fan):
    return render_mark(mark_fn(detail), size, tile=True)


def render_tray(size, color=WHITE, mark_fn=mark_fan, ss=8):
    """托盘：透明底、无磁贴、单色、整体放大 1.10 补偿视觉重量。"""
    return render_mark(mark_fn(2), size, tile=False, color=color, scale=1.10, ss=ss)


# --------------------------------------------------------------------------
# SVG（与光栅化共用同一份 mark 描述）
# --------------------------------------------------------------------------
def mark_to_svg(mark, with_tile=True):
    def f(v):
        return f"{v:.2f}".rstrip("0").rstrip(".")

    o = ['<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" '
         'viewBox="0 0 1024 1024" role="img" aria-label="Submixr">\n',
         '  <title>Submixr</title>\n',
         '  <desc>One source fanning out to three paths.</desc>\n',
         '  <defs>\n    <linearGradient id="tile" x1="0" y1="0" x2="0" y2="1">\n',
         f'      <stop offset="0" stop-color="#{INK_HI[0]:02X}{INK_HI[1]:02X}{INK_HI[2]:02X}"/>\n',
         f'      <stop offset="1" stop-color="#{INK_LO[0]:02X}{INK_LO[1]:02X}{INK_LO[2]:02X}"/>\n',
         '    </linearGradient>\n    <g id="mark">\n']

    for poly in mark.get("polys", []):
        pts = " ".join(f"{f(x)},{f(y)}" for x, y in poly)
        o.append(f'      <polygon points="{pts}"/>\n')

    for st in mark["strokes"]:
        pts = st["pts"]
        d_ = f'M{f(pts[0][0])} {f(pts[0][1])}'
        for p in pts[1:]:
            d_ += f' L{f(p[0])} {f(p[1])}'
        o.append(f'      <path d="{d_}" fill="none" stroke="#34D399" '
                 f'stroke-width="{f(st["w"])}" stroke-linecap="round" '
                 f'stroke-linejoin="round"/>\n')

    for ci in mark["circles"]:
        o.append(f'      <circle cx="{f(ci["c"][0])}" cy="{f(ci["c"][1])}" '
                 f'r="{f(ci["r"])}"/>\n')

    o.append('    </g>\n  </defs>\n')

    if with_tile:
        o.append(f'  <rect x="{f(TILE_X0)}" y="{f(TILE_Y0)}" '
                 f'width="{f(TILE_X1 - TILE_X0)}" height="{f(TILE_Y1 - TILE_Y0)}" '
                 f'rx="{f(TILE_R)}" fill="url(#tile)"/>\n')

    o.append('  <use href="#mark" fill="#34D399"/>\n</svg>\n')
    return "".join(o)


# --------------------------------------------------------------------------
# 预览
# --------------------------------------------------------------------------
def _font(sz):
    for name in ("segoeui.ttf", "arial.ttf", "DejaVuSans.ttf"):
        p = os.path.join(os.environ.get("WINDIR", r"C:\Windows"), "Fonts", name)
        if os.path.exists(p):
            try:
                return ImageFont.truetype(p, sz)
            except Exception:
                pass
    return ImageFont.load_default()


def make_preview(path, mark_fn=mark_fan):
    sizes = [16, 24, 32, 48, 64, 128, 256]
    pad, gap, label_h, row_h = 28, 26, 40, 256
    total_w = pad * 2 + sum(sizes) + gap * (len(sizes) - 1)
    canvas = Image.new("RGBA", (total_w, pad + label_h + row_h + 54), (24, 26, 30, 255))
    d = ImageDraw.Draw(canvas)
    d.text((pad, 10), "Submixr — size ladder (each tile rendered at its true pixel size)",
           font=_font(18), fill=(235, 238, 242, 255))
    x, baseline = pad, pad + label_h + row_h
    for s in sizes:
        det = 0 if s <= 24 else (1 if s <= 64 else 2)
        canvas.alpha_composite(render_icon(s, det, mark_fn), (x, baseline - s))
        d.text((x, baseline + 10), f"{s}px", font=_font(14), fill=(150, 160, 172, 255))
        x += s + gap
    canvas.convert("RGB").save(path)


def make_candidates(path):
    """候选对比：每行一个方案，列为 16px@8x / 32px@4x / 128px。"""
    rows = list(CANDIDATES.items())
    cell_h, pad = 136, 20
    w = pad * 2 + 16 * 8 + 24 + 32 * 4 + 24 + 128
    h = pad * 2 + 34 + cell_h * len(rows)
    canvas = Image.new("RGBA", (w, h), (24, 26, 30, 255))
    d = ImageDraw.Draw(canvas)
    d.text((pad, 10), "Candidate marks — 16px@8x (nearest) | 32px@4x | 128px",
           font=_font(17), fill=(235, 238, 242, 255))
    y = pad + 34
    for name, fn in rows:
        d.text((pad, y + cell_h // 2 - 8), name, font=_font(15), fill=(150, 160, 172, 255))
        x = pad + 130
        i16 = render_icon(16, 0, fn).resize((128, 128), Image.NEAREST)
        canvas.alpha_composite(i16, (x, y + 4))
        x += 128 + 24
        i32 = render_icon(32, 0, fn).resize((128, 128), Image.NEAREST)
        canvas.alpha_composite(i32, (x, y + 4))
        x += 128 + 24
        canvas.alpha_composite(render_icon(128, 2, fn), (x, y + 4))
        y += cell_h
    canvas.convert("RGB").save(path)


# --------------------------------------------------------------------------
def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--probe", action="store_true")
    ap.add_argument("--candidates", action="store_true")
    ap.add_argument("--outdir", default="build/brand")
    args = ap.parse_args()

    root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    os.chdir(root)
    os.makedirs(args.outdir, exist_ok=True)

    if args.probe:
        render_icon(16, 0).resize((256, 256), Image.NEAREST).save(
            os.path.join(args.outdir, "probe-16px.png"))
        print("probe ->", os.path.join(args.outdir, "probe-16px.png"))
        return

    if args.candidates:
        p = os.path.join(args.outdir, "candidates.png")
        make_candidates(p)
        print("candidates ->", p)
        return

    os.makedirs("apps/desktop/src-tauri/icons", exist_ok=True)

    master = render_icon(1024, 2)
    master.save(os.path.join(args.outdir, "icon-master-1024.png"))

    for s in (16, 24, 32, 48, 64, 128, 256, 512):
        det = 0 if s <= 24 else (1 if s <= 64 else 2)
        render_icon(s, det).save(os.path.join(args.outdir, f"icon-{s}.png"))

    for s in (16, 20, 24, 32, 48, 64):
        render_tray(s, WHITE).save(os.path.join(args.outdir, f"tray-darktheme-{s}.png"))
        render_tray(s, TRAY_LIGHT_BG).save(os.path.join(args.outdir, f"tray-lighttheme-{s}.png"))

    render_mark(mark_fan(2), 512, tile=False).save(
        os.path.join(args.outdir, "mark-emerald-512.png"))

    with open(os.path.join(args.outdir, "submixr-logo.svg"), "w", encoding="utf-8") as fh:
        fh.write(mark_to_svg(mark_fan(2), with_tile=True))

    make_preview(os.path.join(args.outdir, "preview-sizes.png"))
    print("done ->", args.outdir)


if __name__ == "__main__":
    main()
