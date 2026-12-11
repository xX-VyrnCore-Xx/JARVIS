import { useEffect, useState } from "react";

/** The SVG path of a small line chart: values in 0-100 across a width x height box. Pure, so it is tested
 *  without drawing. Fewer than two points draw nothing. */
export function sparkPath(values: number[], width = 60, height = 16): string {
  if (values.length < 2) return "";
  const step = width / (values.length - 1);
  return values
    .map((v, i) => {
      const y = height - (Math.max(0, Math.min(100, v)) / 100) * (height - 2) - 1;
      return `${i === 0 ? "M" : "L"}${(i * step).toFixed(1)} ${y.toFixed(1)}`;
    })
    .join(" ");
}

/** The last `keep` readings of a value that changes over time (null readings are skipped). */
export function useHistory(value: number | null | undefined, keep = 30): number[] {
  const [h, setH] = useState<number[]>([]);
  useEffect(() => {
    if (value == null) return;
    setH((p) => [...p, value].slice(-keep));
  }, [value, keep]);
  return h;
}

/** A small trend line next to a load figure. Decorative: the number beside it carries the meaning. */
export function Spark({ values, hot }: { values: number[]; hot?: boolean }) {
  const d = sparkPath(values);
  if (!d) return null;
  return (
    <svg className={hot ? "spark spark-hot" : "spark"} viewBox="0 0 60 16" preserveAspectRatio="none" aria-hidden="true">
      <path d={d} fill="none" />
    </svg>
  );
}
