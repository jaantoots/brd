// Splits the board width between lanes. Each lane shows its cards in an integer number of
// sub-columns; cards keep roughly the same width (CARD_MIN..CARD_MAX) on every lane.
// Spare sub-columns go to the lanes with the most rows of cards.

export const CARD_MIN = 240;
export const CARD_MAX = 320;
export const SUB_GAP = 6; // between sub-columns (= .lane-body gap)
const LANE_CHROME = 14; // .lane-body side padding + .lane border
const LANE_GAP = 10; // between lanes (= .lanes gap)

export type LaneLayout = { subs: number[]; cardW: number };

export function laneLayout(width: number, counts: number[]): LaneLayout {
  const n = counts.length;
  const subs = counts.map(() => 1);
  // room = sum(subs) * (cardW + SUB_GAP)
  const room = width - n * LANE_CHROME - (n - 1) * LANE_GAP + n * SUB_GAP;
  const total = Math.max(n, Math.floor(room / (CARD_MIN + SUB_GAP)));
  const rows = (i: number) => Math.ceil(counts[i] / subs[i]);
  for (let spare = total - n; spare > 0; spare--) {
    let busiest = 0;
    for (let i = 1; i < n; i++) if (rows(i) > rows(busiest)) busiest = i;
    if (rows(busiest) <= 1) break;
    subs[busiest]++;
  }
  const used = subs.reduce((a, b) => a + b, 0);
  const cardW = Math.min(CARD_MAX, Math.max(CARD_MIN, Math.floor(room / Math.max(used, 1) - SUB_GAP)));
  return { subs, cardW };
}

export const laneWidth = (subs: number, cardW: number) => subs * cardW + (subs - 1) * SUB_GAP + LANE_CHROME;

/** Id of the card a drop at (x, y) lands before, or null for the end of the lane.
 *  Cards are in rank order; in a multi-column lane they flow row by row. */
export function dropBefore(cards: { id: number; r: DOMRect }[], x: number, y: number, multi: boolean): number | null {
  if (!multi) return cards.find((c) => y < c.r.top + c.r.height / 2)?.id ?? null;
  const rows: (typeof cards)[] = [];
  for (const c of cards) {
    const row = rows[rows.length - 1];
    if (row && Math.abs(row[0].r.top - c.r.top) < 2) row.push(c);
    else rows.push([c]);
  }
  for (let i = 0; i < rows.length; i++) {
    if (y > Math.max(...rows[i].map((c) => c.r.bottom))) continue;
    const hit = rows[i].find((c) => x < c.r.left + c.r.width / 2);
    return (hit ?? rows[i + 1]?.[0])?.id ?? null;
  }
  return null;
}
