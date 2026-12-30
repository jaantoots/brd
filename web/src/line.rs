//! The command line, and what grows out of it: the open question, a prompt's choices, the
//! keyboard map.

use brd_model::{Write, *};
use leptos::prelude::*;

use crate::app::{App, Place, use_app};
use crate::icons::{self, ic};
use crate::keys::{self, Act, BOARD, tip};
use crate::list::{ring, weight, written};
use crate::mode::{Mode, Pick};
use crate::undo::Note;
use crate::{facts, marks, review, time};

#[component]
pub fn Foot() -> impl IntoView {
    let app = use_app();
    let asking = Memo::new(move |_| {
        // A reply keeps its own question in sight, whatever is asked meanwhile.
        let (r, ask) = match app.mode.get() {
            // There the digits don't answer it.
            None if app.pr().is_some() => return None,
            None => {
                let r = app.row()?;
                let ask = facts::open_ask(&r)?.clone();
                (r, ask)
            }
            Some(Mode::Reply(id, ask)) => {
                let r = app.row_of(id)?;
                let ask = r.asks.iter().find(|a| a.id == ask)?.clone();
                (r, ask)
            }
            _ => return None,
        };
        Some((r.id, ask, r.claim.clone()))
    });
    let choosing = Memo::new(move |_| app.mode.with(Option::is_some));
    let line = move || match choosing.get() {
        true => view! { <Prompt /> }.into_any(),
        false => view! { <Says /> }.into_any(),
    };
    view! {
        <footer>
            <div class="heard" role="status" aria-live="polite">
                {move || app.said.get().map(|s| s.note.read_out())}
            </div>
            {move || app.map.get().then(|| view! { <Map /> })}
            {move || asking.get().map(|(id, a, c)| question(app, id, &a, c.as_ref()))}
            {move || choosing.get().then(|| view! { <Choices /> })}
            // A prompt has the line to itself.
            <div id="line">{line} {move || (!choosing.get()).then(|| view! { <State /> })}</div>
        </footer>
    }
}

/// An agent's question with its options by number.
fn question(app: App, id: i64, a: &Ask, c: Option<&Claim>) -> impl IntoView + use<> {
    let ask = a.id;
    let at = a.at.clone();
    let over = a.answer.is_some();
    let options: Vec<_> = (a.options.iter().enumerate())
        .map(|(i, o)| {
            let default = a.default.as_ref() == Some(o) && !over;
            let text = o.clone();
            let answer = move |_| app.answer(id, ask, text.clone());
            view! {
                <button class="option" class:default=default disabled=over tabindex="-1" on:click=answer>
                    <kbd>{i + 1}</kbd>
                    <span>{o.clone()}</span>
                    {default.then(|| view! { <span class="meanwhile">"default"</span> })}
                </button>
            }
        })
        .collect();
    let reply = move |_| app.ask(Mode::Reply(id, ask));
    let answered = a
        .answer
        .clone()
        .map(|t| view! { {ic(icons::PASS, "answered")} <b>{t}</b> });
    view! {
        <div class="ask">
            <span class="turn warn">{ic(icons::ANSWER, Is::Question.words())}</span>
            <div>
                <p>
                    <span>{a.question.clone()}</span>
                    <span class="by">
                        {c.map(|c| ring(app, c))} {a.by.clone()} " "
                        {move || time::ago(app.now.get(), &at)}
                    </span>
                </p>
                <div class="options">
                    {options} {answered}
                    <button disabled=over class="option" tabindex="-1" title=tip(Act::Reply) on:click=reply>
                        <kbd>"i"</kbd>
                        {ic(icons::FINISH, tip(Act::Reply))}
                    </button>
                </div>
            </div>
        </div>
    }
}

/// What was done last.
#[component]
fn Says() -> impl IntoView {
    let app = use_app();
    let next = move || {
        let none = app.no_match().then(|| {
            view! { <span class="words idle">"no match"</span> }
        });
        view! { <span class="turn"></span> {none} }
    };
    let said = move || {
        app.said.get().map(|s| {
            let undo = s.undo.then(|| {
                view! {
                    <button tabindex="-1" title=tip(Act::Undo) on:click=move |_| app.run(Act::Undo, "u")>
                        <kbd>"u"</kbd>
                        " undo"
                    </button>
                }
            });
            view! {
                <span class="said" class:bad=s.bad>
                    {note(&s.note)}
                    {undo}
                </span>
            }
        })
    };
    let going = || {
        view! {
            <span class="turn"><kbd>"g"</kbd></span>
            <span class="words going">
                <kbd>"g"</kbd> " top" <kbd>"p"</kbd> " PR" <kbd>"d"</kbd> " doc" <kbd>"s"</kbd>
                " Sentry"
            </span>
        }
    };
    move || match app.going.get() {
        true => going().into_any(),
        false => view! { {next} {said} }.into_any(),
    }
}

fn note(n: &Note) -> impl IntoView + use<> {
    let sign = n.sign.map(|(i, says)| ic(i, says));
    let text = n.text.clone();
    view! {
        <span class="key">{n.on.clone()}</span>
        {sign}
        <span class="words" title=text.clone()>{text.clone()}</span>
    }
}

/// The filter, how fresh the sources are, and the boards.
#[component]
fn State() -> impl IntoView {
    let app = use_app();
    let sync = move || {
        let sources = app
            .view
            .with(|v| v.as_ref().map(|v| v.sync.clone()))
            .unwrap_or_default();
        let newest = sources.iter().filter_map(|s| s.at.clone()).max();
        let mut title: Vec<String> = (sources.iter())
            .map(|s| {
                let at = s.at.as_deref().map_or("never".into(), time::stamp_of);
                format!("{} {at}", s.source)
            })
            .collect();
        title.push(tip(Act::Sync));
        let failed: Vec<_> = (sources.iter())
            .filter_map(|s| {
                let why = format!("{}\n{}", s.source, s.error.as_ref()?);
                let icon = ic(icons::FAIL, &why);
                Some(view! { <span class="bad" title=why>{icon} {s.source.clone()}</span> })
            })
            .collect();
        let age = move || newest.as_deref().map(|t| time::ago(app.now.get(), t));
        let read = move |_| app.run(Act::Sync, "r");
        let button = (!sources.is_empty()).then(|| {
            view! {
                <button tabindex="-1" class:pulse=move || app.syncing.get() title=title.join("\n") on:click=read>
                    {ic(icons::REFRESH, "read the sources again")} {age}
                </button>
            }
        });
        view! { {failed} {button} }
    };
    let offline = move || {
        let icon = || ic(icons::OFFLINE, "brd isn't answering; trying again");
        (!app.live.get()).then(|| view! { <span class="bad">{icon()}</span> })
    };
    let filter = move || {
        let f = app.filter();
        let shown = !f.trim().is_empty() && app.mode.with(|m| *m != Some(Mode::Filter));
        shown.then(|| {
            view! {
                <button class="filter" tabindex="-1" title=tip(Act::Filter) on:click=move |_| app.run(Act::Filter, "/")>
                    {ic(icons::FIND, "filter")} {f}
                </button>
            }
        })
    };
    let boards = move || {
        let here = app.place.with(|p| p.slug.clone());
        (app.boards.get().into_iter())
            .map(|b| {
                let slug = b.board.slug.clone();
                let title = [
                    ("open", b.open),
                    ("ideas", b.ideas),
                    ("questions", b.questions),
                    ("changed", b.unread),
                ];
                let title = title.map(|(what, n)| format!("{what} {n}")).join("\n");
                let class = if slug == here { "board here" } else { "board" };
                let place = Place { slug, ..Place::default() };
                view! {
                    <a class=class href=place.path() tabindex="-1" title=title on:click=app.follow(place)>
                        <span class="name">{b.board.name.clone()}</span>
                        {(b.questions > 0).then(|| view! { <span class="count some">{b.questions}</span> })}
                        {(b.unread > 0).then(|| view! { <span class="count"><span class="new"></span> {b.unread}</span> })}
                    </a>
                }
            })
            .collect::<Vec<_>>()
    };
    let map = move |_| app.run(Act::Keys, "?");
    view! {
        <div id="state">
            {filter} {offline} {sync} <span class="boards">{boards}</span>
            <button tabindex="-1" class:down=move || app.map.get() title=tip(Act::Keys) on:click=map>
                {ic(icons::HELP, "keys")}
            </button>
        </div>
    }
}

/// Characters left from which on it is worth saying.
const NEAR: i64 = 60;

/// Where a prompt is typed.
#[component]
fn Prompt() -> impl IntoView {
    let app = use_app();
    let mode = Memo::new(move |_| app.mode.get());
    let about = move || {
        let m = mode.get()?;
        let row = m.item().and_then(|id| app.row_of(id));
        let text = |t: String| view! { <span title=t.clone()>{t.clone()}</span> }.into_any();
        let so_far = match &m {
            Mode::New(s) => (s.others().cloned())
                .map(text)
                .collect::<Vec<_>>()
                .into_any(),
            Mode::Edit(_, _, s) if s.at() > 0 => s.others().next().cloned().map(text).into_any(),
            Mode::Went(_, o) => ic(icons::outcome(*o), o.name()),
            Mode::HoldUntil(_, who) => text(who.clone()),
            Mode::Prompt(id) => (app.launch.get())
                .filter(|(of, _)| of == id)
                .map(|(_, l)| {
                    let (icon, says) = match l.new {
                        true => (icons::PLUS, "new workspace"),
                        false => (icons::RIGHT, "workspace"),
                    };
                    view! { {ic(icon, says)} {text(l.workspace)} }
                })
                .into_any(),
            Mode::Retry(_) => (row.iter().flat_map(|r| facts::failed(r)).map(written))
                .collect::<Vec<_>>()
                .into_any(),
            Mode::Ticket(_) => (row.as_ref())
                .map(|r| {
                    let project = app
                        .view
                        .with(|v| v.as_ref()?.board.sources.jira.clone()?.project);
                    let had = r.links.iter().find(|l| l.kind == "jira");
                    let had = had.map(|l| {
                        view! { <span class="warn">{ic(icons::JIRA, "it has one")} {l.short_text()}</span> }
                    });
                    let epic = r.parent.as_ref().map(|p| p.title.clone());
                    let epic = epic.map(|t| view! { {ic(icons::EPIC, "epic")} {text(t)} });
                    view! { {had} {project.map(text)} {text(r.title.clone())} {epic} }
                })
                .into_any(),
            _ => ().into_any(),
        };
        // The cursor can be elsewhere by now.
        let away = m.item().is_some_and(|id| app.at() != Some(id));
        let on = row.map(|r| (r.name(), r.title.clone()));
        Some(view! {
            <span class="turn" class:pulse=move || app.sending.get()>{ic(m.icon(), m.asks())}</span>
            {on.map(|(k, t)| view! { <span class="key" class:away=away title=t>{k}</span> })}
            <span class="so-far" class:shown=matches!(m, Mode::Ticket(_) | Mode::Retry(_))>{so_far}</span>
        })
    };
    let typed = Memo::new(move |_| mode.with(|m| m.as_ref().is_some_and(Mode::typed)));
    let asks = Memo::new(move |_| Some(mode.get()?.asks()));
    let asks = move || asks.get().unwrap_or_default();
    let field = move || match typed.get() {
        true => view! {
            <textarea
                id="prompt"
                rows="1"
                class:sending=move || app.sending.get()
                aria-busy=move || app.sending.get().to_string()
                spellcheck="false"
                autocomplete="off"
                aria-label=asks
                placeholder=asks
                prop:value=move || app.text.get()
                on:input=move |e| app.typed(event_target_value(&e))
            ></textarea>
        }
        .into_any(),
        // What would be written says it too.
        false if mode.with(|m| m.as_ref().is_some_and(Mode::writes)) => ().into_any(),
        false => view! { <span class="words idle">{asks}</span> }.into_any(),
    };
    let left = move || {
        let n = app.text.with(|t| t.trim().chars().count());
        let left = mode.with(|m| m.as_ref()?.room())? as i64 - n as i64;
        (left <= NEAR).then(|| {
            view! { <span class="left" class:bad=left < 0 title="characters left">{left}</span> }
        })
    };
    let nothing = move || {
        let searched = |q: &str| app.found.with(|(asked, _)| asked == q);
        let none = match mode.get()? {
            Mode::Filter => app.no_match().then_some("no match"),
            Mode::Assign(_) => app.text.with(|t| {
                (searched(t) && !t.trim().is_empty() && app.choices().is_empty())
                    .then_some("nobody by that name")
            }),
            _ => None,
        };
        none.map(|t| view! { <span class="words idle">{t}</span> })
    };
    let refused = move || {
        let s = app.said.get().filter(|s| s.bad && !app.sending.get())?;
        Some(view! { <span class="said bad">{note(&s.note)}</span> })
    };
    // What Enter would write, once another value is highlighted.
    let writes = move || {
        let m = mode.get().filter(Mode::writes)?;
        let all = app.choices();
        let to = all.get(app.hot_of(&all)).filter(|c| !c.now)?;
        let r = app.row_of(m.item()?)?;
        if let Pick::Mark(prs, on) | Pick::Draft(prs, on) = &to.pick {
            let (mut names, mut writes) = (vec![], vec![]);
            for p in (r.prs.iter()).filter(|p| prs.contains(&p.pr.id().key())) {
                names.push(p.pr.id().short());
                let w = match (&to.pick, on) {
                    (Pick::Draft(..), _) => Write::Draft(*on),
                    (_, true) => p.mark.clone()?,
                    (_, false) => p.mark.as_ref()?.reverse()?,
                };
                // Repos can say the same in different ways.
                if !writes.contains(&w) {
                    writes.push(w);
                }
            }
            let writes: Vec<_> = (writes.iter())
                .map(|w| {
                    let name = match w {
                        Write::Label(l) => l.name.clone(),
                        w => w.text(),
                    };
                    view! { {ic(icons::on_pr(w), &name)} <span>{name.clone()}</span> }
                })
                .collect();
            let what = match names.len() {
                1 => names[0].clone(),
                n => n.to_string(),
            };
            return Some(
                view! {
                    <span class="writes" title=names.join("\n")>
                        {writes} <b>{what}</b>
                        <kbd>"⏎"</kbd> {ic(icons::PR, "to GitHub")}
                    </span>
                }
                .into_any(),
            );
        }
        let (field, from) = match m {
            Mode::Status(_) => ("status", r.phase.map(Phase::name)),
            Mode::Priority(_) => ("priority", r.priority.map(Priority::name)),
            _ => ("assignee", r.assignee.as_ref().map(|p| p.name.as_str())),
        };
        let value = |t: &str| {
            view! { {icons::value(field, t).map(|i| ic(i, t))} <span>{t.to_string()}</span> }
        };
        Some(
            view! {
                <span class="writes">
                    {from.map(value)} <span class="to">"→"</span> {value(&to.text)}
                    <kbd>"⏎"</kbd> {ic(icons::JIRA, "to Jira")}
                </span>
            }
            .into_any(),
        )
    };
    view! { {about} {field} {writes} {nothing} {left} {refused} }
}

/// What a prompt offers, by key.
#[component]
fn Choices() -> impl IntoView {
    let app = use_app();
    let all = Memo::new(move |_| app.choices());
    let hot = Memo::new(move |_| all.with(|all| app.hot_of(all)));
    let command = move || app.mode.with(|m| *m == Some(Mode::Command));
    let by_line = move || {
        app.mode.with(|m| {
            matches!(
                m,
                Some(Mode::Prs(_) | Mode::Mark(_) | Mode::Draft(_) | Mode::Checks(_))
            )
        })
    };
    let list = move || {
        (all.get().into_iter().enumerate())
            .map(|(i, c)| {
                let pick = c.pick.clone();
                let count = matches!(c.pick, Pick::Board(_));
                let title = c.text.clone();
                let note = (!c.note.is_empty()).then(|| {
                    let class = if count { "count some" } else { "note" };
                    view! { <span class=class>{c.note.clone()}</span> }
                });
                view! {
                    <button
                        class="choice"
                        class:hot=move || hot.get() == i
                        class:now=c.now
                        class:off=!c.on
                        role="option"
                        aria-selected=move || (hot.get() == i).to_string()
                        tabindex="-1"
                        title=title
                        on:click=move |_| app.choose(pick.clone())
                    >
                        {(!c.key.is_empty()).then(|| view! { <kbd>{c.key.clone()}</kbd> })}
                        {c.icon.map(|i| ic(i, &c.text))}
                        <span class="what">{c.text.clone()}</span>
                        {note}
                    </button>
                }
            })
            .collect::<Vec<_>>()
    };
    view! {
        <div class="choices" class:columns=command class:lines=by_line class:empty=move || all.with(Vec::is_empty) role="listbox" aria-label="Choices">
            {list}
        </div>
    }
}

/// The keyboard as it lies, with what each key does here; what doesn't apply is dim. Below it,
/// what the marks in the list say.
#[component]
fn Map() -> impl IntoView {
    let app = use_app();
    let reviewing = Memo::new(move |_| app.pr().is_some());
    move || match reviewing.get() {
        true => view! { <ReviewMap /> }.into_any(),
        false => view! { <ListMap /> }.into_any(),
    }
}

#[component]
fn ReviewMap() -> impl IntoView {
    let app = use_app();
    let cap = move |key: &'static str| {
        let k = review::find(key)?;
        Some(view! {
            <button class="cap" tabindex="-1" title=k.words on:click=move |_| app.review_do(k.act)>
                <kbd>{keys::shown(key)}</kbd>
                <span>{k.name}</span>
            </button>
        })
    };
    view! { <div id="map">{caps(&review::BOARD, cap)}</div> }
}

/// A keyboard's rows, each cap drawn by `cap`.
fn caps<V: IntoView + 'static>(
    board: &[&[(&'static str, &'static str)]],
    cap: impl Fn(&'static str) -> V,
) -> Vec<AnyView> {
    let row = |row: &&[(&'static str, &'static str)]| {
        let caps: Vec<_> = (row.iter())
            .map(|(plain, shifted)| {
                view! { <span class="caps" class:hole=plain.is_empty() && shifted.is_empty()>{cap(plain)} {cap(shifted)}</span> }
            })
            .collect();
        view! { <div class="keys">{caps}</div> }.into_any()
    };
    board.iter().map(row).collect::<Vec<_>>()
}

#[component]
fn ListMap() -> impl IntoView {
    let app = use_app();
    let cap = move |key: &'static str| {
        let k = keys::find(key)?;
        let on = Memo::new(move |_| app.applies(k.applies));
        let digits = k.act == Act::Choose;
        let shown = if digits { "1–9" } else { keys::shown(key) };
        let hot = move || on.get() && k.act == Act::Choose;
        Some(view! {
            <button
                class="cap"
                class:off=move || !on.get()
                class:hot=hot
                tabindex="-1"
                title=k.words
                // Which digit is a question of its own.
                on:click=move |_| if !digits { app.run(k.act, key) }
            >
                <kbd>{shown}</kbd>
                <span>{k.name}</span>
            </button>
        })
    };
    let rows = caps(&BOARD, cap);
    let legend: Vec<_> = (marks::legend().into_iter())
        .map(|(s, words)| {
            view! {
                <span>
                    <svg class="marks" width="20" height="26" aria-hidden="true" inner_html=s></svg>
                    {words}
                </span>
            }
        })
        .collect();
    let signs = [
        Is::Question,
        Is::Untold,
        Is::Differs,
        Is::Moved,
        Is::Pushed,
        Is::Refused,
        Is::Recurred,
        Is::Waiting,
        Is::Due,
    ];
    let signs = signs.map(|is| {
        view! { <span class=weight(is)>{ic(icons::fact(is), is.words())} {is.words()}</span> }
    });
    let new = view! { <span><span class="new"></span> "changed since you looked"</span> };
    view! {
        <div id="map">
            {rows} <div class="legend">{legend}</div> <div class="legend">{signs.into_iter().collect::<Vec<_>>()} {new}</div>
        </div>
    }
}
