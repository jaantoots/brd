import { createSignal, For } from "solid-js";
import { ApiError } from "./api";

type Toast = { id: number; text: string; kind: "info" | "error" };
const [toasts, setToasts] = createSignal<Toast[]>([]);
let seq = 0;

export function toast(text: string, kind: Toast["kind"] = "info") {
  const id = ++seq;
  setToasts((t) => [...t, { id, text, kind }]);
  setTimeout(() => setToasts((t) => t.filter((x) => x.id !== id)), kind === "error" ? 6000 : 3000);
}

/** Report a failed mutation. Conflicts get a softer message since callers refetch. */
export function reportError(e: unknown, conflictText = "Changed elsewhere — reloaded latest") {
  if (e instanceof ApiError && e.conflict) toast(`${conflictText}: ${e.message}`, "error");
  else toast(e instanceof Error ? e.message : String(e), "error");
}

export function Toasts() {
  return (
    <div class="toasts">
      <For each={toasts()}>
        {(t) => (
          <div class={`toast ${t.kind}`} onClick={() => setToasts((all) => all.filter((x) => x.id !== t.id))}>
            {t.text}
          </div>
        )}
      </For>
    </div>
  );
}
