import { A, useNavigate, useParams, type RouteSectionProps } from "@solidjs/router";
import {
  createContext,
  createEffect,
  createMemo,
  createResource,
  createSignal,
  For,
  Index,
  on,
  onCleanup,
  onMount,
  Show,
  useContext,
} from "solid-js";
import { api, connected, lastTxn, type Board, type BoardFull, type Column, type Item } from "../api";
import { LinkChip } from "../components/LinkChip";
import { linkText } from "../format";
import { dropBefore, laneLayout, laneWidth } from "../laneLayout";
import { reportError } from "../toast";

type BoardCtxValue = {
  board: () => Board | undefined;
  items: () => Item[];
  refetch: () => void;
  upsert: (it: Item) => void;
};
const BoardCtx = createContext<BoardCtxValue>();
export const useBoard = () => {
  const c = useContext(BoardCtx);
  if (!c) throw new Error("useBoard outside BoardView");
  return c;
};

const byRank = (a: Item, b: Item) => a.rank - b.rank || a.id - b.id;

type Lane = { col: Column; items: Item[]; count: number; orphan?: boolean };

export function BoardView(props: RouteSectionProps) {
  const params = useParams<{ slug: string }>();
  const nav = useNavigate();
  const [showDeleted, setShowDeleted] = createSignal(false);
  const [showHidden, setShowHidden] = createSignal(false);
  const [data, { mutate, refetch }] = createResource(
    () => [params.slug, showDeleted()] as const,
    ([slug, deleted]) => api.board(slug, deleted),
  );
  createEffect(on(lastTxn, () => refetch(), { defer: true }));

  const board = () => data.latest?.board;
  createEffect(() => (document.title = board() ? `${board()!.name} · brd` : "brd"));
  onCleanup(() => (document.title = "brd"));
  const items = () => data.latest?.items ?? [];
  const upsert = (it: Item) =>
    mutate((d) => d && { ...d, items: d.items.some((x) => x.id === it.id) ? d.items.map((x) => (x.id === it.id ? it : x)) : [...d.items, it] });

  const [filter, setFilter] = createSignal("");
  const matches = (it: Item) => {
    const q = filter().trim().toLowerCase();
    if (!q) return true;
    if (/^#\d+$/.test(q)) return `#${it.id}` === q;
    return [it.title, it.description, it.note, `#${it.id}`, ...it.links.map((l) => linkText(l) + " " + l.url)]
      .join("\n")
      .toLowerCase()
      .includes(q);
  };

  const lanes = createMemo(() => {
    const b = board();
    if (!b) return [] as Lane[];
    const keys = new Set(b.columns.map((c) => c.key));
    const all = items();
    const lanes: Lane[] = b.columns
      .filter((col) => showHidden() || !col.hidden)
      .map((col) => {
        const inCol = all.filter((i) => i.status === col.key).sort(byRank);
        return { col, items: inCol.filter(matches), count: inCol.filter((i) => !i.deleted).length };
      });
    const orphans = all.filter((i) => !keys.has(i.status)).sort(byRank);
    if (orphans.length)
      lanes.push({
        col: { key: "__orphan", name: "Unknown status" },
        items: orphans.filter(matches),
        count: orphans.filter((i) => !i.deleted).length,
        orphan: true,
      });
    return lanes;
  });

  // --- lane widths -----------------------------------------------------------
  const [boardW, setBoardW] = createSignal(0);
  const observeWidth = (el: HTMLElement) => {
    const ro = new ResizeObserver(() => {
      const cs = getComputedStyle(el);
      setBoardW(el.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight));
    });
    ro.observe(el);
    onCleanup(() => ro.disconnect());
  };
  const layout = createMemo(() =>
    laneLayout(
      boardW(),
      lanes().map((l) => l.items.length),
    ),
  );

  // --- drag and drop ---------------------------------------------------------
  const [dragId, setDragId] = createSignal<number | null>(null);
  const [drop, setDrop] = createSignal<{ status: string; beforeId: number | null } | null>(null);

  const onLaneDragOver = (e: DragEvent, status: string, laneEl: HTMLElement, multi: boolean) => {
    if (dragId() === null || status === "__orphan") return;
    e.preventDefault();
    if (e.dataTransfer) e.dataTransfer.dropEffect = "move";
    // Archived cards (shown via the toggle) are not drop targets: the server ranks
    // only live items, so before_id must reference one.
    const deleted = new Set(items().filter((i) => i.deleted).map((i) => i.id));
    const cards = [...laneEl.querySelectorAll<HTMLElement>("[data-item-id]")]
      .map((el) => ({ id: Number(el.dataset.itemId), r: el.getBoundingClientRect() }))
      .filter((c) => c.id !== dragId() && !deleted.has(c.id));
    const beforeId = dropBefore(cards, e.clientX, e.clientY, multi);
    const cur = drop();
    if (!cur || cur.status !== status || cur.beforeId !== beforeId) setDrop({ status, beforeId });
  };

  const endDrag = () => {
    setDragId(null);
    setDrop(null);
  };

  const onDrop = async (e: DragEvent) => {
    e.preventDefault();
    const id = dragId();
    const target = drop();
    endDrag();
    if (id === null || !target) return;
    const it = items().find((i) => i.id === id);
    if (!it) return;
    const lane = items()
      .filter((i) => i.status === target.status && i.id !== id && !i.deleted)
      .sort(byRank);
    const idx = target.beforeId === null ? lane.length : lane.findIndex((i) => i.id === target.beforeId);
    if (idx < 0) return;
    // no-op if dropped back in place
    if (it.status === target.status) {
      const orig = items().filter((i) => i.status === it.status && !i.deleted).sort(byRank);
      const next = orig[orig.findIndex((i) => i.id === id) + 1];
      if ((next?.id ?? null) === target.beforeId) return;
    }
    const prev = lane[idx - 1];
    const next = lane[idx];
    const rank = next ? (prev ? (prev.rank + next.rank) / 2 : next.rank - 1) : prev ? prev.rank + 1 : 1;
    const snapshot = data.latest;
    upsert({ ...it, status: target.status, rank });
    try {
      // Moves don't send base_rev: the server applies only status/rank on top of the
      // current revision, so a concurrent text edit can't be lost.
      upsert(await api.patchItem(id, { move: { status: target.status, before_id: target.beforeId } }));
    } catch (err) {
      if (snapshot) mutate(snapshot as BoardFull);
      reportError(err);
      refetch();
    }
  };

  // --- keyboard --------------------------------------------------------------
  let filterEl: HTMLInputElement | undefined;
  onMount(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement;
      if (t.closest("input, textarea, select, [contenteditable]")) return;
      if (e.key === "/") {
        e.preventDefault();
        filterEl?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    onCleanup(() => window.removeEventListener("keydown", onKey));
  });

  return (
    <BoardCtx.Provider value={{ board, items, refetch, upsert }}>
      <div class="page board-page">
        <header class="topbar">
          <A href="/" class="brand">
            brd
          </A>
          <span class="crumb-sep">/</span>
          <span class="crumb">{board()?.name ?? params.slug}</span>
          <Show when={board()?.archived}>
            <span class="tag">archived</span>
          </Show>
          <span class="spacer" />
          <input
            ref={filterEl}
            class="filter"
            placeholder="Filter  /"
            value={filter()}
            onInput={(e) => setFilter(e.currentTarget.value)}
            onKeyDown={(e) => e.key === "Escape" && (setFilter(""), e.currentTarget.blur())}
          />
          <Show when={board()?.columns.some((c) => c.hidden)}>
            <label class="toggle" title="Show columns marked hidden (e.g. Archived)">
              <input type="checkbox" checked={showHidden()} onChange={(e) => setShowHidden(e.currentTarget.checked)} />
              hidden columns
            </label>
          </Show>
          <label class="toggle" title="Show deleted items">
            <input type="checkbox" checked={showDeleted()} onChange={(e) => setShowDeleted(e.currentTarget.checked)} />
            deleted
          </label>
          <A href={`/b/${params.slug}/settings`} class="button ghost small">
            Settings
          </A>
          <span class="live" classList={{ on: connected() }} title={connected() ? "Live updates connected" : "Live updates disconnected"} />
        </header>

        <Show when={data.error && !data.latest}>
          <div class="empty">
            <p class="error">{String(data.error?.message ?? data.error)}</p>
            <A href="/">Back to boards</A>
          </div>
        </Show>

        <main class="lanes" ref={observeWidth} onDragEnd={endDrag}>
          <Index each={lanes()}>
            {(lane, i) => {
              let laneEl!: HTMLDivElement;
              const over = () => lane().count > (lane().col.wip_limit ?? Infinity);
              const isTarget = () => drop()?.status === lane().col.key;
              const subs = () => layout().subs[i] ?? 1;
              // where the drop indicator goes: before a card, or after the lane's last card
              const lastLive = () =>
                lane()
                  .items.filter((it) => !it.deleted && it.id !== dragId())
                  .at(-1)?.id;
              const dropMark = (id: number) =>
                !isTarget() ? undefined : drop()?.beforeId === id ? "before" : drop()?.beforeId === null && lastLive() === id ? "after" : undefined;
              return (
                <section
                  class="lane"
                  classList={{
                    "drop-target": isTarget(),
                    "over-wip": over(),
                    orphan: !!lane().orphan,
                    hidden: !!lane().col.hidden,
                    multi: subs() > 1,
                  }}
                  style={{
                    width: `${laneWidth(subs(), layout().cardW)}px`,
                    "--sub": subs(),
                    ...(lane().col.color ? { "--col": lane().col.color } : {}),
                  }}
                  onDragOver={(e) => onLaneDragOver(e, lane().col.key, laneEl, subs() > 1)}
                  onDrop={onDrop}
                >
                  <div class="lane-head">
                    <span class="lane-dot" />
                    <span class="lane-name">{lane().col.name}</span>
                    <Show when={lane().col.hidden}>
                      <span class="lane-hidden" title="Hidden column: left out of the board unless “hidden columns” is on">
                        hidden
                      </span>
                    </Show>
                    <span class="lane-count" title={lane().col.wip_limit ? `Work-in-progress limit: ${lane().col.wip_limit}` : undefined}>
                      {lane().count}
                      <Show when={lane().col.wip_limit}>/{lane().col.wip_limit}</Show>
                    </span>
                    <span class="spacer" />
                    <Show when={!lane().orphan}>
                      <QuickAddButton status={lane().col.key} />
                    </Show>
                  </div>
                  <div class="lane-body" ref={laneEl}>
                    <Show when={!lane().orphan}>
                      <QuickAdd status={lane().col.key} />
                    </Show>
                    <For each={lane().items}>
                      {(it) => (
                        <Card
                          item={it}
                          dragging={dragId() === it.id}
                          drop={dropMark(it.id)}
                          onDragStart={(e) => {
                            e.dataTransfer?.setData("text/plain", String(it.id));
                            if (e.dataTransfer) e.dataTransfer.effectAllowed = "move";
                            setDragId(it.id);
                          }}
                          onOpen={() => nav(`/b/${params.slug}/i/${it.id}`)}
                        />
                      )}
                    </For>
                  </div>
                </section>
              );
            }}
          </Index>
        </main>
        {props.children}
      </div>
    </BoardCtx.Provider>
  );
}

function Card(props: {
  item: Item;
  dragging: boolean;
  drop?: "before" | "after";
  onDragStart: (e: DragEvent) => void;
  onOpen: () => void;
}) {
  const noteLine = () => props.item.note.trim().split("\n")[0];
  return (
    <article
      class="card"
      classList={{
        dragging: props.dragging,
        deleted: props.item.deleted,
        "drop-before": props.drop === "before",
        "drop-after": props.drop === "after",
      }}
      data-item-id={props.item.id}
      draggable={!props.item.deleted}
      tabIndex={0}
      onDragStart={props.onDragStart}
      onClick={props.onOpen}
      onKeyDown={(e) => e.key === "Enter" && props.onOpen()}
    >
      <div class="card-title">{props.item.title}</div>
      <Show when={noteLine()}>
        <div class="card-note">{noteLine()}</div>
      </Show>
      <div class="card-foot">
        <span class="card-id mono">#{props.item.id}</span>
        <For each={props.item.links}>{(l) => <LinkChip link={l} />}</For>
      </div>
    </article>
  );
}

// Quick add: the header "+" toggles an inline input at the top of the lane.
const [addingIn, setAddingIn] = createSignal<string | null>(null);

function QuickAddButton(props: { status: string }) {
  return (
    <button class="icon" title="Add item" onClick={() => setAddingIn(addingIn() === props.status ? null : props.status)}>
      +
    </button>
  );
}

function QuickAdd(props: { status: string }) {
  const params = useParams<{ slug: string }>();
  const ctx = useBoard();
  const [title, setTitle] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const submit = async () => {
    const t = title().trim();
    if (!t || busy()) return;
    setBusy(true);
    try {
      ctx.upsert(await api.createItem(params.slug, { title: t, status: props.status }));
      setTitle("");
    } catch (e) {
      reportError(e);
    } finally {
      setBusy(false);
    }
  };
  return (
    <Show when={addingIn() === props.status}>
      <div class="quick-add">
        <input
          ref={(el) => queueMicrotask(() => el.focus())}
          placeholder="Title — Enter to add, Esc to close"
          value={title()}
          disabled={busy()}
          onInput={(e) => setTitle(e.currentTarget.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") submit();
            if (e.key === "Escape") setAddingIn(null);
          }}
          onBlur={() => !title().trim() && setAddingIn(null)}
        />
      </div>
    </Show>
  );
}
