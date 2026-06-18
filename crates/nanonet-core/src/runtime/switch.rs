

pub trait Switch {
    // Returns the name of the switch instance
    fn name(&self) -> &str;

    // Orchestrates the native creation of the switch
    fn create(&self);

    // Natively deletes the switch when tearing down the topology
    fn delete(&self);
}

pub struct LinuxBridge {
    pub name: String,
}

impl Switch for LinuxBridge {
    fn name(&self) -> &str {
        &self.name
    }

    fn create(&self) {
        
    }

    fn delete(&self) {
        
    }
}

pub struct OvsSwitch {
    pub name: String,
}

impl Switch for OvsSwitch {
    fn name(&self) -> &str {
        &self.name
    }

    fn create(&self) {
        
    }

    fn delete(&self) {
        
    }
}