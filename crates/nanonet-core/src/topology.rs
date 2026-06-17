use std::collections::HashSet;
use crate::{config::{
    HostConfig,
    LinkConfig,
    SwitchConfig,
    SwitchType,
}, runtime::Runtime};

pub struct Topology {
    hosts: Vec<HostConfig>,
    links: Vec<LinkConfig>,
    switches: Vec<SwitchConfig>,
    // A helper set to quickly validate if a node name exists when adding links
    node_names: HashSet<String>,
}

impl Topology {
    pub fn new() -> Self {
        Self {
            hosts: Vec::new(),
            links: Vec::new(),
            switches: Vec::new(),
            node_names: HashSet::new(),
        }        
    }

    pub fn add_host(mut self, name: &str, ip: &str, subnet_mask: u8) -> Self {
        self.verify_node_name(name);

        let new_host = HostConfig::new(name, ip, subnet_mask);

        self.hosts.push(new_host);

        self
    }

    pub fn add_switch(mut self, name: &str, switch_type: SwitchType) -> Self {
        self.verify_node_name(name);

        let new_switch = SwitchConfig::new(name, switch_type);

        self.switches.push(new_switch);

        self
    }

    pub fn connect(mut self, node1: &str, node2: &str) -> Self {
        let new_link = LinkConfig::new(node1, node2);

        self.links.push(new_link);

        self
    }

    pub fn hosts(&self) -> &[HostConfig] {
        &self.hosts
    }

    pub fn switches(&self) -> &[SwitchConfig] {
        &self.switches
    }

    pub fn links(&self) -> &[LinkConfig] {
        &self.links
    }

    pub fn run(self) {
        let runtime = Runtime::new(self);
        runtime.run();
    }

    fn verify_node_name(&mut self, name: &str) {
        if self.node_names.contains(name) {
            panic!("Node name '{}' already exists in topology!", name);
        }
        self.node_names.insert(name.to_string());
    }
}
