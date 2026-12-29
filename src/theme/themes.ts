export interface ShiftDeckTheme {
  id: string;
  name: string;
  mode: "light" | "dark";
  canvas: string;
  card: string;
  pill: string;
  elevated: string;
  ink: string;
  ink2: string;
  accent: string;
  onAccent: string;
  hairline: string;
  positive: string;
  negative: string;
  highlight: string;
  swatches: [string, string, string];
}

const LIGHT_SEMANTIC = {
  hairline: "rgba(0, 0, 0, 0.065)",
  positive: "#15803D",
  negative: "#DC2626",
  highlight: "#F59E0B",
} as const;

const DARK_SEMANTIC = {
  hairline: "rgba(255, 255, 255, 0.09)",
  positive: "#34D399",
  negative: "#F87171",
  highlight: "#F59E0B",
} as const;

/**
 * 9 Light + 9 Dark editorial palettes.
 */
export const SHIFTDECK_THEMES: ShiftDeckTheme[] = [
  // --- LIGHT (9) ---
  {
    id: "classic_white",
    name: "Classic White",
    mode: "light",
    canvas: "#FAFAFA",
    card: "#FFFFFF",
    pill: "#F2F2F2",
    elevated: "#E8E8EA",
    ink: "#141414",
    ink2: "#6B6B70",
    accent: "#141414",
    onAccent: "#FFFFFF",
    ...LIGHT_SEMANTIC,
    swatches: ["#FFFFFF", "#DADADC", "#141414"],
  },
  {
    id: "porcelain",
    name: "Porcelain",
    mode: "light",
    canvas: "#F3F3EE",
    card: "#FCFBF8",
    pill: "#E7E7E0",
    elevated: "#DADAD2",
    ink: "#1C1D1B",
    ink2: "#656567",
    accent: "#474749",
    onAccent: "#FFFFFF",
    ...LIGHT_SEMANTIC,
    swatches: ["#F3F3EE", "#DADAD2", "#474749"],
  },
  {
    id: "glacier",
    name: "Glacier",
    mode: "light",
    canvas: "#F2F7FB",
    card: "#FFFFFF",
    pill: "#E2EEF7",
    elevated: "#D2E4F2",
    ink: "#102030",
    ink2: "#526A80",
    accent: "#2D6390",
    onAccent: "#FFFFFF",
    ...LIGHT_SEMANTIC,
    swatches: ["#E2EEF7", "#9BBFD9", "#2D6390"],
  },
  {
    id: "cashmere",
    name: "Cashmere",
    mode: "light",
    canvas: "#F5F2EC",
    card: "#FCFBF8",
    pill: "#E8E2D7",
    elevated: "#DCD3C4",
    ink: "#231E16",
    ink2: "#68604D",
    accent: "#5D5340",
    onAccent: "#FCFBF8",
    ...LIGHT_SEMANTIC,
    swatches: ["#F5F2EC", "#DCD3C4", "#5D5340"],
  },
  {
    id: "rose_quartz",
    name: "Rose Quartz",
    mode: "light",
    canvas: "#FAF6F4",
    card: "#FFFFFF",
    pill: "#F0E6E2",
    elevated: "#E4D5CF",
    ink: "#261A1B",
    ink2: "#755E60",
    accent: "#B85A63",
    onAccent: "#FFFFFF",
    ...LIGHT_SEMANTIC,
    swatches: ["#F0E6E2", "#D9A7AC", "#B85A63"],
  },
  {
    id: "botanical",
    name: "Botanical",
    mode: "light",
    canvas: "#F4F5F0",
    card: "#FFFFFF",
    pill: "#E4E9DF",
    elevated: "#D6DEC9",
    ink: "#1A241A",
    ink2: "#5A6B56",
    accent: "#3E563D",
    onAccent: "#FFFFFF",
    ...LIGHT_SEMANTIC,
    swatches: ["#E4E9DF", "#A4B89F", "#3E563D"],
  },
  {
    id: "bordeaux",
    name: "Bordeaux",
    mode: "light",
    canvas: "#F6F4EC",
    card: "#FDFCF9",
    pill: "#ECE8DA",
    elevated: "#DFD9C5",
    ink: "#211516",
    ink2: "#6C5A5C",
    accent: "#9B212C",
    onAccent: "#FFFFFF",
    ...LIGHT_SEMANTIC,
    swatches: ["#ECE8DA", "#C78B91", "#9B212C"],
  },
  {
    id: "peach_aqua",
    name: "Peach Aqua",
    mode: "light",
    canvas: "#FCF7F2",
    card: "#FFFFFF",
    pill: "#F5EAE0",
    elevated: "#EAD9CA",
    ink: "#1F2422",
    ink2: "#636E6A",
    accent: "#4A7E71",
    onAccent: "#FFFFFF",
    ...LIGHT_SEMANTIC,
    swatches: ["#F5EAE0", "#B5CFC8", "#4A7E71"],
  },
  {
    id: "sky_cream",
    name: "Sky Cream",
    mode: "light",
    canvas: "#F9F7F4",
    card: "#FFFFFF",
    pill: "#EBF1F6",
    elevated: "#DCE7F0",
    ink: "#17222D",
    ink2: "#5A6D7E",
    accent: "#3D7AA6",
    onAccent: "#FFFFFF",
    ...LIGHT_SEMANTIC,
    swatches: ["#EBF1F6", "#9FC2DC", "#3D7AA6"],
  },

  // --- DARK (9) ---
  {
    id: "classic_dark",
    name: "Classic Dark",
    mode: "dark",
    canvas: "#09090B",
    card: "#131316",
    pill: "#1D1D21",
    elevated: "#27272C",
    ink: "#F5F5F7",
    ink2: "#8E8E93",
    accent: "#F5F5F7",
    onAccent: "#09090B",
    ...DARK_SEMANTIC,
    swatches: ["#09090B", "#27272C", "#F5F5F7"],
  },
  {
    id: "obsidian",
    name: "Obsidian",
    mode: "dark",
    canvas: "#0C0E12",
    card: "#151920",
    pill: "#202630",
    elevated: "#2B3340",
    ink: "#F3F4F6",
    ink2: "#94A3B8",
    accent: "#E59A62",
    onAccent: "#121418",
    ...DARK_SEMANTIC,
    swatches: ["#0C0E12", "#2B3340", "#E59A62"],
  },
  {
    id: "nightfall",
    name: "Nightfall",
    mode: "dark",
    canvas: "#0A101D",
    card: "#111A2E",
    pill: "#1A2742",
    elevated: "#243558",
    ink: "#F1F5F9",
    ink2: "#94A6C4",
    accent: "#8BBCE8",
    onAccent: "#0A1221",
    ...DARK_SEMANTIC,
    swatches: ["#0A101D", "#243558", "#8BBCE8"],
  },
  {
    id: "pinewood",
    name: "Pinewood",
    mode: "dark",
    canvas: "#0B120F",
    card: "#131D18",
    pill: "#1D2B24",
    elevated: "#283A31",
    ink: "#F0F4F1",
    ink2: "#91A69A",
    accent: "#8CC49E",
    onAccent: "#0D1712",
    ...DARK_SEMANTIC,
    swatches: ["#0B120F", "#283A31", "#8CC49E"],
  },
  {
    id: "velvet_plum",
    name: "Velvet Plum",
    mode: "dark",
    canvas: "#110D10",
    card: "#1B1419",
    pill: "#281E25",
    elevated: "#362832",
    ink: "#F6EEF2",
    ink2: "#AC95A2",
    accent: "#E2A6B8",
    onAccent: "#1B1217",
    ...DARK_SEMANTIC,
    swatches: ["#110D10", "#362832", "#E2A6B8"],
  },
  {
    id: "twilight",
    name: "Twilight",
    mode: "dark",
    canvas: "#0E0F18",
    card: "#171926",
    pill: "#232639",
    elevated: "#30344D",
    ink: "#F3F1F7",
    ink2: "#9B9EB8",
    accent: "#C4B5FD",
    onAccent: "#141322",
    ...DARK_SEMANTIC,
    swatches: ["#0E0F18", "#30344D", "#C4B5FD"],
  },
  {
    id: "mocha_gold",
    name: "Mocha Gold",
    mode: "dark",
    canvas: "#100F0D",
    card: "#1A1815",
    pill: "#26231F",
    elevated: "#34302A",
    ink: "#F6F2EA",
    ink2: "#A8A093",
    accent: "#E4D5B7",
    onAccent: "#171512",
    ...DARK_SEMANTIC,
    swatches: ["#100F0D", "#34302A", "#E4D5B7"],
  },
  {
    id: "cobalt",
    name: "Cobalt",
    mode: "dark",
    canvas: "#0B0D1D",
    card: "#131630",
    pill: "#1D2247",
    elevated: "#282F61",
    ink: "#F0F4FA",
    ink2: "#96A3C9",
    accent: "#9CC0E8",
    onAccent: "#0E122B",
    ...DARK_SEMANTIC,
    swatches: ["#0B0D1D", "#282F61", "#9CC0E8"],
  },
  {
    id: "emerald_lime",
    name: "Emerald Lime",
    mode: "dark",
    canvas: "#0A110A",
    card: "#121C12",
    pill: "#1B2B1B",
    elevated: "#263C26",
    ink: "#F0F5EE",
    ink2: "#8FA88D",
    accent: "#BCEE82",
    onAccent: "#101C0D",
    ...DARK_SEMANTIC,
    swatches: ["#0A110A", "#263C26", "#BCEE82"],
  },
];

export const DEFAULT_LIGHT_THEME_ID = "classic_white";
export const DEFAULT_DARK_THEME_ID = "classic_dark";
/** Follows the light/dark preference of Windows. */
export const SYSTEM_THEME_ID = "system";

const CSS_VARIABLES = {
  "--canvas": "canvas",
  "--card": "card",
  "--pill": "pill",
  "--elevated": "elevated",
  "--ink": "ink",
  "--ink-2": "ink2",
  "--accent": "accent",
  "--on-accent": "onAccent",
  "--hairline": "hairline",
  "--positive": "positive",
  "--negative": "negative",
  "--highlight": "highlight",
} as const satisfies Record<string, keyof ShiftDeckTheme>;

/** Copies the colors of a theme into the CSS variables. */
function applyTheme(themeId: string): void {
  const theme = SHIFTDECK_THEMES.find((t) => t.id === themeId) ?? SHIFTDECK_THEMES[0];
  const root = document.documentElement;
  root.dataset.theme = theme.mode;
  for (const [variable, role] of Object.entries(CSS_VARIABLES)) {
    root.style.setProperty(variable, theme[role]);
  }
}

/** Applies a theme and, for "system", keeps following Windows. Returns the function that stops. */
export function watchTheme(themeId: string): () => void {
  if (themeId !== SYSTEM_THEME_ID) {
    applyTheme(themeId);
    return () => {};
  }
  const dark = window.matchMedia("(prefers-color-scheme: dark)");
  const apply = () => applyTheme(dark.matches ? DEFAULT_DARK_THEME_ID : DEFAULT_LIGHT_THEME_ID);
  apply();
  dark.addEventListener("change", apply);
  return () => dark.removeEventListener("change", apply);
}
