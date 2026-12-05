import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { getThemeMode, resolveTheme, setThemeMode, type ThemeMode } from "./theme";

beforeEach(() => {
  window.localStorage.clear();
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  window.localStorage.clear();
});

describe("theme preference storage", () => {
  it.each([null, "", "invalid", "DARK", "undefined"])("defaults to system for a missing or invalid preference: %s", (value) => {
    if (value !== null) window.localStorage.setItem("otto.theme", value);

    expect(getThemeMode()).toBe("system");
  });

  it.each<ThemeMode>(["system", "light", "dark"])("persists and reads %s using otto.theme", (mode) => {
    setThemeMode(mode);

    expect(window.localStorage.getItem("otto.theme")).toBe(mode);
    expect(getThemeMode()).toBe(mode);
  });

  it("safely defaults when the storage getter is inaccessible", () => {
    vi.spyOn(window, "localStorage", "get").mockImplementation(() => { throw new Error("storage denied"); });

    expect(getThemeMode()).toBe("system");
    expect(() => setThemeMode("dark")).not.toThrow();
  });

  it("handles storage read and write failures without throwing", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw new Error("storage read denied"); });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("storage full"); });

    expect(getThemeMode()).toBe("system");
    expect(() => setThemeMode("dark")).not.toThrow();
  });
});

describe("theme resolution", () => {
  it.each([true, false])("resolves system using the current color-scheme preference: %s", (dark) => {
    const matchMedia = vi.fn().mockReturnValue({ matches: dark });
    vi.stubGlobal("matchMedia", matchMedia);

    expect(resolveTheme("system")).toBe(dark ? "dark" : "light");
    expect(matchMedia).toHaveBeenCalledWith("(prefers-color-scheme: dark)");
  });

  it.each<ThemeMode>(["light", "dark"])("preserves an explicit %s override without querying the system", (mode) => {
    const matchMedia = vi.fn(() => { throw new Error("should not query"); });
    vi.stubGlobal("matchMedia", matchMedia);

    expect(resolveTheme(mode)).toBe(mode);
    expect(matchMedia).not.toHaveBeenCalled();
  });

  it("queries the current system preference on every resolution", () => {
    vi.stubGlobal("matchMedia", vi.fn().mockReturnValueOnce({ matches: true }).mockReturnValueOnce({ matches: false }));

    expect(resolveTheme("system")).toBe("dark");
    expect(resolveTheme("system")).toBe("light");
  });

  it.each([undefined, null, false, {}])("safely falls back to light when matchMedia is not a function: %s", (matchMedia) => {
    vi.stubGlobal("matchMedia", matchMedia);

    expect(resolveTheme("system")).toBe("light");
  });

  it("safely falls back to light if matchMedia throws", () => {
    vi.stubGlobal("matchMedia", vi.fn(() => { throw new Error("media queries unavailable"); }));

    expect(resolveTheme("system")).toBe("light");
  });

  it("supports storage and theme resolution without a window", () => {
    vi.stubGlobal("window", undefined);

    expect(getThemeMode()).toBe("system");
    expect(() => setThemeMode("system")).not.toThrow();
    expect(resolveTheme("system")).toBe("light");
    expect(resolveTheme("light")).toBe("light");
    expect(resolveTheme("dark")).toBe("dark");
  });
});
