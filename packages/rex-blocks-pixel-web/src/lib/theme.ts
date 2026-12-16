export interface ThemePalette {
  bg: string;
  surface: string;
  surfaceHover: string;
  border: string;
  text: string;
  textMuted: string;
  accent: string;
  success: string;
  danger: string;
  warn: string;
  isDark: boolean;
}

export type ThemePresetId =
  | "auto"
  | "dark"
  | "light"
  | "tokyo-night"
  | "catppuccin-mocha"
  | "gruvbox-dark"
  | "nord"
  | "rose-pine"
  | "solarized-dark"
  | "github-light";

export interface ThemePreset {
  id: ThemePresetId;
  label: string;
  palette: ThemePalette | null;
}

export const THEME_PRESETS: Record<ThemePresetId, ThemePreset> = {
  auto: {
    id: "auto",
    label: "Auto",
    palette: null,
  },
  dark: {
    id: "dark",
    label: "Dark",
    palette: {
      bg: "#0c0c0e",
      surface: "#141417",
      surfaceHover: "#1c1c21",
      border: "#26262c",
      text: "#ececef",
      textMuted: "#8b8b96",
      accent: "#3b82f6",
      success: "#4ade80",
      danger: "#f87171",
      warn: "#fbbf24",
      isDark: true,
    },
  },
  light: {
    id: "light",
    label: "Light",
    palette: {
      bg: "#ffffff",
      surface: "#f7f7f8",
      surfaceHover: "#efeff1",
      border: "#e2e2e6",
      text: "#18181b",
      textMuted: "#6b6b76",
      accent: "#2563eb",
      success: "#16a34a",
      danger: "#dc2626",
      warn: "#d97706",
      isDark: false,
    },
  },
  "tokyo-night": {
    id: "tokyo-night",
    label: "Tokyo Night",
    palette: {
      bg: "#1a1b26",
      surface: "#24283b",
      surfaceHover: "#292e42",
      border: "#3b4261",
      text: "#c0caf5",
      textMuted: "#565f89",
      accent: "#7aa2f7",
      success: "#9ece6a",
      danger: "#f7768e",
      warn: "#e0af68",
      isDark: true,
    },
  },
  "catppuccin-mocha": {
    id: "catppuccin-mocha",
    label: "Catppuccin Mocha",
    palette: {
      bg: "#1e1e2e",
      surface: "#181825",
      surfaceHover: "#313244",
      border: "#45475a",
      text: "#cdd6f4",
      textMuted: "#a6adc8",
      accent: "#89b4fa",
      success: "#a6e3a1",
      danger: "#f38ba8",
      warn: "#f9e2af",
      isDark: true,
    },
  },
  "gruvbox-dark": {
    id: "gruvbox-dark",
    label: "Gruvbox Dark",
    palette: {
      bg: "#282828",
      surface: "#32302f",
      surfaceHover: "#3c3836",
      border: "#504945",
      text: "#ebdbb2",
      textMuted: "#a89984",
      accent: "#83a598",
      success: "#b8bb26",
      danger: "#fb4934",
      warn: "#fabd2f",
      isDark: true,
    },
  },
  nord: {
    id: "nord",
    label: "Nord",
    palette: {
      bg: "#2e3440",
      surface: "#3b4252",
      surfaceHover: "#434c5e",
      border: "#4c566a",
      text: "#eceff4",
      textMuted: "#d8dee9",
      accent: "#88c0d0",
      success: "#a3be8c",
      danger: "#bf616a",
      warn: "#ebcb8b",
      isDark: true,
    },
  },
  "rose-pine": {
    id: "rose-pine",
    label: "Rosé Pine",
    palette: {
      bg: "#191724",
      surface: "#1f1d2e",
      surfaceHover: "#26233a",
      border: "#403d52",
      text: "#e0def4",
      textMuted: "#908caa",
      accent: "#c4a7e7",
      success: "#9ccfd8",
      danger: "#eb6f92",
      warn: "#f6c177",
      isDark: true,
    },
  },
  "solarized-dark": {
    id: "solarized-dark",
    label: "Solarized Dark",
    palette: {
      bg: "#002b36",
      surface: "#073642",
      surfaceHover: "#0d4655",
      border: "#1a4b57",
      text: "#eee8d5",
      textMuted: "#93a1a1",
      accent: "#268bd2",
      success: "#859900",
      danger: "#dc322f",
      warn: "#b58900",
      isDark: true,
    },
  },
  "github-light": {
    id: "github-light",
    label: "GitHub Light",
    palette: {
      bg: "#ffffff",
      surface: "#f6f8fa",
      surfaceHover: "#eaeef2",
      border: "#d0d7de",
      text: "#1f2328",
      textMuted: "#656d76",
      accent: "#0969da",
      success: "#1a7f37",
      danger: "#cf222e",
      warn: "#9a6700",
      isDark: false,
    },
  },
};

export const THEME_PRESET_LIST: ThemePreset[] = Object.values(THEME_PRESETS);

export interface ParsedThemeParams {
  terminalTheme: ThemePalette | null;
  themePreset: ThemePresetId | null;
}

function decodeBase64Url(input: string): string {
  const normalized = input.replace(/-/g, "+").replace(/_/g, "/");
  const padLen = (4 - (normalized.length % 4)) % 4;
  const padded = normalized + "=".repeat(padLen);
  const binary = atob(padded);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return new TextDecoder().decode(bytes);
}

function isValidPalette(val: unknown): val is ThemePalette {
  if (!val || typeof val !== "object") return false;
  const obj = val as Record<string, unknown>;
  const stringKeys = [
    "bg",
    "surface",
    "surfaceHover",
    "border",
    "text",
    "textMuted",
    "accent",
    "success",
    "danger",
    "warn",
  ] as const;
  for (const key of stringKeys) {
    if (typeof obj[key] !== "string" || obj[key].length === 0) {
      return false;
    }
  }
  return typeof obj.isDark === "boolean";
}

export function isThemePresetId(value: string | null | undefined): value is ThemePresetId {
  return Boolean(value && Object.prototype.hasOwnProperty.call(THEME_PRESETS, value));
}

export function parseThemeParams(
  search: string = typeof window !== "undefined" ? window.location.search : "",
): ParsedThemeParams {
  if (!search) {
    return { terminalTheme: null, themePreset: null };
  }
  const params = new URLSearchParams(search);
  let terminalTheme: ThemePalette | null = null;
  const rawTheme = params.get("terminalTheme");
  if (rawTheme) {
    try {
      const parsed: unknown = JSON.parse(decodeBase64Url(rawTheme));
      if (isValidPalette(parsed)) {
        terminalTheme = parsed;
      }
    } catch {
      terminalTheme = null;
    }
  }

  const rawPreset = params.get("themePreset");
  const themePreset = isThemePresetId(rawPreset) ? rawPreset : null;

  return { terminalTheme, themePreset };
}

export function resolveThemePalette(
  presetId: ThemePresetId,
  terminalTheme: ThemePalette | null,
  systemDark?: boolean,
): ThemePalette {
  if (presetId === "auto") {
    if (terminalTheme) return terminalTheme;
    const isDark =
      systemDark ??
      (typeof window !== "undefined" && typeof window.matchMedia === "function"
        ? window.matchMedia("(prefers-color-scheme: dark)").matches
        : false);
    return (isDark ? THEME_PRESETS.dark.palette : THEME_PRESETS.light.palette)!;
  }
  const preset = THEME_PRESETS[presetId];
  return preset.palette ?? THEME_PRESETS.dark.palette!;
}

export function applyTheme(
  presetId: ThemePresetId,
  terminalTheme: ThemePalette | null,
  options?: { systemDark?: boolean; root?: HTMLElement },
): ThemePalette {
  const palette = resolveThemePalette(presetId, terminalTheme, options?.systemDark);
  const root =
    options?.root ?? (typeof document !== "undefined" ? document.documentElement : undefined);
  if (root) {
    root.style.setProperty("--bg", palette.bg);
    root.style.setProperty("--surface", palette.surface);
    root.style.setProperty("--surface-hover", palette.surfaceHover);
    root.style.setProperty("--border", palette.border);
    root.style.setProperty("--text", palette.text);
    root.style.setProperty("--text-muted", palette.textMuted);
    root.style.setProperty("--accent", palette.accent);
    root.style.setProperty("--success", palette.success);
    root.style.setProperty("--danger", palette.danger);
    root.style.setProperty("--warn", palette.warn);
    root.classList.toggle("dark", palette.isDark);
  }
  return palette;
}
