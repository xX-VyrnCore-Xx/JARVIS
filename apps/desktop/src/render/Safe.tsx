import { Component, Fragment, createContext, useContext, useState, type ReactNode } from "react";
import { Lexer, type Token, type Tokens } from "marked";
import type { MessageFormat } from "../core/types";

// Safe rendering (REQ-UX-002). Nothing here ever builds markup from a string: content becomes React
// elements from a fixed set (text, headings, lists, tables, <pre>, <svg> drawn by us), and React writes
// text as text. HTML in a message is shown as its source, never interpreted. Links are shown, not
// followed: the window never navigates because of content. Images appear only as data from an artifact
// whose type the core already checked.

const MAX_CHARS = 64 * 1024;
/** Deeper nesting than this is shown as plain characters: nobody writes it, and it is how renderers are crashed. */
const MAX_DEPTH = 12;
const SAFE_LINK = /^(https?|mailto):/i;

/** Where a screen says what "Open" does for a web link. Without a provider links stay text only. */
export const OpenLink = createContext<((url: string) => void) | null>(null);
const WEB_LINK = /^https?:\/\//i;

function LinkView({ href, children }: { href: string; children: ReactNode }) {
  const open = useContext(OpenLink);
  const shown = SAFE_LINK.test(href) ? ` (${href})` : "";
  return (
    <span className="link">{children}{shown}
      {open && WEB_LINK.test(href) && <button type="button" className="linkopen" aria-label={`Open ${href}`} onClick={() => open(href)}>Open</button>}
    </span>
  );
}

/** Where a screen allows a Copy button on code blocks. Without a provider a code block is only text. */
export const CopyCode = createContext(false);

/** A code block with a Copy button: the text goes to the clipboard as text, nothing is run. */
function CodeBlock({ text, lang }: { text: string; lang?: string }) {
  const allowed = useContext(CopyCode);
  const [done, setDone] = useState<"" | "copied" | "failed">("");
  const copy = async () => {
    try { await navigator.clipboard.writeText(text); setDone("copied"); } catch { setDone("failed"); }
    setTimeout(() => setDone(""), 2000);
  };
  if (!allowed) return <pre className="code"><code>{text}</code></pre>;
  return (
    <div className="codeblock">
      <div className="codebar">
        <span className="note">{lang ? lang.slice(0, 24) : "code"}</span>
        <button type="button" className="linkopen" aria-label="Copy code" onClick={() => void copy()}>{done === "copied" ? "Copied" : done === "failed" ? "Not copied" : "Copy"}</button>
      </div>
      <pre className="code"><code>{text}</code></pre>
    </div>
  );
}

function inline(tokens: Token[] | undefined, key = "i", d = 0): ReactNode {
  if (d > MAX_DEPTH) return (tokens ?? []).map((t) => (t as { raw?: string }).raw ?? "").join("");
  return (tokens ?? []).map((t, i) => <Fragment key={`${key}${i}`}>{inlineOne(t, `${key}${i}.`, d + 1)}</Fragment>);
}

function inlineOne(t: Token, k: string, d: number): ReactNode {
  switch (t.type) {
    case "text": { const x = t as Tokens.Text; return x.tokens ? inline(x.tokens, k, d) : x.text; }
    case "escape": return (t as Tokens.Escape).text;
    case "strong": return <strong>{inline((t as Tokens.Strong).tokens, k, d)}</strong>;
    case "em": return <em>{inline((t as Tokens.Em).tokens, k, d)}</em>;
    case "del": return <del>{inline((t as Tokens.Del).tokens, k, d)}</del>;
    case "codespan": return <code>{(t as Tokens.Codespan).text}</code>;
    case "br": return <br />;
    case "link": {
      const l = t as Tokens.Link;
      return <LinkView href={l.href}>{inline(l.tokens, k, d)}</LinkView>;
    }
    case "image": return <span className="link">[image: {(t as Tokens.Image).text || "no description"}]</span>;
    case "html": case "tag": return (t as Tokens.HTML).raw; // shown as the characters it is made of
    default: return (t as { raw?: string }).raw ?? "";
  }
}

function block(t: Token, k: string, d: number): ReactNode {
  switch (t.type) {
    case "space": case "def": return null;
    case "heading": { const h = t as Tokens.Heading; const L = (`h${Math.min(6, Math.max(1, h.depth))}`) as "h1"; return <L>{inline(h.tokens, k, d)}</L>; }
    case "paragraph": return <p>{inline((t as Tokens.Paragraph).tokens, k, d)}</p>;
    case "text": { const x = t as Tokens.Text; return <p>{x.tokens ? inline(x.tokens, k, d) : x.text}</p>; }
    case "code": { const c = t as Tokens.Code; return <CodeBlock text={c.text} lang={c.lang?.split(/\s/)[0]} />; }
    case "blockquote": return <blockquote>{blocks((t as Tokens.Blockquote).tokens, k, d)}</blockquote>;
    case "hr": return <hr />;
    case "html": return <pre className="code" data-html-as-text="true">{(t as Tokens.HTML).raw}</pre>;
    case "list": {
      const l = t as Tokens.List;
      const items = l.items.map((it, i) => <li key={`${k}${i}`}>{blocks(it.tokens, `${k}${i}.`, d)}</li>);
      return l.ordered ? <ol>{items}</ol> : <ul>{items}</ul>;
    }
    case "table": {
      const tb = t as Tokens.Table;
      return (
        <table>
          <thead><tr>{tb.header.map((c, i) => <th key={i} scope="col">{inline(c.tokens, `${k}h${i}`, d)}</th>)}</tr></thead>
          <tbody>{tb.rows.map((r, ri) => <tr key={ri}>{r.map((c, ci) => <td key={ci}>{inline(c.tokens, `${k}${ri}.${ci}`, d)}</td>)}</tr>)}</tbody>
        </table>
      );
    }
    default: return <p>{(t as { raw?: string }).raw ?? ""}</p>;
  }
}

function blocks(tokens: Token[], key = "b", d = 0): ReactNode {
  if (d > MAX_DEPTH) return <p>{tokens.map((t) => (t as { raw?: string }).raw ?? "").join("")}</p>;
  return tokens.map((t, i) => <Fragment key={`${key}${i}`}>{block(t, `${key}${i}.`, d + 1)}</Fragment>);
}

/** If anything below throws (a stack overflow on hostile nesting), the content is shown as plain text. */
class Guard extends Component<{ children: ReactNode; text: string }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  render() { return this.state.failed ? <p className="plain">{this.props.text}</p> : this.props.children; }
}

export function Markdown({ source }: { source: string }) {
  const text = source.slice(0, MAX_CHARS);
  let tokens: Token[];
  try { tokens = new Lexer().lex(text); } catch { return <p className="plain">{text}</p>; }
  return <Guard text={text}><div className="md">{blocks(tokens)}</div></Guard>;
}

/** Comma separated values with quotes, at most 200 rows of 30 cells; anything longer is cut. */
export function parseCsv(src: string): string[][] {
  const rows: string[][] = [];
  let row: string[] = [], cell = "", q = false;
  const push = () => { row.push(cell); cell = ""; };
  for (let i = 0; i < src.length && rows.length < 200; i++) {
    const c = src[i];
    if (q) {
      if (c === '"' && src[i + 1] === '"') { cell += '"'; i++; } else if (c === '"') q = false; else cell += c;
    } else if (c === '"') q = true;
    else if (c === ",") push();
    else if (c === "\n" || c === "\r") {
      if (c === "\r" && src[i + 1] === "\n") i++;
      push(); if (row.some((x) => x !== "") || row.length > 1) rows.push(row.slice(0, 30)); row = [];
    } else cell += c;
  }
  if (rows.length < 200 && (cell !== "" || row.length)) { push(); rows.push(row.slice(0, 30)); }
  return rows;
}

export function Table({ csv }: { csv: string }) {
  const rows = parseCsv(csv.slice(0, MAX_CHARS));
  if (rows.length === 0) return <p>The table is empty.</p>;
  const [head, ...body] = rows;
  return (
    <table>
      <thead><tr>{head.map((c, i) => <th key={i} scope="col">{c}</th>)}</tr></thead>
      <tbody>{body.map((r, ri) => <tr key={ri}>{r.map((c, ci) => <td key={ci}>{c}</td>)}</tr>)}</tbody>
    </table>
  );
}

export interface ChartSpec { type: "bar" | "line"; title: string; labels: string[]; series: { name: string; values: number[] }[] }

/** A chart description is data; it is checked strictly and drawn by us, or refused. */
export function parseChart(src: string): ChartSpec | null {
  let v: unknown;
  try { v = JSON.parse(src); } catch { return null; }
  if (!v || typeof v !== "object") return null;
  const o = v as Record<string, unknown>;
  if ((o.type !== "bar" && o.type !== "line") || typeof o.title !== "string" || o.title.length > 120) return null;
  if (!Array.isArray(o.labels) || o.labels.length < 1 || o.labels.length > 60 || !o.labels.every((l) => typeof l === "string" && l.length <= 40)) return null;
  if (!Array.isArray(o.series) || o.series.length < 1 || o.series.length > 5) return null;
  const series: ChartSpec["series"] = [];
  for (const s of o.series) {
    const r = s as Record<string, unknown>;
    if (!r || typeof r.name !== "string" || r.name.length > 40 || !Array.isArray(r.values) || r.values.length !== o.labels.length) return null;
    if (!r.values.every((n) => typeof n === "number" && Number.isFinite(n) && Math.abs(n) < 1e12)) return null;
    series.push({ name: r.name, values: r.values as number[] });
  }
  return { type: o.type, title: o.title, labels: o.labels as string[], series };
}

const PALETTE = ["var(--c-accent)", "var(--c-ok)", "var(--c-warn)", "var(--c-danger)", "var(--c-muted)"];

export function Chart({ spec }: { spec: ChartSpec }) {
  const W = 480, H = 200, pad = 28;
  const all = spec.series.flatMap((s) => s.values);
  const lo = Math.min(0, ...all), hi = Math.max(0, ...all, lo + 1);
  const y = (v: number) => H - pad - ((v - lo) / (hi - lo)) * (H - 2 * pad);
  const n = spec.labels.length;
  const x = (i: number) => pad + ((i + 0.5) / n) * (W - 2 * pad);
  const bw = ((W - 2 * pad) / n / spec.series.length) * 0.7;
  return (
    <figure className="chart">
      <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={`${spec.title}: ${spec.type} chart of ${spec.series.map((s) => s.name).join(", ")}`}>
        <line x1={pad} y1={y(0)} x2={W - pad} y2={y(0)} stroke="var(--c-border)" />
        {spec.series.map((s, si) =>
          spec.type === "bar" ? s.values.map((v, i) => (
            <rect key={`${si}-${i}`} x={x(i) - (bw * spec.series.length) / 2 + si * bw} y={Math.min(y(v), y(0))} width={bw} height={Math.abs(y(v) - y(0))} fill={PALETTE[si]} />
          )) : (
            <polyline key={si} fill="none" stroke={PALETTE[si]} strokeWidth={2} points={s.values.map((v, i) => `${x(i)},${y(v)}`).join(" ")} />
          ))}
      </svg>
      <figcaption>{spec.title}</figcaption>
      {/* The numbers as a table: the chart is not the only way to get them. */}
      <table className="sr-only">
        <caption>{spec.title}</caption>
        <thead><tr><th scope="col">Label</th>{spec.series.map((s, i) => <th key={i} scope="col">{s.name}</th>)}</tr></thead>
        <tbody>{spec.labels.map((l, i) => <tr key={i}><th scope="row">{l}</th>{spec.series.map((s, si) => <td key={si}>{s.values[i]}</td>)}</tr>)}</tbody>
      </table>
    </figure>
  );
}

/** One message or artifact body, by its declared format. */
export function Rendered({ format, body }: { format: MessageFormat; body: string }) {
  switch (format) {
    case "markdown": return <Markdown source={body} />;
    case "code": return <pre className="code"><code>{body.slice(0, MAX_CHARS)}</code></pre>;
    case "table": return <Table csv={body} />;
    case "chart": { const c = parseChart(body.slice(0, MAX_CHARS)); return c ? <Chart spec={c} /> : <p role="note">This chart description is not valid, so it is not drawn.</p>; }
    case "html": return (<div><p className="note">HTML is shown as text, never run.</p><pre className="code">{body.slice(0, MAX_CHARS)}</pre></div>);
    default: return <p className="plain">{body.slice(0, MAX_CHARS)}</p>;
  }
}

const IMAGES = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/** An artifact: images only as a data address built here from checked base64; text by its type. */
export function ArtifactBody({ name, media, text, b64 }: { name: string; media: string; text?: string; b64?: string }) {
  if (IMAGES.includes(media) && b64 !== undefined && /^[A-Za-z0-9+/]*={0,2}$/.test(b64) && b64.length < 1_500_000) {
    return <img alt={name} src={`data:${media};base64,${b64}`} className="art-img" />;
  }
  const t = text ?? "";
  const format: MessageFormat = media === "text/markdown" ? "markdown" : media === "text/csv" ? "table" : media === "text/html" ? "html" : media === "application/json" ? "code" : "text";
  return <Rendered format={format} body={t} />;
}
