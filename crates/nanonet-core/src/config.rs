use std::net::IpAddr;

pub struct HostConfig {
    name: String,
    ip: IpAddr,
    subnet_mask: u8,
}

impl HostConfig {
    pub fn new(name: &str, ip: &str, subnet_mask: u8) -> Self {

        let parsed_ip = ip.parse::<IpAddr>()
            .expect("Invalid IP address format provided to HostConfig");

        let max_mask = match parsed_ip {
            IpAddr::V4(_) => 32,
            IpAddr::V6(_) => 128,
        };

        if subnet_mask > max_mask {
            panic!(
                "Invalid subnet mask {} for IPv{} (max allowed is {})",
                subnet_mask,
                if parsed_ip.is_ipv4() { "4" } else { "6" },
                max_mask
            );
        }

        Self {
            name: name.to_string(),
            ip: parsed_ip,
            subnet_mask: subnet_mask, 
        }    
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn ip(&self) -> IpAddr {
        self.ip
    }

    pub fn subnet_mask(&self) -> u8 {
        self.subnet_mask
    }
}

pub enum SwitchType {
    LinuxBridge,
    OpenvSwitch {
        controller: Option<String>, // e.g., "127.0.0.1:6653" or "tcp:10.0.0.100:6653"
    },
}

pub struct SwitchConfig {
    name: String,
    switch_type: SwitchType,
}

impl SwitchConfig {
    pub fn new(name: &str, switch_type: SwitchType) -> Self {
        Self {
            name: name.to_string(),
            switch_type: switch_type,
        }    
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn switch_type(&self) -> &SwitchType {
        &self.switch_type
    }
}

pub struct LinkConfig {
    node1: String,
    node2: String,
}

impl LinkConfig {
    pub fn new(node1: &str, node2: &str) -> Self {
        Self {
            node1: node1.to_string(),
            node2: node2.to_string(),
        }    
    }

    pub fn node1(&self) -> &str {
        &self.node1
    }

    pub fn node2(&self) -> &str {
        &self.node2
    }
}