use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{IsTerminal, Read, Seek, SeekFrom};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nanonet::config::LinkParams;
use nanonet::error::{Error, Result};
use nanonet::experiment::{Scenario, run_scenario};
use nanonet::runtime::{Runtime, Switch, ovs};
use nanonet::topology::parse_link_params_directional;
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;
use signal_hook::consts::SIGINT;

const HISTORY_FILE: &str = ".nanonet_history";
const POLL_INTERVAL: Duration = Duration::from_millis(50);

struct SentCommand {
    child: Child,
    output: PathBuf,
    offset: u64,
    exited: Option<ExitStatus>,
}

struct ShellState<'a> {
    timing: bool,
    echo: bool,
    sent: HashMap<String, SentCommand>,
    counter: u64,
    /// Set by SIGINT while a command is running.
    interrupted: &'a AtomicBool,
}

impl<'a> ShellState<'a> {
    fn new(noecho: bool, interrupted: &'a AtomicBool) -> Self {
        Self {
            interrupted,
            timing: false,
            echo: !noecho,
            sent: HashMap::new(),
            counter: 0,
        }
    }

    fn interrupted(&self) -> bool {
        self.interrupted.load(Ordering::Relaxed)
    }

    fn cleanup(&mut self) {
        for (_, command) in self.sent.drain() {
            if command.exited.is_none() {
                let mut child = command.child;
                let _ = child.kill();
                let _ = child.wait();
            }
            let _ = fs::remove_file(&command.output);
        }
    }
}

/// Run the shell until it is left or a shutdown is requested.
///
/// At a terminal, SIGINT (`interrupted`) only stops the current command, as in
/// any other shell. With scripted input there is nobody to return to, so it
/// shuts down, like SIGTERM (`shutdown`) always does.
pub fn run(
    runtime: &Runtime,
    shutdown: &AtomicBool,
    interrupted: &AtomicBool,
    noecho: bool,
) -> Result<()> {
    let interactive = std::io::stdin().is_terminal();
    if interrupted.load(Ordering::Relaxed) {
        // Ctrl-C was pressed while the topology was being deployed.
        println!("*** signal received, tearing down");
        return Ok(());
    }
    let stopping = || {
        shutdown.load(Ordering::Relaxed) || (!interactive && interrupted.load(Ordering::Relaxed))
    };
    let mut editor = DefaultEditor::new()
        .map_err(|e| Error::Command(format!("cannot initialize line editor: {e}")))?;

    let history = std::env::var_os("HOME").map(|home| Path::new(&home).join(HISTORY_FILE));
    if let Some(path) = &history {
        let _ = editor.load_history(path);
    }

    let mut state = ShellState::new(noecho, interrupted);
    println!("*** Nanonet interactive shell. Type 'help' for commands.");
    let result = loop {
        if stopping() {
            println!("*** signal received, tearing down");
            break Ok(());
        }
        match editor.readline("nanonet> ") {
            Ok(line) => {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                let _ = editor.add_history_entry(line);
                if interactive {
                    interrupted.store(false, Ordering::Relaxed);
                }
                let started = Instant::now();
                match execute(runtime, line, 0, &mut state) {
                    Ok(Control::Continue) => {
                        if state.timing {
                            println!("*** elapsed: {:.3}s", started.elapsed().as_secs_f64());
                        }
                    }
                    Ok(Control::Exit) => break Ok(()),
                    Err(e) => println!("*** {e}"),
                }
            }
            Err(ReadlineError::Interrupted) => {
                if stopping() {
                    println!("*** signal received, tearing down");
                    break Ok(());
                }
                println!("^C");
            }
            Err(ReadlineError::Eof) => break Ok(()),
            Err(_) if stopping() => {
                println!("*** signal received, tearing down");
                break Ok(());
            }
            // A Ctrl-C that landed just before the prompt took over the terminal.
            Err(_) if interactive && interrupted.swap(false, Ordering::Relaxed) => println!("^C"),
            Err(e) => break Err(Error::Command(format!("readline failed: {e}"))),
        }
    };

    state.cleanup();
    if let Some(path) = &history {
        let _ = editor.save_history(path);
    }
    result
}

enum Control {
    Continue,
    Exit,
}

fn execute(
    runtime: &Runtime,
    line: &str,
    depth: usize,
    state: &mut ShellState<'_>,
) -> Result<Control> {
    if depth > 16 {
        return Err(Error::Command("source nesting is too deep".into()));
    }

    let (command, rest) = match line.split_once(char::is_whitespace) {
        Some((command, rest)) => (command, rest.trim()),
        None => (line, ""),
    };

    match command {
        "exit" | "quit" => Ok(Control::Exit),
        "help" | "?" => {
            print_help();
            Ok(Control::Continue)
        }
        "nodes" => {
            print_nodes(runtime);
            Ok(Control::Continue)
        }
        "net" => {
            print_net(runtime);
            Ok(Control::Continue)
        }
        "dump" => {
            print_nodes(runtime);
            print_links(runtime);
            Ok(Control::Continue)
        }
        "links" => {
            print_links(runtime);
            Ok(Control::Continue)
        }
        "intfs" => {
            print_interfaces(runtime);
            Ok(Control::Continue)
        }
        "ports" => {
            print_ports(runtime);
            Ok(Control::Continue)
        }
        "dumpNodeConnections" => {
            print_node_connections(runtime);
            Ok(Control::Continue)
        }
        "dumpPorts" => {
            print_ports(runtime);
            Ok(Control::Continue)
        }
        "pingall" => {
            let timeout = parse_timeout(rest)?;
            println!("*** Ping: testing all host pairs");
            let summary = runtime.ping_all_until(timeout, || state.interrupted());
            for failure in &summary.failures {
                println!("*** FAILED: {failure}");
            }
            println!("*** Results: {}/{} passed", summary.passed, summary.total);
            Ok(Control::Continue)
        }
        "pingallfull" => {
            let timeout = parse_timeout(rest)?;
            println!("*** Ping: testing all host pairs (full)");
            let mut passed = 0;
            let mut total = 0;
            'pairs: for source in runtime.hosts() {
                for target in runtime.hosts() {
                    let result = runtime.ping_pair(source.name(), target.name(), timeout);
                    if state.interrupted() {
                        break 'pairs;
                    }
                    total += 1;
                    match result {
                        Ok(true) => passed += 1,
                        Ok(false) => println!("*** FAILED: {} -> {}", source.name(), target.name()),
                        Err(e) => {
                            println!("*** FAILED: {} -> {} ({e})", source.name(), target.name())
                        }
                    }
                }
            }
            println!("*** Results: {passed}/{total} passed");
            Ok(Control::Continue)
        }
        "pingpair" => {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            if parts.len() != 2 {
                return Err(Error::Command("usage: pingpair <host1> <host2>".into()));
            }
            match runtime.ping_pair(parts[0], parts[1], 2) {
                Ok(true) => println!("*** {} <-> {}: OK", parts[0], parts[1]),
                Ok(false) => println!("*** {} <-> {}: FAILED", parts[0], parts[1]),
                Err(e) => println!("*** {} <-> {}: {e}", parts[0], parts[1]),
            }
            Ok(Control::Continue)
        }
        "iperf" | "iperfudp" => {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            if parts.len() < 2 || parts.len() > 3 {
                return Err(Error::Command(
                    "usage: iperf <host1> <host2> [seconds]".into(),
                ));
            }
            let seconds = if parts.len() == 3 {
                parts[2]
                    .parse()
                    .map_err(|_| Error::Command("seconds must be an integer".into()))?
            } else {
                2
            };
            let result = if command == "iperf" {
                runtime.iperf_pair(parts[0], parts[1], seconds)?
            } else {
                runtime.iperf_udp_pair(parts[0], parts[1], seconds)?
            };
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
            Ok(Control::Continue)
        }
        "link" => {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            if parts.len() < 3 {
                return Err(Error::Command(
                    "usage: link <node1> <node2> <up|down|clear|key=value,...>".into(),
                ));
            }
            let argument = parts[2..].join("");
            if matches!(argument.as_str(), "up" | "down") {
                let up = argument == "up";
                let count = runtime.set_link_state(parts[0], parts[1], up)?;
                println!(
                    "*** link {} <-> {} {} ({} link(s))",
                    parts[0], parts[1], argument, count
                );
            } else if matches!(argument.as_str(), "clear" | "reset" | "none") {
                let count = runtime.set_link_params(parts[0], parts[1], &LinkParams::default())?;
                println!(
                    "*** link {} <-> {} cleared ({} link(s))",
                    parts[0], parts[1], count
                );
            } else {
                let (params, reverse) = parse_link_params_directional(&argument)
                    .map_err(|e| Error::Command(e.to_string()))?;
                let count = match &reverse {
                    Some(reverse) => {
                        runtime.set_link_params_directional(parts[0], parts[1], &params, reverse)?
                    }
                    None => runtime.set_link_params(parts[0], parts[1], &params)?,
                };
                println!(
                    "*** link {} <-> {} reconfigured ({} link(s))",
                    parts[0], parts[1], count
                );
            }
            Ok(Control::Continue)
        }
        "xterm" | "gterm" => {
            open_terminals(runtime, rest, command == "gterm")?;
            Ok(Control::Continue)
        }
        "tcpdump" => {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            if parts.is_empty() {
                return Err(Error::Command(
                    "usage: tcpdump <host> [tcpdump args...]".into(),
                ));
            }
            let host = runtime
                .host(parts[0])
                .ok_or_else(|| Error::Command(format!("unknown host '{}'", parts[0])))?;
            let args: Vec<&str> = parts[1..].to_vec();
            let status = host.run_program("tcpdump", &args)?;
            report_status(status);
            Ok(Control::Continue)
        }
        "waitListening" => {
            let parts: Vec<&str> = rest.split_whitespace().collect();
            if parts.len() < 2 || parts.len() > 3 {
                return Err(Error::Command(
                    "usage: waitListening <host> <port> [timeout-seconds]".into(),
                ));
            }
            let port: u16 = parts[1]
                .parse()
                .map_err(|_| Error::Command("port must be an integer".into()))?;
            let timeout: u64 = if parts.len() == 3 {
                parts[2]
                    .parse()
                    .map_err(|_| Error::Command("timeout must be an integer".into()))?
            } else {
                5
            };
            let host = runtime
                .host(parts[0])
                .ok_or_else(|| Error::Command(format!("unknown host '{}'", parts[0])))?;
            let deadline = Instant::now() + Duration::from_secs(timeout);
            let listening = loop {
                // A zero timeout probes once, so Ctrl-C is noticed in between.
                if host.wait_listening(port, Duration::ZERO)? {
                    break true;
                }
                if state.interrupted() || Instant::now() >= deadline {
                    break false;
                }
                std::thread::sleep(POLL_INTERVAL);
            };
            if listening {
                println!("*** {} is listening on port {port}", parts[0]);
            } else if !state.interrupted() {
                println!("*** {} did not listen on port {port} in time", parts[0]);
            }
            Ok(Control::Continue)
        }
        "ovs-vsctl" => {
            run_ovs_vsctl(rest)?;
            Ok(Control::Continue)
        }
        "dpctl" => {
            run_dpctl(runtime, rest)?;
            Ok(Control::Continue)
        }
        "ovs-ofctl" => {
            run_ovs_ofctl(runtime, rest)?;
            Ok(Control::Continue)
        }
        "stats" => {
            let stats = runtime.stats()?;
            for link in stats.links {
                println!(
                    "{:<10} {:<14} {:<10} rx_bytes={} tx_bytes={} rx_packets={} tx_packets={} rx_dropped={} tx_dropped={}",
                    link.node,
                    link.iface,
                    link.peer,
                    link.counters.rx_bytes,
                    link.counters.tx_bytes,
                    link.counters.rx_packets,
                    link.counters.tx_packets,
                    link.counters.rx_dropped,
                    link.counters.tx_dropped
                );
            }
            Ok(Control::Continue)
        }
        "metadata" => {
            let metadata = runtime.metadata();
            println!(
                "{}",
                serde_json::to_string_pretty(&metadata)
                    .map_err(|e| Error::Command(e.to_string()))?
            );
            Ok(Control::Continue)
        }
        "artifacts" => {
            if rest.is_empty() {
                return Err(Error::Command("usage: artifacts <directory>".into()));
            }
            let path = runtime.collect_artifacts(Path::new(rest))?;
            println!("*** artifacts written to {}", path.display());
            Ok(Control::Continue)
        }
        "scenario" => {
            if rest.is_empty() {
                return Err(Error::Command("usage: scenario <file>".into()));
            }
            let scenario = Scenario::from_yaml(rest)?;
            let report = run_scenario(runtime, &scenario, || state.interrupted())?;
            if state.interrupted() {
                println!("*** scenario interrupted");
            }
            for result in &report.results {
                println!(
                    "*** {}: {} ({})",
                    if result.passed { "PASS" } else { "FAIL" },
                    result.name,
                    result.detail
                );
            }
            Ok(Control::Continue)
        }
        "sh" => {
            if rest.is_empty() {
                return Err(Error::Command("usage: sh <command...>".into()));
            }
            let status = Command::new("/bin/sh").arg("-c").arg(rest).status()?;
            report_status(status);
            Ok(Control::Continue)
        }
        "source" => {
            if rest.is_empty() {
                return Err(Error::Command("usage: source <file>".into()));
            }
            let contents = fs::read_to_string(rest)?;
            for source_line in contents.lines() {
                let source_line = source_line.trim();
                if source_line.is_empty() || source_line.starts_with('#') {
                    continue;
                }
                if state.echo {
                    println!("nanonet> {source_line}");
                }
                if let Control::Exit = execute(runtime, source_line, depth + 1, state)? {
                    return Ok(Control::Exit);
                }
                if state.interrupted() {
                    println!("*** source interrupted");
                    break;
                }
            }
            Ok(Control::Continue)
        }
        "sendCmd" => {
            let (host_name, host_command) = match rest.split_once(char::is_whitespace) {
                Some((host, command)) => (host, command.trim()),
                None => {
                    return Err(Error::Command("usage: sendCmd <host> <command...>".into()));
                }
            };
            if host_command.is_empty() {
                return Err(Error::Command("usage: sendCmd <host> <command...>".into()));
            }
            let host = runtime
                .host(host_name)
                .ok_or_else(|| Error::Command(format!("unknown host '{host_name}'")))?;
            if state
                .sent
                .get(host_name)
                .is_some_and(|command| command.exited.is_none())
            {
                return Err(Error::Command(format!(
                    "a command is already running on '{host_name}'; use pollOutput or wait"
                )));
            }
            state.counter += 1;
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0);
            let output = std::env::temp_dir().join(format!(
                "nanonet-cmd-{}-{}-{nanos}.out",
                std::process::id(),
                state.counter
            ));
            let child = host.spawn_shell_to_file(host_command, &output)?;
            state.sent.insert(
                host_name.to_string(),
                SentCommand {
                    child,
                    output,
                    offset: 0,
                    exited: None,
                },
            );
            println!("*** running '{host_command}' in {host_name}");
            Ok(Control::Continue)
        }
        "pollOutput" => {
            let host_name = rest.split_whitespace().next().unwrap_or("");
            if host_name.is_empty() {
                return Err(Error::Command("usage: pollOutput <host>".into()));
            }
            poll_output(host_name, state)?;
            Ok(Control::Continue)
        }
        "wait" => {
            wait_commands(state)?;
            Ok(Control::Continue)
        }
        "time" => {
            state.timing = !state.timing;
            println!(
                "*** command timing {}",
                if state.timing { "enabled" } else { "disabled" }
            );
            Ok(Control::Continue)
        }
        "noecho" => {
            state.echo = !state.echo;
            println!(
                "*** command echo {}",
                if state.echo { "enabled" } else { "disabled" }
            );
            Ok(Control::Continue)
        }
        _ => {
            if let Some(host) = runtime.host(command) {
                if rest.is_empty() {
                    return Err(Error::Command(format!(
                        "usage: {command} <command...> (e.g. {command} ip addr)"
                    )));
                }
                report_status(host.run_shell(rest)?);
                Ok(Control::Continue)
            } else if runtime.switch(command).is_some() {
                Err(Error::Command(format!(
                    "'{command}' is a bridge in the root namespace; use 'sh <command>'"
                )))
            } else {
                Err(Error::Command(format!(
                    "unknown command '{command}' (type 'help')"
                )))
            }
        }
    }
}

/// Print unsuccessful exits, except commands the user stopped with Ctrl-C.
fn report_status(status: ExitStatus) {
    if !status.success() && status.signal() != Some(SIGINT) {
        println!("*** exit status: {status}");
    }
}

fn read_output(command: &mut SentCommand) -> String {
    let mut text = String::new();
    if let Ok(mut file) = File::open(&command.output) {
        let len = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        if len > command.offset {
            let _ = file.seek(SeekFrom::Start(command.offset));
            let mut buffer = Vec::new();
            let _ = file.read_to_end(&mut buffer);
            command.offset = len;
            text = String::from_utf8_lossy(&buffer).to_string();
        }
    }
    text
}

fn poll_output(host_name: &str, state: &mut ShellState<'_>) -> Result<()> {
    let Some(command) = state.sent.get_mut(host_name) else {
        return Err(Error::Command(format!(
            "no background command for '{host_name}'"
        )));
    };
    let output = read_output(command);
    if !output.is_empty() {
        print!("{output}");
        if !output.ends_with('\n') {
            println!();
        }
    }
    if command.exited.is_none()
        && let Ok(Some(status)) = command.child.try_wait()
    {
        command.exited = Some(status);
        println!("*** {host_name}: exited with {status}");
    }
    Ok(())
}

fn wait_commands(state: &mut ShellState<'_>) -> Result<()> {
    let hosts: Vec<String> = state.sent.keys().cloned().collect();
    for host_name in hosts {
        let Some(command) = state.sent.get_mut(&host_name) else {
            continue;
        };
        if command.exited.is_none() {
            command.exited = loop {
                if let Some(status) = command.child.try_wait()? {
                    break Some(status);
                }
                if state.interrupted.load(Ordering::Relaxed) {
                    println!("*** {host_name}: still running");
                    return Ok(());
                }
                std::thread::sleep(POLL_INTERVAL);
            };
        }
        let output = read_output(command);
        if !output.is_empty() {
            print!("{output}");
            if !output.ends_with('\n') {
                println!();
            }
        }
        let status = command.exited;
        if let Some(status) = status {
            println!("*** {host_name}: exited with {status}");
        }
    }
    Ok(())
}

fn parse_timeout(rest: &str) -> Result<u32> {
    if rest.is_empty() {
        return Ok(2);
    }
    let timeout: u32 = rest
        .parse()
        .map_err(|_| Error::Command("timeout must be an integer number of seconds".into()))?;
    if timeout == 0 || timeout > 60 {
        return Err(Error::Command(
            "timeout must be between 1 and 60 seconds".into(),
        ));
    }
    Ok(timeout)
}

fn print_help() {
    println!("Available commands:");
    println!("  nodes                     list hosts and switches");
    println!("  net                       show host addresses and interfaces");
    println!("  dump                      show nodes and links");
    println!("  links                     list links");
    println!("  intfs                     list interfaces");
    println!("  ports                     list switch ports");
    println!("  dumpNodeConnections       show node-to-node connections");
    println!("  <host> <command...>       run a command inside a host namespace");
    println!("  sendCmd <host> <cmd...>   start a command in the background");
    println!("  pollOutput <host>         show new output from a background command");
    println!("  wait                      wait for background commands to finish");
    println!("  pingall [timeout]         ping every pair of hosts");
    println!("  pingallfull [timeout]     ping every ordered pair of hosts");
    println!("  pingpair <h1> <h2>        ping one pair of hosts");
    println!("  iperf <h1> <h2> [secs]    TCP throughput test");
    println!("  iperfudp <h1> <h2> [secs] UDP throughput test");
    println!("  link <n1> <n2> up|down    enable or disable a link");
    println!("  link <n1> <n2> bw=10,delay=5ms,loss=1");
    println!("                            replace link traffic shaping");
    println!("  link <n1> <n2> delay=5ms,rev_delay=20ms");
    println!("                            asymmetric shaping per direction");
    println!("  link <n1> <n2> clear      remove link traffic shaping");
    println!("  xterm [host...]           open terminal windows inside hosts");
    println!("  gterm [host...]           open graphical terminal windows inside hosts");
    println!("  tcpdump <host> [args...]  run tcpdump inside a host namespace");
    println!("  waitListening <host> <port> [timeout]");
    println!("                            wait for a host TCP port to listen");
    println!("  ovs-vsctl <cmd...>        manage OVS bridges via OVSDB");
    println!("  ovs-vsctl set port <p> tag=<id> trunks=<a,b>");
    println!("  dpctl show|dump-ports     show OVS datapath information");
    println!("  dpctl dump-flows [switch] show OpenFlow flows");
    println!("  dpctl add-flow <switch> <flow>");
    println!("                            add a flow, e.g. in_port=1,actions=output:2");
    println!("  dpctl del-flows <switch> [match]");
    println!("                            delete matching flows, or all of them");
    println!("  ovs-ofctl <cmd> <switch> [args...]");
    println!("                            run any ovs-ofctl command on a switch");
    println!("  stats                     show interface packet/byte counters");
    println!("  metadata                  show deployment reproducibility metadata");
    println!("  artifacts <dir>           write metadata, topology, stats and host diagnostics");
    println!("  scenario <file>           run a timed experiment scenario and checks");
    println!("  sh <command...>           run a command in the root namespace");
    println!("  source <file>             execute commands from a file");
    println!("  time                      toggle command timing");
    println!("  noecho                    toggle command echo for sourced files");
    println!("  help                      show this help");
    println!("  Ctrl-C                    stop the current command");
    println!("  exit | quit | Ctrl-D      tear down the topology and exit");
}

fn print_nodes(runtime: &Runtime) {
    let hosts = runtime
        .hosts()
        .iter()
        .map(|h| h.name())
        .collect::<Vec<_>>()
        .join(" ");
    let switches = runtime
        .bridges()
        .iter()
        .map(|s| s.name())
        .collect::<Vec<_>>()
        .join(" ");
    println!("hosts:    {hosts}");
    println!("switches: {switches}");
}

fn print_net(runtime: &Runtime) {
    for host in runtime.hosts() {
        let ip = match host.ip() {
            Some(ip) => format!("{ip}/{}", host.subnet_mask()),
            None => "-".to_string(),
        };
        let ipv6 = host
            .ipv6()
            .map(|ip| format!(" {ip}/{}", host.subnet_mask6()))
            .unwrap_or_default();
        let gateway = host
            .gateway()
            .map(|gateway| format!(" gw {gateway}"))
            .unwrap_or_default();
        let interfaces = host
            .interfaces()
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "{:<10} {:<20}{ipv6}{gateway} {}",
            host.name(),
            ip,
            interfaces
        );
    }
}

fn print_links(runtime: &Runtime) {
    if runtime.links().is_empty() {
        println!("No links.");
        return;
    }
    for (i, link) in runtime.links().iter().enumerate() {
        println!("{}: {}", i + 1, link.describe());
    }
}

fn print_interfaces(runtime: &Runtime) {
    for host in runtime.hosts() {
        let names = host
            .interfaces()
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>();
        println!(
            "{:<10} lo{}",
            host.name(),
            if names.is_empty() {
                String::new()
            } else {
                format!(", {}", names.join(", "))
            }
        );
    }
}

fn print_ports(runtime: &Runtime) {
    for switch in runtime.bridges() {
        let mut ports = Vec::new();
        for link in runtime.links() {
            let (iface, port) = if link.node_a == switch.name() {
                (&link.iface_a, link.port_a)
            } else if link.node_b == switch.name() {
                (&link.iface_b, link.port_b)
            } else {
                continue;
            };
            ports.push(format!("{port}:{iface}"));
        }
        println!("{:<10} {}", switch.name(), ports.join(" "));
    }
}

fn open_terminals(runtime: &Runtime, rest: &str, graphical: bool) -> Result<()> {
    let requested: Vec<&str> = rest.split_whitespace().collect();
    let names: Vec<&str> = if requested.is_empty() {
        runtime.hosts().iter().map(|host| host.name()).collect()
    } else {
        requested
    };
    for name in names {
        let host = runtime
            .host(name)
            .ok_or_else(|| Error::Command(format!("unknown host '{name}'")))?;
        let mut args = Vec::new();
        if graphical {
            args.extend(["-fa", "Monospace", "-fs", "10"]);
        }
        args.extend(["-T", name, "-e", "/bin/sh"]);
        let child = host.spawn_background_program("xterm", &args)?;
        println!("*** started xterm for {name} (pid {})", child.id());
    }
    Ok(())
}

fn print_node_connections(runtime: &Runtime) {
    for link in runtime.links() {
        println!(
            "{}:{} <-> {}:{}",
            link.node_a, link.iface_a, link.node_b, link.iface_b
        );
    }
}

fn run_ovs_vsctl(rest: &str) -> Result<()> {
    let args: Vec<&str> = rest.split_whitespace().collect();
    if args.is_empty() {
        return Err(Error::Command(
            "usage: ovs-vsctl show|list-br|list-ports <br>|add-br <br>|del-br <br>|add-port <br> <port>|del-port <br> <port>|set-controller <br> <target>|del-controller <br>|set port <port> tag=<id>|set-fail-mode <br> <mode>".into(),
        ));
    }
    match args[0] {
        "show" => print_ovs_show(None),
        "list-br" => {
            for bridge in ovs::list_bridges()? {
                println!("{bridge}");
            }
            Ok(())
        }
        "list-ports" => {
            if args.len() != 2 {
                return Err(Error::Command(
                    "usage: ovs-vsctl list-ports <bridge>".into(),
                ));
            }
            for port in ovs::list_ports(args[1])? {
                println!("{port}");
            }
            Ok(())
        }
        "add-br" => {
            if args.len() != 2 {
                return Err(Error::Command("usage: ovs-vsctl add-br <bridge>".into()));
            }
            ovs::create_bridge(args[1], None)
        }
        "del-br" => {
            if args.len() != 2 {
                return Err(Error::Command("usage: ovs-vsctl del-br <bridge>".into()));
            }
            ovs::delete_bridge(args[1])
        }
        "add-port" => {
            if args.len() != 3 {
                return Err(Error::Command(
                    "usage: ovs-vsctl add-port <bridge> <port>".into(),
                ));
            }
            ovs::add_port(args[1], args[2])
        }
        "del-port" => {
            if args.len() != 3 {
                return Err(Error::Command(
                    "usage: ovs-vsctl del-port <bridge> <port>".into(),
                ));
            }
            ovs::remove_port(args[1], args[2])
        }
        "set-controller" => {
            if args.len() != 3 {
                return Err(Error::Command(
                    "usage: ovs-vsctl set-controller <bridge> <target>".into(),
                ));
            }
            ovs::set_controller(args[1], Some(args[2]))
        }
        "del-controller" => {
            if args.len() != 2 {
                return Err(Error::Command(
                    "usage: ovs-vsctl del-controller <bridge>".into(),
                ));
            }
            ovs::set_controller(args[1], None)
        }
        "set" => {
            // Supported subset: set port <port> tag=<id> trunks=<a,b>
            if args.len() < 4 || args[1] != "port" {
                return Err(Error::Command(
                    "usage: ovs-vsctl set port <port> tag=<id>|trunks=<a,b>".into(),
                ));
            }
            let port = args[2];
            for assignment in &args[3..] {
                let Some((key, value)) = assignment.split_once('=') else {
                    return Err(Error::Command(format!(
                        "invalid assignment '{assignment}' (expected key=value)"
                    )));
                };
                match key {
                    "tag" => {
                        let tag = if matches!(value, "none" | "clear" | "") {
                            None
                        } else {
                            Some(value.parse::<u16>().map_err(|_| {
                                Error::Command(format!("invalid VLAN tag '{value}'"))
                            })?)
                        };
                        ovs::set_port_tag(port, tag)?;
                    }
                    "trunks" => {
                        let mut trunks = Vec::new();
                        if !matches!(value, "none" | "clear" | "") {
                            for item in value.split(',').filter(|item| !item.is_empty()) {
                                trunks.push(item.parse::<u16>().map_err(|_| {
                                    Error::Command(format!("invalid trunk VLAN '{item}'"))
                                })?);
                            }
                        }
                        ovs::set_port_trunks(port, &trunks)?;
                    }
                    other => {
                        return Err(Error::Command(format!(
                            "unsupported port setting '{other}' (use tag or trunks)"
                        )));
                    }
                }
            }
            Ok(())
        }
        "set-fail-mode" => {
            if args.len() != 3 {
                return Err(Error::Command(
                    "usage: ovs-vsctl set-fail-mode <bridge> <standalone|secure>".into(),
                ));
            }
            ovs::set_fail_mode(args[1], args[2])
        }
        other => Err(Error::Command(format!(
            "unsupported ovs-vsctl command '{other}'"
        ))),
    }
}

const DPCTL_USAGE: &str = "usage: dpctl show|dump-ports|dump-flows [switch] | add-flow <switch> <flow> | del-flows <switch> [match]";

fn run_dpctl(runtime: &Runtime, rest: &str) -> Result<()> {
    let words = split_words(rest)?;
    let args: Vec<&str> = words.iter().map(String::as_str).collect();
    match args[..] {
        ["show" | "dump-ports"] => print_ovs_show(None),
        ["show" | "dump-ports", bridge] => {
            let name = find_switch(runtime, bridge).map_or(bridge, Switch::kernel_name);
            print_ovs_show(Some(name))
        }
        ["dump-flows"] => {
            let mut switches = runtime.bridges().iter().filter(|s| s.is_ovs()).peekable();
            if switches.peek().is_none() {
                return Err(Error::Command(
                    "the topology has no Open vSwitch switches".into(),
                ));
            }
            switches.try_for_each(print_flows)
        }
        ["dump-flows", switch] => print_flows(require_switch(runtime, switch)?),
        ["add-flow", switch, flow] => require_switch(runtime, switch)?.add_flow(flow),
        ["del-flows", switch] => require_switch(runtime, switch)?.del_flows(None),
        ["del-flows", switch, matching] => {
            require_switch(runtime, switch)?.del_flows(Some(matching))
        }
        _ => Err(Error::Command(DPCTL_USAGE.into())),
    }
}

fn print_flows(switch: &Switch) -> Result<()> {
    println!("*** {}", switch.name());
    for flow in switch.dump_flows()? {
        println!("{flow}");
    }
    Ok(())
}

/// Run `ovs-ofctl` with the topology's switch name replaced by the real one.
fn run_ovs_ofctl(runtime: &Runtime, rest: &str) -> Result<()> {
    let words = split_words(rest)?;
    let args: Vec<&str> = words.iter().map(String::as_str).collect();
    // Requiring a switch of this topology keeps typos away from other bridges.
    let (index, switch) = args
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(index, name)| Some((index, find_switch(runtime, name)?)))
        .ok_or_else(|| {
            Error::Command(
                "usage: ovs-ofctl [options] <command> <switch> [args...] (no switch of this topology given)"
                    .into(),
            )
        })?;
    let status = switch
        .ofctl(&args[..index], &args[index + 1..])?
        .status()
        .map_err(ovs::ofctl_spawn_error)?;
    report_status(status);
    Ok(())
}

fn find_switch<'a>(runtime: &'a Runtime, name: &str) -> Option<&'a Switch> {
    runtime
        .bridges()
        .iter()
        .find(|switch| switch.name() == name || switch.kernel_name() == name)
}

fn require_switch<'a>(runtime: &'a Runtime, name: &str) -> Result<&'a Switch> {
    find_switch(runtime, name).ok_or_else(|| Error::Command(format!("unknown switch '{name}'")))
}

/// Split on whitespace, keeping text in single or double quotes together.
fn split_words(text: &str) -> Result<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for c in text.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => words.extend(word.take()),
            None => word.get_or_insert_default().push(c),
        }
    }
    if quote.is_some() {
        return Err(Error::Command("unterminated quote".into()));
    }
    words.extend(word);
    Ok(words)
}

fn print_ovs_show(filter: Option<&str>) -> Result<()> {
    let bridges = ovs::show()?;
    let mut found = false;
    for bridge in bridges {
        if let Some(filter) = filter
            && bridge.name != filter
        {
            continue;
        }
        found = true;
        println!("Bridge \"{}\"", bridge.name);
        if let Some(datapath_id) = &bridge.datapath_id {
            println!("    dpid: {datapath_id}");
        }
        if let Some(fail_mode) = &bridge.fail_mode {
            println!("    fail_mode: {fail_mode}");
        }
        if let Some(controller) = &bridge.controller {
            println!("    Controller \"{controller}\"");
        }
        if bridge.stp {
            println!("    stp_enable: true");
        }
        for port in &bridge.port_details {
            match (&port.tag, port.trunks.is_empty()) {
                (Some(tag), true) => println!("    Port \"{}\" (tag {tag})", port.name),
                (Some(tag), false) => println!(
                    "    Port \"{}\" (tag {tag}, trunks {})",
                    port.name,
                    port.trunks
                        .iter()
                        .map(u16::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                (None, false) => println!(
                    "    Port \"{}\" (trunks {})",
                    port.name,
                    port.trunks
                        .iter()
                        .map(u16::to_string)
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                (None, true) => println!("    Port \"{}\"", port.name),
            }
        }
    }
    if let Some(filter) = filter
        && !found
    {
        return Err(Error::Command(format!("OVS bridge '{filter}' not found")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_words_with_quotes() {
        assert_eq!(
            split_words(r#"add-flow s1  "priority=1 actions=drop" 'a "b"' x"y z""#).unwrap(),
            [
                "add-flow",
                "s1",
                "priority=1 actions=drop",
                "a \"b\"",
                "xy z"
            ]
        );
        assert!(split_words("  ").unwrap().is_empty());
        assert!(split_words("s1 'oops").is_err());
    }
}
