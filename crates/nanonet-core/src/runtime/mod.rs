use crate::topology::Topology;

mod shell;
use shell::Shell;

pub struct Runtime {
    topology: Topology,
}

// Nanonet the network runtime
impl Runtime {
    pub fn new(topology: Topology) -> Self {
        Self { topology }
    }

    pub fn run(self) {
        let shell = Shell::new(self.topology);
        shell.run();
    }
}
