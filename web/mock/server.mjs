// Dev-only in-memory mock of the brd API (DESIGN.md), for clicking through the UI
// without the Rust server. Serves web/dist too. Usage: npm run build && npm run mock
// Env: PORT (default 7788). Not used by the real product.
import { readFile } from "node:fs/promises";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const PORT = Number(process.env.PORT ?? 7788);
const DIST = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "dist");

const now = () => new Date().toISOString();
const txns = [];
const boards = new Map(); // id -> revs[]
const items = new Map(); // id -> {board_id, revs[]}
const links = new Map(); // id -> {item_id, revs[]}
let ids = { board: 0, item: 0, link: 0 };
const sse = new Set();

function txn(actor = "web") {
  const t = { id: txns.length + 1, at: now(), actor };
  txns.push(t);
  setTimeout(() => sse.forEach((res) => res.write(`event: change\ndata: {"txn_id":${t.id}}\n\n`)), 10);
  return t;
}
const last = (a) => a[a.length - 1];
class HttpErr extends Error {
  constructor(status, msg) {
    super(msg);
    this.status = status;
  }
}

function boardView(id) {
  const revs = boards.get(id);
  const r = last(revs);
  return { id, rev: r.rev, slug: r.slug, name: r.name, columns: r.columns, archived: r.archived, created_at: txns[revs[0].txn_id - 1].at, updated_at: txns[r.txn_id - 1].at };
}
function linkView(id) {
  const l = links.get(id);
  const r = last(l.revs);
  return { id, item_id: l.item_id, rev: r.rev, kind: r.kind, ref: r.ref, url: r.url, label: r.label, created_at: txns[l.revs[0].txn_id - 1].at, _removed: r.removed };
}
function itemView(id) {
  const it = items.get(id);
  const r = last(it.revs);
  const t = txns[r.txn_id - 1];
  return {
    id, rev: r.rev, board_id: it.board_id, title: r.title, description: r.description, status: r.status, note: r.note, rank: r.rank, archived: r.archived,
    created_at: txns[it.revs[0].txn_id - 1].at, updated_at: t.at, updated_by: t.actor,
    links: [...links.keys()].map(linkView).filter((l) => l.item_id === id && !l._removed).map(({ _removed, ...l }) => l),
  };
}
function findBoard(slug) {
  for (const [id, revs] of boards) if (last(revs).slug === slug) return id;
  throw new HttpErr(404, `board ${slug} not found`);
}
function getItem(id) {
  if (!items.has(id)) throw new HttpErr(404, `item ${id} not found`);
  return items.get(id);
}

function parseLink(raw) {
  let s = raw.trim();
  const short = s.match(/^([\w.-]+)\/([\w.-]+)#(\d+)$/);
  if (short) return { kind: "github_pr", ref: { host: "github.com", owner: short[1], repo: short[2], number: Number(short[3]) }, url: `https://github.com/${short[1]}/${short[2]}/pull/${short[3]}` };
  let u;
  try {
    u = new URL(s);
  } catch {
    throw new HttpErr(400, "not a URL");
  }
  if (!/^https?:$/.test(u.protocol)) throw new HttpErr(400, "only http(s) URLs");
  let m;
  if ((m = u.hostname.match(/^([\w-]+)\.slack\.com$/)) && (m = [m[1], ...(u.pathname.match(/^\/archives\/(\w+)\/p(\d{10})(\d{6})/) ?? []).slice(1)]) && m[1]) {
    const thread_ts = u.searchParams.get("thread_ts");
    return { kind: "slack", ref: { workspace: m[0], channel: m[1], ts: `${m[2]}.${m[3]}`, ...(thread_ts ? { thread_ts } : {}) }, url: `https://${u.hostname}/archives/${m[1]}/p${m[2]}${m[3]}${thread_ts ? `?thread_ts=${thread_ts}` : ""}` };
  }
  if ((m = u.pathname.match(/^\/browse\/([A-Z][A-Z0-9]+-\d+)/)) || (u.searchParams.get("selectedIssue") && (m = [0, u.searchParams.get("selectedIssue")])))
    return { kind: "jira", ref: { site: u.hostname, key: m[1] }, url: `https://${u.hostname}/browse/${m[1]}` };
  if (u.hostname === "github.com" && (m = u.pathname.match(/^\/([^/]+)\/([^/]+)\/pull\/(\d+)/)))
    return { kind: "github_pr", ref: { host: u.hostname, owner: m[1], repo: m[2], number: Number(m[3]) }, url: `https://github.com/${m[1]}/${m[2]}/pull/${m[3]}` };
  if ((m = u.hostname.match(/^([\w-]+)\.sentry\.io$/)) && (m = [m[1], ...(u.pathname.match(/^\/(issues|alerts\/rules(?:\/[^/]+)*)\/(\d+)/) ?? []).slice(1)]) && m[2])
    return { kind: "sentry", ref: { host: u.hostname, org: m[0], resource: m[1] === "issues" ? "issue" : "alert", id: m[2] }, url: u.origin + u.pathname };
  return { kind: "url", ref: {}, url: u.toString() };
}

function diff(a, b, fields) {
  return fields.filter((f) => JSON.stringify(a?.[f]) !== JSON.stringify(b[f])).map((f) => ({ field: f, from: a ? a[f] : null, to: b[f] }));
}
const ITEM_FIELDS = ["title", "description", "status", "note", "archived"];
function itemHistory(id) {
  const it = getItem(id);
  const out = it.revs.map((r, i) => {
    const t = txns[r.txn_id - 1];
    return { type: "item", txn_id: t.id, at: t.at, actor: t.actor, rev: r.rev, changes: diff(it.revs[i - 1], r, ITEM_FIELDS) };
  }).filter((e) => e.rev === 1 || e.changes.length);
  for (const [lid, l] of links) {
    if (l.item_id !== id) continue;
    l.revs.forEach((r, i) => {
      const t = txns[r.txn_id - 1];
      const prev = l.revs[i - 1];
      const action = !prev ? "added" : r.removed && !prev.removed ? "removed" : "updated";
      out.push({ type: "link", txn_id: t.id, at: t.at, actor: t.actor, action, link: { id: lid, item_id: id, rev: r.rev, kind: r.kind, ref: r.ref, url: r.url, label: r.label, created_at: txns[l.revs[0].txn_id - 1].at } });
    });
  }
  return out.sort((a, b) => a.txn_id - b.txn_id);
}

function createItem(boardId, body, actor) {
  const b = last(boards.get(boardId));
  const status = body.status ?? b.columns[0].key;
  if (!b.columns.some((c) => c.key === status)) throw new HttpErr(400, `unknown status ${status}`);
  if (!body.title?.trim()) throw new HttpErr(400, "title required");
  const ranks = [...items.values()].filter((i) => i.board_id === boardId && last(i.revs).status === status).map((i) => last(i.revs).rank);
  const t = txn(actor);
  const id = ++ids.item;
  items.set(id, { board_id: boardId, revs: [{ rev: 1, txn_id: t.id, title: body.title.trim(), description: body.description ?? "", status, note: body.note ?? "", rank: ranks.length ? Math.max(...ranks) + 1 : 1, archived: false }] });
  for (const u of body.links ?? []) addLink(id, { url: u }, t);
  return itemView(id);
}
function addLink(itemId, body, t) {
  getItem(itemId);
  const p = parseLink(body.url);
  for (const [, l] of links) {
    const r = last(l.revs);
    if (l.item_id === itemId && !r.removed && r.kind === p.kind && JSON.stringify(r.ref) === JSON.stringify(p.ref) && (p.kind !== "url" || r.url === p.url)) throw new HttpErr(409, "link already on item");
  }
  t ??= txn();
  const id = ++ids.link;
  links.set(id, { item_id: itemId, revs: [{ rev: 1, txn_id: t.id, ...p, label: body.label ?? null, removed: false }] });
  const { _removed, ...v } = linkView(id);
  return v;
}

function patchItem(id, body) {
  const it = getItem(id);
  const cur = last(it.revs);
  if (body.base_rev !== undefined && body.base_rev !== cur.rev) throw new HttpErr(409, `stale base_rev ${body.base_rev}, current is ${cur.rev}`);
  const next = { ...cur };
  for (const f of ["title", "description", "note", "archived"]) if (body[f] !== undefined) next[f] = body[f];
  if (body.move) {
    const b = last(boards.get(it.board_id));
    if (!b.columns.some((c) => c.key === body.move.status)) throw new HttpErr(400, `unknown status ${body.move.status}`);
    const lane = [...items.entries()].filter(([iid, i]) => iid !== id && i.board_id === it.board_id && last(i.revs).status === body.move.status).map(([iid, i]) => ({ id: iid, rank: last(i.revs).rank })).sort((a, b) => a.rank - b.rank);
    const bid = body.move.before_id ?? null;
    const idx = bid === null ? lane.length : lane.findIndex((x) => x.id === bid);
    if (idx < 0) throw new HttpErr(400, `before_id ${bid} not in column`);
    const prev = lane[idx - 1];
    const nxt = lane[idx];
    next.status = body.move.status;
    next.rank = nxt ? (prev ? (prev.rank + nxt.rank) / 2 : nxt.rank - 1) : prev ? prev.rank + 1 : 1;
  }
  const t = txn();
  it.revs.push({ ...next, rev: cur.rev + 1, txn_id: t.id });
  return itemView(id);
}

const routes = [
  ["GET", /^\/api\/boards$/, (_, q) => [...boards.keys()].map(boardView).filter((b) => q.get("all") || !b.archived)],
  ["POST", /^\/api\/boards$/, (_, __, body) => {
    if (!/^[a-z0-9][a-z0-9-]*$/.test(body.slug ?? "")) throw new HttpErr(400, "invalid slug");
    if ([...boards.values()].some((r) => last(r).slug === body.slug && !last(r).archived)) throw new HttpErr(409, `slug ${body.slug} taken`);
    const t = txn();
    const id = ++ids.board;
    boards.set(id, [{ rev: 1, txn_id: t.id, slug: body.slug, name: body.name, columns: body.columns, archived: false }]);
    return boardView(id);
  }],
  ["GET", /^\/api\/boards\/([^/]+)$/, ([slug], q) => {
    const id = findBoard(slug);
    return { board: boardView(id), items: [...items.entries()].filter(([, i]) => i.board_id === id).map(([iid]) => itemView(iid)).filter((i) => q.get("archived") || !i.archived) };
  }],
  ["PATCH", /^\/api\/boards\/([^/]+)$/, ([slug], _, body) => {
    const id = findBoard(slug);
    const revs = boards.get(id);
    const cur = last(revs);
    if (body.base_rev !== undefined && body.base_rev !== cur.rev) throw new HttpErr(409, `stale base_rev ${body.base_rev}, current is ${cur.rev}`);
    if (body.columns) {
      for (const c of cur.columns) {
        if (body.columns.some((n) => n.key === c.key)) continue;
        const n = [...items.values()].filter((i) => i.board_id === id && last(i.revs).status === c.key && !last(i.revs).archived).length;
        if (n) throw new HttpErr(409, `column ${c.key} still has ${n} item(s)`);
      }
    }
    const t = txn();
    revs.push({ ...cur, ...Object.fromEntries(Object.entries(body).filter(([k, v]) => k !== "base_rev" && v !== undefined)), rev: cur.rev + 1, txn_id: t.id });
    return boardView(id);
  }],
  ["GET", /^\/api\/boards\/([^/]+)\/history$/, ([slug]) => {
    const revs = boards.get(findBoard(slug));
    return revs.map((r, i) => {
      const t = txns[r.txn_id - 1];
      return { type: "board", txn_id: t.id, at: t.at, actor: t.actor, rev: r.rev, changes: diff(revs[i - 1], r, ["slug", "name", "columns", "archived"]) };
    });
  }],
  ["GET", /^\/api\/boards\/([^/]+)\/activity$/, ([slug]) => {
    const id = findBoard(slug);
    return [...items.entries()].filter(([, i]) => i.board_id === id).flatMap(([iid, i]) => itemHistory(iid).map((e) => ({ ...e, item_id: iid, item_title: last(i.revs).title }))).sort((a, b) => b.txn_id - a.txn_id).slice(0, 100);
  }],
  ["POST", /^\/api\/boards\/([^/]+)\/items$/, ([slug], _, body) => createItem(findBoard(slug), body)],
  ["GET", /^\/api\/items\/(\d+)$/, ([id]) => (getItem(Number(id)), itemView(Number(id)))],
  ["PATCH", /^\/api\/items\/(\d+)$/, ([id], _, body) => patchItem(Number(id), body)],
  ["GET", /^\/api\/items\/(\d+)\/history$/, ([id]) => itemHistory(Number(id))],
  ["POST", /^\/api\/items\/(\d+)\/links$/, ([id], _, body) => addLink(Number(id), body)],
  ["PATCH", /^\/api\/links\/(\d+)$/, ([id], _, body) => {
    const l = links.get(Number(id));
    if (!l) throw new HttpErr(404, "link not found");
    const cur = last(l.revs);
    if (body.base_rev !== undefined && body.base_rev !== cur.rev) throw new HttpErr(409, "stale base_rev");
    l.revs.push({ ...cur, label: body.label || null, rev: cur.rev + 1, txn_id: txn().id });
    const { _removed, ...v } = linkView(Number(id));
    return v;
  }],
  ["DELETE", /^\/api\/links\/(\d+)$/, ([id]) => {
    const l = links.get(Number(id));
    if (!l) throw new HttpErr(404, "link not found");
    const cur = last(l.revs);
    l.revs.push({ ...cur, removed: true, rev: cur.rev + 1, txn_id: txn().id });
    const { _removed, ...v } = linkView(Number(id));
    return v;
  }],
  ["GET", /^\/api\/parse-link$/, (_, q) => parseLink(q.get("url") ?? "")],
];

function seed() {
  const t = txn("cli:seed");
  boards.set(++ids.board, [{ rev: 1, txn_id: t.id, slug: "demo", name: "Demo board", columns: [{ key: "todo", name: "To do" }, { key: "doing", name: "Doing", color: "#5b6cff", wip_limit: 2 }, { key: "review", name: "Review", color: "#c98a12" }, { key: "done", name: "Done", color: "#2f9e5f" }], archived: false }]);
  const a = createItem(1, { title: "Investigate checkout 500s", status: "doing", note: "Waiting on infra to share LB logs", links: ["https://acme.sentry.io/issues/4512345678/", "https://acme.slack.com/archives/C0123ABCD/p1712345678123456?thread_ts=1712345678.123456&cid=C0123ABCD"] }, "cli:jaan");
  createItem(1, { title: "Migrate payments webhook to v2", status: "doing", description: "## Plan\n- dual-write\n- flip reads\n- remove v1", links: ["https://acme.atlassian.net/browse/PAY-142", "acme/payments#87"] }, "cli:jaan");
  createItem(1, { title: "Rotate staging API keys", status: "todo" }, "cli:jaan");
  createItem(1, { title: "Write runbook for queue backlog", status: "review", links: ["https://github.com/acme/runbooks/pull/12"] });
  createItem(1, { title: "Upgrade Postgres to 17", status: "done" });
  patchItem(a.id, { note: "LB logs received; suspect connection pool exhaustion" });
}
seed();

const MIME = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml" };

http
  .createServer(async (req, res) => {
    const u = new URL(req.url, "http://x");
    if (u.pathname === "/api/events") {
      res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-cache", connection: "keep-alive" });
      res.write(": hi\n\n");
      sse.add(res);
      req.on("close", () => sse.delete(res));
      return;
    }
    if (u.pathname.startsWith("/api/")) {
      let raw = "";
      for await (const c of req) raw += c;
      const send = (status, obj) => {
        res.writeHead(status, { "content-type": "application/json" });
        res.end(JSON.stringify(obj));
      };
      try {
        for (const [m, re, fn] of routes) {
          const match = u.pathname.match(re);
          if (match && m === req.method) return send(200, fn(match.slice(1).map(decodeURIComponent), u.searchParams, raw ? JSON.parse(raw) : {}));
        }
        send(404, { error: "no route" });
      } catch (e) {
        send(e.status ?? 500, { error: e.message });
      }
      return;
    }
    const file = path.join(DIST, path.normalize(u.pathname).replace(/^\/+/, ""));
    try {
      const data = await readFile(file.startsWith(DIST) && path.extname(file) ? file : path.join(DIST, "index.html"));
      res.writeHead(200, { "content-type": MIME[path.extname(file)] ?? "text/html" });
      res.end(data);
    } catch {
      res.writeHead(200, { "content-type": "text/html" });
      res.end(await readFile(path.join(DIST, "index.html")));
    }
  })
  .listen(PORT, "127.0.0.1", () => console.log(`brd mock on http://127.0.0.1:${PORT}`));
