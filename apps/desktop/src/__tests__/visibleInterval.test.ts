import { afterEach, describe, expect, it, vi } from "vitest";
import { visibleInterval } from "../core/visibleInterval";

describe("TEST-PERF-901 polling stops while the window is hidden", () => {
  afterEach(() => {
    vi.useRealTimers();
    Object.defineProperty(document, "hidden", { value: false, configurable: true });
  });

  it("runs while visible, skips while hidden, resumes when visible again, and clearInterval stops it", () => {
    vi.useFakeTimers();
    const fn = vi.fn();
    const id = visibleInterval(fn, 1000);
    vi.advanceTimersByTime(3000);
    expect(fn).toHaveBeenCalledTimes(3);
    Object.defineProperty(document, "hidden", { value: true, configurable: true });
    vi.advanceTimersByTime(5000);
    expect(fn).toHaveBeenCalledTimes(3);
    Object.defineProperty(document, "hidden", { value: false, configurable: true });
    vi.advanceTimersByTime(1000);
    expect(fn).toHaveBeenCalledTimes(4);
    clearInterval(id);
    vi.advanceTimersByTime(5000);
    expect(fn).toHaveBeenCalledTimes(4);
  });
});
