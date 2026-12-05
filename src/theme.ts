export type ThemeMode = "system" | "light" | "dark";

const THEME_KEY = "otto.theme";

export function getThemeMode(): ThemeMode {
  try {
    const mode = typeof window !== "undefined" ? window.localStorage.getItem(THEME_KEY) : null;
    return mode === "light" || mode === "dark" ? mode : "system";
  } catch {
    return "system";
  }
}

export function setThemeMode(mode: ThemeMode): void {
  try {
    if (typeof window !== "undefined") window.localStorage.setItem(THEME_KEY, mode);
  } catch {
    // Theme persistence is optional when browser storage is unavailable.
  }
}

export function resolveTheme(mode: ThemeMode): "light" | "dark" {
  if (mode !== "system") return mode;
  try {
    return typeof window !== "undefined"
      && typeof window.matchMedia === "function"
      && window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  } catch {
    return "light";
  }
}

export function syncThemeDocument(mode?: ThemeMode): "light" | "dark" {
  const resolved = resolveTheme(mode ?? getThemeMode());
  if (typeof document !== "undefined") {
    document.documentElement.dataset.theme = resolved;
  }
  return resolved;
}

export function applyThemeMode(mode: ThemeMode): "light" | "dark" {
  setThemeMode(mode);
  const resolved = syncThemeDocument(mode);
  if (typeof window !== "undefined" && typeof window.dispatchEvent === "function") {
    window.dispatchEvent(new CustomEvent("otto:theme-change", { detail: mode }));
  }
  return resolved;
}

export function subscribeSystemTheme(onChange: () => void): () => void {
  if (typeof window === "undefined" || typeof window.matchMedia !== "function") return () => {};
  let media: MediaQueryList | null = null;
  try {
    media = window.matchMedia("(prefers-color-scheme: dark)");
  } catch {
    return () => {};
  }
  if (!media) return () => {};
  const handler = () => {
    if (getThemeMode() === "system") onChange();
  };
  if (typeof media.addEventListener === "function") {
    media.addEventListener("change", handler);
    return () => { media?.removeEventListener("change", handler); };
  }
  if (typeof media.addListener === "function") {
    media.addListener(handler);
    return () => { media?.removeListener(handler); };
  }
  return () => {};
}
