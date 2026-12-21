use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use nanonet::config::LinkParams;
use nanonet::error::{Error, Result};
use nanonet::runtime::Runtime;
use nanonet::topology::parse_duration;
use rustyline::DefaultEditor;
use rustyline::error::ReadlineError;

const HISTORY_FILE: &str = ".nanonet_history";

pub fn run(runtime: &Runtime, shutdown: &AtomicBool) -> Result<()> {
    let mut editor = DefaultEditor::new()
        .map_err(|e| Error::Command(format!("cannot initialize line editor: {e}")))?;

    let history = std::env::var_os("HOME").map(|home| Path::new(&home).join(HISTORY_FILE));
    if let Some(path) = &history {
        let _ = editor.load_history(path);
    }

    println!("*** Nanonet interactive shell. Type 'help' for commands.");
    let result = loop {
        if shutdown.load(Ordering::Relaxed) {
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
                match execute(runtime, line, 0) {
                    Ok(Control::Continue) => {}
                    Ok(Control::Exit) => break Ok(()),
                    Err(e) => println!("*** {e}"),
                }
            }
            Err(ReadlineError::Interrupted) => {
                if shutdown.load(Ordering::Relaxed) {
                    println!("*** signal received, tearing down");
                    break Ok(());
                }
                println!("^C");
            }
            Err(ReadlineError::Eof) => break Ok(()),
            Err(_) if shutdown.load(Ordering::Relaxed) => {
                println!("*** signal received, tearing down");
                break Ok(());
            }
            Err(e) => break Err(Error::Command(format!("readline failed: {e}"))),
        }
    };

    if let Some(path) = &history {
        let _ = editor.save_history(path);
    }
    result
}

enum Control {
    Continue,
    Exit,
}

fn execute(runtime: &Runtime, line: &str, depth: usize) -> Result<Control> {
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
        "pingall" => {
            let timeout = parse_timeout(rest)?;
            println!("*** Ping: testing all host pairs");
            let summary = runtime.ping_all(timeout);
            for failure in &summary.failures {
                println!("*** FAILED: {failure}");
            }
            println!("*** Results: {}/{} passed", summary.passed, summary.total);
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
                let params = parse_link_params(&argument)?;
                let count = runtime.set_link_params(parts[0], parts[1], &params)?;
                println!(
                    "*** link {} <-> {} reconfigured ({} link(s))",
                    parts[0], parts[1], count
                );
            }
            Ok(Control::Continue)
        }
        "sh" => {
            if rest.is_empty() {
                return Err(Error::Command("usage: sh <command...>".into()));
            }
            let status = Command::new("/bin/sh").arg("-c").arg(rest).status()?;
            if !status.success() {
                println!("*** exit status: {status}");
            }
            Ok(Control::Continue)
        }
        "source" => {
            if rest.is_empty() {
                return Err(Error::Command("usage: source <file>".into()));
            }
            let contents = std::fs::read_to_string(rest)?;
            for source_line in contents.lines() {
                let source_line = source_line.trim();
                if source_line.is_empty() || source_line.starts_with('#') {
                    continue;
                }
                if let Control::Exit = execute(runtime, source_line, depth + 1)? {
                    return Ok(Control::Exit);
                }
            }
            Ok(Control::Continue)
        }
        _ => {
            if let Some(host) = runtime.host(command) {
                if rest.is_empty() {
                    return Err(Error::Command(format!(
                        "usage: {command} <command...> (e.g. {command} ip addr)"
                    )));
                }
                let status = host.run_shell(rest)?;
                if !status.success() {
                    println!("*** exit status: {status}");
                }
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

fn parse_link_params(spec: &str) -> Result<LinkParams> {
    let mut params = LinkParams::default();
    for item in spec.split(',') {
        let (key, value) = item.split_once('=').ok_or_else(|| {
            Error::Command(format!(
                "invalid link parameter '{item}' (expected key=value)"
            ))
        })?;
        match key {
            "bw" | "bandwidth" => {
                let mbps: f64 = value
                    .parse()
                    .map_err(|_| Error::Command(format!("invalid bandwidth '{value}'")))?;
                if mbps <= 0.0 {
                    return Err(Error::Command("bandwidth must be greater than zero".into()));
                }
                params.bandwidth_kbps = Some((mbps * 1000.0).round() as u64);
            }
            "delay" => {
                params.delay =
                    Some(parse_duration(value).map_err(|e| Error::Command(e.to_string()))?)
            }
            "jitter" => {
                params.jitter =
                    Some(parse_duration(value).map_err(|e| Error::Command(e.to_string()))?)
            }
            "loss" => params.loss = Some(parse_percent(value, "loss")?),
            "corrupt" => params.corrupt = Some(parse_percent(value, "corrupt")?),
            "reorder" => params.reorder = Some(parse_percent(value, "reorder")?),
            other => {
                return Err(Error::Command(format!(
                    "unknown link parameter '{other}' (use bw, delay, jitter, loss, corrupt, reorder)"
                )));
            }
        }
    }
    Ok(params)
}

fn parse_percent(value: &str, name: &str) -> Result<f64> {
    let value = value.trim_end_matches('%');
    let percent: f64 = value
        .parse()
        .map_err(|_| Error::Command(format!("invalid {name} percentage '{value}'")))?;
    if !(0.0..=100.0).contains(&percent) {
        return Err(Error::Command(format!(
            "{name} must be between 0 and 100 percent"
        )));
    }
    Ok(percent)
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
    println!("  <host> <command...>       run a command inside a host namespace");
    println!("  pingall [timeout]         ping every pair of hosts");
    println!("  pingpair <h1> <h2>        ping one pair of hosts");
    println!("  link <n1> <n2> up|down    enable or disable a link");
    println!("  link <n1> <n2> bw=10,delay=5ms,loss=1");
    println!("                            replace link traffic shaping");
    println!("  link <n1> <n2> clear      remove link traffic shaping");
    println!("  sh <command...>           run a command in the root namespace");
    println!("  source <file>             execute commands from a file");
    println!("  help                      show this help");
    println!("  exit | quit               tear down the topology and exit");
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
        let interfaces = host
            .interfaces()
            .iter()
            .map(|i| i.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        println!("{:<10} {:<20} {}", host.name(), ip, interfaces);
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
