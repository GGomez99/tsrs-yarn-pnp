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
use tsrs_project::parsecache::{new_parse_cache, parse_cache_key_for_file};
use tsrs_project::project::{Project, new_synthetic_project_id};
use tsrs_project::refcountcache::RefCountCacheOptions;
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
        pnp_api: None,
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
        ("/pkg-a/src/a.ts", "import { shared } from '../../shared/common'; export const a = shared;"),
        ("/pkg-b/tsconfig.json", r#"{ "compilerOptions": { "noLib": true } }"#),
        ("/pkg-b/src/b.ts", "import { shared } from '../../shared/common'; export const b = shared;"),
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
                close_projects: Some(new_set_from_items([
                    tsrs_core::tspath::Path::from("/pkg-a/tsconfig.json"),
                ])),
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

    assert!(
        snap1.config_file_registry.get_config(&tsrs_core::tspath::Path::from("/pkg-a/tsconfig.json")).is_some(),
        "pkg-a config should be registered while open"
    );
    assert!(
        snap2.config_file_registry.get_config(&tsrs_core::tspath::Path::from("/pkg-a/tsconfig.json")).is_none(),
        "closing pkg-a should clean up its entry from config_file_registry"
    );

    snap1.deref();
    snap2.deref();
    session.close();
}

#[test]
fn deduplicated_package_subfiles_are_released_from_parse_cache() {
    let parse_cache = Arc::new(new_parse_cache(RefCountCacheOptions::default()));
    let files: &[(&str, &str)] = &[
        (
            "/app/tsconfig.json",
            r#"{ "compilerOptions": { "noLib": true, "module": "esnext", "moduleResolution": "bundler" } }"#,
        ),
        (
            "/app/src/index.ts",
            "import { a } from 'dup-lib';
import { useOther } from '../other';
export const both = [a, useOther()];
",
        ),
        ("/app/other/index.ts", "import { a } from 'dup-lib';
export const useOther = () => a;
"),
        (
            "/app/node_modules/dup-lib/package.json",
            r#"{ "name": "dup-lib", "version": "1.0.0", "types": "index.d.ts" }"#,
        ),
        ("/app/node_modules/dup-lib/index.d.ts", "export * from './sub1';
export * from './sub2';
"),
        ("/app/node_modules/dup-lib/sub1.d.ts", "export declare const a: number;
"),
        ("/app/node_modules/dup-lib/sub2.d.ts", "export declare const b: string;
"),
        (
            "/app/other/node_modules/dup-lib/package.json",
            r#"{ "name": "dup-lib", "version": "1.0.0", "types": "index.d.ts" }"#,
        ),
        (
            "/app/other/node_modules/dup-lib/index.d.ts",
            "export * from './sub1';
export * from './sub2';
",
        ),
        ("/app/other/node_modules/dup-lib/sub1.d.ts", "export declare const a: number;
"),
        ("/app/other/node_modules/dup-lib/sub2.d.ts", "export declare const b: string;
"),
    ];
    let fs: Arc<dyn FS> = Arc::new(bundled::wrap_fs(Arc::new(vfstest::from_map(
        files.iter().map(|(k, v)| (k.to_string(), vfstest::MapFile::from(v.to_string()))),
        false,
    ))));
    let session = new_session(&SessionInit {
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
        pnp_api: None,
        client: None,
        logger: None,
        npm_executor: None,
        spawner: None,
        content_mapper_logger: None,
        parse_cache: Some(Arc::clone(&parse_cache)),
        content_mapped_parse_cache: None,
    });

    let snap1 = session
        .api_update(
            &Context::background(),
            &FileChangeSummary::default(),
            Some(Arc::new(APISnapshotRequest {
                open_projects: Some(new_set_from_items(["/app/tsconfig.json".to_string()])),
                ..Default::default()
            })),
        )
        .expect("opening /app/tsconfig.json should succeed");
    let program = snap1
        .project_collection
        .projects()
        .into_iter()
        .find_map(|p| p.get_program())
        .expect("project should have a program");
    assert!(
        program.duplicate_source_files().len() >= 3,
        "expected deduplicated package index.d.ts plus its transitive sub1.d.ts/sub2.d.ts in duplicate_source_files, got {}",
        program.duplicate_source_files().len()
    );
    assert!(parse_cache.len() > 0, "expected parsed files in parse_cache while project is open");

    let snap2 = session
        .api_update(
            &Context::background(),
            &FileChangeSummary::default(),
            Some(Arc::new(APISnapshotRequest {
                close_projects: Some(new_set_from_items([tsrs_core::tspath::Path::from(
                    "/app/tsconfig.json",
                )])),
                ..Default::default()
            })),
        )
        .expect("closing /app/tsconfig.json should succeed");

    snap1.deref();
    snap2.deref();
    session.close();

    assert_eq!(
        parse_cache.len(),
        0,
        "all parse-cache entries (including transitive sub-files of deduplicated packages) must be released when snapshots are disposed"
    );
}

#[test]
fn config_file_regions_are_freed_after_close_and_snapshot_release() {
    let files: &[(&str, &str)] = &[
        (
            "/node_modules/@acme/tsconfig/package.json",
            r#"{ "name": "@acme/tsconfig", "version": "1.0.0" }"#,
        ),
        (
            "/node_modules/@acme/tsconfig/base.json",
            r#"{ "compilerOptions": { "noLib": true, "strict": true } }"#,
        ),
        (
            "/lib/tsconfig.json",
            r#"{ "extends": "@acme/tsconfig/base.json", "compilerOptions": { "composite": true } }"#,
        ),
        ("/lib/index.ts", "export const libVal: number = 42;\n"),
        (
            "/app/tsconfig.json",
            r#"{ "extends": "@acme/tsconfig/base.json", "references": [{ "path": "../lib" }] }"#,
        ),
        ("/app/index.ts", "import { libVal } from '../lib';\nexport const appVal = libVal + 1;\n"),
    ];
    let fs: Arc<dyn FS> = Arc::new(bundled::wrap_fs(Arc::new(vfstest::from_map(
        files.iter().map(|(k, v)| (k.to_string(), vfstest::MapFile::from(v.to_string()))),
        false,
    ))));
    let session = new_session(&SessionInit {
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
        pnp_api: None,
        client: None,
        logger: None,
        npm_executor: None,
        spawner: None,
        content_mapper_logger: None,
        parse_cache: None,
        content_mapped_parse_cache: None,
    });

    let snap1 = session
        .api_update(
            &Context::background(),
            &FileChangeSummary::default(),
            Some(Arc::new(APISnapshotRequest {
                open_projects: Some(new_set_from_items(["/app/tsconfig.json".to_string()])),
                ..Default::default()
            })),
        )
        .expect("opening /app/tsconfig.json should succeed");

    let program = snap1
        .project_collection
        .projects()
        .into_iter()
        .find_map(|p| p.get_program())
        .expect("project should have a program");
    let root_config_addr = program.command_line().addr();
    let ref_config_addr = program
        .get_resolved_project_references()
        .into_iter()
        .flatten()
        .next()
        .expect("expected resolved project reference /lib/tsconfig.json")
        .addr();

    let root_freed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ref_freed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let root_region = tsrs_core::arena::Region::containing(root_config_addr)
            .expect("root ParsedCommandLine should live in a ConfigFileEntry Region, not ThreadArena");
        let flag = Arc::clone(&root_freed);
        root_region.on_free(Box::new(move || {
            // Synchronizes with the assertion load after snap1/snap2/session drop.
            flag.store(true, std::sync::atomic::Ordering::Release);
        }));
        let ref_region = tsrs_core::arena::Region::containing(ref_config_addr)
            .expect("referenced ParsedCommandLine should live in a ConfigFileEntry Region, not ThreadArena");
        let flag = Arc::clone(&ref_freed);
        ref_region.on_free(Box::new(move || {
            // Synchronizes with the assertion load after snap1/snap2/session drop.
            flag.store(true, std::sync::atomic::Ordering::Release);
        }));
    }

    // Closing /app/tsconfig.json evicts its configs from snap2's registry, while snap1's
    // ProgramOwner keeps their regions alive as long as snap1 is retained.
    let snap2 = session
        .api_update(
            &Context::background(),
            &FileChangeSummary::default(),
            Some(Arc::new(APISnapshotRequest {
                close_projects: Some(new_set_from_items([tsrs_core::tspath::Path::from(
                    "/app/tsconfig.json",
                )])),
                ..Default::default()
            })),
        )
        .expect("closing /app/tsconfig.json should succeed");
    assert!(snap2.config_file_registry.get_config(&tsrs_core::tspath::Path::from("/app/tsconfig.json")).is_none());
    assert!(snap2.config_file_registry.get_config(&tsrs_core::tspath::Path::from("/lib/tsconfig.json")).is_none());
    assert_eq!(
        program.command_line().file_names().len(),
        1,
        "snap1's Program must still read its config safely after snap2 evicted the registry entry"
    );
    assert!(!root_freed.load(std::sync::atomic::Ordering::Acquire));
    assert!(!ref_freed.load(std::sync::atomic::Ordering::Acquire));

    snap1.deref();
    drop(snap1);
    snap2.deref();
    drop(snap2);
    session.close();

    assert!(
        root_freed.load(std::sync::atomic::Ordering::Acquire),
        "root config Region must be freed once all snapshots referencing it are released"
    );
    assert!(
        ref_freed.load(std::sync::atomic::Ordering::Acquire),
        "referenced config Region must be freed once all snapshots referencing it are released"
    );
}
