//! The command line, and what grows out of it: the open question, a prompt's choices, the
//! keyboard map.

use brd_model::*;
use leptos::prelude::*;

use crate::app::{App, Place, use_app};
use crate::icons::{self, ic};
use crate::keys::{self, Act, BOARD, tip};
use crate::list::{cell, ring};
use crate::mode::{Mode, Pick};
use crate::{marks, moves, time};

#[component]
pub fn Foot() -> impl IntoView {
    let app = use_app();
    let asking = Memo::new(move |_| {
        // A reply keeps its own question in sight, whatever is asked meanwhile.
        let (r, ask) = match app.mode.get() {
            None => {
                let r = app.row()?;
                let ask = moves::open_ask(&r)?.clone();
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
                {move || app.said.get().map(|s| s.words)}
            </div>
            {move || app.map.get().then(|| view! { <Map /> })}
            {move || asking.get().map(|(id, a, c)| question(app, id, &a, c.as_ref()))}
            {move || choosing.get().then(|| view! { <Choices /> })}
            <div id="line">{line} <State /></div>
        </footer>
    }
}

/// An agent's question with its options by number, the default under Space.
fn question(app: App, id: i64, a: &Ask, c: Option<&Claim>) -> impl IntoView + use<> {
    let ask = a.id;
    let at = a.at.clone();
    let over = a.answer.is_some();
    let options: Vec<_> = (a.options.iter().enumerate())
        .map(|(i, o)| {
            let default = a.default.as_ref() == Some(o) && !over;
            let text = o.clone();
            let answer = move |_| app.answer(id, ask, text.clone());
            let title = if default {
                format!("{}, or space: what the agent goes on with", i + 1)
            } else {
                format!("answer with {}", i + 1)
            };
            view! {
                <button class="option" class:default=default disabled=over tabindex="-1" title=title on:click=answer>
                    <kbd>{i + 1}</kbd>
                    <span>{o.clone()}</span>
                    {default.then(|| ic(icons::SPACE, "space"))}
                </button>
            }
        })
        .collect();
    let reply = move |_| app.ask(Mode::Reply(id, ask));
    let answered = a
        .answer
        .clone()
        .map(|t| view! { <b>{format!("answered “{t}”")}</b> });
    view! {
        <div class="ask">
            <span class="turn mine">{ic(icons::ANSWER, "a question for you")}</span>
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

/// What Space will do here, and what was done last.
#[component]
fn Says() -> impl IntoView {
    let app = use_app();
    let row = Memo::new(move |_| app.row());
    let next = move || {
        let r = row.get();
        let mine = r.as_ref().filter(|r| moves::mine(r));
        let yours = mine.and_then(|r| r.next.iter().find(|n| n.turn == Turn::You));
        let said = (r.as_ref())
            .and_then(|r| Some(moves::of(r, yours.or(r.next.first())?)))
            .map(|m| {
                view! {
                    <span class="words" class:idle=yours.is_none() title=m.words.clone()>
                        {m.words.clone()}
                    </span>
                    {m.error.map(|e| view! { <span class="words bad" title=e.clone()>{e.clone()}</span> })}
                }
            });
        let space = match (&r, yours) {
            (Some(r), Some(n)) => {
                let does = moves::of(r, n).words;
                // The default answer is filled above, and one such mark is enough.
                let default = moves::open_ask(r).is_some_and(|a| a.default.is_some());
                let class = if default { "turn" } else { cell(n) };
                view! {
                    <button class=class tabindex="-1" title=format!("{does} (space)") aria-label=does on:click=move |_| app.run(Act::Move, " ")>
                        {ic(icons::SPACE, "space")}
                    </button>
                }
                .into_any()
            }
            _ => view! { <span class="turn"></span> }.into_any(),
        };
        let none = app.no_match().then(|| {
            view! { <span class="words idle">"no match · esc clears"</span> }
        });
        view! { {space} {said} {none} }
    };
    // Nothing left here: where something is.
    let elsewhere = move || {
        let b = app
            .next_board()
            .filter(|_| !app.some_yours() && !app.no_match())?;
        let to = app.follow(Place {
            slug: b.board.slug.clone(),
            item: None,
        });
        Some(view! {
            <a class="offer" href=format!("/b/{}", b.board.slug) tabindex="-1" title=tip(Act::Boards) on:click=to>
                <kbd>"b"</kbd> {b.board.name.clone()} <span class="count some">{b.pressing}</span>
            </a>
        })
    };
    let said = move || {
        app.said.get().map(|s| {
            let undo = s.undo.then(|| {
                view! {
                    <button tabindex="-1" title=tip(Act::Undo) on:click=move |_| app.run(Act::Undo, "z")>
                        <kbd>"z"</kbd>
                        " undo"
                    </button>
                }
            });
            view! {
                <span class="said" class:bad=s.bad>
                    <span class="words" title=s.words.clone()>{s.words.clone()}</span>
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
        false => view! { {next} {elsewhere} {said} }.into_any(),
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
                format!("{} read {at}", s.source)
            })
            .collect();
        title.push(tip(Act::Sync));
        let failed: Vec<_> = (sources.iter())
            .filter_map(|s| {
                let why = format!("{}: {}", s.source, s.error.as_ref()?);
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
                let title = format!(
                    "{}: {} held up by you, {} more yours, {} with agents, {} with others, {} queued",
                    b.board.name,
                    b.pressing,
                    b.you - b.pressing,
                    b.agents,
                    b.others,
                    b.queue
                );
                let rest = b.you - b.pressing;
                let class = if slug == here { "board here" } else { "board" };
                let place = Place { slug, item: None };
                view! {
                    <a class=class href=place.path() tabindex="-1" title=title on:click=app.follow(place)>
                        <span class="name">{b.board.name.clone()}</span>
                        {(b.pressing > 0).then(|| view! { <span class="count some">{b.pressing}</span> })}
                        {(rest > 0).then(|| view! { <span class="count">{rest}</span> })}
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
        let so_far = match &m {
            Mode::New(s) => {
                let said: Vec<String> = s.others().cloned().collect();
                Some(said.join(" · ")).filter(|s| !s.is_empty())
            }
            Mode::Edit(_, _, s) if s.at() > 0 => s.others().next().cloned(),
            Mode::Went(_, o) => Some(o.name().into()),
            Mode::Ticket(_) => row.as_ref().map(|r| {
                let project = app
                    .view
                    .with(|v| v.as_ref()?.board.sources.jira.clone()?.project);
                let epic = r.parent.as_ref().map(|p| format!("{} {}", p.key, p.title));
                let parts = [project, Some(r.title.clone()), epic];
                parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
            }),
            _ => None,
        };
        // The cursor can be elsewhere by now.
        let away = m.item().is_some_and(|id| app.at() != Some(id));
        let on = row.map(|r| (r.name(), r.title.clone()));
        Some(view! {
            <span class="turn">{ic(m.icon(), m.asks())}</span>
            {on.map(|(k, t)| view! { <span class="key" class:away=away title=t>{k}</span> })}
            {so_far.map(|t| view! { <span class="so-far" class:shown=matches!(m, Mode::Ticket(_)) title=t.clone()>{t.clone()}</span> })}
        })
    };
    let typed = Memo::new(move |_| mode.with(|m| m.as_ref().is_some_and(Mode::typed)));
    let asks = Memo::new(move |_| {
        let m = mode.get()?;
        let has = matches!(m, Mode::Ticket(_)).then(|| {
            let r = app.row_of(m.item()?)?;
            let l = r.links.iter().find(|l| l.kind == "jira")?;
            Some(format!(
                "⏎ creates another ticket: it has {} already",
                l.short_text()
            ))
        });
        has.flatten().or_else(|| Some(m.asks()))
    });
    let asks = move || asks.get().unwrap_or_default();
    let field = move || match typed.get() {
        true => view! {
            <textarea
                id="prompt"
                rows="1"
                spellcheck="false"
                autocomplete="off"
                aria-label=asks
                placeholder=asks
                prop:value=move || app.text.get()
                on:input=move |e| app.typed(event_target_value(&e))
            ></textarea>
        }
        .into_any(),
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
            Mode::Filter => app.no_match().then_some("no match · esc clears"),
            Mode::Assign(_) => app.text.with(|t| {
                (searched(t) && !t.trim().is_empty() && app.choices().is_empty())
                    .then_some("nobody by that name")
            }),
            _ => None,
        };
        none.map(|t| view! { <span class="words idle">{t}</span> })
    };
    let refused = move || {
        let s = app.said.get().filter(|s| s.bad)?;
        Some(view! { <span class="said bad" title=s.words.clone()>{s.words.clone()}</span> })
    };
    view! { {about} {field} {nothing} {left} {refused} }
}

/// What a prompt offers, by key.
#[component]
fn Choices() -> impl IntoView {
    let app = use_app();
    let all = Memo::new(move |_| app.choices());
    let hot = Memo::new(move |_| all.with(|all| app.hot_of(all)));
    let command = move || app.mode.with(|m| *m == Some(Mode::Command));
    let by_line = move || app.mode.with(|m| matches!(m, Some(Mode::Prs(_))));
    let list = move || {
        (all.get().into_iter().enumerate())
            .map(|(i, c)| {
                let pick = c.pick.clone();
                let count = matches!(c.pick, Pick::Board(_));
                let title = match c.now {
                    true => format!("{}, as it is now", c.text),
                    false => c.text.clone(),
                };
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
    let cap = move |key: &'static str| {
        let k = keys::find(key)?;
        let on = Memo::new(move |_| app.applies(k.applies));
        let digits = k.act == Act::Choose;
        let shown = if digits { "1–9" } else { keys::shown(key) };
        let hot = move || on.get() && matches!(k.act, Act::Move | Act::Choose);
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
    let rows: Vec<_> = (BOARD.iter())
        .map(|row| {
            let caps: Vec<_> = (row.iter())
                .map(|(plain, shifted)| {
                    view! { <span class="caps" class:hole=plain.is_empty() && shifted.is_empty()>{cap(plain)} {cap(shifted)}</span> }
                })
                .collect();
            view! { <div class="keys">{caps}</div> }
        })
        .collect();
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
    view! { <div id="map">{rows} <div class="legend">{legend}</div></div> }
}
