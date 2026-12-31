//! The item panel: what is true of it, its PRs, what its doc or ticket says, and what happened.

use std::collections::HashMap;
use std::sync::Arc;

use brd_model::{Write, *};
use leptos::prelude::*;

use crate::app::{App, Beside, Pane, Place, use_app};
use crate::groups::Sel;
use crate::icons::{self, Icon, ic};
use crate::keys::{self, Act, tip};
use crate::list::{against, class_of_phase, held, ring, weight, written};
use crate::marks::{self, SMALL};
use crate::mode::http;
use crate::{facts, md, time};

#[component]
pub fn Item() -> impl IntoView {
    let app = use_app();
    // What the cursor is on, which a filter or a folded group can take off the item in the URL.
    let id = Memo::new(move |_| app.at());
    let row = Memo::new(move |_| app.row_of(id.get()?));
    let detail = Memo::new(move |_| app.detail(id.get()?));
    // Apart, as a run changes every few seconds and the rest needn't be drawn again for that.
    let texted = Memo::new(move |_| {
        let mut d = (*detail.get()?).clone();
        d.judgings.clear();
        Some(Arc::new(d))
    });
    // Another item starts at its top; a refetch leaves the scroll alone.
    Effect::new(move || {
        id.track();
        crate::dom::to_top("item");
    });
    let name = move || row.with(|r| r.as_ref().map(|r| r.title.clone()));
    view! {
        <section
            id="item"
            tabindex="-1"
            aria-label=name
            class:focus=move || app.pane.get() == Pane::Item
        >
            {move || match app.sel.get() {
                Some(Sel::Fold(s)) => Some(folded(app, s)),
                _ => None,
            }}
            {move || row.get().map(|r| top(app, &r))}
            {move || row.get().map(|r| evidence(app, &r))}
            {judged(app, id, row, detail)}
            {move || texted.get().map(|d| texts(app, &d))}
            {move || row.get().map(|r| links(&r))}
        </section>
    }
}

fn top(app: App, r: &Arc<Row>) -> impl IntoView + use<> {
    let key = match r.kind.as_str() {
        "idea" => String::new(),
        _ => r.name(),
    };
    let key = match r.url.as_deref().and_then(http) {
        Some(url) => view! {
            <a class="key" href=url.to_string() target="_blank" rel="noopener" tabindex="-1" title=tip(Act::Browse)>
                {key}
            </a>
        }
        .into_any(),
        None => view! { <span class="key">{key}</span> }.into_any(),
    };
    view! {
        <header>
            <span class="gutter">{ic(icons::kind(&r.kind), &r.kind)}</span>
            <div>
                <h1>{key} " " {r.title.clone()}</h1>
                {fields(app, r)}
            </div>
        </header>
        {told(app, r)}
    }
}

fn evidence(app: App, r: &Arc<Row>) -> impl IntoView + use<> {
    view! { {prs(app, r)} {occurrences(app, r)} }
}

/// What a folded group holds, by sign and in words.
fn folded(app: App, s: Status) -> AnyView {
    app.view.with(|v| {
        let rows: Vec<&Arc<Row>> = (v.iter().flat_map(|v| &v.rows))
            .filter(|r| r.status == s && app.layout.with(|l| l.lists(r)))
            .collect();
        let all: Vec<_> = (held(s, &rows).into_iter())
            .map(|(i, class, t, n)| {
                view! {
                    <div class="ln">
                        <span class=format!("gutter {class}")>{ic(i, &t)}</span>
                        <span class="num">{n}</span>
                        <span>{t}</span>
                    </div>
                }
            })
            .collect();
        view! { <div class="sec first">{all}</div> }.into_any()
    })
}

fn fields(app: App, r: &Row) -> impl IntoView + use<> {
    let fact = |act: Act, icon: Icon, text: String| {
        let run = move |_| app.run(act, keys::of(act).keys[0]);
        view! {
            <button tabindex="-1" title=tip(act) on:click=run>{ic(icon, tip(act))} {text}</button>
        }
    };
    let phase = r
        .phase
        .map(|p| view! { <span class=format!("phase {}", class_of_phase(p))>{fact(Act::Status, icons::phase(p), p.name().into())}</span> });
    let priority = (r.priority).map(|p| fact(Act::Priority, icons::priority(p), p.name().into()));
    let who = (r.key.is_some()).then(|| {
        let who = r.assignee.as_ref().map_or("Unassigned", |p| &p.name);
        fact(Act::Assign, icons::PERSON, who.into())
    });
    let due = r.is(Is::Due);
    let waiting = r.waiting.as_ref().map(|w| {
        let on = (w.on.clone()).map(|on| fact(Act::Hold, icons::WAIT, on));
        let until = (w.until.clone()).map(|u| fact(Act::Hold, icons::CLOCK, u));
        view! { <span class="pair" class:warn=due>{on} {until}</span> }
    });
    let closed = r.closed.as_ref().map(|c| {
        let how = fact(
            Act::Close,
            icons::outcome(c.outcome),
            c.outcome.name().into(),
        );
        let to = c.to.clone().map(|t| view! { <span>{t}</span> });
        let at =
            c.at.as_deref()
                .map(|t| view! { <span>{time::stamp_of(t)}</span> });
        view! { <span class="pair">{how} {to} {at}</span> }
    });
    let hidden = (r.status == Status::Hidden)
        .then(|| fact(Act::Hide, icons::HIDDEN, Status::Hidden.words().into()));
    let slug = app.slug();
    let parent = r.parent.as_ref().map(|p| {
        let epic = app.view.with_untracked(|v| {
            let rows = &v.as_ref()?.rows;
            (rows.iter())
                .find(|r| r.key.as_deref() == Some(&p.key))
                .map(|r| r.id)
        });
        let title = p.key.clone();
        let text = view! { {ic(icons::EPIC, &title)} {p.title.clone()} };
        match epic {
            Some(id) => {
                let item = Some(id);
                let place = Place {
                    slug,
                    item,
                    pr: None,
                };
                let open = app.follow(place.clone());
                view! { <a href=place.path() tabindex="-1" title=title on:click=open>{text}</a> }
                    .into_any()
            }
            None => view! { <span title=title>{text}</span> }.into_any(),
        }
    });
    let signals: Vec<_> = (r.signals.iter())
        .map(|s| {
            let (icon, class, state) = match s.state {
                SignalState::Ok => (icons::PASS, "", "ok"),
                SignalState::Busy => (icons::RUNNING, "agent", "busy"),
                SignalState::Bad => (icons::FAIL, "bad", "bad"),
            };
            let title = format!("{}\n{state}", s.name);
            let text = view! { {ic(icon, &title)} {s.name.clone()} };
            match s.url.as_deref().and_then(http) {
                Some(u) => view! {
                    <a class=class href=u.to_string() target="_blank" rel="noopener" tabindex="-1" title=title>
                        {text}
                    </a>
                }
                .into_any(),
                None => view! { <span class=class title=title>{text}</span> }.into_any(),
            }
        })
        .collect();
    let claim = r.claim.as_ref().map(|c| {
        let beat = c.beat.clone();
        view! {
            <span class="claim" class:agent=!c.stale title=tip(Act::Release)>
                {ring(app, c)} <span>{c.actor.clone()}</span> <span class="place">{c.place.clone()}</span>
                <span class="place">{move || time::ago(app.now.get(), &beat)}</span>
            </span>
        }
    });
    view! {
        <div class="facts">
            {phase} {priority} {who} {claim} {closed} {hidden} {waiting} {parent} {signals}
        </div>
    }
}

// ---- facts ----

/// What the PRs below, the fields above and an open question don't show: a sign, the values, and the
/// key that opens or settles it.
fn told(app: App, r: &Arc<Row>) -> impl IntoView + use<> {
    let shown = |f: &&Fact| matches!(f.is, Is::Refused | Is::Recurred | Is::Differs);
    let all: Vec<_> = (r.facts.iter().filter(shown))
        .map(|f| {
            let act = facts::key(r, f.is);
            let inner = view! {
                <span class=format!("gutter {}", weight(f.is))>{ic(icons::fact(f.is), f.is.words())}</span>
                <span class="on-what">{on_what(r, f)}</span>
                {act.map(|a| view! { <kbd class="go">{keys::shown(keys::of(a).keys[0])}</kbd> })}
            };
            match act {
                Some(act) => {
                    let press = move |_| app.run(act, keys::of(act).keys[0]);
                    view! {
                        <button class="ln fact" data-stop=f.is.words() tabindex="-1" title=tip(act) on:click=press>
                            {inner}
                        </button>
                    }
                    .into_any()
                }
                None => view! { <div class="ln fact">{inner}</div> }.into_any(),
            }
        })
        .collect();
    (!all.is_empty()).then(|| view! { <div class="sec told">{all}</div> })
}

fn on_what(r: &Row, f: &Fact) -> AnyView {
    match f.is {
        Is::Differs => (r.drift.iter())
            .map(|d| view! { {against(d)} <span class="text rule-of">{d.rule.clone()}</span> })
            .collect::<Vec<_>>()
            .into_any(),
        Is::Refused => facts::failed(r)
            .map(|o| {
                let why = o.error.clone().unwrap_or_default();
                view! { {written(o)} <span class="bad text" title=why.clone()>{why.clone()}</span> }
            })
            .collect::<Vec<_>>()
            .into_any(),
        _ => view! { <span class="text">{f.target.clone()}</span> }.into_any(),
    }
}

// ---- pull requests ----

fn drawing((w, h, s): (f64, f64, String), says: &'static str) -> impl IntoView {
    view! {
        <svg
            class="marks chart"
            viewBox=format!("0 0 {w:.0} {h}")
            style=format!("width:{w:.0}px")
            role="img"
            aria-label=says
            inner_html=s
        ></svg>
    }
}

/// Each opens its code here.
pub fn prs(app: App, r: &Row) -> impl IntoView + use<> {
    let item = r.id;
    if r.prs.is_empty() {
        return None;
    }
    let mut all = vec![];
    for repo in marks::stacks(r) {
        let mut first = true;
        for stack in repo {
            for (i, p) in stack.iter().enumerate() {
                all.push(pr(app, item, p, i > 0, i + 1 < stack.len(), first));
                first = false;
            }
        }
    }
    let landed: Vec<_> = marks::past(r)
        .into_iter()
        .map(|p| {
            let dropped = p.pr.state != PrState::Merged;
            let title = marks::say(p);
            view! {
                <a class:dropped=dropped href=p.pr.url.clone() target="_blank" rel="noopener" tabindex="-1" title=title>
                    {p.pr.id().short()}
                </a>
            }
        })
        .collect();
    let landed = (!landed.is_empty()).then(|| {
        view! {
            <div class="ln landed">
                <span class="gutter">{ic(icons::MERGE, "landed")}</span>
                <span class="flow">{landed}</span>
            </div>
        }
    });
    Some(view! { <div class="sec prs">{all} {landed}</div> })
}

/// `under` stands on the PR of the line above; `more` carries the one below.
fn pr(
    app: App,
    item: i64,
    p: &RowPr,
    under: bool,
    more: bool,
    first: bool,
) -> impl IntoView + use<> {
    let ground = match (under, more) {
        (true, true) => "M16.5 -6V24M16.5 19.5H33",
        (true, false) => "M16.5 -6V19.5H33",
        (false, true) => "M33 19.5H16.5V24",
        (false, false) => "M22 19.5H33",
    };
    let bar = marks::bar(p, 24.0, 19.0, &SMALL);
    let rail = format!(r#"{bar}<path class="ground" d="{ground}"/>"#);
    let sign = |icon: Icon, title: String| ic(icon, title);
    let ci = match p.pr.ci {
        Ci::None => None,
        Ci::Pending => Some(("", icons::RUNNING, "CI running")),
        Ci::Pass => Some(("done", icons::PASS, "CI green")),
        Ci::Fail => Some(("bad", icons::FAIL, "CI failing")),
    };
    let ci = ci.map(|(class, i, t)| view! { <span class=class>{sign(i, t.into())}</span> });
    let review = match (p.pr.state, p.pr.review) {
        (PrState::Draft, _) => Some(("", icons::FINISH, "draft".to_string())),
        (_, Review::Approved) => Some((
            "done",
            icons::APPROVED,
            format!("approved\n{}", p.pr.reviewers.join("\n")),
        )),
        (_, Review::Changes) => Some(("warn", icons::CHANGES, "changes requested".into())),
        _ if p.is.contains(&Is::Ready) => {
            let l = match &p.mark {
                Some(Write::Label(l)) => p.pr.label(&l.name),
                _ => None,
            };
            let at = l.and_then(|l| Some(time::stamp_of(l.at.as_deref()?)));
            let by = l.and_then(|l| l.by.clone());
            let title = Some("ready for approval".to_string())
                .into_iter()
                .chain(by)
                .chain(at);
            let title = title.collect::<Vec<_>>().join("\n");
            Some(("review", icons::REVIEW, title))
        }
        _ => None,
    };
    let warn = |i: Icon, t: &str| view! { <span class="sign warn">{sign(i, t.into())}</span> };
    let conflict = (p.pr.conflict).then(|| warn(icons::CONFLICT, "conflict"));
    let moved =
        (p.is.contains(&Is::Moved)).then(|| warn(icons::fact(Is::Moved), Is::Moved.words()));
    let threads = (p.pr.threads > 0).then(|| {
        let n = p.pr.threads;
        view! { <span class="threads">{ic(icons::THREAD, "open threads")}<span>{n}</span></span> }
    });
    let base = (!p.pr.on_default && p.stacked_on.is_none()).then(|| {
        view! { <span class="base" title=p.pr.base.clone()>{p.pr.base.clone()}</span> }
    });
    let read = p.progress.as_ref().map(|r| {
        let (class, says) = match r {
            r if r.done() => ("read done", "code reviewed".to_string()),
            r if r.moved => (
                "read warn",
                format!(
                    "{}\n{} of {} lines left",
                    Is::Pushed.words(),
                    r.left,
                    r.total
                ),
            ),
            r => (
                "read",
                format!("{} of {} lines left to review", r.left, r.total),
            ),
        };
        let left = (!r.done()).then_some(r.left);
        view! { <span class=class title=says.clone()>{ic(icons::CODE, &says)} {left}</span> }
    });
    let id = p.pr.id();
    let place = app.review_place(item, id.clone());
    let title = format!("{}\n+{} −{}", marks::say(p), p.pr.additions, p.pr.deletions);
    view! {
        <a
            class="ln pr"
            class:here=move || app.pr().as_ref() == Some(&id)
            data-stop=p.pr.url.clone()
            href=place.path()
            tabindex="-1"
            title=title
            on:click=app.follow(place.clone())
        >
            <svg class="marks rail" width="44" height="24" inner_html=rail></svg>
            <span class="num">{p.pr.number}</span>
            <span class="pr-title">{p.pr.bare_title().to_string()}</span>
            {base}
            {first.then(|| view! { <span class="repo">{p.pr.repo.clone()}</span> })}
            {read}
            {threads}
            {moved}
            {conflict}
            <span class="sign">{ci}</span>
            {review.map(|(class, i, t)| view! { <span class=format!("sign {class}")>{sign(i, t)}</span> })}
        </a>
    }
}

// ---- on call ----

fn occurrences(app: App, r: &Arc<Row>) -> impl IntoView + use<> {
    if r.seen.is_empty() && r.sentry.is_empty() {
        return None;
    }
    let row = r.clone();
    let minute = Memo::new(move |_| (app.now.get() / 60_000.0).floor());
    let chart = move || {
        marks::time_chart(&row, minute.get() * 60_000.0).map(|c| {
            drawing(
                c,
                "When it happened and was discussed; the past is closer together",
            )
        })
    };
    let seen: Vec<_> = (r.seen.iter())
        .map(|o| {
            view! {
                <div class="ln seen">
                    <span class="gutter">{ic(icons::SEEN, "seen")}</span>
                    <span class="when">{o.at.as_deref().map(time::stamp_of)}</span>
                    <span class="place">{o.place.clone()}</span>
                    <span class="text" title=o.text.clone()>{o.text.clone()}</span>
                </div>
            }
        })
        .collect();
    let sentry: Vec<_> = (r.sentry.iter())
        .map(|s| {
            let last = s.last_seen.clone();
            let title = format!(
                "{}, {}: first {}, last {}",
                s.title,
                s.status,
                time::stamp_of(&s.first_seen),
                time::stamp_of(&s.last_seen)
            );
            view! {
                <a class="ln seen" data-stop=s.url.clone() href=s.url.clone() target="_blank" rel="noopener" tabindex="-1" title=title>
                    <span class="gutter">{ic(icons::SENTRY, "Sentry issue")}</span>
                    <span class="issue">{s.id.clone()}</span>
                    <span class="place">{format!("{}×", s.count)}</span>
                    <span class="text">{s.title.clone()}</span>
                    <span class="age">{move || time::ago(app.now.get(), &last)}</span>
                </a>
            }
        })
        .collect();
    Some(view! { <div class="sec">{chart} {seen} {sentry}</div> })
}

// ---- what a reviewer made of it ----

fn judged(
    app: App,
    id: Memo<Option<i64>>,
    row: Memo<Option<Arc<Row>>>,
    detail: Memo<Option<Arc<Detail>>>,
) -> impl IntoView {
    let runs = move |going: bool| {
        Memo::new(move |_| {
            let d = detail.get()?;
            let all = d.judgings.iter().cloned();
            let all: Vec<Judging> = all
                .filter(|j| (j.state == Judged::Running) == going)
                .collect();
            (!all.is_empty()).then_some(all)
        })
    };
    let (going, over) = (runs(true), runs(false));
    // Those you unfolded or folded yourself. The last one is open unless you did.
    let folds = StoredValue::new(HashMap::<i64, bool>::new());
    Effect::new(move || {
        id.track();
        folds.update_value(HashMap::clear);
    });
    let now = move || {
        let all: Vec<_> = (going.get()?.into_iter())
            .map(|j| {
                let from = time::parse(&j.at).unwrap_or_default();
                let spent = Some(j.spent()).filter(|s| !s.is_empty());
                let doing = (!j.doing.is_empty()).then(|| prose(&j.doing, true));
                view! {
                    <div class="ln agent">
                        <span class="gutter agent pulse">{ic(icons::JUDGE, j.state.words())}</span>
                        <span>{move || judging::lasted(((app.now.get() - from) / 1000.0) as i64)}</span>
                        <span class="place">{spent}</span>
                    </div>
                    {doing.map(|d| view! { <div class="verdict prose">{d}</div> })}
                }
            })
            .collect();
        Some(view! { <div class="sec">{all}</div> })
    };
    let before = move || {
        let r = row.get()?;
        let all: Vec<_> = (over.get()?.into_iter().enumerate())
            .map(|(i, j)| run(app, &r, &j, i == 0, folds))
            .collect();
        Some(view! { <div class="sec">{all}</div> })
    };
    view! { {now} {before} }
}

fn run(
    app: App,
    r: &Row,
    j: &Judging,
    last: bool,
    folds: StoredValue<HashMap<i64, bool>>,
) -> impl IntoView + use<> {
    let id = j.id;
    let (class, icon) = match j.state {
        Judged::Ready => ("done", icons::APPROVED),
        Judged::NotReady => ("warn", icons::CHANGES),
        _ => ("bad", icons::FAIL),
    };
    let says = j.state.words();
    let moved = (j.state != Judged::Failed && j.moved(r)).then(|| {
        view! { <span class="sign warn">{ic(icons::COMMIT, "moved since")}</span> }
    });
    let ended = j.ended.clone().unwrap_or_else(|| j.at.clone());
    let lasted = (time::parse(&j.at).zip(j.ended.as_deref().and_then(time::parse)))
        .map(|(from, to)| judging::lasted(((to - from) / 1000.0) as i64));
    let spent = Some(j.spent()).filter(|s| !s.is_empty());
    let spent: Vec<String> = lasted.into_iter().chain(spent).collect();
    let mut title = vec![
        j.model.clone(),
        format!("asked by {}", j.by),
        time::stamp_of(&j.at),
    ];
    title.extend(j.tokens.map(|t| {
        let [input, cached, output] = [t.input, t.cached, t.output].map(judging::short);
        format!("{input} in, {cached} of it cached\n{output} out")
    }));
    title.extend(j.cost.map(|c| format!("${c:.2} at API prices")));
    title.extend(j.prs.iter().map(|(id, head)| {
        let head = head.get(..7).unwrap_or(head);
        format!("{} {head}", id.short())
    }));
    // The line above says it.
    let found = match j.text.split_once('\n') {
        Some((first, rest)) if first.starts_with("**Verdict:**") => rest.trim(),
        None if j.state != Judged::Failed => "",
        _ => &j.text,
    };
    let open = folds.with_value(|f| f.get(&id).copied()).unwrap_or(last);
    let fold = move |e: leptos::ev::Event| {
        let open = event_target::<web_sys::HtmlDetailsElement>(&e).open();
        // It also comes when one is first drawn, as nobody's doing.
        folds.update_value(|f| {
            _ = match open == last {
                true => f.remove(&id),
                false => f.insert(id, open),
            }
        });
    };
    let body = (!found.is_empty())
        .then(|| view! { <div class="verdict prose">{prose(found, false)}</div> });
    view! {
        <details class="judged" open=open on:toggle=fold>
            <summary class="ln" data-stop=format!("judged {id}") tabindex="-1" title=title.join("\n")>
                <span class=format!("gutter {class}")>{ic(icon, says)}</span>
                <span>{says}</span>
                {moved}
                <span class="place">{spent.join(" · ")}</span>
                <span class="age">{move || time::ago(app.now.get(), &ended)}</span>
            </summary>
            {body}
        </details>
    }
}

// ---- texts, from the detail ----

fn block(icon: Icon, title: &str, body: impl IntoView + 'static) -> AnyView {
    let icon = ic(icon, title);
    view! {
        <div class="sec block">
            <span class="gutter">{icon}</span>
            <div class="prose">{body.into_any()}</div>
        </div>
    }
    .into_any()
}

fn prose(s: &str, breaks: bool) -> impl IntoView + use<> {
    view! { <div inner_html=md::html(s, breaks)></div> }
}

fn doc(doc: &Doc) -> impl IntoView + use<> {
    let path = match doc.url.as_deref().and_then(http) {
        Some(u) => view! {
            <a class="path" data-stop="doc" href=u.to_string() target="_blank" rel="noopener" tabindex="-1" title=tip(Act::GoDoc)>
                {doc.path.clone()}
            </a>
        }
        .into_any(),
        None => view! { <span class="path">{doc.path.clone()}</span> }.into_any(),
    };
    let labelled = |label: &str, text: &str| {
        (!text.trim().is_empty()).then(|| {
            let html = md::html(&format!("**{label}** {text}"), false);
            view! { <div class="status" inner_html=html></div> }
        })
    };
    view! {
        {path} {prose(&doc.lede, false)} {labelled("Status", &doc.status)}
        {labelled("Next", &doc.next)}
    }
}

fn texts(app: App, d: &Arc<Detail>) -> impl IntoView + use<> {
    let r = &d.row;
    let track = d
        .doc
        .as_ref()
        .map(|x| block(icons::DOC, "track doc", doc(x)));
    let brief = (!r.brief.trim().is_empty()).then(|| {
        let text = prose(&r.brief, true);
        // From before briefs were brief: the start of it, and the rest once it has the focus.
        if r.brief.chars().count() > BRIEF_MAX {
            let long = view! { <div class="long" data-stop="brief" tabindex="-1">{text}</div> };
            block(icons::TEXT, "brief", long)
        } else {
            block(icons::TEXT, "brief", text)
        }
    });
    let description = (d.doc.is_none() && !d.description.trim().is_empty()).then(|| {
        block(
            icons::JIRA,
            "ticket description",
            prose(&d.description, true),
        )
    });
    let answered: Vec<_> = (r.asks.iter())
        .filter_map(|a| {
            let said = a.answer.clone()?;
            let at = a
                .answered_at
                .as_deref()
                .map(time::stamp_of)
                .unwrap_or_default();
            Some(view! {
                <div class="ln answered" title=format!("{}\n{at}", a.by)>
                    <span class="gutter">{ic(icons::ANSWER, "answered")}</span>
                    <span class="text">{a.question.clone()}</span>
                    <b>{said}</b>
                </div>
            })
        })
        .collect();
    let answered = (!answered.is_empty()).then(|| view! { <div class="sec">{answered}</div> });
    let comments: Vec<_> = (d.comments.iter())
        .map(|c| {
            let body = view! {
                <span class="path">{c.author.clone()} " " {time::stamp_of(&c.at)}</span>
                {prose(&c.body, true)}
            };
            block(icons::THREAD, "comment", body)
        })
        .collect();
    let activity = d.activity.first().map(|last| {
        let last = last.at.clone();
        let n = d.activity.len();
        let show = move |_| app.beside.set(Some(Beside::Activity));
        view! {
            <div class="sec">
                <button class="ln" data-stop="activity" tabindex="-1" title=tip(Act::Side) on:click=show>
                    <span class="gutter">{ic(icons::CLOCK, "activity")}</span>
                    <span class="place">{n} {if n == 1 { " change" } else { " changes" }}</span>
                    <span class="age">{move || time::ago(app.now.get(), &last)}</span>
                </button>
            </div>
        }
    });
    view! { {track} {brief} {description} {answered} {comments} {activity} }
}

fn links(r: &Row) -> impl IntoView + use<> {
    // Its own ticket, PRs and Sentry issues are above already.
    let shown = |l: &&Link| match l.kind.as_str() {
        "jira" => r.key.as_deref() != Some(&l.short_text()),
        "github_pr" => !r.prs.iter().any(|p| p.pr.id().short() == l.short_text()),
        "sentry" => !r.sentry.iter().any(|s| s.id == l.short_text()),
        _ => true,
    };
    let all: Vec<_> = (r.links.iter().filter(shown))
        .filter_map(|l| {
            let url = http(&l.url)?.to_string();
            let ts = l.reference.get("ts").and_then(|t| t.as_str()?.parse::<f64>().ok());
            let text = l.label.clone().filter(|t| !t.is_empty());
            Some(view! {
                <a class="link" data-stop=url.clone() href=url target="_blank" rel="noopener" tabindex="-1" title=l.text()>
                    {ic(icons::link(&l.kind), &l.kind)}
                    <span class="text">{text.unwrap_or_else(|| l.short_text())}</span>
                    <span class="age">{ts.map(|t| time::stamp(t * 1000.0))}</span>
                </a>
            })
        })
        .collect();
    (!all.is_empty()).then(|| view! { <div class="sec links">{all}</div> })
}
