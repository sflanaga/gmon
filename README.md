# gmon

gmon is a lightweight Linux system monitor written in Rust. It samples CPU, memory, network, disk I/O, and optional NVIDIA GPU metrics into a shared-memory ring buffer, then renders that history in an Iced GUI.

The important part of the design is that collection and display are separate. Closing the GUI does not stop sampling. If a collector is already running, the GUI attaches to it; if not, the GUI starts one automatically.

## Highlights

- CPU, memory, network, disk I/O, and optional GPU history in one window
- Detached background collector with GUI attach/reopen behavior
- Stacked overlay view and grid view
- Zoom, pan, pause, fullscreen, and runtime refresh-rate controls
- Relative or wall-clock time axis
- Shared-memory history for fast reopen without a database
- Source discovery with `--list`

## Requirements

- Linux
- Rust toolchain for building
- X11 or Wayland for the GUI
- No OpenGL or Vulkan driver needed; the GUI renders in software
- NVIDIA GPU plus NVML for GPU metrics; the rest of the monitor works without it

## Build

```bash
cargo build --release
./target/release/gmon --help
```

If you want the binary on your `PATH`, the usual Rust install route also works:

```bash
cargo install --path .
```

## How It Works

### Default launch

```bash
./target/release/gmon
```

This opens the GUI. If no collector is running yet, gmon starts a detached background daemon first and then attaches to it.

### Detached collector only

```bash
./target/release/gmon --daemon
```

This starts the collector in the background and exits without opening a window.

`--daemon` also replaces any existing collector before starting the new one, so it is effectively a restart with new settings.

### Stop the collector

```bash
./target/release/gmon --reset-daemon
```

This stops the currently running collector and exits.

### History storage

History is kept in POSIX shared memory, so it survives closing and reopening the GUI, but it does not survive reboot.

If you start the GUI with different sampling or history settings while a daemon is already running, the GUI follows the running daemon and warns about the mismatch. Restart the daemon if you want new collector settings to take effect.

## CLI Reference

`--interval`, `--refresh`, and `--gpu-interval` accept plain milliseconds or time strings such as `500ms`, `1s`, `2m`, or `1h`.

`--history` is slightly different:

- Plain number: sample count, for example `1200`
- Time string: desired history duration, for example `30s`, `10m`, `1h`, `158h`

| Flag | Meaning | Default |
| --- | --- | --- |
| `-I`, `--interval` | Sampling interval for CPU, memory, network, and disk I/O | `1s` |
| `-R`, `--refresh` | GUI redraw interval; clamped to at least the daemon interval | `250ms` |
| `-H`, `--history` | Ring-buffer depth as samples or duration | `1200` |
| `-n`, `--net-source` | Network interface to monitor; omit to aggregate all interfaces | all interfaces |
| `-i`, `--io-source` | Disk device name from `/proc/diskstats`; omit to auto-detect the device behind `/home`, falling back to `/` | auto |
| `-t`, `--time-mode` | Time-axis labels: `rel` or `abs` | `rel` |
| `--daemon` | Start or replace the detached collector, then exit | off |
| `-r`, `--reset-daemon` | Stop the running collector and exit | off |
| `-l`, `--list` | Print available network and disk sources, then exit | off |
| `--no-gpu` | Disable GPU monitoring entirely | off |
| `--gpu-interval` | GPU polling interval; clamped to at least the sampling interval; `0` disables GPU monitoring entirely | `1s` |

## Examples

```bash
# Default GUI launch. Starts a daemon automatically if needed.
./target/release/gmon

# Keep one hour of history at 500ms sampling.
./target/release/gmon --interval 500ms --history 1h

# Redraw every 2s instead of once per sample, to save a little CPU.
# Values below --interval have no effect, since refresh is clamped to it.
./target/release/gmon --refresh 2s

# Monitor a specific network interface and disk device.
./target/release/gmon --net-source enp34s0 --io-source nvme0n1

# Slow GPU polling down to every 4 seconds.
./target/release/gmon --gpu-interval 4s

# Disable GPU metrics entirely.
./target/release/gmon --no-gpu

# Show available network and disk sources.
./target/release/gmon --list

# Start a detached collector with a long history window.
./target/release/gmon --daemon --interval 1s --gpu-interval 4s --history 158h

# Stop the current collector.
./target/release/gmon --reset-daemon
```

## Keep History Running from Boot

If you want the collector running all the time so the GUI can attach later and immediately show history, starting the daemon at login or boot is a good fit.

A crontab entry works well:

```cron
@reboot /path/to/gmon --interval 1s --gpu-interval 4s -r --daemon -H 158h
```

Notes:

- At `1s` sampling, `158h` keeps about 6.6 days of history.
- The ring buffer stores 12 `f32` channels, so storage is roughly `48 bytes * sample_count`, plus a small header. `158h` at `1s` is about 27 MB in shared memory.
- `-r` is redundant here, though harmless: `--daemon` already replaces any existing collector.

## Controls

| Key | Action |
| --- | --- |
| `Q` | Quit the GUI |
| `S` | Toggle stacked view and grid view |
| `T` | Toggle relative and absolute time labels |
| `A` | Pause or resume rendering; sampling continues in the daemon |
| `F` | Toggle fullscreen |
| `H` or `F1` | Toggle the info overlay |
| `Z` | Toggle fit-to-history and 1:2 sample-to-pixel zoom |
| `+` / `-` | Zoom in or out |
| `<` / `>` | Halve or double the GUI refresh interval |
| `Left` / `J` | Scroll backward through history |
| `Right` / `K` | Scroll forward through history |
| `1` | Toggle CPU / memory |
| `2` | Toggle disk I/O |
| `3` | Toggle network |
| `4` | Toggle GPU usage / memory |
| `5` | Toggle GPU detail |
| `Shift` + drag | Box-zoom into a region |
| `Shift` + mouse wheel | Zoom at the cursor |

The info overlay also shows the active sampling interval, refresh rate, history length, selected sources, GPU status, GPU polling interval, and the OS path of the shared-memory segment.

## Architecture

The code is split into a small set of focused modules:

- `src/main.rs`: CLI entry point and daemon/GUI startup logic
- `src/cli.rs`: argument parsing and duration/history parsing
- `src/daemon.rs`: collector loop and shared-memory writer
- `src/metrics.rs`: `/proc` sampling for CPU, memory, network, and disk I/O
- `src/gpu.rs`: NVIDIA GPU sampling via NVML
- `src/shm.rs`: shared-memory ring buffer protocol
- `src/gui.rs`: application state, input handling, polling, and overlays
- `src/render.rs`: canvas rendering, axes, legends, and zoom visualization

There is also a helper benchmark binary:

```bash
cargo run --release --bin gpu_bench
```

## Notes and Limits

- Linux only
- GPU metrics currently rely on NVML and monitor only a supported NVIDIA device
- History is RAM-backed shared memory, not on-disk persistence
- Long history windows are cheap enough for normal use, but they do consume `/dev/shm` space linearly with sample count

## License

No license has been specified for this project yet.
