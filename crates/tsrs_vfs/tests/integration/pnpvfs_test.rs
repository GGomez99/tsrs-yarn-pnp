use std::io::{Cursor, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use tsrs_vfs::pnpvfs::PnpVfs;
use tsrs_vfs::{FS, osvfs, vfstest};
use zip::write::SimpleFileOptions;

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(0);

fn archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, contents) in files {
        writer
            .start_file(
                path,
                SimpleFileOptions::default()
                    .last_modified_time(
                        zip::DateTime::from_date_and_time(2023, 1, 2, 3, 4, 6).unwrap(),
                    )
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
        writer.write_all(contents).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[test]
fn reads_and_enumerates_zip_entries() {
    let zip_path = "/project/cache/pkg.zip";
    let base = vfstest::from_map(
        [(
            zip_path,
            archive(&[
                ("node_modules/pkg/index.d.ts", b"export declare const value: 1;"),
                ("package.json", br#"{"name":"pkg"}"#),
            ]),
        )],
        true,
    );
    let fs = PnpVfs::new(base);
    let declaration = format!("{zip_path}/node_modules/pkg/index.d.ts");

    assert!(fs.file_exists(zip_path));
    assert!(fs.directory_exists(zip_path));
    assert!(fs.file_exists(&declaration));
    assert!(!fs.file_exists(&format!("{zip_path}/node_modules/pkg/INDEX.d.ts")));
    assert_eq!(fs.read_file(&declaration).as_deref(), Some("export declare const value: 1;"));
    assert!(fs.directory_exists(&format!("{zip_path}/node_modules/pkg")));
    let file_info = fs.stat(&declaration).unwrap();
    assert_eq!(file_info.size, 30);
    assert_eq!(
        file_info.mod_time,
        Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_672_628_646))
    );
    assert_eq!(fs.get_accessible_entries(zip_path).directories, ["node_modules"]);
    assert_eq!(fs.get_accessible_entries(&format!("{zip_path}/node_modules")).directories, ["pkg"]);
    assert_eq!(
        fs.get_accessible_entries(&format!("{zip_path}/node_modules/pkg")).files,
        ["index.d.ts"]
    );
    assert_eq!(fs.realpath(&declaration), declaration);
}

#[test]
fn falls_back_to_plain_files_and_reports_case_sensitivity() {
    let base = vfstest::from_map(
        [("/project/src/main.ts", "export {};"), ("/project/src/Other.ts", "export {};")],
        false,
    );
    let fs = PnpVfs::new(base);

    assert!(fs.use_case_sensitive_file_names());
    assert!(fs.file_exists("/project/src/main.ts"));
    assert_eq!(fs.read_file("/project/src/main.ts").as_deref(), Some("export {};"));
    assert!(fs.file_exists("/project/src/other.ts"));
    assert!(fs.directory_exists("/project/src"));
}

#[test]
fn malformed_archives_and_unsafe_entries_are_not_exposed() {
    let zip_path = "/project/cache/pkg.zip";
    let base = vfstest::from_map(
        [
            (
                zip_path,
                archive(&[
                    ("../outside.d.ts", b"export declare const escaped: 1;"),
                    ("pkg/../../outside.d.ts", b"export declare const escaped: 2;"),
                    ("pkg/index.d.ts", b"export declare const safe: 1;"),
                ]),
            ),
            ("/project/cache/corrupt.zip", b"not a zip archive".to_vec()),
        ],
        true,
    );
    let fs = PnpVfs::new(base);

    assert!(fs.file_exists(&format!("{zip_path}/pkg/index.d.ts")));
    assert!(!fs.file_exists(&format!("{zip_path}/../outside.d.ts")));
    assert_eq!(fs.get_accessible_entries(zip_path).directories, ["pkg"]);
    assert!(!fs.file_exists("/project/cache/corrupt.zip/missing.ts"));
    assert_eq!(fs.get_accessible_entries("/project/cache/corrupt.zip").files, Vec::<String>::new());
}

#[test]
fn virtual_paths_resolve_without_escaping_their_root() {
    let base = vfstest::from_map(
        [
            (
                "/project/packages/pkg/index.d.ts",
                vfstest::MapFile::from("export declare const value: 1;"),
            ),
            (
                "/project/packages/pkg.zip",
                vfstest::MapFile::from(archive(&[(
                    "pkg/index.d.ts",
                    b"export declare const zipValue: 1;",
                )])),
            ),
            ("/outside/secret.d.ts", vfstest::MapFile::from("export declare const secret: 1;")),
        ],
        true,
    );
    let fs = PnpVfs::new(base);
    let virtual_path = "/project/packages/sub/__virtual__/pkg-virtual-123456/1/pkg/index.d.ts";

    assert!(fs.file_exists(virtual_path));
    assert_eq!(fs.read_file(virtual_path).as_deref(), Some("export declare const value: 1;"));
    assert_eq!(fs.realpath(virtual_path), virtual_path);
    let virtual_zip_path =
        "/project/packages/sub/__virtual__/pkg-virtual-123456/1/pkg.zip/pkg/index.d.ts";
    assert_eq!(
        fs.read_file(virtual_zip_path).as_deref(),
        Some("export declare const zipValue: 1;")
    );
    assert_eq!(fs.realpath(virtual_zip_path), virtual_zip_path);
    assert!(!fs.file_exists("/project/packages/__virtual__/bad/99/outside/secret.d.ts"));
}

#[test]
fn clear_cache_reloads_changed_archives() {
    let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
    let directory = std::env::temp_dir().join(format!("tsrs-pnpvfs-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let zip_file = directory.join("pkg.zip");
    let zip_path = zip_file.to_string_lossy().into_owned();
    let entry_path = format!("{zip_path}/pkg/index.d.ts");
    std::fs::write(&zip_file, archive(&[("pkg/index.d.ts", b"old")])).unwrap();
    let fs = PnpVfs::new(osvfs::fs());

    assert_eq!(fs.read_file(&entry_path).as_deref(), Some("old"));
    std::fs::write(&zip_file, archive(&[("pkg/index.d.ts", b"new")])).unwrap();
    assert_eq!(fs.read_file(&entry_path).as_deref(), Some("old"));
    fs.clear_cache();
    assert_eq!(fs.read_file(&entry_path).as_deref(), Some("new"));

    std::fs::remove_dir_all(directory).unwrap();
}
