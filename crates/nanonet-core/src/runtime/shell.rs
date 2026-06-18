use std::io::{self, Write};
use crate::topology::Topology;
use crate::config::SwitchType;

pub struct Shell {
    topology: Topology,
}

impl Shell {
    pub fn new(topology: Topology) -> Self {
        Self { topology }
    }

    pub fn run(self) {
        let stdin = io::stdin();
        let mut stdout = io::stdout();

        println!("--- Nanonet Interactive Shell ---");
        println!("Type 'help' for available commands.");

        loop {
            print!("nanonet> ");
            stdout.flush().unwrap();

            let mut line = String::new();
            stdin.read_line(&mut line).unwrap();
            let line = line.trim();

            if line.is_empty() {
                continue;
            }

            let parts: Vec<&str> = line.split_whitespace().collect();
            let command = parts[0].to_lowercase();

            match command.as_str() {
                "exit" | "quit" => {
                    println!("Exiting Nanonet.");
                    break;
                }
                "help" => {
                    println!("Available commands:");
                    println!("  help      - Show this help message");
                    println!("  hosts     - List all hosts");
                    println!("  switches  - List all switches");
                    println!("  links     - List all links");
                    println!("  topology  - Show the full topology");
                    println!("  exit      - Exit the REPL");
                    println!("  quit      - Alias for exit");
                }
                "hosts" => {
                    let hosts = self.topology.hosts();
                    if hosts.is_empty() {
                        println!("No hosts configured.");
                    } else {
                        println!("Hosts:");
                        for host in hosts {
                            println!(
                                "  {:<12} IP: {}/{}",
                                host.name(),
                                host.ip(),
                                host.subnet_mask()
                            );
                        }
                    }
                }
                "switches" => {
                    let switches = self.topology.switches();
                    if switches.is_empty() {
                        println!("No switches configured.");
                    } else {
                        println!("Switches:");
                        for sw in switches {
                            let kind = match sw.switch_type() {
                                SwitchType::LinuxBridge => "LinuxBridge",
                                SwitchType::OpenvSwitch { .. } => "OpenvSwitch",
                            };
                            println!("  {:<12} Type: {}", sw.name(), kind);
                        }
                    }
                }
                "links" => {
                    let links = self.topology.links();
                    if links.is_empty() {
                        println!("No links configured.");
                    } else {
                        println!("Links:");
                        for (i, link) in links.iter().enumerate() {
                            println!("  {}: {} <-> {}", i + 1, link.node1(), link.node2());
                        }
                    }
                }
                "topology" => {
                    println!("=== Topology ===");
                    let hosts = self.topology.hosts();
                    let switches = self.topology.switches();
                    let links = self.topology.links();

                    if hosts.is_empty() && switches.is_empty() {
                        println!("(empty)");
                    } else {
                        if !hosts.is_empty() {
                            println!("Hosts:");
                            for host in hosts {
                                println!(
                                    "  {:<12} IP: {}/{}",
                                    host.name(),
                                    host.ip(),
                                    host.subnet_mask()
                                );
                            }
                        }
                        if !switches.is_empty() {
                            println!("Switches:");
                            for sw in switches {
                                let kind = match sw.switch_type() {
                                    SwitchType::LinuxBridge => "LinuxBridge",
                                    SwitchType::OpenvSwitch { .. } => "OpenvSwitch",
                                };
                                println!("  {:<12} Type: {}", sw.name(), kind);
                            }
                        }
                        if !links.is_empty() {
                            println!("Links:");
                            for (i, link) in links.iter().enumerate() {
                                println!("  {}: {} <-> {}", i + 1, link.node1(), link.node2());
                            }
                        }
                    }
                }
                _ => {
                    println!("Unknown command: {}", command);
                    println!("Type 'help' for a list of commands.");
                }
            }
        }
    }
}
