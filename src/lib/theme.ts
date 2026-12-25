export interface AccentPreset {
  id: string;
  name: string;
  hex: string;
}

export const DEFAULT_ACCENT_HEX = "#f5c518";

export const ACCENT_PRESETS: readonly AccentPreset[] = [
  { id: "super-earth", name: "超级地球金", hex: "#f5c518" },
  { id: "orbital-blue", name: "轨道冰蓝", hex: "#38bdf8" },
  { id: "stratagem-emerald", name: "战略翡翠", hex: "#10b981" },
  { id: "automaton-crimson", name: "机器人绯红", hex: "#f43f5e" },
  { id: "illuminate-violet", name: "光能者紫罗兰", hex: "#a855f7" },
  { id: "napalm-orange", name: "战术烈橙", hex: "#f97316" },
  { id: "neon-sakura", name: "樱花霓虹", hex: "#ec4899" },
] as const;

export function normalizeHexColor(raw: string): string | null {
  const trimmed = raw.trim();
  if (!/^#[0-9a-fA-F]{6}$/.test(trimmed)) return null;
  return trimmed.toLowerCase();
}

function hexToRgb(hex: string): [number, number, number] {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

function rgbToHex(r: number, g: number, b: number): string {
  const clamp = (v: number) => Math.max(0, Math.min(255, Math.round(v)));
  return (
    "#" +
    [clamp(r), clamp(g), clamp(b)]
      .map((v) => v.toString(16).padStart(2, "0"))
      .join("")
  );
}

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  let h = 0;
  if (max === rn) h = (gn - bn) / d + (gn < bn ? 6 : 0);
  else if (max === gn) h = (bn - rn) / d + 2;
  else h = (rn - gn) / d + 4;
  return [h / 6, s, l];
}

function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  if (s === 0) {
    const v = Math.round(l * 255);
    return [v, v, v];
  }
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s;
  const p = 2 * l - q;
  const hue2rgb = (t: number) => {
    let tt = t;
    if (tt < 0) tt += 1;
    if (tt > 1) tt -= 1;
    if (tt < 1 / 6) return p + (q - p) * 6 * tt;
    if (tt < 1 / 2) return q;
    if (tt < 2 / 3) return p + (q - p) * (2 / 3 - tt) * 6;
    return p;
  };
  return [
    Math.round(hue2rgb(h + 1 / 3) * 255),
    Math.round(hue2rgb(h) * 255),
    Math.round(hue2rgb(h - 1 / 3) * 255),
  ];
}

/** WCAG 2.x D65 relative luminance (0..1). */
function relativeLuminance(r: number, g: number, b: number): number {
  const lin = (c: number) => {
    const v = c / 255;
    return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4);
  };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

function contrastRatio(lumA: number, lumB: number): number {
  const hi = Math.max(lumA, lumB);
  const lo = Math.min(lumA, lumB);
  return (hi + 0.05) / (lo + 0.05);
}

const LIGHT_CANVAS_LUM = relativeLuminance(251, 251, 250); // #fbfbfa
const DARK_CANVAS_LUM = relativeLuminance(18, 19, 23); // #121317
const DARK_INK_LUM = relativeLuminance(17, 18, 21); // #111215
const WHITE_INK_LUM = 1.0;

/**
 * Adjust HSL lightness of `(h, s, l)` until WCAG contrast against the active canvas surface
 * reaches at least `targetRatio` (4.5:1 AA text floor).
 */
function ensureSurfaceContrastHex(
  h: number,
  s: number,
  initialL: number,
  isDark: boolean,
  targetRatio = 4.5
): string {
  const bgLum = isDark ? DARK_CANVAS_LUM : LIGHT_CANVAS_LUM;
  const sat = Math.min(1, isDark ? s : s * 1.05);
  let curL = initialL;

  const evalContrast = (candL: number) => {
    const [cr, cg, cb] = hslToRgb(h, sat, candL);
    return {
      hex: rgbToHex(cr, cg, cb),
      ratio: contrastRatio(relativeLuminance(cr, cg, cb), bgLum),
    };
  };

  let best = evalContrast(curL);
  if (best.ratio >= targetRatio) return best.hex;

  // Binary search lightness toward dark (light theme) or light (dark theme)
  let lo = isDark ? curL : 0.05;
  let hi = isDark ? 0.92 : curL;
  for (let i = 0; i < 14; i++) {
    const mid = (lo + hi) / 2;
    const probe = evalContrast(mid);
    if (probe.ratio >= targetRatio) {
      best = probe;
      if (isDark) hi = mid;
      else lo = mid;
    } else {
      if (isDark) lo = mid;
      else hi = mid;
    }
  }
  return best.hex;
}

/**
 * Apply all semantic accent tokens on `:root` derived from `accentHex` and `isDark`.
 * Picks the higher-contrast foreground ink (`#111215` vs `#ffffff`) on `--accent-solid`
 * and guarantees >= 4.5:1 WCAG AA readability for `--accent` text/icons on both light & dark canvases.
 */
export function applyAccentTokens(accentHex: string, isDark: boolean): void {
  const solid = normalizeHexColor(accentHex) ?? DEFAULT_ACCENT_HEX;
  const [r, g, b] = hexToRgb(solid);
  const [h, s, l] = rgbToHsl(r, g, b);

  // Pick whichever of `#111215` or `#ffffff` yields the strictly higher WCAG contrast ratio
  const lum = relativeLuminance(r, g, b);
  const fg =
    contrastRatio(lum, DARK_INK_LUM) >= contrastRatio(lum, WHITE_INK_LUM)
      ? "#111215"
      : "#ffffff";

  // Hover fill slightly darker for bright colors, slightly lighter for deep colors
  const hoverL = fg === "#111215" ? Math.max(0.18, l - 0.06) : Math.min(0.86, l + 0.07);
  const [hr, hg, hb] = hslToRgb(h, s, hoverL);
  const hover = rgbToHex(hr, hg, hb);

  // Text/icon accent token: guaranteed >= 4.5:1 contrast against both light and dark canvases
  const textAccent = ensureSurfaceContrastHex(
    h,
    s,
    isDark ? Math.max(0.56, Math.min(0.76, l)) : Math.min(0.36, l),
    isDark,
    4.5
  );

  const root = document.documentElement.style;
  root.setProperty("--accent", textAccent);
  root.setProperty("--accent-solid", solid);
  root.setProperty("--accent-hover", hover);
  root.setProperty("--accent-fg", fg);
  root.setProperty("--accent-rgb", `${r} ${g} ${b}`);
  root.setProperty("--accent-soft", `rgb(${r} ${g} ${b} / ${isDark ? "0.14" : "0.11"})`);
  root.setProperty("--accent-border", `rgb(${r} ${g} ${b} / ${isDark ? "0.32" : "0.30"})`);
  root.setProperty(
    "--surface-selected",
    isDark ? `rgb(${r} ${g} ${b} / 0.12)` : `rgb(${r} ${g} ${b} / 0.10)`
  );
}
