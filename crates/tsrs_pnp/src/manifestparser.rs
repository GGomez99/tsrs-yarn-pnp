//! The Yarn Plug'n'Play manifest: how Yarn records the dependency tree it wrote in place of a
//! `node_modules` tree, and how it is read back (Go `internal/pnp/manifestparser.go`).

use std::sync::{Arc, LazyLock};

use regex::Regex;
use rustc_hash::FxHashMap;
use tsrs_core::json::{self, JsonMap, Value};
use tsrs_core::tspath;
use tsrs_vfs::FS;

/// Matches the head of the JavaScript string holding the serialized manifest.
static MANIFEST_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(const[ \r\n]+RAW_RUNTIME_STATE[ \r\n]*=[ \r\n]*|hydrateRuntimeState\(JSON\.parse\()'")
        .expect("the PnP manifest pattern is a literal")
});

/// How Yarn links a package into the dependency tree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkType {
    /// A `SOFT` link: a package reached through a symlink, such as a workspace.
    Soft,
    /// A `HARD` link: a package the project owns.
    Hard,
    /// The empty string Yarn writes when the field is absent, which is Go's zero value.
    #[default]
    Other,
}

impl LinkType {
    fn parse(value: &str) -> Self {
        match value {
            "SOFT" => Self::Soft,
            "HARD" => Self::Hard,
            _ => Self::Other,
        }
    }
}

#[derive(Debug)]
pub struct PackageDependency {
    pub ident: String,
    pub reference: String,
    /// Empty if not an alias.
    pub alias_name: String,
}

impl PackageDependency {
    pub fn is_alias(&self) -> bool {
        !self.alias_name.is_empty()
    }

    /// The locator the dependency resolves to: an alias resolves under its alias name.
    pub fn locator(&self) -> Locator {
        Locator {
            name: if self.is_alias() { self.alias_name.clone() } else { self.ident.clone() },
            reference: self.reference.clone(),
        }
    }
}

#[derive(Debug)]
pub struct PackageInfo {
    pub package_location: String,
    pub package_dependencies: Vec<PackageDependency>,
    pub link_type: LinkType,
    pub discard_from_lookup: bool,
    pub package_peers: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locator {
    pub name: String,
    pub reference: String,
}

#[derive(Debug)]
pub struct FallbackExclusion {
    pub name: String,
    pub entries: Vec<String>,
}

#[derive(Debug)]
pub(crate) struct PackageTrieData {
    pub(crate) ident: String,
    pub(crate) reference: String,
    pub(crate) info: Arc<PackageInfo>,
}

/// Maps the archive-relative location of each package to its registry entry, so a path can be
/// attributed to the package that owns it by walking its segments.
#[derive(Debug)]
pub(crate) struct PackageRegistryTrie {
    #[expect(dead_code, reason = "Recorded as in Go; only the registry map reads it back.")]
    path_segment: String,
    pub(crate) children_path_segments: FxHashMap<String, PackageRegistryTrie>,
    pub(crate) package_data: Option<PackageTrieData>,
}

#[derive(Debug)]
pub struct PnpManifestData {
    pub(crate) dir_path: String,
    pub(crate) ignore_pattern_data: Option<Regex>,
    pub(crate) enable_top_level_fallback: bool,
    pub(crate) fallback_pool: Vec<PackageDependency>,
    pub(crate) fallback_exclusion_map: FxHashMap<String, FallbackExclusion>,
    pub(crate) dependency_tree_roots: Vec<Locator>,
    pub(crate) package_registry_map: FxHashMap<String, FxHashMap<String, Arc<PackageInfo>>>,
    pub(crate) package_registry_trie: PackageRegistryTrie,
}

/// Reads the manifest Yarn wrote beside `manifest_dir`: its `.pnp.data.json` companion when
/// present, otherwise the payload embedded in `.pnp.cjs`.
pub fn parse_manifest_from_path(fs: &dyn FS, manifest_dir: &str) -> Result<PnpManifestData, String> {
    let data_path = tspath::combine_paths(manifest_dir, &[".pnp.data.json"]);
    let pnp_data_string = if let Some(data) = fs.read_file(&data_path) {
        data
    } else {
        let script_path = tspath::combine_paths(manifest_dir, &[".pnp.cjs"]);
        extract_pnp_data_string_from_path(fs, &script_path)?
    };

    parse_manifest_from_data(&pnp_data_string, manifest_dir)
}

/// Extracts the serialized manifest out of the loader script.
///
/// The payload is a JavaScript string literal, so the reader walks it to the closing quote and
/// drops the backslash escapes, as Yarn's own tooling does; the script is never evaluated.
pub fn extract_pnp_data_string_from_path(fs: &dyn FS, path: &str) -> Result<String, String> {
    let pnp_script_string =
        fs.read_file(path).ok_or_else(|| format!("failed to read file: {path}"))?;
    let Some(location) = MANIFEST_REGEX.find(&pnp_script_string) else {
        return Err("we failed to locate the PnP data payload inside its manifest file. Did you manually edit the file?".to_string());
    };

    let mut payload = String::with_capacity(pnp_script_string.len());
    for character in pnp_script_string[location.end()..].chars() {
        if character == '\'' {
            break;
        }
        if character != '\\' {
            payload.push(character);
        }
    }
    Ok(payload)
}

pub fn parse_manifest_from_data(
    pnp_data_string: &str,
    manifest_dir: &str,
) -> Result<PnpManifestData, String> {
    let raw_data =
        json::unmarshal(pnp_data_string).map_err(|err| format!("failed to parse JSON PnP data: {err}"))?;
    let Value::Object(raw_data) = raw_data else {
        return Err("failed to parse JSON PnP data: expected an object".to_string());
    };

    Ok(parse_pnp_manifest(&raw_data, manifest_dir))
}

/// Reads the manifest from already-parsed data. Shapes the reader does not recognize are skipped,
/// as in Go, so a corrupt manifest parses to an empty registry instead of failing.
fn parse_pnp_manifest(raw_data: &JsonMap, manifest_dir: &str) -> PnpManifestData {
    let mut data = PnpManifestData::new(manifest_dir);

    if let Some(Value::Array(roots)) = raw_data.get("dependencyTreeRoots") {
        for root in roots {
            if let Value::Object(root_map) = root {
                data.dependency_tree_roots.push(Locator {
                    name: get_field(root_map, "name", parse_string),
                    reference: get_field(root_map, "reference", parse_string),
                });
            }
        }
    }

    let ignore_pattern_data = get_field(raw_data, "ignorePatternData", parse_string);
    if !ignore_pattern_data.is_empty() {
        // Skipping ignorePatternData if the regex is invalid, which can happen if the regex is not
        // compatible with the regex syntax this port understands.
        data.ignore_pattern_data = Regex::new(&ignore_pattern_data).ok();
    }

    data.enable_top_level_fallback = get_field(raw_data, "enableTopLevelFallback", parse_bool);
    data.fallback_pool = get_field(raw_data, "fallbackPool", parse_package_dependencies);

    if let Some(Value::Array(exclusions)) = raw_data.get("fallbackExclusionList") {
        for exclusion in exclusions {
            if let Value::Array(entries) = exclusion
                && entries.len() == 2
            {
                let name = parse_string(&entries[0]);
                let entries = parse_string_array(&entries[1]);
                data.fallback_exclusion_map
                    .insert(name.clone(), FallbackExclusion { name, entries });
            }
        }
    }

    if let Some(Value::Array(registry_data)) = raw_data.get("packageRegistryData") {
        for entry in registry_data {
            let Value::Array(entry_arr) = entry else { continue };
            if entry_arr.len() != 2 {
                continue;
            }
            let ident = parse_string(&entry_arr[0]);
            let Value::Array(versions) = &entry_arr[1] else { continue };

            for version in versions {
                let Value::Array(version_arr) = version else { continue };
                if version_arr.len() != 2 {
                    continue;
                }
                let reference = parse_string(&version_arr[0]);
                let Value::Object(info_map) = &version_arr[1] else { continue };

                let package_info = Arc::new(PackageInfo {
                    package_location: get_field(info_map, "packageLocation", parse_string),
                    package_dependencies: get_field(
                        info_map,
                        "packageDependencies",
                        parse_package_dependencies,
                    ),
                    link_type: LinkType::parse(&get_field(info_map, "linkType", parse_string)),
                    discard_from_lookup: get_field(info_map, "discardFromLookup", parse_bool),
                    package_peers: get_field(info_map, "packagePeers", parse_string_array),
                });

                data.package_registry_map
                    .entry(ident.clone())
                    .or_default()
                    .insert(reference.clone(), Arc::clone(&package_info));
                data.add_package_to_trie(&ident, &reference, &package_info);
            }
        }
    }

    data
}

impl PnpManifestData {
    fn new(dir_path: &str) -> Self {
        Self {
            dir_path: dir_path.to_string(),
            ignore_pattern_data: None,
            enable_top_level_fallback: false,
            fallback_pool: Vec::new(),
            fallback_exclusion_map: FxHashMap::default(),
            dependency_tree_roots: Vec::new(),
            package_registry_map: FxHashMap::default(),
            package_registry_trie: PackageRegistryTrie {
                path_segment: String::new(),
                children_path_segments: FxHashMap::default(),
                package_data: None,
            },
        }
    }

    fn add_package_to_trie(&mut self, ident: &str, reference: &str, package_info: &Arc<PackageInfo>) {
        let package_path = tspath::remove_trailing_directory_separator(&package_info.package_location);

        let mut current_trie = &mut self.package_registry_trie;
        for segment in package_path.split('/') {
            current_trie = current_trie.children_path_segments.entry(segment.to_string()).or_insert_with(
                || PackageRegistryTrie {
                    path_segment: segment.to_string(),
                    children_path_segments: FxHashMap::default(),
                    package_data: None,
                },
            );
        }

        current_trie.package_data = Some(PackageTrieData {
            ident: ident.to_string(),
            reference: reference.to_string(),
            info: Arc::clone(package_info),
        });
    }
}

fn parse_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        _ => String::new(),
    }
}

fn parse_bool(value: &Value) -> bool {
    matches!(value, Value::Bool(true))
}

fn parse_string_array(value: &Value) -> Vec<String> {
    let Value::Array(items) = value else { return Vec::new() };
    items.iter().filter_map(|item| match item {
        Value::String(text) => Some(text.clone()),
        _ => None,
    }).collect()
}

fn parse_package_dependencies(value: &Value) -> Vec<PackageDependency> {
    let Value::Array(items) = value else { return Vec::new() };
    let mut result = Vec::new();
    for item in items {
        let Value::Array(pair) = item else { continue };
        if pair.len() != 2 {
            continue;
        }
        let ident = parse_string(&pair[0]);
        match &pair[1] {
            // A plain reference, or an alias: [aliasName, reference].
            Value::String(reference) => result.push(PackageDependency {
                ident,
                reference: reference.clone(),
                alias_name: String::new(),
            }),
            Value::Array(alias_pair) if alias_pair.len() == 2 => result.push(PackageDependency {
                ident,
                reference: parse_string(&alias_pair[1]),
                alias_name: parse_string(&alias_pair[0]),
            }),
            _ => {}
        }
    }
    result
}

fn get_field<T: Default>(map: &JsonMap, key: &str, parse: fn(&Value) -> T) -> T {
    map.get(key).map_or_else(T::default, parse)
}
