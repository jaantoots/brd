import { For, Show } from "solid-js";
import type { Column } from "../api";
import { slugify } from "../format";

export const DEFAULT_COLUMNS: Column[] = [
  { key: "todo", name: "To do" },
  { key: "doing", name: "Doing" },
  { key: "review", name: "Review" },
  { key: "done", name: "Done" },
];

/**
 * Edits a column list. Keys of columns that already exist on the board (`lockedKeys`)
 * are read-only because items reference them; new columns derive a key from the name
 * until the key is edited by hand.
 */
export function ColumnEditor(props: {
  columns: Column[];
  onChange: (c: Column[]) => void;
  lockedKeys?: Set<string>;
  counts?: Record<string, number>;
}) {
  const update = (i: number, patch: Partial<Column>) =>
    props.onChange(props.columns.map((c, j) => (j === i ? { ...c, ...patch } : c)));
  const move = (i: number, d: number) => {
    const cols = [...props.columns];
    const [c] = cols.splice(i, 1);
    cols.splice(i + d, 0, c);
    props.onChange(cols);
  };
  const remove = (i: number) => props.onChange(props.columns.filter((_, j) => j !== i));
  const add = () => {
    let n = props.columns.length + 1;
    while (props.columns.some((c) => c.key === `col${n}`)) n++;
    props.onChange([...props.columns, { key: `col${n}`, name: `Column ${n}` }]);
  };
  const locked = (k: string) => props.lockedKeys?.has(k) ?? false;

  return (
    <div class="col-editor">
      <div class="col-row head">
        <span />
        <span>Name</span>
        <span>Key</span>
        <span>Color</span>
        <span>WIP</span>
        <span />
      </div>
      <For each={props.columns}>
        {(c, i) => (
          <div class="col-row">
            <span class="col-move">
              <button type="button" class="icon" disabled={i() === 0} onClick={() => move(i(), -1)} title="Move up">
                ↑
              </button>
              <button
                type="button"
                class="icon"
                disabled={i() === props.columns.length - 1}
                onClick={() => move(i(), 1)}
                title="Move down"
              >
                ↓
              </button>
            </span>
            <input
              value={c.name}
              placeholder="Name"
              onInput={(e) => {
                const name = e.currentTarget.value;
                const autoKey = !locked(c.key) && (c.key === slugify(c.name) || /^col\d+$/.test(c.key));
                update(i(), autoKey ? { name, key: slugify(name) || c.key } : { name });
              }}
            />
            <input
              class="mono"
              value={c.key}
              disabled={locked(c.key)}
              title={locked(c.key) ? "Existing column keys are fixed (items reference them)" : "Stable key used by items and the CLI"}
              onInput={(e) => update(i(), { key: slugify(e.currentTarget.value) })}
            />
            <span class="col-color">
              <input
                type="color"
                value={c.color ?? "#8a8f98"}
                onInput={(e) => update(i(), { color: e.currentTarget.value })}
              />
              <Show when={c.color}>
                <button type="button" class="icon" title="Clear color" onClick={() => update(i(), { color: undefined })}>
                  ×
                </button>
              </Show>
            </span>
            <input
              type="number"
              min="0"
              placeholder="—"
              value={c.wip_limit ?? ""}
              onInput={(e) => {
                const v = e.currentTarget.valueAsNumber;
                update(i(), { wip_limit: Number.isFinite(v) && v > 0 ? v : undefined });
              }}
            />
            <button
              type="button"
              class="icon danger"
              disabled={props.columns.length <= 1}
              title={
                props.counts?.[c.key]
                  ? `${props.counts[c.key]} item(s) here — move them before removing`
                  : "Remove column"
              }
              onClick={() => remove(i())}
            >
              ✕
            </button>
          </div>
        )}
      </For>
      <button type="button" class="ghost small" onClick={add}>
        + Add column
      </button>
    </div>
  );
}

export function validateColumns(cols: Column[]): string | null {
  if (cols.length === 0) return "At least one column is required";
  const seen = new Set<string>();
  for (const c of cols) {
    if (!c.key) return "Every column needs a key";
    if (!c.name.trim()) return `Column "${c.key}" needs a name`;
    if (seen.has(c.key)) return `Duplicate column key "${c.key}"`;
    seen.add(c.key);
  }
  return null;
}
