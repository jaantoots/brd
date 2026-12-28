//! The review page: the item's PRs and the files on the left, the code beside them.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use brd_model::review::*;
use brd_model::{PrId, PrState};
use leptos::ev::MouseEvent;
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{
    Element, HtmlElement, IntersectionObserver, IntersectionObserverEntry, IntersectionObserverInit,
};

use super::code::{self, Chosen, Drawing, Gap, Texts};
use super::keys::{Do, tip};
use super::{At, Sheet};
use crate::app::{App, Place, use_app};
use crate::icons::{self, ic};
use crate::{api, dom, item, time};

/// Lines that one press shows of a gap.
const MORE: u32 = 20;

#[component]
pub fn Page() -> impl IntoView {
    let app = use_app();
    let sheet = Memo::new_with_compare(move |_| app.sheet().map(Arc::new), |_, _| true);
    provide_context(sheet);
    let aim: Aim = Memo::new(move |_| {
        if app.review.chosen.with(Option::is_some) {
            return None;
        }
        let at = app.review.at.get();
        let hunk = sheet.with(|s| s.as_ref()?.hunk_at(at))?;
        Some(At {
            hunk: Some(hunk),
            ..at
        })
    });
    provide_context(aim);
    request_animation_frame(focus);
    Effect::new(move || {
        let title = sheet.with(|s| {
            let pr = &s.as_ref()?.opened.pr;
            Some(format!("{} {}", pr.id().short(), pr.bare_title()))
        });
        if let Some(t) = title {
            document().set_title(&t);
        }
    });
    let opened = Memo::new_with_compare(
        move |_| sheet.with(|s| s.as_ref().map(|s| s.opened.clone())),
        |a, b| match (a, b) {
            (Some(Some(a)), Some(Some(b))) => !Arc::ptr_eq(a, b),
            (a, b) => a.is_some() != b.is_some() || a.flatten().is_some() != b.flatten().is_some(),
        },
    );
    let body = move || match opened.get() {
        Some(o) => view! { <Code o=o /> }.into_any(),
        None => view! { <Waiting /> }.into_any(),
    };
    view! {
        <div id="review">
            <nav id="files">
                <Items />
                {move || opened.get().map(|o| files(app, sheet, &o))}
            </nav>
            <main id="code" tabindex="-1" on:click=move |e| clicked(app, &e) on:scroll=move |_| scrolled(app)>
                {body}
            </main>
        </div>
    }
}

type Shown = Memo<Option<Arc<Sheet>>>;

/// The hunk that `r` marks; none while lines are chosen, as it marks those.
type Aim = Memo<Option<At>>;

/// The code has the keys that scroll.
pub fn focus() {
    if let Some(el) = by_id("code") {
        let _ = el.focus();
    }
}

#[component]
fn Waiting() -> impl IntoView {
    let app = use_app();
    move || {
        let key = app.pr()?.key();
        Some(match app.review.failed.with(|f| f.get(&key).cloned()) {
            Some(e) => view! { <p class="none bad">{e}</p> }.into_any(),
            None => view! { <p class="none pulse">{ic(icons::RUNNING, "reading")}</p> }.into_any(),
        })
    }
}

/// The item and its PRs.
#[component]
fn Items() -> impl IntoView {
    let app = use_app();
    let row = Memo::new(move |_| app.review_row());
    let back = move |_| app.review_do(Do::Back);
    move || {
        let Some(r) = row.get() else {
            // On no board, or not known yet.
            return view! {
                <button class="ln of" title=tip(Do::Back) on:click=back>
                    <span class="gutter">{ic(icons::PR, "PR")}</span>
                    <b>{app.pr().map(|p| p.short())}</b>
                </button>
            }
            .into_any();
        };
        {
            let place = Place {
                slug: app.slug(),
                item: Some(r.id),
                pr: None,
            };
            view! {
                <a class="ln of" href=place.path() title=tip(Do::Back) on:click=move |e: MouseEvent| {
                    if !e.meta_key() && !e.ctrl_key() {
                        e.prevent_default();
                        back(e);
                    }
                }>
                    <span class="gutter">{ic(icons::kind(&r.kind), &r.kind)}</span>
                    <b>{r.name()}</b>
                    <span class="text">{r.title.clone()}</span>
                </a>
                {item::prs(app, &r)}
            }
            .into_any()
        }
    }
}

fn split(path: &str) -> (String, String) {
    let at = path.rfind('/').map_or(0, |i| i + 1);
    (path[..at].into(), path[at..].into())
}

fn letter(s: FileStatus) -> (&'static str, &'static str) {
    match s {
        FileStatus::Added => ("A", "done"),
        FileStatus::Deleted => ("D", "bad"),
        FileStatus::Modified => ("M", ""),
        FileStatus::Renamed => ("R", "progress"),
        FileStatus::Copied => ("C", "progress"),
    }
}

/// How far you are, in a sign: all, or what is left.
fn left_of(left: usize, total: usize) -> impl IntoView {
    match left {
        0 => ic(icons::PASS, "reviewed"),
        n => view! { <span class="left" class:begun=n < total title=format!("{n} of {total} lines left")>{n}</span> }
            .into_any(),
    }
}

fn files(app: App, sheet: Shown, o: &Arc<Opened>) -> impl IntoView + use<> {
    let all: Vec<_> = (o.files.iter().enumerate())
        .map(|(i, f)| {
            let ((dir, name), (sign, class)) = (split(&f.path), letter(f.status));
            let total = f.ids().count();
            let state = Memo::new(move |_| {
                sheet.with(|s| {
                    let s = s.as_ref()?;
                    let f = s.opened.files.get(i)?;
                    let left = s.left(f);
                    Some((left, code::matches(&s.filter, f, left), s.talked(f)))
                })
            });
            let here = move || app.review.at.with(|a| a.file == i);
            let left = move || state.get().map_or(0, |s| s.0);
            view! {
                <button
                    class="ln file"
                    class:here=here
                    class:through=move || left() == 0
                    hidden=move || state.get().is_none_or(|s| !s.1)
                    tabindex="-1"
                    title=f.path.clone()
                    on:click=move |_| {
                        app.open_file(i);
                        focus();
                    }
                >
                    <span class=format!("gutter {class}")>{sign}</span>
                    <span class="name">{name}</span>
                    <span class="dir">{dir}</span>
                    {move || state.get().is_some_and(|s| s.2).then(|| view! { <span class="threads">{ic(icons::THREAD, "open threads")}</span> })}
                    <span class="state">{move || left_of(left(), total)}</span>
                </button>
            }
        })
        .collect();
    let filter = move || {
        let f = app.review.filter.get();
        (!f.trim().is_empty()).then(|| {
            view! {
                <button class="ln" tabindex="-1" title=tip(Do::Filter) on:click=move |_| app.review_do(Do::Filter)>
                    <span class="gutter">{ic(icons::FIND, "filter")}</span>
                    {f}
                </button>
            }
        })
    };
    view! { <div class="sec">{filter} {all}</div> }
}

/// The open PR: what it is, and its files.
#[component]
fn Code(o: Arc<Opened>) -> impl IntoView {
    let app = use_app();
    let sheet: Shown = expect_context();
    let shown =
        Memo::new(move |_| sheet.with(|s| s.as_ref().map(|s| s.shown()).unwrap_or_default()));
    let total: usize = o.files.iter().map(|f| f.ids().count()).sum();
    let left = Memo::new(move |_| {
        sheet.with(|s| {
            let s = s.as_ref()?;
            Some(s.opened.files.iter().map(|f| s.left(f)).sum::<usize>())
        })
    });
    let pr = &o.pr;
    let (id, head) = (pr.id(), pr.head_sha.clone());
    // The list says when it is pushed to; the code changes only when you say so.
    let pushed = Memo::new(move |_| {
        let row = app.review_row();
        let Some(now) = row.iter().flat_map(|r| &r.prs).find(|p| p.pr.id() == id) else {
            // Nothing syncs it: what is said comes with its head.
            let talk = app.review.talks.with(|t| t.get(&id.key()).cloned())?;
            return (talk.head_sha != head).then_some(());
        };
        let new = !now.pr.head_sha.is_empty() && now.pr.head_sha != head;
        (new && now.pr.state != PrState::Merged).then_some(())
    });
    let pushed = move || {
        pushed.get().map(|()| {
            view! {
                <button class="warn" tabindex="-1" title=tip(Do::Refresh) on:click=move |_| app.review_do(Do::Refresh)>
                    {ic(icons::UP, "pushed to")} "new code"
                </button>
            }
        })
    };
    let reading = {
        let key = pr.id().key();
        move || {
            let on = app.review.reading.with(|r| r.contains(&key));
            on.then(|| view! { <span class="pulse">{ic(icons::REFRESH, "reading")}</span> })
        }
    };
    let since = o.before.clone().map(|from| {
        let url = format!(
            "https://github.com/{}/{}/compare/{from}..{}",
            pr.owner, pr.repo, pr.head_sha
        );
        view! {
            <a href=url target="_blank" rel="noopener" tabindex="-1" title="what was pushed since you looked, on GitHub">
                {ic(icons::OUT, "on GitHub")} {format!("{}…{}", short(&from), short(&pr.head_sha))}
            </a>
        }
    });
    let hide = move || app.review.hide.get();
    let shows = Memo::new(move |_| app.about_shown());
    let about = move || {
        // The description comes with what is said.
        let body = sheet.with(|s| Some(s.as_ref()?.talk.as_ref()?.body.clone()));
        body.filter(|_| shows.get())
            .map(|body| view! { <About body=body /> })
    };
    let checks = move || {
        let talk = sheet.with(|s| s.as_ref()?.talk.clone())?;
        let count = |s: CheckState| talk.checks.iter().filter(|c| c.state == s).count();
        let (passed, running) = (count(CheckState::Passed), count(CheckState::Running));
        let failed = super::failed(&talk);
        let ok = failed.is_empty() && running == 0 && passed > 0;
        Some(view! {
            {ok.then(|| view! { <span class="done" title=format!("{passed} checks passed")>{ic(icons::PASS, "checks passed")}</span> })}
            {(running > 0).then(|| view! { <span title="checks running">{ic(icons::RUNNING, "checks running")} {running}</span> })}
        })
    };
    // By name, as that says what to do.
    let failed = move || {
        let talk = sheet.with(|s| s.as_ref()?.talk.clone())?;
        let all = super::failed(&talk);
        let list: Vec<_> = (all.iter())
            .map(|c| {
                let class = if c.required { "bad" } else { "" };
                let title = match (c.state, c.required) {
                    (CheckState::Cancelled, _) => "cancelled",
                    (_, true) => "failed, and required",
                    _ => "failed, not required",
                };
                view! {
                    <a class=class href=c.url.clone() target="_blank" rel="noopener" tabindex="-1" title=title>
                        {ic(icons::FAIL, title)} {c.name.clone()}
                    </a>
                }
            })
            .collect();
        (!list.is_empty())
            .then(|| view! { <div class="facts failed" title=tip(Do::Failed)>{list}</div> })
    };
    let open = move || {
        let n = sheet.with(|s| {
            let talk = s.as_ref()?.talk.as_ref()?;
            Some((
                talk.threads.iter().filter(|t| !t.resolved).count(),
                talk.said.len(),
                talk.pending,
            ))
        });
        n.map(|(open, said, pending)| {
            view! {
                {(open > 0).then(|| view! {
                    <button class="warn" tabindex="-1" title=tip(Do::NextThread) on:click=move |_| app.review_do(Do::NextThread)>
                        {ic(icons::THREAD, "open threads")} {open}
                    </button>
                })}
                <button tabindex="-1" title=tip(Do::About) on:click=move |_| app.review_do(Do::About)>
                    {ic(icons::TEXT, "description and conversation")} {(said > 0).then_some(said)}
                </button>
                {pending.map(|n| view! {
                    <button class="warn" tabindex="-1" title=tip(Do::Verdict) on:click=move |_| app.review_do(Do::Verdict)>
                        {ic(icons::REVIEW_PR, "your review, not submitted")} {n}
                    </button>
                })}
            }
        })
    };
    let files = {
        let o = o.clone();
        let head = o.pr.head_sha.clone();
        view! {
            <For each=move || shown.get() key=move |i| (head.clone(), *i) let:i>
                <File o=o.clone() i=i />
            </For>
        }
    };
    let none = move || {
        shown.with(Vec::is_empty).then(|| match left.get() {
            Some(0) if hide() => {
                view! { <p class="none done">{ic(icons::PASS, "all reviewed")}</p> }.into_any()
            }
            _ => view! { <p class="none">"no match"</p> }.into_any(),
        })
    };
    view! {
        <header>
            <div>
                <h1>
                    <a class="key" href=pr.url.clone() target="_blank" rel="noopener" tabindex="-1" title=tip(Do::Browse)>
                        {pr.id().short()}
                    </a>
                    " "
                    {pr.bare_title().to_string()}
                </h1>
                <div class="facts">
                    <span>{pr.author.clone()}</span>
                    <span title="branch and base">{pr.head.clone()} " → " {pr.base.clone()}</span>
                    <span>{format!("+{} −{}", pr.additions, pr.deletions)}</span>
                    <span class="far" title="lines reviewed">{move || left.get().map(|n| format!("{} / {total}", total - n.min(total)))}</span>
                    <button tabindex="-1" class:off=move || !hide() title=tip(Do::Hide) on:click=move |_| app.review_do(Do::Hide)>
                        {move || if hide() { ic(icons::HIDDEN, "reviewed hidden") } else { ic(icons::EYE, "reviewed shown") }}
                    </button>
                    {checks} {open} {since} {pushed} {reading}
                </div>
                {failed}
            </div>
        </header>
        {about}
        {files}
        {none}
    }
}

fn short(sha: &str) -> String {
    sha.chars().take(7).collect()
}

#[component]
fn File(o: Arc<Opened>, i: usize) -> impl IntoView {
    let app = use_app();
    let sheet: Shown = expect_context();
    let f = &o.files[i];
    let near = near(i);
    let folded = Memo::new(move |_| {
        sheet.with(|s| {
            s.as_ref()
                .is_some_and(|s| s.opened.files.get(i).is_some_and(|f| s.folded(f)))
        })
    });
    let total = f.ids().count();
    let left = Memo::new(move |_| {
        sheet.with(|s| {
            let s = s.as_ref()?;
            Some(s.left(s.opened.files.get(i)?))
        })
    });
    let left = move || left.get().unwrap_or(0);
    let read = {
        let o = o.clone();
        move || {
            if near.get() && !folded.get() {
                read_texts(app, &o.pr.id(), &o.files[i]);
            }
        }
    };
    Effect::new(read);

    let (dir, name) = split(&f.path);
    let old = f
        .old_path
        .clone()
        .map(|p| view! { <span class="dir">{p} " → "</span> });
    let (sign, class) = letter(f.status);
    let ids: Vec<String> = f.ids().map(String::from).collect();
    let toggle = move |_| _ = app.toggle(ids.clone());
    let path = f.path.clone();
    let head = view! {
        <header class="file-head" class:through=move || left() == 0>
            <button class="gutter" tabindex="-1" title=tip(Do::Fold) on:click=move |_| app.fold_file(i)>
                {move || if folded.get() { ic(icons::RIGHT, "folded") } else { ic(icons::DOWN, "open") }}
            </button>
            <span class=format!("letter {class}") title=f.status.name()>{sign}</span>
            <button class="path" tabindex="-1" title="copy the path" on:click=move |_| app.copy(path.clone())>
                {old} <span class="dir">{dir}</span> <b>{name}</b>
            </button>
            {f.generated.then(|| view! { <span class="rule-of">"generated"</span> })}
            <span class="sizes">
                {(f.additions > 0).then(|| view! { <span class="done">{format!("+{}", f.additions)}</span> })}
                {(f.deletions > 0).then(|| view! { <span class="bad">{format!("−{}", f.deletions)}</span> })}
            </span>
            <button class="check" tabindex="-1" title=tip(Do::ToggleFile) on:click=toggle>
                {move || left_of(left(), total)}
            </button>
        </header>
    };
    // Until it comes near, only its room: a PR can have more lines than a page can hold.
    let room = f
        .hunks
        .iter()
        .map(|h| h.lines.len() + 1)
        .sum::<usize>()
        .min(4000);
    let body = {
        let o = o.clone();
        move || {
            if folded.get() {
                return ().into_any();
            }
            if !near.get() {
                let style = format!("height:{}px", room * 19);
                return view! { <div class="room" style=style></div> }.into_any();
            }
            let hunks: Vec<_> = (0..o.files[i].hunks.len())
                .map(|h| view! { <Lines o=o.clone() i=i h=h /> })
                .collect();
            let loose = {
                let o = o.clone();
                move || {
                    let all = sheet.with(|s| s.as_ref().map(|s| s.loose(&o.files[i])));
                    let all = all.unwrap_or_default();
                    all.iter().map(|t| thread(app, t)).collect::<Vec<_>>()
                }
            };
            view! { {note(&o.files[i])} {loose} {hunks} <Tail o=o.clone() i=i /> }.into_any()
        }
    };
    view! {
        <section
            class="file"
            class:on=move || app.review.at.get() == At { file: i, hunk: None }
            id=format!("f-{i}")
            data-file=i.to_string()
            data-at=format!("{i}")
        >
            {head}
            {body}
        </section>
    }
}

/// A comment. One that is minimized on GitHub is folded here too.
fn remark(app: App, c: Comment, sign: AnyView) -> AnyView {
    let when = c.at.to_string();
    let who = view! {
        <b>{c.by.to_string()}</b>
        {sign}
        <a href=c.url.to_string() target="_blank" rel="noopener" tabindex="-1" title=time::stamp_of(c.at)>
            {move || time::ago(app.now.get(), &when)}
        </a>
    };
    let body = view! { <div class="prose" inner_html=c.body.to_string()></div> };
    match c.minimized {
        Some(why) => view! {
            <details class="remark">
                <summary>{who} <span>{why.clone()}</span></summary>
                {body}
            </details>
        }
        .into_any(),
        None => view! { <div class="remark"><p>{who}</p> {body}</div> }.into_any(),
    }
}

struct Comment<'a> {
    by: &'a str,
    at: &'a str,
    url: &'a str,
    body: &'a str,
    minimized: Option<&'a String>,
}

fn thread(app: App, t: &Thread) -> AnyView {
    let id = t.id.clone();
    let on = move || app.review.thread.with(|now| now.as_ref() == Some(&id));
    let comments: Vec<_> = (t.comments.iter())
        .map(|c| {
            let sign = c.pending.then(
                || view! { <span class="warn">{ic(icons::REVIEW_PR, "not submitted")}</span> },
            );
            let of = Comment {
                by: &c.by,
                at: &c.at,
                url: &c.url,
                body: &c.body,
                minimized: c.minimized.as_ref(),
            };
            remark(app, of, sign.into_any())
        })
        .collect();
    let to = |act: Do| {
        let id = t.id.clone();
        move |_| {
            app.review.thread.set(Some(id.clone()));
            app.review_do(act);
        }
    };
    let does = view! {
        <div class="does">
            <button tabindex="-1" title=tip(Do::Answer) on:click=to(Do::Answer)>
                <kbd>"a"</kbd>
                {ic(icons::ANSWER, "answer")}
            </button>
            <button tabindex="-1" title=tip(Do::Resolve) on:click=to(Do::Resolve)>
                <kbd>"x"</kbd>
                {if t.resolved { ic(icons::UNDO, "open again") } else { ic(icons::PASS, "resolve") }}
            </button>
        </div>
    };
    let dom_id = format!("t-{}", t.id);
    if !t.resolved {
        return view! { <div class="thread" class:on=on id=dom_id>{comments} {does}</div> }
            .into_any();
    }
    let first = t.comments.first();
    let by = first.map(|c| c.by.clone());
    let says = t.gist.clone();
    view! {
        <details class="thread" class:on=on id=dom_id>
            <summary>{ic(icons::PASS, "resolved")} <b>{by}</b> <span class="text">{says}</span></summary>
            {comments}
            {does}
        </details>
    }
    .into_any()
}

/// The description, the conversation, and threads that have no place in the code.
#[component]
fn About(body: String) -> impl IntoView {
    let app = use_app();
    let sheet: Shown = expect_context();
    // Not the checks, which change by the minute: what you unfolded would fold again.
    let talk = Memo::new(move |_| {
        sheet.with(|s| {
            let s = s.as_ref()?;
            Some((s.talk.as_ref()?.said.clone(), s.elsewhere()))
        })
    });
    let said = move || {
        let (said, elsewhere) = talk.get()?;
        let said: Vec<_> = (said.iter())
            .map(|c| {
                let sign = c.verdict.map(|v| match v {
                    Verdict::Approve => view! { <span class="done">{ic(icons::APPROVED, "approved")}</span> }.into_any(),
                    Verdict::Changes => view! { <span class="warn">{ic(icons::CHANGES, "changes requested")}</span> }.into_any(),
                    Verdict::Comment => ic(icons::REVIEW_PR, "reviewed"),
                });
                let of = Comment {
                    by: &c.by,
                    at: &c.at,
                    url: &c.url,
                    body: &c.body,
                    minimized: c.minimized.as_ref(),
                };
                remark(app, of, sign.into_any())
            })
            .collect();
        let elsewhere: Vec<_> = elsewhere.iter().map(|t| thread(app, t)).collect();
        Some(view! { {elsewhere} {said} })
    };
    let body =
        (!body.trim().is_empty()).then(move || view! { <div class="prose" inner_html=body></div> });
    view! { <div class="about">{body} {said}</div> }
}

/// What changed other than lines.
fn note(f: &FileDiff) -> impl IntoView + use<> {
    let mode = (f.old_mode.as_ref().zip(f.new_mode.as_ref())).filter(|(a, b)| a != b);
    let says = match mode {
        _ if f.meta_id.is_empty() => return None,
        _ if f.binary => format!("binary, {}", f.status.name()),
        Some((a, b)) => format!("mode {a} → {b}"),
        None if f.status == FileStatus::Renamed => "renamed".into(),
        None => format!("empty, {}", f.status.name()),
    };
    Some(view! { <p class="meta">{says}</p> })
}

fn read_texts(app: App, id: &PrId, f: &FileDiff) {
    if f.binary || f.is_gitlink() {
        return;
    }
    let texts = app.review.texts;
    let old = (f.old_sha.clone()).filter(|_| f.deletions > 0);
    let old = old.zip(f.old_path.clone().or(Some(f.path.clone())));
    for (sha, path) in [old, f.new_sha.clone().zip(Some(f.path.clone()))]
        .into_iter()
        .flatten()
    {
        if texts.with_untracked(|t| t.contains_key(&sha)) {
            continue;
        }
        let id = id.clone();
        spawn_local(async move {
            if let Ok(t) = api::text(&id, &sha, &path).await {
                texts.update(|all| _ = all.insert(sha, Arc::new(t)));
            }
        });
    }
}

fn text_of(app: App, sha: Option<&String>) -> Option<Arc<Text>> {
    let sha = sha?;
    app.review.texts.with(|t| t.get(sha).cloned())
}

/// How many lines are shown of a gap, from above and from below.
fn shown_of(app: App, path: &str, i: usize, gap: &Gap) -> (u32, u32) {
    let key = (path.to_string(), i);
    let (above, below) = app
        .review
        .gaps
        .with(|g| g.get(&key).copied())
        .unwrap_or_default();
    let above = above.min(gap.len());
    (above, below.min(gap.len() - above))
}

/// The buttons that show more of a gap.
fn more(app: App, path: &str, i: usize, gap: Gap, last: bool) -> Option<AnyView> {
    let key = (path.to_string(), i);
    let (above, below) = shown_of(app, path, i, &gap);
    let hidden = gap.len() - above - below;
    if hidden == 0 {
        return None;
    }
    let set = move |a: u32, b: u32| {
        let key = key.clone();
        move |_| {
            app.review
                .gaps
                .update(|g| _ = g.insert(key.clone(), (a, b)))
        }
    };
    let some = hidden > MORE;
    Some(view! {
        <span class="more">
            {(some && i > 0).then(|| view! { <button tabindex="-1" title="more below the lines above" on:click=set(above + MORE, below)>{ic(icons::DOWN, "down")}</button> })}
            {(some && !last).then(|| view! { <button tabindex="-1" title="more above the lines below" on:click=set(above, below + MORE)>{ic(icons::HIGH, "up")}</button> })}
            <button tabindex="-1" title="lines hidden; show them all" on:click=set(gap.len(), 0)>{hidden}</button>
        </span>
    }
    .into_any())
}

fn gap_rows(app: App, f: &FileDiff, i: usize, gap: &Gap, text: &Text) -> (String, String) {
    let (above, below) = shown_of(app, &f.path, i, gap);
    let chosen = app.review.chosen.get().filter(|c| c.path == f.path);
    let draw = |from: u32, to: u32| match from <= to {
        true => code::draw_gap(gap, from, to, text, chosen.as_ref()),
        false => String::new(),
    };
    (
        draw(gap.from, (gap.from + above).saturating_sub(1)),
        draw(gap.to + 1 - below, gap.to),
    )
}

/// A hunk, with what is shown of the gap above it.
#[component]
fn Lines(o: Arc<Opened>, i: usize, h: usize) -> impl IntoView {
    let app = use_app();
    let sheet: Shown = expect_context();
    let aim: Aim = expect_context();
    let key = o.pr.id().key();
    let of = {
        let o = o.clone();
        move || (o.clone(), h)
    };
    let marked = {
        let of = of.clone();
        Memo::new(move |_| {
            let (o, h) = of();
            let marks = app.review.marks.with(|m| m.get(&key).cloned());
            let hunk = &o.files[i].hunks[h];
            marks.map_or_else(|| vec![false; hunk.lines.len()], |m| code::marked(hunk, &m))
        })
    };
    let at = (o.files[i].path.clone(), h);
    let whole = Memo::new(move |_| {
        let all = |s: &Sheet| !s.hide || s.kept.as_ref() == Some(&at.0);
        sheet.with(|s| s.as_ref().is_none_or(|s| all(s)))
            || app.review.whole.with(|w| w.contains(&at))
    });
    let threads = {
        let of = of.clone();
        Memo::new(move |_| {
            let (o, h) = of();
            let f = &o.files[i];
            sheet.with(|s| {
                let on = s.iter().flat_map(|s| s.threads_on(f, &f.hunks[h]));
                let mut on: Vec<(usize, Thread)> = on.map(|(i, t)| (i, t.clone())).collect();
                on.sort_by_key(|(i, _)| *i);
                on
            })
        })
    };
    // All, some, or none of them.
    let show = {
        let of = of.clone();
        Memo::new(move |_| {
            let (o, h) = of();
            let hunk = &o.files[i].hunks[h];
            match whole.get() {
                true => Some(vec![true; hunk.lines.len()]),
                // What is talked about stays in sight.
                false => threads.with(|t| {
                    let mut pinned = vec![false; hunk.lines.len()];
                    let open = t.iter().filter(|(_, t)| !t.resolved);
                    open.for_each(|(i, _)| pinned[*i] = true);
                    marked.with(|m| code::left(hunk, m, &pinned))
                }),
            }
        })
    };
    let chosen = {
        let of = of.clone();
        Memo::new(move |_| {
            let (o, h) = of();
            let f = &o.files[i];
            let hunk = &f.hunks[h];
            app.review.chosen.with(|c| match c {
                Some(c) if c.path == f.path => c.covers(hunk),
                _ => vec![],
            })
        })
    };
    let words = StoredValue::new(code::changed_words(&o.files[i].hunks[h]));
    let draw = {
        let of = of.clone();
        move |range: std::ops::Range<usize>| {
            let (o, h) = of();
            let f = &o.files[i];
            let (old, new) = (
                text_of(app, f.old_sha.as_ref()),
                text_of(app, f.new_sha.as_ref()),
            );
            show.with(|show| {
                let Some(show) = show else {
                    return String::new();
                };
                marked.with(|marked| {
                    chosen.with(|chosen| {
                        let d = Drawing {
                            hunk: &f.hunks[h],
                            texts: Texts {
                                old: old.as_deref(),
                                new: new.as_deref(),
                            },
                            marked,
                            show: Some(show),
                            chosen,
                        };
                        words.with_value(|w| code::draw(&d, w, range))
                    })
                })
            })
        }
    };
    let rows = {
        let lines = o.files[i].hunks[h].lines.len();
        move || {
            let part = |range: std::ops::Range<usize>| {
                let draw = draw.clone();
                view! { <div inner_html=move || draw(range.clone())></div> }.into_any()
            };
            let mut out = vec![];
            let mut from = 0;
            for (at, t) in threads.get() {
                if at + 1 > from {
                    out.push(part(from..at + 1));
                    from = at + 1;
                }
                // A resolved one goes with its lines.
                if !t.resolved || show.with(|s| s.as_ref().is_some_and(|s| s[at])) {
                    out.push(thread(app, &t));
                }
            }
            out.push(part(from..lines));
            out
        }
    };
    let gap = move |o: &Opened| code::gap(&o.files[i].hunks, h, None);
    let around = {
        let of = of.clone();
        Memo::new(move |_| {
            let (o, h) = of();
            let f = &o.files[i];
            let Some((gap, text)) = gap(&o).zip(text_of(app, f.new_sha.as_ref())) else {
                return Default::default();
            };
            gap_rows(app, f, h, &gap, &text)
        })
    };
    let expand = {
        let o = o.clone();
        move || {
            let f = &o.files[i];
            text_of(app, f.new_sha.as_ref())?;
            more(app, &f.path, h, gap(&o)?, false)
        }
    };
    let hunk = &o.files[i].hunks[h];
    let ids: Vec<String> = hunk.ids().map(String::from).collect();
    let total = ids.len();
    let left = move || total - marked.with(|m| m.iter().filter(|m| **m).count());
    let toggle = move |_| _ = app.toggle(ids.clone());
    let section = hunk.section.clone();
    let lines = hunk.lines.len();
    let path = o.files[i].path.clone();
    let unfold = move |_| (app.review.whole).update(|w| _ = w.insert((path.clone(), h)));
    let stub = move || {
        show.with(Option::is_none).then(|| {
            view! { <button class="unfold" tabindex="-1" title="lines reviewed; show them" on:click=unfold.clone()>{ic(icons::PASS, "reviewed")} {lines}</button> }
        })
    };
    view! {
        <div
            class="hunk"
            class:on=move || app.review.at.get() == At { file: i, hunk: Some(h) }
            class:aim=move || aim.get() == Some(At { file: i, hunk: Some(h) })
            id=format!("h-{i}-{h}")
            data-hunk=h.to_string()
            data-at=format!("{i}:{h}")
        >
            <div inner_html=move || around.get().0></div>
            <div class="hunk-head">
                {expand}
                <span class="section">{section}</span>
                {stub}
                <button class="check" tabindex="-1" title=tip(Do::Toggle) on:click=toggle>
                    {move || left_of(left(), total)}
                </button>
            </div>
            <div inner_html=move || around.get().1></div>
            {rows}
        </div>
    }
}

/// What follows the last hunk.
#[component]
fn Tail(o: Arc<Opened>, i: usize) -> impl IntoView {
    let app = use_app();
    let hunks = o.files[i].hunks.len();
    let gone = o.files[i].status == FileStatus::Deleted;
    let rest = move || {
        let f = &o.files[i];
        let text = text_of(app, f.new_sha.as_ref()).filter(|_| !gone)?;
        let gap = code::gap(&f.hunks, hunks, Some(text.len() as u32))?;
        let (above, below) = gap_rows(app, f, hunks, &gap, &text);
        let more = more(app, &f.path, hunks, gap, true);
        let more = more.map(|m| view! { <div class="hunk-head">{m}</div> });
        Some(view! {
            <div inner_html=above></div>
            {more}
            <div inner_html=below></div>
        })
    };
    view! { {rest} }
}

// ---- the page itself: clicks, scrolling, what is near ----

fn by_id(id: &str) -> Option<HtmlElement> {
    document().get_element_by_id(id)?.dyn_into().ok()
}

fn clicked(app: App, e: &MouseEvent) {
    let Some(el) = e.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
        return;
    };
    let up = |s: &str| el.closest(s).ok().flatten();
    let number = |el: &Element, name: &str| el.get_attribute(name)?.parse::<usize>().ok();
    // The keys act on the thread clicked, or on none.
    let thread = up(".thread").and_then(|t| Some(t.id().strip_prefix("t-")?.to_string()));
    app.review.thread.set(thread);
    let Some(file) = up("[data-file]").and_then(|f| number(&f, "data-file")) else {
        return;
    };
    let hunk = up("[data-hunk]").and_then(|h| number(&h, "data-hunk"));
    let Some(s) = app.sheet_now() else { return };
    let Some(f) = s.opened.files.get(file) else {
        return;
    };
    if let Some(h) = hunk {
        app.review.at.set(At {
            file,
            hunk: Some(h),
        });
        if up("[data-unfold]").is_some() {
            let key = (f.path.clone(), h);
            return app.review.whole.update(|w| _ = w.insert(key));
        }
    }
    // A line's number chooses it.
    if el.tag_name() == "B" {
        for (name, side) in [("data-old", Side::Old), ("data-new", Side::New)] {
            let Some(n) = number(&el, name) else { continue };
            let now = app.review.chosen.get_untracked();
            let same = |c: &&Chosen| c.path == f.path && c.side == side;
            let one = Chosen::one(f.path.clone(), side, n as u32);
            return app.review.chosen.set(match now.as_ref().filter(same) {
                Some(c) if e.shift_key() => Some(c.stretch(n as u32)),
                Some(c) if *c == one => None,
                _ => Some(one),
            });
        }
    }
    // The strip beside it marks the changed lines around it, or with alt the one.
    if el.tag_name() == "I"
        && let Some(hunk) = hunk.and_then(|h| f.hunks.get(h))
        && let Some(l) = up("[data-l]").and_then(|l| number(&l, "data-l"))
        && hunk.lines.get(l).is_some_and(|l| !l.id.is_empty())
    {
        let run = if e.alt_key() {
            l..l + 1
        } else {
            code::run(hunk, l)
        };
        app.toggle(hunk.lines[run].iter().map(|l| l.id.clone()).collect());
    }
}

thread_local! {
    /// When the page last scrolled by itself: the cursor doesn't follow that.
    static MOVED: Cell<f64> = const { Cell::new(0.0) };
    static WAITING: Cell<bool> = const { Cell::new(false) };
    static WATCHED: RefCell<HashMap<String, RwSignal<bool>>> = RefCell::default();
    static WATCH: Option<IntersectionObserver> = watch();
}

/// Bring a hunk or a file's head to the top, once it is drawn; without one, the PR's title.
pub fn scroll_to(at: Option<At>) {
    fn attempt(at: At, left: u32, was: Option<f64>) {
        request_animation_frame(move || {
            MOVED.set(dom::now());
            let hunk = at.hunk.and_then(|h| by_id(&format!("h-{}-{h}", at.file)));
            let found = hunk.is_some() || at.hunk.is_none();
            let Some(el) = hunk.or_else(|| by_id(&format!("f-{}", at.file))) else {
                if left > 0 {
                    attempt(at, left - 1, None);
                }
                return;
            };
            el.scroll_into_view();
            // Files drawn as they come near push it away: again, until it stays.
            let top = el.get_bounding_client_rect().top();
            if left > 0 && !(found && was == Some(top)) {
                attempt(at, left - 1, Some(top));
            }
        });
    }
    match at {
        Some(at) => attempt(at, 20, None),
        None => request_animation_frame(|| {
            MOVED.set(dom::now());
            dom::to_top("code");
        }),
    }
}

/// Bring a thread to where it can be read, once its hunk is drawn.
pub fn scroll_to_thread(at: At, id: String) {
    fn attempt(id: String, left: u32) {
        request_animation_frame(move || {
            MOVED.set(dom::now());
            match by_id(&format!("t-{id}")) {
                Some(el) if left == 0 || el.get_bounding_client_rect().height() > 0.0 => {
                    let o = web_sys::ScrollIntoViewOptions::new();
                    o.set_block(web_sys::ScrollLogicalPosition::Center);
                    el.scroll_into_view_with_scroll_into_view_options(&o);
                    // Once more, as what comes near it is drawn.
                    if left > 18 {
                        attempt(id, left.min(20) - 1);
                    }
                }
                _ if left > 0 => attempt(id, left - 1),
                _ => {}
            }
        });
    }
    scroll_to(Some(at));
    attempt(id, 60);
}

/// The cursor goes with the scroll, to what is at the top.
fn scrolled(app: App) {
    if WAITING.replace(true) {
        return;
    }
    request_animation_frame(move || {
        WAITING.set(false);
        if dom::now() - MOVED.get() < 300.0 {
            return;
        }
        let Some(code) = by_id("code") else { return };
        let top = code.get_bounding_client_rect().top() + 60.0;
        let Ok(all) = code.query_selector_all("[data-at]") else {
            return;
        };
        let el = |i: u32| all.item(i).and_then(|n| n.dyn_into::<Element>().ok());
        // They are in order, so half of them can be left out each time.
        let (mut from, mut to) = (0, all.length());
        while from < to {
            let mid = (from + to) / 2;
            match el(mid).is_some_and(|e| e.get_bounding_client_rect().top() <= top) {
                true => from = mid + 1,
                false => to = mid,
            }
        }
        let at = (from.checked_sub(1).and_then(el)).and_then(|e| e.get_attribute("data-at"));
        let Some(at) = at else { return };
        let (file, hunk) = match at.split_once(':') {
            Some((f, h)) => (f, h.parse().ok()),
            None => (at.as_str(), None),
        };
        let Ok(file) = file.parse() else { return };
        let at = At { file, hunk };
        // A thread that is out of sight isn't what the keys mean.
        if let Some(id) = app.review.thread.get_untracked() {
            let view = code.get_bounding_client_rect();
            let seen = by_id(&format!("t-{id}")).is_some_and(|t| {
                let t = t.get_bounding_client_rect();
                t.bottom() > view.top() && t.top() < view.bottom()
            });
            if !seen {
                app.review.thread.set(None);
            }
        }
        if app.review.at.get_untracked() != at {
            app.review.at.set(at);
        }
    });
}

fn watch() -> Option<IntersectionObserver> {
    let seen = Closure::<dyn Fn(js_sys::Array)>::new(|entries: js_sys::Array| {
        for e in entries.iter() {
            let e: IntersectionObserverEntry = e.unchecked_into();
            if e.is_intersecting() {
                let near = WATCHED.with_borrow_mut(|w| w.remove(&e.target().id()));
                if let Some(near) = near {
                    let _ = near.try_set(true);
                }
                WATCH.with(|w| w.iter().for_each(|w| w.unobserve(&e.target())));
            }
        }
    });
    let options = IntersectionObserverInit::new();
    options.set_root_margin("1500px 0px");
    let w = IntersectionObserver::new_with_options(seen.as_ref().unchecked_ref(), &options);
    seen.forget();
    w.ok()
}

/// Turns true once the file comes near the screen, and stays so.
fn near(i: usize) -> RwSignal<bool> {
    let near = RwSignal::new(false);
    let id = format!("f-{i}");
    request_animation_frame(move || {
        if let Some(el) = by_id(&id) {
            WATCHED.with_borrow_mut(|w| _ = w.insert(id, near));
            WATCH.with(|w| w.iter().for_each(|w| w.observe(&el)));
        }
    });
    near
}
