
pub struct Topology {
    pub id: i32,
}

impl Topology {
    pub fn new(id: i32) -> Self {

        println!("Network topology created!");

        Self {id}        
    }

    pub fn add_host(mut self, name: &str, ip: &str) -> Self {

        self
    }

    pub fn add_switch(mut self, name: &str) -> Self {
        
        self
    }

    pub fn add_link(mut self, node1: &str, node2: &str) -> Self {

        self
    }
}
