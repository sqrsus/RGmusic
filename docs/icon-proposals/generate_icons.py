#!/usr/bin/env python3
"""RGmusic icon proposal generator (pure stdlib, no external deps).

Schemes:
  spectrum   - dark tile + vivid spectrum bars (evolution of current brand)
  pulse-play - warm orange tile + white play triangle + sound waves
  vinyl-note - dark tile + amber vinyl rings + white eighth note

Outputs per scheme (direct drop-in replacements):
  icon.ico         -> crates/rgmusic-app/assets/icon.ico
  brand-logo.png   -> crates/rgmusic-app/assets/brand-logo.png   (192x192 RGBA)
  tray_icon.png    -> crates/rgmusic-platform/assets/tray_icon.png (32x32 RGBA)
plus SVG source and extra PNG sizes for review.
"""
import math
import struct
import zlib
from pathlib import Path

OUT = Path(__file__).resolve().parent
ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]
SCHEMES = ["spectrum", "pulse-play", "vinyl-note"]
ACCENT = "#F0A24A"


def clamp(v, a=0.0, b=1.0):
    return a if v < a else (b if v > b else v)


def lerp(a, b, t):
    return a + (b - a) * t


def mix(c1, c2, t):
    return tuple(lerp(c1[i], c2[i], t) for i in range(3))


def hexc(s):
    s = s.lstrip("#")
    return (int(s[0:2], 16), int(s[2:4], 16), int(s[4:6], 16))


def blend(dst, src, alpha):
    a = clamp(alpha)
    if a <= 0.0:
        return dst
    return tuple(lerp(dst[i], src[i], a) for i in range(3))


def coverage(d, px):
    return clamp(0.5 - d / px)


def sd_rbox(x, y, cx, cy, hw, hh, r):
    qx = abs(x - cx) - (hw - r)
    qy = abs(y - cy) - (hh - r)
    return math.hypot(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - r


def sd_capsule(x, y, ax, ay, bx, by, r):
    pax, pay = x - ax, y - ay
    bax, bay = bx - ax, by - ay
    h = clamp((pax * bax + pay * bay) / max(bax * bax + bay * bay, 1e-9))
    return math.hypot(pax - bax * h, pay - bay * h) - r


def sd_circle(x, y, cx, cy, r):
    return math.hypot(x - cx, y - cy) - r


def sd_poly(x, y, pts, round_r=0.0):
    n = len(pts)
    cx = sum(p[0] for p in pts) / n
    cy = sum(p[1] for p in pts) / n
    d = -1e9
    for i in range(n):
        ax, ay = pts[i]
        bx, by = pts[(i + 1) % n]
        ex, ey = bx - ax, by - ay
        L = math.hypot(ex, ey)
        nx, ny = ey / L, -ex / L
        if (cx - ax) * nx + (cy - ay) * ny > 0.0:
            nx, ny = -nx, -ny
        d = max(d, (x - ax) * nx + (y - ay) * ny)
    return d - round_r


def arc_endpoints(cx, cy, r, a0, a1):
    return (cx + r * math.cos(a0), cy + r * math.sin(a0)), (cx + r * math.cos(a1), cy + r * math.sin(a1))


def sd_arc(x, y, cx, cy, r, a0, a1, thick):
    dx, dy = x - cx, y - cy
    ang = math.atan2(dy, dx)
    # normalize angle into [a0, a0+2pi)
    span = a1 - a0
    rel = (ang - a0) % (2 * math.pi)
    if rel <= span:
        return abs(math.hypot(dx, dy) - r) - thick * 0.5
    (x0, y0), (x1, y1) = arc_endpoints(cx, cy, r, a0, a1)
    return min(math.hypot(x - x0, y - y0), math.hypot(x - x1, y - y1)) - thick * 0.5


def draw_layer(c, d, px, color, opacity=1.0):
    return blend(c, color, coverage(d, px) * opacity)


def bg_gradient(x, y, c0, c1):
    t = clamp(0.55 * x + 0.45 * y)
    c = mix(c0, c1, t)
    glow = clamp(1.0 - math.hypot(x - 0.26, y - 0.16) * 1.3) * 0.06
    return blend(c, (255, 255, 255), glow)


def spectrum_params(size):
    # returns ([(cx, half_height, color_hex)], half_width)
    cols = ["#4C8BF5", "#35C58D", "#F5D061", "#F58F3A", "#E85B4F"]
    if size <= 24:
        xs = [0.28, 0.50, 0.72]
        hhs = [0.17, 0.25, 0.19]
        c3 = ["#4C8BF5", "#F5D061", "#E85B4F"]
        return list(zip(xs, hhs, c3)), 0.062
    xs = [0.21, 0.355, 0.50, 0.645, 0.79]
    if size == 32:
        hhs = [0.16, 0.25, 0.31, 0.23, 0.16]
        return list(zip(xs, hhs, cols)), 0.037
    hhs = [0.18, 0.29, 0.35, 0.27, 0.18]
    return list(zip(xs, hhs, cols)), 0.040


def play_tri(size):
    if size <= 24:
        return [(0.28, 0.25), (0.28, 0.75), (0.77, 0.50)], 0.022
    # left-biased triangle leaving room for sound waves on the right
    return [(0.19, 0.28), (0.19, 0.72), (0.56, 0.50)], 0.030


def render_scheme(scheme, size):
    px = 1.0 / size
    out = bytearray(size * size * 4)
    compact = size <= 24
    tiny = size <= 32
    radius = 0.225 if not compact else 0.205
    for j in range(size):
        y = (j + 0.5) * px
        for i in range(size):
            x = (i + 0.5) * px
            d_frame = sd_rbox(x, y, 0.5, 0.5, 0.5, 0.5, radius)
            cov = coverage(d_frame, px)
            if cov <= 0.0:
                continue
            if scheme == "spectrum":
                c = bg_gradient(x, y, hexc("#2D2842"), hexc("#14111F"))
                rim = sd_rbox(x, y, 0.5, 0.5, 0.492, 0.492, radius - 0.008)
                c = draw_layer(c, abs(rim) - 0.003, px, (255, 255, 255), 0.12)
                bars, bw = spectrum_params(size)
                for bx, hh, col in bars:
                    d = sd_capsule(x, y, bx, 0.5 - hh, bx, 0.5 + hh, bw)
                    c = draw_layer(c, d, px, hexc(col))
            elif scheme == "pulse-play":
                c = bg_gradient(x, y, hexc("#FFBA55"), hexc("#EA7A36"))
                rim = sd_rbox(x, y, 0.5, 0.5, 0.492, 0.492, radius - 0.008)
                c = draw_layer(c, abs(rim) - 0.003, px, (255, 255, 255), 0.18)
                white = (255, 253, 248)
                if not compact:
                    thick1 = 0.062 if tiny else 0.056
                    d1 = sd_arc(x, y, 0.30, 0.50, 0.44, -0.62, 0.62, thick1)
                    c = draw_layer(c, d1, px, white, 0.95)
                    if size > 32:
                        d2 = sd_arc(x, y, 0.30, 0.50, 0.56, -0.65, 0.65, 0.042)
                        c = draw_layer(c, d2, px, white, 0.62)
                pts, rr = play_tri(size)
                c = draw_layer(c, sd_poly(x, y, pts, rr), px, white)
            elif scheme == "vinyl-note":
                c = bg_gradient(x, y, hexc("#2E2D37"), hexc("#141319"))
                rim = sd_rbox(x, y, 0.5, 0.5, 0.492, 0.492, radius - 0.008)
                c = draw_layer(c, abs(rim) - 0.003, px, (255, 255, 255), 0.10)
                accent = hexc(ACCENT)
                if compact:
                    d_out = abs(sd_circle(x, y, 0.5, 0.5, 0.355)) - 0.030
                else:
                    d_out = abs(sd_circle(x, y, 0.5, 0.5, 0.335)) - 0.017
                c = draw_layer(c, d_out, px, accent, 0.92)
                if not tiny:
                    d_in = abs(sd_circle(x, y, 0.5, 0.5, 0.245)) - 0.011
                    c = draw_layer(c, d_in, px, accent, 0.45)
                white = (250, 246, 238)
                if compact:
                    dh = sd_circle(x, y, 0.41, 0.615, 0.095)
                    ds = sd_capsule(x, y, 0.492, 0.615, 0.492, 0.265, 0.033)
                    flag = [(0.485, 0.27), (0.66, 0.335), (0.63, 0.425), (0.485, 0.365)]
                    df = sd_poly(x, y, flag, 0.012)
                else:
                    dh = sd_circle(x, y, 0.425, 0.61, 0.088)
                    ds = sd_capsule(x, y, 0.497, 0.61, 0.497, 0.275, 0.023)
                    flag = [(0.490, 0.270), (0.695, 0.340), (0.658, 0.445), (0.490, 0.372)]
                    df = sd_poly(x, y, flag, 0.016)
                c = draw_layer(c, dh, px, white)
                c = draw_layer(c, ds, px, white)
                c = draw_layer(c, df, px, white)
            else:
                raise ValueError(scheme)
            k = (j * size + i) * 4
            out[k] = int(round(c[0]))
            out[k + 1] = int(round(c[1]))
            out[k + 2] = int(round(c[2]))
            out[k + 3] = int(round(cov * 255))
    return bytes(out)


def png_bytes(size, rgba):
    raw = bytearray()
    stride = size * 4
    for j in range(size):
        raw.append(0)
        raw.extend(rgba[j * stride:(j + 1) * stride])

    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")


def write_png(path, size, rgba):
    Path(path).write_bytes(png_bytes(size, rgba))


def write_ico(path, entries):
    header = struct.pack("<HHH", 0, 1, len(entries))
    offset = 6 + 16 * len(entries)
    dirs = bytearray()
    blobs = bytearray()
    for sz, png in entries:
        w = 0 if sz >= 256 else sz
        dirs.extend(struct.pack("<BBBBHHII", w, w, 0, 0, 1, 32, len(png), offset))
        blobs.extend(png)
        offset += len(png)
    Path(path).write_bytes(header + bytes(dirs) + bytes(blobs))


def svg_source(scheme):
    common = 'xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="512" height="512"'
    grads = {
        "spectrum": ("#2D2842", "#14111F"),
        "pulse-play": ("#FFBA55", "#EA7A36"),
        "vinyl-note": ("#2E2D37", "#141319"),
    }
    g0, g1 = grads[scheme]
    s = [f"<svg {common}>",
         "  <defs>",
         f'    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="{g0}"/><stop offset="1" stop-color="{g1}"/></linearGradient>',
         "  </defs>",
         '  <rect width="512" height="512" rx="115" fill="url(#bg)"/>',
         '  <rect x="4" y="4" width="504" height="504" rx="111" fill="none" stroke="#ffffff" stroke-opacity="0.12" stroke-width="3"/>']
    if scheme == "spectrum":
        bars, bw = spectrum_params(512)
        for cx, hh, col in bars:
            x = (cx - bw) * 512
            y = (0.5 - hh) * 512
            s.append(f'  <rect x="{x:.1f}" y="{y:.1f}" width="{2*bw*512:.1f}" height="{2*hh*512:.1f}" rx="{bw*512:.1f}" fill="{col}"/>')
    elif scheme == "pulse-play":
        (x0, y0), (x1, y1) = arc_endpoints(0.30, 0.50, 0.44, -0.62, 0.62)
        s.append(f'  <path d="M{x0*512:.1f} {y0*512:.1f} A{0.44*512:.1f} {0.44*512:.1f} 0 0 1 {x1*512:.1f} {y1*512:.1f}" fill="none" stroke="#FFFDF8" stroke-opacity="0.95" stroke-width="{0.056*512:.1f}" stroke-linecap="round"/>')
        (x0, y0), (x1, y1) = arc_endpoints(0.30, 0.50, 0.56, -0.65, 0.65)
        s.append(f'  <path d="M{x0*512:.1f} {y0*512:.1f} A{0.56*512:.1f} {0.56*512:.1f} 0 0 1 {x1*512:.1f} {y1*512:.1f}" fill="none" stroke="#FFFDF8" stroke-opacity="0.62" stroke-width="{0.042*512:.1f}" stroke-linecap="round"/>')
        pts, rr = play_tri(512)
        p = " ".join(f"{a*512:.1f},{b*512:.1f}" for a, b in pts)
        s.append(f'  <polygon points="{p}" fill="#FFFDF8" stroke="#FFFDF8" stroke-width="{2*rr*512:.1f}" stroke-linejoin="round"/>')
    else:
        s.append('  <circle cx="256" cy="256" r="171.5" fill="none" stroke="#F0A24A" stroke-opacity="0.92" stroke-width="17.4"/>')
        s.append('  <circle cx="256" cy="256" r="125.4" fill="none" stroke="#F0A24A" stroke-opacity="0.45" stroke-width="11.3"/>')
        s.append('  <circle cx="217.6" cy="312.3" r="45.1" fill="#FAF6EE"/>')
        s.append('  <rect x="242.7" y="140.8" width="23.6" height="171.5" rx="11.8" fill="#FAF6EE"/>')
        s.append('  <path d="M250.9 138.2 L355.8 174.1 L336.9 227.8 L250.9 190.5 Z" fill="#FAF6EE" stroke="#FAF6EE" stroke-width="16.4" stroke-linejoin="round"/>')
    s.append("</svg>")
    return "\n".join(s) + "\n"


# ---------- preview sheet (with tiny bitmap labels, no font deps) ----------
FONT = {
    "A": ["01110", "10001", "10001", "11111", "10001", "10001", "10001"],
    "B": ["11110", "10001", "10001", "11110", "10001", "10001", "11110"],
    "C": ["01111", "10000", "10000", "10000", "10000", "10000", "01111"],
    "1": ["00100", "01100", "00100", "00100", "00100", "00100", "01110"],
    "6": ["00110", "01000", "10000", "11110", "10001", "10001", "01110"],
    "2": ["01110", "10001", "00001", "00010", "00100", "01000", "11111"],
    "3": ["11110", "00001", "00001", "01110", "00001", "00001", "11110"],
}


def draw_text(img, W, text, x0, y0, color, scale=2):
    for idx, ch in enumerate(text):
        glyph = FONT.get(ch)
        if not glyph:
            continue
        gx = x0 + idx * 6 * scale
        for r, row in enumerate(glyph):
            for c, bit in enumerate(row):
                if bit == "1":
                    for dy in range(scale):
                        for dx in range(scale):
                            k = ((y0 + r * scale + dy) * W + gx + c * scale + dx) * 4
                            img[k:k + 4] = bytes(color)


def fill_rect(img, W, x0, y0, w, h, color):
    for j in range(y0, y0 + h):
        row_start = (j * W + x0) * 4
        img[row_start:row_start + w * 4] = bytes(color) * w


def composite(dst, src, size, x0, y0, W):
    for j in range(size):
        for i in range(size):
            si = (j * size + i) * 4
            sa = src[si + 3] / 255.0
            if sa <= 0.0:
                continue
            di = ((y0 + j) * W + (x0 + i)) * 4
            da = dst[di + 3] / 255.0
            oa = sa + da * (1.0 - sa)
            for ch in range(3):
                dst[di + ch] = int(round((src[si + ch] * sa + dst[di + ch] * da * (1.0 - sa)) / max(oa, 1e-6)))
            dst[di + 3] = int(round(oa * 255))


def make_preview():
    W, H = 700, 560
    img = bytearray(W * H * 4)
    fill_rect(img, W, 0, 0, W, H, (238, 241, 247, 255))
    for col, scheme in enumerate(SCHEMES):
        x0 = 22 + col * 222
        fill_rect(img, W, x0, 22, 212, 516, (255, 255, 255, 255))
        draw_text(img, W, "ABC"[col], x0 + 16, 38, (60, 65, 80, 255), 2)
        # large icon
        composite(img, render_scheme(scheme, 128), 128, x0 + 42, 64, W)
        # light-background small sizes row: 64, 32, 16, 24
        small = render_scheme(scheme, 16)
        s24 = render_scheme(scheme, 24)
        s32 = render_scheme(scheme, 32)
        s48 = render_scheme(scheme, 48)
        s64 = render_scheme(scheme, 64)
        # baseline-align on y=262 bottom for light row (y=222..286 area)
        fill_rect(img, W, x0 + 14, 286, 184, 2, (225, 229, 238, 255))
        composite(img, s64, 64, x0 + 20, 222, W)
        composite(img, s48, 48, x0 + 96, 238, W)
        composite(img, s32, 32, x0 + 152, 254, W)
        composite(img, small, 16, x0 + 188, 270, W)
        # dark taskbar strip
        fill_rect(img, W, x0 + 14, 308, 184, 62, (32, 34, 44, 255))
        composite(img, s32, 32, x0 + 26, 323, W)
        composite(img, s24, 24, x0 + 74, 327, W)
        composite(img, small, 16, x0 + 114, 331, W)
        composite(img, s48, 48, x0 + 146, 315, W)
        # 2x upscaled 16 and 24 previews (nearest-neighbour) to inspect pixel shapes
        s16big = render_scheme(scheme, 16)
        fill_rect(img, W, x0 + 16, 392, 64, 64, (247, 248, 252, 255))
        fill_rect(img, W, x0 + 96, 392, 64, 64, (247, 248, 252, 255))
        for sz, sx in ((16, x0 + 16), (24, x0 + 96)):
            src = render_scheme(scheme, sz)
            scale = 4 if sz == 16 else 2
            for j in range(sz * scale):
                for i in range(sz * scale):
                    si = ((j // scale) * sz + (i // scale)) * 4
                    sa = src[si + 3] / 255.0
                    k = ((392 + j) * W + sx + i) * 4
                    for ch in range(3):
                        img[k + ch] = int(round(src[si + ch] * sa + img[k + ch] * (1 - sa)))
                    img[k + 3] = 255
        draw_text(img, W, "16", x0 + 16, 468, (90, 95, 110, 255), 1)
        draw_text(img, W, "24", x0 + 96, 468, (90, 95, 110, 255), 1)
        # palette swatches
        pal = {"spectrum": ["#F26B4E", "#F5A23C", "#F5D061", "#4FC58E", "#5A9BEA"],
               "pulse-play": ["#FFBA55", "#EA7A36", "#FFFDF8"],
               "vinyl-note": ["#2E2D37", "#F0A24A", "#FAF6EE"]}[scheme]
        for k, hx in enumerate(pal):
            c = hexc(hx)
            fill_rect(img, W, x0 + 16 + k * 26, 496, 20, 20, (c[0], c[1], c[2], 255))
    write_png(OUT / "preview.png", W, bytes(img))


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    for scheme in SCHEMES:
        d = OUT / scheme
        d.mkdir(parents=True, exist_ok=True)
        cache = {}
        ico_entries = []
        for sz in ICO_SIZES:
            rgba = render_scheme(scheme, sz)
            cache[sz] = rgba
            ico_entries.append((sz, png_bytes(sz, rgba)))
            write_png(d / f"icon-{sz}.png", sz, rgba)
        write_ico(d / "icon.ico", ico_entries)
        write_png(d / "brand-logo.png", 192, render_scheme(scheme, 192))
        write_png(d / "tray_icon.png", 32, cache[32])
        write_png(d / "icon-512.png", 512, render_scheme(scheme, 512))
        (d / "icon.svg").write_text(svg_source(scheme), encoding="utf-8")
        print("generated", scheme)
    make_preview()
    print("preview done")


if __name__ == "__main__":
    main()
