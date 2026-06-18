use crate::topology::Topology;

mod shell;
use shell::Shell;

mod switch;

pub struct Runtime {
    topology: Topology,
}

// Nanonet the network runtime
impl Runtime {
    pub fn new(topology: Topology) -> Self {
        Self { topology }
    }

    pub fn run(self) {
        println!("--- Setting up Topology ---");
        // TODO: here we deploy the topology before spawning the shell

        let shell = Shell::new(self.topology);
        shell.run();
    }
}
