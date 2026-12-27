use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::namespace::netns_dir;

static LAB_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Kernel-name limit for network interfaces (`IFNAMSIZ - 1`).
const IFNAME_MAX: usize = 15;

/// A deployment's isolated naming scope.
///
/// Host namespaces live in a per-deployment directory and every interface or
/// bridge created in the root namespace carries a short deployment prefix.
/// This allows multiple labs to run concurrently even when they use the same
/// node names (`h1`, `s1`, ...).
#[derive(Clone, Debug)]
pub struct LabScope {
    token: u32,
    prefix: String,
    netns_dir: PathBuf,
}

impl LabScope {
    pub fn new(name: &str) -> Self {
        let counter = LAB_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0);
        let pid = u64::from(std::process::id());
        let mut token = fnv1a32(name.as_bytes()) ^ (nanos as u32) ^ ((nanos >> 32) as u32);
        token ^= (pid as u32).wrapping_mul(0x9e37_79b9) ^ ((counter as u32) << 7);
        // Keep the token in 20 bits so the prefix stays short.
        let token = token & 0x000f_ffff;
        let prefix = format!("n{token:05x}-");
        let dir_name = format!(
            "{}-{}-{token:05x}-{counter}",
            sanitize_component(name),
            std::process::id()
        );
        let netns_dir = netns_dir().join(dir_name);
        Self {
            token,
            prefix,
            netns_dir,
        }
    }

    pub fn token(&self) -> u32 {
        self.token
    }

    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    pub fn netns_dir(&self) -> &Path {
        &self.netns_dir
    }

    /// Name for a resource created in the root namespace. Readable when it
    /// fits the 15-character interface limit, otherwise a stable hash name.
    pub fn root_name(&self, friendly: &str) -> String {
        let candidate = format!("{}{friendly}", self.prefix);
        if candidate.len() <= IFNAME_MAX {
            candidate
        } else {
            format!("{}{:08x}", self.prefix, fnv1a32(friendly.as_bytes()))
        }
    }

    /// Unique temporary veth name used in the root namespace before endpoints
    /// are moved to namespaces or renamed.
    pub fn temp_veth_name(&self, sequence: u64) -> String {
        format!("{}{sequence:06x}", self.prefix)
    }
}

/// Remove a lab-scoped netns directory after all namespaces were deleted.
/// Only directories distinct from the configured base namespace directory are
/// removed.
pub fn remove_netns_dir(path: &Path) {
    let base = netns_dir();
    if path == base || path == Path::new("/run/netns") {
        return;
    }
    super::hosts::remove(path);
    super::cgroup::remove_index(path);
    let _ = std::fs::remove_dir(path);
}

fn sanitize_component(name: &str) -> String {
    let sanitized: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(24)
        .collect();
    if sanitized.is_empty() {
        "lab".to_string()
    } else {
        sanitized
    }
}

pub(super) fn fnv1a32(bytes: &[u8]) -> u32 {
    let mut hash = 2_166_136_261u32;
    for byte in bytes {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_names_fit_interface_limit() {
        let scope = LabScope::new("demo");
        assert!(scope.root_name("s1").len() <= IFNAME_MAX);
        assert!(scope.root_name("very-long-switch-name").len() <= IFNAME_MAX);
        assert!(scope.temp_veth_name(1).len() <= IFNAME_MAX);
        assert!(scope.prefix().starts_with('n'));
    }

    #[test]
    fn distinct_labs_get_distinct_scopes() {
        let a = LabScope::new("same");
        let b = LabScope::new("same");
        assert_ne!(a.netns_dir(), b.netns_dir());
        assert_ne!(a.prefix(), b.prefix());
    }
}
