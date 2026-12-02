pub mod battery;
pub mod cpu_ram;
pub mod cpuid;
pub mod gpu;
pub mod manager;
pub mod model;
pub mod network;
pub mod peripherals;
pub mod smbios;
pub mod storage;

pub use manager::TelemetryManager;
pub use model::*;
