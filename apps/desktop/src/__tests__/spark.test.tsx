import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import { Spark, sparkPath } from "../ui/Spark";

describe("trend line", () => {
  it("draws nothing for fewer than two readings and stays inside the box", () => {
    expect(sparkPath([])).toBe("");
    expect(sparkPath([50])).toBe("");
    const d = sparkPath([0, 100, 250, -20], 60, 16);
    const ys = [...d.matchAll(/[ML][\d.]+ ([\d.]+)/g)].map((m) => Number(m[1]));
    expect(ys).toHaveLength(4);
    for (const y of ys) { expect(y).toBeGreaterThanOrEqual(0); expect(y).toBeLessThanOrEqual(16); }
    expect(ys[1]).toBeLessThan(ys[0]);
  });
  it("is decorative and marks a high load", () => {
    const { container } = render(<Spark values={[10, 90]} hot />);
    const svg = container.querySelector("svg")!;
    expect(svg.getAttribute("aria-hidden")).toBe("true");
    expect(svg.getAttribute("class")).toContain("spark-hot");
    expect(render(<Spark values={[5]} />).container.querySelector("svg")).toBeNull();
  });
});
