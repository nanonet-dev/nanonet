use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use clap::{Parser, Subcommand, ValueEnum};
use nanonet::config::{ControllerSpec, MacPolicy, SwitchType};
use nanonet::experiment::{Scenario, run_scenario};
use nanonet::runtime::{Namespace, Runtime, state};
use nanonet::topology::{Topology, parse_link_params};
use signal_hook::consts::{SIGINT, SIGTERM};
use tracing_subscriber::EnvFilter;

mod daemon;
mod repl;
mod update;

#[derive(Parser)]
#[command(
    name = "nanonet",
    version,
    about = "Native Rust network emulator with an interactive shell"
)]
struct Cli {
    /// Re-exec inside an unprivileged user namespace with default temp directories.
    #[arg(long, global = true)]
    rootless: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Deploy a topology from a YAML file and open the interactive shell.
    Up(UpArgs),
    /// Parse and validate a topology without touching the kernel.
    Validate {
        /// YAML topology file.
        topology: PathBuf,
    },
    /// List running or leftover nanonet topologies.
    List,
    /// Remove namespaces and bridges left behind by crashed runs.
    Clean {
        /// Clean resources even if their owning process is still alive.
        #[arg(long)]
        force: bool,
    },
    /// Run a command inside an already-deployed host namespace.
    Exec {
        /// Host name, e.g. h1.
        host: String,
        /// Command and arguments (use `--` before command options).
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// Deploy a topology, optionally run a scenario, collect artifacts and tear down.
    Run(RunArgs),
    /// Run the HTTP/JSON control-plane daemon.
    Serve {
        /// Where to listen: `unix:<path>` or a TCP address such as
        /// 127.0.0.1:8080, which needs --token-file. Defaults to
        /// nanonet.sock in the state directory (/run/nanonet).
        #[arg(long)]
        listen: Option<String>,
        /// File holding the token that TCP clients must send as
        /// `Authorization: Bearer <token>`.
        #[arg(long)]
        token_file: Option<PathBuf>,
    },
    /// Check kernel, capabilities, namespace and tool prerequisites.
    Doctor,
    /// Download and install the latest nanonet release, replacing this binary.
    Upgrade {
        /// Release tag to install instead of the latest release (vX.Y.Z).
        #[arg(long)]
        version: Option<String>,
        /// Reinstall even when the requested version is already installed.
        #[arg(long)]
        force: bool,
    },
    /// Remove the installed nanonet binary.
    Uninstall,
}

#[derive(Parser)]
struct RunArgs {
    /// YAML topology file.
    topology: PathBuf,
    /// Scenario YAML file with timed steps and checks.
    #[arg(long)]
    scenario: Option<PathBuf>,
    /// Directory for experiment artifacts (metadata, topology, stats, host diagnostics).
    #[arg(long)]
    artifacts: Option<PathBuf>,
    /// Override the IPv4 range used for automatic addressing.
    #[arg(long)]
    ipbase: Option<String>,
    /// Override the topology name.
    #[arg(long)]
    name: Option<String>,
}

#[derive(Parser)]
struct UpArgs {
    /// YAML topology file (optional when --topo is used).
    topology: Option<PathBuf>,

    /// Build a built-in topology template: single, reversed, linear, tree or torus.
    #[arg(long)]
    topo: Option<String>,

    /// Switch backend: linuxbridge (default) or openvswitch.
    #[arg(long = "switch")]
    switch_backend: Option<String>,

    /// Controller specification: none, default/standalone, remote,ip=...,port=... or cmd=...
    #[arg(long)]
    controller: Option<String>,

    /// Use deterministic sequential MAC addresses.
    #[arg(long)]
    mac: bool,

    /// Install static ARP/NDP entries for all host pairs.
    #[arg(long)]
    arp: bool,

    /// Add a NAT gateway node connected to the first switch.
    #[arg(long)]
    nat: bool,

    /// Run a test after deployment instead of opening the shell.
    #[arg(long, value_enum)]
    test: Option<TestKind>,

    /// Deploy and immediately tear down (useful for smoke tests).
    #[arg(long)]
    no_repl: bool,

    /// Override the topology name.
    #[arg(long)]
    name: Option<String>,

    /// Override the IPv4 range used for automatic addressing.
    #[arg(long)]
    ipbase: Option<String>,

    /// IPv6 range used for automatic address allocation.
    #[arg(long)]
    ipbase6: Option<String>,

    /// Prefix length applied to hosts.
    #[arg(long = "prefixlen")]
    prefix_len: Option<u8>,

    /// Default link parameters, e.g. tc,bw=10,delay=5ms,loss=1.
    #[arg(long = "link")]
    link: Option<String>,

    /// Only remove stale nanonet resources, like `nanonet clean`, and exit.
    #[arg(long)]
    clean: bool,

    /// Start the interactive shell with command echo disabled.
    #[arg(long)]
    noecho: bool,

    /// Open an xterm window for every host after deployment.
    #[arg(long)]
    xterm: bool,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum TestKind {
    Pingall,
    Pingpair,
    Iperf,
}

/// Longer than the 5 s interval at which OVS refreshes the connection status.
const CONTROLLER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(12);

fn main() -> ExitCode {
    init_tracing();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("nanonet: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> nanonet::Result<()> {
    let cli = Cli::parse();
    let shutdown = Arc::new(AtomicBool::new(false));
    // `up` tells Ctrl-C apart from SIGTERM: in its shell, Ctrl-C only stops
    // the current command. Everything else treats both as a shutdown request.
    let interrupted = if matches!(cli.command, Some(Command::Up(_))) {
        Arc::new(AtomicBool::new(false))
    } else {
        Arc::clone(&shutdown)
    };
    for (signal, flag) in [(SIGINT, &interrupted), (SIGTERM, &shutdown)] {
        if let Err(e) = signal_hook::flag::register(signal, Arc::clone(flag)) {
            tracing::warn!("cannot register signal handler: {e}");
        }
    }

    if cli.rootless && std::env::var_os("NANONET_ROOTLESS").is_none() {
        return reexec_rootless();
    }
    match cli.command {
        Some(Command::Up(args)) => command_up(args, &shutdown, &interrupted),
        Some(Command::Validate { topology }) => command_validate(&topology),
        Some(Command::List) => command_list(),
        Some(Command::Clean { force }) => command_clean(force),
        Some(Command::Exec { host, command }) => command_exec(&host, &command),
        Some(Command::Run(args)) => command_run(args),
        Some(Command::Serve { listen, token_file }) => {
            daemon::serve(listen.as_deref(), token_file.as_deref(), &shutdown)
        }
        Some(Command::Doctor) => command_doctor(),
        Some(Command::Upgrade { version, force }) => update::upgrade(version.as_deref(), force),
        Some(Command::Uninstall) => update::uninstall(),
        None => {
            use clap::CommandFactory;
            Cli::command().print_help()?;
            println!();
            Ok(())
        }
    }
}

fn reexec_rootless() -> nanonet::Result<()> {
    let executable = std::env::current_exe()?;
    let args: Vec<std::ffi::OsString> = std::env::args_os()
        .skip(1)
        .filter(|arg| arg != "--rootless")
        .collect();
    let uid = unsafe { libc::geteuid() };
    let base = std::env::temp_dir().join(format!("nanonet-{uid}"));
    let mut command = std::process::Command::new("unshare");
    command
        .args(["-Urmn", "--"])
        .arg(&executable)
        .args(&args)
        .env("NANONET_ROOTLESS", "1");
    if std::env::var_os("NANONET_NETNS_DIR").is_none() {
        command.env("NANONET_NETNS_DIR", base.join("netns"));
    }
    if std::env::var_os("NANONET_RUN_DIR").is_none() {
        command.env("NANONET_RUN_DIR", base.join("run"));
    }
    let status = command.status().map_err(|error| {
        nanonet::Error::Command(format!(
            "cannot start rootless user namespace via unshare: {error}"
        ))
    })?;
    if !status.success() {
        return Err(nanonet::Error::Command(format!(
            "rootless namespace command failed with {status}"
        )));
    }
    Ok(())
}

fn command_doctor() -> nanonet::Result<()> {
    let mut failures = 0usize;
    let mut warnings = 0usize;
    let report = |level: &str, message: &str| {
        println!("[{level}] {message}");
    };

    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|value| value.trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string());
    report("ok", &format!("kernel release {kernel}"));

    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let capabilities = status
        .lines()
        .find_map(|line| line.strip_prefix("CapEff:"))
        .and_then(|value| u64::from_str_radix(value.trim(), 16).ok())
        .unwrap_or(0);
    let net_admin = capabilities & (1u64 << 12) != 0;
    let sys_admin = capabilities & (1u64 << 21) != 0;
    let euid = unsafe { libc::geteuid() };
    if net_admin && sys_admin {
        report("ok", "CAP_NET_ADMIN and CAP_SYS_ADMIN are available");
    } else if euid == 0 {
        report("warn", "running as root but capabilities look restricted");
        warnings += 1;
    } else {
        report(
            "warn",
            "not running with CAP_NET_ADMIN/CAP_SYS_ADMIN (use sudo or --rootless)",
        );
        warnings += 1;
    }

    let max_user_ns = std::fs::read_to_string("/proc/sys/user/max_user_namespaces")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let rootless_probe = std::process::Command::new("unshare")
        .args(["-Urn", "true"])
        .status()
        .map(|status| status.success())
        .unwrap_or(false);
    if rootless_probe {
        report("ok", "unprivileged user/network namespaces are available");
    } else {
        let message =
            format!("unprivileged user namespaces unavailable (max_user_namespaces={max_user_ns})");
        if net_admin && sys_admin {
            report("warn", &message);
            warnings += 1;
        } else {
            report("fail", &message);
            failures += 1;
        }
    }

    let netns_dir = std::env::var_os("NANONET_NETNS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run/netns"));
    match probe_directory(&netns_dir) {
        Ok(()) => report(
            "ok",
            &format!("namespace directory writable: {}", netns_dir.display()),
        ),
        Err(error) => {
            let level = if rootless_probe { "warn" } else { "fail" };
            report(
                level,
                &format!(
                    "namespace directory {} not writable: {error}",
                    netns_dir.display()
                ),
            );
            if rootless_probe {
                warnings += 1;
            } else {
                failures += 1;
            }
        }
    }
    let run_dir = std::env::var_os("NANONET_RUN_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/run/nanonet"));
    match probe_directory(&run_dir) {
        Ok(()) => report(
            "ok",
            &format!("state directory writable: {}", run_dir.display()),
        ),
        Err(error) => {
            report(
                "warn",
                &format!(
                    "state directory {} not writable: {error}",
                    run_dir.display()
                ),
            );
            warnings += 1;
        }
    }

    match std::fs::read_to_string("/proc/sys/net/ipv4/ip_forward") {
        Ok(value) => report("ok", &format!("ip_forward currently {}", value.trim())),
        Err(error) => {
            report("warn", &format!("cannot read ip_forward: {error}"));
            warnings += 1;
        }
    }
    if std::path::Path::new("/sys/fs/cgroup/cgroup.controllers").exists() {
        let controllers =
            std::fs::read_to_string("/sys/fs/cgroup/cgroup.controllers").unwrap_or_default();
        report(
            "ok",
            &format!("cgroup v2 mounted (controllers: {})", controllers.trim()),
        );
    } else {
        report("warn", "cgroup v2 controllers not detected");
        warnings += 1;
    }

    for tool in [
        "ping",
        "iperf",
        "iperf3",
        "tcpdump",
        "ovsdb-server",
        "ovs-vswitchd",
        "ovs-ofctl",
        "xterm",
        "iptables",
        "nft",
    ] {
        let present = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("command -v {tool} >/dev/null 2>&1")])
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        if present {
            report("ok", &format!("optional tool available: {tool}"));
        } else {
            report("warn", &format!("optional tool missing: {tool}"));
            warnings += 1;
        }
    }
    let ovs_socket = std::env::var_os("NANONET_OVS_DB_SOCK")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/var/run/openvswitch/db.sock"));
    if ovs_socket.exists() {
        report(
            "ok",
            &format!("OVSDB socket found: {}", ovs_socket.display()),
        );
    } else {
        report(
            "warn",
            &format!("OVSDB socket not found: {}", ovs_socket.display()),
        );
        warnings += 1;
    }

    println!("*** doctor summary: {failures} failure(s), {warnings} warning(s)");
    if failures > 0 {
        return Err(nanonet::Error::Command(
            "doctor found blocking issues".into(),
        ));
    }
    Ok(())
}

fn probe_directory(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let probe = dir.join(format!(".nanonet-doctor-{}", std::process::id()));
    std::fs::write(&probe, b"probe")?;
    std::fs::remove_file(probe)?;
    Ok(())
}

fn command_up(
    args: UpArgs,
    shutdown: &AtomicBool,
    interrupted: &AtomicBool,
) -> nanonet::Result<()> {
    if args.clean {
        return command_clean(false);
    }

    let switch_type = match &args.switch_backend {
        Some(value) => parse_switch_type(value)?,
        None => SwitchType::LinuxBridge,
    };

    let mut topology = match (&args.topology, &args.topo) {
        (Some(path), None) => Topology::from_yaml(path)?,
        (None, Some(spec)) => Topology::from_template(spec, switch_type.clone())?,
        (Some(_), Some(_)) => {
            return Err(nanonet::Error::Command(
                "specify either a topology file or --topo, not both".into(),
            ));
        }
        (None, None) => {
            return Err(nanonet::Error::Command(
                "missing topology file or --topo <spec>".into(),
            ));
        }
    };
    if args.topo.is_none() && args.switch_backend.is_some() {
        topology.override_switch_type(switch_type);
    }
    if let Some(name) = args.name {
        topology = topology.with_name(&name);
    }
    if let Some(ipbase) = args.ipbase {
        topology = topology.with_ipbase(&ipbase);
    }
    if let Some(ipbase6) = args.ipbase6 {
        topology = topology.with_ipbase6(&ipbase6);
    }
    if let Some(prefix_len) = args.prefix_len {
        topology = topology.with_prefix_len(prefix_len);
    }
    if let Some(link_spec) = args.link {
        topology.override_link_params(parse_link_params(&link_spec)?);
    }
    if let Some(controller) = args.controller {
        let spec = ControllerSpec::parse(&controller).map_err(nanonet::Error::Config)?;
        topology = topology.with_controller(spec);
    }
    if args.mac {
        topology = topology.with_mac_policy(MacPolicy::Sequential);
    }
    if args.arp {
        topology = topology.with_static_arp(true);
    }
    if args.nat {
        topology = topology.with_nat(true);
    }
    let topology = topology.build()?;
    print_topology(&topology);

    let runtime = Runtime::deploy(topology)?;
    println!(
        "*** deployed {} host(s), {} bridge(s), {} link(s)",
        runtime.hosts().len(),
        runtime.bridges().len(),
        runtime.links().len()
    );

    if let Some(test) = args.test {
        wait_for_controllers(&runtime)?;
        return run_test(&runtime, test);
    }

    if args.no_repl {
        println!("*** tearing down (--no-repl)");
        return Ok(());
    }

    if args.xterm {
        for host in runtime.hosts() {
            let _child =
                host.spawn_background_program("xterm", &["-T", host.name(), "-e", "/bin/sh"])?;
        }
    }

    repl::run(&runtime, shutdown, interrupted, args.noecho)
}

fn command_run(args: RunArgs) -> nanonet::Result<()> {
    let mut topology = Topology::from_yaml(&args.topology)?;
    if let Some(name) = args.name {
        topology = topology.with_name(&name);
    }
    if let Some(ipbase) = args.ipbase {
        topology = topology.with_ipbase(&ipbase);
    }
    let topology = topology.build()?;
    print_topology(&topology);
    let scenario = match &args.scenario {
        Some(path) => Some(Scenario::from_yaml(path)?),
        None => None,
    };
    let runtime = Runtime::deploy(topology)?;
    println!(
        "*** deployed {} host(s), {} bridge(s), {} link(s)",
        runtime.hosts().len(),
        runtime.bridges().len(),
        runtime.links().len()
    );

    let mut failed = false;
    if let Some(scenario) = &scenario {
        wait_for_controllers(&runtime)?;
        println!(
            "*** running scenario '{}'",
            scenario.name.as_deref().unwrap_or("unnamed")
        );
        let report = run_scenario(&runtime, scenario, || false)?;
        for result in &report.results {
            println!(
                "*** {}: {} ({})",
                if result.passed { "PASS" } else { "FAIL" },
                result.name,
                result.detail
            );
        }
        failed = !report.passed();
        if let Some(dir) = &args.artifacts {
            std::fs::create_dir_all(dir)?;
            let results: Vec<_> = report
                .results
                .iter()
                .map(|result| {
                    serde_json::json!({
                        "name": result.name,
                        "passed": result.passed,
                        "detail": result.detail,
                    })
                })
                .collect();
            std::fs::write(
                dir.join("scenario.json"),
                serde_json::to_vec_pretty(&serde_json::json!(results))
                    .map_err(|e| nanonet::Error::Command(e.to_string()))?,
            )?;
        }
    }

    if let Some(dir) = &args.artifacts {
        runtime.collect_artifacts(dir)?;
        println!("*** artifacts written to {}", dir.display());
    }

    if failed {
        return Err(nanonet::Error::Command("scenario checks failed".into()));
    }
    Ok(())
}

fn parse_switch_type(value: &str) -> nanonet::Result<SwitchType> {
    let normalized = value.to_ascii_lowercase().replace(['_', '-'], "");
    match normalized.as_str() {
        "linuxbridge" | "bridge" | "lxbr" => Ok(SwitchType::LinuxBridge),
        "openvswitch" | "ovs" | "ovsk" | "ovsl" => Ok(SwitchType::OpenvSwitch { controller: None }),
        other => Err(nanonet::Error::Config(format!(
            "unknown switch backend '{other}' (use linuxbridge or openvswitch)"
        ))),
    }
}

/// Give switches time to reach their controller before measuring anything.
fn wait_for_controllers(runtime: &Runtime) -> nanonet::Result<()> {
    if runtime.bridges().iter().all(|s| s.controller().is_none()) {
        return Ok(());
    }
    println!("*** waiting for switches to connect to their controller");
    let missing = runtime.wait_for_controllers(CONTROLLER_TIMEOUT)?;
    if !missing.is_empty() {
        eprintln!(
            "*** warning: no controller connection after {}s: {}",
            CONTROLLER_TIMEOUT.as_secs(),
            missing.join(", ")
        );
    }
    Ok(())
}

fn run_test(runtime: &Runtime, test: TestKind) -> nanonet::Result<()> {
    match test {
        TestKind::Pingall => {
            println!("*** Ping: testing all host pairs");
            let summary = runtime.ping_all(2);
            for failure in &summary.failures {
                println!("*** FAILED: {failure}");
            }
            println!("*** Results: {}/{} passed", summary.passed, summary.total);
            if !summary.success() {
                return Err(nanonet::Error::Command(format!(
                    "pingall failed: {}/{} passed",
                    summary.passed, summary.total
                )));
            }
            Ok(())
        }
        TestKind::Pingpair => {
            let (source, target) = first_two_hosts(runtime)?;
            let ok = runtime.ping_pair(source, target, 2)?;
            println!(
                "*** {source} <-> {target}: {}",
                if ok { "OK" } else { "FAILED" }
            );
            if !ok {
                return Err(nanonet::Error::Command(format!(
                    "pingpair failed: {source} -> {target}"
                )));
            }
            Ok(())
        }
        TestKind::Iperf => {
            let (source, target) = first_two_hosts(runtime)?;
            let result = runtime.iperf_pair(source, target, 2)?;
            match result.mbps {
                Some(mbps) => println!(
                    "*** iperf: {} -> {}: {mbps:.2} Mbits/sec",
                    result.source, result.target
                ),
                None => println!(
                    "*** iperf: {} -> {}: completed",
                    result.source, result.target
                ),
            }
            Ok(())
        }
    }
}

fn first_two_hosts(runtime: &Runtime) -> nanonet::Result<(&str, &str)> {
    let hosts = runtime.hosts();
    if hosts.len() < 2 {
        return Err(nanonet::Error::Command(
            "test requires at least two hosts".into(),
        ));
    }
    Ok((hosts[0].name(), hosts[1].name()))
}

fn command_validate(path: &PathBuf) -> nanonet::Result<()> {
    let topology = Topology::from_yaml(path)?.build()?;
    print_topology(&topology);
    println!("*** topology is valid");
    Ok(())
}

fn command_list() -> nanonet::Result<()> {
    let states = state::list()?;
    if states.is_empty() {
        println!("No nanonet topologies found.");
        return Ok(());
    }
    println!("{:<20} {:<8} {:<8} HOSTS", "NAME", "PID", "STATUS");
    for entry in states {
        let status = if state::process_alive(&entry.state) {
            "running"
        } else {
            "stale"
        };
        println!(
            "{:<20} {:<8} {:<8} {}",
            entry.state.name,
            entry.state.pid,
            status,
            entry.state.hosts.join(", ")
        );
    }
    Ok(())
}

fn command_clean(force: bool) -> nanonet::Result<()> {
    let states = state::list()?;
    if states.is_empty() {
        println!("Nothing to clean.");
        return Ok(());
    }

    let mut failures = 0;
    for entry in states {
        if state::process_alive(&entry.state) && !force {
            println!(
                "skipping '{}' (pid {} is still running; use --force to remove it)",
                entry.state.name, entry.state.pid
            );
            continue;
        }
        let errors = state::cleanup(&entry.state);
        for error in &errors {
            eprintln!("nanonet: clean '{}': {error}", entry.state.name);
            failures += 1;
        }
        if let Err(e) = state::remove(&entry.path) {
            eprintln!("nanonet: cannot remove {}: {e}", entry.path.display());
            failures += 1;
        } else {
            println!("cleaned '{}'", entry.state.name);
        }
    }

    if failures > 0 {
        return Err(nanonet::Error::Command(format!(
            "cleanup completed with {failures} error(s)"
        )));
    }
    Ok(())
}

fn command_exec(host: &str, command: &[String]) -> nanonet::Result<()> {
    let namespace = resolve_namespace(host)?;
    if !namespace.exists() {
        return Err(nanonet::Error::Command(format!(
            "host namespace '{host}' is not deployed"
        )));
    }
    let (program, args) = command
        .split_first()
        .ok_or_else(|| nanonet::Error::Command("missing command".into()))?;
    let status = nanonet::runtime::exec::run(&namespace, program, args)?;
    if !status.success() {
        return Err(nanonet::Error::Command(format!(
            "command in '{host}' exited with {status}"
        )));
    }
    Ok(())
}

/// Find the network namespace for a host using state files first so that
/// deployments using a custom `NANONET_NETNS_DIR` are still reachable from a
/// different terminal. Prefer an active deployment over a stale one.
fn resolve_namespace(host: &str) -> nanonet::Result<Namespace> {
    let default = Namespace::new(host);
    let states = state::list()?;
    let mut best: Option<(bool, Namespace)> = None;
    for entry in states {
        if !entry.state.hosts.iter().any(|name| name == host) {
            continue;
        }
        let namespace = Namespace::at(&entry.state.netns_dir, host);
        if !namespace.exists() {
            continue;
        }
        let alive = state::process_alive(&entry.state);
        if best
            .as_ref()
            .is_none_or(|(best_alive, _)| alive && !best_alive)
        {
            best = Some((alive, namespace));
        }
    }
    Ok(best.map(|(_, namespace)| namespace).unwrap_or(default))
}

fn print_topology(topology: &Topology) {
    println!(
        "*** topology '{}': {} host(s), {} switch(es), {} link(s)",
        topology.name(),
        topology.hosts().len(),
        topology.switches().len(),
        topology.links().len()
    );
    for host in topology.hosts() {
        println!("    host   {host}");
    }
    for switch in topology.switches() {
        let kind = match switch.switch_type() {
            SwitchType::LinuxBridge => "linux_bridge",
            SwitchType::OpenvSwitch { .. } => "openvswitch",
        };
        let dpid = switch
            .dpid()
            .map(|dpid| format!(", dpid {dpid:016x}"))
            .unwrap_or_default();
        println!("    switch {} ({kind}{dpid})", switch.name());
    }
    for link in topology.links() {
        println!("    link   {} <-> {}", link.node_a(), link.node_b());
    }
    for warning in topology.warnings() {
        eprintln!("*** warning: {warning}");
    }
}

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .without_time()
        .try_init();
}
