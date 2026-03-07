mod cli;
mod daemon;
mod gpu;
mod gui;
mod metrics;
mod render;
mod shm;

use clap::Parser;
use log::info;
use std::process::Command;
use std::thread;
use std::time::Duration;

pub fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::init();
    let args = cli::Cli::parse();

    if args.list {
        metrics::list_system_sources();
        return Ok(());
    }

    if args.daemon {
        daemon::run(args)?;
        return Ok(());
    }

    // Handle reset-daemon flag
    if args.reset_daemon
        && let Ok(reader) = shm::ShmReader::attach()
        && let Some(pid) = reader.is_alive().then(|| reader.get_pid())
    {
        info!("Resetting daemon: killing PID {}...", pid);
        let _ = Command::new("kill").arg(pid.to_string()).status();
        // Give it a moment to die to avoid race with is_alive() check below
        thread::sleep(Duration::from_millis(200));
        // We rely on the spawn logic below to detect the dead PID and cleanup the stale SHM file
    }

    // GUI Mode: Try to attach to SHM
    let shm_reader = match shm::ShmReader::attach() {
        Ok(reader) if reader.is_alive() => {
            // Check for configuration mismatch
            let daemon_interval = reader.get_interval();
            let daemon_capacity = reader.get_capacity();
            let requested_samples = args.history_samples();

            if args.interval != daemon_interval {
                eprintln!("Warning: Daemon is running with interval {}ms, but you requested {}ms.", daemon_interval, args.interval);
                eprintln!("The GUI will sync to the daemon's interval.");
                eprintln!("To restart the daemon with new settings, use --reset-daemon (-r).");
            } else if requested_samples > daemon_capacity {
                eprintln!("Warning: Daemon history capacity ({}) is smaller than requested ({}).", daemon_capacity, requested_samples);
                eprintln!("You will only see up to {} samples of history from the daemon.", daemon_capacity);
                eprintln!("To restart the daemon with larger capacity, use --reset-daemon (-r).");
            }

            info!("Attached to existing daemon SHM.");
            reader
        }
        _ => {
            info!("Daemon not found or dead. Spawning background collector...");
            
            // Spawn self as daemon
            let exe = std::env::current_exe()?;
            let mut cmd = Command::new(exe);
            cmd.arg("--daemon");
            
            // Pass through relevant args
            cmd.arg("--interval").arg(args.interval.to_string());
            cmd.arg("--history").arg(&args.history); // Pass history arg
            if let Some(net) = &args.net_source {
                cmd.arg("--net-source").arg(net);
            }
            if let Some(io) = &args.io_source {
                cmd.arg("--io-source").arg(io);
            }
            if args.no_gpu {
                cmd.arg("--no-gpu");
            }
            if args.no_gpu_i2c {
                cmd.arg("--no-gpu-i2c");
            }
            
            // Redirect stdio to allow full detachment
            cmd.stdin(std::process::Stdio::null());
            cmd.stdout(std::process::Stdio::null());
            cmd.stderr(std::process::Stdio::null());
            
            cmd.spawn()?;

            // Wait for SHM to appear
            let mut attempts = 0;
            loop {
                thread::sleep(Duration::from_millis(100));
                match shm::ShmReader::attach() {
                    Ok(reader) if reader.is_alive() => break reader,
                    Ok(_) => {
                        // Exists but dead (or not fully initialized? Writer writes PID first thing)
                        // If writer is in process of writing, init might not be done? 
                        // SharedState::init sets PID.
                        // ShmemConf::create() zeroes memory?
                        // If zeroed, PID=0. /proc/0 doesn't exist. is_alive returns false.
                        // So we wait.
                    }
                    Err(_) => {}
                }
                attempts += 1;
                if attempts > 50 { // 5 seconds timeout
                    return Err("Timed out waiting for daemon to start".into());
                }
            }
        }
    };

    gui::run(args, shm_reader)?;
    Ok(())
}
