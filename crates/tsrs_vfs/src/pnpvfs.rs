use std::io::{Cursor, Read};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use rustc_hash::{FxHashMap, FxHashSet};
use tsrs_core::tspath;
use zip::ZipArchive;

use crate::{Entries, FS, FileInfo, FileMode};

/// A filesystem overlay that reads files from Yarn Plug'n'Play zip archives.
pub struct PnpVfs<F: FS> {
    fs: F,
    zip_cache: Mutex<FxHashMap<String, Arc<ZipArchiveData>>>,
}

impl<F: FS> PnpVfs<F> {
    pub fn new(fs: F) -> Self {
        Self { fs, zip_cache: Mutex::new(FxHashMap::default()) }
    }

    /// Drops cached archives so later reads observe the current archive contents.
    pub fn clear_cache(&self) {
        self.zip_cache.lock().unwrap().clear();
    }

    fn load_archive(&self, path: &str) -> Option<Arc<ZipArchiveData>> {
        let mut cache = self.zip_cache.lock().unwrap();
        if let Some(archive) = cache.get(path) {
            return Some(Arc::clone(archive));
        }

        let archive = Arc::new(ZipArchiveData::new(self.fs.read_file_bytes(path)?)?);
        cache.insert(path.to_string(), Arc::clone(&archive));
        Some(archive)
    }

    fn zip_location(&self, path: &str) -> Result<Option<ZipLocation>, ()> {
        if !is_zip_path(path) {
            return Ok(None);
        }

        let (zip_path, internal_path) = split_zip_path(path);
        let Some(internal_path) = normalize_internal_path(internal_path) else {
            return Err(());
        };
        let zip_path = tspath::normalize_path(zip_path);
        let Some(archive) = self.load_archive(&zip_path) else {
            return Ok(None);
        };

        Ok(Some(ZipLocation { zip_path, internal_path, archive }))
    }
}

impl<F: FS> FS for PnpVfs<F> {
    fn use_case_sensitive_file_names(&self) -> bool {
        true
    }

    fn file_exists(&self, path: &str) -> bool {
        let (path, _) = resolve_virtual(path);
        if is_zip_archive_path(&path) {
            return self.fs.file_exists(&path);
        }
        match self.zip_location(&path) {
            Ok(Some(location)) => location.archive.file_exists(&location.internal_path),
            Ok(None) => self.fs.file_exists(&path),
            Err(()) => false,
        }
    }

    fn read_file(&self, path: &str) -> Option<String> {
        let (path, _) = resolve_virtual(path);
        match self.zip_location(&path) {
            Ok(Some(location)) => location
                .archive
                .read_file(&location.internal_path)
                .map(crate::internal::decode_bytes),
            Ok(None) => self.fs.read_file(&path),
            Err(()) => None,
        }
    }

    fn read_file_bytes(&self, path: &str) -> Option<Vec<u8>> {
        let (path, _) = resolve_virtual(path);
        match self.zip_location(&path) {
            Ok(Some(location)) => location.archive.read_file(&location.internal_path),
            Ok(None) => self.fs.read_file_bytes(&path),
            Err(()) => None,
        }
    }

    fn write_file(&self, path: &str, data: &str) -> Result<(), String> {
        let (path, _) = resolve_virtual(path);
        match self.zip_location(&path) {
            Ok(Some(_)) => panic!("cannot write to zip file"),
            Ok(None) => self.fs.write_file(&path, data),
            Err(()) => Err("invalid zip path".to_string()),
        }
    }

    fn append_file(&self, path: &str, data: &str) -> Result<(), String> {
        let (path, _) = resolve_virtual(path);
        match self.zip_location(&path) {
            Ok(Some(_)) => panic!("cannot append to zip file"),
            Ok(None) => self.fs.append_file(&path, data),
            Err(()) => Err("invalid zip path".to_string()),
        }
    }

    fn remove(&self, path: &str) -> Result<(), String> {
        let (path, _) = resolve_virtual(path);
        match self.zip_location(&path) {
            Ok(Some(_)) => Err("cannot remove files from a zip archive".to_string()),
            Ok(None) => self.fs.remove(&path),
            Err(()) => Err("invalid zip path".to_string()),
        }
    }

    fn chtimes(&self, path: &str, a_time: SystemTime, m_time: SystemTime) -> Result<(), String> {
        let (path, _) = resolve_virtual(path);
        match self.zip_location(&path) {
            Ok(Some(_)) => Err("cannot change times in a zip archive".to_string()),
            Ok(None) => self.fs.chtimes(&path, a_time, m_time),
            Err(()) => Err("invalid zip path".to_string()),
        }
    }

    fn directory_exists(&self, path: &str) -> bool {
        let (path, _) = resolve_virtual(path);
        if is_zip_archive_path(&path) {
            return self.fs.file_exists(&path);
        }
        match self.zip_location(&path) {
            Ok(Some(location)) => location.archive.directory_exists(&location.internal_path),
            Ok(None) => self.fs.directory_exists(&path),
            Err(()) => false,
        }
    }

    fn get_accessible_entries(&self, path: &str) -> Entries {
        let (path, _) = resolve_virtual(path);
        match self.zip_location(&path) {
            Ok(Some(location)) => location.archive.get_accessible_entries(&location.internal_path),
            Ok(None) => self.fs.get_accessible_entries(&path),
            Err(()) => Entries::default(),
        }
    }

    fn stat(&self, path: &str) -> Option<FileInfo> {
        let (path, _) = resolve_virtual(path);
        match self.zip_location(&path) {
            Ok(Some(location)) => {
                location.archive.stat(&location.internal_path, &location.zip_path)
            }
            Ok(None) => self.fs.stat(&path),
            Err(()) => None,
        }
    }

    fn realpath(&self, path: &str) -> String {
        let (path, virtual_path) = resolve_virtual(path);
        let realpath = match self.zip_location(&path) {
            Ok(Some(location)) => location.realpath(),
            Ok(None) => self.fs.realpath(&path),
            Err(()) => return path,
        };
        make_virtual_path(virtual_path, &realpath)
    }
}

struct ZipLocation {
    zip_path: String,
    internal_path: String,
    archive: Arc<ZipArchiveData>,
}

impl ZipLocation {
    fn realpath(&self) -> String {
        if self.internal_path.is_empty() {
            format!("{}/", self.zip_path.trim_end_matches('/'))
        } else {
            format!("{}/{}", self.zip_path.trim_end_matches('/'), self.internal_path)
        }
    }
}

#[derive(Clone, Copy)]
struct ZipEntry {
    index: usize,
    size: i64,
    mod_time: Option<SystemTime>,
}

struct ZipArchiveData {
    bytes: Arc<[u8]>,
    files: FxHashMap<String, ZipEntry>,
    directories: FxHashSet<String>,
    accessible_entries: FxHashMap<String, Entries>,
}

impl ZipArchiveData {
    #[expect(
        clippy::iter_over_hash_type,
        reason = "Archive entries are sorted before they are returned, so hash iteration order is not observable."
    )]
    fn new(bytes: Vec<u8>) -> Option<Self> {
        let bytes: Arc<[u8]> = bytes.into();
        let mut zip = ZipArchive::new(Cursor::new(Arc::clone(&bytes))).ok()?;
        let mut files = FxHashMap::default();
        let mut directories = FxHashSet::default();
        directories.insert(String::new());

        for index in 0..zip.len() {
            let (name, is_directory, size, mod_time) = {
                let entry = zip.by_index(index).ok()?;
                (
                    entry.name().to_string(),
                    entry.is_dir(),
                    entry.size().min(i64::MAX as u64) as i64,
                    entry.last_modified().and_then(zip_datetime_to_system_time),
                )
            };
            let Some(name) = normalize_archive_name(&name) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            if is_directory {
                directories.insert(name.clone());
            } else {
                files.insert(name.clone(), ZipEntry { index, size, mod_time });
            }

            let mut parent = directory_of(&name);
            while !parent.is_empty() {
                directories.insert(parent.to_string());
                parent = directory_of(parent);
            }
        }

        let mut accessible_entries = FxHashMap::<String, Entries>::default();
        accessible_entries.entry(String::new()).or_default();
        for directory in &directories {
            if directory.is_empty() {
                continue;
            }
            let (parent, name) = parent_and_name(directory);
            accessible_entries
                .entry(parent.to_string())
                .or_default()
                .directories
                .push(name.to_string());
        }
        for path in files.keys() {
            let (parent, name) = parent_and_name(path);
            accessible_entries.entry(parent.to_string()).or_default().files.push(name.to_string());
        }
        for entries in accessible_entries.values_mut() {
            entries.files.sort_unstable();
            entries.files.dedup();
            entries.directories.sort_unstable();
            entries.directories.dedup();
            entries.symlinks = Some(FxHashSet::default());
        }

        Some(Self { bytes, files, directories, accessible_entries })
    }

    fn file_exists(&self, path: &str) -> bool {
        self.files.contains_key(path)
    }

    fn directory_exists(&self, path: &str) -> bool {
        self.directories.contains(path)
    }

    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        let entry = self.files.get(path)?;
        let mut zip = ZipArchive::new(Cursor::new(Arc::clone(&self.bytes))).ok()?;
        let mut file = zip.by_index(entry.index).ok()?;
        let mut bytes = Vec::with_capacity(entry.size.clamp(0, 1 << 20) as usize);
        file.read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    fn get_accessible_entries(&self, path: &str) -> Entries {
        self.accessible_entries.get(path).cloned().unwrap_or_else(|| Entries {
            symlinks: Some(FxHashSet::default()),
            ..Entries::default()
        })
    }

    fn stat(&self, path: &str, archive_path: &str) -> Option<FileInfo> {
        if let Some(entry) = self.files.get(path) {
            return Some(FileInfo {
                name: name_of(path).to_string(),
                size: entry.size,
                mode: FileMode::from_bits_retain(0o444),
                mod_time: entry.mod_time,
            });
        }
        if self.directories.contains(path) {
            return Some(FileInfo {
                name: if path.is_empty() { name_of(archive_path) } else { name_of(path) }
                    .to_string(),
                size: 0,
                mode: FileMode::Dir | FileMode::from_bits_retain(0o555),
                mod_time: None,
            });
        }
        None
    }
}

fn zip_datetime_to_system_time(value: zip::DateTime) -> Option<SystemTime> {
    let year = i64::from(value.year());
    let month = i64::from(value.month());
    let day = i64::from(value.day());
    let hour = u64::from(value.hour());
    let minute = u64::from(value.minute());
    let second = u64::from(value.second());
    if !(1..=12).contains(&month) || day == 0 || hour > 23 || minute > 59 || second > 59 {
        return None;
    }

    let leap_year = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month =
        [31, if leap_year { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if day > days_in_month[(month - 1) as usize] {
        return None;
    }

    let adjusted_year = year - i64::from(month <= 2);
    let era = adjusted_year / 400;
    let year_of_era = adjusted_year - era * 400;
    let adjusted_month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * adjusted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days_since_epoch = era * 146_097 + day_of_era - 719_468;
    let seconds = days_since_epoch * 86_400 + (hour * 3_600 + minute * 60 + second) as i64;
    if seconds < 0 {
        SystemTime::UNIX_EPOCH.checked_sub(Duration::from_secs(seconds.unsigned_abs()))
    } else {
        SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds as u64))
    }
}

#[expect(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "Matches TypeScript's tspath.IsZipPath, which checks the literal .zip suffix."
)]
fn is_zip_archive_path(path: &str) -> bool {
    path.ends_with(".zip")
}

fn is_zip_path(path: &str) -> bool {
    is_zip_archive_path(path) || path.contains(".zip/")
}

fn split_zip_path(path: &str) -> (&str, &str) {
    if let Some(index) = path.find(".zip/") {
        (&path[..index + 4], &path[index + 5..])
    } else {
        (path, "")
    }
}

fn normalize_internal_path(path: &str) -> Option<String> {
    if path.starts_with('/') || path.starts_with(char::from(92)) {
        return None;
    }
    normalize_archive_name(path)
}

fn normalize_archive_name(path: &str) -> Option<String> {
    let path = path.replace(char::from(92), "/");
    if path.starts_with('/') {
        return None;
    }
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    if parts.first().is_some_and(|part| part.len() == 2 && part.ends_with(':')) {
        return None;
    }
    Some(parts.join("/"))
}

fn resolve_virtual(path: &str) -> (String, Option<VirtualPath>) {
    let path = path.replace(char::from(92), "/");
    let Some((base, rest)) = path.split_once("/__virtual__/") else {
        return (path, None);
    };
    let mut parts = rest.splitn(3, '/');
    let (Some(hash), Some(depth), Some(subpath)) = (parts.next(), parts.next(), parts.next())
    else {
        return (path, None);
    };
    if hash.is_empty() {
        return (path, None);
    }
    let Ok(depth) = depth.parse::<usize>() else {
        return (path, None);
    };
    let base = tspath::normalize_path(base);
    if !tspath::is_rooted_disk_path(&base) {
        return (path, None);
    }
    let Some(subpath) = normalize_archive_name(subpath) else {
        return (path, None);
    };

    let mut mapped_base = base.clone();
    for _ in 0..depth {
        let parent = tspath::get_directory_path(&mapped_base);
        if parent == mapped_base {
            return (path, None);
        }
        mapped_base = parent;
    }
    let resolved =
        tspath::normalize_path(&format!("{}/{subpath}", mapped_base.trim_end_matches('/')));
    let virtual_base = if base == "/" {
        "/__virtual__".to_string()
    } else {
        format!("{}/__virtual__", base.trim_end_matches('/'))
    };
    (resolved, Some(VirtualPath { base: virtual_base, hash: hash.to_string() }))
}

struct VirtualPath {
    base: String,
    hash: String,
}

fn make_virtual_path(virtual_path: Option<VirtualPath>, target_path: &str) -> String {
    let Some(virtual_path) = virtual_path else {
        return target_path.to_string();
    };
    let parent = directory_of(&virtual_path.base);
    let relative = relative_path(parent, target_path);
    let mut segments = relative.split('/').peekable();
    let mut depth = 0;
    while segments.peek() == Some(&"..") {
        depth += 1;
        segments.next();
    }
    let subpath = segments.collect::<Vec<_>>().join("/");
    format!("{}/{}/{depth}/{subpath}", virtual_path.base, virtual_path.hash)
}

fn relative_path(from: &str, to: &str) -> String {
    let from: Vec<_> = from.split('/').filter(|part| !part.is_empty()).collect();
    let to: Vec<_> = to.split('/').filter(|part| !part.is_empty()).collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts = vec![".."; from.len() - common];
    parts.extend(to[common..].iter().copied());
    parts.join("/")
}

fn directory_of(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) => "/",
        Some(index) => &path[..index],
        None => "",
    }
}

fn parent_and_name(path: &str) -> (&str, &str) {
    (directory_of(path), name_of(path))
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').find(|part| !part.is_empty()).unwrap_or(path)
}
