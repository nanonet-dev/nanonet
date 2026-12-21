use thiserror::Error;

/// Errors returned by nanonet's control plane.
#[derive(Debug, Error)]
pub enum Error {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("system call error: {0}")]
    Nix(#[from] nix::Error),

    #[error("netlink error: {0}")]
    Netlink(#[from] rtnetlink::Error),

    #[error("invalid topology: {0}")]
    Topology(String),

    #[error("configuration error: {0}")]
    Config(String),

    #[error("namespace error: {0}")]
    Namespace(String),

    #[error("command failed: {0}")]
    Command(String),

    #[error("unsupported feature: {0}")]
    Unsupported(String),

    #[error(
        "not running as root (network namespaces require CAP_NET_ADMIN and CAP_SYS_ADMIN); retry with sudo \"$(command -v nanonet)\" or --rootless"
    )]
    NotRoot,
}

pub type Result<T> = std::result::Result<T, Error>;
