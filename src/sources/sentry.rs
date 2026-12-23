//! Sentry issues that links name: their short id when a link is pasted, and whether they still
//! fire. The first is best effort: any failure leaves the URL as pasted.

use std::time::Duration;

use serde_json::Value;
use url::Url;

use super::Result;
use crate::links;
use brd_model::{Remote, Sentry};

/// A numeric Sentry issue URL becomes its short-ID form (`/issues/PROJ-2SJ/`), so both
/// pastes of one issue share an identity and display a readable id.
pub fn upgrade(url: &str) -> String {
    let Some(req) = Credentials::load().and_then(|c| sentry_request(url, c)) else {
        return url.to_string();
    };
    match fetch_short_id(&req) {
        Some(short) => req.canonical_with(&short),
        None => url.to_string(),
    }
}

/// The issues behind `(id, link URL)` pairs. One that can't be read is left out.
pub fn read(wanted: &[(String, String)]) -> Result<Vec<Remote>> {
    if wanted.is_empty() {
        return Ok(vec![]);
    }
    if Credentials::load().is_none() {
        return Err("no Sentry token: run `sentry-cli login`".into());
    }
    let found = super::in_parallel(wanted, 1, |one| {
        let (id, url) = &one[0];
        let Some(req) = Credentials::load().and_then(|c| issue_request(url, c)) else {
            return Ok(vec![]);
        };
        let Some(v) = fetch(&req) else {
            return Ok(vec![]);
        };
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        let ms = |t: String| match t.strip_suffix('Z') {
            Some(b) if !b.contains('.') => format!("{b}.000Z"),
            Some(b) => format!("{:.23}Z", b),
            None => t,
        };
        Ok(vec![Remote::Sentry(Sentry {
            id: id.clone(),
            url: url.clone(),
            title: s("title"),
            status: s("status"),
            count: v["count"]
                .as_str()
                .and_then(|c| c.parse().ok())
                .unwrap_or(0),
            first_seen: ms(s("firstSeen")),
            last_seen: ms(s("lastSeen")),
        })])
    })?;
    // One may be gone or in another org; all of them means the token or the network.
    if found.is_empty() {
        return Err("Sentry: none of the linked issues could be read".into());
    }
    Ok(found)
}

struct Credentials {
    server: Url,
    token: String,
}

impl Credentials {
    /// `SENTRY_AUTH_TOKEN`/`SENTRY_URL`, else `~/.sentryclirc` (as sentry-cli reads them).
    fn load() -> Option<Self> {
        let rc = std::env::var_os("HOME")
            .and_then(|h| {
                std::fs::read_to_string(std::path::Path::new(&h).join(".sentryclirc")).ok()
            })
            .unwrap_or_default();
        let token = std::env::var("SENTRY_AUTH_TOKEN")
            .ok()
            .or_else(|| ini_value(&rc, "auth", "token"))
            .filter(|t| !t.is_empty())?;
        let server = std::env::var("SENTRY_URL")
            .ok()
            .or_else(|| ini_value(&rc, "defaults", "url"))
            .unwrap_or_else(|| "https://sentry.io".into());
        Some(Self {
            server: Url::parse(&server).ok()?,
            token,
        })
    }
}

fn ini_value(text: &str, section: &str, key: &str) -> Option<String> {
    let mut current = "";
    for line in text.lines().map(str::trim) {
        if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = s.trim();
        } else if current == section
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            return Some(v.trim().to_string());
        }
    }
    None
}

#[derive(Debug)]
struct SentryRequest {
    api_url: String,
    token: String,
    /// Canonical link URL with the numeric id, e.g. `https://acme.sentry.io/issues/42/`.
    canonical: String,
    id: String,
}

impl SentryRequest {
    fn canonical_with(&self, short: &str) -> String {
        let prefix = self
            .canonical
            .strip_suffix(&format!("issues/{}/", self.id))
            .unwrap_or(&self.canonical);
        format!("{prefix}issues/{short}/")
    }
}

/// The issue lookup for a numeric Sentry issue link, only when the link is on the configured
/// Sentry server (or one of its org subdomains) — the token never goes to another host.
fn sentry_request(url: &str, creds: Credentials) -> Option<SentryRequest> {
    issue_request(url, creds).filter(|r| r.id.bytes().all(|b| b.is_ascii_digit()))
}

/// The lookup for any issue link, by numeric or short id.
fn issue_request(url: &str, creds: Credentials) -> Option<SentryRequest> {
    let p = links::parse(url).ok()?;
    let r = &p.reference;
    let id = r.get("id")?.as_str()?;
    if p.kind != "sentry" || r.get("resource")?.as_str()? != "issue" {
        return None;
    }
    let link = Url::parse(&p.url).ok()?;
    let (lh, sh) = (link.host_str()?, creds.server.host_str()?);
    let trusted = link.scheme() == creds.server.scheme()
        && link.port_or_known_default() == creds.server.port_or_known_default()
        && (lh == sh || lh.ends_with(&format!(".{sh}")));
    if !trusted {
        return None;
    }
    let org = r.get("org")?.as_str()?;
    Some(SentryRequest {
        api_url: format!(
            "{}/api/0/organizations/{org}/issues/{id}/",
            link.origin().ascii_serialization()
        ),
        token: creds.token,
        canonical: p.url.clone(),
        id: id.to_string(),
    })
}

fn fetch(req: &SentryRequest) -> Option<Value> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        // The token goes only to the checked host: never follow a redirect elsewhere.
        .max_redirects(0)
        .build()
        .into();
    agent
        .get(&req.api_url)
        .header("Authorization", &format!("Bearer {}", req.token))
        .call()
        .ok()?
        .body_mut()
        .read_json()
        .ok()
}

fn fetch_short_id(req: &SentryRequest) -> Option<String> {
    let body = fetch(req)?;
    let short = body.get("shortId")?.as_str()?;
    // Must round-trip as a path segment and through the link parser.
    let ok = !short.is_empty()
        && short
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    ok.then(|| short.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn creds(server: &str) -> Credentials {
        Credentials {
            server: Url::parse(server).unwrap(),
            token: "t".into(),
        }
    }

    #[test]
    fn saas_org_subdomain_is_trusted() {
        let r = sentry_request(
            "https://globex.sentry.io/issues/4567890123/?referrer=slack",
            creds("https://sentry.io"),
        )
        .unwrap();
        assert_eq!(
            r.api_url,
            "https://globex.sentry.io/api/0/organizations/globex/issues/4567890123/"
        );
        assert_eq!(
            r.canonical_with("STOREFRONT-TS-2RX"),
            "https://globex.sentry.io/issues/STOREFRONT-TS-2RX/"
        );
        let r = sentry_request(
            "https://sentry.io/organizations/acme/issues/42/",
            creds("https://sentry.io/"),
        )
        .unwrap();
        assert_eq!(
            r.canonical_with("WEB-1"),
            "https://sentry.io/organizations/acme/issues/WEB-1/"
        );
    }

    #[test]
    fn skips_short_ids_alerts_and_foreign_hosts() {
        let c = || creds("https://sentry.io");
        assert!(sentry_request("https://globex.sentry.io/issues/CORE-CX8/", c()).is_none());
        assert!(sentry_request("https://globex.sentry.io/alerts/rules/x/123/", c()).is_none());
        assert!(
            sentry_request("https://evil.example/organizations/acme/issues/42/", c()).is_none()
        );
        assert!(sentry_request("http://globex.sentry.io/issues/42/", c()).is_none());
        assert!(sentry_request("https://notsentry.io/organizations/a/issues/42/", c()).is_none());
    }

    #[test]
    fn self_hosted_matches_configured_server() {
        let url = "http://sentry.internal:9000/organizations/acme/issues/7/";
        assert!(sentry_request(url, creds("http://sentry.internal:9000")).is_some());
        assert!(sentry_request(url, creds("http://sentry.internal")).is_none());
    }

    #[test]
    fn reads_sentryclirc_sections() {
        let rc = "[defaults]\nurl = https://s.example\n\n[auth]\ntoken= abc \n";
        assert_eq!(ini_value(rc, "auth", "token").as_deref(), Some("abc"));
        assert_eq!(
            ini_value(rc, "defaults", "url").as_deref(),
            Some("https://s.example")
        );
        assert_eq!(ini_value(rc, "auth", "url"), None);
    }
}
