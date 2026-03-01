//! GPU monitoring abstraction layer.
//!
//! Provides a trait-based interface for GPU stats collection,
//! allowing different backends (NVIDIA, AMD, etc.) to be swapped in.

use log::{info, warn};
use nvml_wrapper::Nvml;
use nvml_wrapper::enum_wrappers::device::TemperatureSensor;

/// A single snapshot of GPU metrics.
#[derive(Debug, Clone, Copy, Default)]
pub struct GpuSample {
    /// GPU core utilization (0–100%)
    pub gpu_usage: f32,
    /// GPU memory used (bytes)
    pub gpu_mem_used: f32,
    /// Video decoder utilization (0–100%)
    pub decoder_usage: f32,
    /// GPU temperature (°C)
    pub temperature: f32,
    /// Fan speed (0–100%)
    pub fan_speed: f32,
    /// Power draw (watts)
    pub power_watts: f32,
}

/// Trait for GPU monitoring backends.
pub trait GpuProvider: Send {
    /// Collect a snapshot of GPU statistics.
    fn sample(&mut self) -> GpuSample;
    /// Human-readable name of the GPU device.
    fn name(&self) -> &str;
}

/// Detect and initialise the best available GPU provider.
///
/// Returns `None` if no supported GPU is found.
pub fn detect_gpu() -> Option<Box<dyn GpuProvider>> {
    // Try NVIDIA first
    match NvidiaGpu::new() {
        Some(gpu) => {
            info!("GPU detected: {}", gpu.name());
            Some(Box::new(gpu))
        }
        None => {
            info!("No supported GPU detected (NVML unavailable or no devices found)");
            None
        }
    }
}

// ---------------------------------------------------------------------------
// NVIDIA backend (via nvml-wrapper)
// ---------------------------------------------------------------------------

/// NVIDIA GPU provider using NVML.
struct NvidiaGpu {
    nvml: Nvml,
    device_index: u32,
    device_name: String,
}

impl NvidiaGpu {
    fn new() -> Option<Self> {
        let nvml = match Nvml::init() {
            Ok(n) => n,
            Err(e) => {
                warn!("NVML init failed: {}", e);
                return None;
            }
        };
        let count = nvml.device_count().ok()?;
        if count == 0 {
            return None;
        }
        let device = nvml.device_by_index(0).ok()?;
        let name = device.name().unwrap_or_else(|_| "NVIDIA GPU".into());
        Some(Self {
            nvml,
            device_index: 0,
            device_name: name,
        })
    }
}

impl GpuProvider for NvidiaGpu {
    fn sample(&mut self) -> GpuSample {
        let device = match self.nvml.device_by_index(self.device_index) {
            Ok(d) => d,
            Err(_) => return GpuSample::default(),
        };

        let utilization = device.utilization_rates().ok();
        let memory_info = device.memory_info().ok();
        let decoder = device.decoder_utilization().ok();
        let temp = device.temperature(TemperatureSensor::Gpu).ok();
        let fan = device.fan_speed(0).ok();
        let power = device.power_usage().ok(); // milliwatts

        GpuSample {
            gpu_usage: utilization.map(|u| u.gpu as f32).unwrap_or(0.0),
            gpu_mem_used: memory_info.map(|m| m.used as f32).unwrap_or(0.0),
            decoder_usage: decoder.map(|d| d.utilization as f32).unwrap_or(0.0),
            temperature: temp.map(|t| t as f32).unwrap_or(0.0),
            fan_speed: fan.map(|f| f as f32).unwrap_or(0.0),
            power_watts: power.map(|p| p as f32 / 1000.0).unwrap_or(0.0),
        }
    }

    fn name(&self) -> &str {
        &self.device_name
    }
}
