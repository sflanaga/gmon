use crate::cli::Cli;
use crate::gpu;
use crate::shm::{ShmWriter, ShmSample};
use crate::metrics::SystemSampler;
use std::thread;
use std::time::Duration;
use log::{info, error};

pub fn run(args: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let interval_ms = args.interval_ms();
    let gpu_interval_ms = args.gpu_interval_ms();
    let capacity = args.history_samples();
    info!("Starting daemon with interval {}ms, gpu_interval {}ms, history capacity {} samples",
        interval_ms, gpu_interval_ms, capacity);

    let mut writer = match ShmWriter::new(interval_ms, capacity) {
        Ok(w) => w,
        Err(e) => {
            error!("Failed to initialize SHM: {}", e);
            return Err(e);
        }
    };

    let mut sampler = SystemSampler::new(interval_ms, &args.net_source, &args.io_source);
    let mut gpu_provider = if args.no_gpu || gpu_interval_ms == 0 {
        None
    } else {
        gpu::detect_gpu()
    };

    // Build collected-metric bitmask based on what is actually running
    let mut collected = crate::shm::COLLECTED_CPU_MEM
        | crate::shm::COLLECTED_NET
        | crate::shm::COLLECTED_IO;
    if gpu_provider.is_some() {
        collected |= crate::shm::COLLECTED_GPU | crate::shm::COLLECTED_GPU_DETAIL;
    }
    writer.set_collected_mask(collected);

    let mut last_gpu_sample = gpu::GpuSample::default();
    let gpu_period = Duration::from_millis(gpu_interval_ms.max(interval_ms));
    let mut last_gpu_time: Option<std::time::Instant> = None;

    loop {
        let sys = sampler.sample();

        if let Some(ref mut g) = gpu_provider {
            let due = match last_gpu_time {
                None => true,
                Some(t) => t.elapsed() >= gpu_period,
            };
            if due {
                last_gpu_sample = g.sample();
                last_gpu_time = Some(std::time::Instant::now());
            }
        }

        writer.write(&ShmSample {
            cpu: sys.cpu_usage,
            mem: sys.mem_usage,
            net_rx: sys.net_rx_rate,
            net_tx: sys.net_tx_rate,
            io_read: sys.io_read_rate,
            io_write: sys.io_write_rate,
            gpu_usage: last_gpu_sample.gpu_usage,
            gpu_mem: last_gpu_sample.gpu_mem_used,
            gpu_decoder: last_gpu_sample.decoder_usage,
            gpu_temp: last_gpu_sample.temperature,
            gpu_fan: last_gpu_sample.fan_speed,
            gpu_power: last_gpu_sample.power_watts,
        });

        thread::sleep(Duration::from_millis(interval_ms));
    }
}
