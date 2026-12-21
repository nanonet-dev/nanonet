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

mod repl;

#[derive(Parser)]
#[command(
    name = "nanonet",
    version,
    about = "Native Rust network emulator with an interactive shell"
)]
struct Cli {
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

    /// Remove stale nanonet resources before deploying.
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
    let shutdown = Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGTERM] {
        if let Err(e) = signal_hook::flag::register(signal, Arc::clone(&shutdown)) {
            tracing::warn!("cannot register signal handler: {e}");
        }
    }

    let cli = Cli::parse();
    match cli.command {
        Some(Command::Up(args)) => command_up(args, &shutdown),
        Some(Command::Validate { topology }) => command_validate(&topology),
        Some(Command::List) => command_list(),
        Some(Command::Clean { force }) => command_clean(force),
        Some(Command::Exec { host, command }) => command_exec(&host, &command),
        Some(Command::Run(args)) => command_run(args),
        None => {
            use clap::CommandFactory;
            Cli::command().print_help()?;
            println!();
            Ok(())
        }
    }
}

fn command_up(args: UpArgs, shutdown: &AtomicBool) -> nanonet::Result<()> {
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
        return run_test(&runtime, test);
    }

    if args.no_repl {
        println!("*** tearing down (--no-repl)");
        return Ok(());
    }

    if args.xterm {
        for host in runtime.hosts() {
            let _child = host.spawn_program("xterm", &["-T", host.name(), "-e", "/bin/sh"])?;
        }
    }

    repl::run(&runtime, shutdown, args.noecho)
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
        println!("    switch {} ({kind})", switch.name());
    }
    for link in topology.links() {
        println!("    link   {} <-> {}", link.node_a(), link.node_b());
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
