// Port of tsc/internal/project/snapshot_test.go (TestSnapshot). Only the subtests that exercise
// Session.APIUpdate and idle cleanup are ported so far.

use std::sync::Arc;

use tsrs_core::collections::new_set_from_items;
use tsrs_core::context::Context;
use tsrs_core::tspath::Path;
use tsrs_lsproto as lsproto;
use tsrs_vfs::{FS, bundled, vfstest};

use tsrs_project::dirty::Shared;
use tsrs_project::filechange::{FileChange, FileChangeKind, FileChangeSummary};
use tsrs_project::parsecache::parse_cache_key_for_file;
use tsrs_project::project::{Project, new_synthetic_project_id};
use tsrs_project::session::{Session, SessionInit, SessionOptions, UpdateReason, new_session};
use tsrs_project::snapshot::{APISnapshotRequest, SnapshotChange};

// snapshot_test.go:23
fn setup(files: &[(&str, &str)]) -> Arc<Session> {
    let fs: Arc<dyn FS> = Arc::new(bundled::wrap_fs(Arc::new(vfstest::from_map(
        files.iter().map(|(k, v)| (k.to_string(), vfstest::MapFile::from(v.to_string()))),
        false, /*useCaseSensitiveFileNames*/
    ))));
    new_session(&SessionInit {
        background_ctx: Context::background(),
        options: Arc::new(SessionOptions {
            current_directory: "/".to_string(),
            default_library_path: bundled::lib_path(),
            typings_location: "/home/src/Library/Caches/typescript".to_string(),
            position_encoding: lsproto::PositionEncodingKind::UTF8,
            watch_enabled: false,
            logging_enabled: false,
            ..Default::default()
        }),
        fs,
        client: None,
        logger: None,
        npm_executor: None,
        spawner: None,
        content_mapper_logger: None,
        parse_cache: None,
        content_mapped_parse_cache: None,
    })
}

// snapshot_test.go:154
#[test]
fn failed_api_update_preserves_flushed_host_changes() {
    let session = setup(&[("/a.ts", "export const a = 1;")]);

    let base_snapshot = session.snapshot();
    session.pending_file_changes.lock().unwrap().push(FileChange {
        kind: FileChangeKind::WatchChange,
        uri: lsproto::DocumentUri("file:///a.ts".to_string()),
        ..Default::default()
    });
    let failed_snapshot = session.api_update(
        &Context::background(),
        &FileChangeSummary::default(),
        Some(Arc::new(APISnapshotRequest {
            remove_programs: Some(new_set_from_items([new_synthetic_project_id(1)])),
            ..Default::default()
        })),
    );

    let err = failed_snapshot.err().expect("APIUpdate should fail");
    assert!(err.message.contains("synthetic program not found for removal"), "{}", err.message);
    assert!(!Arc::ptr_eq(&session.snapshot(), &base_snapshot));
    session.close();
}

fn uri(s: &str) -> lsproto::DocumentUri {
    lsproto::DocumentUri(s.to_string())
}

fn same_program(a: &Project, b: &Project) -> bool {
    std::ptr::eq(a.program.unwrap(), b.program.unwrap())
}

// The body of the idle cache clean timer (session.go scheduleIdleCacheClean).
fn clean_idle(session: &Session, ctx: &Context) {
    let _update = session.snapshot_update_mu.lock().unwrap();
    session.cancel_scheduled_snapshot_update();
    let (file_changes, overlays, ata_changes, new_config) = session.flush_changes(ctx);
    let mut change = SnapshotChange::default();
    change.reason = UpdateReason::IdleCleanDiskCache;
    change.file_changes = file_changes;
    change.ata_changes = ata_changes;
    change.new_config = new_config;
    change.clean_file_cache = true;
    session.update_snapshot(ctx, overlays, change);
}

fn idle_clean_disk_cache_change() -> SnapshotChange {
    let mut change = SnapshotChange::default();
    change.reason = UpdateReason::IdleCleanDiskCache;
    change.clean_file_cache = true;
    change
}

// snapshot_test.go:244
#[test]
fn idle_cleanup_releases_unused_configured_projects() {
    const P1_INDEX: &str = "export const a = 1;";
    const P2_INDEX: &str = "export const b = 2;";
    let session = setup(&[
        ("/p1/tsconfig.json", r#"{"extends":"./base.json","files":["index.ts"]}"#),
        ("/p1/base.json", r#"{"compilerOptions":{"noLib":true}}"#),
        ("/p1/index.ts", P1_INDEX),
        ("/p2/tsconfig.json", r#"{"compilerOptions":{"noLib":true},"files":["index.ts"]}"#),
        ("/p2/index.ts", P2_INDEX),
    ]);
    let ctx = Context::background();
    let uri1 = uri("file:///p1/index.ts");
    let uri2 = uri("file:///p2/index.ts");
    let p1_config = Path::from("/p1/tsconfig.json");
    let p2_config = Path::from("/p2/tsconfig.json");
    session.did_open_file(
        &ctx,
        uri1.clone(),
        1,
        P1_INDEX.to_string(),
        lsproto::LanguageKind::TYPE_SCRIPT,
    );
    session.did_open_file(
        &ctx,
        uri2.clone(),
        1,
        P2_INDEX.to_string(),
        lsproto::LanguageKind::TYPE_SCRIPT,
    );
    session.wait_for_background_tasks();
    let snapshot = session.snapshot();
    let project1 = snapshot.project_collection.configured_project(&p1_config).unwrap();
    let project2 = snapshot.project_collection.configured_project(&p2_config).unwrap();
    let file1 = project1.program.unwrap().get_source_file("/p1/index.ts").unwrap();
    let key1 = parse_cache_key_for_file(file1);
    assert!(session.snapshot_host().parse_cache.has(&key1));

    session.did_close_file(&ctx, uri1.clone());
    session.wait_for_background_tasks();
    let closed_project1 =
        session.snapshot().project_collection.configured_project(&p1_config).unwrap();
    assert!(same_program(&closed_project1, &project1));

    // Reopening during the grace period should reuse the program.
    session.did_open_file(
        &ctx,
        uri1.clone(),
        1,
        P1_INDEX.to_string(),
        lsproto::LanguageKind::TYPE_SCRIPT,
    );
    let reopened_project1 =
        session.snapshot().project_collection.configured_project(&p1_config).unwrap();
    assert!(same_program(&reopened_project1, &project1));
    session.did_close_file(&ctx, uri1.clone());
    session.wait_for_background_tasks();

    let retained_snapshot = session.snapshot();
    session.snapshot_host().retain_snapshot(&retained_snapshot);
    clean_idle(&session, &ctx);
    session.wait_for_background_tasks();
    let snapshot = session.snapshot();
    assert!(snapshot.project_collection.configured_project(&p1_config).is_none());
    assert!(snapshot.config_file_registry.get_config(&p1_config).is_none());
    assert!(snapshot.fs.cache_files.get(&Path::from("/p1/index.ts")).is_none());
    let retained_project2 = snapshot.project_collection.configured_project(&p2_config).unwrap();
    assert!(same_program(&retained_project2, &project2));
    assert!(
        session.snapshot_host().parse_cache.has(&key1),
        "an in-flight snapshot must keep its source files alive"
    );
    retained_snapshot.deref();
    assert!(!session.snapshot_host().parse_cache.has(&key1));
    assert!(
        session
            .snapshot_host()
            .extended_config_cache
            .entries
            .load(&Path::from("/p1/base.json"))
            .is_none()
    );
    assert_eq!(session.snapshot_host().program_counter.len(), 1);

    session.did_close_file(&ctx, uri2);
    clean_idle(&session, &ctx);
    session.wait_for_background_tasks();
    assert_eq!(session.snapshot().project_collection.projects().len(), 0);
    assert!(session.snapshot().config_file_registry.get_config(&p2_config).is_none());
    assert_eq!(session.snapshot().fs.cache_files.len(), 0);
    assert_eq!(session.snapshot_host().program_counter.len(), 0);

    session.did_open_file(&ctx, uri1, 2, P1_INDEX.to_string(), lsproto::LanguageKind::TYPE_SCRIPT);
    assert!(session.snapshot().project_collection.configured_project(&p1_config).is_some());
    session.close();
}

// Not in Go, where the collector frees what nothing reaches. A snapshot build freezes the compiler host of each
// project it rebuilds, and the host keeps the build's file-system builder as long as the program lives: the builder
// must not keep a file that the same build dropped from the cache.
#[test]
fn rebuilt_project_host_does_not_keep_files_its_build_swept_from_the_cache() {
    const INDEX: &str = "import \"./old\";";
    const SECOND: &str = "export const second = 2;";
    let old = "export const old = 1;\n".repeat(64);
    let session = setup(&[
        (
            "/b/tsconfig.json",
            r#"{"compilerOptions":{"noLib":true},"files":["index.ts","second.ts"]}"#,
        ),
        ("/b/index.ts", INDEX),
        ("/b/second.ts", SECOND),
        ("/b/old.ts", &old),
    ]);
    let ctx = Context::background();
    let index = uri("file:///b/index.ts");
    let old_path = Path::from("/b/old.ts");
    session.did_open_file(
        &ctx,
        index.clone(),
        1,
        INDEX.to_string(),
        lsproto::LanguageKind::TYPE_SCRIPT,
    );
    session.wait_for_background_tasks();
    let cached_old = Arc::downgrade(
        session.snapshot().fs.cache_files.get(&old_path).expect("old.ts is read from disk").arc(),
    );

    // One snapshot: the edit drops old.ts from b's program, and opening second.ts rebuilds b and sweeps the cache.
    session.did_change_file(
        &ctx,
        index,
        2,
        vec![lsproto::TextDocumentContentChangePartialOrWholeDocument {
            whole_document: Some(lsproto::TextDocumentContentChangeWholeDocument {
                text: "export {};".to_string(),
            }),
            ..Default::default()
        }],
    );
    session.did_open_file(
        &ctx,
        uri("file:///b/second.ts"),
        1,
        SECOND.to_string(),
        lsproto::LanguageKind::TYPE_SCRIPT,
    );
    session.wait_for_background_tasks();

    let snapshot = session.snapshot();
    let project =
        snapshot.project_collection.configured_project(&Path::from("/b/tsconfig.json")).unwrap();
    assert!(project.program.unwrap().get_source_file("/b/old.ts").is_none());
    assert!(snapshot.fs.cache_files.get(&old_path).is_none(), "the rebuild sweeps old.ts");
    assert!(
        cached_old.upgrade().is_none(),
        "the rebuilt project's compiler host must not keep the swept old.ts"
    );
    drop(project);
    session.close();
}

// snapshot_test.go:327
#[test]
fn idle_cleanup_retains_api_projects_and_files() {
    for open_project in [false, true] {
        let session = setup(&[
            ("/p1/tsconfig.json", r#"{"compilerOptions":{"noLib":true},"files":["index.ts"]}"#),
            ("/p1/index.ts", "export const a = 1;"),
        ]);
        let mut request = APISnapshotRequest::default();
        if open_project {
            request.open_projects = Some(new_set_from_items(["/p1/tsconfig.json".to_string()]));
        } else {
            request.open_files = Some(
                std::iter::once((Path::from("/p1/index.ts"), "/p1/index.ts".to_string())).collect(),
            );
        }
        let snapshot = session
            .api_update(
                &Context::background(),
                &FileChangeSummary::default(),
                Some(Arc::new(request)),
            )
            .unwrap();
        snapshot.deref();
        session.wait_for_background_tasks();
        let p1_config = Path::from("/p1/tsconfig.json");
        let project = session.snapshot().project_collection.configured_project(&p1_config).unwrap();
        session.update_snapshot(
            &Context::background(),
            session.snapshot().overlays(),
            idle_clean_disk_cache_change(),
        );
        let retained =
            session.snapshot().project_collection.configured_project(&p1_config).unwrap();
        assert!(Shared::ptr_eq(&retained, &project), "openProject={open_project}");
        session.close();
    }
}

// snapshot_test.go:360
#[test]
fn idle_cleanup_retains_referenced_projects() {
    const APP_INDEX: &str = r#"import { value } from "../lib"; export { value };"#;
    const LIB_INDEX: &str = "export const value = 1;";
    let session = setup(&[
        (
            "/app/tsconfig.json",
            r#"{"compilerOptions":{"noLib":true},"files":["index.ts"],"references":[{"path":"../lib"}]}"#,
        ),
        ("/app/index.ts", APP_INDEX),
        (
            "/lib/tsconfig.json",
            r#"{"compilerOptions":{"noLib":true,"composite":true},"files":["index.ts"]}"#,
        ),
        ("/lib/index.ts", LIB_INDEX),
    ]);
    let ctx = Context::background();
    let app_uri = uri("file:///app/index.ts");
    let lib_uri = uri("file:///lib/index.ts");
    let app_config = Path::from("/app/tsconfig.json");
    let lib_config = Path::from("/lib/tsconfig.json");
    session.did_open_file(
        &ctx,
        lib_uri.clone(),
        1,
        LIB_INDEX.to_string(),
        lsproto::LanguageKind::TYPE_SCRIPT,
    );
    session.did_open_file(
        &ctx,
        app_uri,
        1,
        APP_INDEX.to_string(),
        lsproto::LanguageKind::TYPE_SCRIPT,
    );
    session.wait_for_background_tasks();
    let app_project =
        session.snapshot().project_collection.configured_project(&app_config).unwrap();
    let lib_project =
        session.snapshot().project_collection.configured_project(&lib_config).unwrap();
    session.did_close_file(&ctx, lib_uri);
    session.wait_for_background_tasks();
    session.update_snapshot(&ctx, session.snapshot().overlays(), idle_clean_disk_cache_change());
    assert!(Shared::ptr_eq(
        &session.snapshot().project_collection.configured_project(&app_config).unwrap(),
        &app_project
    ));
    assert!(Shared::ptr_eq(
        &session.snapshot().project_collection.configured_project(&lib_config).unwrap(),
        &lib_project
    ));
    assert!(session.snapshot().config_file_registry.get_config(&lib_config).is_some());
    session.close();
}

#[test]
fn api_close_projects_evicts_unused_cached_disk_files() {
    let session = setup(&[
        ("/shared/common.ts", "export const shared = 1;"),
        ("/pkg-a/tsconfig.json", r#"{ "compilerOptions": { "noLib": true } }"#),
        (
            "/pkg-a/src/a.ts",
            "import { shared } from '../../shared/common'; export const a = shared;",
        ),
        ("/pkg-b/tsconfig.json", r#"{ "compilerOptions": { "noLib": true } }"#),
        (
            "/pkg-b/src/b.ts",
            "import { shared } from '../../shared/common'; export const b = shared;",
        ),
    ]);

    let snap1 = session
        .api_update(
            &Context::background(),
            &FileChangeSummary::default(),
            Some(Arc::new(APISnapshotRequest {
                open_projects: Some(new_set_from_items(["/pkg-a/tsconfig.json".to_string()])),
                ..Default::default()
            })),
        )
        .expect("opening pkg-a should succeed");
    assert!(snap1.has_cached_disk_file("/pkg-a/src/a.ts"));
    assert!(snap1.has_cached_disk_file("/shared/common.ts"));

    let snap2 = session
        .api_update(
            &Context::background(),
            &FileChangeSummary::default(),
            Some(Arc::new(APISnapshotRequest {
                close_projects: Some(new_set_from_items([tsrs_core::tspath::Path::from(
                    "/pkg-a/tsconfig.json",
                )])),
                open_projects: Some(new_set_from_items(["/pkg-b/tsconfig.json".to_string()])),
                ..Default::default()
            })),
        )
        .expect("switching from pkg-a to pkg-b should succeed");
    assert!(snap2.has_cached_disk_file("/pkg-b/src/b.ts"));
    assert!(snap2.has_cached_disk_file("/shared/common.ts"));
    assert!(
        !snap2.has_cached_disk_file("/pkg-a/src/a.ts"),
        "closing pkg-a should evict cached disk files only referenced by pkg-a"
    );

    snap1.deref();
    snap2.deref();
    session.close();
}

#[test]
fn api_close_projects_evicts_closed_config_and_retains_shared_configs() {
    let session = setup(&[
        ("/base/tsconfig.base.json", r#"{ "compilerOptions": { "noLib": true, "strict": true } }"#),
        (
            "/ref/tsconfig.json",
            r#"{ "extends": "../base/tsconfig.base.json", "compilerOptions": { "composite": true }, "files": ["index.ts"] }"#,
        ),
        ("/ref/index.ts", "export const refVal: number = 1;"),
        (
            "/pkg-a/tsconfig.json",
            r#"{ "extends": "../base/tsconfig.base.json", "references": [{ "path": "../ref" }] }"#,
        ),
        ("/pkg-a/src/a.ts", "import { refVal } from '../../ref'; export const a: number = refVal;"),
        (
            "/pkg-b/tsconfig.json",
            r#"{ "extends": "../base/tsconfig.base.json", "references": [{ "path": "../ref" }] }"#,
        ),
        ("/pkg-b/src/b.ts", "import { refVal } from '../../ref'; export const b: number = refVal;"),
    ]);

    let base_config = Path::from("/base/tsconfig.base.json");
    let ref_config = Path::from("/ref/tsconfig.json");
    let pkg_a_config = Path::from("/pkg-a/tsconfig.json");
    let pkg_b_config = Path::from("/pkg-b/tsconfig.json");

    let snap1 = session
        .api_update(
            &Context::background(),
            &FileChangeSummary::default(),
            Some(Arc::new(APISnapshotRequest {
                open_projects: Some(new_set_from_items([
                    "/pkg-a/tsconfig.json".to_string(),
                    "/pkg-b/tsconfig.json".to_string(),
                ])),
                ..Default::default()
            })),
        )
        .expect("opening pkg-a and pkg-b should succeed");
    assert!(snap1.config_file_registry.get_config(&pkg_a_config).is_some());
    assert!(snap1.config_file_registry.get_config(&pkg_b_config).is_some());
    assert!(snap1.config_file_registry.get_config(&ref_config).is_some());

    let snap2 = session
        .api_update(
            &Context::background(),
            &FileChangeSummary::default(),
            Some(Arc::new(APISnapshotRequest {
                close_projects: Some(new_set_from_items([pkg_a_config.clone()])),
                ..Default::default()
            })),
        )
        .expect("closing pkg-a should succeed");

    assert!(
        snap2.config_file_registry.get_config(&pkg_a_config).is_none(),
        "closing pkg-a should evict pkg-a's config from the registry"
    );
    assert!(
        !snap2.has_cached_disk_file("/pkg-a/src/a.ts"),
        "closing pkg-a should evict files owned solely by pkg-a"
    );
    assert!(
        snap2.config_file_registry.get_config(&pkg_b_config).is_some(),
        "still-open pkg-b's config must remain in the registry"
    );
    assert!(
        snap2.config_file_registry.get_config(&ref_config).is_some(),
        "shared project-reference config must remain while pkg-b is open"
    );
    assert!(
        snap2.has_cached_disk_file("/ref/index.ts"),
        "shared project-reference source file must remain cached while pkg-b is open"
    );
    assert!(snap2.has_cached_disk_file("/pkg-b/src/b.ts"));

    let mut pkg_a_tracked = false;
    let mut base_retains_pkg_b = false;
    snap2.config_file_registry.for_each_test_config_entry(|path, entry| {
        if path == &pkg_a_config {
            pkg_a_tracked = true;
        }
        if path == &base_config {
            base_retains_pkg_b = entry.retaining_configs.contains(&pkg_b_config);
        }
    });
    assert!(!pkg_a_tracked, "closed pkg-a config entry should be removed from registry");
    assert!(
        base_retains_pkg_b,
        "shared extended base config must remain retained by still-open pkg-b"
    );

    let pkg_b_program = snap2
        .project_collection
        .configured_project(&pkg_b_config)
        .expect("pkg-b project should stay open")
        .program
        .expect("pkg-b program should be built");
    assert!(
        pkg_b_program.get_semantic_diagnostics(&Context::background(), None).is_empty(),
        "still-open pkg-b should have no diagnostics after closing pkg-a"
    );

    snap1.deref();
    snap2.deref();
    session.close();
}

#[test]
fn api_close_projects_then_reopen_rewarms_cache_with_identical_results() {
    let session = setup(&[
        ("/base/tsconfig.base.json", r#"{ "compilerOptions": { "noLib": true, "strict": true } }"#),
        ("/pkg-a/tsconfig.json", r#"{ "extends": "../base/tsconfig.base.json" }"#),
        ("/pkg-a/src/a.ts", r#"export const bad: number = "not-a-number";"#),
    ]);

    let pkg_a_config = Path::from("/pkg-a/tsconfig.json");
    let ctx = Context::background();

    let collect_results =
        |snap: &tsrs_project::snapshot::Snapshot| -> (Vec<String>, Vec<(i32, String)>) {
            let program = snap
                .project_collection
                .configured_project(&pkg_a_config)
                .expect("pkg-a should be open")
                .program
                .expect("pkg-a program should be built");
            let files: Vec<String> =
                program.source_files().iter().map(|f| f.file_name().to_string()).collect();
            let diags: Vec<(i32, String)> = program
                .get_semantic_diagnostics(&ctx, None)
                .iter()
                .map(|d| (d.code(), d.message_text().to_string()))
                .collect();
            (files, diags)
        };

    let snap1 = session
        .api_update(
            &ctx,
            &FileChangeSummary::default(),
            Some(Arc::new(APISnapshotRequest {
                open_projects: Some(new_set_from_items(["/pkg-a/tsconfig.json".to_string()])),
                ..Default::default()
            })),
        )
        .expect("initial open should succeed");
    assert!(snap1.has_cached_disk_file("/pkg-a/src/a.ts"));
    assert!(snap1.config_file_registry.get_config(&pkg_a_config).is_some());
    let (files_before, diags_before) = collect_results(&snap1);
    assert!(
        diags_before.iter().any(|(code, _)| *code == 2322),
        "expected TS2322 diagnostic before close, got {diags_before:?}"
    );

    let snap2 = session
        .api_update(
            &ctx,
            &FileChangeSummary::default(),
            Some(Arc::new(APISnapshotRequest {
                close_projects: Some(new_set_from_items([pkg_a_config.clone()])),
                ..Default::default()
            })),
        )
        .expect("closing pkg-a should succeed");
    assert!(!snap2.has_cached_disk_file("/pkg-a/src/a.ts"));
    assert!(snap2.config_file_registry.get_config(&pkg_a_config).is_none());
    snap1.deref();

    let snap3 = session
        .api_update(
            &ctx,
            &FileChangeSummary::default(),
            Some(Arc::new(APISnapshotRequest {
                open_projects: Some(new_set_from_items(["/pkg-a/tsconfig.json".to_string()])),
                ..Default::default()
            })),
        )
        .expect("reopening pkg-a should succeed");
    assert!(
        snap3.has_cached_disk_file("/pkg-a/src/a.ts"),
        "reopening pkg-a should re-warm the disk file cache"
    );
    assert!(
        snap3.config_file_registry.get_config(&pkg_a_config).is_some(),
        "reopening pkg-a should reload its config into the registry"
    );
    let (files_after, diags_after) = collect_results(&snap3);
    assert_eq!(files_after, files_before);
    assert_eq!(diags_after, diags_before);

    snap2.deref();
    snap3.deref();
    session.close();
}
