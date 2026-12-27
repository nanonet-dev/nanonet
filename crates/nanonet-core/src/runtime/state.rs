use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

use super::lab::fnv1a32;
use super::namespace::Namespace;
use super::netlink::Netlink;

const DEFAULT_RUN_DIR: &str = "/run/nanonet";
const STATE_VERSION: u32 = 1;

/// Small on-disk record used to recover from crashes.
///
/// The kernel remains the source of truth, but this file lets a later
/// `nanonet clean` know which namespaces and bridges belong to nanonet.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct State {
    pub version: u32,
    pub name: String,
    pub pid: u32,
    /// Kernel start time of the owning process in clock ticks, used to avoid
    /// treating a recycled PID as the original deployment.
    #[serde(default)]
    pub start_time: Option<u64>,
    pub netns_dir: String,
    pub hosts: Vec<String>,
    pub bridges: Vec<String>,
    #[serde(default)]
    pub ovs_bridges: Vec<String>,
    #[serde(default)]
    pub nat_root_iface: Option<String>,
    #[serde(default)]
    pub previous_ip_forward: Option<String>,
    /// Cgroup holding the lab's CPU-limited hosts.
    #[serde(default)]
    pub cgroup: Option<PathBuf>,
    pub links: Vec<String>,
}

impl State {
    pub fn new(name: &str, hosts: Vec<String>, bridges: Vec<String>, links: Vec<String>) -> Self {
        let pid = std::process::id();
        Self {
            version: STATE_VERSION,
            name: name.to_string(),
            pid,
            start_time: process_start_time(pid),
            netns_dir: super::namespace::netns_dir().display().to_string(),
            hosts,
            bridges,
            ovs_bridges: Vec::new(),
            nat_root_iface: None,
            previous_ip_forward: None,
            cgroup: None,
            links,
        }
    }
}

#[derive(Clone, Debug)]
pub struct StateFile {
    pub path: PathBuf,
    pub state: State,
}

pub fn run_dir() -> PathBuf {
    std::env::var_os("NANONET_RUN_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_RUN_DIR))
}

pub fn save(state: &State) -> Result<PathBuf> {
    let dir = run_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(file_name(state));
    let data = serde_json::to_vec_pretty(state)
        .map_err(|e| Error::Config(format!("failed to serialize state: {e}")))?;
    std::fs::write(&path, data)?;
    Ok(path)
}

/// One process can run several labs with the same name, so the name includes a
/// hash of the namespace directory, which is unique to each lab.
fn file_name(state: &State) -> String {
    format!(
        "{}-{}-{:08x}.json",
        sanitize(&state.name),
        state.pid,
        fnv1a32(state.netns_dir.as_bytes())
    )
}

pub fn remove(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub fn list() -> Result<Vec<StateFile>> {
    let dir = run_dir();
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut states = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let data = match std::fs::read(&path) {
            Ok(data) => data,
            Err(e) => {
                tracing::warn!("cannot read state {}: {e}", path.display());
                continue;
            }
        };
        match serde_json::from_slice::<State>(&data) {
            Ok(state) => states.push(StateFile { path, state }),
            Err(e) => tracing::warn!("ignoring malformed state {}: {e}", path.display()),
        }
    }
    states.sort_by(|a, b| a.state.name.cmp(&b.state.name));
    Ok(states)
}

pub fn pid_alive(pid: u32) -> bool {
    Path::new("/proc").join(pid.to_string()).exists()
}

/// Read the process start time (field 22 of `/proc/<pid>/stat`) in clock
/// ticks since boot.
pub fn process_start_time(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The comm field may contain spaces or parentheses; parsing starts after
    // the final ')'.
    let after_comm = stat.rsplit_once(')')?.1.trim_start();
    // Field 3 (state) is index 0 after comm, so field 22 is index 19.
    after_comm.split_whitespace().nth(19)?.parse().ok()
}

/// Check whether the process that wrote a state file is still alive.
///
/// If the state file records a start time, it must match the current process
/// to guard against PID reuse.
pub fn process_alive(state: &State) -> bool {
    if !pid_alive(state.pid) {
        return false;
    }
    match (state.start_time, process_start_time(state.pid)) {
        (Some(expected), Some(actual)) => expected == actual,
        (Some(_), None) => false,
        (None, _) => true,
    }
}

/// Remove the resources described by a state file. Errors are collected so one
/// missing namespace does not prevent the rest from being cleaned up.
pub fn cleanup(state: &State) -> Vec<String> {
    let mut errors = Vec::new();

    for host in &state.hosts {
        if let Err(e) = Namespace::at(&state.netns_dir, host).delete() {
            errors.push(format!("namespace '{host}': {e}"));
        }
    }

    if let Some(cgroup) = &state.cgroup
        && let Err(e) = super::cgroup::remove(cgroup)
    {
        errors.push(e.to_string());
    }

    if let Some(iface) = &state.nat_root_iface
        && let Ok(netlink) = Netlink::root()
        && let Err(e) = netlink.delete_link_by_name(iface)
    {
        errors.push(format!("NAT interface '{iface}': {e}"));
    }
    if let Some(previous) = &state.previous_ip_forward
        && let Err(e) = std::fs::write("/proc/sys/net/ipv4/ip_forward", previous)
    {
        errors.push(format!("restoring ip_forward: {e}"));
    }
    super::lab::remove_netns_dir(Path::new(&state.netns_dir));

    if !state.bridges.is_empty() {
        let mut netlink: Option<Netlink> = None;
        for bridge in &state.bridges {
            if state.ovs_bridges.contains(bridge) {
                if let Err(e) = super::ovs::delete_bridge(bridge) {
                    errors.push(format!("OVS bridge '{bridge}': {e}"));
                }
                continue;
            }
            if netlink.is_none() {
                match Netlink::root() {
                    Ok(handle) => netlink = Some(handle),
                    Err(e) => {
                        errors.push(format!("opening netlink socket: {e}"));
                        break;
                    }
                }
            }
            if let Some(handle) = &netlink
                && let Err(e) = handle.delete_link_by_name(bridge)
            {
                errors.push(format!("bridge '{bridge}': {e}"));
            }
        }
    }

    errors
}

fn sanitize(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_round_trips() {
        let state = State::new("demo", vec!["h1".into()], vec!["s1".into()], vec![]);
        let json = serde_json::to_string(&state).unwrap();
        let decoded: State = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.name, "demo");
        assert_eq!(decoded.hosts, vec!["h1"]);
    }

    #[test]
    fn sanitizes_names() {
        assert_eq!(sanitize("my topology/1"), "my_topology_1");
    }

    #[test]
    fn current_process_is_alive_with_recorded_start_time() {
        let state = State::new("demo", vec![], vec![], vec![]);
        assert!(state.start_time.is_some());
        assert!(process_alive(&state));
    }

    #[test]
    fn mismatched_start_time_is_treated_as_stale() {
        let mut state = State::new("demo", vec![], vec![], vec![]);
        state.start_time = Some(0);
        assert!(!process_alive(&state));
    }
}
