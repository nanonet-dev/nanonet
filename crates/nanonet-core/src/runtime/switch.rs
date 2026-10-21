use crate::error::Result;

use super::netlink::Netlink;

/// A Linux bridge acting as a layer-2 switch in the root network namespace.
#[derive(Debug)]
pub struct LinuxBridge {
    name: String,
    ifindex: Option<u32>,
}

impl LinuxBridge {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            ifindex: None,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn ifindex(&self) -> Option<u32> {
        self.ifindex
    }

    pub fn create(&mut self) -> Result<()> {
        let netlink = Netlink::root()?;
        netlink.add_bridge(&self.name)?;
        let index = netlink.require_link_index(&self.name)?;
        netlink.set_up(index, true)?;
        self.ifindex = Some(index);
        Ok(())
    }

    pub fn delete(&self) -> Result<()> {
        Netlink::root()?.delete_link_by_name(&self.name)
    }
}
