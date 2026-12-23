//! Splits the board width between lanes. Each lane shows its cards in an integer number of
//! sub-columns; cards keep roughly the same width (`CARD_MIN..CARD_MAX`) on every lane.
//! Spare sub-columns go to the lanes with the most rows of cards.

const CARD_MIN: f64 = 240.0;
const CARD_MAX: f64 = 320.0;
/// Between sub-columns (= .lane-body gap).
const SUB_GAP: f64 = 6.0;
/// .lane-body side padding + .lane border.
const LANE_CHROME: f64 = 14.0;
/// Between lanes (= .lanes gap).
const LANE_GAP: f64 = 10.0;

#[derive(Debug, Clone, PartialEq)]
pub struct LaneLayout {
    pub subs: Vec<usize>,
    pub card_w: f64,
}

pub fn lane_layout(width: f64, counts: &[usize]) -> LaneLayout {
    let n = counts.len();
    let mut subs = vec![1; n];
    // room = sum(subs) * (card_w + SUB_GAP)
    let room = width - n as f64 * LANE_CHROME - (n as f64 - 1.0) * LANE_GAP + n as f64 * SUB_GAP;
    // Negative room saturates to 0.
    let total = (room / (CARD_MIN + SUB_GAP)).floor() as usize;
    for _ in n..total {
        let rows = |i: usize| counts[i].div_ceil(subs[i]);
        // First of the busiest lanes.
        let Some(busiest) = (0..n).rev().max_by_key(|&i| rows(i)) else {
            break;
        };
        if rows(busiest) <= 1 {
            break;
        }
        subs[busiest] += 1;
    }
    let used = subs.iter().sum::<usize>().max(1);
    let card_w = (room / used as f64 - SUB_GAP)
        .floor()
        .clamp(CARD_MIN, CARD_MAX);
    LaneLayout { subs, card_w }
}

pub fn lane_width(subs: usize, card_w: f64) -> f64 {
    subs as f64 * card_w + (subs as f64 - 1.0) * SUB_GAP + LANE_CHROME
}

/// A card's position on the page.
#[derive(Debug, Clone, Copy)]
pub struct CardBox {
    pub id: i64,
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

/// Id of the card a drop at (x, y) lands before, or None for the end of the lane.
/// Cards are in rank order; in a multi-column lane they flow row by row.
pub fn drop_before(cards: &[CardBox], x: f64, y: f64, multi: bool) -> Option<i64> {
    if !multi {
        return cards
            .iter()
            .find(|c| y < c.top + c.height / 2.0)
            .map(|c| c.id);
    }
    let rows: Vec<&[CardBox]> = cards.chunk_by(|a, b| (a.top - b.top).abs() < 2.0).collect();
    let bottom = |row: &[CardBox]| {
        row.iter()
            .map(|c| c.top + c.height)
            .fold(f64::MIN, f64::max)
    };
    let i = rows.iter().position(|row| y <= bottom(row))?;
    rows[i]
        .iter()
        .find(|c| x < c.left + c.width / 2.0)
        .or_else(|| rows.get(i + 1)?.first())
        .map(|c| c.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spare_columns_go_to_the_busiest_lanes() {
        // Narrow or unmeasured: one minimum-width sub-column each.
        for w in [0.0, 300.0] {
            let l = lane_layout(w, &[5, 1]);
            assert_eq!((l.subs, l.card_w), (vec![1, 1], CARD_MIN));
        }
        let l = lane_layout(1300.0, &[2, 9, 0]);
        assert_eq!(l.subs, [1, 3, 0].map(|s: usize| s.max(1)));
        // Never more sub-columns than cards need; width is capped.
        let l = lane_layout(5000.0, &[1, 2]);
        assert_eq!((l.subs, l.card_w), (vec![1, 2], CARD_MAX));
        assert_eq!(lane_layout(1000.0, &[]).subs, Vec::<usize>::new());
    }

    #[test]
    fn drop_position() {
        let card = |id, col: f64, row: f64| CardBox {
            id,
            left: col * 100.0,
            top: row * 50.0,
            width: 90.0,
            height: 40.0,
        };
        let single = [card(1, 0.0, 0.0), card(2, 0.0, 1.0)];
        assert_eq!(drop_before(&single, 0.0, 10.0, false), Some(1));
        assert_eq!(drop_before(&single, 0.0, 30.0, false), Some(2));
        assert_eq!(drop_before(&single, 0.0, 99.0, false), None);
        let multi = [card(1, 0.0, 0.0), card(2, 1.0, 0.0), card(3, 0.0, 1.0)];
        assert_eq!(drop_before(&multi, 60.0, 10.0, true), Some(2));
        assert_eq!(drop_before(&multi, 199.0, 10.0, true), Some(3));
        assert_eq!(drop_before(&multi, 199.0, 60.0, true), None);
        assert_eq!(drop_before(&multi, 0.0, 200.0, true), None);
    }
}
