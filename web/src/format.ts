import DOMPurify from "dompurify";
import { marked } from "marked";
import type { Link } from "./api";

DOMPurify.addHook("afterSanitizeAttributes", (node) => {
  if (node.tagName === "A") {
    node.setAttribute("target", "_blank");
    node.setAttribute("rel", "noopener noreferrer");
  }
});

export function renderMarkdown(src: string): string {
  return DOMPurify.sanitize(marked.parse(src, { async: false, gfm: true, breaks: true }) as string);
}

export function relTime(iso: string): string {
  const t = Date.parse(iso);
  if (Number.isNaN(t)) return iso;
  const s = Math.round((Date.now() - t) / 1000);
  if (s < 45) return "just now";
  const m = Math.round(s / 60);
  if (m < 60) return `${m}m ago`;
  const h = Math.round(m / 60);
  if (h < 24) return `${h}h ago`;
  const d = Math.round(h / 24);
  if (d < 30) return `${d}d ago`;
  return new Date(t).toLocaleDateString();
}

export function fullTime(iso: string): string {
  const t = Date.parse(iso);
  return Number.isNaN(t) ? iso : new Date(t).toLocaleString();
}

const str = (v: unknown) => (v === undefined || v === null ? "" : String(v));

export const KIND_META: Record<Link["kind"], { badge: string; title: string }> = {
  slack: { badge: "S", title: "Slack" },
  jira: { badge: "J", title: "Jira" },
  github_pr: { badge: "PR", title: "GitHub PR" },
  sentry: { badge: "!", title: "Sentry" },
  url: { badge: "↗", title: "Link" },
};

/** Human label derived from the structured ref (user label wins). */
export function linkText(
  l: Pick<Link, "kind" | "ref" | "url"> & { label?: string | null; channel_name?: string },
): string {
  if (l.label) return l.label;
  const r = l.ref;
  switch (l.kind) {
    case "slack":
      return `Slack ${r.thread_ts ? "thread" : "message"} in ${l.channel_name ? `#${l.channel_name}` : str(r.channel)}`;
    case "jira":
      return str(r.key);
    case "github_pr":
      return `${str(r.owner)}/${str(r.repo)}#${str(r.number)}`;
    case "sentry":
      return `Sentry ${str(r.resource) || "issue"} ${str(r.id)}`;
    default:
      try {
        const u = new URL(l.url);
        const p = u.pathname === "/" ? "" : u.pathname;
        const s = u.host + p;
        return s.length > 48 ? s.slice(0, 47) + "…" : s;
      } catch {
        return l.url;
      }
  }
}

/** Short chip text for cards. */
export function linkShort(l: Link): string {
  const r = l.ref;
  switch (l.kind) {
    case "jira":
      return str(r.key);
    case "github_pr":
      return `${str(r.repo)}#${str(r.number)}`;
    case "sentry":
      // A numeric id is opaque: name the resource instead (short IDs read fine).
      return /^\d+$/.test(str(r.id)) ? str(r.resource) || "issue" : str(r.id);
    case "slack":
      if (l.channel_name) return `#${l.channel_name}`;
      return r.thread_ts ? "thread" : "msg";
    default:
      try {
        return new URL(l.url).host.replace(/^www\./, "");
      } catch {
        return "link";
      }
  }
}

export type DiffLine = { op: " " | "+" | "-"; text: string };

/** Line-level LCS diff; inputs are small (descriptions/notes). */
export function lineDiff(a: string, b: string): DiffLine[] {
  const x = a ? a.split("\n") : [];
  const y = b ? b.split("\n") : [];
  const n = x.length;
  const m = y.length;
  const dp: number[][] = Array.from({ length: n + 1 }, () => new Array<number>(m + 1).fill(0));
  for (let i = n - 1; i >= 0; i--)
    for (let j = m - 1; j >= 0; j--)
      dp[i][j] = x[i] === y[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
  const out: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (x[i] === y[j]) {
      out.push({ op: " ", text: x[i] });
      i++;
      j++;
    } else if (dp[i + 1][j] >= dp[i][j + 1]) out.push({ op: "-", text: x[i++] });
    else out.push({ op: "+", text: y[j++] });
  }
  while (i < n) out.push({ op: "-", text: x[i++] });
  while (j < m) out.push({ op: "+", text: y[j++] });
  return out;
}

export function slugify(s: string): string {
  return s
    .toLowerCase()
    .trim()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
}
