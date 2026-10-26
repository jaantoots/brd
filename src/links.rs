//! Parse pasted references (URLs, shorthands) into structured links.

use serde_json::{Value, json};
use url::Url;

#[derive(Debug, Clone, PartialEq)]
pub struct Parsed {
    pub kind: &'static str,
    pub reference: Value,
    pub url: String,
}

pub fn parse(input: &str) -> Result<Parsed, String> {
    let input = input.trim();
    if let Some(p) = parse_github_shorthand(input) {
        return Ok(p);
    }
    let url = Url::parse(input).map_err(|e| format!("not a URL: {input} ({e})"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(format!("unsupported URL scheme: {}", url.scheme()));
    }
    let host = url
        .host_str()
        .ok_or_else(|| format!("URL has no host: {input}"))?
        .to_ascii_lowercase();
    // Self-hosted Jira/Sentry/GitHub may run on a custom scheme/port; keep both.
    let origin = url.origin().ascii_serialization();
    let authority = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.clone(),
    };
    let segs: Vec<&str> = url
        .path_segments()
        .map(|s| s.filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();

    let parsed = slack(&url, &host, &segs)
        .or_else(|| github(&origin, &host, &authority, &segs))
        .or_else(|| sentry(&origin, &host, &authority, &segs))
        .or_else(|| jira(&url, &origin, &authority, &segs));
    Ok(parsed.unwrap_or_else(|| Parsed {
        kind: "url",
        reference: json!({}),
        url: strip_tracking(url).to_string(),
    }))
}

fn query(url: &Url, key: &str) -> Option<String> {
    url.query_pairs()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

fn slack(url: &Url, host: &str, segs: &[&str]) -> Option<Parsed> {
    let workspace = host.strip_suffix(".slack.com")?;
    let ["archives", channel, msg, ..] = segs else {
        return None;
    };
    let digits = msg.strip_prefix('p')?;
    if digits.len() != 16 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let ts = format!("{}.{}", &digits[..10], &digits[10..]);
    let thread_ts = query(url, "thread_ts");
    let mut canonical = format!("https://{host}/archives/{channel}/{msg}");
    let mut reference = json!({ "workspace": workspace, "channel": channel, "ts": ts });
    if let Some(t) = thread_ts {
        canonical.push_str(&format!("?thread_ts={t}&cid={channel}"));
        reference["thread_ts"] = json!(t);
    }
    Some(Parsed {
        kind: "slack",
        reference,
        url: canonical,
    })
}

fn is_jira_key(s: &str) -> bool {
    let Some((proj, num)) = s.rsplit_once('-') else {
        return false;
    };
    let mut chars = proj.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase())
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        && !num.is_empty()
        && num.bytes().all(|b| b.is_ascii_digit())
}

fn jira(url: &Url, origin: &str, site: &str, segs: &[&str]) -> Option<Parsed> {
    let key = match segs {
        ["browse", key, ..] if is_jira_key(key) => key.to_string(),
        _ => query(url, "selectedIssue").filter(|k| is_jira_key(k))?,
    };
    Some(Parsed {
        kind: "jira",
        url: format!("{origin}/browse/{key}"),
        reference: json!({ "site": site, "key": key }),
    })
}

fn github(origin: &str, host: &str, authority: &str, segs: &[&str]) -> Option<Parsed> {
    if host != "github.com" && !host.starts_with("github.") {
        return None;
    }
    let [owner, repo, "pull", number, ..] = segs else {
        return None;
    };
    let number: u64 = number.parse().ok()?;
    Some(github_pr(origin, authority, owner, repo, number))
}

fn github_pr(origin: &str, host: &str, owner: &str, repo: &str, number: u64) -> Parsed {
    Parsed {
        kind: "github_pr",
        url: format!("{origin}/{owner}/{repo}/pull/{number}"),
        reference: json!({ "host": host, "owner": owner, "repo": repo, "number": number }),
    }
}

fn parse_github_shorthand(input: &str) -> Option<Parsed> {
    let (path, number) = input.split_once('#')?;
    let (owner, repo) = path.split_once('/')?;
    let valid = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !valid(owner) || !valid(repo) {
        return None;
    }
    Some(github_pr(
        "https://github.com",
        "github.com",
        owner,
        repo,
        number.parse().ok()?,
    ))
}

fn sentry(origin: &str, host: &str, authority: &str, segs: &[&str]) -> Option<Parsed> {
    // <org>.sentry.io/<rest> or <host>/organizations/<org>/<rest>
    let (org, rest, base) = match (host.strip_suffix(".sentry.io"), segs) {
        (_, ["organizations", org, rest @ ..]) => {
            (*org, rest, format!("{origin}/organizations/{org}"))
        }
        (Some(org), _) if !org.contains('.') => (org, segs, origin.to_string()),
        _ => return None,
    };
    // SaaS: sentry.io/organizations/<org>/… and <org>.sentry.io/… are the same issue.
    let host = if host == "sentry.io" {
        format!("{org}.sentry.io")
    } else {
        authority.to_string()
    };
    let (resource, id, path) = match rest {
        ["issues", id, ..] => ("issue", id.to_string(), format!("issues/{id}/")),
        ["alerts", "rules", tail @ ..] => {
            let id = tail
                .iter()
                .rev()
                .find(|s| s.bytes().all(|b| b.is_ascii_digit()))?;
            (
                "alert",
                id.to_string(),
                format!("alerts/rules/{}/", tail.join("/")),
            )
        }
        _ => return None,
    };
    Some(Parsed {
        kind: "sentry",
        url: format!("{base}/{path}"),
        reference: json!({ "host": host, "org": org, "resource": resource, "id": id }),
    })
}

fn strip_tracking(mut url: Url) -> Url {
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| {
            !(k.starts_with("utm_")
                || matches!(k.as_ref(), "fbclid" | "gclid" | "mc_cid" | "mc_eid"))
        })
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if kept.is_empty() {
        url.set_query(None);
    } else {
        url.query_pairs_mut().clear().extend_pairs(kept);
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> Parsed {
        parse(s).unwrap()
    }

    #[test]
    fn slack_message() {
        let r = p("https://globex.slack.com/archives/C0123ABC/p1712345678123456");
        assert_eq!(r.kind, "slack");
        assert_eq!(
            r.reference,
            json!({"workspace": "globex", "channel": "C0123ABC", "ts": "1712345678.123456"})
        );
        assert_eq!(
            r.url,
            "https://globex.slack.com/archives/C0123ABC/p1712345678123456"
        );
    }

    #[test]
    fn slack_thread_reply() {
        let r = p(
            "https://globex.slack.com/archives/C0123ABC/p1712345699000100?thread_ts=1712345678.123456&cid=C0123ABC&utm_source=x",
        );
        assert_eq!(r.reference["thread_ts"], "1712345678.123456");
        assert_eq!(r.reference["ts"], "1712345699.000100");
        assert_eq!(
            r.url,
            "https://globex.slack.com/archives/C0123ABC/p1712345699000100?thread_ts=1712345678.123456&cid=C0123ABC"
        );
    }

    #[test]
    fn slack_channel_only_is_generic() {
        assert_eq!(p("https://globex.slack.com/archives/C0123ABC").kind, "url");
    }

    #[test]
    fn jira_browse_and_selected_issue() {
        let r = p("https://globex.atlassian.net/browse/NEG-123?focusedCommentId=1");
        assert_eq!(r.kind, "jira");
        assert_eq!(
            r.reference,
            json!({"site": "globex.atlassian.net", "key": "NEG-123"})
        );
        assert_eq!(r.url, "https://globex.atlassian.net/browse/NEG-123");

        let r = p(
            "https://globex.atlassian.net/jira/software/projects/AI/boards/1?selectedIssue=AI2-60",
        );
        assert_eq!(r.reference["key"], "AI2-60");
        assert_eq!(r.url, "https://globex.atlassian.net/browse/AI2-60");
    }

    #[test]
    fn github_pr_url_and_shorthand() {
        let r = p("https://github.com/globex/brd/pull/42/files#diff-abc");
        assert_eq!(r.kind, "github_pr");
        assert_eq!(
            r.reference,
            json!({"host": "github.com", "owner": "globex", "repo": "brd", "number": 42})
        );
        assert_eq!(r.url, "https://github.com/globex/brd/pull/42");
        assert_eq!(p("globex/brd#42"), r);
    }

    #[test]
    fn github_issue_is_generic() {
        assert_eq!(p("https://github.com/globex/brd/issues/42").kind, "url");
    }

    #[test]
    fn sentry_org_subdomain_issue() {
        let r = p("https://globex.sentry.io/issues/4567890123/?project=12&referrer=slack");
        assert_eq!(r.kind, "sentry");
        assert_eq!(
            r.reference,
            json!({"host": "globex.sentry.io", "org": "globex", "resource": "issue", "id": "4567890123"})
        );
        assert_eq!(r.url, "https://globex.sentry.io/issues/4567890123/");
    }

    #[test]
    fn sentry_organizations_path() {
        let r = p("https://sentry.example.com/organizations/acme/issues/77/events/latest/");
        assert_eq!(
            r.reference,
            json!({"host": "sentry.example.com", "org": "acme", "resource": "issue", "id": "77"})
        );
        assert_eq!(
            r.url,
            "https://sentry.example.com/organizations/acme/issues/77/"
        );
    }

    #[test]
    fn sentry_alert_rules() {
        let r = p("https://globex.sentry.io/alerts/rules/backend/123456/details/");
        assert_eq!(r.reference["resource"], "alert");
        assert_eq!(r.reference["id"], "123456");
        assert_eq!(
            r.url,
            "https://globex.sentry.io/alerts/rules/backend/123456/details/"
        );

        let r = p("https://sentry.io/organizations/acme/alerts/rules/details/987/?x=1");
        assert_eq!(r.reference["org"], "acme");
        assert_eq!(r.reference["id"], "987");
        assert_eq!(
            r.url,
            "https://sentry.io/organizations/acme/alerts/rules/details/987/"
        );
    }

    #[test]
    fn generic_url_strips_tracking() {
        let r = p("https://example.com/a?b=1&utm_source=x&fbclid=y");
        assert_eq!(r.kind, "url");
        assert_eq!(r.reference, json!({}));
        assert_eq!(r.url, "https://example.com/a?b=1");
        assert_eq!(
            p("https://example.com/a?utm_medium=z").url,
            "https://example.com/a"
        );
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse("not a url").is_err());
        assert!(parse("ftp://example.com/x").is_err());
    }

    #[test]
    fn self_hosted_keeps_scheme_and_port() {
        let r = p("https://jira.example:8443/browse/OPS-1");
        assert_eq!(
            r.reference,
            json!({"site": "jira.example:8443", "key": "OPS-1"})
        );
        assert_eq!(r.url, "https://jira.example:8443/browse/OPS-1");

        let r = p("http://sentry.internal:9000/organizations/acme/issues/7/");
        assert_eq!(r.reference["host"], "sentry.internal:9000");
        assert_eq!(
            r.url,
            "http://sentry.internal:9000/organizations/acme/issues/7/"
        );

        let r = p("https://github.corp:8443/o/r/pull/3");
        assert_eq!(r.reference["host"], "github.corp:8443");
        assert_eq!(r.url, "https://github.corp:8443/o/r/pull/3");
    }

    #[test]
    fn sentry_saas_forms_share_identity() {
        let a = p("https://acme.sentry.io/issues/42/");
        let b = p("https://acme.sentry.io/organizations/acme/issues/42/");
        let c = p("https://sentry.io/organizations/acme/issues/42/");
        assert_eq!(a.reference, b.reference);
        assert_eq!(a.reference, c.reference);
    }
}
