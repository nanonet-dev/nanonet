use crate::topology::Topology;

mod shell;
use shell::Shell;

mod host;
mod namespace;
use namespace::Namespace;

pub struct Runtime {
    topology: Topology,
    namespaces: Vec<Namespace>,
}

// Nanonet the network runtime
impl Runtime {
    pub fn new(topology: Topology) -> Self {
        Self { 
            topology,
            namespaces: Vec::new(),
        }
    }

    pub fn run(mut self) {
        println!("--- Setting up Topology ---");
        // TODO: here we deploy the topology before spawning the shell

        for host in self.topology.hosts() {
            let netns = Namespace::new(host.name());
            netns.create();
            println!("Host {} namespace created.", host.name());
            self.namespaces.push(netns);
        }

        let shell = Shell::new(self.topology);
        shell.run();

        for netns in self.namespaces {
            netns.delete();
        }
    }

    pub fn clear(self) {
        for netns in self.namespaces {
            netns.delete();
        }
    }
}
