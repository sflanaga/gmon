use crate::cli::Cli;
use crate::gpu;
use crate::shm::{ShmWriter, ShmSample};
use crate::metrics::SystemSampler;
use std::thread;
use std::time::Duration;
use log::{info, error};

pub fn run(args: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let capacity = args.history_samples();
    info!("Starting daemon with interval {}ms, history capacity {} samples", args.interval, capacity);

    let mut writer = match ShmWriter::new(args.interval, capacity) {
        Ok(w) => w,
        Err(e) => {
            error!("Failed to initialize SHM: {}", e);
            return Err(e);
        }
    };

    let mut sampler = SystemSampler::new(args.interval, &args.net_source, &args.io_source);
    let mut gpu_provider = if args.no_gpu {
        None
    } else {
        gpu::detect_gpu(args.gpu_i2c_interval)
    };

    // Build collected-metric bitmask based on what is actually running
    let mut collected = crate::shm::COLLECTED_CPU_MEM
        | crate::shm::COLLECTED_NET
        | crate::shm::COLLECTED_IO;
    if gpu_provider.is_some() {
        collected |= crate::shm::COLLECTED_GPU;
        if args.gpu_i2c_interval > 0 {
            collected |= crate::shm::COLLECTED_GPU_DETAIL;
        }
    }
    writer.set_collected_mask(collected);

    loop {
        let sys = sampler.sample();
        let gpu_sample = gpu_provider
            .as_mut()
            .map(|g| g.sample())
            .unwrap_or_default();
        
        writer.write(&ShmSample {
            cpu: sys.cpu_usage,
            mem: sys.mem_usage,
            net_rx: sys.net_rx_rate,
            net_tx: sys.net_tx_rate,
            io_read: sys.io_read_rate,
            io_write: sys.io_write_rate,
            gpu_usage: gpu_sample.gpu_usage,
            gpu_mem: gpu_sample.gpu_mem_used,
            gpu_decoder: gpu_sample.decoder_usage,
            gpu_temp: gpu_sample.temperature,
            gpu_fan: gpu_sample.fan_speed,
            gpu_power: gpu_sample.power_watts,
        });

        thread::sleep(Duration::from_millis(args.interval));
    }
}
