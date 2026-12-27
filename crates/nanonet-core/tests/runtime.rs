//! Root/user-namespace integration tests.
//!
//! These tests need `CAP_NET_ADMIN`/`CAP_SYS_ADMIN` (or a user namespace) and
//! are therefore ignored by default. Run them inside a user namespace:
//!
//! ```text
//! unshare -Urmn cargo test -p nanonet --test runtime -- --ignored
//! ```

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use nanonet::config::{LinkParams, SwitchType};
use nanonet::runtime::Runtime;
use nanonet::topology::Topology;

fn temp_root() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("nanonet-core-test-{}-{nanos}", std::process::id()));
    fs::create_dir_all(dir.join("netns")).unwrap();
    fs::create_dir_all(dir.join("run")).unwrap();
    dir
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

fn small_topology(name: &str) -> Topology {
    let mut topology = Topology::new()
        .with_name(name)
        .add_host("t1h1", "10.55.0.1", 24)
        .add_host("t1h2", "10.55.0.2", 24)
        .add_switch("t1s1", SwitchType::LinuxBridge)
        .connect_with_params(
            "t1h1",
            "t1s1",
            LinkParams {
                delay: Some(std::time::Duration::from_millis(1)),
                ..LinkParams::default()
            },
        )
        .connect("t1h2", "t1s1");
    topology.set_host_gateway("t1h1", "10.55.0.254".parse().unwrap());
    topology
        .with_static_arp(true)
        .with_mac_policy(nanonet::config::MacPolicy::Sequential)
        .build()
        .unwrap()
}

#[test]
#[ignore]
fn concurrent_labs_with_same_node_names_are_isolated() {
    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let build = |name: &str, ipbase: &str| {
        Topology::new()
            .with_name(name)
            .with_ipbase(ipbase)
            .add_host_auto("h1", 24)
            .add_host_auto("h2", 24)
            .add_switch("s1", SwitchType::LinuxBridge)
            .connect("h1", "s1")
            .connect("h2", "s1")
            .build()
            .unwrap()
    };
    let (result_a, result_b) = std::thread::scope(|scope| {
        let a = scope.spawn(|| {
            let runtime = Runtime::deploy(build("lab-a", "10.60.0.0/24")).unwrap();
            let summary = runtime.ping_all(2);
            (summary, runtime)
        });
        let b = scope.spawn(|| {
            let runtime = Runtime::deploy(build("lab-b", "10.61.0.0/24")).unwrap();
            let summary = runtime.ping_all(2);
            (summary, runtime)
        });
        (a.join().unwrap(), b.join().unwrap())
    });
    let (summary_a, runtime_a) = result_a;
    let (summary_b, runtime_b) = result_b;
    assert!(summary_a.success(), "{:?}", summary_a.failures);
    assert!(summary_b.success(), "{:?}", summary_b.failures);
    assert_ne!(
        runtime_a.switch("s1").unwrap().kernel_name(),
        runtime_b.switch("s1").unwrap().kernel_name()
    );
    drop(runtime_a);
    drop(runtime_b);
    let _ = fs::remove_dir_all(root);
}

#[test]
#[ignore]
fn labs_with_the_same_name_can_be_cleaned_separately() {
    use nanonet::runtime::state;

    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let first = Runtime::deploy(small_topology("same-name")).unwrap();
    let second = Runtime::deploy(small_topology("same-name")).unwrap();
    assert_eq!(state::list().unwrap().len(), 2);

    // Removing one lab must leave the other's state for `nanonet clean`.
    drop(first);
    let states = state::list().unwrap();
    assert_eq!(states.len(), 1);
    assert_eq!(
        states[0].state.bridges,
        [second.switch("t1s1").unwrap().kernel_name()]
    );

    // Clean up as after a crash, without running the lab's own teardown.
    std::mem::forget(second);
    assert_eq!(state::cleanup(&states[0].state), Vec::<String>::new());
    assert_eq!(fs::read_dir(root.join("netns")).unwrap().count(), 0);
    let _ = fs::remove_dir_all(root);
}

#[test]
#[ignore]
fn cleaning_a_crashed_lab_removes_links_between_switches() {
    use nanonet::runtime::state;

    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let topology = Topology::new()
        .with_name("crashed-switches")
        .add_host("h1", "10.62.0.1", 24)
        .add_switch("s1", SwitchType::LinuxBridge)
        .add_switch("s2", SwitchType::LinuxBridge)
        .connect("h1", "s1")
        .connect("s1", "s2")
        .build()
        .unwrap();
    let runtime = Runtime::deploy(topology).unwrap();
    let states = state::list().unwrap();
    assert_eq!(states.len(), 1);
    let bridge = runtime.switch("s1").unwrap().kernel_name();
    let prefix = bridge.strip_suffix("s1").unwrap().to_string();
    let interfaces = || {
        let output = std::process::Command::new("ip")
            .args(["-o", "link"])
            .output()
            .unwrap();
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .filter(|line| line.contains(&prefix))
            .count()
    };
    // Two bridges, both ends of s1-s2 and the switch end of h1-s1.
    assert_eq!(interfaces(), 5);

    // Clean up as after a crash, without running the lab's own teardown.
    std::mem::forget(runtime);
    assert_eq!(state::cleanup(&states[0].state), Vec::<String>::new());
    assert_eq!(interfaces(), 0);
    let _ = fs::remove_dir_all(root);
}

#[test]
#[ignore]
fn node_names_resolve_inside_hosts() {
    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let system_hosts = fs::read("/etc/hosts").unwrap();
    let runtime = Runtime::deploy(small_topology("names")).unwrap();
    let host = runtime.host("t1h1").unwrap();

    let ping = host.output_shell("ping -c 1 -W 2 t1h2").unwrap();
    assert!(
        ping.status.success(),
        "{}",
        String::from_utf8_lossy(&ping.stderr)
    );
    let status = host.run_program("ping", &["-c", "1", "-W", "2", "t1h2"]);
    assert!(status.unwrap().success());

    // The machine's entries are kept, and its file is left untouched.
    let inside = host.output_shell("cat /etc/hosts").unwrap().stdout;
    assert!(inside.ends_with(&system_hosts));
    assert_eq!(fs::read("/etc/hosts").unwrap(), system_hosts);

    drop(runtime);
    assert_eq!(fs::read_dir(root.join("netns")).unwrap().count(), 0);
    let _ = fs::remove_dir_all(root);
}

#[test]
#[ignore]
fn router_forwarding_is_enabled_inside_host_namespace() {
    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let mut topology = Topology::new()
        .with_name("router-forwarding")
        .with_ipbase("10.58.0.0/24")
        .add_host("r1", "10.58.0.1", 24)
        .add_host("h1", "10.58.0.2", 24)
        .add_switch("s1", SwitchType::LinuxBridge)
        .connect("r1", "s1")
        .connect("h1", "s1");
    assert!(topology.set_host_forwarding("r1", true));
    let topology = topology.build().unwrap();
    let runtime = Runtime::deploy(topology).unwrap();
    let forwarding = runtime
        .host("r1")
        .unwrap()
        .output_shell("cat /proc/sys/net/ipv4/ip_forward")
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&forwarding.stdout).trim(), "1");
    // The non-router host must not be configured as a router, but its ambient
    // namespace sysctl default can differ between kernels/runners, so assert
    // the configuration flag rather than assuming a default kernel value.
    assert!(!runtime.host("h1").unwrap().forwarding());
    drop(runtime);
    let _ = fs::remove_dir_all(root);
}

#[test]
#[ignore]
fn teardown_kills_processes_running_inside_namespaces() {
    let root = temp_root();
    // SAFETY: this test runs alone under the `--ignored` filter.
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }

    let runtime = Runtime::deploy(small_topology("teardown-test")).unwrap();
    assert_eq!(runtime.ping_all(1).passed, 1);

    let pid_file = root.join("bg.pid");
    let host = runtime.host("t1h1").unwrap();
    let status = host
        .run_shell(&format!(
            "sleep 300 >/dev/null 2>&1 & echo $! > {}",
            pid_file.display()
        ))
        .unwrap();
    assert!(status.success());
    let pid: u32 = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(nanonet::runtime::state::pid_alive(pid));

    drop(runtime);

    // Give the kernel a moment to reap the killed process.
    for _ in 0..50 {
        if !nanonet::runtime::state::pid_alive(pid) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        !nanonet::runtime::state::pid_alive(pid),
        "background process {pid} survived teardown"
    );
    let _ = fs::remove_dir_all(root);
}

/// Needs a delegated cgroup; see "CPU limits" in docs/operations.md.
#[test]
#[ignore]
fn host_cpu_limit_is_enforced_and_cleaned_up() {
    let Some(base) = std::env::var_os("NANONET_CGROUP_DIR").map(PathBuf::from) else {
        skip("NANONET_CGROUP_DIR is not set");
        return;
    };
    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let mut topology = small_topology("cpu-limit");
    assert!(topology.set_host_cpu("t1h1", 0.2));
    let runtime = Runtime::deploy(topology).unwrap();
    let cgroup_of = |host: &str| {
        let output = runtime
            .host(host)
            .unwrap()
            .output_shell("cat /proc/self/cgroup")
            .unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    assert!(cgroup_of("t1h1").trim().ends_with("/host-t1h1"));
    assert!(!cgroup_of("t1h2").contains("/host-"));

    let labs: Vec<PathBuf> = fs::read_dir(&base)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.join("host-t1h1").is_dir())
        .collect();
    assert_eq!(labs.len(), 1);
    let host_cgroup = labs[0].join("host-t1h1");
    let usage = || -> u64 {
        fs::read_to_string(host_cgroup.join("cpu.stat"))
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("usage_usec "))
            .unwrap()
            .parse()
            .unwrap()
    };

    // The limit covers all of a host's processes together: two busy loops
    // would use about 4 s of CPU time without it, and get about 0.4 s with it.
    let before = usage();
    let busy = "timeout 2 sh -c 'while :; do :; done'";
    let host = runtime.host("t1h1").unwrap();
    host.run_shell(&format!("{busy} & {busy}; wait")).unwrap();
    let used = usage() - before;
    assert!((200_000..800_000).contains(&used), "used {used} us");

    // A process that left the host's network namespace is still cleaned up.
    host.run_shell("unshare -n sleep 300 >/dev/null 2>&1 &")
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(200));
    drop(runtime);
    assert!(!labs[0].exists(), "cgroup survived teardown");
    let _ = fs::remove_dir_all(root);
}

#[test]
#[ignore]
fn sequential_macs_static_arp_and_gateway_are_configured() {
    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let runtime = Runtime::deploy(small_topology("addr-config-test")).unwrap();
    let h1 = runtime.host("t1h1").unwrap();
    assert_eq!(h1.mac(), Some([0, 0, 0, 0, 0, 1]));
    let output = h1.output_shell("ip -o neigh show").unwrap();
    let neigh = String::from_utf8_lossy(&output.stdout);
    assert!(neigh.contains("10.55.0.2"), "{neigh}");
    assert!(neigh.contains("PERMANENT"), "{neigh}");
    let output = h1.output_shell("ip route show default").unwrap();
    let routes = String::from_utf8_lossy(&output.stdout);
    assert!(routes.contains("via 10.55.0.254"), "{routes}");
    drop(runtime);
    let _ = fs::remove_dir_all(root);
}

#[test]
#[ignore]
fn nat_gateway_routes_to_root_and_restores_forwarding() {
    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let before = fs::read_to_string("/proc/sys/net/ipv4/ip_forward").ok();
    let mut topology = Topology::new()
        .with_name("nat-test")
        .with_ipbase("10.56.0.0/24")
        .add_host("t2h1", "10.56.0.1", 24)
        .add_switch("t2s1", SwitchType::LinuxBridge)
        .connect("t2h1", "t2s1");
    topology = topology.with_nat(true).build().unwrap();
    let runtime = Runtime::deploy(topology).unwrap();
    assert!(runtime.nat_gateway().is_some());
    let h1 = runtime.host("t2h1").unwrap();
    let route_output = h1.output_shell("ip route show default").unwrap();
    let routes = String::from_utf8_lossy(&route_output.stdout);
    assert!(routes.contains("via 10.56.0.2"), "{routes}");
    let ping_output = h1.output_shell("ping -c 1 -W 1 169.254.0.1").unwrap();
    assert!(ping_output.status.success());
    drop(runtime);
    let after = fs::read_to_string("/proc/sys/net/ipv4/ip_forward").ok();
    assert_eq!(before, after);
    let _ = fs::remove_dir_all(root);
}

#[test]
#[ignore]
fn nat_labs_can_run_side_by_side() {
    use nanonet::runtime::state;

    const IP_FORWARD: &str = "/proc/sys/net/ipv4/ip_forward";
    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let deploy = |name: &str, ipbase: &str| {
        let topology = Topology::new()
            .with_name(name)
            .with_ipbase(ipbase)
            .add_host_auto("h1", 24)
            .add_switch("s1", SwitchType::LinuxBridge)
            .connect("h1", "s1")
            .with_nat(true)
            .build()
            .unwrap();
        Runtime::deploy(topology)
    };
    let forwarding = || fs::read_to_string(IP_FORWARD).unwrap().trim().to_string();
    // From the root namespace, so that it needs the right route to the lab.
    let reachable = |runtime: &Runtime| {
        let address = runtime.host("h1").unwrap().ip().unwrap().to_string();
        std::process::Command::new("ping")
            .args(["-c", "1", "-W", "1", &address])
            .output()
            .unwrap()
            .status
            .success()
    };
    let original = forwarding();
    fs::write(IP_FORWARD, "0").unwrap();

    let first = deploy("nat-first", "10.58.0.0/24").unwrap();
    let second = deploy("nat-second", "10.59.0.0/24").unwrap();
    let error = deploy("nat-conflict", "10.58.0.0/24").err().unwrap();
    assert!(error.to_string().contains("another ipbase"), "{error}");
    assert!(reachable(&first));
    assert!(reachable(&second));
    drop(first);
    assert_eq!(forwarding(), "1", "the second lab still needs forwarding");
    assert!(reachable(&second));
    drop(second);
    assert_eq!(forwarding(), "0");

    // A crashed lab keeps forwarding on until it is cleaned.
    let crashed = deploy("nat-crashed", "10.58.0.0/24").unwrap();
    let running = deploy("nat-running", "10.59.0.0/24").unwrap();
    std::mem::forget(crashed);
    drop(running);
    let states = state::list().unwrap();
    assert_eq!(states.len(), 1);
    assert_eq!(state::cleanup(&states[0].state), Vec::<String>::new());
    assert_eq!(forwarding(), "0");

    fs::write(IP_FORWARD, original).unwrap();
    let _ = fs::remove_dir_all(root);
}

fn two_host_link(name: &str, params: LinkParams, reverse: Option<LinkParams>) -> Topology {
    let topology = Topology::new()
        .with_name(name)
        .with_ipbase("10.57.0.0/24")
        .add_host("a1", "10.57.0.1", 24)
        .add_host("a2", "10.57.0.2", 24);
    let topology = match reverse {
        Some(reverse) => topology.connect_directional("a1", "a2", params, reverse),
        None => topology.connect_with_params("a1", "a2", params),
    };
    topology.build().unwrap()
}

#[test]
#[ignore]
fn symmetric_delay_is_one_way_per_direction() {
    use std::time::Duration;
    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let params = LinkParams {
        delay: Some(Duration::from_millis(15)),
        ..LinkParams::default()
    };
    let runtime = Runtime::deploy(two_host_link("delay-symmetry", params, None)).unwrap();
    let stats = runtime.ping_stats("a1", "a2", 4, 1).unwrap();
    assert!(stats.success(), "{stats:?}");
    let avg = stats.rtt_avg_ms.expect("ping reports RTT");
    // One 15 ms qdisc in each direction => roughly 30 ms round trip.
    assert!(
        (24.0..90.0).contains(&avg),
        "expected ~30 ms RTT for 15 ms per-direction delay, got {avg} ms"
    );
    drop(runtime);
    let _ = fs::remove_dir_all(root);
}

#[test]
#[ignore]
fn asymmetric_delay_sums_both_directions() {
    use std::time::Duration;
    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let forward = LinkParams {
        delay: Some(Duration::from_millis(5)),
        ..LinkParams::default()
    };
    let reverse = LinkParams {
        delay: Some(Duration::from_millis(35)),
        ..LinkParams::default()
    };
    let runtime =
        Runtime::deploy(two_host_link("delay-asymmetry", forward, Some(reverse))).unwrap();
    let stats = runtime.ping_stats("a1", "a2", 4, 1).unwrap();
    assert!(stats.success(), "{stats:?}");
    let avg = stats.rtt_avg_ms.expect("ping reports RTT");
    // 5 ms forward + 35 ms reverse => roughly 40 ms round trip.
    assert!(
        (32.0..120.0).contains(&avg),
        "expected ~40 ms RTT for asymmetric 5/35 ms delay, got {avg} ms"
    );
    drop(runtime);
    let _ = fs::remove_dir_all(root);
}

#[test]
#[ignore]
fn bandwidth_and_delay_shaping_compose() {
    use std::time::Duration;
    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let params = LinkParams {
        bandwidth_kbps: Some(20_000),
        delay: Some(Duration::from_millis(10)),
        ..LinkParams::default()
    };
    let runtime = Runtime::deploy(two_host_link("bandwidth-delay", params, None)).unwrap();
    let stats = runtime.ping_stats("a1", "a2", 4, 1).unwrap();
    assert!(stats.success(), "{stats:?}");
    let avg = stats.rtt_avg_ms.expect("ping reports RTT");
    assert!(
        (16.0..90.0).contains(&avg),
        "expected ~20 ms RTT with HTB + netem delay, got {avg} ms"
    );
    drop(runtime);
    let _ = fs::remove_dir_all(root);
}

#[test]
#[ignore]
fn bandwidth_shaping_is_within_tolerance() {
    if std::process::Command::new("iperf")
        .arg("--version")
        .output()
        .map(|o| !o.status.success())
        .unwrap_or(true)
        && std::process::Command::new("iperf3")
            .arg("--version")
            .output()
            .map(|o| !o.status.success())
            .unwrap_or(true)
    {
        skip("iperf/iperf3 unavailable");
        return;
    }
    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let params = LinkParams {
        bandwidth_kbps: Some(20_000),
        ..LinkParams::default()
    };
    let runtime = Runtime::deploy(two_host_link("bandwidth", params, None)).unwrap();
    let result = runtime.iperf_pair("a1", "a2", 2).unwrap();
    let mbps = result.mbps.expect("iperf reports throughput");
    assert!(
        (5.0..32.0).contains(&mbps),
        "expected ~20 Mbits/sec with 20 Mbps shaping, got {mbps}"
    );
    drop(runtime);
    let _ = fs::remove_dir_all(root);
}

#[test]
#[ignore]
fn link_shaping_can_be_cleared() {
    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let runtime = Runtime::deploy(small_topology("clear-test")).unwrap();
    assert_eq!(
        runtime
            .set_link_params("t1h1", "t1s1", &LinkParams::default())
            .unwrap(),
        1
    );
    assert_eq!(
        runtime
            .set_link_params("t1h1", "t1s1", &LinkParams::default())
            .unwrap(),
        1
    );
    let params = LinkParams {
        delay: Some(std::time::Duration::from_millis(5)),
        loss: Some(1.0),
        ..LinkParams::default()
    };
    assert_eq!(runtime.set_link_params("t1h1", "t1s1", &params).unwrap(), 1);
    drop(runtime);
    let _ = fs::remove_dir_all(root);
}

#[test]
#[ignore]
fn ping_stats_reports_total_loss_when_link_is_down() {
    let root = temp_root();
    unsafe {
        std::env::set_var("NANONET_NETNS_DIR", root.join("netns"));
        std::env::set_var("NANONET_RUN_DIR", root.join("run"));
    }
    let runtime = Runtime::deploy(small_topology("ping-link-down")).unwrap();
    runtime.set_link_state("t1h1", "t1s1", false).unwrap();
    let stats = runtime.ping_stats("t1h1", "t1h2", 2, 1).unwrap();
    assert_eq!(stats.received, 0);
    assert_eq!(stats.loss_percent, 100.0);
    drop(runtime);
    let _ = fs::remove_dir_all(root);
}
