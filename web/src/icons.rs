//! Icons on a 16-unit grid: 1.5 stroke, butt caps, mitred joins.

use brd_model::{Write, *};
use leptos::prelude::*;

use crate::marks::esc;

/// The drawing inside the `<svg>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Icon(&'static str);

/// `title` is what it says on hover and to a screen reader.
pub fn ic(icon: Icon, title: impl AsRef<str>) -> AnyView {
    let t = esc(title.as_ref());
    view! {
        <svg
            class="i"
            viewBox="0 0 16 16"
            role="img"
            aria-label=title.as_ref().to_string()
            inner_html=format!("<title>{t}</title>{}", icon.0)
        ></svg>
    }
    .into_any()
}

macro_rules! icons {
    ($($name:ident $d:literal)*) => { $(pub const $name: Icon = Icon($d);)* };
}

icons! {
    ANSWER r#"<path d="M2 2.75h12v8.5H7.5L4 14v-2.75H2zM6.3 5.9c0-1.1.7-1.7 1.7-1.7s1.7.6 1.7 1.5c0 1.100-1.7 1.200-1.7 2.300"/><path class="f" d="M7.250 8.700h1.500v1.400h-1.500z"/>"#
    RETRY r#"<path d="M13.300 8a5.300 5.300 0 1 1-1.700-3.900M13.400 1.700v3h-3M8 5.200v3.300"/><path class="f" d="M7.250 9.400h1.500v1.500h-1.500z"/>"#
    RECURRED r#"<path d="M2.700 7a5.400 5.400 0 0 1 9.700-2.200M13.300 9a5.400 5.400 0 0 1-9.700 2.200M12.700 1.800v3.200H9.500M3.300 14.200V11h3.200"/><circle class="f" cx="8" cy="8" r="1.500"/>"#
    MERGE r#"<circle cx="4" cy="3.300" r="1.600"/><circle cx="4" cy="12.700" r="1.600"/><circle cx="12" cy="8.700" r="1.600"/><path d="M4 4.900v6.200M4 5c.3 2.600 2.600 3.700 6.400 3.700"/>"#
    FIX_CI r#"<circle cx="8" cy="8" r="6"/><path d="M5.600 5.600l4.800 4.800M10.400 5.600l-4.800 4.800"/>"#
    ADDRESS r#"<path d="M2 2.750h12v8.500H7.500L4 14v-2.750H2zM5 5.700h6M5 8.300h4"/>"#
    REVIEW_PR r#"<path d="M1.300 8S3.800 3.700 8 3.700c1.500 0 2.800.5 3.800 1.200M14.700 8S12.200 12.300 8 12.300 1.300 8 1.300 8M8 9.800a1.800 1.800 0 1 0 0-3.600 1.800 1.800 0 0 0 0 3.600M12.500 1.500v5M10 4h5"/>"#
    FINISH r#"<path d="M3 13l.7-3 7.600-7.600 2.300 2.300L6 12.300zM9.700 4l2.300 2.300"/>"#
    CLOSE_OUT r#"<path d="M13.500 7.500v6h-11v-11h7.500M5.200 7.500l2.600 2.700L14 3"/>"#
    SYNC r#"<path d="M2.500 5.750h11M2.500 10.250h11M10.500 2l-5 12"/>"#
    CHASE r#"<circle cx="8" cy="8.800" r="5.200"/><path d="M8 5.800v3l2.200 1.500M6 1.500h4"/>"#
    START r#"<path d="M4.500 2.700v10.600L13 8z"/>"#
    WORKING r#"<path d="M3 4l4 4-4 4M8.500 12.500h5"/>"#
    REVIEW r#"<circle cx="6" cy="5" r="2.500"/><path d="M1.500 13.500c0-3 1.700-4.500 4.500-4.500.900 0 1.700.200 2.300.500"/><path class="f" d="M8.700 11.700h1.600v1.600H8.700zM11.200 11.700h1.600v1.600h-1.600zM13.700 11.700h1.600v1.600h-1.600z"/>"#
    STACKED r#"<path d="M8 2l6 3-6 3-6-3zM2 8l6 3 6-3M2 11l6 3 6-3"/>"#
    WAIT r#"<path d="M4 2h8M4 14h8M5 2c0 4 6 4.500 6 6s-6 2-6 6M11 2c0 4-6 4.500-6 6s6 2 6 6"/>"#
    PERSON r#"<circle cx="8" cy="5" r="2.700"/><path d="M2.700 14c0-3.300 2-4.800 5.300-4.800s5.300 1.500 5.300 4.800"/>"#
    CLOSED r#"<path d="M3 8.500l3.300 3.300L13 4.500"/>"#
    TODO r#"<circle cx="8" cy="8" r="5.300"/>"#
    PROGRESS r#"<circle cx="8" cy="8" r="5.300"/><path class="f" d="M8 4.700a3.300 3.300 0 0 1 0 6.600z"/>"#
    IN_REVIEW r#"<circle cx="8" cy="8" r="5.300"/><path class="f" d="M8 4.700a3.300 3.300 0 1 1-3.300 3.300H8z"/>"#
    DONE r#"<path class="f" fill-rule="evenodd" d="M8 2a6 6 0 1 0 0 12A6 6 0 0 0 8 2zM7.100 11.100L4.300 8.300l1.100-1.100 1.700 1.700 3.500-3.900 1.100 1z"/>"#
    WONT r#"<circle cx="8" cy="8" r="5.300"/><path d="M4.300 11.700l7.400-7.400"/>"#
    HIGHEST r#"<path d="M3.500 8L8 3.700 12.500 8M3.500 12.500L8 8.200l4.500 4.300"/>"#
    HIGH r#"<path d="M3.500 10.300L8 6l4.500 4.300"/>"#
    MEDIUM r#"<path d="M4 8h8"/>"#
    LOW r#"<path d="M3.500 5.700L8 10l4.500-4.300"/>"#
    LOWEST r#"<path d="M3.500 3.500L8 7.800l4.500-4.300M3.500 8L8 12.300 12.500 8"/>"#
    EPIC r#"<path d="M9 1.800L3.500 9h4L7 14.200 12.500 7h-4z"/>"#
    STORY r#"<path d="M4 2h8v12l-4-3-4 3z"/>"#
    TASK r#"<path d="M3 3h10v10H3z"/>"#
    BUG r#"<circle cx="8" cy="8.500" r="3.800"/><path d="M8 4.700V1.700M4.500 7L1.800 5.500M11.500 7l2.700-1.500M4.500 10.500L1.800 12M11.500 10.500l2.700 1.500"/>"#
    IDEA r#"<circle cx="8" cy="6.300" r="4"/><path d="M6.300 10.500v3h3.400v-3"/>"#
    LOCAL r#"<path d="M2.500 2.500h11v11h-11zM2.500 6h11"/>"#
    PR r#"<circle cx="4" cy="3.300" r="1.600"/><circle cx="4" cy="12.700" r="1.600"/><circle cx="12" cy="12.700" r="1.600"/><path d="M4 4.900v6.200M12 11.100V4H8.500M10.500 1.800L8.300 4l2.200 2.200"/>"#
    HANDED r#"<path d="M2 8h11M9 4l4 4-4 4"/>"#
    NOTHING r#"<path d="M3.500 8h9"/>"#
    JIRA r#"<path d="M8 1.700L14.300 8 8 14.300 1.700 8zM8 5.500L10.500 8 8 10.500 5.500 8z"/>"#
    SENTRY r#"<path d="M2 13.500L8 2.500l6 11h-3.500M5 8.200c2 1 3.200 2.800 3.300 5.300"/>"#
    SLACK r#"<path d="M6 2v12M10 2v12M2 6h12M2 10h12"/>"#
    DOC r#"<path d="M3.500 1.750h6L12.500 5v9.250h-9zM9 2v3.500h3.500"/>"#
    TEXT r#"<path d="M2.500 4h11M2.500 8h11M2.500 12h7"/>"#
    OUT r#"<path d="M6 3H3v10h10v-3M8.500 2.500h5v5M13.500 2.500L7 9"/>"#
    PASS r#"<path d="M3.500 8.500l3 3L12.500 5"/>"#
    FAIL r#"<path d="M4 4l8 8M12 4l-8 8"/>"#
    RUNNING r#"<circle cx="8" cy="8" r="4.500" stroke-dasharray="2.400 2.310"/>"#
    APPROVED r#"<circle cx="8" cy="8" r="6"/><path d="M5.200 8.200l2 2 3.600-4.200"/>"#
    CHANGES r#"<circle cx="8" cy="8" r="6"/><path d="M8 4.700v4"/><path class="f" d="M7.250 10h1.500v1.500h-1.500z"/>"#
    THREAD r#"<path d="M2.500 3.250h11v7.500H7.500L5 13v-2.250H2.500z"/>"#
    CONFLICT r#"<path d="M8 2.200L14.500 13.500h-13zM8 6.500v3.500"/><path class="f" d="M7.250 11h1.500v1.300h-1.500z"/>"#
    SEEN r#"<path d="M2.500 13.500h11M5 11V4M9 11V7M13 11V2.500"/>"#
    UP r#"<path d="M8 13.500V3M4 7l4-4 4 4"/>"#
    COMMIT r#"<circle cx="8" cy="8" r="3"/><path d="M1.500 8H5M11 8h3.500"/>"#
    REFRESH r#"<path d="M13.300 8a5.300 5.300 0 1 1-1.700-3.900M13.400 1.700v3h-3"/>"#
    UNDO r#"<path d="M3 6.500h6.500a3.600 3.600 0 0 1 0 7.200H6M6 3L2.700 6.500 6 10"/>"#
    FIND r#"<circle cx="6.800" cy="6.800" r="4.300"/><path d="M10 10l4 4"/>"#
    HELP r#"<path d="M1.500 4h13v8.500h-13zM4 7h1.300M7.300 7h1.400M10.700 7H12M4.500 10h7"/>"#
    COPY r#"<path d="M5.500 5.500h8v8h-8zM10.500 5.500v-3h-8v8h3"/>"#
    PLUS r#"<path d="M8 3v10M3 8h10"/>"#
    BOARD r#"<path d="M2.500 3.500h11M2.500 8h11M2.500 12.500h11"/>"#
    RIGHT r#"<path d="M5.700 3.500L10 8l-4.300 4.500"/>"#
    DOWN r#"<path d="M3.500 5.700L8 10l4.500-4.300"/>"#
    OFFLINE r#"<path d="M1.500 6.300C5 3 11 3 14.500 6.300M4 9.200c2.300-2 5.700-2 8 0M2.500 14l11-12"/><path class="f" d="M7.200 11.500h1.600v1.600H7.200z"/>"#
    EYE r#"<path d="M1.300 8S3.800 3.700 8 3.700 14.700 8 14.700 8 12.200 12.300 8 12.300 1.300 8 1.300 8"/><circle cx="8" cy="8" r="1.800"/>"#
    CODE r#"<path d="M5.300 4L1.500 8l3.800 4M10.700 4l3.800 4-3.800 4M9.200 2.500l-2.400 11"/>"#
    HIDDEN r#"<path d="M1.300 8S3.800 3.700 8 3.700 14.700 8 14.700 8 12.200 12.300 8 12.300 1.300 8 1.300 8M3 13.500l10-11"/>"#
    JUDGE r#"<path d="M8 1.800v11.900M4.500 13.700h7M2.800 4h10.400M2.800 4L1 8.700h3.600zM13.200 4l-1.800 4.700H15z"/>"#
    CLOCK r#"<circle cx="8" cy="8" r="5.700"/><path d="M8 4.700V8l2.500 1.500"/>"#
}

pub fn fact(is: Is) -> Icon {
    match is {
        Is::Question => ANSWER,
        Is::Untold => WORKING,
        Is::Refused => RETRY,
        Is::Recurred => RECURRED,
        Is::Due => CHASE,
        Is::Waiting => WAIT,
        Is::Differs => SYNC,
        Is::Merged => MERGE,
        Is::CiFailing => FIX_CI,
        Is::Conflict => CONFLICT,
        Is::Changes => CHANGES,
        Is::Threads => ADDRESS,
        Is::Approved => APPROVED,
        Is::Ready => REVIEW,
        Is::Moved => COMMIT,
        Is::Pushed => CODE,
        Is::ReviewAsked => REVIEW_PR,
        Is::Out => PR,
        Is::Draft => FINISH,
        Is::Stacked => STACKED,
    }
}

/// Where an item stands, by its ticket when it has one.
pub fn status(r: &Row) -> Icon {
    match (r.status, r.phase, &r.closed) {
        (Status::Approval, ..) => REVIEW,
        (Status::Closed, None, Some(c)) => outcome(c.outcome),
        (_, Some(p), _) => phase(p),
        (Status::Closed, ..) => CLOSED,
        _ => kind(&r.kind),
    }
}

pub fn group(s: Status) -> Icon {
    match s {
        Status::Approval => REVIEW,
        Status::Progress => PROGRESS,
        Status::Open => LOCAL,
        Status::Todo => TODO,
        Status::Idea => IDEA,
        Status::Hidden => HIDDEN,
        Status::Closed => DONE,
    }
}

pub fn phase(p: Phase) -> Icon {
    match p {
        Phase::Todo => TODO,
        Phase::Progress => PROGRESS,
        Phase::Review => IN_REVIEW,
        Phase::Done => DONE,
        Phase::Wont => WONT,
    }
}

pub fn priority(p: Priority) -> Icon {
    match p {
        Priority::Highest => HIGHEST,
        Priority::High => HIGH,
        Priority::Medium => MEDIUM,
        Priority::Low => LOW,
        Priority::Lowest => LOWEST,
    }
}

pub fn outcome(o: Outcome) -> Icon {
    match o {
        Outcome::Fixed => CLOSED,
        Outcome::Recorded => JIRA,
        Outcome::Answered => THREAD,
        Outcome::HandedOff => HANDED,
        Outcome::NoAction => NOTHING,
        Outcome::WontDo => WONT,
    }
}

pub fn kind(k: &str) -> Icon {
    match k {
        "epic" => EPIC,
        "story" => STORY,
        "bug" => BUG,
        "idea" => IDEA,
        "pr" => PR,
        "local" => LOCAL,
        _ => TASK,
    }
}

pub fn link(kind: &str) -> Icon {
    match kind {
        "jira" => JIRA,
        "github_pr" => PR,
        "sentry" => SENTRY,
        "slack" => SLACK,
        _ => OUT,
    }
}

/// What is written on a PR.
pub fn on_pr(w: &Write) -> Icon {
    match w {
        Write::Draft(true) => FINISH,
        Write::Draft(false) => PR,
        Write::Label(l) if l.on => REVIEW,
        _ => FAIL,
    }
}

/// The value of a ticket field, where it has a sign.
pub fn value(field: &str, text: &str) -> Option<Icon> {
    match field {
        "status" => Phase::parse(text).map(phase),
        "priority" => Priority::parse(text).map(priority),
        _ => None,
    }
}
