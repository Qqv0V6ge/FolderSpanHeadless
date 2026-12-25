//! Device discovery, authenticated channels, and transfers.

pub mod devices;
pub(crate) mod download;
#[cfg(feature = "pro")]
#[rustfmt::skip]
#[path = "../../pro/src/network/pro_devices.rs"]
pub(crate) mod pro_devices;
pub mod transfer;
pub mod transport;
