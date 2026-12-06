import {
  argbFromHex,
  hexFromArgb,
  themeFromSourceColor,
} from "@material/material-color-utilities";

export type ThemeMode = "dark" | "light" | "system";
export type ThemeSource = "auto" | "manual";

export type ThemeSettings = {
  source: ThemeSource;
  seedColor: string;
  mode: ThemeMode;
};

export const DEFAULT_THEME_SETTINGS: ThemeSettings = {
  source: "auto",
  seedColor: "#A8C7FA",
  mode: "dark",
};

export const THEME_PRESETS = [
  "#A8C7FA", // Kite blue
  "#7DD3FC", // Sky
  "#A7F3D0", // Mint
  "#FBCFE8", // Pink
  "#FDE68A", // Amber
  "#C4B5FD", // Violet
];

type SchemeLike = Record<string, unknown>;

function toHex(value: unknown): string | null {
  if (typeof value === "number" && Number.isFinite(value)) {
    return hexFromArgb(value);
  }
  if (typeof value === "string") {
    const v = value.trim();
    if (/^#[0-9a-fA-F]{6}$/.test(v)) return v.toLowerCase();
    if (/^#[0-9a-fA-F]{8}$/.test(v)) return `#${v.slice(3).toLowerCase()}`; // strip alpha (#AARRGGBB)
  }
  return null;
}

function pick(source: SchemeLike, ...keys: string[]): string | null {
  for (const key of keys) {
    if (key in source) {
      const hex = toHex(source[key]);
      if (hex) return hex;
    }
  }
  return null;
}

function schemeToTokens(scheme: SchemeLike): Record<string, string> {
  const map: Record<string, string[]> = {
    primary: ["primary"],
    "on-primary": ["onPrimary"],
    "primary-container": ["primaryContainer"],
    "on-primary-container": ["onPrimaryContainer"],
    secondary: ["secondary"],
    "on-secondary": ["onSecondary"],
    "secondary-container": ["secondaryContainer"],
    "on-secondary-container": ["onSecondaryContainer"],
    tertiary: ["tertiary"],
    "on-tertiary": ["onTertiary"],
    "tertiary-container": ["tertiaryContainer"],
    "on-tertiary-container": ["onTertiaryContainer"],
    error: ["error"],
    "on-error": ["onError"],
    "error-container": ["errorContainer"],
    "on-error-container": ["onErrorContainer"],
    surface: ["surface"],
    "surface-dim": ["surfaceDim"],
    "surface-bright": ["surfaceBright"],
    "surface-container-lowest": ["surfaceContainerLowest"],
    "surface-container-low": ["surfaceContainerLow"],
    "surface-container": ["surfaceContainer"],
    "surface-container-high": ["surfaceContainerHigh"],
    "surface-container-highest": ["surfaceContainerHighest"],
    "on-surface": ["onSurface"],
    "on-surface-variant": ["onSurfaceVariant"],
    outline: ["outline"],
    "outline-variant": ["outlineVariant"],
  };

  const tokens: Record<string, string> = {};
  for (const [token, keys] of Object.entries(map)) {
    const hex = pick(scheme, ...keys);
    if (hex) tokens[token] = hex;
  }
  return tokens;
}

function schemeFromGenerated(dark: boolean, seedHex: string): Record<string, string> {
  const theme = themeFromSourceColor(argbFromHex(seedHex));
  const scheme = dark ? theme.schemes.dark : theme.schemes.light;
  // material-color-utilities scheme exposes properties as ARGB numbers
  return schemeToTokens(scheme as unknown as SchemeLike);
}

function applyTokens(tokens: Record<string, string>, dark: boolean) {
  const root = document.documentElement;
  for (const [name, value] of Object.entries(tokens)) {
    root.style.setProperty(`--md-sys-color-${name}`, value);
  }
  // Derived success tokens if not provided (keep readable in both modes)
  if (!tokens["success"]) {
    root.style.setProperty("--md-sys-color-success", dark ? "#8fd5a6" : "#2e6a4a");
    root.style.setProperty("--md-sys-color-on-success", dark ? "#00391e" : "#ffffff");
    root.style.setProperty("--md-sys-color-success-container", dark ? "#1f4f34" : "#b8f1cd");
    root.style.setProperty("--md-sys-color-on-success-container", dark ? "#abf2c1" : "#002111");
  }
  root.style.colorScheme = dark ? "dark" : "light";
}

function resolveDark(mode: ThemeMode): boolean {
  if (mode === "dark") return true;
  if (mode === "light") return false;
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
}

export type PalettePayload = {
  seedColor?: string | null;
  dark?: Record<string, string> | null;
  light?: Record<string, string> | null;
  mode?: ThemeMode | null;
  source?: string | null;
};

export function normalizeHex(input: string | null | undefined, fallback = "#A8C7FA"): string {
  const v = (input || "").trim();
  if (/^#[0-9a-fA-F]{6}$/.test(v)) return v.toUpperCase();
  return fallback.toUpperCase();
}

export function applyTheme(settings: ThemeSettings, palette?: PalettePayload | null) {
  const dark = resolveDark(settings.mode);
  const seed = normalizeHex(palette?.seedColor || settings.seedColor, settings.seedColor);
  const generated = schemeFromGenerated(dark, seed);

  // Prefer the ready scheme from Noctalia, but fill any roles it does not provide
  // (community palettes are often partial) from the seed-generated MD3 scheme.
  const ready = dark ? palette?.dark : palette?.light;
  const other = dark ? palette?.light : palette?.dark;
  const overrides = ready && Object.keys(ready).length > 0
    ? ready
    : other && Object.keys(other).length > 0
      ? other
      : null;

  if (overrides) {
    const tokens = { ...generated };
    for (const [name, value] of Object.entries(overrides)) {
      const hex = toHex(value);
      if (hex) tokens[name] = hex;
    }
    applyTokens(tokens, dark);
    return { dark, seed };
  }

  applyTokens(generated, dark);
  return { dark, seed };
}
