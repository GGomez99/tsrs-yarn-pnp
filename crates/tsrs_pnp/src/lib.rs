//! Yarn Plug'n'Play (`internal/pnp`): the manifest Yarn writes in place of a `node_modules`
//! tree, and the resolution the compiler performs through it.

pub mod manifestparser;
pub mod messages;
pub mod pnp;
pub mod pnpapi;
