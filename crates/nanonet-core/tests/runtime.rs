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
