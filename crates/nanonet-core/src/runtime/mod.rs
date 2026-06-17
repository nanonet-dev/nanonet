use crate::topology::Topology;

pub struct Runtime {
    topology: Topology,
}

// Nanonet the network runtime
impl Runtime {
    pub fn new(topology: Topology) -> Self {
        Self { topology }
    }

    pub fn run(self) -> Self {
        println!("Topology is running!");
        self
    }
}
