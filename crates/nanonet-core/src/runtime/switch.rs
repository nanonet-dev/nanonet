use crate::config::{LinkParams, SwitchType};
use crate::error::{Error, Result};

use super::netlink::Netlink;
use super::ovs;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchKind {
    LinuxBridge,
    OpenVSwitch,
}

/// A layer-2 switch: either a Linux bridge or an Open vSwitch bridge.
pub struct Switch {
    name: String,
    kind: SwitchKind,
    ifindex: Option<u32>,
    controller: Option<String>,
}

impl Switch {
    pub fn new(name: &str, switch_type: &SwitchType, default_controller: Option<&str>) -> Self {
        match switch_type {
            SwitchType::LinuxBridge => Self {
                name: name.to_string(),
                kind: SwitchKind::LinuxBridge,
                ifindex: None,
                controller: None,
            },
            SwitchType::OpenvSwitch { controller } => Self {
                name: name.to_string(),
                kind: SwitchKind::OpenVSwitch,
                ifindex: None,
                controller: controller
                    .clone()
                    .or_else(|| default_controller.map(str::to_string)),
            },
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn ifindex(&self) -> Option<u32> {
        self.ifindex
    }

    pub fn kind(&self) -> SwitchKind {
        self.kind
    }

    pub fn is_ovs(&self) -> bool {
        self.kind == SwitchKind::OpenVSwitch
    }

    pub fn controller(&self) -> Option<&str> {
        self.controller.as_deref()
    }

    pub fn create(&mut self) -> Result<()> {
        match self.kind {
            SwitchKind::LinuxBridge => {
                let netlink = Netlink::root()?;
                netlink.add_bridge(&self.name)?;
                let index = netlink.require_link_index(&self.name)?;
                netlink.set_up(index, true)?;
                self.ifindex = Some(index);
                Ok(())
            }
            SwitchKind::OpenVSwitch => ovs::create_bridge(&self.name, self.controller.as_deref()),
        }
    }

    /// Attach a veth port to this switch and apply link shaping.
    pub fn attach_port(
        &self,
        port_index: u32,
        iface: &str,
        mac: [u8; 6],
        params: &LinkParams,
        root: &Netlink,
    ) -> Result<()> {
        match self.kind {
            SwitchKind::LinuxBridge => {
                let bridge_index = self.ifindex.ok_or_else(|| {
                    Error::Config(format!("switch '{}' has no ifindex", self.name))
                })?;
                root.set_master(port_index, bridge_index)?;
                root.set_mac(port_index, mac)?;
                root.set_up(port_index, true)?;
                root.replace_netem(port_index, params)?;
            }
            SwitchKind::OpenVSwitch => {
                ovs::add_port(&self.name, iface)?;
                root.set_mac(port_index, mac)?;
                root.set_up(port_index, true)?;
                root.replace_netem(port_index, params)?;
            }
        }
        Ok(())
    }

    pub fn delete(&self) -> Result<()> {
        match self.kind {
            SwitchKind::LinuxBridge => Netlink::root()?.delete_link_by_name(&self.name),
            SwitchKind::OpenVSwitch => ovs::delete_bridge(&self.name),
        }
    }

    pub fn set_controller(&self, target: Option<&str>) -> Result<()> {
        match self.kind {
            SwitchKind::OpenVSwitch => ovs::set_controller(&self.name, target),
            SwitchKind::LinuxBridge => Err(Error::Unsupported(
                "controllers can only be attached to Open vSwitch bridges".into(),
            )),
        }
    }
}
