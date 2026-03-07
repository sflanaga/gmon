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
pub fn detect_gpu(no_i2c: bool) -> Option<Box<dyn GpuProvider>> {
    // Try NVIDIA first
    match NvidiaGpu::new(no_i2c) {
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
    sample_count: u32,
    last_sample_time: Option<std::time::Instant>,
    no_i2c: bool,
}

impl NvidiaGpu {
    fn new(no_i2c: bool) -> Option<Self> {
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
            sample_count: 0,
            last_sample_time: None,
            no_i2c,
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

        let now = std::time::Instant::now();
        let mut update_slow = false;

        if let Some(last) = self.last_sample_time {
            let elapsed = now.duration_since(last);
            if elapsed.as_secs() >= 1 {
                // Polling at 1s or slower -> update every time
                update_slow = true;
                self.sample_count = 0;
            } else {
                // Polling fast -> update every 4th sample
                self.sample_count += 1;
                if self.sample_count >= 4 {
                    update_slow = true;
                    self.sample_count = 0;
                }
            }
        } else {
            update_slow = true;
            self.sample_count = 0;
        }
        self.last_sample_time = Some(now);

        if self.no_i2c {
            update_slow = false;
        }

        if update_slow {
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
