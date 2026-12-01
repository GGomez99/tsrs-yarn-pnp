// Port of tsc/internal/project/snapshot_test.go (TestSnapshot). Only the subtests that exercise
// Session.APIUpdate are ported so far.

use std::sync::Arc;

use tsrs_core::collections::new_set_from_items;
use tsrs_core::context::Context;
use tsrs_lsproto as lsproto;
use tsrs_vfs::{FS, bundled, vfstest};

use tsrs_project::filechange::{FileChange, FileChangeKind, FileChangeSummary};
use tsrs_project::project::new_synthetic_project_id;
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

    snap1.deref();
    snap2.deref();
    session.close();
}
