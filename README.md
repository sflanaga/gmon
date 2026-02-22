# gmon

A lightweight, real-time system monitor built in Rust using the [iced](https://iced.rs) GUI framework. It visualises CPU, memory, network, and disk I/O metrics sourced entirely from Linux `/proc` files, with no external dependencies on tools like `sysstat` or `lm-sensors`.

>Note: AI vibe-coded... mostly.

## Features

- **Four metric channels** — CPU utilisation (%), memory utilisation (%), network throughput (bytes/s), and disk I/O throughput (bytes/s).
- **Two view modes** — single stacked graph (all metrics overlaid) or a 2×2 quad/grid layout with dedicated panels. Toggle with `S`.
- **Adaptive axis scaling** — network and I/O Y-axes automatically scale up when traffic spikes and decay back down when it subsides, keeping the graph readable at any throughput level.
- **Dynamic axis margins** — label widths are estimated per-frame from the actual scale values, so the graph area grows or shrinks to keep axis labels fully visible without wasting space.
- **Zoomable history** — `+`/`-` doubles or halves the visible time window. `Left`/`J` and `Right`/`K` scroll through the history buffer.
- **Flexible history specification** — the `-H` flag accepts a plain sample count (`1200`) or a duration with units: `30s`, `10m`, `1h`. Duration is converted to the required sample count using the configured interval.
- **Time axis modes** — the `-t` flag toggles between relative time offsets (`-5.0s`, `-2m`) and absolute wall-clock time (`14:30.50`, `09:30`).
- **Auto-detected disk source** — when no `-i` flag is given, the application reads `/proc/self/mountinfo` to find the block device backing `/home` (falling back to `/`), resolves device-mapper symlinks, and matches against `/proc/diskstats`.
- **In-app info overlay** — press `H` or `F1` to see keyboard shortcuts and the active monitoring configuration (interval, history depth, net/IO sources).
- **Time Mode** — press `T` to toggle between relative time (e.g. `-30s`) and absolute wall-clock time (e.g. `14:05:30`).
- **Pause / resume** — press `A` to freeze the display while data continues to be sampled in the background.
- **Zoom / Scroll** —
  - `+`/`-` zoom in/out (halve/double visible time window).
  - `Shift+Drag` selects a specific region to zoom into.
  - `Z` toggles between "fit populated history" and "1:2 pixel-perfect zoom".
  - `Shift+Wheel` zooms at the cursor for fine control.
  - `Left`/`J` and `Right`/`K` scroll through the history buffer.
- **Fullscreen** — press `F` to toggle fullscreen mode.
- **Source listing** — `--list` / `-l` prints available network interfaces and disk devices with cumulative I/O counts, to help choose `-n` and `-i` values.
- **Background Persistence** — Metrics are collected by a lightweight background daemon. Closing the GUI does not stop data collection; history is kept in shared memory and is available when you reopen the app.

## Daemon & GUI lifecycle

- The GUI always talks to a background daemon via shared memory in `/dev/shm` (Linux).
- **Headless mode:** `--daemon` starts the collector only (no window). Stop it with `Ctrl+C` or kill the process.
- **Default GUI mode:** If no daemon is running, the GUI automatically spawns one with your requested interval/history and then connects to it. The daemon keeps running after you close the window, so reopening the GUI shows continuous history.
- **Changing settings:** Use `--reset-daemon` (or `-r`) to kill any existing daemon and start a new one with your current flags. Otherwise the GUI will sync to the daemon’s existing interval/history and warn about mismatches.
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
| `-H`, `--history`  | History buffer size — sample count or duration (`30s`, `10m`, `1h`) | `1200` |
| `-n`, `--net-source` | Network interface to monitor (omit for all) | all |
| `-i`, `--io-source`  | Disk device name from `/proc/diskstats` (omit for auto-detect) | auto |
| `-t`, `--time-mode`  | Time axis mode: `rel` (relative) or `abs` (absolute) | `rel` |
| `--daemon`         | Run as a background collector daemon only (no GUI) | — |
| `-r`, `--reset-daemon` | Kill any existing daemon and start a new one with provided args | — |
| `-l`, `--list`       | List available network and disk sources, then exit | — |

### Examples

```bash
# Default: 1s interval, 1200 samples, auto-detect disk
./target/release/gmon

# Monitor for 1 hour of history at 500ms resolution
./target/release/gmon -I 500 -H 1h

# Monitor a specific NVMe partition and network interface
./target/release/gmon -i nvme0n1p2 -n enp34s0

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
| `Shift` + Drag | Select region to zoom into |
| `Shift` + Wheel | Zoom at cursor (fine control) |
| `Left` / `J` | Scroll history backward |
| `Right` / `K` | Scroll history forward |

---

## Architecture & Design Notes

The codebase is split into five modules with clear separation of concerns, following a Daemon/Viewer architecture.

### `main.rs` — Entry Point

A thin dispatcher. It parses CLI arguments and decides whether to:
1.  Run as a **Daemon** (if `--daemon` is passed).
2.  Run as a **GUI** (default). It attempts to attach to an existing daemon via shared memory. If none is found (or the daemon is dead), it automatically spawns a background daemon instance before launching the window.

### `shm.rs` — Shared Memory IPC

Defines the memory layout used for communication between the Daemon and GUI.
-   **Lock-free Ring Buffers**: Uses `AtomicUsize` head indices and generation counters to allow the daemon to write and the GUI to read concurrently without mutexes.
-   **Persistence**: Data is stored in `/dev/shm` (on Linux), ensuring it survives GUI restarts.
-   **`ShmWriter`**: Used by the daemon to write samples.
-   **`ShmReader`**: Used by the GUI to read history.

### `daemon.rs` — Collector Service

The background process that gathers data.
-   Runs the `SystemSampler` loop.
-   Writes samples to Shared Memory.
-   Designed to be lightweight and robust.

### `gui.rs` — Application State & Event Loop

Implements iced's `Application` trait on `GmonApp`.
-   **`new()`** — Attaches to Shared Memory and performs an initial bulk read of history.
-   **`update()`** — Polls for new samples from Shared Memory on every tick, updating the local display history.
-   **Adaptive scaling** and **Render caches** logic remains here (see below).

### `metrics.rs` — Data Collection (Reusable API)

This module is designed to be reusable outside of the GUI application.

- **`SystemSampler`** — the primary public type. On construction it opens persistent file handles to `/proc/stat`, `/proc/meminfo`, `/proc/net/dev`, and `/proc/diskstats`. Each call to `sample()` seeks back to the start of each file, re-reads it, and computes deltas against the previous reading.
  - *Why persistent file handles?* Avoids the overhead of `open()`/`close()` syscalls every tick. The `/proc` files are virtual and always reflect current state when read from offset 0.
  - *Why `seek(0)` + `read_to_string`?* This is the canonical low-overhead pattern for `/proc` pseudo-files. There is no file change notification; polling is required.
- **`detect_home_disk()`** — auto-detection logic for the disk I/O source. It reads `/proc/self/mountinfo` (not `/proc/mounts`, which lacks device major:minor info). The mount source path (e.g. `/dev/mapper/root`) is resolved via `fs::canonicalize` to handle device-mapper and LVM symlinks, yielding the real block device name (e.g. `dm-0`). This is then verified against `/proc/diskstats` before being used.
- **`list_system_sources()`** — reads `/proc/net/dev` and `/proc/diskstats` to print available monitoring targets with cumulative I/O stats, helping users pick `-n` and `-i` values.
- **Parsing helpers** — `parse_cpu_stat`, `parse_mem_info`, `parse_net_dev`, `parse_disk_io` each parse a single `/proc` file's content from a string buffer. They are pure functions (no I/O), making them straightforward to unit-test.
- **`Sample`** — a plain data struct holding one point-in-time snapshot of all metrics. It is `Copy`, `Clone`, and `Default`.

### `render.rs` — Canvas Rendering

Implements iced's `canvas::Program` trait on `GraphProgram`, which is a borrowed-reference view of the application state (no owned data, no allocations beyond the frame).

#### Render Cache Strategy (CPU Saving)

This is the most performance-critical design decision. iced's canvas provides a `Cache` type that stores rasterised geometry and replays it without re-executing the draw closure until `Cache::clear()` is called. The application uses **two separate caches**:

1. **`grid_cache`** — holds the static frame: background fill, grid lines, axis labels, time labels, legend swatches, the PAUSED indicator, and the info overlay. This geometry only changes on:
   - Resize / focus events
   - View mode toggle (S)
   - Pause toggle (A)
   - Info overlay toggle (I/?)
   - Zoom / scroll changes
   - Scale changes (which happen rarely due to the damping logic)

2. **`line_cache`** — holds the dynamic data: the polyline strokes for all metric series, plus the current-value readouts in the legend. This changes every tick when animations are enabled.

**When animations are paused**, neither cache is cleared on tick, so the renderer does zero work per frame — it simply replays the cached geometry. This makes the application nearly idle when paused.

**When the window loses focus**, `is_visible` prevents cache clears, so off-screen ticks are essentially free (metrics are still collected into history, but no rendering occurs).

The split into two caches means that when only data changes (the common case), the grid geometry is replayed from cache while only the line geometry is redrawn. Grid redraws are triggered explicitly only when layout-affecting state changes.

#### Dynamic Axis Layout

Rather than using fixed pixel constants for axis margins, the renderer computes label widths at draw time:

- `estimate_text_width(text, font_size)` — approximates rendered width as `len * font_size * 0.6` (average character width ratio for sans-serif at small sizes).
- `axis_label_max_width(max_val, font_size)` — generates all 5 tick labels for a given scale and returns the widest.
- The left axis width, right axis width (with stacked net + IO columns in single view), and grid column gap are all derived from these estimates.
- Left-side labels are right-aligned against the graph edge; right-side labels are left-aligned from the graph edge.

This ensures labels remain fully visible as scales change (e.g. transitioning from KB/s to MB/s range), without permanently reserving space for the worst case.

#### Debug Logging

When run with `RUST_LOG=debug`, the renderer logs the computed layout widths each frame, which is useful for tuning the `0.6` character width ratio or diagnosing clipping issues.

---

## Dependencies

| Crate | Purpose |
|-------|---------|
| `iced` 0.12 | GUI framework with canvas widget |
| `clap` 4.4 | Command-line argument parsing (derive) |
| `env_logger` 0.10 | Optional debug logging (activated via `RUST_LOG`) |
| `chrono` 0.4 | Time formatting for absolute axis labels |
| `shared_memory` 0.12 | Cross-platform shared memory support |

## Requirements

- Linux (relies on `/proc` filesystem)
- Rust 2021 edition
- A display server (X11 or Wayland) for the GUI

## License

See repository for license details.
