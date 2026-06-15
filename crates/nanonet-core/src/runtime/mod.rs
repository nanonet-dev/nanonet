use crate::topology::Topology;

pub struct Nanonet {
    topology: Topology,
}

// Nanonet the network runtime
impl Nanonet {
    pub fn new(topology: Topology) -> Self {
        Self { topology }
    }
}
