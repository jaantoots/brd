// Typed client for the brd HTTP API. Shapes mirror DESIGN.md exactly.
import { createSignal } from "solid-js";

export type Column = { key: string; name: string; color?: string; wip_limit?: number; hidden?: boolean };
export type Board = {
  id: number;
  rev: number;
  slug: string;
  name: string;
  columns: Column[];
  archived: boolean;
  created_at: string;
  updated_at: string;
};
export type LinkKind = "slack" | "jira" | "github_pr" | "sentry" | "url";
export type Link = {
  id: number;
  item_id: number;
  rev: number;
  kind: LinkKind;
  ref: Record<string, unknown>;
  url: string;
  label: string | null;
  created_at: string;
  /** Slack only: channel display name, when named (`brd channel`). */
  channel_name?: string;
};
export type Item = {
  id: number;
  rev: number;
  board_id: number;
  title: string;
  description: string;
  status: string;
  note: string;
  rank: number;
  deleted: boolean;
  created_at: string;
  updated_at: string;
  updated_by: string;
  links: Link[];
};
export type Change = { field: string; from: unknown; to: unknown };
type TxnMeta = { txn_id: number; at: string; actor: string };
export type ItemHistoryEntry = TxnMeta & { type: "item"; rev: number; changes: Change[] };
export type LinkHistoryEntry = TxnMeta & {
  type: "link";
  action: "added" | "removed" | "updated";
  link: Link;
};
export type HistoryEntry = ItemHistoryEntry | LinkHistoryEntry;
export type BoardHistoryEntry = TxnMeta & { type: "board"; rev: number; changes: Change[] };
export type ActivityEntry = HistoryEntry & { item_id: number; item_title: string };
export type BoardFull = { board: Board; items: Item[] };
export type ParsedLink = { kind: LinkKind; ref: Record<string, unknown>; url: string };

export type BoardPatch = {
  base_rev?: number;
  slug?: string;
  name?: string;
  columns?: Column[];
  archived?: boolean;
};
export type ItemPatch = {
  base_rev?: number;
  title?: string;
  description?: string;
  note?: string;
  deleted?: boolean;
  move?: { status: string; before_id?: number | null };
};
export type NewItem = {
  title: string;
  description?: string;
  status?: string;
  note?: string;
  links?: string[];
};

export class ApiError extends Error {
  constructor(
    public status: number,
    message: string,
  ) {
    super(message);
  }
  get conflict() {
    return this.status === 409;
  }
}

async function req<T>(method: string, path: string, body?: unknown): Promise<T> {
  let res: Response;
  try {
    res = await fetch(`/api${path}`, {
      method,
      headers: body === undefined ? undefined : { "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
  } catch {
    throw new ApiError(0, "Cannot reach brd server");
  }
  const text = await res.text();
  let data: unknown = undefined;
  if (text) {
    try {
      data = JSON.parse(text);
    } catch {
      data = undefined;
    }
  }
  if (!res.ok) {
    const msg =
      data && typeof data === "object" && "error" in data
        ? String((data as { error: unknown }).error)
        : `${res.status} ${res.statusText}`;
    throw new ApiError(res.status, msg);
  }
  return data as T;
}

const enc = encodeURIComponent;

export const api = {
  boards: (all = false) => req<Board[]>("GET", `/boards${all ? "?all=1" : ""}`),
  createBoard: (b: { slug: string; name: string; columns: Column[] }) =>
    req<Board>("POST", "/boards", b),
  board: (slug: string, deleted = false) =>
    req<BoardFull>("GET", `/boards/${enc(slug)}${deleted ? "?deleted=1" : ""}`),
  patchBoard: (slug: string, p: BoardPatch) => req<Board>("PATCH", `/boards/${enc(slug)}`, p),
  boardHistory: (slug: string) =>
    req<BoardHistoryEntry[]>("GET", `/boards/${enc(slug)}/history`),
  boardActivity: (slug: string) =>
    req<ActivityEntry[]>("GET", `/boards/${enc(slug)}/activity`),
  createItem: (slug: string, it: NewItem) =>
    req<Item>("POST", `/boards/${enc(slug)}/items`, it),
  item: (id: number) => req<Item>("GET", `/items/${id}`),
  patchItem: (id: number, p: ItemPatch) => req<Item>("PATCH", `/items/${id}`, p),
  itemHistory: (id: number) => req<HistoryEntry[]>("GET", `/items/${id}/history`),
  addLink: (itemId: number, url: string, label?: string) =>
    req<Link>("POST", `/items/${itemId}/links`, label ? { url, label } : { url }),
  patchLink: (id: number, p: { base_rev?: number; label: string }) =>
    req<Link>("PATCH", `/links/${id}`, p),
  removeLink: (id: number) => req<Link>("DELETE", `/links/${id}`),
  parseLink: (url: string) => req<ParsedLink>("GET", `/parse-link?url=${enc(url)}`),
};

// --- live updates -----------------------------------------------------------
// One shared EventSource; components refetch whenever `lastTxn` notifies. It also
// notifies on every (re)connect, since changes made while disconnected emit no event.

const [lastTxn, setLastTxn] = createSignal(0, { equals: false });
const [connected, setConnected] = createSignal(false);
export { lastTxn, connected };

let es: EventSource | undefined;
export function startEvents() {
  if (es) return;
  es = new EventSource("/api/events");
  es.onopen = () => {
    setConnected(true);
    setLastTxn(lastTxn());
  };
  es.onerror = () => setConnected(false); // EventSource retries on its own
  es.addEventListener("change", (ev) => {
    try {
      const { txn_id } = JSON.parse((ev as MessageEvent).data) as { txn_id: number };
      if (txn_id > lastTxn()) setLastTxn(txn_id);
    } catch {
      setLastTxn((n) => n + 1);
    }
  });
}
