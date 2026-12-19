#!/usr/bin/env python3
"""Build the RomTools layout diagrams (design/diagrams/*.html).

Renderer-backed: ia-map (tree specs), flow-unpack-repack (flow spec) via uiux-diagrams render_diagram.py.
Hand-authored: desktop-layout, android-layout (wireframes, callouts follow verify_svg conventions).
Every <svg> in every output file is run through verify_svg.verify().

Usage: python build_diagrams.py            (set UIUX_DIAGRAMS to the skill folder if not auto-found)
"""
from __future__ import annotations

import html
import json
import os
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
SKILL = Path(os.environ.get("UIUX_DIAGRAMS", Path.home() / ".claude/plugins/synced/7259d352-4597-4ef5-be38-008e37e5c92e_f920a0f5-e6e6-424c-8f2b-95a448531dc8/ui-ux-master/skills/uiux-diagrams"))
sys.path.insert(0, str(SKILL / "scripts"))
import render_diagram as rd  # noqa: E402
import verify_svg  # noqa: E402

# ------------------------------------------------------------------ D1 tokens (design/directions/D1.md)
LIGHT = dict(bg="#FFFFFF", panel="#F3F5F8", sunken="#EBEEF2", sel="#E4ECF7", text="#111A27", muted="#4B5767",
             faint="#5D6978", border="#D3D9E1", bstrong="#7A8596", primary="#1B365D", onprimary="#FFFFFF",
             focus="#2F67C8", segment="#7F8DA0", running="#1F5FBF", success="#1E7A3C", warning="#8A5A00",
             error="#B42318", page="#E3E7ED", ann="#111A27", annt="#FFFFFF")
DARK = dict(bg="#0F141B", panel="#131A23", sunken="#0B0F14", sel="#1C2A3D", text="#E3E8EF", muted="#A3AEBC",
            faint="#8592A3", border="#283241", bstrong="#5E6B80", primary="#9DBCEB", onprimary="#0B1A2E",
            focus="#6FA3F2", segment="#55637A", running="#6FA8FF", success="#4FBE73", warning="#E0A33A",
            error="#F2716A", page="#06090D", ann="#E3E8EF", annt="#0B1A2E")
FONT = "'IBM Plex Sans', 'Segoe UI', system-ui, sans-serif"
MONO = "'JetBrains Mono', Consolas, ui-monospace, monospace"


def vars_css(t: dict) -> str:
    return ";".join(f"--{k}:{v}" for k, v in t.items())


def renderer_override() -> str:
    """Map D1 roles onto the renderer's variables (both of its dark selectors)."""
    def m(t):
        return (f"--paper:{t['page']};--surface:{t['bg']};--ink:{t['text']};--muted:{t['muted']};--rule:{t['bstrong']};"
                f"--soft:{t['panel']};--accent:{t['primary']};--accent-soft:{t['sel']};--font:{FONT};--mono:{MONO}")
    return (f"<style>:root{{{m(LIGHT)}}}@media (prefers-color-scheme: dark){{:root:not([data-theme=light]){{{m(DARK)}}}}}"
            f":root[data-theme=dark]{{{m(DARK)}}}.node.tierc rect{{stroke-dasharray:1.5 3;stroke-width:2}}"
            f".legend i.tierb{{border-style:dashed}}.legend i.tierc{{border-radius:999px;border-style:dotted;border-width:2px}}</style>")


PAGE_CSS = f"""
:root{{{vars_css(LIGHT)};--font:{FONT};--mono:{MONO};color-scheme:light dark}}
@media (prefers-color-scheme: dark){{:root:not([data-theme=light]){{{vars_css(DARK)}}}}}
:root[data-theme=dark]{{{vars_css(DARK)}}}
*{{box-sizing:border-box}}
body{{margin:0;background:var(--page);color:var(--text);font:400 14px/1.5 var(--font)}}
main{{padding:32px 24px 56px;max-width:1720px;margin:0 auto}}
h1{{font-size:24px;font-weight:600;margin:0 0 4px}} h2{{font-size:17px;font-weight:600;margin:32px 0 4px}}
.sub{{color:var(--muted);margin:0 0 16px;max-width:90ch}}
figure{{margin:0 0 8px;overflow-x:auto;background:var(--page)}}
figure svg{{display:block}}
.key{{columns:2 420px;color:var(--text);font-size:13.5px;margin:8px 0 0;padding-left:28px}}
.key li{{margin:0 0 4px;break-inside:avoid}} .key b{{font-weight:600}}
.phones{{display:flex;flex-wrap:wrap;gap:8px 24px}} .phones figure{{flex:0 0 auto}}
figcaption{{font-size:13.5px;color:var(--text);max-width:524px;padding:0 0 0 8px}}
figcaption ol{{margin:6px 0 0;padding-left:22px}}
.note{{color:var(--muted);font-size:13px}}
a{{color:var(--primary)}}
svg text{{font-family:var(--font)}} svg .m{{font-family:var(--mono)}}
svg .edge path{{fill:none;stroke:var(--ann);stroke-width:1.25}}
"""


def esc(s) -> str:
    return html.escape(str(s), quote=True)


def c(name: str) -> str:
    return name if name.startswith("#") or name in ("none", "black") else f"var(--{name})"


# ------------------------------------------------------------------ SVG primitives
class Svg:
    def __init__(self, w: int, h: int, ox: int, oy: int):
        self.w, self.h, self.ox, self.oy = w, h, ox, oy
        self.body: list[str] = []      # frame content, drawn in frame coordinates (translated group)
        self.over: list[str] = []      # callouts, absolute coordinates (checked by verify_svg)
        self.n = 0

    def add(self, s: str):
        self.body.append(s)

    def rect(self, x, y, w, h, fill="none", stroke="none", rx=0, sw=1, dash=None, op=None):
        d = f' stroke-dasharray="{dash}"' if dash else ""
        o = f' opacity="{op}"' if op is not None else ""
        self.add(f'<rect x="{x:.1f}" y="{y:.1f}" width="{w:.1f}" height="{h:.1f}" rx="{rx}" fill="{c(fill)}" '
                 f'stroke="{c(stroke)}" stroke-width="{sw}"{d}{o}/>')

    def line(self, x1, y1, x2, y2, stroke="border", sw=1, dash=None):
        d = f' stroke-dasharray="{dash}"' if dash else ""
        self.add(f'<path d="M{x1:.1f},{y1:.1f} L{x2:.1f},{y2:.1f}" stroke="{c(stroke)}" stroke-width="{sw}" fill="none"{d}/>')

    def path(self, d, stroke="muted", sw=1.5, fill="none"):
        self.add(f'<path d="{d}" stroke="{c(stroke)}" stroke-width="{sw}" fill="{c(fill)}" stroke-linecap="round" stroke-linejoin="round"/>')

    def text(self, x, y, s, size=13, fill="text", w=400, mono=False, anchor="start"):
        if isinstance(s, str):
            body = esc(s)
        else:  # list of (text, is_mono)
            body = "".join(f'<tspan class="m">{esc(t)}</tspan>' if m else f"<tspan>{esc(t)}</tspan>" for t, m in s)
        cls = ' class="m"' if mono else ""
        self.add(f'<text x="{x:.1f}" y="{y:.1f}" font-size="{size}" font-weight="{w}" fill="{c(fill)}" '
                 f'text-anchor="{anchor}"{cls}>{body}</text>')

    # --- icons (Lucide-like placeholders, 1.5 stroke)
    def icon(self, x, y, s=16, col="muted"):
        self.rect(x + 1.5, y + 1.5, s - 3, s - 3, stroke=col, rx=3, sw=1.5)

    def lock(self, x, y, s=16, col="faint"):
        k = s / 16
        self.rect(x + 3 * k, y + 7 * k, 10 * k, 7.5 * k, stroke=col, rx=1.5, sw=1.5)
        self.path(f"M{x + 5 * k:.1f},{y + 7 * k:.1f} V{y + 4.8 * k:.1f} a{3 * k:.1f},{3 * k:.1f} 0 0 1 {6 * k:.1f},0 V{y + 7 * k:.1f}", col)

    def check(self, x, y, s=16, col="success"):
        k = s / 16
        self.add(f'<circle cx="{x + 8 * k:.1f}" cy="{y + 8 * k:.1f}" r="{6.5 * k:.1f}" fill="none" stroke="{c(col)}" stroke-width="1.5"/>')
        self.path(f"M{x + 5.2 * k:.1f},{y + 8.2 * k:.1f} l{2 * k:.1f},{2 * k:.1f} l{3.8 * k:.1f},{-4 * k:.1f}", col)

    def alert(self, x, y, s=16, col="warning"):
        k = s / 16
        self.path(f"M{x + 8 * k:.1f},{y + 2 * k:.1f} L{x + 14.5 * k:.1f},{y + 14 * k:.1f} H{x + 1.5 * k:.1f} Z", col)
        self.path(f"M{x + 8 * k:.1f},{y + 6.5 * k:.1f} V{y + 10 * k:.1f} M{x + 8 * k:.1f},{y + 12 * k:.1f} V{y + 12.2 * k:.1f}", col)

    def loader(self, x, y, s=16, col="running"):
        k = s / 16
        self.add(f'<circle cx="{x + 8 * k:.1f}" cy="{y + 8 * k:.1f}" r="{6 * k:.1f}" fill="none" stroke="{c(col)}" '
                 f'stroke-width="1.5" stroke-dasharray="{3 * k:.1f} {2.3 * k:.1f}"/>')

    def stop(self, x, y, s=16, col="text"):
        k = s / 16
        self.add(f'<circle cx="{x + 8 * k:.1f}" cy="{y + 8 * k:.1f}" r="{6.5 * k:.1f}" fill="none" stroke="{c(col)}" stroke-width="1.5"/>')
        self.rect(x + 5.5 * k, y + 5.5 * k, 5 * k, 5 * k, stroke=col, sw=1.5, rx=0.5)

    def chevron(self, x, y, s=16, col="muted", down=True):
        k = s / 16
        if down:
            self.path(f"M{x + 4 * k:.1f},{y + 6 * k:.1f} l{4 * k:.1f},{4 * k:.1f} l{4 * k:.1f},{-4 * k:.1f}", col)
        else:
            self.path(f"M{x + 6 * k:.1f},{y + 4 * k:.1f} l{4 * k:.1f},{4 * k:.1f} l{-4 * k:.1f},{4 * k:.1f}", col)

    def close(self, x, y, s=16, col="muted"):
        k = s / 16
        self.path(f"M{x + 4 * k:.1f},{y + 4 * k:.1f} l{8 * k:.1f},{8 * k:.1f} M{x + 12 * k:.1f},{y + 4 * k:.1f} l{-8 * k:.1f},{8 * k:.1f}", col)

    def folder(self, x, y, s=16, col="muted"):
        k = s / 16
        self.path(f"M{x + 1.5 * k:.1f},{y + 4 * k:.1f} h{4.5 * k:.1f} l{1.5 * k:.1f},{1.5 * k:.1f} h{7 * k:.1f} v{8.5 * k:.1f} h{-13 * k:.1f} Z", col)

    # --- components
    def badge(self, x, y, label, size=11, h=18):
        w = len(label) * size * 0.6 + 12
        self.rect(x, y, w, h, stroke="bstrong", rx=2)
        self.text(x + w / 2, y + h / 2 + size * 0.36, label, size, "muted", 500, mono=True, anchor="middle")
        return w

    def button(self, x, y, w, h, label, kind="secondary", size=13, icon=None):
        fill, stroke, col = {"primary": ("primary", "primary", "onprimary"), "secondary": ("none", "bstrong", "text"),
                             "disabled": ("none", "border", "faint")}[kind]
        self.rect(x, y, w, h, fill=fill, stroke=stroke, rx=4)
        tx = x + w / 2
        if icon:
            isz = 16 if h < 40 else 20
            tw = len(label) * size * 0.56 + isz + 8
            ix = x + (w - tw) / 2
            getattr(self, icon)(ix, y + (h - isz) / 2, isz, col)
            tx = ix + isz + 8 + (tw - isz - 8) / 2
        self.text(tx, y + h / 2 + size * 0.36, label, size, col, 600, anchor="middle")

    def blocks(self, x, y, w, h, n, done, frac):
        bw = (w - (n - 1) * 2) / n
        for i in range(n):
            bx = x + i * (bw + 2)
            if i < done:
                self.rect(bx, y, bw, h, fill="running", rx=2)
            elif i == done:
                self.rect(bx + 0.5, y + 0.5, bw - 1, h - 1, stroke="running", rx=2)
                self.rect(bx, y, bw * frac, h, fill="running", rx=2)
            else:
                self.rect(bx + 0.5, y + 0.5, bw - 1, h - 1, stroke="bstrong", rx=2)

    def segments(self, x, y, w, h, sizes, done, frac, minw=6):
        n = len(sizes)
        avail = w - 2 * (n - 1)
        ws = [max(minw, s / sum(sizes) * avail) for s in sizes]
        big = max(range(n), key=lambda k: ws[k])
        ws[big] -= sum(ws) - avail  # tiny partitions borrow width from the largest (D1)
        xs, cx = [], x
        for i, sw_ in enumerate(ws):
            xs.append(cx)
            if i < done:
                self.rect(cx, y, sw_, h, fill="running", rx=2)
            elif i == done:
                self.rect(cx + 0.5, y + 0.5, sw_ - 1, h - 1, stroke="running", rx=2)
                self.rect(cx, y, sw_ * frac, h, fill="running", rx=2)
            else:
                self.rect(cx + 0.5, y + 0.5, sw_ - 1, h - 1, stroke="bstrong", rx=2)
            cx += sw_ + 2
        return xs, ws

    def checkbox(self, x, y, on, s=18):
        if on:
            self.rect(x, y, s, s, fill="primary", rx=2)
            self.path(f"M{x + s * .25:.1f},{y + s * .52:.1f} l{s * .18:.1f},{s * .18:.1f} l{s * .34:.1f},{-s * .38:.1f}", "onprimary", 2)
        else:
            self.rect(x + .75, y + .75, s - 1.5, s - 1.5, stroke="bstrong", rx=2, sw=1.5)

    def radio(self, x, y, on, r=10):
        self.add(f'<circle cx="{x}" cy="{y}" r="{r - .75}" fill="none" stroke="{c("primary" if on else "bstrong")}" stroke-width="1.5"/>')
        if on:
            self.add(f'<circle cx="{x}" cy="{y}" r="{r / 2}" fill="{c("primary")}"/>')

    def target48(self, x, y, w, h, side="left"):
        """Dashed touch-target marker plus its size label in the frame margin."""
        self.rect(x, y, w, h, stroke="ann", sw=1.25, dash="4 3")
        lx = self.ox - 6 if side == "left" else self.ox + self.w + 6  # margin is outside the clip, so draw in the overlay
        self.over.append(f'<text x="{lx:.1f}" y="{self.oy + y + h / 2 + 4:.1f}" font-size="11" font-weight="600" fill="var(--ann)" '
                         f'text-anchor="{"end" if side == "left" else "start"}">{int(h)}dp</text>')

    # --- callouts (verify_svg nodes) in absolute coordinates; target in frame coordinates
    def callout(self, cx, cy, tx, ty):
        self.n += 1
        n = self.n
        w = 24 if n < 10 else 30
        ax, ay = tx + self.ox, ty + self.oy
        self.over.append(f'<g class="edge" data-from="c{n}" data-to="t{n}"><path d="M{cx:.1f},{cy:.1f} L{ax:.1f},{ay:.1f}"/></g>'
                         f'<circle cx="{ax:.1f}" cy="{ay:.1f}" r="3" fill="var(--ann)"/>')
        self.over.append(f'<g class="node callout" data-id="c{n}"><rect x="{cx - w / 2:.1f}" y="{cy - 12:.1f}" width="{w}" height="24" '
                         f'rx="12" fill="var(--ann)"/><text class="label" x="{cx:.1f}" y="{cy + 4.5:.1f}" font-size="12" '
                         f'font-weight="600" fill="var(--annt)" text-anchor="middle">{n}</text></g>')

    def svg(self, title: str, desc: str, frame_rx=0) -> str:
        W, H = self.w + 2 * self.ox, self.h + 2 * self.oy
        return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {H}" width="{W}" height="{H}" role="img" '
                f'aria-labelledby="t-{id(self)} d-{id(self)}"><title id="t-{id(self)}">{esc(title)}</title>'
                f'<desc id="d-{id(self)}">{esc(desc)}</desc>'
                f'<g transform="translate({self.ox},{self.oy})"><clipPath id="clip-{id(self)}"><rect width="{self.w}" height="{self.h}" rx="{frame_rx}"/></clipPath>'
                f'<g clip-path="url(#clip-{id(self)})">' + "".join(self.body) + "</g>"
                f'<rect width="{self.w}" height="{self.h}" rx="{frame_rx}" fill="none" stroke="var(--bstrong)" stroke-width="1"/></g>'
                + "".join(self.over) + "</svg>")


def page(title: str, sub: str, body: str) -> str:
    return (f'<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">'
            f'<title>{esc(title)}</title><style>{PAGE_CSS}</style></head><body><main>'
            f'<p class="note"><a href="index.html">RomTools diagrams</a></p><h1>{esc(title)}</h1><p class="sub">{sub}</p>{body}</main></body></html>')


def key(items: list[str]) -> str:
    return '<ol class="key">' + "".join(f"<li>{i}</li>" for i in items) + "</ol>"


# ------------------------------------------------------------------ desktop
def desk_chrome(s: Svg, build: str, nav_sel: int, footer_running: bool):
    W, H = s.w, s.h
    s.rect(0, 0, W, H, fill="bg")
    s.rect(0, 0, W, 32, fill="panel"); s.line(0, 32, W, 32)
    s.text(12, 21, "RomTools", 12, "muted", 500)
    for i, kind in enumerate(("min", "max", "x")):
        x = W - 46 * (3 - i) + 15
        if kind == "min":
            s.line(x, 16, x + 16, 16, "muted", 1.25)
        elif kind == "max":
            s.rect(x + 3, 10, 11, 11, stroke="muted", sw=1.25)
        else:
            s.close(x, 8, 16)
    # sidebar
    s.rect(0, 32, 220, 844, fill="panel"); s.line(220, 32, 220, 876)
    s.rect(8, 40, 204, 44, fill="bg", stroke="bstrong", rx=4)
    s.text(16, 56, "Project", 11, "faint")
    s.text(16, 75, "miui_alioth", 13, "text", 500, mono=True)
    s.chevron(188, 54)
    for i, name in enumerate(["Workspace", "Firmware", "Partitions", "Containers", "Boot", "Metadata & Scripts"]):
        y = 100 + i * 30
        if i == nav_sel:
            s.rect(4, y, 212, 28, fill="sel", rx=4)
        s.icon(16, y + 6, 16, "primary" if i == nav_sel else "muted")
        s.text(40, y + 18.5, name, 13, "text", 600 if i == nav_sel else 400)
        s.text(208, y + 18.5, f"Ctrl+{i + 1}", 11, "faint", anchor="end")
    s.line(0, 784, 220, 784)
    if footer_running:
        s.text(16, 804, [("Unpacking ", False), ("vendor.img", True)], 12, "text", 500)
        s.rect(16, 812, 188, 8, fill="bg")
        s.blocks(16, 812, 188, 8, 16, 6, 0.5)
        s.text(16, 836, "0.46 / 1.12 GiB · 00:07 left", 11, "faint", mono=True)
    else:
        s.text(16, 812, "No operation running", 12, "faint")
    s.icon(16, 852, 16)
    s.text(40, 864.5, "Settings", 13)
    # status bar
    s.rect(0, 876, W, 24, fill="panel"); s.line(0, 876, W, 876)
    path = "D:\\RomTools" if build.startswith("Windows") else "/home/dev/RomTools"
    free = "41.20" if build.startswith("Windows") else "61.80"
    s.text(12, 892, [("Workspace  ", False), (path, True), (f"  ·  {free} GiB free", True)], 11, "muted")
    s.text(W - 12, 892, f"{build} · sample data", 11, "faint", anchor="end")


def list_row(s: Svg, y, name, badge, size, status=None, sel=False, folder=False, x0=220, x1=1080):
    if sel:
        s.rect(x0, y, x1 - x0, 28, fill="sel")
    s.line(x0, y + 28, x1, y + 28)
    (s.folder if folder else s.icon)(236, y + 6, 16)
    s.text(260, y + 18.5, name, 13, "text", 500, mono=True)
    s.badge(600, y + 5, badge)
    s.text(860, y + 18.5, size, 13, "text", 500, mono=True, anchor="end")
    if status == "Running":
        s.loader(884, y + 6); s.text(906, y + 18.5, "Running", 13, "running")
    elif status == "Done":
        s.check(884, y + 6); s.text(906, y + 18.5, "Done", 13, "success")


def desktop_frame1() -> str:
    s = Svg(1440, 900, 64, 28)
    desk_chrome(s, "Windows build", 0, True)
    # main toolbar
    s.line(220, 72, 1080, 72)
    s.text(236, 58, "Workspace", 18, "text", 600)
    s.text(336, 57, "D:\\RomTools\\miui_alioth", 12, "faint", mono=True)
    s.button(880, 38, 100, 28, "Open folder")
    s.button(988, 38, 80, 28, "Import", "primary")
    # list header
    s.line(220, 100, 1080, 100)
    for x, t, a in ((260, "Name", "start"), (600, "Type", "start"), (860, "Size", "end"), (884, "Status", "start")):
        s.text(x, 90, t, 12, "muted", 500, anchor=a)
    y = 100
    sections = [
        ("Input", "input/ · 8 items", [("ota.zip", "payload", "4.87 GiB", None), ("boot.img", "boot", "96.00 MiB", None),
                                        ("dtbo.img", "raw", "8.00 MiB", None), ("odm.img", "erofs", "412.00 MiB", None),
                                        ("product.img", "erofs", "2.04 GiB", None), ("system.img", "ext4", "3.21 GiB", "sel"),
                                        ("system_ext.img", "erofs", "1.18 GiB", None), ("vendor.img", "erofs", "1.12 GiB", None)], False),
        ("Partition folders", "3 items", [("boot/boot/", "boot", "41.20 MiB", None), ("product/", "erofs", "2.31 GiB", None),
                                          ("vendor/", "erofs", "0.46 GiB", "Running")], True),
        ("Output", "output/ · 1 item", [("boot.img", "boot", "96.00 MiB", "Done")], False),
    ]
    for title, meta, rows, folder in sections:
        s.text(236, y + 19, title, 12, "muted", 500)
        s.text(236 + len(title) * 6.8 + 10, y + 19, meta, 12, "faint", mono=True)
        s.line(220, y + 28, 1080, y + 28)
        y += 28
        for name, b, size, st in rows:
            list_row(s, y, name, b, size, None if st == "sel" else st, sel=st == "sel", folder=folder)
            y += 28
    # inspector
    s.line(1080, 32, 1080, 640)
    s.text(1096, 60, "system.img", 15, "text", 500, mono=True)
    s.badge(1196, 46, "ext4")
    s.text(1096, 80, "Detected from header: ext4 filesystem, raw image", 12, "muted")
    for i, (k, v) in enumerate((("Size", "3.21 GiB"), ("Bytes", "3 446 669 312 B"), ("Block size", "4096 B"), ("Last mounted", "/"))):
        s.text(1096, 106 + i * 22, k, 12, "muted")
        s.text(1200, 106 + i * 22, v, 13, "text", 500, mono=True)
    s.line(1080, 188, 1440, 188)
    s.text(1096, 212, "Operations", 15, "text", 600)
    s.text(1424, 212, "valid for ext4", 11, "faint", anchor="end")
    s.loader(1096, 224, 16, "faint")
    s.text(1118, 236.5, [("Run waits for Unpack to folder · ", False), ("vendor.img", True)], 11, "faint")
    ops = [("Unpack to folder", "Write system/ and config/system_*", None),
           ("Convert filesystem", "Build step needs mkfs.erofs · Works in the Linux build", "lock"),
           ("Rebuild ext4", "Rewrite the image with fresh metadata", None),
           ("Raw → sparse", "Android sparse image in output/", None),
           ("Raw → dat.br", "new.dat.br + transfer.list in output/", None),
           ("Raw → sparsechunk", "*_sparsechunk.N set in output/", None),
           ("Zstd compress", "system.img.zst in output/", None),
           ("Mount", "Needs Linux with root (loop devices) · Linux build only", "lock")]
    for i, (name, desc, lock) in enumerate(ops):
        y = 248 + i * 44
        s.line(1080, y + 44, 1440, y + 44)
        if lock:
            s.lock(1096, y + 6)
            s.text(1120, y + 18, name, 13, "faint", 600)
            s.text(1120, y + 35, desc, 11, "faint")
        else:
            s.icon(1096, y + 6)
            s.text(1120, y + 18, name, 13, "text", 600)
            s.text(1120, y + 35, desc, 11, "muted")
            s.button(1368, y + 8, 56, 28, "Run", "disabled")
    # dock
    s.rect(220, 640, 1220, 236, fill="bg"); s.line(220, 640, 1440, 640, "bstrong")
    s.rect(806, 643, 48, 3, fill="border", rx=1.5)
    s.text(236, 664, "Current", 13, "text", 600); s.line(236, 671, 288, 671, "primary", 2)
    s.text(308, 664, "History", 13, "muted")
    s.button(1236, 648, 100, 28, "Cancel", icon="stop")
    s.button(1344, 648, 80, 28, "Hide log")
    s.text(236, 700, [("Unpack to folder  ", False), ("vendor.img", True)], 15, "text", 600)
    s.loader(440, 688); s.text(462, 700.5, "Running", 13, "running")
    s.text(536, 700.5, "Elapsed 00:38", 12, "faint", mono=True)
    s.blocks(236, 712, 1188, 14, 64, 26, 0.3)
    s.text(236, 746, [("Extracting files (2/3)  ", False), ("0.46 / 1.12 GiB · 96.10 MiB/s · 00:07 left", True)], 13)
    s.text(1424, 746, "Copy all · Open log file", 12, "primary", 500, anchor="end")
    s.rect(236, 756, 1188, 112, fill="sunken")
    logs = [("14:02:09", "INFO", "Detected erofs image vendor.img (1.12 GiB) by superblock magic"),
            ("14:02:09", "INFO", "Output folder vendor/ · metadata config/vendor_fs_config, config/vendor_file_contexts"),
            ("14:02:10", "INFO", "Stage 1/3 · read superblock and inode table"),
            ("14:02:11", "INFO", "Stage 2/3 · extracting 4 812 files"),
            ("14:02:44", "WARN", "2 case collisions on NTFS · renamed copies listed in log")]
    for i, (t, lv, msg) in enumerate(logs):
        yy = 774 + i * 20
        s.text(248, yy, t, 12, "faint", mono=True)
        s.text(320, yy, lv, 12, "warning" if lv == "WARN" else "muted", mono=True)
        s.text(368, yy, msg, 12, "text", mono=True)
    # callouts
    L, R = 32, 64 + 1440 + 32
    s.callout(L, 28 + 62, 8, 62)                     # 1 project switcher
    s.callout(L, 28 + 160, 4, 160)                   # 2 destinations
    s.callout(64 + 228, 14, 228, 114)                # 3 sections
    s.callout(64 + 740, 14, 740, 86)                 # 4 badge + size columns
    s.callout(R, 28 + 64, 1424, 64)                  # 5 inspector header
    s.callout(R, 28 + 268, 1424, 270)                # 6 op rows
    s.callout(R, 28 + 314, 1424, 316)                # 7 disabled row
    s.callout(R, 28 + 719, 1424, 719)                # 8 dock / extent bar
    s.callout(R, 28 + 812, 1424, 812)                # 9 log
    s.callout(L, 28 + 816, 4, 816)                   # 10 sidebar footer
    s.callout(R, 28 + 888, 1436, 888)                # 11 status bar
    return s.svg("RomTools desktop, Workspace view, 1440 by 900",
                 "Sidebar with project switcher and six destinations, Workspace list of input, partition folders and output, "
                 "inspector for system.img with valid operations, and the operation dock with the 64-block extent bar and log.")


def desktop_frame2() -> str:
    s = Svg(1440, 900, 64, 28)
    desk_chrome(s, "Linux build", 2, False)
    s.line(220, 72, 1440, 72)
    s.text(236, 58, "Partitions", 18, "text", 600)
    s.text(336, 57, "Work on one partition's filesystem", 12, "muted")
    groups = [("Unpack", [("Unpack to folder", "ext4, erofs or f2fs image → <partition>/ + config/", None)]),
              ("Repack", [("Repack as ext4", "Partition folder → output/<partition>.img", "sel"),
                          ("Repack as erofs", "mkfs.erofs not found · Settings › Tools", "lock"),
                          ("Repack as f2fs", "Partition folder → output/<partition>.img", None)]),
              ("Convert", [("Convert filesystem", "6 pairs between ext4, erofs and f2fs → output/", None),
                           ("Rebuild ext4", "Rewrite an ext4 image with fresh metadata", None)]),
              ("Mount", [("Mount / umount / resize", "Loop-mount an image to edit it in place", None)])]
    y = 80
    for g, rows in groups:
        s.text(236, y + 20, g, 12, "muted", 500)
        y += 28
        for name, desc, st in rows:
            if st == "sel":
                s.rect(220, y, 1220, 44, fill="sel")
            s.line(220, y + 44, 1440, y + 44)
            if st == "lock":
                s.lock(236, y + 6); s.text(260, y + 18, name, 13, "faint", 600); s.text(260, y + 35, desc, 11, "faint")
            else:
                s.icon(236, y + 6); s.text(260, y + 18, name, 13, "text", 600); s.text(260, y + 35, desc, 11, "muted")
                s.button(800, y + 8, 56, 28, "Run")
            y += 44
    s.rect(220, 848, 1220, 28, fill="panel"); s.line(220, 848, 1440, 848)
    s.text(236, 866, "No operation running · History", 12, "faint")
    s.rect(0, 32, 880, 844, fill="black", op=0.38)   # scrim
    # sheet
    X, R = 880, 1416
    s.rect(X, 32, 560, 844, fill="bg"); s.line(X, 32, X, 876, "bstrong")
    s.text(904, 68, [("Repack ", False), ("system/", True), (" as ext4", False)], 18, "text", 600)
    s.close(1400, 54)
    s.text(904, 100, "Input", 12, "muted", 500)
    s.rect(904, 108, 512, 32, fill="sunken")
    s.folder(912, 116); s.text(936, 129, "system/", 13, "text", 500, mono=True)
    s.text(R - 8, 129, "2.94 GiB · 4 812 files", 12, "faint", mono=True, anchor="end")
    s.text(904, 156, "config/system_fs_config · config/system_file_contexts", 11, "faint", mono=True)
    s.text(904, 184, "Filesystem", 12, "muted", 500)
    for i, (fs, st) in enumerate((("ext4", "sel"), ("erofs", "lock"), ("f2fs", None))):
        x = 904 + i * 172
        s.rect(x, 192, 168, 28, fill="sel" if st == "sel" else "none", stroke="primary" if st == "sel" else "bstrong", rx=4,
               sw=1.5 if st == "sel" else 1)
        if st == "lock":
            s.lock(x + 58, 198, 16, "faint"); s.text(x + 80, 210.5, fs, 13, "faint", 500, mono=True)
        else:
            s.text(x + 84, 210.5, fs, 13, "text", 600 if st else 400, mono=True, anchor="middle")
    s.text(904, 238, "erofs: mkfs.erofs not found · Settings › Tools", 11, "faint")
    s.text(904, 266, "Size", 12, "muted", 500)
    modes = (("Same as original", "3.21 GiB"), ("Fit contents", "3.02 GiB"), ("Contents + free", "3.52 GiB"), ("Manual", "≥ 3.02 GiB"))
    for i, (m, v) in enumerate(modes):
        x = 904 + i * 129
        on = i == 2
        s.rect(x, 274, 125, 48, fill="sel" if on else "none", stroke="primary" if on else "bstrong", rx=4, sw=1.5 if on else 1)
        s.text(x + 62.5, 293, m, 12, "text", 600 if on else 400, anchor="middle")
        s.text(x + 62.5, 312, v, 13, "text", 500, mono=True, anchor="middle")
    s.text(904, 352, "Extra free space", 13)
    s.rect(1020, 336, 80, 28, fill="sunken", stroke="bstrong", rx=4)
    s.text(1090, 354.5, "512", 13, "text", 500, mono=True, anchor="end")
    s.text(1108, 354.5, "MiB", 12, "faint")
    s.text(R, 354.5, "image 3.52 GiB", 13, "text", 500, mono=True, anchor="end")
    s.text(904, 394, "Metadata check", 12, "muted", 500)
    s.alert(904, 406); s.text(928, 418.5, "3 files have no fs_config / file_contexts entry", 13)
    s.button(1296, 402, 120, 28, "Auto-generate")
    s.text(928, 440, "Show files · continue anyway", 12, "primary", 500)
    s.text(904, 474, "Destination", 12, "muted", 500)
    s.rect(904, 482, 512, 28, fill="sunken")
    s.text(912, 500.5, "/home/dev/RomTools/miui_alioth/output/system.img", 12, "text", mono=True)
    s.text(R - 8, 500.5, "Open", 12, "primary", 500, anchor="end")
    s.text(904, 538, "Pre-flight", 12, "muted", 500)
    for i, t in enumerate(([("Free space: needs ", False), ("3.52 GiB", True), (", ", False), ("61.80 GiB", True), (" available", False)],
                           [("output/system.img", True), (" does not exist yet", False)],
                           [("make_ext4fs", True), (" and ", False), ("e2fsdroid", True), (" found", False)],
                           "No other operation running")):
        yy = 548 + i * 26
        s.check(904, yy); s.text(928, yy + 12.5, t, 13)
    s.rect(X + 1, 828, 559, 48, fill="panel"); s.line(X, 828, 1440, 828)
    s.text(904, 856, "Esc closes this sheet", 11, "faint")
    s.button(1236, 838, 80, 28, "Close")
    s.button(1324, 838, 92, 28, "Repack", "primary")
    L, Rm = 32, 64 + 1440 + 32
    s.callout(L, 28 + 100, 228, 100)        # 1 tool page groups
    s.callout(L, 28 + 700, 228, 246)        # 2 disabled-with-reason row (Linux, tool missing)
    s.callout(Rm, 28 + 62, 1424, 62)        # 3 sheet title
    s.callout(Rm, 28 + 124, 1424, 124)      # 4 input
    s.callout(Rm, 28 + 206, 1424, 206)      # 5 filesystem picker
    s.callout(Rm, 28 + 298, 1424, 298)      # 6 size modes
    s.callout(Rm, 28 + 412, 1424, 416)      # 7 metadata check
    s.callout(Rm, 28 + 496, 1424, 496)      # 8 destination
    s.callout(Rm, 28 + 590, 1424, 590)      # 9 pre-flight
    s.callout(Rm, 28 + 852, 1424, 852)      # 10 footer
    return s.svg("RomTools desktop, Partitions tool page with the Repack ext4 sheet open (Linux build)",
                 "Tool-first rows with one disabled-with-reason row; the right sheet shows input, filesystem picker, "
                 "four size modes with computed sizes, metadata check, destination, pre-flight and Run.")


def disabled_variants() -> str:
    s = Svg(1000, 168, 8, 8)
    s.rect(0, 0, 1000, 168, fill="bg")
    rows = [("Windows / Android build, Tier B", "Repack as erofs", "Needs mkfs.erofs · Works in the Linux build"),
            ("Linux build, tool missing", "Repack as erofs", "mkfs.erofs not found · Settings › Tools"),
            ("Windows / Android build, Tier C", "Mount", "Needs Linux with root (loop devices) · Linux build only")]
    s.rect(0, 0, 260, 168, fill="panel"); s.line(260, 0, 260, 168)
    for i, (ctx, name, reason) in enumerate(rows):
        y = 8 + i * 52
        s.text(16, y + 28, ctx, 12, "muted", 500)
        s.lock(276, y + 8); s.text(300, y + 20, name, 13, "faint", 600); s.text(300, y + 38, reason, 11, "faint")
        if i < 2:
            s.line(0, y + 52, 1000, y + 52)
    return s.svg("Disabled-with-reason row, three variants",
                 "Same row in three contexts: Tier B on Windows or Android, Tier B on Linux with the tool missing, Tier C.")


def build_desktop() -> list[str]:
    svgs = [desktop_frame1(), desktop_frame2(), disabled_variants()]
    body = (f"<h2>Frame 1 · Workspace, file selected, operation running (Windows build)</h2><figure>{svgs[0]}</figure>"
            + key(["<b>Project switcher</b> at the top of the sidebar: New / Open / Delete. Every screen is scoped to this project.",
                   "<b>Destinations</b>: Workspace (home) plus 5 tool pages, Ctrl+1…6. Projects is not a destination.",
                   "<b>Workspace sections</b>: Input (<code>input/</code>), Partition folders, Output (<code>output/</code>).",
                   "<b>Type badge + size</b>: lowercase mono badge from the header, IEC sizes right-aligned in mono.",
                   "<b>Inspector</b>: detected type, exact bytes and header facts for the selected item.",
                   "<b>Operation rows</b>: only operations valid for ext4, each with a one-line result and Run. Run waits while another operation runs (A2).",
                   "<b>Disabled-with-reason row</b>: lock icon, greyed, still focusable; reason in the form “Needs … · Works in …”.",
                   "<b>Operation dock</b>: stage, the 64-block extent bar for a single-image operation, bytes, throughput, ETA, Cancel in place.",
                   "<b>Log</b>: mono lines on the sunken pane; Copy all / Open log file; saved to <code>logs/</code>. Ctrl+L hides it.",
                   "<b>Sidebar footer</b>: compact progress, then Settings pinned at the bottom.",
                   "<b>Status bar</b>: workspace root in mono, free space, which build is running."])
            + f"<h2>Frame 2 · Tool-first: Partitions page, Repack ext4 sheet open (Linux build)</h2>"
            f'<p class="sub">Repack ext4 runs only in the Linux build. On Windows and Android this row reads “Needs make_ext4fs/e2fsdroid · Works in the Linux build”.</p>'
            f"<figure>{svgs[1]}</figure>"
            + key(["<b>Tool page</b>: grouped operation rows (no card grid); each row opens the same Operation sheet as file-first.",
                   "<b>Disabled-with-reason row</b> on Linux with a tool missing: the reason links to Settings › Tools.",
                   "<b>Sheet title</b> names the operation and its input. Esc closes the sheet and never cancels an operation.",
                   "<b>Input</b> pre-filled, with the metadata files it will read.",
                   "<b>Filesystem picker</b> defaults to the original filesystem; an unavailable choice is disabled with its reason.",
                   "<b>Size mode</b>: four segments, each showing its computed size. Manual shows its minimum.",
                   "<b>Metadata check</b>: missing fs_config / file_contexts entries; Auto-generate or continue.",
                   "<b>Destination</b> is read-only, shown in full, with Open.",
                   "<b>Pre-flight</b>: space, overwrite, requirements, no other operation. Run stays disabled until all pass.",
                   "<b>Footer</b>: Close, and one primary verb button (Repack)."])
            + f"<h2>Disabled-with-reason row, by build</h2><figure>{svgs[2]}</figure>")
    out = HERE / "desktop-layout.html"
    out.write_text(page("What does the RomTools desktop window hold, and where?",
                        "1440 × 900 wireframes in the D1 Workbench Ledger tokens (follows the OS theme). Notice the loop: "
                        "pick a file on the left, read its valid operations on the right, watch the extent bar in the dock. "
                        "All file names, sizes and paths are sample data.", body), encoding="utf-8")
    return [str(out)]


# ------------------------------------------------------------------ android
PW, PH = 412, 915


def phone(title_rows=True) -> Svg:
    s = Svg(PW, PH, 56, 24)
    s.rect(0, 0, PW, PH, fill="bg")
    s.rect(0, 0, PW, 24, fill="panel")
    s.text(16, 17, "14:02", 12, "text", 500)
    s.rect(372, 8, 22, 10, stroke="text", rx=2); s.rect(374, 10, 14, 6, fill="text")
    return s


def appbar(s: Svg, title="miui_alioth", action=None):
    s.rect(0, 24, PW, 64, fill="panel"); s.line(0, 88, PW, 88)
    s.text(16, 63, title, 20, "text", 500, mono=True)
    s.chevron(16 + len(title) * 12 + 6, 46, 20, "muted")
    if action:
        s.icon(352, 46, 20, "text")


def strip(s: Svg):
    s.rect(0, 779, PW, 56, fill="bg"); s.line(0, 779, PW, 779, "bstrong")
    s.text(16, 799, [("Unpack all · ", False), ("vendor 4/17", True)], 13, "text", 500)
    s.text(372, 799, "01:12 left", 13, "faint", mono=True, anchor="end")
    s.chevron(376, 786, 20, "muted", down=False)
    s.blocks(16, 811, 356, 10, 32, 14, 0.5)


def bottomnav(s: Svg, sel: int):
    s.rect(0, 835, PW, 80, fill="panel"); s.line(0, 835, PW, 835)
    for i, n in enumerate(["Workspace", "Firmware", "Partitions", "Containers", "More"]):
        cx = PW / 5 * i + PW / 10
        if i == sel:
            s.rect(cx - 28, 845, 56, 30, fill="sel", rx=4)
        s.icon(cx - 10, 850, 20, "primary" if i == sel else "muted")
        s.text(cx, 894, n, 12, "text", 600 if i == sel else 400, anchor="middle")


def a_row(s: Svg, y, name, badge, size, folder=False):
    (s.folder if folder else s.icon)(16, y + 14, 20)
    s.text(48, y + 29, name, 14, "text", 500, mono=True)
    s.badge(196, y + 13, badge, 12, 22)
    s.text(396, y + 29, size, 14, "text", 500, mono=True, anchor="end")
    s.line(0, y + 48, PW, y + 48)


def section(s: Svg, y, t, meta):
    s.text(16, y + 21, t, 13, "muted", 500)
    s.text(16 + len(t) * 7.4 + 8, y + 21, meta, 12, "faint", mono=True)


def a_workspace() -> Svg:
    s = phone(); appbar(s, action=True)
    s.folder(16, 98, 16, "faint")
    s.text(38, 111, "/storage/emulated/0/RomTools/miui_alioth", 12, "faint", mono=True)
    y = 124
    for t, meta, rows, fold in (("Input", "6", [("ota.zip", "payload", "4.87 GiB"), ("boot.img", "boot", "96.00 MiB"),
                                                ("product.img", "erofs", "2.04 GiB"), ("system.img", "ext4", "3.21 GiB"),
                                                ("system_ext.img", "erofs", "1.18 GiB"), ("vendor.img", "erofs", "1.12 GiB")], False),
                                ("Partition folders", "1", [("product/", "erofs", "2.31 GiB")], True),
                                ("Output", "1", [("boot.img", "boot", "96.00 MiB")], False)):
        section(s, y, t, meta); y += 32
        for r in rows:
            a_row(s, y, *r, folder=fold); y += 48
    strip(s); bottomnav(s, 0)
    s.target48(0, 124 + 32 + 3 * 48, PW, 48)
    s.callout(56 + PW + 28, 24 + 56, 170, 56)          # 1 switcher
    s.callout(56 + PW + 28, 24 + 110, 396, 106)        # 2 path
    s.callout(56 + PW + 28, 24 + 324, 396, 324)        # 3 row
    s.callout(56 + PW + 28, 24 + 805, 396, 805)        # 4 strip
    s.callout(56 + PW + 28, 24 + 875, 396, 875)        # 5 nav
    return s


def a_sheet() -> Svg:
    s = phone(); appbar(s, action=True)
    for i in range(6):
        a_row(s, 124 + i * 48, ("ota.zip", "boot.img", "product.img", "system.img", "system_ext.img", "vendor.img")[i],
              ("payload", "boot", "erofs", "ext4", "erofs", "erofs")[i], ("4.87 GiB", "96.00 MiB", "2.04 GiB", "3.21 GiB", "1.18 GiB", "1.12 GiB")[i])
    s.rect(0, 0, PW, PH, fill="black", op=0.45)
    s.rect(0, 112, PW, 820, fill="bg", stroke="border", rx=6)
    s.rect(190, 122, 32, 4, fill="bstrong", rx=2)
    s.text(16, 160, "Unpack payload", 20, "text", 600)
    s.text(16, 184, "ota.zip · full OTA · 17 partitions · 8.67 GiB", 13, "faint", mono=True)
    for i, (t, on) in enumerate((("Unpack all", False), ("Unpack selected", True))):
        x = 16 + i * 192
        s.rect(x, 200, 188, 48, fill="sel" if on else "none", stroke="primary" if on else "bstrong", rx=4, sw=1.5 if on else 1)
        s.text(x + 94, 229, t, 14, "text", 600 if on else 400, anchor="middle")
    s.text(16, 280, "Partitions", 13, "muted", 500)
    s.text(396, 280, "All · None", 14, "primary", 500, anchor="end")
    parts = (("system", "3.21 GiB", True), ("system_ext", "1.18 GiB", True), ("product", "2.04 GiB", True), ("vendor", "1.12 GiB", True),
             ("odm", "412.00 MiB", False), ("boot", "96.00 MiB", True))
    y = 292
    for n, sz, on in parts:
        s.checkbox(19, y + 15, on)
        s.text(52, y + 29, n, 14, "text", 500, mono=True)
        s.text(396, y + 29, sz, 14, "text", 500, mono=True, anchor="end")
        s.line(0, y + 48, PW, y + 48); y += 48
    s.text(52, y + 29, "11 more partitions", 14, "muted"); s.chevron(372, y + 14, 20); y += 48
    s.text(16, y + 24, [("Selected ", False), ("7.64 GiB", True), (" of ", False), ("41.20 GiB", True), (" free", False)], 14)
    s.rect(16, y + 36, 380, 16, stroke="bstrong", rx=2)
    s.rect(16, y + 36, 380 * 7.64 / 41.2, 16, fill="primary", rx=2)
    y += 72
    s.text(16, y + 16, "Destination", 13, "muted", 500)
    s.rect(16, y + 26, 380, 32, fill="sunken")
    s.text(24, y + 47, "input/", 13, "text", 500, mono=True)
    s.text(388, y + 47, "Show path", 13, "primary", 500, anchor="end")
    s.check(16, y + 72); s.text(40, y + 85, "Free space OK · nothing will be overwritten", 14)
    s.rect(1, 835, PW - 2, 80, fill="panel"); s.line(0, 835, PW, 835)
    s.button(16, 851, 120, 48, "Close", size=14)
    s.button(148, 851, 248, 48, "Unpack 5 partitions", "primary", size=14)
    s.target48(16, 292 + 48 * 3, 380, 48)
    s.target48(148, 851, 248, 48, side="right")
    s.callout(28, 24 + 172, 4, 172)                     # 1 title
    s.callout(56 + PW + 28, 24 + 224, 396, 224)         # 2 segmented
    s.callout(28, 24 + 340, 4, 340)                      # 3 checklist
    s.callout(56 + PW + 28, 24 + 672, 396, 672)          # 4 total
    s.callout(56 + PW + 28, 24 + 830, 396, 851)          # 5 run
    return s


SIZES = [("system", 3.21), ("system_ext", 1.18), ("product", 2.04), ("vendor", 1.12), ("odm", 0.40), ("modem", 0.25),
         ("vendor_dlkm", 0.10), ("recovery", 0.10), ("boot", 0.094), ("vendor_boot", 0.0625), ("dsp", 0.0625), ("dtbo", 0.0078),
         ("init_boot", 0.0078), ("xbl", 0.0039), ("abl", 0.0002), ("vbmeta", 0.00001), ("vbmeta_system", 0.00001)]


def a_running() -> Svg:
    s = phone()
    s.rect(0, 24, PW, 64, fill="panel")
    s.chevron(16, 46, 20, "text")
    s.text(52, 63, "Unpack all", 20, "text", 600)
    s.loader(300, 46, 20); s.text(326, 62, "Running", 14, "running")
    for i, (t, on) in enumerate((("Progress", True), ("Log", False))):
        x = i * 206
        s.text(x + 103, 118, t, 14, "text" if on else "muted", 600 if on else 400, anchor="middle")
        if on:
            s.line(x + 40, 134, x + 166, 134, "primary", 2.5)
    s.line(0, 136, PW, 136)
    s.text(16, 168, [("ota.zip", True), ("  →  ", False), ("input/", True)], 14, "muted")
    s.text(16, 198, "Extracting vendor (4/17)", 16, "text", 600)
    xs, ws = s.segments(16, 212, 380, 16, [v for _, v in SIZES], 3, 0.46)
    for (n, _), x, w in zip(SIZES, xs, ws):
        if w > 72:
            s.text(x, 246, n, 12, "faint", mono=True)
    total = sum(v for _, v in SIZES)
    done = 3.21 + 1.18 + 2.04 + 1.12 * 0.46
    s.text(16, 274, f"vendor · erofs · {1.12 * 0.46:.2f} / 1.12 GiB", 14, "text", 500, mono=True)
    left = (total - done) * 1024 / 96.1
    for i, (k, v) in enumerate((("Written", f"{done:.2f} / {total:.2f} GiB"), ("Speed", "96.10 MiB/s"),
                                ("Time left", f"{int(left // 60):02d}:{int(left % 60):02d}"), ("Elapsed", "01:14"))):
        y = 316 + i * 32
        s.text(16, y, k, 14, "muted")
        s.text(396, y, v, 14, "text", 500, mono=True, anchor="end")
        s.line(0, y + 12, PW, y + 12)
    s.text(16, 470, "Leaving the app does not stop the operation.", 14, "text")
    s.text(16, 492, "Progress and Cancel stay in the notification.", 14, "muted")
    s.text(16, 812, [("Stop asks first. Finished images stay in ", False), ("input/", True), (".", False)], 12, "faint")
    s.rect(1, 835, PW - 2, 80, fill="panel"); s.line(0, 835, PW, 835)
    s.button(16, 851, 380, 48, "Cancel", size=14, icon="stop")
    s.target48(16, 851, 380, 48)
    s.target48(0, 88, 206, 48)
    s.callout(56 + PW + 28, 24 + 112, 396, 112)          # 1 tabs
    s.callout(56 + PW + 28, 24 + 220, 396, 220)          # 2 extent bar
    s.callout(56 + PW + 28, 24 + 330, 396, 330)          # 3 numbers
    s.callout(56 + PW + 28, 24 + 480, 396, 480)          # 4 background
    s.callout(56 + PW + 28, 24 + 875, 396, 875)          # 5 cancel
    return s


def a_more() -> Svg:
    s = phone(); appbar(s)
    s.text(16, 128, "More", 20, "text", 600)
    rows = (("Boot", "boot, vendor_boot, init_boot images"), ("Metadata & Scripts", "fs_config merge, auto-generate, scripts"),
            ("Operations history", "Past operations and their logs"), ("Settings", "Workspace, tools, feature availability"))
    y = 144
    for t, d in rows:
        s.icon(16, y + 22, 20)
        s.text(52, y + 28, t, 14, "text", 600)
        s.text(52, y + 48, d, 12, "faint")
        s.chevron(372, y + 22, 20, "muted", down=False)
        s.line(0, y + 72, PW, y + 72); y += 72
    s.text(16, y + 36, "Some operations need the Linux build.", 14, "muted")
    s.text(16, y + 60, "Settings › Feature availability", 14, "primary", 500)
    strip(s); bottomnav(s, 4)
    s.target48(0, 144, PW, 72)
    s.callout(56 + PW + 28, 24 + 180, 396, 180)          # 1 rows
    s.callout(56 + PW + 28, 24 + 476, 240, 476)          # 2 availability link
    s.callout(56 + PW + 28, 24 + 875, 396, 875)          # 3 nav
    return s


def a_partitions() -> Svg:
    s = phone(); appbar(s)
    s.text(16, 128, "Partitions", 20, "text", 600)
    s.text(16, 150, "Work on one partition's filesystem", 13, "muted")
    groups = (("Unpack", (("Unpack to folder", ["ext4, erofs or f2fs → folder + config/"], False),)),
              ("Repack", (("Repack as ext4", ["Needs make_ext4fs/e2fsdroid", "Works in the Linux build"], True),
                          ("Repack as erofs", ["Needs mkfs.erofs", "Works in the Linux build"], True))),
              ("Convert", (("Convert filesystem", ["Build step needs mkfs.f2fs", "Works in the Linux build"], True),
                           ("Rebuild ext4", ["Fresh metadata, same contents"], False))),
              ("Mount", (("Mount / umount / resize", ["Needs Linux with root (loop devices)", "Linux build only"], True),)))
    y = 162
    marks = {}
    for g, rows in groups:
        s.text(16, y + 22, g, 13, "muted", 500); y += 32
        for name, lines, lock in rows:
            h = 24 + 20 * len(lines) + 12
            if lock:
                s.lock(16, y + 12, 20); s.text(48, y + 28, name, 14, "faint", 600)
            else:
                s.icon(16, y + 12, 20); s.text(48, y + 28, name, 14, "text", 600)
                s.chevron(372, y + h / 2 - 10, 20, "muted", down=False)
            for j, ln in enumerate(lines):
                s.text(48, y + 48 + j * 18, ln, 12, "faint" if lock else "muted")
            s.line(0, y + h, PW, y + h)
            marks[name] = (y, h); y += h
    s.text(16, y + 28, "Settings › Feature availability", 14, "primary", 500)
    strip(s); bottomnav(s, 2)
    y0, h0 = marks["Unpack to folder"]
    s.target48(0, y0, PW, h0)
    s.callout(56 + PW + 28, 24 + y0 + h0 / 2, 396, y0 + h0 / 2)                      # 1 enabled row
    y1, h1 = marks["Repack as ext4"]
    s.callout(56 + PW + 28, 24 + y1 + h1 / 2, 300, y1 + h1 / 2)                      # 2 tier B
    y2, h2 = marks["Mount / umount / resize"]
    s.callout(56 + PW + 28, 24 + y2 + h2 / 2, 330, y2 + h2 / 2)                      # 3 tier C
    return s


def a_firstrun() -> Svg:
    s = phone()
    s.text(16, 60, "Step 2 of 3 · Workspace location", 13, "muted")
    s.text(16, 96, "Where should RomTools", 22, "text", 600)
    s.text(16, 124, "keep your projects?", 22, "text", 600)
    s.text(16, 156, "You edit unpacked partitions with other apps,", 14, "muted")
    s.text(16, 176, "so they must be able to reach this folder.", 14, "muted")
    opts = (("Shared storage", "/storage/emulated/0/RomTools", True,
             [("+", "File managers, editors and Termux"), ("", "can open partition folders"), ("+", "Files used in place, no copy"),
              ("-", "Needs All-files access")]),
            ("App storage", "Android/data/<pkg>/files", False,
             [("+", "No special permission"), ("-", "Other apps can't reach it (Android 11+)"), ("", "so editing needs Export / Import"),
              ("-", "Every import is a copy: a 6 GB OTA"), ("", "needs 6 GB more")]))
    y = 196
    tops = []
    for t, p, on, bullets in opts:
        h = 92 + 22 * len(bullets)
        s.rect(16, y, 380, h, stroke="primary" if on else "bstrong", rx=4, sw=2 if on else 1)
        s.radio(44, y + 30, on)
        s.text(68, y + 35, t, 16, "text", 600)
        if on:
            s.badge(196, y + 20, "Recommended".lower(), 12, 22)
        s.text(68, y + 60, p, 13, "text", 500, mono=True)
        for j, (mk, b) in enumerate(bullets):
            by = y + 88 + j * 22
            if mk == "+":
                s.check(66, by - 13, 16, "success")
            elif mk == "-":
                s.alert(66, by - 13, 16, "warning")
            s.text(90, by, b, 13, "text")
        tops.append((y, h)); y += h + 16
    s.text(16, y + 12, "If access is denied, RomTools uses App storage", 13, "faint")
    s.text(16, y + 30, "and shows a banner with Grant access.", 13, "faint")
    s.text(16, y + 48, "Change it later in Settings.", 13, "faint")
    s.rect(1, 835, PW - 2, 80, fill="panel"); s.line(0, 835, PW, 835)
    s.button(16, 851, 100, 48, "Back", size=14)
    s.button(128, 851, 268, 48, "Grant All-files access", "primary", size=14)
    s.target48(128, 851, 268, 48, side="right")
    s.target48(16, 851, 100, 48)
    s.callout(56 + PW + 28, 24 + tops[0][0] + 30, 396, tops[0][0] + 30)       # 1 shared
    s.callout(56 + PW + 28, 24 + tops[0][0] + 60, 300, tops[0][0] + 56)       # 2 path in mono
    s.callout(56 + PW + 28, 24 + tops[1][0] + 30, 396, tops[1][0] + 30)       # 3 app storage
    s.callout(56 + PW + 28, 24 + y + 24, 380, y + 24)                         # 4 denial fallback
    s.callout(56 + PW + 28, 24 + 828, 396, 851)                               # 5 grant
    return s


def build_android() -> list[str]:
    frames = [
        (a_workspace(), "Workspace", "Workspace list, operation running",
         ["<b>Project switcher</b> is the app-bar title; tap for the project sheet. Import action on the right.",
          "<b>Workspace root</b> in mono, so the user always knows which storage model is in use.",
          "<b>Row 48dp</b>: icon, mono name, type badge, size. Tap opens the action sheet with valid operations.",
          "<b>Running strip</b> above the bottom bar on every tab; tap opens the Operation sheet.",
          "<b>Bottom bar</b>: Workspace, Firmware, Partitions, Containers, More. Each target ≥ 48dp."]),
        (a_sheet(), "Operation sheet", "Operation bottom sheet: Unpack selected",
         ["<b>Title + input facts</b>: operation and the detected input (sample: ota.zip, 17 partitions).",
          "<b>Unpack all / selected</b> segmented choice, 48dp tall.",
          "<b>Partition checklist</b>: 48dp rows, name and size in mono, All / None.",
          "<b>Running total against free space</b>: the decision point of F1.",
          "<b>Run</b> is the one primary button and names what will happen; Close beside it."]),
        (a_running(), "Running", "Running operation: extent bar and Cancel",
         ["<b>Progress / Log tabs</b> (48dp) inside the Operation sheet.",
          "<b>Extent bar</b>: one segment per partition, sized by bytes; done filled, current partly filled, pending outlined.",
          "<b>Numbers in mono</b>: bytes written, speed, time left, elapsed. No spinner-only state.",
          "<b>Background</b>: leaving the app or back does not stop it; a foreground notification carries progress and Cancel.",
          "<b>Cancel</b> full width, 48dp; opens the confirm dialog saying what is kept and what is deleted."]),
        (a_more(), "More", "More menu",
         ["<b>More rows</b>: Boot, Metadata & Scripts, Operations history, Settings (72dp, two lines).",
          "<b>Feature availability link</b>: the single page that every requirement reason points to.",
          "<b>Bottom bar</b> with More selected; the running strip stays visible."]),
        (a_partitions(), "Partitions", "Disabled-with-reason rows (Android build)",
         ["<b>Enabled row</b>: opens the Operation sheet with an input picker scoped to the project.",
          "<b>Tier B row</b>: greyed with a lock, still focusable; reason “Needs … · Works in the Linux build”.",
          "<b>Tier C row</b>: “Needs Linux with root (loop devices) · Linux build only”. Never hidden."]),
        (a_firstrun(), "First run", "First run: storage choice",
         ["<b>Shared storage</b> (recommended default): other apps can edit partition folders in place.",
          "<b>Workspace path</b> shown in mono for each option.",
          "<b>App storage</b> fallback: no permission, but editing needs Export / Import and imports are copies.",
          "<b>Denied branch</b>: falls back to App storage with a Grant access banner.",
          "<b>Grant All-files access</b> opens the system settings page; Back returns to Welcome."]),
    ]
    figs = []
    for s, short, cap, items in frames:
        sv = s.svg(f"RomTools Android, {cap}, 412 by 915 dp", cap)
        frames_svg.append(sv)
        figs.append(f"<figure>{sv}<figcaption><b>{esc(cap)}</b><ol>" + "".join(f"<li>{i}</li>" for i in items) + "</ol></figcaption></figure>")
    body = (f'<p class="note">Dashed outlines with a dp label mark touch targets (all ≥ 48dp). Numbered dots are annotations, not UI.</p>'
            f'<div class="phones">{"".join(figs)}</div>')
    out = HERE / "android-layout.html"
    out.write_text(page("What does RomTools look like on an Android phone?",
                        "Compact-width frames at 412 × 915 dp in the D1 tokens. Notice the five-item bottom bar, the running strip "
                        "that follows the user across tabs, and that unavailable operations stay visible with a reason. "
                        "All names, sizes and paths are sample data.", body), encoding="utf-8")
    return [str(out)]


frames_svg: list[str] = []


# ------------------------------------------------------------------ renderer-backed diagrams
def tier(label, sub=None, t=None, **kw):
    n = {"label": label, **kw}
    if sub:
        n["sub"] = sub
    if t == "B":
        n["kind"] = "external"
    elif t == "C":
        n["kind"] = "end"
    return n


IA_OVERVIEW = {"type": "tree", "direction": "LR", "title": "Where does each RomTools operation live?",
               "subtitle": "One project at a time; Workspace is home. Desktop: sidebar. Android: bottom bar plus More.",
               "description": "RomTools window with a project switcher, six destinations and Settings.",
               "root": {"label": "RomTools window", "sub": "scoped to one project", "children": [
                   {"label": "Project switcher", "sub": "New · Open · Delete"},
                   {"label": "Workspace", "sub": "Ctrl+1 · bottom bar", "accent": True},
                   {"label": "Firmware", "sub": "Ctrl+2 · bottom bar"},
                   {"label": "Partitions", "sub": "Ctrl+3 · bottom bar"},
                   {"label": "Containers", "sub": "Ctrl+4 · bottom bar"},
                   {"label": "Boot", "sub": "Ctrl+5 · More on Android"},
                   {"label": "Metadata & Scripts", "sub": "Ctrl+6 · More on Android"},
                   {"label": "Settings", "sub": "sidebar footer · More"}]}}

IA_DETAIL = [
    ("Workspace", "File-first: select an item, get its valid operations",
     [tier("Input", "input/ · images"), tier("Partition folders", "<project>/<partition>/"), tier("Output", "output/ · every build"),
      tier("Detail pane / action sheet", "type, facts, operations"), tier("Import", "Copy or Move · Ctrl+O")]),
    ("Firmware", "Whole-device images, many partitions each",
     [tier("Payload unpack all", "OTA zip or payload.bin"), tier("Payload unpack selected", "checklist with sizes"),
      tier("Payload compile / OTA", "Needs delta_generator", "B"), tier("Super unpack", "raw, sparse, chunks, zstd, dat.br"),
      tier("Super repack", "Needs lpmake", "B"), tier("Incremental dynamic unpack", "dat.br set + op list"),
      tier("Incremental dynamic repack", "verify vs upstream")]),
    ("Partitions", "One partition's filesystem",
     [tier("Unpack ext4 / erofs / f2fs", "to <partition>/ + config/"), tier("Repack as ext4", "Needs make_ext4fs/e2fsdroid", "B"),
      tier("Repack as erofs", "Needs mkfs.erofs", "B"), tier("Repack as f2fs", "Needs mkfs.f2fs", "B"),
      tier("Convert filesystem", "6 pairs · build step needs mkfs", "B"), tier("Rebuild ext4", "tier per PARITY"),
      tier("Mount / umount / resize", "Linux + root (loop devices)", "C")]),
    ("Containers", "Byte-level re-wrapping, no filesystem",
     [tier("dat.br → raw"), tier("Raw → dat.br"), tier("Sparse → raw"), tier("Raw → sparse"),
      tier("Sparsechunk → raw", "the whole set is the input"), tier("Raw → sparsechunk"), tier("Zstd compress"), tier("Zstd decompress")]),
    ("Boot", "Kernel and ramdisk, not a filesystem",
     [tier("Boot unpack", "boot, vendor_boot, init_boot"), tier("Boot repack", "AVB re-sign may be disabled")]),
    ("Metadata & Scripts", "Works on config/ or the whole project",
     [tier("Merge fs_config & contexts", "OPLUS"), tier("Merge product + system_ext"), tier("Auto-generate metadata", "missing entries"),
      tier("Custom scripts")]),
    ("Settings", "Utility, pinned",
     [tier("Workspace location"), tier("External tools", "Linux: found / missing"), tier("Feature availability", "every operation, status, reason"),
      tier("About")]),
]

F1 = {"type": "flow", "direction": "LR",
      "title": "F1 · How does an OTA become images in input/?",
      "subtitle": "Follow the navy path. Every Run passes this same pre-flight, Cancel and Failed branching.",
      "description": "Open project, select ota.zip, Unpack all, pre-flight, running, images in input/. Branches: run disabled, cancelled, failed.",
      "accent_label": "where the porter lands",
      "nodes": [
          {"id": "open", "label": "Open project", "sub": "miui_alioth", "kind": "start"},
          {"id": "pick", "label": "Select ota.zip", "sub": "payload.bin inside"},
          {"id": "all", "label": "Unpack all", "sub": "17 partitions"},
          {"id": "pf", "label": "Pre-flight OK?", "kind": "decision"},
          {"id": "run", "label": "Running", "sub": "extent bar · vendor 4/17"},
          {"id": "done", "label": "Images in input/", "sub": "Show in Workspace", "kind": "end", "accent": True},
          {"id": "blocked", "label": "Run disabled", "sub": "no space / other op runs", "kind": "end"},
          {"id": "cancel", "label": "Cancelled", "sub": "finished images kept", "kind": "end"},
          {"id": "fail", "label": "Failed", "sub": "hash mismatch, names part", "kind": "end"}],
      "edges": [
          {"from": "open", "to": "pick", "accent": True},
          {"from": "pick", "to": "all", "label": "detail pane", "accent": True},
          {"from": "all", "to": "pf", "accent": True},
          {"from": "pf", "to": "run", "label": "yes · Run", "accent": True},
          {"from": "pf", "to": "blocked", "label": "no"},
          {"from": "run", "to": "done", "label": "Done", "accent": True},
          {"from": "run", "to": "cancel", "label": "Stop"},
          {"from": "run", "to": "fail", "label": "error"}]}

F2 = {"type": "flow", "direction": "LR",
      "title": "F2 · How does system.img get edited and repacked?",
      "subtitle": "The size mode is the porter's decision. On Windows and Android today the path stops at Repack.",
      "description": "Select system.img, unpack to folder, edit outside the app, repack with a size mode, output/system.img. "
                     "Branches: repack disabled on Windows/Android, manual size too small.",
      "accent_label": "the decision the porter makes",
      "footer": "Source: design/shape.md flows F1 and F2. File names and sizes are sample data.",
      "nodes": [
          {"id": "sel", "label": "Select system.img", "sub": "ext4 · 3.21 GiB", "kind": "start"},
          {"id": "unpack", "label": "Unpack to folder", "sub": "system/ + config/"},
          {"id": "edit", "label": "Edit outside the app", "sub": "Open folder / Show path", "kind": "external"},
          {"id": "rep", "label": "Repack, pick size", "sub": "4 modes, each sized", "accent": True},
          {"id": "fits", "label": "Size fits?", "kind": "decision"},
          {"id": "out", "label": "output/system.img", "sub": "Result card", "kind": "end"},
          {"id": "off", "label": "Repack disabled", "sub": "Needs make_ext4fs", "kind": "end", "rank": 5}],
      "edges": [
          {"from": "sel", "to": "unpack", "accent": True},
          {"from": "unpack", "to": "edit", "label": "Done", "accent": True},
          {"from": "edit", "to": "rep", "label": "select system/", "accent": True},
          {"from": "rep", "to": "fits", "accent": True},
          {"from": "fits", "to": "out", "label": "yes · Run", "accent": True},
          {"from": "fits", "to": "rep", "label": "inline error"},
          {"from": "rep", "to": "off", "style": "dashed"}]}


def inject(page_html: str) -> str:
    return page_html.replace("</style>", "</style>" + renderer_override(), 1)


def build_flow() -> list[str]:
    (HERE / "flow-unpack-repack.json").write_text(json.dumps([F1, F2], indent=2), encoding="utf-8")
    figs = []
    head = None
    for spec in (F1, F2):
        _, pg = rd.render(spec)
        pg = pg.replace("async / optional", "platform branch (Windows / Android)").replace("external system", "outside the app")
        pg = pg.replace("start / end / person", "start / outcome")
        head = head or pg.split("<main>")[0]
        figs.append(pg.split("<main>")[1].split("<script")[0].replace("<h1>", '<h2 style="margin:28px 0 4px">').replace("</h1>", "</h2>"))
    body = ('<main><p><a href="index.html">RomTools diagrams</a></p><h1>How does a porter get from an OTA to a repacked system.img?</h1>'
            '<p class="sub">Two flows, one loop: project, file, operation, wait, result.</p>' + "".join(figs) + "</main></body></html>")
    out = HERE / "flow-unpack-repack.html"
    out.write_text(inject(head + body), encoding="utf-8")
    return [str(out)]


def build_ia() -> list[str]:
    specs = {"overview": IA_OVERVIEW}
    parts = []
    _, pg = rd.render(IA_OVERVIEW)
    head = pg.split("<main>")[0]
    ov_svg = rd.render(IA_OVERVIEW)[0]
    legend = ('<div class="legend"><span><i></i>available on every build</span>'
              '<span><i class="tierb"></i>Tier B: needs an external tool (disabled on Windows/Android)</span>'
              '<span><i class="tierc"></i>Tier C: Linux with root only</span>'
              '<span><i class="accent"></i>home destination</span></div>')
    for dest, sub, kids in IA_DETAIL:
        spec = {"type": "tree", "direction": "LR", "title": dest, "subtitle": sub,
                "description": f"{dest} operations", "root": {"label": dest, "children": kids}}
        specs[dest] = spec
        sv = rd.render(spec)[0].replace('class="node end"', 'class="node end tierc"')
        parts.append(f'<section><h2 style="font-size:16px;margin:24px 0 2px">{esc(dest)}</h2><p class="sub" style="margin:0 0 8px">{esc(sub)}</p>'
                     f'<figure>{sv}</figure></section>')
    (HERE / "ia-map.json").write_text(json.dumps(specs, indent=2), encoding="utf-8")
    body = (f'<main><p><a href="index.html">RomTools diagrams</a></p><h1>{esc(IA_OVERVIEW["title"])}</h1><p class="sub">{esc(IA_OVERVIEW["subtitle"])}</p>'
            '<figure>' + ov_svg.replace('<svg ', '<svg style="max-width:720px;margin:0 auto" ', 1) + f'{legend}</figure>'
            '<div style="display:grid;grid-template-columns:repeat(auto-fit,minmax(520px,1fr));gap:0 24px">' + "".join(parts) + "</div>"
            '<footer>Source: design/shape.md IA table. Tier marks cover only requirements named in shape.md and D1; '
            'confirm the rest (including Rebuild ext4 and Incremental dynamic) against docs/PARITY.md.</footer></main></body></html>')
    out = HERE / "ia-map.html"
    out.write_text(inject(head + body).replace("figure svg", "figure svg"), encoding="utf-8")
    return [str(out)]


def build_index(files: dict[str, str]):
    rows = "".join(f'<li><a href="{f}">{f}</a> · {esc(cap)}</li>' for f, cap in files.items())
    (HERE / "index.html").write_text(page("RomTools layout diagrams",
                                          "Wireframe-fidelity diagrams of the native Rust/Slint GUI (Windows/Linux desktop, Android phone), "
                                          "drawn in the D1 Workbench Ledger tokens. Source of truth: design/shape.md. Sample data is labelled as such.",
                                          f'<ul style="font-size:15px;line-height:2">{rows}</ul>'
                                          '<p class="note">Regenerate with <code>python design/diagrams/build_diagrams.py</code>.</p>'), encoding="utf-8")


def verify_all(paths: list[str]) -> int:
    bad = 0
    for p in paths:
        txt = Path(p).read_text(encoding="utf-8")
        svgs = re.findall(r"<svg\b.*?</svg>", txt, flags=re.S)
        for i, sv in enumerate(svgs):
            probs = verify_svg.verify(sv)
            for pr in probs:
                print(f"VERIFY {Path(p).name}[{i}]: {pr}")
            bad += len(probs)
        print(f"{Path(p).name}: {len(svgs)} svg checked")
    return bad


if __name__ == "__main__":
    outs = build_ia() + build_desktop() + build_android() + build_flow()
    build_index({"ia-map.html": "Where every operation lives: 6 destinations + Settings, Tier B / Tier C marked.",
                 "desktop-layout.html": "Desktop window at 1440 × 900: sidebar, Workspace list, inspector, operation dock; plus the Repack ext4 sheet.",
                 "android-layout.html": "Six phone frames at 412 × 915 dp: Workspace, Operation sheet, Running, More, Partitions, first-run storage.",
                 "flow-unpack-repack.html": "OTA to repacked system.img, with run-disabled, cancel and failure branches."})
    n = verify_all(outs + [str(HERE / "index.html")])
    print("all verified" if not n else f"{n} warnings")
    sys.exit(1 if n else 0)
