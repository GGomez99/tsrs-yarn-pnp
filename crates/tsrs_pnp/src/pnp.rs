//! Yarn Plug'n'Play (Go `internal/pnp/pnp.go`).
//!
//! Yarn Plug'n'Play is the default installation strategy in modern releases of Yarn. Yarn `PnP`
//! generates a single Node.js loader file in place of the typical `node_modules` folder. This loader
//! file, named .pnp.cjs, contains all information about your project's dependency tree, informing
//! your tools as to the location of the packages on the disk and letting them know how to resolve
//! require and import calls.
//!
//! The full specification is available at <https://yarnpkg.com/advanced/pnp-spec>.

use std::sync::Arc;

use tsrs_vfs::FS;

use crate::pnpapi::PnpApi;

/// Builds the API for the closest manifest above `file_path`, or `None` when there is none.
pub fn init_pnp_api(fs: Arc<dyn FS>, file_path: &str) -> Option<PnpApi> {
    let manifest = PnpApi::new(Arc::clone(&fs), file_path).find_closest_pnp_manifest().ok()?;
    Some(PnpApi::from_manifest(manifest, fs, file_path))
}

pub fn is_pnp_loader_file(path: &str) -> bool {
    path.ends_with(".pnp.cjs")
}
