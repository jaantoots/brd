//! The command line, and what grows out of it: the open question, a prompt's choices, the
//! keyboard map.

use brd_model::*;
use leptos::prelude::*;

use crate::app::{App, Place, use_app};
use crate::icons::{self, ic};
use crate::keys::{self, Act, BOARD, tip};
use crate::list::{cell, ring};
use crate::mode::{Mode, Pick};
use crate::{moves, time};

#[component]
pub fn Foot() -> impl IntoView {
    let app = use_app();
    let asking = Memo::new(move |_| {
        // A reply keeps its question in sight.
        let r = match app.mode.get() {
            None => app.row(),
            Some(Mode::Reply(id)) => app.row_of(id),
            _ => None,
        }?;
        Some((r.id, moves::open_ask(&r)?.clone(), r.claim.clone()))
    });
    let choosing = Memo::new(move |_| app.mode.with(Option::is_some));
    let line = move || match choosing.get() {
        true => view! { <Prompt /> }.into_any(),
        false => view! { <Says /> }.into_any(),
    };
    view! {
        <footer>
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
    let options: Vec<_> = (a.options.iter().enumerate())
        .map(|(i, o)| {
            let default = a.default.as_ref() == Some(o);
            let text = o.clone();
            let answer = move |_| app.answer(id, ask, text.clone());
            let title = if default {
                format!("{}, or space: what the agent goes on with", i + 1)
            } else {
                format!("answer with {}", i + 1)
            };
            view! {
                <button class="option" class:default=default tabindex="-1" title=title on:click=answer>
                    <kbd>{i + 1}</kbd>
                    <span>{o.clone()}</span>
                    {default.then(|| ic(icons::SPACE, "space"))}
                </button>
            }
        })
        .collect();
    let reply = move |_| app.ask(Mode::Reply(id));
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
                    {options}
                    <button class="option" tabindex="-1" title=tip(Act::Reply) on:click=reply>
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
        let space = match yours {
            Some(n) => view! {
                <button class=cell(n) tabindex="-1" title=tip(Act::Move) on:click=move |_| app.run(Act::Move, " ")>
                    {ic(icons::SPACE, "space")}
                </button>
            }
            .into_any(),
            None => view! { <span class="turn"></span> }.into_any(),
        };
        view! { {space} {said} }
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
                <span class="said" class:bad=s.bad role="status">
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
        false => view! { {next} {said} }.into_any(),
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
        let f = app.filter.get();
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
                    "{}: {} yours, {} with agents, {} with others, {} queued",
                    b.board.name, b.you, b.agents, b.others, b.queue
                );
                let class = if slug == here { "board here" } else { "board" };
                let place = Place { slug, item: None };
                view! {
                    <a class=class href=place.path() tabindex="-1" title=title on:click=app.follow(place)>
                        <span class="name">{b.board.name.clone()}</span>
                        <span class="count" class:some=b.you != 0>{b.you}</span>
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

/// Where a prompt is typed.
#[component]
fn Prompt() -> impl IntoView {
    let app = use_app();
    let mode = Memo::new(move |_| app.mode.get());
    let about = move || {
        let m = mode.get()?;
        let on = m.item().and_then(|id| app.row_of(id)).map(|r| r.name());
        let so_far = match &m {
            Mode::NewMore(n) => {
                let parts = std::iter::once(&n.title).chain(&n.brief).chain(&n.links);
                Some(parts.cloned().collect::<Vec<_>>().join(" · "))
            }
            Mode::Went(_, o) => Some(o.name().into()),
            _ => None,
        };
        Some(view! {
            <span class="turn">{ic(m.icon(), m.asks())}</span>
            {on.map(|k| view! { <span class="key">{k}</span> })}
            {so_far.map(|t| view! { <span class="so-far" title=t.clone()>{t.clone()}</span> })}
        })
    };
    let typed = Memo::new(move |_| mode.with(|m| m.as_ref().is_some_and(Mode::typed)));
    let asks = Memo::new(move |_| mode.with(|m| m.as_ref().map(Mode::asks).unwrap_or_default()));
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
        let limited = matches!(mode.get(), Some(Mode::NewMore(_) | Mode::Reply(_)));
        (limited && n > BRIEF_MAX / 2).then(|| {
            view! { <span class="left" class:bad={n > BRIEF_MAX}>{BRIEF_MAX as i64 - n as i64}</span> }
        })
    };
    let refused = move || {
        let s = app.said.get().filter(|s| s.bad)?;
        Some(view! { <span class="said bad" role="alert">{s.words}</span> })
    };
    view! { {about} {field} {left} {refused} }
}

/// What a prompt offers, by key.
#[component]
fn Choices() -> impl IntoView {
    let app = use_app();
    let all = Memo::new(move |_| app.choices());
    let command = move || app.mode.with(|m| *m == Some(Mode::Command));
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
                        class:hot=move || app.hot.get() == i
                        class:now=c.now
                        class:off=!c.on
                        role="option"
                        aria-selected=move || (app.hot.get() == i).to_string()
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
        <div class="choices" class:columns=command class:empty=move || all.with(Vec::is_empty) role="listbox" aria-label="Choices">
            {list}
        </div>
    }
}

/// The keyboard as it lies, with what each key does here; what doesn't apply is dim.
#[component]
fn Map() -> impl IntoView {
    let app = use_app();
    let cap = move |key: &'static str| {
        let Some(k) = keys::find(key) else {
            return view! { <span class="cap free"><kbd>{key}</kbd></span> }.into_any();
        };
        // Only as many digits as there are answers.
        let answers = move |n: usize| {
            app.row()
                .is_some_and(|r| moves::open_ask(&r).is_some_and(|a| n <= a.options.len()))
        };
        let on = Memo::new(move |_| {
            app.applies(k.applies) && (k.act != Act::Choose || key.parse().is_ok_and(answers))
        });
        let hot = move || on.get() && matches!(k.act, Act::Move | Act::Choose);
        view! {
            <button
                class="cap"
                class:off=move || !on.get()
                class:hot=hot
                tabindex="-1"
                title=k.words
                on:click=move |_| app.run(k.act, key)
            >
                <kbd>{keys::shown(key)}</kbd>
                <span>{k.name}</span>
            </button>
        }
        .into_any()
    };
    let rows: Vec<_> = (BOARD.iter())
        .map(|row| {
            let caps: Vec<_> = (row.iter())
                .map(|(plain, shifted)| {
                    let bare = keys::find(plain).is_none() && keys::find(shifted).is_some();
                    let plain = (!bare).then(|| cap(plain));
                    let shifted = (!shifted.is_empty()).then(|| cap(shifted));
                    view! { <span class="caps">{plain} {shifted}</span> }
                })
                .collect();
            view! { <div class="keys">{caps}</div> }
        })
        .collect();
    view! { <div id="map">{rows}</div> }
}
