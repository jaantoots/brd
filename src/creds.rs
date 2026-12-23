//! Where tokens come from. A token is handed out only for its own host, and never printed.

use std::path::PathBuf;
use std::process::Command;

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty())
}

/// `(login, token)` for a Jira site: `$JIRA_LOGIN` with `$JIRA_API_TOKEN`, else `~/.netrc`.
pub fn jira(site: &str) -> Result<(String, String), String> {
    if let (Some(login), Some(token)) = (env("JIRA_LOGIN"), env("JIRA_API_TOKEN")) {
        return Ok((login, token));
    }
    let path = env("NETRC")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".netrc")));
    path.and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|text| netrc(&text, site))
        .ok_or_else(|| {
            format!("no Jira token: add {site} to ~/.netrc, or set JIRA_LOGIN and JIRA_API_TOKEN")
        })
}

fn netrc(text: &str, host: &str) -> Option<(String, String)> {
    let mut words = text
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .flat_map(str::split_whitespace);
    let (mut here, mut login, mut password) = (false, None, None);
    while let Some(w) = words.next() {
        match w {
            "machine" | "default" => {
                if here && password.is_some() {
                    break;
                }
                here = w == "machine" && words.next() == Some(host);
                (login, password) = (None, None);
            }
            "login" if here => login = words.next(),
            "password" if here => password = words.next(),
            _ => {}
        }
    }
    here.then_some(())?;
    Some((login?.into(), password?.into()))
}

/// `$GH_TOKEN`, else the GitHub CLI's.
pub fn github() -> Result<String, String> {
    if let Some(t) = env("GH_TOKEN") {
        return Ok(t);
    }
    let out = Command::new("gh")
        .args(["auth", "token"])
        .output()
        .map_err(|e| format!("no GitHub token: cannot run gh ({e})"))?;
    let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || token.is_empty() {
        return Err("no GitHub token: run `gh auth login`".into());
    }
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::netrc;

    #[test]
    fn netrc_picks_the_host() {
        let text = "# machine x login no password no\nmachine a.example login u1 password p1\n\
                    machine b.example\n  login u2\n  password p2\ndefault login d password dd\n";
        let get = |h| netrc(text, h);
        assert_eq!(get("a.example"), Some(("u1".into(), "p1".into())));
        assert_eq!(get("b.example"), Some(("u2".into(), "p2".into())));
        // Neither a commented entry nor `default` stands in for a host.
        assert_eq!(get("x"), None);
        assert_eq!(get("c.example"), None);
    }
}
