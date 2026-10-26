import { Show } from "solid-js";
import type { Link } from "../api";
import { KIND_META, linkShort, linkText } from "../format";
import { BRAND_ICONS } from "./icons";

export function KindBadge(props: { kind: Link["kind"] }) {
  const icon = () => (props.kind === "url" ? undefined : BRAND_ICONS[props.kind]);
  return (
    <span class={`kind-badge k-${props.kind}`} title={KIND_META[props.kind].title}>
      <Show when={icon()} fallback={KIND_META[props.kind].badge}>
        {(i) => (
          <svg viewBox={i().viewBox} aria-hidden="true">
            <path d={i().d} />
          </svg>
        )}
      </Show>
    </span>
  );
}

/** Compact link chip for cards. Clicking opens the target without opening the card. */
export function LinkChip(props: { link: Link }) {
  return (
    <a
      class={`chip k-${props.link.kind}`}
      href={props.link.url}
      target="_blank"
      rel="noopener noreferrer"
      title={`${KIND_META[props.link.kind].title}: ${linkText(props.link)}`}
      onClick={(e) => e.stopPropagation()}
      draggable={false}
    >
      <KindBadge kind={props.link.kind} />
      <span class="chip-text">{linkShort(props.link)}</span>
    </a>
  );
}
