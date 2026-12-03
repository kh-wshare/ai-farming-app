#!/usr/bin/env python3
"""Plots scripts/loadtest-sweep.sh results: p99 loop lag and p99 DB latency against loop count.

Usage: plot_sweep.py results.csv > sweep.svg

Two small multiples on the same log loop-count axis (one y-scale each, never a dual axis):
reading → decision p99, and DB p99 read and write. Standard library only. The SVG follows the
light/dark colour scheme of whatever shows it; each point has a hover tooltip, and the sweep's
summary.md carries the same numbers as a table.
"""

import csv
import math
import sys

PANEL_W, PANEL_H = 300, 190
TOP, LEFT = 64, 64
GAP = 110
# Room on the right for the end-of-line labels.
W, H = LEFT + 2 * PANEL_W + GAP + 60, 300

STYLE = """
  .viz-root { font-family: system-ui, -apple-system, "Segoe UI", sans-serif; }
  .bg { fill: #ffffff; }
  .title { fill: #191919; font-size: 14px; font-weight: 600; }
  .sub, .tick, .legend { fill: #666666; font-size: 11px; font-variant-numeric: tabular-nums; }
  .label { font-size: 11px; fill: #191919; }
  .grid { stroke: #e7e7e7; stroke-width: 1; }
  .axis { stroke: #c2c2c2; stroke-width: 1; }
  .line { fill: none; stroke-width: 2; stroke-linejoin: round; stroke-linecap: round; }
  .dot { stroke: #ffffff; stroke-width: 2; }
  .hit { fill: transparent; }
  .pt:hover .dot { r: 6; }
  .s1 { stroke: #257de0; } .dot.s1 { fill: #257de0; stroke: #ffffff; }
  .s2 { stroke: #f47230; } .dot.s2 { fill: #f47230; stroke: #ffffff; }
  @media (prefers-color-scheme: dark) {
    .bg { fill: #191919; }
    .title, .label { fill: #efefef; }
    .sub, .tick, .legend { fill: #9c9c9c; }
    .grid { stroke: #303030; }
    .axis { stroke: #474747; }
    .s1 { stroke: #338ced; } .dot.s1 { fill: #338ced; stroke: #191919; }
    .s2 { stroke: #e76624; } .dot.s2 { fill: #e76624; stroke: #191919; }
  }
"""


def nice_max(v):
    """A round axis top at or above v."""
    if v <= 0:
        return 1.0
    exp = 10 ** math.floor(math.log10(v))
    for m in (1, 2, 2.5, 5, 10):
        if v <= m * exp:
            return m * exp
    return 10 * exp


def fmt(v):
    if v == 0:
        return "0"
    return f"{v:,.0f}" if v >= 10 else f"{v:.1f}" if v >= 1 else f"{v:.2f}"


def panel(x0, title, unit, xs, series):
    """series: [(name, css_class, [values])]. Returns SVG fragments."""
    out = []
    lo, hi = math.log10(min(xs)), math.log10(max(xs))
    span = (hi - lo) or 1.0
    ymax = nice_max(max(v for _, _, vals in series for v in vals) * 1.1)
    px = lambda x: x0 + (math.log10(x) - lo) / span * PANEL_W
    py = lambda y: TOP + PANEL_H - y / ymax * PANEL_H

    out.append(f'<text class="title" x="{x0}" y="{TOP - 30}">{title}</text>')
    out.append(f'<text class="sub" x="{x0}" y="{TOP - 14}">p99, {unit}</text>')
    for i in range(5):
        y = ymax * i / 4
        out.append(f'<line class="grid" x1="{x0}" x2="{x0 + PANEL_W}" y1="{py(y):.1f}" y2="{py(y):.1f}"/>')
        out.append(f'<text class="tick" x="{x0 - 8}" y="{py(y) + 4:.1f}" text-anchor="end">{fmt(y)}</text>')
    out.append(f'<line class="axis" x1="{x0}" x2="{x0 + PANEL_W}" y1="{py(0)}" y2="{py(0)}"/>')
    for x in xs:
        out.append(f'<text class="tick" x="{px(x):.1f}" y="{TOP + PANEL_H + 18}" text-anchor="middle">{x:,}</text>')
    out.append(f'<text class="sub" x="{x0 + PANEL_W / 2}" y="{TOP + PANEL_H + 38}" text-anchor="middle">loops (log scale)</text>')

    for name, cls, vals in series:
        pts = " ".join(f"{px(x):.1f},{py(v):.1f}" for x, v in zip(xs, vals))
        out.append(f'<polyline class="line {cls}" points="{pts}"/>')
        for x, v in zip(xs, vals):
            tip = f"{name} at {x:,} loops: {v:.2f} {unit}"
            out.append(
                f'<g class="pt"><title>{tip}</title>'
                f'<circle class="hit" cx="{px(x):.1f}" cy="{py(v):.1f}" r="12"/>'
                f'<circle class="dot {cls}" cx="{px(x):.1f}" cy="{py(v):.1f}" r="4"/></g>'
            )
        # Direct label at the line's end: identity never rests on colour alone.
        if len(series) > 1:
            out.append(f'<text class="label" x="{px(xs[-1]) + 10:.1f}" y="{py(vals[-1]) + 4:.1f}">{name}</text>')
    return out


def main():
    rows = sorted(csv.DictReader(open(sys.argv[1])), key=lambda r: int(r["fields"]))
    xs = [int(r["fields"]) for r in rows]
    if len(xs) < 2:
        sys.exit("need at least two loop counts to plot")
    lag = [float(r["r2d_p99"]) * 1000 for r in rows]
    read = [float(r["db_read_p99_ms"]) for r in rows]
    write = [float(r["db_write_p99_ms"]) for r in rows]

    parts = [
        f'<svg xmlns="http://www.w3.org/2000/svg" class="viz-root" viewBox="0 0 {W} {H}" width="{W}" height="{H}" '
        'role="img" aria-label="p99 loop lag and p99 database latency against loop count">',
        f"<style>{STYLE}</style>",
        f'<rect class="bg" width="{W}" height="{H}"/>',
    ]
    parts += panel(LEFT, "Loop lag: reading → decision", "ms", xs, [("reading → decision", "s1", lag)])
    x2 = LEFT + PANEL_W + GAP
    parts += panel(x2, "Database latency", "ms", xs, [("read", "s1", read), ("write", "s2", write)])
    # Legend for the two-series panel.
    lx = x2 + PANEL_W - 110
    parts.append(f'<circle class="dot s1" cx="{lx}" cy="{TOP - 18}" r="4"/><text class="legend" x="{lx + 8}" y="{TOP - 14}">read</text>')
    parts.append(f'<circle class="dot s2" cx="{lx + 50}" cy="{TOP - 18}" r="4"/><text class="legend" x="{lx + 58}" y="{TOP - 14}">write</text>')
    parts.append("</svg>")
    print("\n".join(parts))


if __name__ == "__main__":
    main()
