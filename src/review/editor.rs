//! Opening a line of a PR in your editor, in the checkout that has its branch.

use std::path::{Path, PathBuf};
use std::process::Command;

use brd_model::Pr;
use brd_model::review::EditAt;

/// Where checkouts are looked for in your home.
const ROOTS: [&str; 7] = ["w", "src", "code", "dev", "projects", "repos", "Developer"];

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git").arg("-C").arg(dir).args(args).output();
    let out = out.ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Checkouts up to `depth` directories down.
fn checkouts(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if dir.join(".git").exists() {
        return out.push(dir.into());
    }
    let inside = std::fs::read_dir(dir).into_iter().flatten().flatten();
    for e in inside.filter(|_| depth > 0) {
        let hidden = e.file_name().to_string_lossy().starts_with('.');
        if !hidden && e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name() != "node_modules" {
            checkouts(&e.path(), depth - 1, out);
        }
    }
}

fn is_of(remotes: &str, pr: &Pr) -> bool {
    let name = format!("{}/{}", pr.owner, pr.repo).to_lowercase();
    (remotes.lines().filter_map(|l| l.split_whitespace().nth(1))).any(|url| {
        let url = url.to_lowercase();
        let url = url.trim_end_matches('/').trim_end_matches(".git");
        url.strip_suffix(&name)
            .is_some_and(|host| host.ends_with("github.com/") || host.ends_with("github.com:"))
    })
}

/// The worktree that is at the PR's head, else one on its branch.
fn worktree(list: &str, pr: &Pr) -> Option<PathBuf> {
    let all: Vec<&str> = list.split("\n\n").collect();
    let with = |line: String| {
        let of = all.iter().find(|w| w.lines().any(|l| l == line))?;
        Some(PathBuf::from(of.lines().next()?.strip_prefix("worktree ")?))
    };
    with(format!("HEAD {}", pr.head_sha))
        .or_else(|| with(format!("branch refs/heads/{}", pr.head)))
        .filter(|p| p.exists())
}

/// Gives the checkout it was opened in.
pub fn open(pr: &Pr, at: &EditAt) -> Result<String, String> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mut all = vec![];
    for root in ROOTS {
        checkouts(&home.join(root), 3, &mut all);
    }
    let root = (all.iter())
        .filter(|d| git(d, &["remote", "-v"]).is_some_and(|r| is_of(&r, pr)))
        .find_map(|d| worktree(&git(d, &["worktree", "list", "--porcelain"])?, pr))
        .ok_or_else(|| format!("no checkout has {}", pr.head))?;
    let file = root.join(&at.path);
    // The path comes with the request: only what is in the checkout is opened.
    let inside = (file.canonicalize().ok().zip(root.canonicalize().ok()))
        .is_some_and(|(f, r)| f.starts_with(r));
    if !inside {
        return Err(format!("{} isn't in {}", at.path, root.display()));
    }
    let to = format!("{}:{}", file.display(), at.line);
    for (editor, flag) in [("zed", None), ("cursor", Some("-g")), ("code", Some("-g"))] {
        let run = Command::new(editor).arg(&root).args(flag).arg(&to).spawn();
        if let Ok(mut child) = run {
            std::thread::spawn(move || child.wait());
            return Ok(root
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into());
        }
    }
    Err("no editor found: zed, cursor or code".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remotes_are_told_apart() {
        let mut p = crate::store::tests::pr(1, "x");
        (p.owner, p.repo) = ("Acme".into(), "api".into());
        let is = |url: &str| is_of(&format!("origin\t{url} (fetch)\n"), &p);
        assert!(is("git@github.com:acme/api.git") && is("https://github.com/acme/api"));
        assert!(!is("git@github.com:acme/api-gateway.git") && !is("https://x.com/acme/api"));
        assert!(!is("https://github.com/my-acme/api"));
    }
}
