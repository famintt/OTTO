import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { isDocumentHidden, startVisibleInterval } from "./visibility";

const setHidden = (hidden: boolean) => {
  Object.defineProperty(document, "hidden", { configurable: true, value: hidden });
  document.dispatchEvent(new Event("visibilitychange"));
};

beforeEach(() => {
  vi.useFakeTimers();
  Object.defineProperty(document, "hidden", { configurable: true, value: false });
});

afterEach(() => {
  Object.defineProperty(document, "hidden", { configurable: true, value: false });
  vi.useRealTimers();
});

describe("visibility-aware interval polling", () => {
  it("pauses ticks while hidden and immediately refreshes once when visible again", () => {
    const tick = vi.fn();
    const stop = startVisibleInterval(tick, 1000);
    expect(isDocumentHidden()).toBe(false);
    expect(tick).toHaveBeenCalledTimes(1);

    vi.advanceTimersByTime(2000);
    expect(tick).toHaveBeenCalledTimes(3);

    setHidden(true);
    expect(isDocumentHidden()).toBe(true);
    vi.advanceTimersByTime(10000);
    expect(tick).toHaveBeenCalledTimes(3);

    setHidden(false);
    expect(tick).toHaveBeenCalledTimes(4);
    vi.advanceTimersByTime(1000);
    expect(tick).toHaveBeenCalledTimes(5);

    stop();
    vi.advanceTimersByTime(5000);
    setHidden(true);
    setHidden(false);
    expect(tick).toHaveBeenCalledTimes(5);
  });

  it("starts paused when mounted while the document is already hidden", () => {
    Object.defineProperty(document, "hidden", { configurable: true, value: true });
    const tick = vi.fn();
    const stop = startVisibleInterval(tick, 1000);
    expect(tick).not.toHaveBeenCalled();

    vi.advanceTimersByTime(5000);
    expect(tick).not.toHaveBeenCalled();

    setHidden(false);
    expect(tick).toHaveBeenCalledTimes(1);
    stop();
  });
});
