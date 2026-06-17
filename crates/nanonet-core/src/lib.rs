/*
 * nanonet-core/src/
 * ├── lib.rs               # Eexposes public modules
 * ├── topology.rs          # Topology blueprint (Hosts, Switches, Links)
 * └── runtime/             # The Linux execution layer (Directory/Module)
 *     ├── mod.rs           # Coordinates the runtime deployment
 *     ├── namespace.rs     # Low-level Linux netns management
 *     ├── host.rs          # Active Host process tracking
 *     ├── switch.rs        # Linux Bridge / OVS controls
 *     ├── shell.rs         # Interactive REPL ("nanonet>")
 *     └── link.rs          # Veth pair creation and wiring
 */
pub mod topology;
pub mod runtime;
pub mod config;