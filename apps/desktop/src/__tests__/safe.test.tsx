import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import { ArtifactBody, parseChart, parseCsv, Rendered } from "../render/Safe";
import type { MessageFormat } from "../core/types";

const FORBIDDEN = "script, iframe, object, embed, form, input, textarea, button, link, meta, base, style, audio, video, canvas, foreignObject, a, img, svg";

/** What may exist in rendered content: text, structure, and (for charts only) our own svg. */
function audit(root: HTMLElement, allowSvg = false) {
  const bad = Array.from(root.querySelectorAll(FORBIDDEN)).filter((e) => !(allowSvg && e.closest("figure.chart")));
  expect(bad.map((e) => e.tagName)).toEqual([]);
  for (const el of Array.from(root.querySelectorAll("*"))) {
    for (const a of Array.from(el.attributes)) {
      expect(a.name.startsWith("on"), `${el.tagName}.${a.name}`).toBe(false);
      expect(["style", "href", "src", "srcdoc", "xlink:href", "formaction", "action", "data"].includes(a.name), `${el.tagName}.${a.name}`).toBe(false);
      expect(a.value.toLowerCase().includes("javascript:"), `${el.tagName}.${a.name}`).toBe(false);
    }
  }
  expect((window as unknown as { __pwned?: number }).__pwned).toBeUndefined();
}

const PAYLOADS = [
  "<script>window.__pwned=1</script>", "<img src=x onerror=window.__pwned=1>", "<svg onload=window.__pwned=1><circle/></svg>",
  "[click](javascript:window.__pwned=1)", "[x](data:text/html,<script>window.__pwned=1</script>)", "![x](javascript:window.__pwned=1)",
  "<iframe src=//evil.example></iframe>", "<a href='javascript:window.__pwned=1'>x</a>", "<meta http-equiv=refresh content='0;url=//evil.example'>",
  "<style>*{display:none}</style>", "<form action=//evil.example><input name=x></form>", "[ref][1]\n\n[1]: javascript:window.__pwned=1",
  "<javascript:window.__pwned=1>", "<http://evil.example/x>", "`<script>window.__pwned=1</script>`", "<details open ontoggle=window.__pwned=1>",
  '<math><mtext><table><mglyph><style><!--</style><img title="--&gt;&lt;img src=1 onerror=window.__pwned=1&gt;">',
  "&lt;script&gt;window.__pwned=1&lt;/script&gt;", "<<script>script>window.__pwned=1<</script>/script>", "[a](<javascript:window.__pwned=1>)",
  "<base href=//evil.example>", "<object data=//evil.example></object>", "<embed src=//evil.example>", "<video src=x onerror=window.__pwned=1>",
  "<input autofocus onfocus=window.__pwned=1>", "| a | b |\n|---|---|\n| <img src=x onerror=window.__pwned=1> | [x](javascript:window.__pwned=1) |",
  "<a href=\"&#106;avascript:window.__pwned=1\">x</a>", "[x](&#106;avascript:window.__pwned=1)", "<svg><use href=\"data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=#a\"/></svg>",
  "\u0000<script>window.__pwned=1</script>", "<scr<script>ipt>window.__pwned=1</scr</script>ipt>",
];
const FORMATS: MessageFormat[] = ["text", "markdown", "code", "html", "table", "chart"];

describe("test_ux_002_untrusted_content_cannot_execute", () => {
  it.each(FORMATS)("the %s renderer produces no active element or attribute for any payload", (format) => {
    for (const p of PAYLOADS) {
      const { container, unmount } = render(<Rendered format={format} body={p} />);
      audit(container);
      unmount();
    }
  });

  it("HTML is shown as its own source and says so", () => {
    const body = "<b onclick=window.__pwned=1>bold</b><script>window.__pwned=1</script>";
    const { container } = render(<Rendered format="html" body={body} />);
    expect(container.querySelector("b, script")).toBeNull();
    expect(container.textContent).toContain(body);
    expect(container.textContent).toContain("HTML is shown as text, never run");
  });

  it("Markdown keeps its structure but links are shown, not followed", () => {
    const md = "# Title\n\nSome **bold** and *em* with `code` and a [site](https://example.org/x) and [bad](javascript:alert(1)).\n\n- one\n- two\n\n1. a\n2. b\n\n> quote\n\n```\nlet x = 1 < 2;\n```\n\n| h1 | h2 |\n|----|----|\n| a | b |\n\n---\n";
    const { container } = render(<Rendered format="markdown" body={md} />);
    audit(container);
    expect(container.querySelector("h1")?.textContent).toBe("Title");
    expect(container.querySelector("strong")?.textContent).toBe("bold");
    expect(container.querySelectorAll("li")).toHaveLength(4);
    expect(container.querySelector("blockquote")?.textContent).toContain("quote");
    expect(container.querySelector("pre code")?.textContent).toContain("let x = 1 < 2;");
    expect(container.querySelectorAll("th")).toHaveLength(2);
    expect(container.textContent).toContain("site (https://example.org/x)");
    expect(container.textContent).toContain("bad");
    expect(container.textContent).not.toContain("javascript:");
    expect(container.querySelector("hr")).not.toBeNull();
  });

  it("images in content are never loaded: only their description is shown", () => {
    const { container } = render(<Rendered format="markdown" body="![a cat](https://evil.example/track.png)" />);
    expect(container.querySelector("img")).toBeNull();
    expect(container.textContent).toContain("[image: a cat]");
  });

  it("pathological input is bounded in time and size", () => {
    for (const body of [">".repeat(20000), "*".repeat(30000), "[".repeat(20000), "<".repeat(30000), "- ".repeat(10000), "(".repeat(30000) + "x" + ")".repeat(30000), "a|b\n".repeat(5000)]) {
      const t = performance.now();
      const { container, unmount } = render(<Rendered format="markdown" body={body} />);
      expect(performance.now() - t, `${body.slice(0, 6)}`).toBeLessThan(4000);
      audit(container);
      unmount();
    }
    const big = "x".repeat(500_000);
    const { container } = render(<Rendered format="text" body={big} />);
    expect((container.textContent ?? "").length).toBeLessThanOrEqual(64 * 1024);
  });
});

describe("tables and charts", () => {
  it("parses quoted CSV and caps its size", () => {
    expect(parseCsv('a,b\n"x, y","say ""hi"""\n1,2')).toEqual([["a", "b"], ["x, y", 'say "hi"'], ["1", "2"]]);
    expect(parseCsv("a,b\r\n1,2\r\n")).toEqual([["a", "b"], ["1", "2"]]);
    expect(parseCsv("")).toEqual([]);
    expect(parseCsv("x\n".repeat(1000)).length).toBe(200);
    expect(parseCsv(Array(100).fill("c").join(",") + "\n")[0].length).toBe(30);
  });

  it("a table cell is text even when it looks like a formula or markup", () => {
    const { container } = render(<Rendered format="table" body={"a,b\n=cmd|' /C calc'!A0,<b>x</b>"} />);
    audit(container);
    expect(container.querySelectorAll("td")[1].textContent).toBe("<b>x</b>");
  });

  const good = { type: "bar", title: "Sales", labels: ["Q1", "Q2"], series: [{ name: "EU", values: [3, 5] }, { name: "US", values: [2, -1] }] };
  it("draws a valid chart as an image with the numbers available as a table", () => {
    const { container } = render(<Rendered format="chart" body={JSON.stringify(good)} />);
    audit(container, true);
    expect(container.querySelector("svg")?.getAttribute("role")).toBe("img");
    expect(container.querySelector("svg")?.getAttribute("aria-label")).toContain("Sales");
    expect(container.querySelectorAll("rect")).toHaveLength(4);
    expect(container.querySelectorAll("table tbody tr")).toHaveLength(2);
    const line = render(<Rendered format="chart" body={JSON.stringify({ ...good, type: "line" })} />);
    expect(line.container.querySelectorAll("polyline")).toHaveLength(2);
  });

  it.each([
    ["not json", "{nope"], ["array", "[]"], ["unknown type", JSON.stringify({ ...good, type: "pie" })],
    ["no labels", JSON.stringify({ ...good, labels: [] })], ["too many labels", JSON.stringify({ ...good, labels: Array(61).fill("a"), series: [{ name: "x", values: Array(61).fill(1) }] })],
    ["length mismatch", JSON.stringify({ ...good, series: [{ name: "EU", values: [1] }] })],
    ["string value", JSON.stringify({ ...good, series: [{ name: "EU", values: ["1", 2] }] })],
    ["huge value", JSON.stringify({ ...good, series: [{ name: "EU", values: [1e30, 2] }] })],
    ["too many series", JSON.stringify({ ...good, series: Array(6).fill({ name: "s", values: [1, 2] }) })],
    ["long title", JSON.stringify({ ...good, title: "t".repeat(121) })],
  ])("refuses a chart description that is %s", (_n, body) => {
    expect(parseChart(body)).toBeNull();
    const { container } = render(<Rendered format="chart" body={body} />);
    expect(container.querySelector("svg")).toBeNull();
    expect(container.textContent).toContain("not valid");
  });

  it("a chart title with markup is text", () => {
    const { container } = render(<Rendered format="chart" body={JSON.stringify({ ...good, title: "<script>window.__pwned=1</script>" })} />);
    audit(container, true);
    expect(container.querySelector("figcaption")?.textContent).toBe("<script>window.__pwned=1</script>");
  });
});

describe("artifacts", () => {
  it("an allowed image becomes an image from checked data only", () => {
    const { container } = render(<ArtifactBody name="dot.png" media="image/png" b64="iVBORw0KGgo=" />);
    const img = container.querySelector("img")!;
    expect(img.getAttribute("src")).toBe("data:image/png;base64,iVBORw0KGgo=");
    expect(img.getAttribute("alt")).toBe("dot.png");
  });

  it.each([
    ["svg", "image/svg+xml", "PHN2ZyBvbmxvYWQ9YWxlcnQoMSk+"],
    ["script injected into the base64", "image/png", 'AAAA" onerror="window.__pwned=1'],
    ["a data address inside", "image/png", "AAAA;text/html,<script>"],
  ])("does not draw %s as an image", (_n, media, b64) => {
    const { container } = render(<ArtifactBody name="x" media={media} b64={b64} />);
    expect(container.querySelector("img")).toBeNull();
    audit(container);
  });

  it("text artifacts follow their type, and HTML is only ever source", () => {
    const a = render(<ArtifactBody name="n.md" media="text/markdown" text={"# Hi\n\n<script>window.__pwned=1</script>"} />);
    expect(a.container.querySelector("h1")?.textContent).toBe("Hi");
    audit(a.container);
    const b = render(<ArtifactBody name="p.html" media="text/html" text={"<script>window.__pwned=1</script>"} />);
    expect(b.container.querySelector("script")).toBeNull();
    expect(b.container.textContent).toContain("<script>");
    const c = render(<ArtifactBody name="d.csv" media="text/csv" text={"a,b\n1,2"} />);
    expect(c.container.querySelectorAll("td")).toHaveLength(2);
    const d = render(<ArtifactBody name="j.json" media="application/json" text={'{"a":1}'} />);
    expect(d.container.querySelector("pre code")?.textContent).toBe('{"a":1}');
  });
});
