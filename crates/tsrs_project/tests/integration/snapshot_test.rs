// Port of tsc/internal/project/snapshot_test.go (TestSnapshot). Only the subtests that exercise
// Session.APIUpdate are ported so far.

use std::sync::Arc;

use tsrs_core::collections::new_set_from_items;
use tsrs_core::context::Context;
use tsrs_lsproto as lsproto;
use tsrs_vfs::{FS, bundled, vfstest};

use tsrs_project::filechange::{FileChange, FileChangeKind, FileChangeSummary};
use tsrs_project::parsecache::new_parse_cache;
use tsrs_project::project::new_synthetic_project_id;
use tsrs_project::refcountcache::RefCountCacheOptions;
use tsrs_project::session::{Session, SessionInit, SessionOptions, new_session};
use tsrs_project::snapshot::APISnapshotRequest;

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
