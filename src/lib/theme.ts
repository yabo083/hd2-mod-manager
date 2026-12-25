import { colord, extend, type Colord } from "colord";
import a11yPlugin from "colord/plugins/a11y";

extend([a11yPlugin]);

export interface AccentPreset {
  id: string;
  name: string;
  hex: string;
}

export const DEFAULT_ACCENT_HEX = "#f5c518";

export const ACCENT_PRESETS: readonly AccentPreset[] = [
  { id: "chijin", name: "赤金 · 超级地球", hex: "#f5c518" },
  { id: "tianqing", name: "天青", hex: "#6b9bb5" },
  { id: "dailan", name: "黛蓝", hex: "#3b6998" },
  { id: "zhuqing", name: "竹青", hex: "#5d9b7e" },
  { id: "zhusha", name: "朱砂", hex: "#c84b3c" },
  { id: "jiangzi", name: "绛紫", hex: "#8c5a8a" },
  { id: "yanzhi", name: "胭脂", hex: "#c45a65" },
  { id: "zheshi", name: "赭石", hex: "#d47a3e" },
] as const;

const LIGHT_CANVAS = colord("#fbfbfa");
const DARK_CANVAS = colord("#121317");
const DARK_INK = colord("#111215");
const WHITE_INK = colord("#ffffff");

export function normalizeHexColor(raw: string): string | null {
  const trimmed = raw.trim();
  if (!/^#[0-9a-fA-F]{6}$/.test(trimmed)) return null;
  return trimmed.toLowerCase();
}

/**
 * Adjust HSL lightness via `colord` + WCAG 2.0 `a11y` plugin until contrast against `bg`
 * reaches at least `targetRatio` (4.5:1 AA normal-text floor).
 */
function ensureSurfaceContrastHex(
  base: Colord,
  isDark: boolean,
  targetRatio = 4.5
): string {
  const bg = isDark ? DARK_CANVAS : LIGHT_CANVAS;
  const { h, s, l } = base.toHsl();
  const sat = Math.min(100, isDark ? s : s * 1.05);
  const startL = isDark ? Math.max(56, Math.min(76, l)) : Math.min(36, l);

  let best = colord({ h, s: sat, l: startL });
  if (best.contrast(bg) >= targetRatio) return best.toHex();

  let lo = isDark ? startL : 5;
  let hi = isDark ? 92 : startL;
  for (let i = 0; i < 14; i++) {
    const mid = (lo + hi) / 2;
    const probe = colord({ h, s: sat, l: mid });
    if (probe.contrast(bg) >= targetRatio) {
      best = probe;
      if (isDark) hi = mid;
      else lo = mid;
    } else {
      if (isDark) lo = mid;
      else hi = mid;
    }
  }
  return best.toHex();
}

/**
 * Apply all semantic accent tokens on `:root` derived from `accentHex` and `isDark`.
 * Uses `colord` + `colord/plugins/a11y` to pick the higher-contrast ink (`#111215` vs `#ffffff`)
 * on `--accent-solid` and guarantee >= 4.5:1 WCAG AA readability for `--accent` text/icons.
 */
export function applyAccentTokens(accentHex: string, isDark: boolean): void {
  const solid = normalizeHexColor(accentHex) ?? DEFAULT_ACCENT_HEX;
  const base = colord(solid);
  const { r, g, b } = base.toRgb();

  const fg = base.contrast(DARK_INK) >= base.contrast(WHITE_INK) ? "#111215" : "#ffffff";
  const hover = (fg === "#111215" ? base.darken(0.06) : base.lighten(0.07)).toHex();
  const textAccent = ensureSurfaceContrastHex(base, isDark, 4.5);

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
