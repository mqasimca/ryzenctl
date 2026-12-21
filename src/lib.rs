//! Read-only Linux telemetry and profile-specific UEFI inspection.
//! Firmware payloads never leave the decoder as raw bytes.

pub mod benchmark;
pub mod cpu;
pub mod diagnostics;
pub mod firmware;
pub mod hardware;
pub mod telemetry;
