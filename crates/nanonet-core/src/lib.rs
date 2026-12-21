//! nanonet-core: native Linux network emulation primitives.
//!
//! Hosts are persistent network namespaces, switches are Linux bridges and
//! links are veth pairs. All topology deployment is performed through
//! `setns`/`mount` and rtnetlink; no `ip`, `tc` or `brctl` subprocesses are
//! used.
pub mod config;
pub mod error;
pub mod experiment;
pub mod runtime;
pub mod topology;

pub use error::{Error, Result};
