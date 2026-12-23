//! The stand-in for the sound device in a build without the `device` feature (the dedicated server's): it never opens, so the
//! engine runs silently as it does on a machine without a sound card.

use super::{DeviceError, DeviceHealth, DeviceRequest, OpenedDevice, OutputBackend};
use crate::ring::RingReader;

/// A device that is never there.
#[derive(Debug, Default)]
pub struct CpalBackend;

impl CpalBackend {
    /// A backend that refuses to open.
    pub fn new() -> Self {
        Self
    }

    /// There is no output device in this build.
    pub fn default_device_name() -> Option<String> {
        None
    }

    /// There is no output device in this build.
    pub fn output_device_names() -> Vec<String> {
        Vec::new()
    }
}

impl OutputBackend for CpalBackend {
    fn open(&mut self, _: &DeviceRequest, _: RingReader) -> Result<OpenedDevice, DeviceError> {
        Err(DeviceError("this build has no sound device".to_owned()))
    }

    fn start(&mut self) -> Result<(), DeviceError> {
        Err(DeviceError("the device is not open".to_owned()))
    }

    fn poll(&mut self) -> DeviceHealth {
        DeviceHealth::Lost("this build has no sound device".to_owned())
    }

    fn close(&mut self) {}
}
