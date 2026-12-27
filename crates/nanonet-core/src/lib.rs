//! Build and control virtual networks on Linux.
//!
//! Describe a network with [`topology::Topology`] and create it with
//! [`runtime::Runtime::deploy`]. Hosts are network namespaces, switches are
//! Linux bridges or Open vSwitch bridges, and links are veth pairs. Dropping
//! the [`runtime::Runtime`] removes everything.
//!
//! ```no_run
//! use nanonet::config::SwitchType;
//! use nanonet::runtime::Runtime;
//! use nanonet::topology::Topology;
//!
//! fn main() -> nanonet::Result<()> {
//!     let topology = Topology::new()
//!         .add_host("h1", "10.10.0.1", 24)
//!         .add_host("h2", "10.10.0.2", 24)
//!         .add_switch("s1", SwitchType::LinuxBridge)
//!         .connect("h1", "s1")
//!         .connect("h2", "s1")
//!         .build()?;
//!     let runtime = Runtime::deploy(topology)?;
//!     assert!(runtime.ping_pair("h1", "h2", 2)?);
//!     Ok(())
//! }
//! ```
//!
//! Deploying needs root or a user namespace. The library blocks, so call it
//! from async code through a blocking thread. The
//! [library guide](https://github.com/nanonet-dev/nanonet/blob/main/docs/library.md)
//! covers the main tasks.
pub mod config;
pub mod error;
pub mod experiment;
pub mod runtime;
pub mod topology;

pub use error::{Error, Result};
