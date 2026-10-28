import { useNavigate, useParams } from "@solidjs/router";
import { createEffect, createResource, createSignal, For, on, onCleanup, onMount, Show } from "solid-js";
import { api, ApiError, lastTxn, type Item, type ItemPatch, type Link, type ParsedLink } from "../api";
import { History } from "../components/History";
import { KindBadge } from "../components/LinkChip";
import { fullTime, KIND_META, linkText, relTime, renderMarkdown } from "../format";
import { reportError } from "../toast";
import { useBoard } from "./BoardView";

export function ItemPanel() {
  const params = useParams();
  const nav = useNavigate();
  const ctx = useBoard();
  const id = () => Number(params.id);
  const [item, { mutate, refetch }] = createResource(id, (i) => api.item(i));
  const [history, { refetch: refetchHistory }] = createResource(id, (i) => api.itemHistory(i));
  createEffect(
    on(
      lastTxn,
      () => {
        refetch();
        refetchHistory();
      },
      { defer: true },
    ),
  );

  const close = () => nav(`/b/${params.slug}`);
  onMount(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if ((e.target as HTMLElement).closest("input, textarea, select")) return;
      close();
    };
    window.addEventListener("keydown", onKey);
    onCleanup(() => window.removeEventListener("keydown", onKey));
  });

  const applied = (next: Item) => {
    mutate(next);
    ctx.upsert(next);
    refetchHistory();
  };

  /** Patch the item. Text edits pass the rev their draft started from as base_rev, so a
   *  change made elsewhere while editing surfaces as 409 instead of being overwritten.
   *  On conflict the item is refetched before returning, so callers can re-base. */
  const save = async (p: ItemPatch, baseRev?: number): Promise<boolean> => {
    const cur = item.latest;
    if (!cur) return false;
    try {
      applied(await api.patchItem(cur.id, baseRev === undefined ? p : { ...p, base_rev: baseRev }));
      return true;
    } catch (e) {
      reportError(e, "Item changed elsewhere — your draft is kept, review and save again");
      if (e instanceof ApiError && e.conflict) {
        ctx.refetch();
        await refetch();
      }
      return false;
    }
  };

  return (
    <>
      <div class="scrim" onClick={close} />
      <aside class="panel side">
        <Show when={item.error && !item.latest}>
          <div class="side-head">
            <span class="muted">#{params.id}</span>
            <span class="spacer" />
            <button class="icon" onClick={close} title="Close (Esc)">
              ✕
            </button>
          </div>
          <p class="error">{String(item.error?.message ?? item.error)}</p>
        </Show>
        <Show when={item.latest}>
          {(it) => (
            <>
              <div class="side-head">
                <span class="mono muted">#{it().id}</span>
                <span class="muted small" title={fullTime(it().updated_at)}>
                  rev {it().rev} · {it().updated_by} · {relTime(it().updated_at)}
                </span>
                <span class="spacer" />
                <Show when={!it().deleted}>
                  <button
                    class="ghost small danger"
                    title="Soft delete: hidden everywhere, kept in history, restorable"
                    onClick={() => save({ deleted: true })}
                  >
                    Delete
                  </button>
                </Show>
                <button class="icon" onClick={close} title="Close (Esc)">
                  ✕
                </button>
              </div>
              <Show when={it().deleted}>
                <div class="banner">
                  Deleted.{" "}
                  <button class="link-button" onClick={() => save({ deleted: false })}>
                    Restore
                  </button>
                </div>
              </Show>

              <TitleField value={it().title} rev={it().rev} onSave={(title, rev) => save({ title }, rev)} />

              <div class="meta-row">
                <label class="muted small">Status</label>
                <select onChange={(e) => save({ move: { status: e.currentTarget.value, before_id: null } })}>
                  {/* `selected` per option: a select's `value` is applied before its options exist */}
                  <For each={ctx.board()?.columns ?? []}>
                    {(c) => (
                      <option value={c.key} selected={c.key === it().status}>
                        {c.name}
                        {c.hidden ? " (hidden)" : ""}
                      </option>
                    )}
                  </For>
                  <Show when={!ctx.board()?.columns.some((c) => c.key === it().status)}>
                    <option value={it().status} selected>
                      {it().status} (unknown)
                    </option>
                  </Show>
                </select>
                <span class="muted small" title={fullTime(it().created_at)}>
                  created {relTime(it().created_at)}
                </span>
              </div>

              <TextBlock
                label="Status note"
                class="note-block"
                value={it().note}
                rev={it().rev}
                placeholder="Where does this stand? Blockers, next step, who's waiting on whom…"
                onSave={(note, rev) => save({ note }, rev)}
              />
              <TextBlock
                label="Description"
                value={it().description}
                rev={it().rev}
                placeholder="Add a description (markdown)"
                onSave={(description, rev) => save({ description }, rev)}
              />

              <Links item={it()} onChanged={() => { refetch(); refetchHistory(); ctx.refetch(); }} />

              <section class="section">
                <h4>History</h4>
                <History entries={history.latest ?? []} columns={ctx.board()?.columns} />
              </section>
            </>
          )}
        </Show>
      </aside>
    </>
  );
}

type FieldProps = { value: string; rev: number; onSave: (v: string, baseRev: number) => Promise<boolean> };

function TitleField(props: FieldProps) {
  const [draft, setDraft] = createSignal(props.value);
  const [dirty, setDirty] = createSignal(false);
  let base = props.rev; // rev the draft started from
  // follow upstream changes unless there is an unsaved draft
  createEffect(on(() => props.value, (v) => !dirty() && setDraft(v)));
  const reset = () => {
    setDirty(false);
    setDraft(props.value);
  };
  const commit = async (el: HTMLTextAreaElement) => {
    const v = draft().trim();
    if (!v || v === props.value) return reset();
    // keep dirty if the user typed more while the save was in flight
    if (await props.onSave(v, base)) return setDirty(draft().trim() !== v);
    base = props.rev; // conflict: item was refetched; saving again overwrites knowingly
    el.focus();
  };
  return (
    <textarea
      class="title-input"
      rows={1}
      value={draft()}
      ref={(el) => queueMicrotask(() => autosize(el))}
      onFocus={() => {
        if (!dirty()) base = props.rev;
      }}
      onBlur={(e) => commit(e.currentTarget)}
      onInput={(e) => {
        setDirty(true);
        setDraft(e.currentTarget.value.replace(/\n/g, " "));
        autosize(e.currentTarget);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          e.currentTarget.blur();
        }
        if (e.key === "Escape") {
          reset();
          e.currentTarget.blur();
        }
      }}
    />
  );
}

function autosize(el: HTMLTextAreaElement) {
  // before layout scrollHeight is 0; retry on the next frame
  if (!el.isConnected || el.scrollHeight === 0) return void requestAnimationFrame(() => el.isConnected && autosize(el));
  el.style.height = "auto";
  el.style.height = `${el.scrollHeight}px`;
}

/** Markdown field with view mode and edit mode (write/preview). Draft survives a failed save. */
function TextBlock(props: FieldProps & { label: string; placeholder: string; class?: string }) {
  const [editing, setEditing] = createSignal(false);
  const [preview, setPreview] = createSignal(false);
  const [draft, setDraft] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  let base = props.rev; // rev the draft started from
  const start = () => {
    base = props.rev;
    setDraft(props.value);
    setPreview(false);
    setEditing(true);
  };
  const commit = async () => {
    if (draft() === props.value) return setEditing(false);
    setBusy(true);
    const ok = await props.onSave(draft(), base);
    setBusy(false);
    if (ok) setEditing(false);
    else base = props.rev; // conflict: item was refetched; saving again overwrites knowingly
  };
  return (
    <section class={`section ${props.class ?? ""}`}>
      <div class="section-head">
        <h4>{props.label}</h4>
        <span class="spacer" />
        <Show
          when={editing()}
          fallback={
            <button class="ghost small" onClick={start}>
              Edit
            </button>
          }
        >
          <div class="seg">
            <button classList={{ on: !preview() }} onClick={() => setPreview(false)}>
              Write
            </button>
            <button classList={{ on: preview() }} onClick={() => setPreview(true)}>
              Preview
            </button>
          </div>
        </Show>
      </div>
      <Show
        when={editing()}
        fallback={
          <Show when={props.value.trim()} fallback={<div class="placeholder" onClick={start}>{props.placeholder}</div>}>
            <div class="md" innerHTML={renderMarkdown(props.value)} onDblClick={start} />
          </Show>
        }
      >
        <Show
          when={!preview()}
          fallback={<div class="md preview" innerHTML={renderMarkdown(draft() || "_Nothing to preview_")} />}
        >
          <textarea
            class="md-input"
            value={draft()}
            placeholder={props.placeholder}
            ref={(el) => queueMicrotask(() => { el.focus(); autosize(el); })}
            onInput={(e) => {
              setDraft(e.currentTarget.value);
              autosize(e.currentTarget);
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) commit();
              if (e.key === "Escape") setEditing(false);
            }}
          />
        </Show>
        <div class="actions">
          <span class="muted small">⌘↵ to save · Esc to cancel</span>
          <span class="spacer" />
          <button class="ghost small" onClick={() => setEditing(false)}>
            Cancel
          </button>
          <button class="primary small" disabled={busy()} onClick={commit}>
            Save
          </button>
        </div>
      </Show>
    </section>
  );
}

function Links(props: { item: Item; onChanged: () => void }) {
  const [url, setUrl] = createSignal("");
  const [label, setLabel] = createSignal("");
  const [parsed, setParsed] = createSignal<ParsedLink | null>(null);
  const [parseErr, setParseErr] = createSignal<string | null>(null);
  const [busy, setBusy] = createSignal(false);

  let timer: ReturnType<typeof setTimeout> | undefined;
  let seq = 0;
  const onUrl = (v: string) => {
    setUrl(v);
    setParsed(null);
    setParseErr(null);
    clearTimeout(timer);
    if (!v.trim()) return;
    const mine = ++seq;
    timer = setTimeout(async () => {
      try {
        const p = await api.parseLink(v.trim());
        if (mine === seq) setParsed(p);
      } catch (e) {
        if (mine === seq) setParseErr(e instanceof Error ? e.message : String(e));
      }
    }, 250);
  };
  onCleanup(() => clearTimeout(timer));

  const add = async () => {
    if (!url().trim() || busy()) return;
    setBusy(true);
    try {
      await api.addLink(props.item.id, url().trim(), label().trim() || undefined);
      setUrl("");
      setLabel("");
      setParsed(null);
      props.onChanged();
    } catch (e) {
      reportError(e);
    } finally {
      setBusy(false);
    }
  };

  return (
    <section class="section">
      <div class="section-head">
        <h4>Links</h4>
        <span class="muted small">{props.item.links.length || ""}</span>
      </div>
      <ul class="links">
        <For each={props.item.links}>{(l) => <LinkRow link={l} onChanged={props.onChanged} />}</For>
      </ul>
      <div class="link-add">
        <input
          placeholder="Paste a Slack, Jira, GitHub PR, Sentry or any URL"
          value={url()}
          onInput={(e) => onUrl(e.currentTarget.value)}
          onKeyDown={(e) => e.key === "Enter" && add()}
        />
        <Show when={url().trim()}>
          <div class="link-preview">
            <Show when={parsed()} fallback={<span class="muted small">{parseErr() ?? "parsing…"}</span>}>
              {(p) => (
                <>
                  <KindBadge kind={p().kind} />
                  <span class="small">
                    {KIND_META[p().kind].title} · {linkText({ ...p(), label: null })}
                  </span>
                </>
              )}
            </Show>
            <span class="spacer" />
            <input
              class="small-input"
              placeholder="label (optional)"
              value={label()}
              onInput={(e) => setLabel(e.currentTarget.value)}
              onKeyDown={(e) => e.key === "Enter" && add()}
            />
            <button class="primary small" disabled={busy() || !!parseErr()} onClick={add}>
              Add
            </button>
          </div>
        </Show>
      </div>
    </section>
  );
}

function LinkRow(props: { link: Link; onChanged: () => void }) {
  const [editing, setEditing] = createSignal(false);
  const [draft, setDraft] = createSignal("");
  let base = props.link.rev; // rev the label draft started from
  const saveLabel = async () => {
    setEditing(false);
    if (draft() === (props.link.label ?? "")) return;
    try {
      await api.patchLink(props.link.id, { base_rev: base, label: draft() });
      props.onChanged();
    } catch (e) {
      reportError(e);
      props.onChanged();
    }
  };
  const remove = async () => {
    try {
      await api.removeLink(props.link.id);
      props.onChanged();
    } catch (e) {
      reportError(e);
    }
  };
  return (
    <li class="link-row">
      <KindBadge kind={props.link.kind} />
      <Show
        when={editing()}
        fallback={
          <a href={props.link.url} target="_blank" rel="noopener noreferrer" title={props.link.url}>
            {linkText(props.link)}
          </a>
        }
      >
        <input
          class="small-input grow"
          value={draft()}
          placeholder={linkText({ ...props.link, label: null })}
          ref={(el) => queueMicrotask(() => el.focus())}
          onInput={(e) => setDraft(e.currentTarget.value)}
          onBlur={saveLabel}
          onKeyDown={(e) => {
            if (e.key === "Enter") e.currentTarget.blur();
            if (e.key === "Escape") {
              setDraft(props.link.label ?? "");
              setEditing(false);
            }
          }}
        />
      </Show>
      <span class="muted small kind-name">{KIND_META[props.link.kind].title}</span>
      <span class="spacer" />
      <button
        class="icon"
        title="Edit label"
        onClick={() => {
          base = props.link.rev;
          setDraft(props.link.label ?? "");
          setEditing(true);
        }}
      >
        ✎
      </button>
      <button class="icon danger" title="Remove link" onClick={remove}>
        ✕
      </button>
    </li>
  );
}
