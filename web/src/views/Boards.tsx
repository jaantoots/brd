import { A, useNavigate } from "@solidjs/router";
import { createEffect, createResource, createSignal, For, on, Show } from "solid-js";
import { api, lastTxn, type Column } from "../api";
import { ColumnEditor, DEFAULT_COLUMNS, validateColumns } from "../components/ColumnEditor";
import { relTime, slugify } from "../format";
import { reportError } from "../toast";

export function Boards() {
  const [showArchived, setShowArchived] = createSignal(false);
  // source must be truthy for createResource to fetch
  const [boards, { refetch }] = createResource(() => ({ all: showArchived() }), (s) => api.boards(s.all));
  createEffect(on(lastTxn, () => refetch(), { defer: true }));

  const [creating, setCreating] = createSignal(false);
  return (
    <div class="page">
      <header class="topbar">
        <span class="brand">brd</span>
        <span class="crumb">Boards</span>
        <span class="spacer" />
        <label class="toggle">
          <input type="checkbox" checked={showArchived()} onChange={(e) => setShowArchived(e.currentTarget.checked)} />
          archived
        </label>
        <button class="primary small" onClick={() => setCreating(true)}>
          New board
        </button>
      </header>
      <main class="boards">
        <Show when={creating()}>
          <NewBoard onCancel={() => setCreating(false)} />
        </Show>
        <Show when={boards.error}>
          <p class="error">{String(boards.error?.message ?? boards.error)}</p>
        </Show>
        <Show when={boards() && boards()!.length === 0 && !creating()}>
          <div class="empty">
            <p>No boards yet.</p>
            <button class="primary" onClick={() => setCreating(true)}>
              Create your first board
            </button>
            <p class="muted">
              or from the CLI: <code>brd board new myproject</code>
            </p>
          </div>
        </Show>
        <div class="board-grid">
          <For each={boards()}>
            {(b) => (
              <A href={`/b/${b.slug}`} class="board-card" classList={{ archived: b.archived }}>
                <div class="bc-name">{b.name}</div>
                <div class="bc-slug mono">{b.slug}</div>
                <div class="bc-cols">
                  <For each={b.columns}>
                    {(c) => (
                      <span class="bc-col" style={c.color ? { "--col": c.color } : {}}>
                        {c.name}
                      </span>
                    )}
                  </For>
                </div>
                <div class="muted small">updated {relTime(b.updated_at)}</div>
              </A>
            )}
          </For>
        </div>
      </main>
    </div>
  );
}

function NewBoard(props: { onCancel: () => void }) {
  const nav = useNavigate();
  const [name, setName] = createSignal("");
  const [slug, setSlug] = createSignal("");
  const [slugTouched, setSlugTouched] = createSignal(false);
  const [columns, setColumns] = createSignal<Column[]>(DEFAULT_COLUMNS);
  const [busy, setBusy] = createSignal(false);
  const [err, setErr] = createSignal<string | null>(null);

  const submit = async (e: Event) => {
    e.preventDefault();
    const s = slug() || slugify(name());
    const v = !name().trim() ? "Name is required" : !s ? "Slug is required" : validateColumns(columns());
    if (v) return setErr(v);
    setBusy(true);
    try {
      const b = await api.createBoard({ slug: s, name: name().trim(), columns: columns() });
      nav(`/b/${b.slug}`);
    } catch (e) {
      reportError(e);
      setErr(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form class="panel new-board" onSubmit={submit}>
      <h2>New board</h2>
      <div class="field-row">
        <label>
          Name
          <input
            autofocus
            value={name()}
            onInput={(e) => {
              setName(e.currentTarget.value);
              if (!slugTouched()) setSlug(slugify(e.currentTarget.value));
            }}
            placeholder="Payments migration"
          />
        </label>
        <label>
          Slug
          <input
            class="mono"
            value={slug()}
            onInput={(e) => {
              setSlugTouched(true);
              setSlug(slugify(e.currentTarget.value));
            }}
            placeholder="payments-migration"
          />
        </label>
      </div>
      <h3>Columns</h3>
      <ColumnEditor columns={columns()} onChange={setColumns} />
      <Show when={err()}>
        <p class="error">{err()}</p>
      </Show>
      <div class="actions">
        <button type="button" class="ghost" onClick={props.onCancel}>
          Cancel
        </button>
        <button class="primary" disabled={busy()}>
          Create board
        </button>
      </div>
    </form>
  );
}
