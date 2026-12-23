use std::process::Command;

use crate::config::{LinkParams, SwitchType};
use crate::error::{Error, Result};

use super::netlink::Netlink;
use super::ovs;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwitchKind {
    LinuxBridge,
    OpenvSwitch,
}

/// A layer-2 switch: either a Linux bridge or an Open vSwitch bridge.
pub struct Switch {
    name: String,
    kernel_name: String,
    kind: SwitchKind,
    ifindex: Option<u32>,
    controller: Option<String>,
    dpid: Option<u64>,
}

impl Switch {
    pub fn new(name: &str, switch_type: &SwitchType, default_controller: Option<&str>) -> Self {
        Self::scoped(name, switch_type, default_controller, "")
    }

    /// Create a switch whose kernel bridge/OVS name is prefixed for lab
    /// isolation while `name()` remains the user-facing topology name.
    pub fn scoped(
        name: &str,
        switch_type: &SwitchType,
        default_controller: Option<&str>,
        kernel_name: &str,
    ) -> Self {
        match switch_type {
            SwitchType::LinuxBridge => Self {
                name: name.to_string(),
                kernel_name: kernel_name.to_string(),
                kind: SwitchKind::LinuxBridge,
                ifindex: None,
                controller: None,
                dpid: None,
            },
            SwitchType::OpenvSwitch { controller } => Self {
                name: name.to_string(),
                kernel_name: kernel_name.to_string(),
                kind: SwitchKind::OpenvSwitch,
                ifindex: None,
                controller: controller
                    .clone()
                    .or_else(|| default_controller.map(str::to_string)),
                dpid: None,
            },
        }
    }

    /// Use a fixed OpenFlow datapath ID instead of one chosen by OVS.
    pub fn with_dpid(mut self, dpid: Option<u64>) -> Self {
        self.dpid = dpid;
        self
    }

    /// Configured OpenFlow datapath ID.
    pub fn dpid(&self) -> Option<u64> {
        self.dpid
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Name of the actual kernel bridge or OVS bridge.
    pub fn kernel_name(&self) -> &str {
        if self.kernel_name.is_empty() {
            &self.name
        } else {
            &self.kernel_name
        }
    }

    pub fn ifindex(&self) -> Option<u32> {
        self.ifindex
    }

    pub fn kind(&self) -> SwitchKind {
        self.kind
    }

    pub fn is_ovs(&self) -> bool {
        self.kind == SwitchKind::OpenvSwitch
    }

    pub fn controller(&self) -> Option<&str> {
        self.controller.as_deref()
    }

    pub fn create(&mut self) -> Result<()> {
        match self.kind {
            SwitchKind::LinuxBridge => {
                let netlink = Netlink::root()?;
                netlink.add_bridge(self.kernel_name())?;
                let index = netlink.require_link_index(self.kernel_name())?;
                netlink.set_up(index, true)?;
                self.ifindex = Some(index);
                Ok(())
            }
            SwitchKind::OpenvSwitch => ovs::create_bridge_with_dpid(
                self.kernel_name(),
                self.controller.as_deref(),
                self.dpid,
            ),
        }
    }

    /// Attach a veth port to this switch and apply link shaping. `number` is
    /// the OpenFlow port number on Open vSwitch switches.
    pub fn attach_port(
        &self,
        port_index: u32,
        iface: &str,
        number: u16,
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
                root.disable_offloads(iface)?;
                root.replace_shaping(port_index, params)?;
            }
            SwitchKind::OpenvSwitch => {
                ovs::add_port_with_number(self.kernel_name(), iface, Some(number))?;
                root.set_mac(port_index, mac)?;
                root.set_up(port_index, true)?;
                root.disable_offloads(iface)?;
                root.replace_shaping(port_index, params)?;
            }
        }
        Ok(())
    }

    /// Configure OVS VLAN tag/trunk membership for an attached port.
    pub fn set_port_vlan(&self, port: &str, tag: Option<u16>, trunks: &[u16]) -> Result<()> {
        match self.kind {
            SwitchKind::OpenvSwitch => ovs::set_port_vlan(port, tag, trunks),
            SwitchKind::LinuxBridge => Err(Error::Unsupported(
                "VLAN tag/trunk configuration is currently supported on Open vSwitch switches only"
                    .into(),
            )),
        }
    }

    /// Prepare an `ovs-ofctl` command for this switch. `command` is the
    /// subcommand, optionally preceded by options; `args` follow the switch.
    pub fn ofctl(&self, command: &[&str], args: &[&str]) -> Result<Command> {
        match self.kind {
            SwitchKind::OpenvSwitch => ovs::ofctl(self.kernel_name(), command, args),
            SwitchKind::LinuxBridge => Err(Error::Unsupported(format!(
                "switch '{}' is a Linux bridge; OpenFlow needs Open vSwitch",
                self.name
            ))),
        }
    }

    /// OpenFlow flows installed in this switch, one per entry.
    pub fn dump_flows(&self) -> Result<Vec<String>> {
        let output = ovs::ofctl_output(self.ofctl(&["dump-flows"], &[])?)?;
        Ok(output
            .lines()
            .filter(|line| line.contains("actions="))
            .map(|line| line.trim().to_string())
            .collect())
    }

    /// Install a flow in `ovs-ofctl` syntax, such as
    /// `priority=10,in_port=1,actions=output:2`.
    pub fn add_flow(&self, flow: &str) -> Result<()> {
        ovs::ofctl_output(self.ofctl(&["add-flow"], &[flow])?).map(drop)
    }

    /// Delete the flows covered by `matching`, or every flow if `None`.
    pub fn del_flows(&self, matching: Option<&str>) -> Result<()> {
        ovs::ofctl_output(self.ofctl(&["del-flows"], matching.as_slice())?).map(drop)
    }

    pub fn delete(&self) -> Result<()> {
        match self.kind {
            SwitchKind::LinuxBridge => Netlink::root()?.delete_link_by_name(self.kernel_name()),
            SwitchKind::OpenvSwitch => ovs::delete_bridge(self.kernel_name()),
        }
    }

    pub fn set_controller(&self, target: Option<&str>) -> Result<()> {
        match self.kind {
            SwitchKind::OpenvSwitch => ovs::set_controller(self.kernel_name(), target),
            SwitchKind::LinuxBridge => Err(Error::Unsupported(
                "controllers can only be attached to Open vSwitch bridges".into(),
            )),
        }
    }
}
