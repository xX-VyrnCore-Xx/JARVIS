import { describe, expect, it } from "vitest";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";

const root = process.cwd(); // vitest runs in apps/desktop
const read = (p: string) => readFileSync(join(root, p), "utf8");

function csp(text: string): Record<string, string[]> {
  return Object.fromEntries(text.split(";").map((d) => d.trim()).filter(Boolean).map((d) => {
    const [name, ...v] = d.split(/\s+/);
    return [name, v];
  }));
}
const html = csp(/Content-Security-Policy" content="([^"]+)"/.exec(read("index.html"))![1]);
const conf = existsSync(join(root, "src-tauri/tauri.conf.json")) ? JSON.parse(read("src-tauri/tauri.conf.json")) : null;

function files(dir: string): string[] {
  return readdirSync(dir).flatMap((f: string) => {
    const p = join(dir, f);
    return statSync(p).isDirectory() ? (f === "__tests__" ? [] : files(p)) : [p];
  });
}

describe("test_ux_001_the_webview_cannot_reach_the_network", () => {
  const check = (p: Record<string, string[]>) => {
    expect(p["default-src"]).toEqual(["'none'"]);
    expect(p["script-src"]).toEqual(["'self'"]); // no inline script, no eval, no remote script
    expect(p["connect-src"]).toEqual(["ipc:", "http://ipc.localhost"]); // only the shell's command channel
    for (const d of ["frame-src", "object-src", "base-uri", "form-action"]) expect(p[d], d).toEqual(["'none'"]);
    expect(p["style-src"]).toEqual(["'self'"]);
    const { "img-src": img, ...rest } = p;
    expect(img).toEqual(["'self'", "data:"]); // inline images only; nothing else may use data: or blob:
    const all = Object.values(rest).flat().join(" ");
    expect(all).not.toMatch(/\*|https?:\/\/(?!ipc\.localhost)|wss?:|unsafe-|blob:|data:/);
  };

  it("the page declares a strict content security policy", () => check(html));

  it("the desktop shell enforces the same policy and grants only the core commands", () => {
    expect(conf, "src-tauri/tauri.conf.json must exist").not.toBeNull();
    check(csp(conf.app.security.csp));
    expect(conf.app.withGlobalTauri ?? false).toBe(false);
    const caps = JSON.parse(read("src-tauri/capabilities/default.json"));
    expect([...caps.permissions].sort()).toEqual(["allow-core-call", "allow-core-stream-close", "allow-core-stream-next", "allow-core-stream-open"]);
    expect(JSON.stringify(caps.permissions)).not.toMatch(/fs:|shell:|http:|opener|process:|dialog:|global-shortcut|clipboard/);
  });

  it("no source file uses a network API or loads anything from outside", () => {
    const banned = /\b(fetch|XMLHttpRequest|WebSocket|EventSource|sendBeacon|importScripts|Worker|SharedWorker|ServiceWorker)\b\s*[(\.]?|\bimport\s*\((?!\s*["']\.{1,2}\/)|<iframe|<script|dangerouslySetInnerHTML|\beval\s*\(|new Function|https?:\/\//;
    const hits: string[] = [];
    for (const f of files(join(root, "src")).filter((f) => /\.(tsx?|css)$/.test(f))) {
      const code = readFileSync(f, "utf8").replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:])\/\/.*$/gm, "$1");
      const m = banned.exec(code);
      if (m) hits.push(`${f.replace(root, "")}: ${m[0]}`);
    }
    expect(hits).toEqual([]);
  });

  it("the package adds no plugin that could open network or file access", () => {
    const pkg = JSON.parse(read("package.json"));
    const names = Object.keys({ ...pkg.dependencies, ...pkg.devDependencies });
    expect(names.filter((n) => /^@tauri-apps\/plugin-/.test(n))).toEqual([]);
  });
});
