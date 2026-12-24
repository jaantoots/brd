use super::*;

/// Path, old path, status, lines added and removed, then the ids: as phunk printed them.
fn told(files: &[FileDiff]) -> String {
    let line = |f: &FileDiff| {
        let (add, del) = (f.additions.to_string(), f.deletions.to_string());
        let head = [
            f.path.as_str(),
            f.old_path.as_deref().unwrap_or_default(),
            f.status.name(),
            &add,
            &del,
        ];
        let all: Vec<&str> = head.into_iter().chain(f.ids()).collect();
        all.join("\t")
    };
    files.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// Marks made in phunk hold only while both give a line the same id. Has lines alike, a quoted
/// path, invalid UTF-8, a rename, modes, a binary and files without a last newline.
#[test]
fn ids_are_those_of_phunk() {
    let diff = String::from_utf8_lossy(include_bytes!("testdata/odd.diff"));
    let ids = include_str!("testdata/odd.ids");
    assert_eq!(told(&parse(&diff).unwrap()), ids);
}

fn of(hunks: &str) -> FileDiff {
    let text = format!("diff --git a/f b/f\n--- a/f\n+++ b/f\n{hunks}");
    parse(&text).unwrap().remove(0)
}

#[test]
fn a_moved_hunk_keeps_its_ids() {
    let a = of("@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n");
    let b = of("@@ -40,3 +50,4 @@ moved\n a\n-b\n+B\n c\n+new\n");
    let (a, b): (Vec<_>, Vec<_>) = (a.ids().collect(), b.ids().collect());
    assert_eq!(a[..], b[..2]);
    assert_eq!(b.len(), 3);
}

#[test]
fn an_edited_line_is_new_with_its_neighbours() {
    let of = |mid: &str| of(&format!("@@ -0,0 +1,5 @@\n+a\n+b\n+{mid}\n+d\n+e\n"));
    let (a, b) = (of("c"), of("C"));
    let same: Vec<bool> = a.ids().zip(b.ids()).map(|(a, b)| a == b).collect();
    assert_eq!(same, [true, false, false, false, true]);
}

#[test]
fn a_removed_line_can_look_like_a_header() {
    let f = of("@@ -1,2 +1,1 @@\n--- a/x\n-diff --git a/x b/x\n+++ b/x\n");
    let texts: Vec<_> = f.hunks[0].lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts, ["-- a/x", "diff --git a/x b/x", "++ b/x"]);
}
