# gmon

A lightweight, real-time system monitor built in Rust using the [iced](https://iced.rs) GUI framework. It visualises CPU, memory, network, disk I/O, and GPU metrics. System metrics are sourced from Linux `/proc` files; GPU metrics use NVML (NVIDIA).

>Note: AI vibe-coded... mostly.

## Features

- **12 metric channels** — CPU utilisation (%), memory utilisation (%), network throughput (RX/TX bytes/s), disk I/O throughput (read/write bytes/s), GPU utilisation (%), GPU memory, GPU decoder (%), GPU temperature, fan speed, and power draw.
- **Two view modes** — single stacked graph (all metrics overlaid) or a dynamic grid layout with dedicated panels per group. Toggle with `S`.
- **Metric group toggles** — keys `1`–`5` toggle visibility of CPU/Mem, Disk IO, Network, GPU, and GPU Detail groups. Groups with no collected data are disabled automatically.
- **NVIDIA GPU monitoring** — GPU usage, memory, and video decoder via NVML. Temperature, fan speed, and power draw via I2C with configurable polling interval (`--gpu-i2c-interval`). GPU monitoring can be fully disabled with `--no-gpu`.
- **Adaptive axis scaling** — network, I/O, GPU memory, and GPU power Y-axes automatically scale up when values spike and decay back down when they subside, keeping the graph readable at any scale.
- **Dynamic axis margins** — label widths are estimated per-frame from the actual scale values, so the graph area grows or shrinks to keep axis labels fully visible without wasting space.
- **Zoomable history** — `+`/`-` doubles or halves the visible time window. `Left`/`J` and `Right`/`K` scroll through the history buffer.
- **Flexible history specification** — the `-H` flag accepts a plain sample count (`1200`) or a duration with units: `30s`, `10m`, `1h`. Duration is converted to the required sample count using the configured interval.
- **Time axis modes** — the `-t` flag toggles between relative time offsets (`-5.0s`, `-2m`) and absolute wall-clock time (`14:30.50`, `09:30`).
- **Auto-detected disk source** — when no `-i` flag is given, the application reads `/proc/self/mountinfo` to find the block device backing `/home` (falling back to `/`), resolves device-mapper symlinks, and matches against `/proc/diskstats`.
- **In-app info overlay** — press `H` or `F1` to see keyboard shortcuts and the active monitoring configuration (interval, refresh rate, history depth, net/IO sources, GPU status).
- **Time Mode** — press `T` to toggle between relative time (e.g. `-30s`) and absolute wall-clock time (e.g. `14:05:30`).
- **Pause / resume** — press `A` to freeze the display while data continues to be sampled in the background.
- **Adjustable refresh rate** — `<`/`>` halve/double the GUI refresh interval at runtime for power saving. The `-R` flag sets the initial rate (default 250ms).
- **Zoom / Scroll** —
  - `+`/`-` zoom in/out (halve/double visible time window).
  - `Shift+Drag` selects a specific region to zoom into.
  - `Z` toggles between "fit populated history" and "1:2 pixel-perfect zoom".
  - `Shift+Wheel` zooms at the cursor for fine control.
  - `Left`/`J` and `Right`/`K` scroll through the history buffer.
- **Fullscreen** — press `F` to toggle fullscreen mode.
- **Source listing** — `--list` / `-l` prints available network interfaces and disk devices with cumulative I/O counts, to help choose `-n` and `-i` values.
- **Background Persistence** — Metrics are collected by a lightweight background daemon. Closing the GUI does not stop data collection; history is kept in shared memory and is available when you reopen the app.

## Daemon & GUI Lifecycle

- The GUI always talks to a background daemon via shared memory in `/dev/shm` (Linux).
- **Headless mode:** `--daemon` starts the collector only (no window). Stop it with `Ctrl+C` or kill the process.
- **Default GUI mode:** If no daemon is running, the GUI automatically spawns one with your requested interval/history and then connects to it. The daemon keeps running after you close the window, so reopening the GUI shows continuous history.
- **Changing settings:** Use `--reset-daemon` (or `-r`) to kill any existing daemon and start a new one with your current flags. Otherwise the GUI will sync to the daemon's existing interval/history and warn about mismatches.
- **Listings:** `--list` prints available network/disk sources and exits (no daemon or GUI).

> The daemon continues collecting into shared memory after the GUI exits. Stop it with `--reset-daemon` or by killing the daemon PID. `Ctrl+C` only stops it when you launched it in the foreground with `--daemon`.

## Usage

```
cargo build --release
./target/release/gmon [OPTIONS]
```

### Options

| Flag | Description | Default |
|------|-------------|---------|
| `-I`, `--interval` | Sampling interval in milliseconds | `1000` |
| `-R`, `--refresh` | GUI refresh interval in milliseconds (min = daemon interval) | `250` |
| `-H`, `--history`  | History buffer size — sample count or duration (`30s`, `10m`, `1h`) | `1200` |
| `-n`, `--net-source` | Network interface to monitor (omit for all) | all |
| `-i`, `--io-source`  | Disk device name from `/proc/diskstats` (omit for auto-detect) | auto |
| `-t`, `--time-mode`  | Time axis mode: `rel` (relative) or `abs` (absolute) | `rel` |
| `--no-gpu` | Disable GPU monitoring entirely | — |
| `--gpu-i2c-interval` | GPU I2C polling interval in ms for temp/fan/power (0 = disabled) | `1000` |
| `--daemon`         | Run as a background collector daemon only (no GUI) | — |
| `-r`, `--reset-daemon` | Kill any existing daemon and start a new one with provided args | — |
| `-l`, `--list`       | List available network and disk sources, then exit | — |

### Examples

```bash
# Default: 1s interval, 1200 samples, auto-detect disk
./target/release/gmon

# Monitor for 1 hour of history at 500ms resolution
./target/release/gmon -I 500 -H 1h

# Slow GUI refresh (1s) for lower CPU usage
./target/release/gmon -R 1000

# Monitor a specific NVMe partition and network interface
./target/release/gmon -i nvme0n1p2 -n enp34s0

# Disable GPU I2C (no temp/fan/power), keep usage/mem/decoder
./target/release/gmon --gpu-i2c-interval 0

# Disable GPU monitoring entirely
./target/release/gmon --no-gpu

# List available sources
./target/release/gmon -l

# Run headless collector only (daemon)
./target/release/gmon --daemon -I 500 -H 30m -n eth0 -i nvme0n1
```

### Keyboard Shortcuts

| Key | Action |
|-----|--------|
| `Q` | Quit |
| `S` | Toggle grid / stacked view |
| `T` | Toggle Time Mode (Abs/Rel) |
| `A` | Toggle animation (pause / resume) |
| `F` | Toggle fullscreen |
| `H` / `F1` | Toggle info overlay |
| `Z` | Toggle fit-populated / 1:2 zoom |
| `+` / `-` | Zoom in / out (visible history range) |
| `<` / `>` | Halve / double GUI refresh rate |
| `Shift` + Drag | Select region to zoom into |
| `Shift` + Wheel | Zoom at cursor (fine control) |
| `Left` / `J` | Scroll history backward |
| `Right` / `K` | Scroll history forward |
| `1` | Toggle CPU / Memory |
| `2` | Toggle Disk IO (Read/Write) |
| `3` | Toggle Network (Down/Up) |
| `4` | Toggle GPU (Usage% / Memory) [if collected] |
| `5` | Toggle GPU Detail (Decoder%, Temp, Fan%, Power) [if collected] |

## Dependencies

| Crate | Version | Purpose |
|-------|---------|---------|
| iced | 0.12 | GUI framework (canvas, tokio features) |
| clap | 4.4 | CLI argument parsing (derive) |
| env_logger | 0.10 | Logging |
| log | 0.4 | Logging facade |
| chrono | 0.4 | Wall-clock time for absolute time labels |
| shared_memory | 0.12 | POSIX shared memory IPC |
| nvml-wrapper | 0.10 | NVIDIA GPU monitoring (wraps NVML C library) |

## Requirements

- Linux (relies on `/proc` filesystem)
- Rust 2024 edition
- A display server (X11 or Wayland) for the GUI
- NVIDIA GPU + NVML library for GPU monitoring (optional; gracefully degraded if absent)

---

# Design

## Architecture

**gmon** uses a **daemon/GUI split architecture** communicating via POSIX shared memory. The daemon collects metrics; any number of GUI instances can attach and display them.

```
┌─────────────────────────────────────┐
│            main.rs                  │
│  CLI parsing → daemon or GUI mode   │
│  Auto-spawns daemon if not running  │
└──────┬────────────────┬─────────────┘
       │                │
  ┌────▼────┐     ┌─────▼─────┐
  │ daemon  │     │   gui     │
  │ (headless)    │ (iced app)│
  └────┬────┘     └─────┬─────┘
       │                │
  ┌────▼────┐     ┌─────▼─────┐
  │ metrics │     │  render   │
  │ (/proc) │     │ (canvas)  │
  └─────────┘     └───────────┘
       │                │
  ┌────▼────┐     ┌─────▼─────┐
  │   gpu   │     │   shm     │
  │ (NVML)  │     │ (reader)  │
  └─────────┘     └───────────┘
       │                ▲
       └────► shm ──────┘
            (writer)
```

### Data Flow
1. **Daemon** (`daemon.rs`) runs a tight `loop { sample(); write_shm(); sleep(); }`.
2. **SystemSampler** (`metrics.rs`) reads `/proc/stat`, `/proc/meminfo`, `/proc/net/dev`, `/proc/diskstats` via kept-open file handles (seek-to-0 + read pattern).
3. **GpuProvider** (`gpu.rs`) polls NVML. I2C-heavy calls (temp, fan, power) are throttled by a configurable time-based interval (`--gpu-i2c-interval`, default 1000ms, 0 = disabled). Can be fully disabled (`--no-gpu`).
4. **ShmWriter** (`shm.rs`) writes 12-channel ring buffer into POSIX shared memory (`/dev/shm/gmon_shm`). A `collected_mask` bitmask in the header advertises which metric groups are actually being collected.
5. **GUI** (`gui.rs`) attaches via **ShmReader**, polls `read_since(last_head)` each tick, pushes into per-metric `VecDeque<f32>` history buffers. The GUI refresh rate is independent of the daemon sample rate and controllable at runtime via `< >` keys.
6. **Renderer** (`render.rs`) draws via iced `canvas::Program` with 3 cached geometry layers: grid, lines, drag-highlight. When data points exceed pixel width, min/max binning renders one bin per pixel column.

## Module Reference

### `main.rs`
- Parses CLI via `clap::Parser`.
- `--list` → prints sources and exits.
- `--daemon` → calls `daemon::run()`.
- `--reset-daemon` → kills existing daemon by PID from SHM.
- Default (GUI mode): attaches to SHM or auto-spawns daemon subprocess, waits up to 5s, then calls `gui::run()`.
- Passes through all relevant CLI args when spawning daemon (including `--gpu-i2c-interval`).

### `cli.rs`
- **Struct:** `Cli` (clap derive)
- **Key fields:**
  - `interval: u64` — sampling interval in ms (default 1000, flag `-I`)
  - `refresh: u64` — GUI refresh interval in ms (default 250, flag `-R`). Clamped to daemon interval minimum at runtime.
  - `history: String` — buffer size, supports suffixes s/m/h (default "1200", flag `-H`)
  - `net_source: Option<String>` — network interface filter (`-n`)
  - `io_source: Option<String>` — disk device filter (`-i`)
  - `time_mode: TimeMode` — Rel or Abs (`-t`)
  - `daemon: bool` — run headless
  - `reset_daemon: bool` — kill + restart daemon (`-r`)
  - `list: bool` — list sources (`-l`)
  - `no_gpu: bool` — disable GPU monitoring entirely
  - `gpu_i2c_interval: u64` — GPU I2C polling interval in ms (default 1000, 0 = disabled)
- **Enum:** `TimeMode` { Rel, Abs }
- **Method:** `history_samples()` — resolves string like "10m" to sample count based on interval.

### `daemon.rs`
- `run(args: Cli) -> Result<()>`
- Creates `ShmWriter`, `SystemSampler`, optional `GpuProvider`.
- Builds `collected_mask` bitmask from actual runtime state:
  - Always sets `COLLECTED_CPU_MEM | COLLECTED_NET | COLLECTED_IO`.
  - Sets `COLLECTED_GPU` if a GPU provider was detected.
  - Sets `COLLECTED_GPU_DETAIL` if GPU detected and `gpu_i2c_interval > 0`.
- Writes the mask via `writer.set_collected_mask()`.
- Infinite loop: sample → write SHM → sleep(interval).

### `metrics.rs`
- **Struct:** `SystemSampler` — holds open `/proc` file handles, previous-sample state for delta computation, reusable read buffer.
- **Struct:** `Sample` — { cpu_usage, mem_usage, net_rx_rate, net_tx_rate, io_read_rate, io_write_rate } (all f32).
- **Method:** `sample()` — reads all `/proc` files (seek-to-0, no reopen), computes deltas, returns `Sample`.
- **Helpers:**
  - `detect_home_disk()` — reads `/proc/self/mountinfo`, resolves symlinks, matches against `/proc/diskstats`.
  - `get_default_net_source()` → `"all"` (aggregate all interfaces).
  - `get_default_io_source()` → auto-detected disk name or None.
  - `list_system_sources()` — prints available net interfaces and disk devices.
  - `parse_cpu_stat()`, `parse_mem_info()`, `parse_net_dev()`, `parse_disk_io()` — stateless parsers.

### `gpu.rs`
- **Trait:** `GpuProvider: Send` — `sample() -> GpuSample`, `name() -> &str`.
- **Struct:** `GpuSample` — { gpu_usage, gpu_mem_used, decoder_usage, temperature, fan_speed, power_watts } (all f32).
- **Struct:** `NvidiaGpu` (private) — NVML backend.
  - `new(i2c_interval_ms: u64)` — init NVML, get device 0. Stores `i2c_interval` as `Duration`.
  - `sample()` — always reads utilization_rates + memory_info + decoder_utilization. I2C metrics (temp, fan, power) are governed by time-based throttling: reads on the first sample, then only when `last_i2c_time.elapsed() >= i2c_interval`. `Duration::ZERO` disables I2C entirely.
  - Caches last I2C values between poll cycles.
- **Function:** `detect_gpu(i2c_interval_ms: u64) -> Option<Box<dyn GpuProvider>>` — tries NVIDIA, returns None if unavailable.

### `shm.rs`
- **Const:** `SHM_NAME = "gmon_shm"`, `NUM_CHANNELS = 12`.
- **Bitmask constants:**
  - `COLLECTED_CPU_MEM` (bit 0)
  - `COLLECTED_IO` (bit 1)
  - `COLLECTED_NET` (bit 2)
  - `COLLECTED_GPU` (bit 3)
  - `COLLECTED_GPU_DETAIL` (bit 4)
- **Struct:** `ShmSample` — 12 f32 fields matching channel layout.
- **Struct:** `SharedState` (`#[repr(C)]`) — SHM header:
  - `magic: u64` (0x474D4F4E5F303031 = "GMON_001")
  - `version: u32` (currently 5)
  - `pid: u32` (daemon PID for liveness check)
  - `interval_ms: u64`
  - `capacity: usize`
  - `write_generation: AtomicU64` (seqlock-style, bumped before and after write)
  - `head_index: AtomicUsize` (monotonic sample counter, wraps via modulo)
  - `collected_mask: AtomicUsize` (bitmask of COLLECTED_* flags)
  - Followed by `NUM_CHANNELS * capacity` f32 values in memory.
- **Ring buffer layout:** 12 contiguous arrays of `[f32; capacity]` after header. Channel order: CPU, MEM, NET_RX, NET_TX, IO_READ, IO_WRITE, GPU_USAGE, GPU_MEM, GPU_DECODER, GPU_TEMP, GPU_FAN, GPU_POWER.
- **ShmWriter:**
  - `new(interval_ms, capacity)` — creates or reclaims stale SHM segment.
  - `write(&ShmSample)` — seqlock pattern: bump generation, write all 12 channels at `head % capacity`, advance head, bump generation.
  - `set_collected_mask(usize)` — stores the bitmask of collected metrics.
  - Stale detection: checks magic, version, PID liveness via `/proc/{pid}`.
- **ShmReader:**
  - `attach()` — opens existing SHM, validates magic + version.
  - `is_alive()` — checks `/proc/{pid}` existence.
  - `get_interval()`, `get_capacity()`, `get_pid()`, `get_collected_mask()`.
  - `read_recent(limit)` → `(head, Vec<ShmSample>)` — reads last N samples.
  - `read_since(last_head)` → `(head, Vec<ShmSample>)` — reads samples since last known head.
  - **Note:** No seqlock validation on read side (generation not checked). Potential for torn reads under contention, but acceptable for monitoring display.

### `gui.rs`
- **Iced Application:** `GmonApp` implements `iced::Application`.
- **State:**
  - `shm_reader: ShmReader`, `last_shm_head: usize` — SHM polling state.
  - 12 `VecDeque<f32>` history buffers (one per metric).
  - `current_rates: [f32; 4]` — latest net_rx, net_tx, io_read, io_write.
  - `current_gpu: [f32; 6]` — latest GPU values.
  - Scaling: `net_scale`, `io_scale`, `gpu_mem_scale`, `gpu_power_scale` (auto-scaling y-axes).
  - `visible_groups: [bool; 5]` — toggle groups: 0=CPU/Mem, 1=IO, 2=Net, 3=GPU, 4=GPU Detail.
  - `collected_mask: usize` — bitmask from daemon; controls which groups can be toggled.
  - View: `visible_len`, `scroll_offset`, `is_grid_view`, `is_fullscreen`, `animations_enabled`, `show_info`.
  - Refresh: `refresh_interval` (GUI draw rate, adjustable at runtime), `daemon_interval` (sampling rate from daemon).
  - Mouse/zoom: shift-drag zoom, scroll-wheel zoom with anchor, click-to-zoom.
  - 3 render caches: `grid_cache`, `line_cache`, `drag_cache`.
- **Messages:** `Tick` (timer), `EventOccurred(Event)` (keyboard/mouse/window).
- **Subscription:** timer at `refresh_interval` ms + raw event listener. The refresh interval is independent of the daemon's sample interval, allowing the GUI to poll less frequently to save CPU.
- **new():**
  - Syncs interval with daemon.
  - History len = daemon capacity.
  - Pre-fills VecDeques with zeros, then loads `read_recent()` initial samples.
  - Reads `collected_mask` from SHM — initialises `visible_groups` based on which metrics are actually collected.
  - Builds info overlay text (shortcuts + monitoring config: interval, refresh, history, sources, GPU status, GPU I2C interval).
- **update(Tick):**
  - Reads new samples via `read_since()`.
  - Pushes into history buffers.
  - When paused, advances scroll_offset to freeze view.
  - Runs adaptive scaling on net/io/gpu_mem/gpu_power.
  - Clears caches if animating.
- **update(Events):**
  - Window resize/focus → clear caches.
  - Keyboard shortcuts (see CLI help text for full list).
  - `< >` keys: halve/double `refresh_interval` (min = daemon_interval, max = 16000ms), with immediate redraw.
  - Number keys 1–5: toggle metric groups, guarded by `collected_mask` bits.
  - Shift modifier tracking for drag-zoom mode.
  - Mouse drag (shift+click) → region select → zoom.
  - Mouse wheel (shift+wheel) → anchored zoom at cursor.
  - Plain left-click → zoom in 2x centered on cursor.
- **view():**
  - Creates `GraphProgram` struct with all state references, passes to `Canvas` widget.
- **Helper methods:**
  - `push_hist()` — append to VecDeque with max capacity.
  - `get_visible_max()` — max value in visible window (respects scroll_offset).
  - `update_scale()` / `update_power_scale()` — adaptive axis scaling with hysteresis (scale up at 110%, scale down at 70%, minimum floors).

### `render.rs`
- **Constants:** PADDING=20, BOTTOM_LEGEND_HEIGHT=140, AXIS_PAD=8. Color palette (12 named colors).
- **Struct:** `GraphProgram<'a>` — borrows all GUI state needed for rendering.
- **Implements:** `canvas::Program<Message>` with `draw()`.
- **Layout computation (inside draw):**
  - **Grid view:** auto-layout visible groups into cols×rows grid (1–3 cols). Each panel has independent left/right axes.
  - **Single overlay view:** one graph area with left % axis, stacked right axes for net/io/gpu_mem/gpu_power with independent scales and colors.
- **3 geometry layers (all cached via iced Cache):**
  1. **grid_geom** — background, grid lines, axis labels, time labels. Stores graph_x_bounds for mouse coordinate mapping.
  2. **line_geom** — data lines and filled areas. Uses `get_slice()` — simple extraction of visible raw samples from the VecDeque. Two rendering paths:
     - `h.len() <= pixel_w`: 1:1 sample-to-point mapping.
     - `h.len() > pixel_w`: min/max binning (one bin per pixel) for efficient display of large datasets. Each bin finds the min and max value, drawing a vertical line segment between them — this preserves peaks and valleys without jitter.
     - Each series: stroke line + semi-transparent fill underneath.
     - Legend drawn at bottom with color swatches + current values.
     - Status bar: zoom level, scroll offset, "PAUSED" indicator, "Draw: Nms" indicator (shown when refresh_interval > daemon interval).
     - Info overlay (when H pressed): keyboard shortcuts + monitoring config.
  3. **drag_geom** — translucent blue rectangle for shift-drag zoom selection.
- **Formatting helpers:** `format_throughput()`, `format_short_unit()`, `format_time_label()` (dispatches to relative or absolute), `format_duration_simple()`.

### `bin/gpu_bench.rs`
- Standalone benchmark binary for NVML call latencies.
- Micro-benchmarks individual calls (1000 iterations each).
- Tests non-linear load behavior at different polling intervals.

## Shared Memory Protocol

### Layout
```
Offset 0:   SharedState header (repr(C))
  +0    magic: u64          = 0x474D4F4E5F303031
  +8    version: u32        = 5
  +12   pid: u32
  +16   interval_ms: u64
  +24   capacity: usize
  +32   write_generation: AtomicU64  (seqlock counter)
  +40   head_index: AtomicUsize     (monotonic write counter)
  +48   collected_mask: AtomicUsize  (bitmask of COLLECTED_* flags)

After header: 12 × capacity × sizeof(f32) bytes
  Channel 0:  [f32; capacity]  = CPU usage %
  Channel 1:  [f32; capacity]  = Memory usage %
  Channel 2:  [f32; capacity]  = Net RX bytes/sec
  Channel 3:  [f32; capacity]  = Net TX bytes/sec
  Channel 4:  [f32; capacity]  = IO read bytes/sec
  Channel 5:  [f32; capacity]  = IO write bytes/sec
  Channel 6:  [f32; capacity]  = GPU usage %
  Channel 7:  [f32; capacity]  = GPU mem used (bytes)
  Channel 8:  [f32; capacity]  = GPU decoder %
  Channel 9:  [f32; capacity]  = GPU temperature °C
  Channel 10: [f32; capacity]  = GPU fan speed %
  Channel 11: [f32; capacity]  = GPU power watts
```

### Collected Mask
The `collected_mask` field is a bitmask that advertises which metric groups the daemon is actually collecting. The GUI reads this on startup to initialise visibility toggles and prevent enabling groups with no data.

| Bit | Constant | Meaning |
|-----|----------|---------|
| 0 | `COLLECTED_CPU_MEM` | CPU & memory (always set) |
| 1 | `COLLECTED_IO` | Disk I/O (always set) |
| 2 | `COLLECTED_NET` | Network (always set) |
| 3 | `COLLECTED_GPU` | GPU usage/memory/decoder (set if GPU detected) |
| 4 | `COLLECTED_GPU_DETAIL` | GPU temp/fan/power via I2C (set if GPU + I2C enabled) |

### Synchronization
- Writer: `generation++; write_all_channels; head++; generation++;` (SeqCst/Release)
- Reader: `head = load(Acquire); read channels at (head-N..head) % capacity`
- **Weakness:** Reader does not validate generation — torn reads possible but tolerated for display.

### Liveness
- Writer stores `pid` in header.
- Reader/spawner checks `/proc/{pid}` to detect dead daemons.
- Stale SHM: if magic/version mismatch or PID dead, segment is deleted and recreated.

## Key Algorithms

### Adaptive Y-Axis Scaling (gui.rs)
- Tracks `net_scale`, `io_scale`, `gpu_mem_scale`, `gpu_power_scale`.
- On each tick: compute max visible value across relevant series.
- Scale up: if `max * 1.1 > current_scale`, jump to `max * 1.1` (floor: 1024 for net/io/gpu_mem, 10 for power).
- Scale down: if `max * 1.1 < current_scale * 0.7`, drop to `max * 1.1`.
- Result: smooth axis that expands quickly and shrinks lazily.

### GPU I2C Throttling (gpu.rs)
- Temp, fan, power are I2C-bus reads (~1–3ms each per bench data).
- Controlled by `--gpu-i2c-interval` (default 1000ms). Stored as `Duration` in `NvidiaGpu`.
- First sample always reads I2C. Subsequent reads only occur when `last_i2c_time.elapsed() >= i2c_interval`.
- `Duration::ZERO` (interval=0) disables I2C entirely — temp/fan/power stay at 0.
- Between I2C reads, cached values from the last read are used.

### Min/Max Pixel Binning (render.rs)
- When data points exceed pixel width, the renderer uses min/max binning: one bin per pixel column.
- Each bin computes the minimum and maximum sample values, drawing a vertical line segment between them.
- This preserves all peaks and valleys without the jitter artifacts that averaging would introduce in a live-scrolling window.
- When data points fit within pixel width, a direct 1:1 sample-to-point mapping is used instead.

### Zoom System (gui.rs)
- **Shift+Drag:** select pixel region → map to fraction of visible_len → set new visible_len and scroll_offset. Drift correction accounts for ticks elapsed during drag.
- **Shift+Wheel:** anchored zoom at cursor position. Maintains `zoom_anchor_idx` to prevent drift across multiple scroll events.
- **Plain click:** 2× zoom centered on cursor.
- **Z key:** toggles between fit-all-populated and 1:2 sample-to-pixel detail view.
- **+/−:** 2× zoom in/out.
- **Arrow/J/K:** scroll 10% of visible_len per press.

### Scroll Offset Semantics
- `scroll_offset` = number of raw samples from the most-recent end to skip.
- `scroll_offset = 0` means viewing the latest data (live tail).
- When paused (`animations_enabled = false`), new samples push offset forward to freeze the viewport.

### GUI Refresh Rate (gui.rs)
- `refresh_interval` controls how often the GUI redraws (independent of daemon sample rate).
- Default is 250ms (from `-R` flag), clamped to at least the daemon interval.
- `< >` keys halve/double the refresh interval at runtime (min = daemon interval, max = 16000ms).
- When `refresh_interval > daemon_interval`, a "Draw: Nms" indicator appears in the status bar.
- Each key press triggers an immediate cache clear for instant visual feedback.

### Render Cache Strategy (CPU Saving)

iced's canvas provides a `Cache` type that stores rasterised geometry and replays it without re-executing the draw closure until `Cache::clear()` is called. The application uses **three separate caches**:

1. **`grid_cache`** — holds the static frame: background fill, grid lines, axis labels, time labels. This geometry only changes on resize/focus, view mode toggle, pause toggle, info overlay toggle, zoom/scroll changes, or scale changes (which happen rarely due to the damping logic).

2. **`line_cache`** — holds the dynamic data: the polyline strokes for all metric series, current-value legend, status bar (zoom, offset, draw rate), and info overlay. This changes every tick when animations are enabled.

3. **`drag_cache`** — holds the shift-drag zoom selection rectangle. Only redrawn during active drag operations.

**When animations are paused**, neither cache is cleared on tick, so the renderer does zero work per frame — it simply replays the cached geometry. This makes the application nearly idle when paused.

**When the window loses focus**, `is_visible` prevents cache clears, so off-screen ticks are essentially free (metrics are still collected into history, but no rendering occurs).

### Dynamic Axis Layout

Rather than using fixed pixel constants for axis margins, the renderer computes label widths at draw time:

- `estimate_text_width(text, font_size)` — approximates rendered width as `len * font_size * 0.6` (average character width ratio for sans-serif at small sizes).
- `axis_label_max_width(max_val, font_size)` — generates all 5 tick labels for a given scale and returns the widest.
- The left axis width, right axis width (with stacked net + IO + GPU columns in single view), and grid column gap are all derived from these estimates.
- Left-side labels are right-aligned against the graph edge; right-side labels are left-aligned from the graph edge.

This ensures labels remain fully visible as scales change (e.g. transitioning from KB/s to MB/s range), without permanently reserving space for the worst case.

### Debug Logging

When run with `RUST_LOG=debug`, the renderer logs the computed layout widths each frame, which is useful for tuning the `0.6` character width ratio or diagnosing clipping issues.

## File Quick-Reference

| File | Role |
|------|------|
| src/main.rs | Entry point, mode dispatch, daemon auto-spawn |
| src/cli.rs | CLI argument definitions + history parser |
| src/daemon.rs | Headless sampling loop, collected_mask setup |
| src/metrics.rs | /proc readers for CPU, mem, net, disk |
| src/gpu.rs | GPU monitoring trait + NVIDIA NVML backend (time-based I2C throttling) |
| src/shm.rs | Shared memory ring buffer protocol (version 5, collected_mask) |
| src/gui.rs | Iced Application: state, input handling, subscriptions, refresh rate control |
| src/render.rs | Canvas rendering: grid, lines, legend, overlays, min/max pixel binning |
| src/bin/gpu_bench.rs | NVML latency benchmark tool |

## Known Design Notes / Trade-offs

1. **No seqlock read validation** — Reader doesn't check write_generation parity. A write concurrent with a read could produce one sample with mixed old/new channel values. Acceptable for a monitoring UI.
2. **Single GPU device** — Only device index 0 is monitored. Multi-GPU support would need protocol extension.
3. **Iced 0.12** — Uses the older `Application` trait (not the 0.13+ module pattern). `Command<Message>` return type.
4. **f32 everywhere** — All metrics use f32. Sufficient for display but net/io byte counters could overflow f32 precision at very high rates (> 16M values lose precision).
5. **Fixed 12 channels** — Adding a new metric requires changes to: ShmSample, SharedState channel count, ShmWriter::write, ShmReader::read_sample_at, daemon loop, gui history buffers, render draw code. Version bump needed.
6. **No SHM cleanup on GUI exit** — SHM persists as long as daemon is alive. Daemon runs until killed.
7. **Hardcoded layout constants** — PADDING, BOTTOM_LEGEND_HEIGHT etc. in render.rs.

## License

See repository for license details.
