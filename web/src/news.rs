//! What a read of the sources brought, in a few words.

use std::sync::Arc;

use brd_model::Row;

/// Items named before the rest become a number.
const NAMED: usize = 3;

pub fn between(was: &[Arc<Row>], now: &[Arc<Row>]) -> String {
    let old = |r: &Row| was.iter().find(|o| o.id == r.id);
    let mut new = vec![];
    let mut changed = vec![];
    for r in now {
        match old(r) {
            None => new.push(r.name()),
            Some(o) if !same(o, r) => changed.push(r.name()),
            _ => {}
        }
    }
    let gone: Vec<String> = (was.iter())
        .filter(|o| !now.iter().any(|r| r.id == o.id))
        .map(|o| o.name())
        .collect();
    let said: Vec<String> = [("new", new), ("changed", changed), ("gone", gone)]
        .into_iter()
        .filter(|(_, names)| !names.is_empty())
        .map(|(what, names)| format!("{what}: {}", some(&names)))
        .collect();
    if said.is_empty() {
        "nothing new".into()
    } else {
        said.join("; ")
    }
}

/// Everything but the time of its last update, which moves for things that aren't shown.
fn same(a: &Row, b: &Row) -> bool {
    a == b
        || *a
            == Row {
                updated_at: a.updated_at.clone(),
                ..b.clone()
            }
}

fn some(names: &[String]) -> String {
    let mut out = names[..names.len().min(NAMED)].join(", ");
    if names.len() > NAMED {
        out.push_str(&format!(" and {} more", names.len() - NAMED));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::tests::row;

    #[test]
    fn says_what_changed() {
        let rows =
            |ids: &[i64]| -> Vec<Arc<Row>> { ids.iter().map(|i| Arc::new(row(*i))).collect() };
        let was = rows(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(between(&was, &was), "nothing new");
        let mut now = rows(&[2, 3, 4, 5, 6, 7]);
        for r in &mut now[..4] {
            Arc::make_mut(r).unread = true;
        }
        // Its age alone is not news.
        Arc::make_mut(&mut now[4]).updated_at = "later".into();
        assert_eq!(
            between(&was, &now),
            "new: PA-7; changed: PA-2, PA-3, PA-4 and 1 more; gone: PA-1"
        );
    }
}
