// tsrs-only: `requestfs::for_each_ancestor`, the allocation-free walk that `RequestFileSystem::lookup_path`
// uses, visits the same ancestors as `requestfs::ancestors` and stops when its visitor does.

use tsrs_api::requestfs::{ancestors, for_each_ancestor};

#[test]
fn for_each_ancestor_matches_ancestors() {
    for path in [
        "",
        "/",
        "/a",
        "/a/b/c.ts",
        "/a/b/",
        "/a//b",
        "//a",
        "c://a",
        "//server//a",
        "c:/",
        "c:/a/b",
        "C:\\a\\b",
        "//server/share/a",
        "file:///a/b",
        "a/b",
        "^/untitled/ts-nul-authority/Untitled-1",
    ] {
        let mut visited = Vec::new();
        for_each_ancestor(path, |a| {
            visited.push(a.to_string());
            true
        });
        let expected: Vec<String> = ancestors(path).iter().map(ToString::to_string).collect();
        assert_eq!(visited, expected, "{path}");
    }
}

#[test]
fn for_each_ancestor_stops_when_visit_does() {
    let mut visited = Vec::new();
    for_each_ancestor("/a/b/c", |a| {
        visited.push(a.to_string());
        a != "/a"
    });
    assert_eq!(visited, ["/", "/a"]);
}
