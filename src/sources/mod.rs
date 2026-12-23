//! Reading the places work already lives. Each source turns its own format into `Remote`s; the
//! only one that writes is Jira (see `ops`).

pub mod docs;
pub mod exec;
pub mod github;
pub mod jira;
pub mod sentry;

use std::time::Duration;

pub type Result<T> = std::result::Result<T, String>;

/// An HTTP client that never follows a redirect, so a token never leaves the host it is for.
pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into()
}

/// Run `f` over chunks of `items`, a few at a time, keeping order.
pub fn in_parallel<T: Sync, R: Send>(
    items: &[T],
    chunk: usize,
    f: impl Fn(&[T]) -> Result<Vec<R>> + Sync,
) -> Result<Vec<R>> {
    const AT_ONCE: usize = 4;
    let chunks: Vec<&[T]> = items.chunks(chunk.max(1)).collect();
    let mut out = vec![];
    for group in chunks.chunks(AT_ONCE) {
        let results: Vec<Result<Vec<R>>> = std::thread::scope(|s| {
            let running: Vec<_> = group.iter().map(|c| s.spawn(|| f(c))).collect();
            running
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("a lookup crashed".into())))
                .collect()
        });
        for r in results {
            out.extend(r?);
        }
    }
    Ok(out)
}
