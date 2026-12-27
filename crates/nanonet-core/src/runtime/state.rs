use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

use super::lab::fnv1a32;
use super::namespace::Namespace;
use super::netlink::Netlink;

const DEFAULT_RUN_DIR: &str = "/run/nanonet";
const STATE_VERSION: u32 = 1;
const IP_FORWARD: &str = "/proc/sys/net/ipv4/ip_forward";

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
    /// Value of `ip_forward` before any running NAT lab changed it. Set while
    /// this lab needs forwarding.
    #[serde(default)]
    pub previous_ip_forward: Option<String>,
    /// Inode of the network namespace the lab was deployed from. Rootless labs
    /// share a run directory but not a network namespace.
    #[serde(default)]
    pub root_netns: Option<u64>,
    /// Cgroup holding the lab's CPU-limited hosts.
    #[serde(default)]
    pub cgroup: Option<PathBuf>,
    pub links: Vec<String>,
    /// Start of the name of every interface the lab has in the root namespace.
    #[serde(default)]
    pub interface_prefix: Option<String>,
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
            root_netns: current_netns(),
            cgroup: None,
            links,
            interface_prefix: None,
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
    write(&path, state)?;
    Ok(path)
}

/// Replace the file in one step, so other processes never read half of it.
fn write(path: &Path, state: &State) -> Result<()> {
    let data = serde_json::to_vec_pretty(state)
        .map_err(|e| Error::Config(format!("failed to serialize state: {e}")))?;
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, data)?;
    std::fs::rename(&temporary, path)?;
    Ok(())
}

/// Lock for the settings that NAT labs share, held until the file is dropped.
/// It locks the run directory itself, which leaves no lock file behind.
pub(super) fn lock() -> Result<File> {
    let dir = run_dir();
    std::fs::create_dir_all(&dir)?;
    let file = File::open(dir)?;
    file.lock()?;
    Ok(file)
}

fn current_netns() -> Option<u64> {
    std::fs::metadata("/proc/thread-self/ns/net")
        .ok()
        .map(|metadata| metadata.ino())
}

impl State {
    /// Whether the lab was deployed from the current network namespace. State
    /// files from 0.1.6 and earlier do not record it.
    fn in_current_netns(&self) -> bool {
        self.root_netns.is_none() || self.root_netns == current_netns()
    }
}

/// Labs in this network namespace that need IP forwarding.
fn forwarding_labs() -> Vec<StateFile> {
    let mut labs = list().unwrap_or_else(|e| {
        tracing::warn!("cannot read the state of other labs: {e}");
        Vec::new()
    });
    labs.retain(|lab| lab.state.previous_ip_forward.is_some() && lab.state.in_current_netns());
    labs
}

/// Enable IP forwarding and return the value to restore once no lab needs it.
/// The caller holds [`lock`] until it has saved that value in its state file.
pub(super) fn enable_ip_forward() -> Result<Option<String>> {
    let previous = forwarding_labs()
        .into_iter()
        .find_map(|lab| lab.state.previous_ip_forward)
        .or_else(|| std::fs::read_to_string(IP_FORWARD).ok());
    std::fs::write(IP_FORWARD, "1")?;
    Ok(previous)
}

/// Stop needing IP forwarding for the lab in `netns_dir`, and restore the
/// previous value if no other lab needs it.
pub(super) fn release_ip_forward(netns_dir: &str, previous: &str) -> Result<()> {
    let _lock = lock()
        .inspect_err(|e| tracing::warn!("cannot lock the run directory: {e}"))
        .ok();
    let mut needed = false;
    for mut lab in forwarding_labs() {
        if lab.state.netns_dir == netns_dir {
            lab.state.previous_ip_forward = None;
            write(&lab.path, &lab.state)?;
        } else {
            needed = true;
        }
    }
    if !needed {
        std::fs::write(IP_FORWARD, previous)?;
    }
    Ok(())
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
        && state.in_current_netns()
        && let Err(e) = release_ip_forward(&state.netns_dir, previous)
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

    // Whatever is left, such as links between switches: deleting a bridge
    // does not delete its ports.
    if let Some(prefix) = &state.interface_prefix
        && let Err(e) = delete_interfaces(prefix, &mut errors)
    {
        errors.push(format!("listing interfaces: {e}"));
    }

    errors
}

fn delete_interfaces(prefix: &str, errors: &mut Vec<String>) -> Result<()> {
    let netlink = Netlink::root()?;
    for name in netlink.link_names()? {
        if !name.starts_with(prefix) {
            continue;
        }
        // An interface can disappear by itself while the kernel destroys the
        // namespace of its other end.
        if let Err(e) = netlink.delete_link_by_name(&name)
            && !matches!(netlink.link_index(&name), Ok(None))
        {
            errors.push(format!("interface '{name}': {e}"));
        }
    }
    Ok(())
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
