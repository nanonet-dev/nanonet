use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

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
    pub netns_dir: String,
    pub hosts: Vec<String>,
    pub bridges: Vec<String>,
    pub links: Vec<String>,
}

impl State {
    pub fn new(name: &str, hosts: Vec<String>, bridges: Vec<String>, links: Vec<String>) -> Self {
        Self {
            version: STATE_VERSION,
            name: name.to_string(),
            pid: std::process::id(),
            netns_dir: super::namespace::netns_dir().display().to_string(),
            hosts,
            bridges,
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
    let filename = format!("{}-{}.json", sanitize(&state.name), state.pid);
    let path = dir.join(filename);
    let data = serde_json::to_vec_pretty(state)
        .map_err(|e| Error::Config(format!("failed to serialize state: {e}")))?;
    std::fs::write(&path, data)?;
    Ok(path)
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

/// Remove the resources described by a state file. Errors are collected so one
/// missing namespace does not prevent the rest from being cleaned up.
pub fn cleanup(state: &State) -> Vec<String> {
    let mut errors = Vec::new();

    for host in &state.hosts {
        if let Err(e) = Namespace::at(&state.netns_dir, host).delete() {
            errors.push(format!("namespace '{host}': {e}"));
        }
    }

    if !state.bridges.is_empty() {
        match Netlink::root() {
            Ok(netlink) => {
                for bridge in &state.bridges {
                    if let Err(e) = netlink.delete_link_by_name(bridge) {
                        errors.push(format!("bridge '{bridge}': {e}"));
                    }
                }
            }
            Err(e) => errors.push(format!("opening netlink socket: {e}")),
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
}
