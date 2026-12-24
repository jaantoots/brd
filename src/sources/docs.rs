//! Track docs: one markdown file per work item, in a directory per stage. `tracks.toml` beside them
//! says which directories and frontmatter fields, and how tickets and PRs should fit.

use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

use super::Result;
use crate::adf;
use brd_model::rules::{DocRules, Rules};
use brd_model::*;

const RULES: &str = "tracks.toml";

/// What a docs repo holds: how its parts fit together, and the docs.
#[derive(Debug, Clone, Default)]
pub struct Tracks {
    /// `rules` as written.
    pub text: String,
    pub rules: Rules,
    pub docs: Vec<Doc>,
}

pub fn rules(text: &str) -> Result<Rules> {
    let parsed: Rules = toml::from_str(text).map_err(|e| format!("{RULES}: {e}"))?;
    parsed.valid().map_err(|e| format!("{RULES}: {e}"))
}

pub fn read(root: &str) -> Result<Tracks> {
    let dir = Path::new(root);
    let text =
        std::fs::read_to_string(dir.join(RULES)).map_err(|e| format!("{root}/{RULES}: {e}"))?;
    let rules = rules(&text)?;
    let stages = &rules.docs.stages;
    if !stages.iter().any(|s| dir.join(s).is_dir()) {
        return Err(format!("{root} has none of {}/", stages.join("/, ")));
    }
    let host = Host::of(dir, stages);
    let mut out = vec![];
    // The furthest stage first: a doc in two at once counts there.
    for stage in stages.iter().rev() {
        let entries = match std::fs::read_dir(dir.join(stage)) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            // Not the same as empty: that would close its items.
            Err(e) => return Err(format!("{stage}/: {e}")),
        };
        for e in entries.flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            let Some(stem) = file.strip_suffix(".md").filter(|s| *s != "README") else {
                continue;
            };
            let text = match std::fs::read_to_string(e.path()) {
                Ok(t) => t,
                // Moved between listing and reading: the next pass finds it.
                Err(x) if x.kind() == std::io::ErrorKind::NotFound => {
                    return Err(format!("{file} moved while it was read"));
                }
                Err(x) => return Err(format!("{file}: {x}")),
            };
            let path = format!("{stage}/{file}");
            let host = host.as_ref();
            out.push(parse(root, &path, stem, stage, &text, host, &rules.docs));
        }
    }
    out.sort_by(|a: &Doc, b| a.name.cmp(&b.name));
    out.dedup_by(|b, a| a.name == b.name);
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(Tracks {
        text,
        rules,
        docs: out,
    })
}

/// Where the checkout's origin shows its files.
struct Host {
    /// `https://<host>/<owner>/<repo>/blob/`
    blob: String,
    branch: String,
    /// The last commit here that is on the branch there, and the files that differ from it.
    commit: Option<(String, HashSet<String>)>,
}

impl Host {
    fn of(root: &Path, stages: &[String]) -> Option<Self> {
        let git = |args: &[&str]| {
            let out = Command::new("git")
                // This only looks: it must not hold up someone's commit.
                .arg("--no-optional-locks")
                .arg("-C")
                .arg(root)
                .args(args)
                .output()
                .ok()?;
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        };
        let origin = git(&["remote", "get-url", "origin"])?;
        let path = origin
            .strip_prefix("https://")
            .map(|s| s.rsplit('@').next().unwrap_or(s).to_string())
            .or_else(|| origin.strip_prefix("git@").map(|s| s.replacen(':', "/", 1)))?;
        let branch = git(&["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
            .and_then(|b| b.strip_prefix("origin/").map(String::from))
            .unwrap_or_else(|| "master".into());
        let commit = git(&["merge-base", "HEAD", &format!("origin/{branch}")]).and_then(|c| {
            let paths = |args: &[&str]| {
                let there = stages.iter().filter(|s| root.join(s).is_dir());
                let args: Vec<&str> = (args.iter().copied().chain(["--"]))
                    .chain(there.map(String::as_str))
                    .collect();
                git(&args)
            };
            let changed = paths(&["diff", "--name-only", "--no-renames", "-z", &c])?;
            let new = paths(&["ls-files", "--others", "-z"])?;
            let all = changed.split('\0').chain(new.split('\0'));
            Some((c, all.map(String::from).collect()))
        });
        Some(Self {
            blob: format!("https://{}/blob/", path.trim_end_matches(".git")),
            branch,
            commit,
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}/{path}", self.blob, self.branch)
    }

    fn permalink(&self, path: &str) -> Option<String> {
        let (commit, _) = (self.commit.as_ref()).filter(|(_, differ)| !differ.contains(path))?;
        Some(format!("{}{commit}/{path}", self.blob))
    }
}

fn parse(
    root: &str,
    path: &str,
    name: &str,
    stage: &str,
    text: &str,
    host: Option<&Host>,
    fields: &DocRules,
) -> Doc {
    let (front, body) = split_front(text);
    let field = |k: &str| {
        front.lines().find_map(|l| {
            let (key, v) = l.split_once(':')?;
            (key.trim() == k).then(|| v.trim().trim_matches('"').to_string())
        })
    };
    let mut title = None;
    let (mut lede, mut block) = (vec![], String::new());
    let all = paragraphs(body);
    let sections = all.iter().position(|p| p.starts_with("## "));
    let (opening, sections) = all.split_at(sections.unwrap_or(all.len()));
    let mut body = vec![];
    for p in opening {
        let mut p = p.as_str();
        if let Some(t) = p.strip_prefix("# ").filter(|_| title.is_none()) {
            // Text may follow without a blank line.
            let (first, rest) = t.split_once('\n').unwrap_or((t, ""));
            title = Some(first.trim().to_string());
            p = rest;
        }
        if !p.is_empty() {
            let bare = unquote(p);
            let told = bare.starts_with("**Status") || (p.starts_with('>') && !block.is_empty());
            if told {
                block.push_str("\n\n");
                block.push_str(&bare);
            } else {
                body.push(p);
                if !(p.starts_with("### ") || p.starts_with("```")) {
                    lede.push(p);
                }
            }
        }
    }
    body.extend(sections.iter().map(String::as_str));
    let url = host.map(|h| h.url(path));
    let permalink = host.and_then(|h| h.permalink(path));
    let link = |s: String| absolute(&s, url.as_deref());
    let parts = labelled(&block);
    let get = |label: &str| {
        link(
            (parts.iter())
                .filter(|(l, _)| l.eq_ignore_ascii_case(label))
                .map(|(_, t)| t.as_str())
                .collect::<Vec<_>>()
                .join(" "),
        )
    };
    Doc {
        root: root.into(),
        path: path.into(),
        name: name.into(),
        stage: stage.into(),
        title: title.unwrap_or_else(|| name.replace('-', " ")),
        ticket: field(&fields.ticket).filter(|k| is_ticket_key(k)),
        priority: field(&fields.priority).and_then(|p| Priority::parse(&p)),
        lede: link(lede.join("\n\n")),
        status: get("status"),
        next: get("next"),
        // As Jira would give it back, so that the two compare: it splits a link with emphasis inside.
        body: adf::to_markdown(&adf::from_markdown(&fitting(&absolute(
            &body.join("\n\n"),
            permalink.as_deref().or(url.as_deref()),
        )))),
        prs: prs(&block),
        url,
        permalink,
    }
}

/// Jira holds 32,767 characters, which some say it counts in its own format. This leaves room for the
/// link to the doc.
const ROOM: usize = 32_000;

/// The text without the last sections that a ticket has no room for.
fn fitting(text: &str) -> String {
    let fits = |t: &str| adf::from_markdown(t).to_string().chars().count() <= ROOM;
    let (mut end, mut out) = (text.len(), text.to_string());
    while !fits(&out)
        && let Some(at) = text[..end].rfind("\n\n## ")
    {
        end = at;
        out = format!(
            "{}\n\n*The rest is only in the doc, as it is too long for Jira.*",
            &text[..end]
        );
    }
    out
}

fn split_front(text: &str) -> (&str, &str) {
    text.strip_prefix("---\n")
        .and_then(|t| t.split_once("\n---\n"))
        .unwrap_or(("", text))
}

fn paragraphs(body: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur: Vec<&str> = vec![];
    // A quoted blank line separates paragraphs too.
    for l in body.lines().chain([""]) {
        if l.trim().is_empty() || l.trim() == ">" {
            if !cur.is_empty() {
                out.push(cur.join("\n"));
                cur.clear();
            }
        } else {
            cur.push(l);
        }
    }
    out
}

fn unquote(p: &str) -> String {
    (p.lines())
        .map(|l| l.strip_prefix('>').map_or(l, str::trim_start))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `**Label:** text **Other:** text` as pairs. A label ends in a colon or a full stop inside its
/// bold; other bold words belong to the text.
fn labelled(block: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for (i, part) in block.split("**").enumerate() {
        let label = part.trim().strip_suffix([':', '.']);
        match (i % 2 == 1, label) {
            (true, Some(l)) => out.push((l.trim().into(), String::new())),
            (bold, _) => {
                if let Some((_, t)) = out.last_mut() {
                    if bold {
                        t.push_str(&format!("**{part}**"));
                    } else {
                        t.push_str(part);
                    }
                }
            }
        }
    }
    for (_, t) in &mut out {
        *t = t
            .trim()
            .trim_start_matches(':')
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
    }
    out
}

fn prs(text: &str) -> Vec<PrId> {
    let mut out: Vec<PrId> = vec![];
    for part in text.split("github.com/").skip(1) {
        let mut segs = part.split(['/', ')', ' ', '#', '\n', '>', '"']);
        if let (Some(owner), Some(repo), Some("pull"), Some(n)) =
            (segs.next(), segs.next(), segs.next(), segs.next())
            && let Ok(number) = n.trim_end_matches(|c: char| !c.is_ascii_digit()).parse()
        {
            let id = PrId {
                owner: owner.into(),
                repo: repo.into(),
                number,
            };
            if !out.contains(&id) {
                out.push(id);
            }
        }
    }
    out
}

/// Links relative to the doc become links to the host, so they work from a ticket.
fn absolute(text: &str, base: Option<&str>) -> String {
    let Some(base) = base.and_then(|b| url::Url::parse(b).ok()) else {
        return text.into();
    };
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("](") {
        let (before, after) = rest.split_at(at + 2);
        out.push_str(before);
        let end = after.find(')').unwrap_or(after.len());
        let target = &after[..end];
        match (target.contains("://"), base.join(target)) {
            (false, Ok(u)) if !target.is_empty() => out.push_str(u.as_str()),
            _ => out.push_str(target),
        }
        rest = &after[end..];
    }
    out + rest
}

/// Set `key: value` in a doc's frontmatter, adding the block when there is none. Nothing else in
/// the file changes. Without `replace`, a different value already there stands, and is an error.
pub fn set_front(root: &str, path: &str, key: &str, value: &str, replace: bool) -> Result<()> {
    let file = Path::new(root).join(path);
    // One edit at a time across processes. The directory is locked, as the file is replaced.
    let dir = std::fs::File::open(file.parent().unwrap_or(Path::new(root)))
        .and_then(|d| d.lock().map(|()| d))
        .map_err(|e| format!("{path}: {e}"))?;
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{path}: {e}"))?;
    let held = split_front(&text).0.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        (k.trim() == key).then(|| v.trim().to_string())
    });
    if let Some(v) = held.filter(|v| !replace && !v.is_empty() && v != value) {
        return Err(format!("{path} already says {key}: {v}"));
    }
    let new = with_front(&text, key, value);
    if new == text {
        return Ok(());
    }
    let tmp = file.with_extension(format!("md.brd-{}", std::process::id()));
    let done = std::fs::write(&tmp, new).and_then(|()| std::fs::rename(&tmp, &file));
    drop(dir);
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done.map_err(|e| format!("{path}: {e}"))
}

fn with_front(text: &str, key: &str, value: &str) -> String {
    let line = format!("{key}: {value}");
    let (front, body) = split_front(text);
    if front.is_empty() && !text.starts_with("---\n") {
        return format!("---\n{line}\n---\n\n{text}");
    }
    let is_key = |l: &str| l.split_once(':').is_some_and(|(k, _)| k.trim() == key);
    let mut lines: Vec<&str> = front.lines().collect();
    match lines.iter().position(|l| is_key(l)) {
        Some(i) => lines[i] = &line,
        None => lines.insert(0, &line),
    }
    format!("---\n{}\n---\n{body}", lines.join("\n"))
}

#[cfg(test)]
pub mod tests {
    use std::sync::LazyLock;

    use super::*;

    pub const EXAMPLE: &str = include_str!("../../docs/tracks.toml");

    static DOC: LazyLock<Doc> = LazyLock::new(|| {
        parse(
            "/r",
            "feature/drafts.md",
            "drafts",
            "feature",
            "---\njira: PA-1068\npriority: high\n---\n\n# Drafts and small acts\n\n\
             > **Status:** built. In review as admin\n> [#2063](https://github.com/acme/admin/pull/2063), then \
             [#1177](https://github.com/acme/storefront/pull/1177).\n> **Next:** the **rest** of [the order](#how).\n>\n\
             > **Open question:** whether the switch stays.\n\n\
             The [assistant](../docs/assistant.md) has two\nkinds of tool.\n\nSecond.\n\n## Why\n\nOn the [very *fly*](../a.md).\n",
            Some(&Host {
                blob: "https://github.com/acme/spec/blob/".into(),
                branch: "main".into(),
                commit: Some(("c0ffee".into(), HashSet::new())),
            }),
            &rules(EXAMPLE).unwrap().docs,
        )
    });

    #[test]
    fn reads_a_track() {
        let d = &*DOC;
        assert_eq!(d.title, "Drafts and small acts");
        assert_eq!(
            (d.ticket.as_deref(), d.priority),
            (Some("PA-1068"), Some(Priority::High))
        );
        assert_eq!(
            d.lede,
            "The [assistant](https://github.com/acme/spec/blob/main/docs/assistant.md) has two\nkinds of tool.\n\nSecond."
        );
        assert!(
            d.status.starts_with("built. In review as admin [#2063]"),
            "{}",
            d.status
        );
        assert_eq!(
            d.next,
            "the **rest** of [the order](https://github.com/acme/spec/blob/main/feature/drafts.md#how)."
        );
        let prs: Vec<String> = d.prs.iter().map(PrId::short).collect();
        assert_eq!(prs, ["admin#2063", "storefront#1177"]);
    }

    #[test]
    fn status_without_a_quote_and_with_a_full_stop() {
        let d = parse(
            "/r",
            "b/x.md",
            "x",
            "backlog",
            "# X\n**Status.** Built. No open owner decisions.\n\nWhy.",
            None,
            &rules(EXAMPLE).unwrap().docs,
        );
        assert_eq!(
            (d.status.as_str(), d.lede.as_str()),
            ("Built. No open owner decisions.", "Why.")
        );
    }

    #[test]
    fn frontmatter_edits_touch_one_line() {
        let t = "---\npriority: low\n---\n\n# T\n\npriority: not this\n";
        assert_eq!(
            with_front(t, "priority", "high"),
            t.replacen("low", "high", 1)
        );
        assert_eq!(
            with_front(t, "jira", "PA-1"),
            t.replacen("---\n", "---\njira: PA-1\n", 1)
        );
        assert_eq!(
            with_front("# T\n", "jira", "PA-1"),
            "---\njira: PA-1\n---\n\n# T\n"
        );
    }

    #[test]
    fn one_doc_per_name_the_further_stage_wins() {
        let dir = tempfile::tempdir().unwrap();
        for (path, text) in [
            ("backlog/x.md", "# Old"),
            ("feature/x.md", "# New"),
            ("backlog/README.md", "# Not one"),
            ("tracks.toml", EXAMPLE),
        ] {
            std::fs::create_dir_all(dir.path().join(path).parent().unwrap()).unwrap();
            std::fs::write(dir.path().join(path), text).unwrap();
        }
        let docs = read(dir.path().to_str().unwrap()).unwrap().docs;
        assert_eq!(
            docs.iter().map(|d| d.title.as_str()).collect::<Vec<_>>(),
            ["New"]
        );
    }

    #[test]
    fn a_ticket_named_meanwhile_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("x.md"), "---\njira: PA-2\n---\n\n# X\n").unwrap();
        let root = dir.path().to_str().unwrap();
        assert!(set_front(root, "x.md", "jira", "PA-1", false).is_err());
        set_front(root, "x.md", "jira", "PA-2", false).unwrap();
        set_front(root, "x.md", "priority", "high", true).unwrap();
        let text = std::fs::read_to_string(dir.path().join("x.md")).unwrap();
        assert_eq!(text, "---\npriority: high\njira: PA-2\n---\n\n# X\n");
    }

    #[test]
    fn a_directory_and_its_fields_are_what_the_rules_say() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_str().unwrap();
        assert!(read(root).unwrap_err().contains("tracks.toml"));
        let own = "[docs]\nstages = [\"ideas\", \"now\"]\nticket = \"key\"\npriority = \"rank\"\n";
        std::fs::write(dir.path().join("tracks.toml"), own).unwrap();
        std::fs::create_dir(dir.path().join("now")).unwrap();
        let text = "---\nkey: PA-2\nrank: low\n---\n\n# X\n";
        std::fs::write(dir.path().join("now/x.md"), text).unwrap();
        let d = &read(root).unwrap().docs[0];
        assert_eq!(
            (d.stage.as_str(), d.ticket.as_deref(), d.priority),
            ("now", Some("PA-2"), Some(Priority::Low))
        );
    }

    #[test]
    fn rules_that_make_no_sense_are_refused_with_the_reason() {
        let refused = |from: &str, to: &str| {
            assert!(EXAMPLE.contains(from), "{from}");
            rules(&EXAMPLE.replacen(from, to, 1)).unwrap_err()
        };
        assert!(refused("on     = \"feature\"", "on = \"featur\"").contains("no stage"));
        assert!(
            refused("\"In Progress\", \"In Review\"]\nset", "\"Doing it\"]\nset")
                .contains("Doing it")
        );
        assert!(refused("ticket = \"required\"", "").contains("one of"));
        assert!(refused("set    = \"In Progress\"", "set = \"To Do\"").contains("doesn't allow"));
        assert!(refused("\"checkout-redesign\"", "\"x\\\" OR 1\"").contains("one word"));
        assert!(refused("\"jira\" ", "\"priority\" ").contains("two fields"));
        assert!(refused("\"PA\"", "\"pa\"").contains("project's key"));
        assert!(refused("\"backlog\"", "\"../backlog\"").contains("directory"));
        assert!(refused("\"doc\"\npriority", "\"doc\"\nprio").contains("prio"));
    }

    #[test]
    fn a_body_is_all_but_the_status_with_links_that_last() {
        let d = &*DOC;
        assert_eq!(
            d.body,
            "The [assistant](https://github.com/acme/spec/blob/c0ffee/docs/assistant.md) has two \
             kinds of tool.\n\nSecond.\n\n## Why\n\nOn the [very](https://github.com/acme/spec/blob/c0ffee/a.md) \
             [*fly*](https://github.com/acme/spec/blob/c0ffee/a.md)."
        );
        assert_eq!(
            d.permalink.as_deref(),
            Some("https://github.com/acme/spec/blob/c0ffee/feature/drafts.md")
        );
    }

    #[test]
    fn a_body_too_long_for_jira_ends_at_a_section() {
        let rest = "end ".repeat(500);
        let long = "word ".repeat(ROOM / 5 - 200);
        let text =
            format!("Opening.\n\n## One\n\nShort.\n\n## Two\n\n{long}\n\n## Three\n\n{rest}");
        let cut = fitting(&text);
        assert!(cut.starts_with("Opening.\n\n## One\n\nShort.\n\n## Two\n\nword"));
        assert!(!cut.contains("Three") && cut.contains("only in the doc"));
        let cut = fitting(&text.replace("Short.", &long));
        assert!(cut.contains("## One") && !cut.contains("## Two"));
        assert_eq!(fitting("Short.\n\n## One"), "Short.\n\n## One");
    }

    #[test]
    fn a_permalink_is_to_what_the_host_has() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("spec");
        std::fs::create_dir_all(dir.join("feature")).unwrap();
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(&dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args([
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=/dev/null",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        let write = |name: &str, text: &str| {
            std::fs::write(dir.join(format!("feature/{name}.md")), text).unwrap();
        };
        git(&["init", "-q", "-b", "master"]);
        git(&["remote", "add", "origin", "git@github.com:acme/spec.git"]);
        std::fs::write(dir.join(RULES), EXAMPLE).unwrap();
        for n in ["same", "edited", "moved"] {
            write(n, &format!("# {n}"));
        }
        git(&["add", "."]);
        git(&["commit", "-qm", "one"]);
        let there = git(&["rev-parse", "HEAD"]);
        git(&["update-ref", "refs/remotes/origin/master", &there]);
        // One change is committed and not pushed, one is a rename, and one file is new.
        write("edited", "# Edited");
        git(&["mv", "feature/moved.md", "feature/to.md"]);
        git(&["commit", "-qam", "two"]);
        write("new", "# New");
        let docs = read(dir.to_str().unwrap()).unwrap().docs;
        let links: Vec<_> = (docs.iter())
            .map(|d| (d.name.as_str(), d.permalink.clone()))
            .collect();
        let same = format!("https://github.com/acme/spec/blob/{there}/feature/same.md");
        assert_eq!(
            links,
            [
                ("edited", None),
                ("new", None),
                ("same", Some(same)),
                ("to", None)
            ]
        );
    }
}
