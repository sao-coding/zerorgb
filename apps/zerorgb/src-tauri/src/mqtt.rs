//! Tauri-layer integration for `zerorgb-mqtt`: `DriverHost` forwarding to `zerorgb-runtime`.

use std::sync::Arc;
use zerorgb_core::device::DeviceId;
use zerorgb_core::driver::DeviceDriver;
use zerorgb_mqtt::DriverHost;
use zerorgb_runtime::Runtime;

pub struct RuntimeDriverHost(pub Arc<Runtime>);

impl DriverHost for RuntimeDriverHost {
    fn register_driver(&self, driver: Box<dyn DeviceDriver>) {
        self.0.add_driver(driver);
    }

    fn unregister_driver(&self, id: &DeviceId) {
        self.0.remove_driver(id);
    }
}
