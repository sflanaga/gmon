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
/// `i2c_interval_ms` controls how often slow I2C metrics (temp, fan, power)
/// are polled.  0 = disabled.
///
/// Returns `None` if no supported GPU is found.
pub fn detect_gpu(i2c_interval_ms: u64) -> Option<Box<dyn GpuProvider>> {
    // Try NVIDIA first
    match NvidiaGpu::new(i2c_interval_ms) {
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
    last_temperature: f32,
    last_fan_speed: f32,
    last_power_watts: f32,
    last_i2c_time: Option<std::time::Instant>,
    i2c_interval: std::time::Duration, // Duration::ZERO means disabled
}

impl NvidiaGpu {
    fn new(i2c_interval_ms: u64) -> Option<Self> {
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
            last_temperature: 0.0,
            last_fan_speed: 0.0,
            last_power_watts: 0.0,
            last_i2c_time: None,
            i2c_interval: std::time::Duration::from_millis(i2c_interval_ms),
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

        // I2C metrics (temp, fan, power) — throttled by i2c_interval.
        // Duration::ZERO means disabled entirely.
        let update_i2c = if self.i2c_interval.is_zero() {
            false
        } else if let Some(last) = self.last_i2c_time {
            last.elapsed() >= self.i2c_interval
        } else {
            true // first sample — always read
        };

        if update_i2c {
            self.last_i2c_time = Some(std::time::Instant::now());
            let temp = device.temperature(TemperatureSensor::Gpu).ok();
            let fan = device.fan_speed(0).ok();
            let power = device.power_usage().ok(); // milliwatts

            self.last_temperature = temp.map(|t| t as f32).unwrap_or(0.0);
            self.last_fan_speed = fan.map(|f| f as f32).unwrap_or(0.0);
            self.last_power_watts = power.map(|p| p as f32 / 1000.0).unwrap_or(0.0);
        }

        GpuSample {
            gpu_usage: utilization.map(|u| u.gpu as f32).unwrap_or(0.0),
            gpu_mem_used: memory_info.map(|m| m.used as f32).unwrap_or(0.0),
            decoder_usage: decoder.map(|d| d.utilization as f32).unwrap_or(0.0),
            temperature: self.last_temperature,
            fan_speed: self.last_fan_speed,
            power_watts: self.last_power_watts,
        }
    }

    fn name(&self) -> &str {
        &self.device_name
    }
}
