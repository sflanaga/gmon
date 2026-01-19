# AI Implementation Prompt: Rust System Monitor (Iced & Sysinfo)

**Objective:**
Develop a cross-platform system monitor in Rust using the `iced` GUI library (Canvas-based rendering) and the `sysinfo` crate. The application must display real-time CPU, Memory, Network, and Disk IO usage with high-performance rendering.

**Technical Constraints:**
1. **Rendering:** Use `iced::widget::canvas`. All line graphs MUST use **round line joins** (`canvas::LineJoin::Round`) and **round line caps** (`canvas::LineCap::Round`) for smooth anti-aliasing.
2. **Data Handling:** Implement a `VecDeque` history buffer (e.g., 1200 ticks). Maintain a "visible window" variable (default 60 ticks) to allow for zooming and scrolling through the history.
3. **OS Integration:** Fetch CPU and RAM via `sysinfo`. Fetch Network and Disk IO via `/proc/diskstats` (or equivalent) to ensure granular byte-level throughput.

**UI & View Requirements:**

### 1. Single Unified View (Default)
- Overlay all metrics (CPU, RAM, Net Down/Up, Disk R/W) on one large graph.
- **Triple-Axis Logic:**
    - **Left Y-Axis:** 0-100% scale for CPU (Red) and Memory (Green).
    - **Right Y-Axis 1:** Throughput scale for Network (Cyan/Blue).
    - **Right Y-Axis 2:** Independent throughput scale for Disk IO (Lime/Orange).
- **Axis Headers:** Place "Net" and "Disk" labels clearly above the right-side scales, ensuring they do not overlap with the top numerical unit labels.

### 2. 4-Grid View (Toggleable)
- Divide the screen into four quadrants: CPU, RAM, Network, and Disk.
- **Padding:** Implement significant horizontal padding (`COLUMN_GAP`) between the left and right columns to prevent labels from overlapping.
- Each grid must have its own title and relevant scale (Percentage or Bytes).

### 3. Bottom Legend
- Display a two-row text legend at the bottom of the window.
- **Row 1:** CPU%, Mem%, and Net Down throughput.
- **Row 2:** Net Up, Disk Read, and Disk Write throughput.
- **Formatting:** Units must scale dynamically (B/s, KB/s, MB/s).

**Interactivity & Keybindings:**
- **Zoom:** `=` key to Zoom In (narrow visible window), `-` key to Zoom Out (widen visible window).
- **Navigation:** `ArrowLeft` / `ArrowRight` to scroll through the history buffer.
- **View Toggles:** `S` to toggle between Single and 4-Grid view; `F` to toggle Fullscreen mode.
- **Quit:** `Q` to exit.

**Formatting & Style:**
- **Theme:** Dark background (`Color::from_rgb8(15, 15, 20)`).
- **Grid:** Subtle horizontal grid lines for scale reference.
- **X-Axis:** Timestamps (e.g., "-10s", "-20s") that update relative to the refresh interval.
- **Performance:** Use a `canvas::Cache` to ensure high frame rates during window resizing and data updates.


