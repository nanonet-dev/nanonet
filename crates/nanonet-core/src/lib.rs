/*
 * nanonet-core/src/
 * ├── lib.rs               # Eexposes public modules
 * ├── topology.rs          # Topology blueprint (Hosts, Switches, Links)
 * └── runtime/             # The Linux execution layer (Directory/Module)
 *     ├── mod.rs           # Coordinates the runtime deployment
 *     ├── netlink.rs       # Shared netlink utilities (used by host, link, switch)
 *     ├── namespace.rs     # Low-level netns management (create, delete, enter)
 *     ├── host.rs          # Host abstraction: namespace + lo + lifecycle
 *     ├── switch.rs        # Linux Bridge / OVS controls
 *     ├── shell.rs         # Interactive REPL ("nanonet>")
 *     └── link.rs          # Veth pair creation and wiring
 */
pub mod topology;
pub mod runtime;
pub mod config;