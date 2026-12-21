use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::fd::RawFd;
use std::sync::{Arc, Mutex, OnceLock};

use futures_util::{StreamExt, TryStreamExt};
use rtnetlink::packet_core::{
    DefaultNla, NLM_F_ACK, NLM_F_CREATE, NLM_F_REPLACE, NLM_F_REQUEST, NetlinkMessage,
    NetlinkPayload,
};
use rtnetlink::packet_route::RouteNetlinkMessage;
use rtnetlink::packet_route::tc::{TcAttribute, TcHandle, TcMessage};
use rtnetlink::{Handle, LinkBridge, LinkUnspec, LinkVeth, RouteMessageBuilder};

use crate::config::LinkParams;
use crate::error::Result;

use super::namespace::Namespace;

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
        let handle = {
            let _enter = runtime.enter();
            let (connection, handle, _) = rtnetlink::new_connection()?;
            runtime.spawn(connection);
            handle
        };
        drop(guard);

        Ok(Self { handle })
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

    /// Install (or replace) a root netem qdisc on an interface. An empty
    /// parameter set removes any existing root netem qdisc.
    pub fn replace_netem(&self, index: u32, params: &LinkParams) -> Result<()> {
        if params.is_empty() {
            return self.delete_netem(index);
        }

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
            super::tc::options(params),
        )));

        let mut request = NetlinkMessage::from(RouteNetlinkMessage::NewQueueDiscipline(message));
        request.header.flags = NLM_F_REQUEST | NLM_F_ACK | NLM_F_CREATE | NLM_F_REPLACE;

        self.send_tc_request(request, "configure netem")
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
