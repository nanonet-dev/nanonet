use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::{Arc, Mutex, OnceLock};

use futures_util::{StreamExt, TryStreamExt};
use rtnetlink::packet_core::{
    DefaultNla, NLM_F_ACK, NLM_F_CREATE, NLM_F_REQUEST, NetlinkMessage, NetlinkPayload,
};
use rtnetlink::packet_route::RouteNetlinkMessage;
use rtnetlink::packet_route::address::AddressAttribute;
use rtnetlink::packet_route::link::LinkAttribute;
use rtnetlink::packet_route::tc::{TcAttribute, TcHandle, TcMessage};
use rtnetlink::{Handle, LinkBridge, LinkUnspec, LinkVeth, RouteMessageBuilder};

use crate::config::LinkParams;
use crate::error::Result;

use super::namespace::Namespace;

const NLM_F_EXCL: u16 = 0x200;

/// Shared Tokio runtime driving every rtnetlink connection in the process.
fn netlink_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("nanonet-netlink")
            .enable_all()
            .build()
            .expect("failed to build nanonet netlink runtime")
    })
}

/// A synchronous facade over rtnetlink.
///
/// Each `Netlink` owns a netlink socket created while the calling thread is
/// inside the target network namespace. The socket remains bound to that
/// namespace after the guard is released. Requests are driven by a shared
/// Tokio runtime so creating a handle is cheap and handles can be reused for
/// the lifetime of a deployment.
pub struct Netlink {
    handle: Handle,
    /// Socket created inside the target namespace for ethtool ioctls.
    ioctl_fd: OwnedFd,
}

impl Netlink {
    pub fn root() -> Result<Self> {
        Self::in_namespace(None)
    }

    pub fn in_namespace(namespace: Option<&Namespace>) -> Result<Self> {
        let guard = match namespace {
            Some(ns) => Some(ns.enter()?),
            None => None,
        };

        let runtime = netlink_runtime();
        let (handle, ioctl_fd) = {
            let _enter = runtime.enter();
            let (connection, handle, _) = rtnetlink::new_connection()?;
            runtime.spawn(connection);
            // SAFETY: plain socket syscall; the resulting fd is wrapped
            // immediately in OwnedFd and inherits the thread's namespace.
            let fd =
                unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
            if fd < 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            // SAFETY: fd is valid and ownership is transferred to OwnedFd.
            let ioctl_fd = unsafe { OwnedFd::from_raw_fd(fd) };
            (handle, ioctl_fd)
        };
        drop(guard);

        Ok(Self { handle, ioctl_fd })
    }

    fn block_on<F: Future>(&self, future: F) -> F::Output {
        netlink_runtime().block_on(future)
    }

    fn handle(&self) -> Handle {
        self.handle.clone()
    }

    pub fn link_index(&self, name: &str) -> Result<Option<u32>> {
        let handle = self.handle();
        self.block_on(async move {
            let mut links = handle.link().get().match_name(name.to_string()).execute();
            match links.try_next().await {
                Ok(link) => Ok(link.map(|link| link.header.index)),
                Err(rtnetlink::Error::NetlinkError(error))
                    if error.code.is_some_and(|code| code.get() == -libc::ENODEV) =>
                {
                    Ok(None)
                }
                Err(error) => Err(error.into()),
            }
        })
    }

    /// Names of every interface in the namespace.
    pub fn link_names(&self) -> Result<Vec<String>> {
        let handle = self.handle();
        self.block_on(async move {
            let mut messages = handle.link().get().execute();
            let mut names = Vec::new();
            while let Some(message) = messages.try_next().await? {
                names.extend(message.attributes.into_iter().find_map(
                    |attribute| match attribute {
                        LinkAttribute::IfName(name) => Some(name),
                        _ => None,
                    },
                ));
            }
            Ok(names)
        })
    }

    pub fn require_link_index(&self, name: &str) -> Result<u32> {
        self.link_index(name)?
            .ok_or_else(|| crate::error::Error::Config(format!("interface '{name}' was not found")))
    }

    pub fn add_veth(&self, name: &str, peer: &str) -> Result<()> {
        let handle = self.handle();
        self.block_on(async move {
            handle
                .link()
                .add(LinkVeth::new(name, peer).build())
                .execute()
                .await?;
            Ok(())
        })
    }

    pub fn add_bridge(&self, name: &str) -> Result<()> {
        let handle = self.handle();
        self.block_on(async move {
            handle
                .link()
                .add(LinkBridge::new(name).build())
                .execute()
                .await?;
            Ok(())
        })
    }

    pub fn move_to_fd(&self, index: u32, fd: RawFd) -> Result<()> {
        let handle = self.handle();
        self.block_on(async move {
            handle
                .link()
                .change(LinkUnspec::new_with_index(index).setns_by_fd(fd).build())
                .execute()
                .await?;
            Ok(())
        })
    }

    pub fn set_up(&self, index: u32, up: bool) -> Result<()> {
        let handle = self.handle();
        self.block_on(async move {
            let builder = LinkUnspec::new_with_index(index);
            let message = if up {
                builder.up().build()
            } else {
                builder.down().build()
            };
            handle.link().change(message).execute().await?;
            Ok(())
        })
    }

    pub fn set_master(&self, index: u32, master: u32) -> Result<()> {
        let handle = self.handle();
        self.block_on(async move {
            handle
                .link()
                .change(LinkUnspec::new_with_index(index).controller(master).build())
                .execute()
                .await?;
            Ok(())
        })
    }

    pub fn set_mac(&self, index: u32, mac: [u8; 6]) -> Result<()> {
        let handle = self.handle();
        self.block_on(async move {
            handle
                .link()
                .change(
                    LinkUnspec::new_with_index(index)
                        .address(mac.to_vec())
                        .build(),
                )
                .execute()
                .await?;
            Ok(())
        })
    }

    pub fn set_mtu(&self, index: u32, mtu: u32) -> Result<()> {
        let handle = self.handle();
        self.block_on(async move {
            handle
                .link()
                .change(LinkUnspec::new_with_index(index).mtu(mtu).build())
                .execute()
                .await?;
            Ok(())
        })
    }

    /// Rename an interface inside the namespace this handle belongs to.
    pub fn set_name(&self, index: u32, name: &str) -> Result<()> {
        let handle = self.handle();
        let name = name.to_string();
        self.block_on(async move {
            handle
                .link()
                .change(LinkUnspec::new_with_index(index).name(name).build())
                .execute()
                .await?;
            Ok(())
        })
    }

    pub fn add_address(&self, index: u32, address: IpAddr, prefix_len: u8) -> Result<()> {
        let handle = self.handle();
        self.block_on(async move {
            handle
                .address()
                .add(index, address, prefix_len)
                .execute()
                .await?;
            Ok(())
        })
    }

    /// Addresses of every interface in the namespace.
    pub fn addresses(&self) -> Result<Vec<IpAddr>> {
        let handle = self.handle();
        self.block_on(async move {
            let mut messages = handle.address().get().execute();
            let mut addresses = Vec::new();
            while let Some(message) = messages.try_next().await? {
                // `Local` is this end and `Address` can be the peer's; they
                // only differ on point-to-point interfaces.
                addresses.extend(message.attributes.iter().filter_map(
                    |attribute| match attribute {
                        AddressAttribute::Local(address) | AddressAttribute::Address(address) => {
                            Some(*address)
                        }
                        _ => None,
                    },
                ));
            }
            Ok(addresses)
        })
    }

    pub fn delete_link(&self, index: u32) -> Result<()> {
        let handle = self.handle();
        self.block_on(async move {
            handle.link().del(index).execute().await?;
            Ok(())
        })
    }

    pub fn delete_link_by_name(&self, name: &str) -> Result<()> {
        if let Some(index) = self.link_index(name)? {
            self.delete_link(index)?;
        }
        Ok(())
    }

    /// Add a default route through `gateway`.
    pub fn add_default_route(&self, gateway: IpAddr) -> Result<()> {
        self.add_route(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0, gateway)
    }

    /// Add a route to `destination/prefix_len` through `gateway`.
    pub fn add_route(&self, destination: IpAddr, prefix_len: u8, gateway: IpAddr) -> Result<()> {
        let route = build_route(destination, prefix_len, gateway)?;
        let handle = self.handle();
        self.block_on(async move {
            handle.route().add(route).execute().await?;
            Ok(())
        })
    }

    /// Delete a route to `destination/prefix_len` through `gateway`.
    pub fn delete_route(&self, destination: IpAddr, prefix_len: u8, gateway: IpAddr) -> Result<()> {
        let route = build_route(destination, prefix_len, gateway)?;
        let handle = self.handle();
        self.block_on(async move {
            handle.route().del(route).execute().await?;
            Ok(())
        })
    }

    /// Add a static neighbour (ARP/NDP) entry.
    pub fn add_neighbour(&self, index: u32, destination: IpAddr, mac: [u8; 6]) -> Result<()> {
        let handle = self.handle();
        self.block_on(async move {
            handle
                .neighbours()
                .add(index, destination)
                .link_layer_address(&mac)
                .execute()
                .await?;
            Ok(())
        })
    }

    /// Disable common NIC offloads (GSO, TSO, GRO) on an interface so packet
    /// timing and size reflect emulated link behavior. Unsupported offloads are
    /// ignored; veths written by some kernels reject individual flags.
    pub fn disable_offloads(&self, iface: &str) -> Result<()> {
        if iface.len() >= libc::IFNAMSIZ {
            return Err(crate::error::Error::Config(format!(
                "interface name '{iface}' is too long for ethtool"
            )));
        }
        // ethtool_value commands from linux/ethtool.h.
        const ETHTOOL_STSO: u32 = 0x0000_001f;
        const ETHTOOL_SGSO: u32 = 0x0000_0024;
        const ETHTOOL_SGRO: u32 = 0x0000_002c;
        #[repr(C)]
        struct EthtoolValue {
            cmd: u32,
            data: u32,
        }
        for cmd in [ETHTOOL_SGSO, ETHTOOL_STSO, ETHTOOL_SGRO] {
            let mut value = EthtoolValue { cmd, data: 0 };
            // SAFETY: zeroed ifreq is valid; name and data pointer are set
            // below for the duration of the ioctl call.
            let mut request: libc::ifreq = unsafe { std::mem::zeroed() };
            for (index, byte) in iface.bytes().enumerate() {
                request.ifr_name[index] = byte as libc::c_char;
            }
            unsafe {
                let slot = std::ptr::addr_of_mut!(request.ifr_ifru) as *mut *mut libc::c_void;
                slot.write((&mut value as *mut EthtoolValue).cast());
            }
            // SAFETY: ioctl receives a valid ifreq with a valid ethtool_value.
            let result = unsafe {
                libc::ioctl(
                    self.ioctl_fd.as_raw_fd(),
                    // The request type differs between glibc and musl.
                    libc::SIOCETHTOOL as _,
                    &mut request,
                )
            };
            if result != 0 {
                let error = std::io::Error::last_os_error();
                match error.raw_os_error() {
                    Some(libc::EOPNOTSUPP | libc::EINVAL | libc::ENODEV) => {}
                    _ => tracing::debug!("ethtool offload cmd {cmd:#x} on {iface}: {error}"),
                }
            }
        }
        Ok(())
    }

    /// Install (or replace) traffic shaping on an interface. An empty parameter
    /// set removes any existing root qdisc.
    ///
    /// When bandwidth is configured the hierarchy is root HTB (1:) -> class
    /// 1:1 -> netem leaf (10:). Delay, jitter, loss, corruption, reordering and
    /// duplication are applied on the netem leaf, while HTB enforces rate.
    pub fn replace_shaping(&self, index: u32, params: &LinkParams) -> Result<()> {
        if params.is_empty() {
            return self.delete_netem(index);
        }
        // Replace cleanly: remove any previous root hierarchy first so
        // switching between netem-only and HTB+netem is idempotent.
        self.delete_netem(index)?;

        if params.bandwidth_kbps.is_some() {
            self.add_htb_shaping(index, params)?;
        } else {
            self.add_root_netem(index, params)?;
        }
        Ok(())
    }

    /// Install (or replace) a root netem qdisc on an interface. An empty
    /// parameter set removes any existing root qdisc.
    pub fn replace_netem(&self, index: u32, params: &LinkParams) -> Result<()> {
        self.replace_shaping(index, params)
    }

    fn add_root_netem(&self, index: u32, params: &LinkParams) -> Result<()> {
        let mut message = TcMessage::with_index(index as i32);
        message.header.handle = TcHandle { major: 1, minor: 0 };
        message.header.parent = TcHandle::ROOT;
        message
            .attributes
            .push(TcAttribute::Kind("netem".to_string()));
        // TCA_OPTIONS is a raw tc_netem_qopt followed by nested attributes.
        // The generic TcAttribute::Options variant would wrap the whole buffer
        // in a nested NLA, which the kernel does not expect for netem.
        message.attributes.push(TcAttribute::Other(DefaultNla::new(
            2,
            super::tc::options(params, true),
        )));

        let mut request = NetlinkMessage::from(RouteNetlinkMessage::NewQueueDiscipline(message));
        request.header.flags = NLM_F_REQUEST | NLM_F_ACK | NLM_F_CREATE | NLM_F_EXCL;
        self.send_tc_request(request, "configure netem")
    }

    fn add_htb_shaping(&self, index: u32, params: &LinkParams) -> Result<()> {
        let bandwidth = params.bandwidth_kbps.unwrap_or_default();
        // Root HTB qdisc 1: with default class 1:1.
        let mut root = TcMessage::with_index(index as i32);
        root.header.handle = TcHandle { major: 1, minor: 0 };
        root.header.parent = TcHandle::ROOT;
        root.attributes.push(TcAttribute::Kind("htb".to_string()));
        root.attributes.push(TcAttribute::Other(DefaultNla::new(
            2,
            super::tc::htb_root_options(),
        )));
        let mut root_request = NetlinkMessage::from(RouteNetlinkMessage::NewQueueDiscipline(root));
        root_request.header.flags = NLM_F_REQUEST | NLM_F_ACK | NLM_F_CREATE | NLM_F_EXCL;
        self.send_tc_request(root_request, "configure HTB root qdisc")?;

        // Leaf class 1:1 with rate == ceil.
        let mut class = TcMessage::with_index(index as i32);
        class.header.handle = TcHandle { major: 1, minor: 1 };
        class.header.parent = TcHandle { major: 1, minor: 0 };
        class.attributes.push(TcAttribute::Kind("htb".to_string()));
        class.attributes.push(TcAttribute::Other(DefaultNla::new(
            2,
            super::tc::htb_class_options(bandwidth),
        )));
        let mut class_request = NetlinkMessage::from(RouteNetlinkMessage::NewTrafficClass(class));
        class_request.header.flags = NLM_F_REQUEST | NLM_F_ACK | NLM_F_CREATE | NLM_F_EXCL;
        self.send_tc_request(class_request, "configure HTB class")?;

        // netem leaf under class 1:1; rate is handled by HTB.
        let mut leaf = TcMessage::with_index(index as i32);
        leaf.header.handle = TcHandle {
            major: 10,
            minor: 0,
        };
        leaf.header.parent = TcHandle { major: 1, minor: 1 };
        leaf.attributes.push(TcAttribute::Kind("netem".to_string()));
        leaf.attributes.push(TcAttribute::Other(DefaultNla::new(
            2,
            super::tc::options(params, false),
        )));
        let mut leaf_request = NetlinkMessage::from(RouteNetlinkMessage::NewQueueDiscipline(leaf));
        leaf_request.header.flags = NLM_F_REQUEST | NLM_F_ACK | NLM_F_CREATE | NLM_F_EXCL;
        self.send_tc_request(leaf_request, "configure netem leaf qdisc")
    }

    /// Remove the root qdisc from an interface. Removing a qdisc that is not
    /// present is treated as success so repeated resets are idempotent.
    pub fn delete_netem(&self, index: u32) -> Result<()> {
        let mut message = TcMessage::with_index(index as i32);
        message.header.handle = TcHandle { major: 0, minor: 0 };
        message.header.parent = TcHandle::ROOT;

        let mut request = NetlinkMessage::from(RouteNetlinkMessage::DelQueueDiscipline(message));
        request.header.flags = NLM_F_REQUEST | NLM_F_ACK;

        let mut handle = self.handle();
        self.block_on(async move {
            let mut response = handle.request(request)?;
            while let Some(message) = response.next().await {
                if let NetlinkPayload::Error(error) = message.payload
                    && let Some(code) = error.code
                {
                    let code = code.get();
                    // ENOENT/EINVAL mean there is no qdisc to remove.
                    if code == -libc::ENOENT || code == -libc::EINVAL {
                        return Ok(());
                    }
                    return Err(crate::error::Error::Command(format!(
                        "failed to remove netem: {error}"
                    )));
                }
            }
            Ok(())
        })
    }

    pub fn delete_neighbour(&self, index: u32, destination: IpAddr) -> Result<()> {
        let handle = self.handle();
        self.block_on(async move {
            let mut message = rtnetlink::packet_route::neighbour::NeighbourMessage::default();
            message.header.family = match destination {
                IpAddr::V4(_) => rtnetlink::packet_route::AddressFamily::Inet,
                IpAddr::V6(_) => rtnetlink::packet_route::AddressFamily::Inet6,
            };
            message.header.ifindex = index;
            message.attributes.push(
                rtnetlink::packet_route::neighbour::NeighbourAttribute::Destination(
                    match destination {
                        IpAddr::V4(ip) => {
                            rtnetlink::packet_route::neighbour::NeighbourAddress::Inet(ip)
                        }
                        IpAddr::V6(ip) => {
                            rtnetlink::packet_route::neighbour::NeighbourAddress::Inet6(ip)
                        }
                    },
                ),
            );
            handle.neighbours().del(message).execute().await?;
            Ok(())
        })
    }

    fn send_tc_request(
        &self,
        request: NetlinkMessage<RouteNetlinkMessage>,
        action: &str,
    ) -> Result<()> {
        let mut handle = self.handle();
        self.block_on(async move {
            let mut response = handle.request(request)?;
            while let Some(message) = response.next().await {
                if let NetlinkPayload::Error(error) = message.payload
                    && error.code.is_some()
                {
                    return Err(crate::error::Error::Command(format!(
                        "failed to {action}: {error}"
                    )));
                }
            }
            Ok(())
        })
    }
}

/// Cache of rtnetlink handles keyed by target namespace.
///
/// Deployment touches the same host namespace many times (links, addresses,
/// gateways, static neighbours). Reusing one socket per namespace avoids
/// per-operation socket creation and lets independent namespaces be configured
/// concurrently without sharing a thread-bound namespace guard.
#[derive(Default)]
pub struct NetlinkPool {
    handles: Mutex<HashMap<String, Arc<Netlink>>>,
}

impl NetlinkPool {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn root(&self) -> Result<Arc<Netlink>> {
        self.get_or_create("\0root", None)
    }

    pub fn in_namespace(&self, namespace: &Namespace) -> Result<Arc<Netlink>> {
        let key = namespace.path().to_string_lossy().to_string();
        self.get_or_create(&key, Some(namespace))
    }

    fn get_or_create(&self, key: &str, namespace: Option<&Namespace>) -> Result<Arc<Netlink>> {
        let mut handles = self.handles.lock().expect("netlink pool mutex poisoned");
        if let Some(handle) = handles.get(key) {
            return Ok(Arc::clone(handle));
        }
        let handle = Arc::new(Netlink::in_namespace(namespace)?);
        handles.insert(key.to_string(), Arc::clone(&handle));
        Ok(handle)
    }
}

fn build_route(
    destination: IpAddr,
    prefix_len: u8,
    gateway: IpAddr,
) -> Result<rtnetlink::packet_route::route::RouteMessage> {
    match (destination, gateway) {
        (IpAddr::V4(destination), IpAddr::V4(gateway)) => {
            Ok(RouteMessageBuilder::<Ipv4Addr>::new()
                .destination_prefix(destination, prefix_len)
                .gateway(gateway)
                .build())
        }
        (IpAddr::V6(destination), IpAddr::V6(gateway)) => {
            Ok(RouteMessageBuilder::<Ipv6Addr>::new()
                .destination_prefix(destination, prefix_len)
                .gateway(gateway)
                .build())
        }
        _ => Err(crate::error::Error::Config(
            "route destination and gateway must use the same address family".into(),
        )),
    }
}
