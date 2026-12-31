//! The commits a review needs, in a bare repo of brd's own for each on GitHub. Only the two that
//! are compared are fetched, without their history, and git gets the text as it is asked for. So
//! opening a PR takes seconds however large the repo is, and your own checkouts are never touched.

use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, LazyLock, Mutex};

use brd_model::PrId;
use brd_model::review::FileDiff;

use super::diff;

type Result<T> = std::result::Result<T, String>;

/// How git gets into GitHub: as `gh` does.
pub const CREDENTIALS: &str = "!gh auth git-credential";

/// What can be fetched again.
pub fn cache() -> PathBuf {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from);
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    cache.unwrap_or_else(|| home().join(".cache")).join("brd")
}

pub fn dir(id: &PrId) -> PathBuf {
    (cache().join("repos").join(id.owner.to_lowercase()))
        .join(format!("{}.git", id.repo.to_lowercase()))
}

/// Git as brd runs it. Your config is left out: it can change what a diff looks like, and so what
/// was reviewed.
pub fn command() -> Command {
    let mut git = Command::new("git");
    git.args(["-c", "core.quotePath=false"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0");
    git
}

/// What a finished git printed, or the last it complained of.
pub fn printed(what: &str, out: Output) -> Result<Vec<u8>> {
    if out.status.success() {
        return Ok(out.stdout);
    }
    let why = String::from_utf8_lossy(&out.stderr);
    let why = why.lines().rfind(|l| !l.trim().is_empty());
    Err(format!("git {what}: {}", why.unwrap_or("failed")))
}

fn git(dir: &Path, args: &[&str], input: Option<&str>) -> Result<Vec<u8>> {
    let mut run = command()
        .arg("--git-dir")
        .arg(dir)
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run git: {e}"))?;
    let out = std::thread::scope(|s| {
        // Written beside the reading, or both ends could wait on a full pipe.
        if let (Some(text), Some(mut to)) = (input, run.stdin.take()) {
            s.spawn(move || to.write_all(text.as_bytes()));
        }
        run.wait_with_output()
    })
    .map_err(|e| format!("git: {e}"))?;
    printed(args[0], out)
}

/// One fetch at a time into a repo.
fn lock(dir: &Path) -> Arc<Mutex<()>> {
    static ALL: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = LazyLock::new(Mutex::default);
    let mut all = ALL.lock().unwrap_or_else(|e| e.into_inner());
    all.entry(dir.into()).or_default().clone()
}

fn create(dir: &Path, id: &PrId) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    git(dir, &["init", "--bare", "--quiet"], None)?;
    let url = format!("https://github.com/{}/{}.git", id.owner, id.repo);
    for (key, value) in [
        ("remote.origin.url", url.as_str()),
        ("credential.helper", CREDENTIALS),
        ("core.repositoryformatversion", "1"),
        ("extensions.partialClone", "origin"),
        ("remote.origin.promisor", "true"),
        ("remote.origin.partialclonefilter", "blob:none"),
        // What is fetched has no branch, and only the refs below hold on to it.
        ("gc.auto", "0"),
    ] {
        git(dir, &["config", key, value], None)?;
    }
    // Last: with it the repo is whole.
    git(dir, &["config", "brd.ready", "true"], None).map(drop)
}

/// Have both commits here, each under a ref of its own, so a force push doesn't take them away.
pub fn fetch(id: &PrId, commits: [&str; 2]) -> Result<PathBuf> {
    let dir = dir(id);
    let lock = lock(&dir);
    let _one = lock.lock().unwrap_or_else(|e| e.into_inner());
    if git(&dir, &["config", "brd.ready"], None).is_err() {
        create(&dir, id)?;
    }
    let held = |c: &str| format!("refs/brd/{c}");
    let missing: Vec<&str> = (commits.into_iter())
        .filter(|c| git(&dir, &["rev-parse", "--verify", "--quiet", &held(c)], None).is_err())
        .collect();
    if !missing.is_empty() {
        let mut args = vec!["fetch", "--no-tags", "--quiet", "--no-write-fetch-head"];
        args.extend(["--filter=blob:none", "--depth=1", "origin"]);
        let refs: Vec<String> = missing.iter().map(|c| format!("{c}:{}", held(c))).collect();
        args.extend(refs.iter().map(String::as_str));
        git(&dir, &args, None)?;
    }
    Ok(dir)
}

/// Another setting here gives lines other ids, and unmarks what was reviewed.
const DIFF: [&str; 13] = [
    "diff",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--full-index",
    "--find-renames",
    "--diff-algorithm=histogram",
    "--inter-hunk-context=0",
    "-U3",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "--no-relative",
    "--submodule=short",
];

pub fn files(dir: &Path, from: &str, to: &str) -> Result<Vec<FileDiff>> {
    let out = git(dir, &[&DIFF[..], &[from, to]].concat(), None)?;
    let mut files = diff::parse(&String::from_utf8_lossy(&out))?;
    let told = by_attribute(dir, to, &files).unwrap_or_default();
    for f in &mut files {
        f.generated = told.contains(&f.path) || by_name(&f.path);
    }
    Ok(files)
}

/// Those `.gitattributes` calls generated, as GitHub reads it.
fn by_attribute(dir: &Path, rev: &str, files: &[FileDiff]) -> Result<HashSet<String>> {
    let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
    let mut args = vec!["check-attr", "--source", rev, "-z", "--stdin"];
    args.extend(["linguist-generated", "linguist-vendored"]);
    let out = git(dir, &args, Some(&paths.join("\0")))?;
    let out = String::from_utf8_lossy(&out);
    let parts: Vec<&str> = out.split('\0').collect();
    Ok((parts.as_chunks::<3>().0.iter())
        .filter(|p| matches!(p[2], "set" | "true"))
        .map(|p| p[0].to_string())
        .collect())
}

fn by_name(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let ends = [".lock", ".lockb", ".min.js", ".min.css", ".map", ".snap"];
    matches!(
        name,
        "package-lock.json" | "npm-shrinkwrap.json" | "pnpm-lock.yaml" | "go.sum"
    ) || ends.iter().any(|e| name.ends_with(e))
}

pub fn blob(dir: &Path, sha: &str) -> Result<Vec<u8>> {
    if sha.len() < 40 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("'{sha}' is not a blob"));
    }
    git(dir, &["cat-file", "blob", sha], None)
}
