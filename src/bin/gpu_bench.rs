use nvml_wrapper::enum_wrappers::device::TemperatureSensor;
use nvml_wrapper::Nvml;
use std::time::{Duration, Instant};

fn main() {
    let nvml = match Nvml::init() {
        Ok(n) => n,
        Err(e) => {
            eprintln!("Failed to init NVML (are you on an NVIDIA machine?): {}", e);
            return;
        }
    };
    
    let device = match nvml.device_by_index(0) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Failed to get device 0: {}", e);
            return;
        }
    };

    println!("Device 0: {:?}", device.name().unwrap_or_else(|_| "Unknown".to_string()));
    println!("\n=== Micro-benchmarking individual NVML calls ===");
    
    // warm up
    let _ = device.utilization_rates();

    let iters = 1_000;

    let start = Instant::now();
    for _ in 0..iters {
        let _ = nvml.device_by_index(0);
    }
    println!("{:<25} {:?}", "device_by_index:", start.elapsed() / iters);

    let start = Instant::now();
    for _ in 0..iters {
        let _ = device.utilization_rates();
    }
    println!("{:<25} {:?}", "utilization_rates:", start.elapsed() / iters);

    let start = Instant::now();
    for _ in 0..iters {
        let _ = device.memory_info();
    }
    println!("{:<25} {:?}", "memory_info:", start.elapsed() / iters);

    let start = Instant::now();
    for _ in 0..iters {
        let _ = device.decoder_utilization();
    }
    println!("{:<25} {:?}", "decoder_utilization:", start.elapsed() / iters);

    let start = Instant::now();
    for _ in 0..iters {
        let _ = device.temperature(TemperatureSensor::Gpu);
    }
    println!("{:<25} {:?}", "temperature:", start.elapsed() / iters);

    let start = Instant::now();
    for _ in 0..iters {
        let _ = device.fan_speed(0);
    }
    println!("{:<25} {:?}", "fan_speed:", start.elapsed() / iters);

    let start = Instant::now();
    for _ in 0..iters {
        let _ = device.power_usage();
    }
    println!("{:<25} {:?}", "power_usage:", start.elapsed() / iters);

    // Benchmarking total sample time
    let start = Instant::now();
    for _ in 0..iters {
        let _ = device.utilization_rates();
        let _ = device.memory_info();
        let _ = device.decoder_utilization();
        let _ = device.temperature(TemperatureSensor::Gpu);
        let _ = device.fan_speed(0);
        let _ = device.power_usage();
    }
    println!("{:<25} {:?}", "TOTAL sample cost:", start.elapsed() / iters);

    println!("\n=== Investigating non-linear load at different polling intervals ===");
    println!("(Measuring how long the block of 6 calls takes when we pause between polls)");
    
    let intervals = [
        Duration::from_millis(1),
        Duration::from_millis(5),
        Duration::from_millis(10),
        Duration::from_millis(50),
        Duration::from_millis(100),
        Duration::from_millis(1000),
    ];

    for &interval in &intervals {
        let mut total_time = Duration::ZERO;
        let mut actual_samples = 0;
        let bench_duration = Duration::from_secs(2);
        
        let start_bench = Instant::now();
        let mut next_wake = Instant::now();
        while start_bench.elapsed() < bench_duration {
            let sample_start = Instant::now();
            let _ = device.utilization_rates();
            let _ = device.memory_info();
            let _ = device.decoder_utilization();
            let _ = device.temperature(TemperatureSensor::Gpu);
            let _ = device.fan_speed(0);
            let _ = device.power_usage();
            total_time += sample_start.elapsed();
            actual_samples += 1;
            
            next_wake += interval;
            let now = Instant::now();
            if next_wake > now {
                std::thread::sleep(next_wake - now);
            } else {
                next_wake = now;
            }
        }
        let avg = if actual_samples > 0 { total_time / actual_samples } else { Duration::ZERO };
        println!("Poll every {:>4?} -> Avg cost: {:?}\t(Samples taken: {})", interval.as_millis(), avg, actual_samples);
    }
}
