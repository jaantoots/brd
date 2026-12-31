//! What GitHub renders, made safe to insert: its sections fold, and its images load.
//!
//! An image in a private repo has an address that lasts minutes and is another each time. Here it
//! goes by one that stays, and is kept once it has been fetched.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use ammonia::{Builder, UrlRelative};
use url::Url;

use super::{diff, repo};
use crate::sources;

const PRIVATE: &str = "private-user-images.githubusercontent.com";
/// Where images were before that.
const PUBLIC: &str = "user-images.githubusercontent.com";
/// Stands for this server while cleaning, which takes what has no host for GitHub's.
const HERE: &str = "https://brd.invalid";
/// How GitHub colours code; the stylesheet has the same names.
const COLOURS: [&str; 10] = [
    "pl-c", "pl-c1", "pl-e", "pl-en", "pl-ent", "pl-k", "pl-s", "pl-s1", "pl-smi", "pl-v",
];

/// Where the images can be had now, by the name they go by here.
static NOW: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Mutex::default);

static CLEANER: LazyLock<Builder<'static>> = LazyLock::new(|| {
    let mut b = Builder::default();
    b.add_tags(["input"])
        .add_tag_attributes("input", ["type", "checked", "disabled"])
        .add_tag_attributes("details", ["open"])
        .add_allowed_classes("span", COLOURS)
        // Beside what it is about, an image is no wider than that.
        .rm_tag_attributes("img", ["height"])
        .set_tag_attribute_value("a", "target", "_blank")
        .set_tag_attribute_value("a", "tabindex", "-1")
        .set_tag_attribute_value("input", "disabled", "")
        .link_rel(Some("noopener noreferrer"))
        .url_schemes(HashSet::from(["http", "https", "mailto"]))
        .url_relative(UrlRelative::RewriteWithBase(
            Url::parse("https://github.com").expect("an address"),
        ))
        .attribute_filter(|_, name, value| match name {
            "src" | "href" => Some(lasting(value)),
            _ => Some(value.into()),
        });
    b
});

pub fn clean(html: &str) -> String {
    // Nothing that was written there is taken for ours.
    let html = html.replace(HERE, "");
    let html = CLEANER.clean(&html).to_string();
    html.replace(&format!("\"{HERE}/"), "\"/")
}

fn lasting(url: &str) -> Cow<'_, str> {
    let of = Url::parse(url).ok();
    let Some(of) =
        of.filter(|u| u.scheme() == "https" && matches!(u.host_str(), Some(PRIVATE | PUBLIC)))
    else {
        return url.into();
    };
    let kind = of.path().rsplit_once('.').map(|(_, k)| k.to_lowercase());
    let Some(kind) = kind.filter(|k| is_image(k)) else {
        return url.into();
    };
    let name = format!("{}.{kind}", diff::sha1(of.path()));
    let mut now = NOW.lock().unwrap_or_else(|e| e.into_inner());
    now.insert(name.clone(), url.into());
    format!("{HERE}/api/images/{name}").into()
}

/// The images in what GitHub rendered, in order: what each says and, when it can be had here, its name.
pub fn images(html: &str) -> Vec<(String, Option<String>)> {
    let html = clean(html);
    // Cleaned, a `<` begins a tag and nothing else, and every value is in double quotes.
    (html.split("<img ").skip(1))
        .map(|tag| {
            let value = |name: &str| {
                let (_, rest) = tag.split_once(&format!("{name}=\""))?;
                rest.split('"').next()
            };
            let says = value("alt").unwrap_or_default();
            let says = [
                ("&lt;", "<"),
                ("&gt;", ">"),
                ("&quot;", "\""),
                ("&amp;", "&"),
            ]
            .iter()
            .fold(says.to_string(), |s, (from, to)| s.replace(from, to));
            let here = value("src").and_then(|s| s.strip_prefix("/api/images/"));
            (says, here.map(String::from))
        })
        .collect()
}

fn is_image(kind: &str) -> bool {
    matches!(kind, "png" | "jpg" | "jpeg" | "gif" | "webp")
}

/// An image by its name here. Not `online`: only if it has been fetched.
pub fn image(name: &str, online: bool) -> Result<Vec<u8>, String> {
    let known = name.split_once('.').is_some_and(|(sha, kind)| {
        sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit()) && is_image(kind)
    });
    if !known {
        return Err("not an image".into());
    }
    let dir: PathBuf = repo::cache().join("images");
    let kept = dir.join(name);
    if let Ok(bytes) = std::fs::read(&kept) {
        return Ok(bytes);
    }
    let now = NOW.lock().unwrap_or_else(|e| e.into_inner());
    let url = now.get(name).filter(|_| online).cloned();
    drop(now);
    let url = url.ok_or("the image isn't here")?;
    // Its address is its own key: no token goes with it.
    let mut res = (sources::agent().get(url).call()).map_err(|e| format!("GitHub: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("GitHub: {}", res.status()));
    }
    let bytes = (res.body_mut().with_config().limit(50 << 20).read_to_vec())
        .map_err(|e| format!("GitHub: {e}"))?;
    // Whole or not at all, as another page can ask for it too.
    let part = dir.join(format!("{name}.{:?}", std::thread::current().id()));
    let _ = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::write(&part, &bytes))
        .and_then(|()| std::fs::rename(&part, &kept));
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_and_tasks_stay_and_scripts_go() {
        let h = clean(
            "<details><summary>Why</summary><p onclick=\"x()\">so</p></details><script>x</script>\
             <a href=\"javascript:x\">a</a><a href=\"/o/r\">b</a><img src=\"x\" onerror=\"y\">\
             <input type=\"checkbox\" checked><span class=\"pl-k evil\">let</span><style>*{}</style>",
        );
        assert!(
            h.contains("<details><summary>Why</summary><p>so</p></details>"),
            "{h}"
        );
        for no in ["script", "onclick", "onerror", "evil", "style"] {
            assert!(!h.contains(no), "{no}: {h}");
        }
        assert!(
            h.contains("https://github.com/o/r") && h.contains("disabled"),
            "{h}"
        );
        assert!(h.contains(r#"<span class="pl-k">"#), "{h}");
    }

    #[test]
    fn images_come_in_order_with_what_they_say() {
        let h = format!(
            r#"<p>a &lt;img src="no"</p><img alt='Before &amp; "after"' src="https://{PRIVATE}/1/a.png?jwt=x">
               <a href="/b"><img src="https://e.com/src=/b.png"></a>"#
        );
        let all = images(&h);
        assert_eq!(all.len(), 2, "{all:?}");
        assert_eq!(all[0].0, r#"Before & "after""#);
        assert!(all[0].1.as_ref().is_some_and(|n| n.ends_with(".png")));
        assert_eq!(all[1], (String::new(), None));
        let old = format!(r#"<img src="https://{PUBLIC}/1/a.png">"#);
        assert!(images(&old)[0].1.is_some());
    }

    #[test]
    fn a_private_image_keeps_its_name() {
        let img = |jwt: &str| {
            clean(&format!(
                r#"<a href="https://{PRIVATE}/1/a.png?jwt={jwt}"><img src="https://{PRIVATE}/1/a.png?jwt={jwt}"></a>"#
            ))
        };
        let h = img("one");
        assert_eq!(h, img("two"));
        assert_eq!(h.matches("\"/api/images/").count(), 2, "{h}");
        let other = clean(
            r#"<img src="https://private-user-images.githubusercontent.com.evil.com/a.png">"#,
        );
        assert!(!other.contains("/api/images"), "{other}");
        assert!(image("../../etc/passwd", true).is_err() && image("a.png", true).is_err());
    }
}
