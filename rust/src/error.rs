// ABOUTME: Error type shared by libvirt-top's data sources.
// ABOUTME: Keeps libvirt failures as strings so no libvirt type leaks out.

use thiserror::Error;

/// Something went wrong while talking to a data source.
#[derive(Debug, Error)]
pub enum SourceError {
    /// The connection could not be opened.
    #[error("could not connect to {0}")]
    Connect(String),

    /// A libvirt call failed after the connection was open.
    #[error("libvirt: {0}")]
    Libvirt(String),

    /// libvirt-top was asked to do something that does not make sense.
    #[error("{0}")]
    Action(String),
}

impl SourceError {
    /// Wrap a libvirt error from the `virt` crate.
    pub fn libvirt(error: virt::error::Error) -> Self {
        Self::Libvirt(error.to_string())
    }
}
