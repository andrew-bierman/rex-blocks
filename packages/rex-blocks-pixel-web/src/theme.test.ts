import { describe, expect, test } from "bun:test";
import {
  applyTheme,
  parseThemeParams,
  resolveThemePalette,
  THEME_PRESET_LIST,
  THEME_PRESETS,
  type ThemePalette,
  type ThemePresetId,
} from "./lib/theme";

function createMockRoot() {
  const vars = new Map<string, string>();
  const classes = new Set<string>();
  const root = {
    style: {
      setProperty(name: string, value: string) {
        vars.set(name, value);
      },
    },
    classList: {
      toggle(name: string, force?: boolean) {
        if (force === undefined) {
          if (classes.has(name)) {
            classes.delete(name);
            return false;
          }
          classes.add(name);
          return true;
        }
        if (force) classes.add(name);
        else classes.delete(name);
        return force;
      },
    },
  };
  return { root: root as unknown as HTMLElement, vars, classes };
}

describe("THEME_PRESETS", () => {
  test("includes auto and all built-in presets", () => {
    const expectedIds: ThemePresetId[] = [
      "auto",
      "dark",
      "light",
      "tokyo-night",
      "catppuccin-mocha",
      "gruvbox-dark",
      "nord",
      "rose-pine",
      "solarized-dark",
      "github-light",
    ];
    expect(Object.keys(THEME_PRESETS)).toEqual(expectedIds);
    expect(THEME_PRESET_LIST.map((p) => p.id)).toEqual(expectedIds);
    expect(THEME_PRESETS.auto.palette).toBeNull();

    for (const id of expectedIds) {
      if (id === "auto") continue;
      const palette = THEME_PRESETS[id].palette;
      expect(palette).not.toBeNull();
      expect(palette!.bg).toMatch(/^#[0-9a-f]{6}$/i);
      expect(palette!.surface).toMatch(/^#[0-9a-f]{6}$/i);
      expect(palette!.surfaceHover).toMatch(/^#[0-9a-f]{6}$/i);
      expect(palette!.border).toMatch(/^#[0-9a-f]{6}$/i);
      expect(palette!.text).toMatch(/^#[0-9a-f]{6}$/i);
      expect(palette!.textMuted).toMatch(/^#[0-9a-f]{6}$/i);
      expect(palette!.accent).toMatch(/^#[0-9a-f]{6}$/i);
      expect(palette!.success).toMatch(/^#[0-9a-f]{6}$/i);
      expect(palette!.danger).toMatch(/^#[0-9a-f]{6}$/i);
      expect(palette!.warn).toMatch(/^#[0-9a-f]{6}$/i);
      expect(typeof palette!.isDark).toBe("boolean");
    }
  });
});

describe("parseThemeParams", () => {
  test("parses valid base64url terminalTheme and themePreset", () => {
    const terminalPalette: ThemePalette = {
      bg: "#101112",
      surface: "#1a1b1c",
      surfaceHover: "#222325",
      border: "#2c2d30",
      text: "#f0f1f2",
      textMuted: "#909192",
      accent: "#5d9cff",
      success: "#30a46c",
      danger: "#e5484d",
      warn: "#f5a524",
      isDark: true,
    };
    const b64 = Buffer.from(JSON.stringify(terminalPalette), "utf8").toString("base64url");
    const parsed = parseThemeParams(`?token=secret&terminalTheme=${b64}&themePreset=nord`);

    expect(parsed.terminalTheme).toEqual(terminalPalette);
    expect(parsed.themePreset).toBe("nord");
  });

  test("ignores malformed terminalTheme and unknown themePreset", () => {
    const parsed = parseThemeParams("?terminalTheme=not-valid-base64!!!&themePreset=unknown-theme");
    expect(parsed.terminalTheme).toBeNull();
    expect(parsed.themePreset).toBeNull();
  });

  test("returns nulls for empty search", () => {
    expect(parseThemeParams("")).toEqual({ terminalTheme: null, themePreset: null });
  });
});

describe("applyTheme", () => {
  test("applies live terminalTheme when preset is auto", () => {
    const terminalPalette: ThemePalette = {
      bg: "#112233",
      surface: "#1a2b3c",
      surfaceHover: "#223344",
      border: "#334455",
      text: "#ddeeff",
      textMuted: "#8899aa",
      accent: "#44aaff",
      success: "#22cc66",
      danger: "#ee4455",
      warn: "#ffaa22",
      isDark: true,
    };
    const { root, vars, classes } = createMockRoot();
    const applied = applyTheme("auto", terminalPalette, { root, systemDark: false });

    expect(applied).toEqual(terminalPalette);
    expect(vars.get("--bg")).toBe("#112233");
    expect(vars.get("--surface")).toBe("#1a2b3c");
    expect(vars.get("--surface-hover")).toBe("#223344");
    expect(vars.get("--border")).toBe("#334455");
    expect(vars.get("--text")).toBe("#ddeeff");
    expect(vars.get("--text-muted")).toBe("#8899aa");
    expect(vars.get("--accent")).toBe("#44aaff");
    expect(vars.get("--success")).toBe("#22cc66");
    expect(vars.get("--danger")).toBe("#ee4455");
    expect(vars.get("--warn")).toBe("#ffaa22");
    expect(classes.has("dark")).toBe(true);
  });

  test("falls back to systemDark/light when preset is auto and terminalTheme is null", () => {
    const { root: darkRoot, vars: darkVars, classes: darkClasses } = createMockRoot();
    applyTheme("auto", null, { root: darkRoot, systemDark: true });
    expect(darkVars.get("--bg")).toBe(THEME_PRESETS.dark.palette!.bg);
    expect(darkClasses.has("dark")).toBe(true);

    const { root: lightRoot, vars: lightVars, classes: lightClasses } = createMockRoot();
    applyTheme("auto", null, { root: lightRoot, systemDark: false });
    expect(lightVars.get("--bg")).toBe(THEME_PRESETS.light.palette!.bg);
    expect(lightClasses.has("dark")).toBe(false);
  });

  test("overrides terminalTheme when explicit preset is selected", () => {
    const terminalPalette = THEME_PRESETS.dark.palette!;
    const { root, vars, classes } = createMockRoot();
    applyTheme("github-light", terminalPalette, { root, systemDark: true });

    expect(vars.get("--bg")).toBe(THEME_PRESETS["github-light"].palette!.bg);
    expect(vars.get("--accent")).toBe(THEME_PRESETS["github-light"].palette!.accent);
    expect(classes.has("dark")).toBe(false);

    const tokyo = resolveThemePalette("tokyo-night", terminalPalette);
    expect(tokyo).toEqual(THEME_PRESETS["tokyo-night"].palette!);
  });
});
