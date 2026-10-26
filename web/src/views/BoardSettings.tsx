import { useNavigate, useParams } from "@solidjs/router";
import { createEffect, createResource, createSignal, on, onCleanup, onMount, Show } from "solid-js";
import { api, ApiError, lastTxn, type Board, type Column } from "../api";
import { ColumnEditor, validateColumns } from "../components/ColumnEditor";
import { History } from "../components/History";
import { slugify } from "../format";
import { reportError, toast } from "../toast";
import { useBoard } from "./BoardView";

export function BoardSettings() {
  const params = useParams();
  const nav = useNavigate();
  const ctx = useBoard();
  const [tab, setTab] = createSignal<"settings" | "activity" | "history">("settings");
  const [history, { refetch: refetchHistory }] = createResource(
    () => (tab() === "history" ? params.slug : undefined),
    (s) => api.boardHistory(s),
  );
  const [activity, { refetch: refetchActivity }] = createResource(
    () => (tab() === "activity" ? params.slug : undefined),
    (s) => api.boardActivity(s),
  );
  createEffect(
    on(
      lastTxn,
      () => {
        if (tab() === "history") refetchHistory();
        if (tab() === "activity") refetchActivity();
      },
      { defer: true },
    ),
  );

  const close = () => nav(`/b/${params.slug}`);
  onMount(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !(e.target as HTMLElement).closest("input, textarea, select")) close();
    };
    window.addEventListener("keydown", onKey);
    onCleanup(() => window.removeEventListener("keydown", onKey));
  });

  return (
    <>
      <div class="scrim" onClick={close} />
      <aside class="panel side">
        <div class="side-head">
          <div class="seg">
            <button classList={{ on: tab() === "settings" }} onClick={() => setTab("settings")}>
              Settings
            </button>
            <button classList={{ on: tab() === "activity" }} onClick={() => setTab("activity")}>
              Activity
            </button>
            <button classList={{ on: tab() === "history" }} onClick={() => setTab("history")}>
              Board history
            </button>
          </div>
          <span class="spacer" />
          <button class="icon" onClick={close} title="Close (Esc)">
            ✕
          </button>
        </div>
        <Show when={tab() === "settings" && ctx.board()}>{(b) => <SettingsForm board={b()} />}</Show>
        <Show when={tab() === "activity"}>
          <History entries={activity.latest ?? []} columns={ctx.board()?.columns} boardSlug={params.slug} empty="No activity yet" />
        </Show>
        <Show when={tab() === "history"}>
          <History entries={history.latest ?? []} columns={ctx.board()?.columns} />
        </Show>
      </aside>
    </>
  );
}

function SettingsForm(props: { board: Board }) {
  const nav = useNavigate();
  const ctx = useBoard();
  // Snapshot the board when the form opens; base_rev guards against concurrent edits.
  const base = props.board;
  const [name, setName] = createSignal(base.name);
  const [slug, setSlug] = createSignal(base.slug);
  const [columns, setColumns] = createSignal<Column[]>(base.columns.map((c) => ({ ...c })));
  const [err, setErr] = createSignal<string | null>(null);
  const [busy, setBusy] = createSignal(false);
  const locked = new Set(base.columns.map((c) => c.key));
  const counts = () => {
    const m: Record<string, number> = {};
    for (const it of ctx.items()) if (!it.archived) m[it.status] = (m[it.status] ?? 0) + 1;
    return m;
  };
  const stale = () => ctx.board() && ctx.board()!.rev !== base.rev;

  const submit = async (e: Event) => {
    e.preventDefault();
    const v = !name().trim() ? "Name is required" : !slug() ? "Slug is required" : validateColumns(columns());
    if (v) return setErr(v);
    const removed = base.columns.filter((c) => !columns().some((n) => n.key === c.key) && counts()[c.key]);
    if (removed.length)
      return setErr(`Move items out of ${removed.map((c) => `"${c.name}"`).join(", ")} before removing`);
    setErr(null);
    setBusy(true);
    try {
      const b = await api.patchBoard(base.slug, { base_rev: base.rev, name: name().trim(), slug: slug(), columns: columns() });
      toast("Board saved");
      ctx.refetch();
      nav(`/b/${b.slug}`);
    } catch (e) {
      reportError(e, "Board changed elsewhere — reopen settings to edit the latest");
      setErr(e instanceof Error ? e.message : String(e));
      if (e instanceof ApiError && e.conflict) ctx.refetch();
    } finally {
      setBusy(false);
    }
  };

  const toggleArchive = async () => {
    try {
      await api.patchBoard(base.slug, { base_rev: ctx.board()?.rev, archived: !ctx.board()?.archived });
      if (ctx.board()?.archived) ctx.refetch();
      else nav("/");
    } catch (e) {
      reportError(e);
    }
  };

  return (
    <form class="settings" onSubmit={submit}>
      <Show when={stale()}>
        <div class="banner">This board changed since you opened settings. Saving will be rejected — reopen to edit the latest.</div>
      </Show>
      <div class="field-row">
        <label>
          Name
          <input value={name()} onInput={(e) => setName(e.currentTarget.value)} />
        </label>
        <label>
          Slug
          <input class="mono" value={slug()} onInput={(e) => setSlug(slugify(e.currentTarget.value))} />
        </label>
      </div>
      <h3>Columns</h3>
      <ColumnEditor columns={columns()} onChange={setColumns} lockedKeys={locked} counts={counts()} />
      <Show when={err()}>
        <p class="error">{err()}</p>
      </Show>
      <div class="actions">
        <button type="button" class="ghost danger" onClick={toggleArchive}>
          {ctx.board()?.archived ? "Unarchive board" : "Archive board"}
        </button>
        <span class="spacer" />
        <button class="primary" disabled={busy()}>
          Save
        </button>
      </div>
      <p class="muted small">
        CLI: <code>cd your-project &amp;&amp; echo {base.slug} &gt; .brd</code> makes <code>brd</code> commands default to this board.
      </p>
    </form>
  );
}
