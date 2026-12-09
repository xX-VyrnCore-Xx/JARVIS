import { describe, expect, it } from "vitest";
import { wantsDemo } from "../core/preview";

describe("demo data is only for development and the Mac preview", () => {
  it("is off in a release build, whatever the address says", () => {
    expect(wantsDemo({}, "")).toBe(false);
    expect(wantsDemo({}, "#demo")).toBe(false);
    expect(wantsDemo({ DEV: false, VITE_PREVIEW: "0" }, "#demo")).toBe(false);
  });
  it("is on in development at #demo, and in the preview build", () => {
    expect(wantsDemo({ DEV: true }, "#demo")).toBe(true);
    expect(wantsDemo({ DEV: true }, "")).toBe(false);
    expect(wantsDemo({ VITE_PREVIEW: "1" }, "")).toBe(true);
  });
});
