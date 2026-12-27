use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_nanonet")
}

fn example_topology() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/topologies/basic.yaml")
}

/// Skip a test whose requirements are missing, or fail it if
/// `NANONET_TEST_NO_SKIP` is set, as in CI.
fn skip(reason: &str) {
    assert!(
        std::env::var_os("NANONET_TEST_NO_SKIP").is_none(),
        "test cannot run: {reason}"
    );
    eprintln!("skipping: {reason}");
}

fn unshare_available() -> bool {
    Command::new("unshare")
        .args(["-Urn", "true"])
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock is after unix epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "nanonet-test-{label}-{}-{nanos}",
        std::process::id()
    ));
    let netns = dir.join("netns");
    let run = dir.join("run");
    fs::create_dir_all(&netns).unwrap();
    fs::create_dir_all(&run).unwrap();
    dir
}

#[test]
fn validate_works_without_root_or_kernel_changes() {
    let output = Command::new(bin())
        .arg("validate")
        .arg(example_topology())
        .output()
        .expect("run nanonet validate");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("topology 'basic'"), "{stdout}");
    assert!(stdout.contains("topology is valid"), "{stdout}");
}

#[test]
fn example_topologies_are_valid() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/topologies");
    let mut checked = 0;
    for entry in fs::read_dir(&dir).expect("read examples/topologies") {
        let path = entry.unwrap().path();
        let output = Command::new(bin())
            .arg("validate")
            .arg(&path)
            .output()
            .expect("run nanonet validate");
        assert!(
            output.status.success(),
            "{}: {}",
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
        checked += 1;
    }
    assert!(checked > 0, "no topologies in {}", dir.display());
}

#[test]
fn validate_rejects_reorder_without_delay() {
    let dir = temp_dir("invalid");
    let yaml = dir.join("bad.yaml");
    fs::write(
        &yaml,
        r#"
name: bad
nodes:
  - name: h1
    ip: 10.9.0.1
  - name: h2
    ip: 10.9.0.2
links:
  - node_a: h1
    node_b: h2
    reorder: 1
"#,
    )
    .unwrap();
    let output = Command::new(bin())
        .arg("validate")
        .arg(&yaml)
        .output()
        .expect("run nanonet validate");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("reorder requires delay"), "{stderr}");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn deploy_pingall_and_cleanup_in_user_namespace() {
    if !unshare_available() {
        skip("unprivileged user/network namespaces are unavailable");
        return;
    }
    let dir = temp_dir("deploy");
    let netns = dir.join("netns");
    let run = dir.join("run");
    let output = Command::new("unshare")
        .args(["-Urmn", "env"])
        .arg(format!("NANONET_NETNS_DIR={}", netns.display()))
        .arg(format!("NANONET_RUN_DIR={}", run.display()))
        .arg(bin())
        .arg("up")
        .arg(example_topology())
        .arg("--test")
        .arg("pingall")
        .output()
        .expect("run unshare nanonet up");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(stdout.contains("3/3 passed"), "{stdout}");
    assert_eq!(
        fs::read_dir(&netns).unwrap().count(),
        0,
        "netns directory should be clean after teardown"
    );
    assert_eq!(
        fs::read_dir(&run).unwrap().count(),
        0,
        "run directory should be clean after teardown"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn topology_template_with_mac_arp_and_link_defaults_deploys() {
    if !unshare_available() {
        skip("unprivileged user/network namespaces are unavailable");
        return;
    }
    let dir = temp_dir("template");
    let netns = dir.join("netns");
    let run = dir.join("run");
    let output = Command::new("unshare")
        .args(["-Urmn", "env"])
        .arg(format!("NANONET_NETNS_DIR={}", netns.display()))
        .arg(format!("NANONET_RUN_DIR={}", run.display()))
        .arg(bin())
        .arg("up")
        .arg("--topo")
        .arg("single,2")
        .arg("--ipbase")
        .arg("10.30.0.0/16")
        .arg("--prefixlen")
        .arg("24")
        .arg("--mac")
        .arg("--arp")
        .arg("--link")
        .arg("tc,delay=1ms,loss=0")
        .arg("--test")
        .arg("pingall")
        .output()
        .expect("run unshare nanonet up --topo");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(stdout.contains("1/1 passed"), "{stdout}");
    assert_eq!(fs::read_dir(&netns).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&run).unwrap().count(), 0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn iperf_test_runs_when_iperf_is_available() {
    if !unshare_available() {
        skip("unprivileged user/network namespaces are unavailable");
        return;
    }
    if Command::new("iperf")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| !status.success())
        .unwrap_or(true)
    {
        skip("iperf is not installed");
        return;
    }
    let dir = temp_dir("iperf");
    let netns = dir.join("netns");
    let run = dir.join("run");
    let output = Command::new("unshare")
        .args(["-Urmn", "env"])
        .arg(format!("NANONET_NETNS_DIR={}", netns.display()))
        .arg(format!("NANONET_RUN_DIR={}", run.display()))
        .arg(bin())
        .arg("up")
        .arg("--topo")
        .arg("single,2")
        .arg("--test")
        .arg("iperf")
        .output()
        .expect("run unshare nanonet up --test iperf");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(stdout.contains("iperf: h1 -> h2"), "{stdout}");
    assert!(stdout.contains("Mbits/sec"), "{stdout}");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn openvswitch_deploys_with_private_ovsdb_when_available() {
    if !unshare_available() {
        skip("unprivileged user/network namespaces are unavailable");
        return;
    }
    let ovsdb_server = Path::new("/usr/sbin/ovsdb-server");
    let ovs_vswitchd = Path::new("/usr/sbin/ovs-vswitchd");
    let schema = Path::new("/usr/share/openvswitch/vswitch.ovsschema");
    if !ovsdb_server.exists()
        || !ovs_vswitchd.exists()
        || !schema.exists()
        || Command::new("ovsdb-tool")
            .arg("--help")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| !status.success())
            .unwrap_or(true)
    {
        skip("Open vSwitch tools are not installed");
        return;
    }
    let dir = temp_dir("ovs");
    let ovs = dir.join("ovs");
    let netns = dir.join("netns");
    let run = dir.join("run");
    let vlan_yaml = dir.join("vlan.yaml");
    fs::write(
        &vlan_yaml,
        r#"
name: vlan-test
ipbase: 10.50.0.0/24
nodes:
  - name: h1
    ip: 10.50.0.1
  - name: h2
    ip: 10.50.0.2
  - name: s1
    switch_type: OpenvSwitch
links:
  - node_a: h1
    node_b: s1
    vlan: 10
  - node_a: h2
    node_b: s1
    vlan_trunks: [10, 20]
"#,
    )
    .unwrap();
    let flow_commands = dir.join("flows.txt");
    fs::write(
        &flow_commands,
        r#"
dpctl del-flows s1
h1 ping -c 1 -W 1 h2 >/dev/null || echo blocked
dpctl add-flow s1 priority=10,in_port=1,actions=output:2
ovs-ofctl add-flow s1 "priority=20,in_port=2 actions=output:1"
h1 for i in 1 2 3 4 5; do ping -c 1 -W 1 h2 >/dev/null && echo reachable && break; done
dpctl dump-flows
dpctl del-flows s1 in_port=1
sh echo after delete
dpctl dump-flows s1
dpctl add-flow s1 bogus
dpctl dump-flows s9
exit
"#,
    )
    .unwrap();
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for (name, steps) in [
        ("blocked", "{at: 0ms, action: del_flows, switch: s1}"),
        (
            "bad-flow",
            "{at: 0ms, action: add_flow, switch: s1, flow: bogus}",
        ),
        ("bad-switch", "{at: 0ms, action: del_flows, switch: s9}"),
    ] {
        fs::write(
            dir.join(format!("{name}.yaml")),
            format!(
                "duration: 1s\nsteps:\n  - {steps}\nchecks:\n  - {{type: ping, source: h1, target: h2}}\n"
            ),
        )
        .unwrap();
    }
    let script = format!(
        r#"
set -e
cleanup() {{ kill $(cat "{ovs}/ovsdb.pid" 2>/dev/null) $(cat "{ovs}/vswitchd.pid" 2>/dev/null) 2>/dev/null || true; }}
trap cleanup EXIT
mkdir -p "{ovs}"
ovsdb-tool create "{ovs}/conf.db" "{schema}"
"{ovsdb}" --remote=punix:"{ovs}/db.sock" --pidfile="{ovs}/ovsdb.pid" --unixctl="{ovs}/ovsdb.ctl" --no-chdir "{ovs}/conf.db" >"{ovs}/ovsdb.log" 2>&1 &
sleep 0.4
OVS_RUNDIR="{ovs}" "{vswitchd}" unix:"{ovs}/db.sock" --pidfile="{ovs}/vswitchd.pid" --unixctl="{ovs}/vswitchd.ctl" --no-chdir --detach >"{ovs}/vswitchd.log" 2>&1
sleep 0.5
NANONET_NETNS_DIR="{netns}" NANONET_RUN_DIR="{run}" NANONET_OVS_DB_SOCK="{ovs}/db.sock" "{bin}" up --topo single,2 --switch ovs --test pingall
NANONET_NETNS_DIR="{netns}" NANONET_RUN_DIR="{run}" NANONET_OVS_DB_SOCK="{ovs}/db.sock" "{bin}" up --topo single,1 --switch ovs --controller remote,ip=127.0.0.1,6653 --no-repl 2>/dev/null || \
NANONET_NETNS_DIR="{netns}" NANONET_RUN_DIR="{run}" NANONET_OVS_DB_SOCK="{ovs}/db.sock" "{bin}" up --topo single,1 --switch ovs --controller remote,ip=127.0.0.1,port=6653 --no-repl
printf 'ovs-vsctl show\nexit\n' | NANONET_NETNS_DIR="{netns}" NANONET_RUN_DIR="{run}" NANONET_OVS_DB_SOCK="{ovs}/db.sock" "{bin}" up "{vlan}" 
export NANONET_NETNS_DIR="{netns}" NANONET_RUN_DIR="{run}" NANONET_OVS_DB_SOCK="{ovs}/db.sock"
# Static ARP keeps retries left over from the first ping out of the test. OVS may
# apply new flows to recent traffic with a short delay, so the second one retries.
"{bin}" up --topo single,2 --switch ovs --arp <"{flows}" 2>&1 | sed 's/^/flows: /'
"{bin}" run "{examples}/topologies/openvswitch.yaml" --scenario "{examples}/scenarios/openflow.yaml" | sed 's/^/example: /'
for name in blocked bad-flow bad-switch; do
  if "{bin}" run "{examples}/topologies/openvswitch.yaml" --scenario "{dir}/$name.yaml" >"{dir}/$name.log" 2>&1; then exit 1; fi
  sed "s/^/$name: /" "{dir}/$name.log"
done
# Ports added while vswitchd is stalled must still get their own numbers.
kill -STOP $(cat "{ovs}/vswitchd.pid")
(sleep 1; kill -CONT $(cat "{ovs}/vswitchd.pid")) &
printf 'ovs-ofctl --names show s1\nexit\n' | "{bin}" up --topo single,8 --switch ovs | sed 's/^/stalled: /'
"#,
        ovs = ovs.display(),
        schema = schema.display(),
        ovsdb = ovsdb_server.display(),
        vswitchd = ovs_vswitchd.display(),
        netns = netns.display(),
        run = run.display(),
        vlan = vlan_yaml.display(),
        flows = flow_commands.display(),
        examples = examples.display(),
        dir = dir.display(),
        bin = bin(),
    );
    let output = Command::new("unshare")
        .args(["-Urmn", "bash", "-c", &script])
        .output()
        .expect("run OVS smoke test in user namespace");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(stdout.contains("1/1 passed"), "{stdout}");
    assert!(stdout.contains("(tag 10)"), "{stdout}");
    assert!(stdout.contains("(trunks 10,20)"), "{stdout}");

    let flows: String = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("flows: "))
        .map(|line| format!("{line}\n"))
        .collect();
    let (before, after) = flows.split_once("after delete").expect(&flows);
    let position = |needle: &str| before.find(needle).unwrap_or_else(|| panic!("{flows}"));
    assert!(position("blocked") < position("reachable"), "{flows}");
    assert!(before.contains("priority=10,in_port=1 actions=output:2"));
    assert!(before.contains("priority=20,in_port=2 actions=output:1"));
    assert!(!after.contains("in_port=1 "), "{flows}");
    assert!(after.contains("in_port=2 "), "{flows}");
    assert!(after.contains("unknown switch 's9'"), "{flows}");
    assert!(after.contains("must specify an action"), "{flows}");
    let has_line = |prefix: &str, text: &str| {
        stdout
            .lines()
            .any(|line| line.starts_with(prefix) && line.contains(text))
    };
    assert!(has_line("example: ", "PASS: check 1: ping"), "{stdout}");
    assert!(has_line("blocked: ", "FAIL: check 1: ping"), "{stdout}");
    assert!(has_line("bad-flow: ", "must specify an action"), "{stdout}");
    assert!(has_line("bad-switch: ", "unknown switch 's9'"), "{stdout}");
    for port in 1..=8 {
        let entry = stdout.lines().any(|line| {
            line.starts_with(&format!("stalled:  {port}("))
                && line.contains(&format!("-s1-eth{port})"))
        });
        assert!(entry, "port {port}: {stdout}");
    }
    assert_eq!(fs::read_dir(&netns).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&run).unwrap().count(), 0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn nat_topology_deploys_and_forwards_to_root_namespace() {
    if !unshare_available() {
        skip("unprivileged user/network namespaces are unavailable");
        return;
    }
    let dir = temp_dir("nat");
    let netns = dir.join("netns");
    let run = dir.join("run");
    let mut child = Command::new("unshare")
        .args(["-Urmn", "env"])
        .arg(format!("NANONET_NETNS_DIR={}", netns.display()))
        .arg(format!("NANONET_RUN_DIR={}", run.display()))
        .arg(bin())
        .arg("up")
        .arg("--topo")
        .arg("single,2")
        .arg("--ipbase")
        .arg("10.41.0.0/24")
        .arg("--prefixlen")
        .arg("24")
        .arg("--nat")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn nat smoke test");
    {
        use std::io::Write;
        let stdin = child.stdin.as_mut().unwrap();
        writeln!(stdin, "h1 ping -c 1 169.254.0.1").unwrap();
        writeln!(stdin, "exit").unwrap();
    }
    let output = child.wait_with_output().expect("wait for nat smoke test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(stdout.contains("nat0"), "{stdout}");
    assert!(stdout.contains("0% packet loss"), "{stdout}");
    assert_eq!(fs::read_dir(&netns).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&run).unwrap().count(), 0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn no_repl_deploys_and_tears_down() {
    if !unshare_available() {
        skip("unprivileged user/network namespaces are unavailable");
        return;
    }
    let dir = temp_dir("norepl");
    let netns = dir.join("netns");
    let run = dir.join("run");
    let output = Command::new("unshare")
        .args(["-Urmn", "env"])
        .arg(format!("NANONET_NETNS_DIR={}", netns.display()))
        .arg(format!("NANONET_RUN_DIR={}", run.display()))
        .arg(bin())
        .arg("up")
        .arg(example_topology())
        .arg("--no-repl")
        .output()
        .expect("run unshare nanonet up --no-repl");
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read_dir(&netns).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&run).unwrap().count(), 0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn run_scenario_collects_artifacts_and_checks() {
    if !unshare_available() {
        skip("unprivileged user/network namespaces are unavailable");
        return;
    }
    let dir = temp_dir("run");
    let netns = dir.join("netns");
    let run = dir.join("run");
    let artifacts = dir.join("artifacts");
    let scenario = dir.join("scenario.yaml");
    fs::write(
        &scenario,
        r#"
name: smoke
duration: 300ms
steps:
  - at: 50ms
    action: link_down
    a: h1
    b: s1
  - at: 150ms
    action: link_up
    a: h1
    b: s1
  - at: 200ms
    action: link_params
    a: h1
    b: s1
    params: delay=2ms,rev_delay=4ms
checks:
  - type: ping
    source: h1
    target: h2
  - type: latency_max_ms
    source: h1
    target: h2
    max: 200
    samples: 3
"#,
    )
    .unwrap();
    let output = Command::new("unshare")
        .args(["-Urmn", "env"])
        .arg(format!("NANONET_NETNS_DIR={}", netns.display()))
        .arg(format!("NANONET_RUN_DIR={}", run.display()))
        .arg(bin())
        .arg("run")
        .arg(example_topology())
        .arg("--scenario")
        .arg(&scenario)
        .arg("--artifacts")
        .arg(&artifacts)
        .output()
        .expect("run nanonet run in user namespace");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(stdout.contains("PASS: check 1"), "{stdout}");
    assert!(stdout.contains("PASS: check 2"), "{stdout}");
    assert!(artifacts.join("metadata.json").is_file());
    assert!(artifacts.join("topology.json").is_file());
    assert!(artifacts.join("stats.json").is_file());
    assert!(artifacts.join("scenario.json").is_file());
    assert!(artifacts.join("hosts/h1-net.txt").is_file());
    assert_eq!(fs::read_dir(&netns).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&run).unwrap().count(), 0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn upgrade_reports_when_current_version_is_installed() {
    let version = env!("CARGO_PKG_VERSION");
    let output = Command::new(bin())
        .args(["upgrade", "--version", version])
        .output()
        .expect("run nanonet upgrade");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(stdout.contains("already installed"), "{stdout}");
}

#[test]
fn doctor_reports_environment() {
    let output = Command::new(bin())
        .arg("doctor")
        .output()
        .expect("run nanonet doctor");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() || stdout.contains("[fail]"),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(stdout.contains("kernel release"), "{stdout}");
    assert!(stdout.contains("doctor summary"), "{stdout}");
}

#[test]
fn rootless_flag_reexecs_inside_user_namespace() {
    if !unshare_available() {
        skip("unprivileged user/network namespaces are unavailable");
        return;
    }
    let dir = temp_dir("rootless");
    let artifacts = dir.join("artifacts");
    let output = Command::new(bin())
        .arg("--rootless")
        .arg("run")
        .arg(example_topology())
        .arg("--artifacts")
        .arg(&artifacts)
        .output()
        .expect("run rootless nanonet");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "stdout: {stdout}\nstderr: {stderr}"
    );
    assert!(artifacts.join("metadata.json").is_file());
    let _ = fs::remove_dir_all(dir);
}

/// A running daemon, killed when dropped. `address` is what its banner shows.
struct Daemon {
    child: std::process::Child,
    address: String,
}

impl Daemon {
    fn start(run: &Path, args: &[&str]) -> Self {
        use std::io::{BufRead, BufReader};

        let mut child = Command::new(bin())
            .arg("serve")
            .args(args)
            .env("NANONET_RUN_DIR", run)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn daemon");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .expect("read daemon banner");
        let address = line
            .split_once("listening on ")
            .unwrap_or_else(|| panic!("unexpected banner: {line:?}"))
            .1
            .trim()
            .to_string();
        Self { child, address }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn http(
    mut stream: impl std::io::Read + std::io::Write,
    request: &str,
    headers: &str,
    body: &str,
) -> String {
    write!(
        stream,
        "{request} HTTP/1.1\r\nHost: localhost\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

/// Commands in hosts inherit the daemon's limits, and `ping` needs
/// `CAP_NET_RAW`, servers on low ports `CAP_NET_BIND_SERVICE`, and so on.
#[test]
fn systemd_unit_does_not_limit_capabilities_of_host_commands() {
    let unit = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/nanonet.service");
    let unit = fs::read_to_string(unit).unwrap();
    assert!(
        !unit
            .lines()
            .any(|line| line.starts_with("CapabilityBoundingSet=")),
        "{unit}"
    );
}

#[test]
fn daemon_uses_a_private_unix_socket_by_default() {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixStream;

    let dir = temp_dir("daemon-unix");
    let run = dir.join("run");
    let socket = run.join("nanonet.sock");
    let mut daemon = Daemon::start(&run, &[]);
    assert_eq!(daemon.address, format!("unix:{}", socket.display()));
    let mode = fs::metadata(&socket).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    let connect = || UnixStream::connect(&socket).expect("connect to daemon");
    let response = http(connect(), "GET /health", "", "");
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.contains("\"status\":\"ok\""), "{response}");
    let response = http(connect(), "POST /labs", "", "not: [a valid topology");
    assert!(response.starts_with("HTTP/1.1 400"), "{response}");

    // A second daemon must not take over the socket of a running one.
    let second = Command::new(bin())
        .arg("serve")
        .env("NANONET_RUN_DIR", &run)
        .output()
        .unwrap();
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("already listening"));
    let response = http(connect(), "GET /health", "", "");
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");

    // SIGKILL leaves the socket file behind; the next daemon replaces it.
    daemon.child.kill().unwrap();
    daemon.child.wait().unwrap();
    assert!(socket.exists());
    let mut daemon = Daemon::start(&run, &[]);
    let response = http(connect(), "GET /health", "", "");
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");

    // A normal shutdown removes it.
    let pid = daemon.child.id().to_string();
    assert!(Command::new("kill").arg(pid).status().unwrap().success());
    assert!(daemon.child.wait().unwrap().success());
    assert!(!socket.exists());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn daemon_requires_a_token_over_tcp() {
    use std::net::TcpStream;
    use std::os::unix::fs::PermissionsExt;

    const TOKEN: &str = "0123456789abcdef0123";
    let dir = temp_dir("daemon-tcp");
    let run = dir.join("run");
    let token_file = dir.join("token");
    let token_path = token_file.to_str().unwrap();
    let tcp = ["--listen", "127.0.0.1:0"];
    let with_token = [&tcp[..], &["--token-file", token_path]].concat();
    let write_token = |contents: &str, mode: u32| {
        fs::write(&token_file, contents).unwrap();
        fs::set_permissions(&token_file, fs::Permissions::from_mode(mode)).unwrap();
    };
    let refused = |args: &[&str], expected: &str| {
        let output = Command::new(bin())
            .arg("serve")
            .args(args)
            .env("NANONET_RUN_DIR", &run)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(stderr.contains(expected), "{stderr}");
    };

    refused(&tcp, "requires --token-file");
    refused(&with_token, "No such file");
    write_token(TOKEN, 0o644);
    refused(&with_token, "accessible by every user");
    write_token("short\n", 0o600);
    refused(&with_token, "at least 16");
    refused(&["--token-file", token_path], "only applies to TCP");

    write_token(&format!("{TOKEN}\n"), 0o600);
    let daemon = Daemon::start(&run, &with_token);
    let address = daemon.address.strip_prefix("http://").unwrap();
    let get = |request: &str, headers: &str| {
        http(TcpStream::connect(address).unwrap(), request, headers, "")
    };
    for headers in [
        String::new(),
        "Authorization: Bearer \r\n".into(),
        format!("Authorization: Bearer {TOKEN}x\r\n"),
        format!("Authorization: Bearer {}\r\n", &TOKEN[1..]),
        format!("Authorization: Bearer {}4\r\n", &TOKEN[..19]),
        format!("Authorization: Basic {TOKEN}\r\n"),
        format!("Authorization: {TOKEN}\r\n"),
    ] {
        for request in ["GET /health", "GET /labs", "POST /labs", "OPTIONS /labs"] {
            let response = get(request, &headers);
            assert!(
                response.starts_with("HTTP/1.1 401"),
                "{request} {headers:?}: {response}"
            );
        }
    }
    let response = get("GET /labs", &format!("Authorization: Bearer {TOKEN}\r\n"));
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    drop(daemon);
    let _ = fs::remove_dir_all(dir);
}
