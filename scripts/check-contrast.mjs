#!/usr/bin/env node
// WCAG contrast check for the farm theme (definition of done: text contrast ≥ 4.5:1).
//
// Reads HeroUI's own colour tokens from node_modules, applies our overrides (web/src/index.css,
// mobile/src/global.css), and checks every text-on-background pair the screens use, in light and
// dark. Translucent backgrounds (soft chips, alerts) are painted over the surface first. Exits 1
// if any pair is below 4.5:1.
//
//   node scripts/check-contrast.mjs

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

/**
 * `--name: value;` declarations by where they apply: `root` (a `:root` block: both modes, so a
 * light value there also shows in dark unless the dark block sets it), `light` or `dark`
 * (`@variant light|dark`, `.dark`, `[data-theme="dark"]`).
 */
function parse(file) {
  const out = { root: {}, light: {}, dark: {} };
  const stack = [];
  let selector = "";
  for (const line of readFileSync(join(root, file), "utf8").split("\n")) {
    const text = line.trim();
    if (text.startsWith("/*") || text.startsWith("*")) continue;
    if (text.includes("{")) {
      const sel = selector + text;
      selector = "";
      const mode = /@variant dark|\.dark\b|data-theme="dark"/.test(sel)
        ? "dark"
        : /@variant light/.test(sel)
          ? "light"
          : /:root/.test(sel)
            ? "root"
            : (stack.at(-1) ?? "root");
      stack.push(mode);
      continue;
    }
    if (text.startsWith("}")) {
      stack.pop();
      continue;
    }
    const m = text.match(/^--([\w-]+):\s*([^;]+);/);
    if (m) out[stack.at(-1) ?? "root"][m[1]] = m[2].trim();
    else if (text) selector += `${text} `;
  }
  return out;
}

/**
 * The tokens in effect in `mode`. Each file's `:root` block, then its mode block; later files win,
 * as our overrides do (they come after HeroUI's and are outside its layers).
 */
function tokens(bases, overrides, mode) {
  const vars = {};
  for (const file of [...bases, overrides]) {
    const t = parse(file);
    Object.assign(vars, t.root, t[mode]);
  }
  // Tailwind theme aliases (`--color-danger-soft: …`) stand for tokens the theme does not declare.
  for (const [k, v] of Object.entries(vars)) {
    const bare = k.replace(/^color-/, "");
    if (bare !== k && !(bare in vars)) vars[bare] = v;
  }
  return vars;
}

/** Splits "a, b" at top-level commas (not inside parentheses). */
function splitTop(s) {
  const parts = [];
  let depth = 0;
  let cur = "";
  for (const ch of s) {
    if (ch === "(") depth++;
    if (ch === ")") depth--;
    if (ch === "," && depth === 0) {
      parts.push(cur.trim());
      cur = "";
    } else cur += ch;
  }
  parts.push(cur.trim());
  return parts;
}

/** A token's colour as OKLab with alpha: oklch(), var() and color-mix(in oklab, …). */
function color(vars, expr, depth = 0) {
  if (expr === undefined || depth > 20) return undefined;
  expr = expr.trim();
  if (expr === "transparent") return { L: 0, a: 0, b: 0, alpha: 0 };
  const ref = expr.match(/^var\(--([\w-]+)\)$/);
  if (ref) return color(vars, vars[ref[1]], depth + 1);
  const lch = expr.match(/^oklch\(\s*([\d.]+)(%?)\s+([\d.]+)\s+([\d.]+)/);
  if (lch) {
    const L = Number(lch[1]) / (lch[2] ? 100 : 1);
    const C = Number(lch[3]);
    const h = (Number(lch[4]) * Math.PI) / 180;
    return { L, a: C * Math.cos(h), b: C * Math.sin(h), alpha: 1 };
  }
  const mix = expr.match(/^color-mix\(in oklab,\s*(.+)\)$/);
  if (mix) {
    // Two stops, "<colour> [p%]"; a missing percentage is the rest of 100.
    const stops = splitTop(mix[1]).map((s) => {
      const m = s.match(/^(.*?)\s+([\d.]+)%$/);
      return m
        ? { c: color(vars, m[1], depth + 1), p: Number(m[2]) }
        : { c: color(vars, s, depth + 1) };
    });
    if (stops.length !== 2 || stops.some((s) => !s.c)) return undefined;
    const [x, y] = stops;
    x.p ??= 100 - (y.p ?? 50);
    y.p ??= 100 - x.p;
    const sum = x.p + y.p;
    const wx = (x.p / sum) * x.c.alpha;
    const wy = (y.p / sum) * y.c.alpha;
    const w = wx + wy || 1;
    // Premultiplied, as CSS mixes; stops that sum under 100% lower the alpha.
    const pre = (k) => (x.c[k] * wx + y.c[k] * wy) / w;
    return { L: pre("L"), a: pre("a"), b: pre("b"), alpha: (wx + wy) * Math.min(1, sum / 100) };
  }
  return undefined;
}

/** `top` painted over the opaque `under` (blended in OKLab: close enough for this check). */
function over(top, under) {
  const t = top.alpha;
  const mixk = (k) => top[k] * t + under[k] * (1 - t);
  return { L: mixk("L"), a: mixk("a"), b: mixk("b"), alpha: 1 };
}

/** WCAG relative luminance of an opaque OKLab colour, clipped to sRGB. */
function luminance({ L, a, b }) {
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
  const clip = (x) => Math.min(1, Math.max(0, x));
  const r = clip(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s);
  const g = clip(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s);
  const bl = clip(-0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s);
  return 0.2126 * r + 0.7152 * g + 0.0722 * bl;
}

/** Contrast of `fg` text on `bg`, both painted over the surface where translucent. */
function ratio(vars, fg, bg) {
  const surface = color(vars, vars.surface);
  const back0 = color(vars, vars[bg]);
  const text0 = color(vars, vars[fg]);
  if (!surface || !back0 || !text0) return undefined;
  const back = over(back0, surface);
  const text = over(text0, back);
  const x = luminance(text);
  const y = luminance(back);
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

// [text, background]: pairs the screens put text on.
const PAIRS = [
  ["foreground", "background"],
  ["foreground", "surface"],
  ["muted", "background"],
  ["muted", "surface"],
  ["accent-foreground", "accent"], // primary buttons
  ["accent", "surface"], // links, active tab, accent text
  ["default-foreground", "default"], // secondary buttons
  ["success-foreground", "success"],
  ["warning-foreground", "warning"],
  ["danger-foreground", "danger"], // danger buttons
  ["success", "surface"], // text-success
  ["warning", "surface"], // text-warning
  ["danger", "surface"], // text-danger
  ["water", "surface"], // mobile: water amounts
  ["background", "background-inverse"], // dark banners
  ["accent-soft-foreground", "accent-soft"], // soft chips, alerts
  ["success-soft-foreground", "success-soft"],
  ["warning-soft-foreground", "warning-soft"],
  ["danger-soft-foreground", "danger-soft"],
];

const APPS = [
  ["web", ["web/node_modules/@heroui/styles/dist/themes/default/variables.css"], "web/src/index.css"],
  [
    "mobile",
    [
      "mobile/node_modules/heroui-native/lib/module/styles/variables.css",
      "mobile/node_modules/heroui-native/lib/module/styles/theme.css",
    ],
    "mobile/src/global.css",
  ],
];

let failed = 0;
for (const [app, base, overrides] of APPS) {
  for (const mode of ["light", "dark"]) {
    const vars = tokens(base, overrides, mode);
    console.log(`\n${app} · ${mode}`);
    for (const [fg, bg] of PAIRS) {
      const r = ratio(vars, fg, bg);
      if (r === undefined) continue; // token not in this app
      const ok = r >= 4.5;
      if (!ok) failed++;
      console.log(`  ${ok ? "ok  " : "FAIL"} ${r.toFixed(2).padStart(5)}:1  ${fg} on ${bg}`);
    }
  }
}
console.log(failed ? `\n${failed} pair(s) below 4.5:1` : "\nAll pairs ≥ 4.5:1");
process.exit(failed ? 1 : 0);
