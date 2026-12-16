import type { Theme } from "@zenbu-labs/pixel";

export interface PixelAppConfig {
  bridgeUrl: string;
  transparent: boolean;
  theme?: string;
}

export interface TerminalThemePayload {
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

function rgbaToHex(rgba: readonly number[]): string {
  const r = Math.max(0, Math.min(255, Math.round(rgba[0] ?? 0)))
    .toString(16)
    .padStart(2, "0");
  const g = Math.max(0, Math.min(255, Math.round(rgba[1] ?? 0)))
    .toString(16)
    .padStart(2, "0");
  const b = Math.max(0, Math.min(255, Math.round(rgba[2] ?? 0)))
    .toString(16)
    .padStart(2, "0");
  return `#${r}${g}${b}`;
}

function isDarkColor(rgba: readonly number[]): boolean {
  const r = rgba[0] ?? 0;
  const g = rgba[1] ?? 0;
  const b = rgba[2] ?? 0;
  return (0.299 * r + 0.587 * g + 0.114 * b) / 255 < 0.5;
}

export function buildTerminalThemePayload(theme: Theme): TerminalThemePayload {
  return {
    bg: rgbaToHex(theme.bg),
    surface: rgbaToHex(theme.field),
    surfaceHover: rgbaToHex(theme.hover),
    border: rgbaToHex(theme.hairline),
    text: rgbaToHex(theme.fg),
    textMuted: rgbaToHex(theme.muted),
    accent: rgbaToHex(theme.accent),
    success: rgbaToHex(theme.green),
    danger: rgbaToHex(theme.red),
    warn: rgbaToHex(theme.yellow),
    isDark: isDarkColor(theme.bg),
  };
}

export function buildWebViewSrc(
  bridgeUrl: string,
  theme?: Theme | null,
  themePreset?: string,
): string {
  const url = new URL(bridgeUrl);
  if (theme) {
    const payload = buildTerminalThemePayload(theme);
    const b64 = Buffer.from(JSON.stringify(payload), "utf8").toString("base64url");
    url.searchParams.set("terminalTheme", b64);
  }
  if (themePreset) {
    url.searchParams.set("themePreset", themePreset);
  }
  return url.toString();
}

export function parsePixelAppConfig(
  argv: string[] = process.argv.slice(2),
  env: Record<string, string | undefined> = process.env,
): PixelAppConfig {
  let bridgeUrl = env.REX_BLOCKS_URL ?? "";
  let transparent = env.REX_BLOCKS_TRANSPARENT === "1";
  let theme = env.REX_BLOCKS_THEME || undefined;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--url" && i + 1 < argv.length) {
      bridgeUrl = argv[i + 1];
      i += 1;
    } else if (arg === "--transparent") {
      transparent = true;
    } else if (arg === "--theme" && i + 1 < argv.length) {
      theme = argv[i + 1];
      i += 1;
    }
  }

  if (!bridgeUrl) {
    throw new Error("Missing bridge URL (--url or REX_BLOCKS_URL).");
  }

  return { bridgeUrl, transparent, theme };
}
