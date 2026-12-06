//! iPhone/iPad no cabo: núcleo em `hangar-device-install` e rotas HTTP aqui.
pub use hangar_device_install::{DeviceError, DeviceInfo, DeviceLink, FakeLink, UsbLink, apple, device, job, pairing};
pub mod routes;
