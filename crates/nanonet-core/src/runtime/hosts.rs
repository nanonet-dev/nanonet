use std::fmt::Write as _;
use std::net::IpAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::config::HostConfig;
use crate::error::Result;

use super::namespace::Namespace;

const FILE_NAME: &str = ".hosts";
const SYSTEM_HOSTS: &str = "/etc/hosts";

/// Hosts file shared by every namespace in the same lab directory.
pub(crate) fn path_for(namespace: &Namespace) -> Option<PathBuf> {
    namespace.path().parent().map(|dir| dir.join(FILE_NAME))
}

/// Write the lab's hosts file: node names first, so they win over the
/// machine's own entries, which follow.
pub(crate) fn write(netns_dir: &Path, hosts: &[HostConfig]) -> Result<()> {
    let system = std::fs::read(SYSTEM_HOSTS).unwrap_or_default();
    let entries = hosts.iter().map(|h| (h.name(), h.ip(), h.ipv6()));
    let mut contents = render(entries).into_bytes();
    contents.extend_from_slice(&system);

    std::fs::create_dir_all(netns_dir)?;
    let path = netns_dir.join(FILE_NAME);
    std::fs::write(&path, contents)?;
    // Programs that drop privileges must be able to read it whatever the umask.
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))?;
    Ok(())
}

pub(crate) fn remove(netns_dir: &Path) {
    let _ = std::fs::remove_file(netns_dir.join(FILE_NAME));
}

fn render<'a>(hosts: impl Iterator<Item = (&'a str, Option<IpAddr>, Option<IpAddr>)>) -> String {
    let mut contents = String::from("# nanonet hosts\n");
    for (name, ip, ipv6) in hosts {
        // Such names cannot be expressed in a hosts file.
        if name.contains(|c: char| c.is_whitespace() || c == '#') {
            continue;
        }
        for address in [ip, ipv6].into_iter().flatten() {
            let _ = writeln!(contents, "{address}\t{name}");
        }
    }
    contents.push('\n');
    contents
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_ipv4_and_ipv6_entries() {
        let hosts = [
            ("h1", "10.0.0.1".parse().ok(), "fd00::1".parse().ok()),
            ("h2", "10.0.0.2".parse().ok(), None),
            ("bad name", "10.0.0.3".parse().ok(), None),
        ];
        assert_eq!(
            render(hosts.into_iter()),
            "# nanonet hosts\n10.0.0.1\th1\nfd00::1\th1\n10.0.0.2\th2\n\n"
        );
    }
}
