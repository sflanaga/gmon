mod cli;
mod daemon;
mod gpu;
mod gui;
mod metrics;
mod render;
mod shm;

use clap::Parser;
use log::{info, warn};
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

    // Stop any existing daemon when --reset-daemon or --daemon is used.
    if args.reset_daemon || args.daemon {
        match shm::ShmReader::attach() {
            Ok(reader) if reader.is_alive() => {
                let pid = reader.get_pid();
                info!(
                    "Stopping existing daemon pid={} (interval={}ms, capacity={} samples)",
                    pid,
                    reader.get_interval(),
                    reader.get_capacity()
                );
                match Command::new("kill").arg(pid.to_string()).status() {
                    Ok(status) if status.success() => {
                        info!("Sent TERM to pid={} successfully", pid);
                    }
                    Ok(status) => {
                        warn!(
                            "kill pid={} returned non-zero status {:?}; startup will continue and stale SHM cleanup may still recover",
                            pid,
                            status.code()
                        );
                    }
                    Err(err) => {
                        warn!(
                            "Failed to execute kill for pid={} ({:?}); startup will continue",
                            pid,
                            err
                        );
                    }
                }
                // Give it a moment to die to avoid race with startup below.
                thread::sleep(Duration::from_millis(200));
            }
            Ok(reader) => {
                info!(
                    "SHM exists but pid={} is not alive; continuing",
                    reader.get_pid()
                );
            }
            Err(_) => {
                info!("No existing daemon found");
            }
        }
        // --reset-daemon alone: stop and exit.
        if args.reset_daemon && !args.daemon {
            return Ok(());
        }
    }

    if args.daemon {
        // If we are not already the background worker, re-exec self detached and exit.
        if std::env::var("GMON_DAEMON_CHILD").is_err() {
            let exe = std::env::current_exe()?;
            let original_args: Vec<String> = std::env::args().skip(1).collect();
            let mut cmd = Command::new(exe);
            cmd.args(&original_args);
            cmd.env("GMON_DAEMON_CHILD", "1");
            cmd.stdin(std::process::Stdio::null());
            cmd.stdout(std::process::Stdio::null());
            cmd.stderr(std::process::Stdio::null());
            cmd.spawn()?;
            return Ok(());
        }

        let net_src = args.net_source.as_deref().unwrap_or("all");
        let io_src = args.io_source.as_deref().unwrap_or("auto");
        info!(
            "Daemon launch parameters: interval={}ms, history='{}' ({} samples), net_source={}, io_source={}, no_gpu={}, gpu_i2c_interval={}ms",
            args.interval,
            args.history,
            args.history_samples(),
            net_src,
            io_src,
            args.no_gpu,
            args.gpu_i2c_interval
        );
        daemon::run(args)?;
        return Ok(());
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
            cmd.arg("--gpu-i2c-interval").arg(args.gpu_i2c_interval.to_string());
            
            // Redirect stdio to allow full detachment
            cmd.env("GMON_DAEMON_CHILD", "1");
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
