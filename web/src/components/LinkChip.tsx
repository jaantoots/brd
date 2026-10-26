import type { Link } from "../api";
import { KIND_META, linkShort, linkText } from "../format";

export function KindBadge(props: { kind: Link["kind"] }) {
  return <span class={`kind-badge k-${props.kind}`}>{KIND_META[props.kind].badge}</span>;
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
      {linkShort(props.link)}
    </a>
  );
}
