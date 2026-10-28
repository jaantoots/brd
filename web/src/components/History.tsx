import { A } from "@solidjs/router";
import { For, Match, Show, Switch } from "solid-js";
import type { ActivityEntry, BoardHistoryEntry, Change, Column, HistoryEntry } from "../api";
import { fullTime, lineDiff, linkText, relTime } from "../format";
import { KindBadge } from "./LinkChip";

const TEXT_FIELDS = new Set(["description", "note"]);
const FIELD_LABEL: Record<string, string> = {
  title: "title",
  description: "description",
  note: "status note",
  status: "status",
  deleted: "deleted",
  archived: "archived",
  name: "name",
  slug: "slug",
  columns: "columns",
};

type Entry = HistoryEntry | BoardHistoryEntry | ActivityEntry;

function show(v: unknown, columns?: Column[], field?: string): string {
  if (v === null || v === undefined || v === "") return "∅";
  if (field === "status" && columns) return columns.find((c) => c.key === v)?.name ?? String(v);
  if (field === "columns" && Array.isArray(v))
    return (v as Column[])
      .map((c) => c.name + (c.wip_limit ? ` (≤${c.wip_limit})` : "") + (c.hidden ? " (hidden)" : ""))
      .join(", ");
  if (typeof v === "boolean") return v ? "yes" : "no";
  if (typeof v === "object") return JSON.stringify(v);
  return String(v);
}

function TextDiff(props: { from: unknown; to: unknown }) {
  const lines = () => lineDiff(String(props.from ?? ""), String(props.to ?? ""));
  return (
    <pre class="diff">
      <For each={lines()}>{(l) => <div class={`dl op${l.op === " " ? "eq" : l.op === "+" ? "add" : "del"}`}>{`${l.op} ${l.text}`}</div>}</For>
    </pre>
  );
}

function ChangeRow(props: { c: Change; columns?: Column[]; created: boolean }) {
  const label = () => FIELD_LABEL[props.c.field] ?? props.c.field;
  return (
    <Switch>
      <Match when={TEXT_FIELDS.has(props.c.field)}>
        <div class="chg">
          <span class="chg-field">{label()}</span>
          <Show when={!props.created} fallback={<TextDiff from="" to={props.c.to} />}>
            <TextDiff from={props.c.from} to={props.c.to} />
          </Show>
        </div>
      </Match>
      <Match when={true}>
        <div class="chg">
          <span class="chg-field">{label()}</span>
          <Show when={!props.created}>
            <span class="old">{show(props.c.from, props.columns, props.c.field)}</span>
            <span class="arrow">→</span>
          </Show>
          <span class="new">{show(props.c.to, props.columns, props.c.field)}</span>
        </div>
      </Match>
    </Switch>
  );
}

/** Reverse-chronological timeline for item, board, or board-activity history. */
export function History(props: { entries: Entry[]; columns?: Column[]; boardSlug?: string; empty?: string }) {
  const sorted = () => [...props.entries].sort((a, b) => b.txn_id - a.txn_id);
  return (
    <ol class="timeline">
      <Show when={sorted().length === 0}>
        <li class="muted">{props.empty ?? "No history"}</li>
      </Show>
      <For each={sorted()}>
        {(e) => {
          const act = "item_id" in e ? (e as ActivityEntry) : undefined;
          return (
            <li>
              <div class="tl-head">
                <span class="actor">{e.actor}</span>
                <Show when={act && props.boardSlug}>
                  <A class="tl-item" href={`/b/${props.boardSlug}/i/${act!.item_id}`}>
                    #{act!.item_id} {act!.item_title}
                  </A>
                </Show>
                <span class="when" title={fullTime(e.at)}>
                  {relTime(e.at)}
                </span>
              </div>
              <Switch>
                <Match when={e.type === "link" && e}>
                  {(le) => {
                    const l = le() as Extract<Entry, { type: "link" }>;
                    return (
                      <div class="chg">
                        <span class="chg-field">{l.action} link</span>
                        <a href={l.link.url} target="_blank" rel="noopener noreferrer" class={l.action === "removed" ? "struck" : ""}>
                          <KindBadge kind={l.link.kind} /> {linkText(l.link)}
                        </a>
                      </div>
                    );
                  }}
                </Match>
                <Match when={e.type !== "link" && e}>
                  {(ie) => {
                    const r = ie() as Extract<Entry, { type: "item" | "board" }>;
                    return (
                      <>
                        <Show when={r.rev === 1}>
                          <div class="chg created">created</div>
                        </Show>
                        <For each={r.changes.filter((c) => !(r.rev === 1 && (c.to === "" || c.to === false || c.to === null)))}>
                          {(c) => <ChangeRow c={c} columns={props.columns} created={r.rev === 1} />}
                        </For>
                      </>
                    );
                  }}
                </Match>
              </Switch>
            </li>
          );
        }}
      </For>
    </ol>
  );
}
