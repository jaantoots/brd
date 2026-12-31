//! What the reviewer is given: a directory with the request, the docs, the PRs' code and their images.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;

use brd_model::*;
use serde_json::{Value, json};

use super::said;
use crate::review::{html, repo};
use crate::sources::github::Github;
use crate::sources::in_parallel;

type Result<T> = std::result::Result<T, String>;

/// A PR as GitHub has it now.
struct Live {
    id: PrId,
    title: String,
    body: String,
    rendered: String,
    draft: bool,
    head: String,
    base: String,
    /// The repo's default branch.
    trunk: String,
}

/// Fill `into`. Gives the PRs with the heads that are in it.
pub fn gather(d: &Detail, last: Option<&Judging>, into: &Path) -> Result<Vec<(PrId, String)>> {
    write(&into.join("request.md"), &request(d))?;
    if let Some(j) = last {
        write(&into.join("previous.md"), &previous(j))?;
    }
    if let Some(doc) = &d.doc {
        docs(Path::new(&doc.root), into)?;
    }
    let api = Github::new()?;
    let open = d.row.prs.iter().filter(|p| p.pr.state.live());
    let ids: Vec<PrId> = open.map(|p| p.pr.id()).collect();
    let prs = in_parallel(&ids, 1, |id| Ok(vec![read(&api, &id[0])?]))?;
    images(&prs, into)?;
    code(&prs, into)
}

fn write(path: &Path, text: &str) -> Result<()> {
    fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

fn make(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))
}

fn read(api: &Github, id: &PrId) -> Result<Live> {
    let v = api.query(&format!(
        "query{{repository(owner:{},name:{}){{defaultBranchRef{{name}} pullRequest(number:{}){{\
         title body bodyHTML isDraft headRefOid baseRefName}}}}}}",
        json!(id.owner),
        json!(id.repo),
        id.number
    ))?;
    let of = &v["repository"]["pullRequest"];
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    if of.is_null() {
        return Err(format!("GitHub has no {}", id.short()));
    }
    Ok(Live {
        id: id.clone(),
        title: text(&of["title"]),
        body: text(&of["body"]),
        rendered: text(&of["bodyHTML"]),
        draft: of["isDraft"] == true,
        head: text(&of["headRefOid"]),
        base: text(&of["baseRefName"]),
        trunk: text(&v["repository"]["defaultBranchRef"]["name"]),
    })
}

// ---- in words ----

fn request(d: &Detail) -> String {
    let r = &d.row;
    let mut out = vec![format!("# {} {}", r.key.as_deref().unwrap_or(""), r.title)];
    if let Some(doc) = &d.doc {
        out.push(format!("The track's doc is `spec/{}`.", doc.path));
    }
    if d.doc.is_none() || d.projection.as_ref().is_some_and(|p| p.edited) {
        let brief = Some(&d.description).filter(|t| !t.is_empty());
        out.push(brief.unwrap_or(&r.brief).clone());
    }
    let merged: Vec<String> = (r.prs.iter())
        .filter(|p| p.pr.state == PrState::Merged)
        .map(|p| format!("- {}: {}", p.pr.id().short(), p.pr.title))
        .collect();
    if !merged.is_empty() {
        out.push(format!("## Already merged\n\n{}", merged.join("\n")));
    }
    for a in &r.asks {
        if let Some(answer) = &a.answer {
            let at = a.answered_at.as_deref().unwrap_or_default();
            out.push(format!(
                "## Answer in brd ({at})\n\n{}\n\n**Answer:** {answer}",
                a.question
            ));
        }
    }
    let home = std::env::var_os("HOME").unwrap_or_default();
    let said = (r.claim.as_ref()).map_or(vec![], |c| said::to(Path::new(&home), &c.session));
    if said.is_empty() {
        out.push("No messages from the requester were found in session logs.".into());
    } else {
        out.push(
            "## Messages to the current session, oldest first\n\n\
             Some may concern other work. The session's questions are included for context."
                .into(),
        );
    }
    for m in said {
        if !m.asked.is_empty() {
            out.push(format!("**Session asked:**\n\n{}", m.asked));
        }
        out.push(format!("**Requester ({}):**\n\n{}", m.at, m.text));
    }
    out.join("\n\n") + "\n"
}

fn previous(j: &Judging) -> String {
    let read: Vec<String> = (j.prs.iter())
        .map(|(id, head)| format!("- {} at {head}", id.short()))
        .collect();
    format!("{}\n\n{}\n", read.join("\n"), j.text)
}

fn link(id: &PrId) -> String {
    let (owner, repo, n) = (&id.owner, &id.repo, id.number);
    format!("[{repo}#{n}](https://github.com/{owner}/{repo}/pull/{n})")
}

// ---- code, docs and images ----

fn git(at: &Path, args: &[&str]) -> Result<String> {
    let out = (repo::command().arg("-C").arg(at).args(args).output())
        .map_err(|e| format!("cannot run git: {e}"))?;
    let out = repo::printed(args[0], out)?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// The docs as last committed.
fn docs(root: &Path, into: &Path) -> Result<()> {
    let (spec, tar) = (into.join("spec"), into.join("spec.tar"));
    make(&spec)?;
    git(root, &["archive", "-o", &tar.to_string_lossy(), "HEAD"])?;
    let done = (Command::new("tar")
        .arg("-xf")
        .arg(&tar)
        .arg("-C")
        .arg(&spec))
    .output()
    .map_err(|e| format!("cannot run tar: {e}"))?;
    if !done.status.success() {
        return Err(format!("tar: {}", String::from_utf8_lossy(&done.stderr)));
    }
    fs::remove_file(&tar).map_err(|e| e.to_string())
}

/// A checkout of each repo at its last PR, with every PR and its base as branches.
fn code(prs: &[Live], into: &Path) -> Result<Vec<(PrId, String)>> {
    make(&into.join("prs"))?;
    let mut repos: BTreeMap<(&str, &str), Vec<&Live>> = BTreeMap::new();
    for p in prs {
        let of = (p.id.owner.as_str(), p.id.repo.as_str());
        repos.entry(of).or_default().push(p);
    }
    let repos: Vec<Vec<&Live>> = repos.into_values().collect();
    in_parallel(&repos, 1, |r| check_out(&r[0], into))
}

fn check_out(prs: &[&Live], into: &Path) -> Result<Vec<(PrId, String)>> {
    let name = &prs[0].id.repo;
    // Locked until it is cloned, as another run can move its branches.
    let (from, lock) = fetch(prs)?;
    let at = into.join(name);
    let path = |p: &Path| p.to_string_lossy().into_owned();
    let clone = ["clone", "--quiet", "--shared", "--no-checkout"];
    git(into, &[&clone[..], &[&path(&from), &path(&at)]].concat())?;
    drop(lock);
    let mut heads = vec![];
    for p in prs {
        let n = p.id.number;
        let span = format!("origin/base-{n}...origin/pr-{n}");
        let size = git(&at, &["diff", "--shortstat", &span])?;
        let draft = if p.draft { ", still a draft" } else { "" };
        let text = format!(
            "# {} {}\n\nDiff: `git -C {name} diff {span}` ({size}{draft})\n\n---\n\n{}\n",
            link(&p.id),
            p.title,
            p.body
        );
        write(&into.join("prs").join(format!("{name}-{n}.md")), &text)?;
        heads.push((p.id.clone(), p.head.clone()));
    }
    let last = format!("origin/pr-{}", prs[prs.len() - 1].id.number);
    git(&at, &["switch", "--quiet", "--detach", &last])?;
    Ok(heads)
}

/// Bring a clone up to date with these PRs. It has all history and text, unlike those that the review
/// page reads from: the reviewer has no network to get more by.
fn fetch(prs: &[&Live]) -> Result<(PathBuf, File)> {
    let id = &prs[0].id;
    let dir = (repo::cache().join("judge").join(id.owner.to_lowercase()))
        .join(format!("{}.git", id.repo.to_lowercase()));
    make(&dir)?;
    // Another brd can be fetching into it.
    let lock = File::create(dir.with_extension("lock")).and_then(|f| f.lock().map(|()| f));
    let lock = lock.map_err(|e| format!("cannot lock {}: {e}", dir.display()))?;
    git(&dir, &["init", "--bare", "--quiet"])?;
    let url = format!("https://github.com/{}/{}.git", id.owner, id.repo);
    let trunk = &prs[0].trunk;
    let mut refs = vec![format!("+refs/heads/{trunk}:refs/heads/{trunk}")];
    for p in prs {
        let n = p.id.number;
        // As it was when its description was read.
        refs.push(format!("+{}:refs/heads/pr-{n}", p.head));
        refs.push(format!("+refs/heads/{}:refs/heads/base-{n}", p.base));
    }
    git(&dir, &["config", "credential.helper", repo::CREDENTIALS])?;
    // One that stalls gives up, rather than hold the lock.
    git(&dir, &["config", "http.lowSpeedLimit", "1000"])?;
    git(&dir, &["config", "http.lowSpeedTime", "60"])?;
    let mut args = vec![
        "fetch",
        "--quiet",
        "--no-tags",
        "--no-write-fetch-head",
        &url,
    ];
    args.extend(refs.iter().map(String::as_str));
    git(&dir, &args)?;
    Ok((dir, lock))
}

/// The images in the PRs' descriptions, listed in the order they are read.
fn images(prs: &[Live], into: &Path) -> Result<()> {
    let mut all = vec![];
    for p in prs {
        for (i, (says, name)) in html::images(&p.rendered).into_iter().enumerate() {
            let here = format!("{}-{}-{:02}", p.id.repo, p.id.number, i + 1);
            all.push((&p.id, here, says, name));
        }
    }
    if all.is_empty() {
        return Ok(());
    }
    let dir = into.join("screenshots");
    make(&dir)?;
    let got = in_parallel(&all, 1, |x| {
        let (_, here, _, name) = &x[0];
        let Some(name) = name else {
            return Ok(vec![format!("{here} unavailable (external image)")]);
        };
        Ok(vec![match html::image(name, true) {
            Ok(bytes) => {
                let kind = name.rsplit('.').next().unwrap_or("png");
                let file = format!("{here}.{kind}");
                fs::write(dir.join(&file), bytes).map_err(|e| e.to_string())?;
                file
            }
            Err(e) => format!("{here} unavailable ({e})"),
        }])
    })?;
    let mut index = String::from("# Screenshots in PR description order\n");
    let mut of = None;
    for ((id, _, says, _), got) in all.iter().zip(got) {
        if of != Some(*id) {
            index.push_str(&format!("\n## {}\n\n", link(id)));
            of = Some(*id);
        }
        index.push_str(&format!("- {got} — {says}\n"));
    }
    write(&dir.join("index.md"), &index)
}
