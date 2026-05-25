use std::sync::atomic::{AtomicUsize, AtomicU64, Ordering};

use shared_memory::{ShmemConf, ShmemError};

pub const SHM_NAME: &str = "gmon_shm";
pub const NUM_CHANNELS: usize = 12;

// Collected-metric bitmask constants (one bit per visibility group)
pub const COLLECTED_CPU_MEM: usize = 1 << 0;
pub const COLLECTED_IO: usize = 1 << 1;
pub const COLLECTED_NET: usize = 1 << 2;
pub const COLLECTED_GPU: usize = 1 << 3;
pub const COLLECTED_GPU_DETAIL: usize = 1 << 4;

/// A single sample stored in shared memory.
/// Channel layout: 0=CPU, 1=MEM, 2=NET_RX, 3=NET_TX, 4=IO_READ, 5=IO_WRITE,
///                 6=GPU_USAGE, 7=GPU_MEM, 8=GPU_DECODER, 9=GPU_TEMP, 10=GPU_FAN, 11=GPU_POWER
#[derive(Debug, Clone, Copy, Default)]
pub struct ShmSample {
    pub cpu: f32,
    pub mem: f32,
    pub net_rx: f32,
    pub net_tx: f32,
    pub io_read: f32,
    pub io_write: f32,
    pub gpu_usage: f32,
    pub gpu_mem: f32,
    pub gpu_decoder: f32,
    pub gpu_temp: f32,
    pub gpu_fan: f32,
    pub gpu_power: f32,
}

#[repr(C)]
pub struct SharedState {
    pub magic: u64,
    pub version: u32,
    pub pid: u32,
    pub interval_ms: u64,
    pub capacity: usize,
    pub write_generation: AtomicU64,
    pub head_index: AtomicUsize, // Monotonic counter of samples written
    pub collected_mask: AtomicUsize, // bitmask of COLLECTED_* flags
    
    // Data follows immediately after this struct in memory
    // Layout: NUM_CHANNELS arrays of [f32; capacity]
}

impl SharedState {
    pub const MAGIC: u64 = 0x474D4F4E5F303031; // "GMON_001"
    pub const VERSION: u32 = 5; // Bumped for collected_mask

    pub fn header_size() -> usize {
        std::mem::size_of::<Self>()
    }

    pub fn total_size(capacity: usize) -> usize {
        Self::header_size() + (capacity * std::mem::size_of::<f32>() * NUM_CHANNELS)
    }

    pub fn init(&mut self, pid: u32, interval_ms: u64, capacity: usize) {
        self.magic = Self::MAGIC;
        self.version = Self::VERSION;
        self.pid = pid;
        self.interval_ms = interval_ms;
        self.capacity = capacity;
        self.write_generation.store(0, Ordering::SeqCst);
        self.head_index.store(0, Ordering::SeqCst);
        self.collected_mask.store(0, Ordering::SeqCst);
    }

    unsafe fn get_buffer_mut<'a>(&mut self, channel: usize) -> &'a mut [f32] {
        unsafe {
            let ptr = (self as *mut SharedState as *mut u8).add(Self::header_size());
            let offset = channel * self.capacity * std::mem::size_of::<f32>();
            let buffer_ptr = ptr.add(offset) as *mut f32;
            std::slice::from_raw_parts_mut(buffer_ptr, self.capacity)
        }
    }

    unsafe fn get_buffer_ref<'a>(&self, channel: usize) -> &'a [f32] {
        unsafe {
            let ptr = (self as *const SharedState as *const u8).add(Self::header_size());
            let offset = channel * self.capacity * std::mem::size_of::<f32>();
            let buffer_ptr = ptr.add(offset) as *const f32;
            std::slice::from_raw_parts(buffer_ptr, self.capacity)
        }
    }
}

pub struct ShmWriter {
    #[allow(dead_code)]
    pub shm: shared_memory::Shmem,
    pub state: *mut SharedState,
}

impl ShmWriter {
    pub fn set_collected_mask(&mut self, mask: usize) {
        unsafe {
            (*self.state).collected_mask.store(mask, Ordering::SeqCst);
        }
    }

    pub fn new(interval_ms: u64, capacity: usize) -> Result<Self, Box<dyn std::error::Error>> {
        let os_id = SHM_NAME;
        let size = SharedState::total_size(capacity);

        match ShmemConf::new().size(size).os_id(os_id).create() {
            Ok(shm) => {
                let state = shm.as_ptr() as *mut SharedState;
                unsafe { (*state).init(std::process::id(), interval_ms, capacity); }
                Ok(Self { shm, state })
            }
            Err(ShmemError::LinkExists) | Err(ShmemError::MappingIdExists) => {
                let is_stale = (|| -> Result<bool, Box<dyn std::error::Error>> {
                    #[cfg(target_os = "linux")]
                    {
                        let path = format!("/dev/shm/{}", os_id);
                        if let Ok(meta) = std::fs::metadata(&path)
                            && meta.len() < SharedState::header_size() as u64
                        {
                            return Ok(true);
                        }
                    }

                    let shm = ShmemConf::new().os_id(os_id).open()?;
                    let state = shm.as_ptr() as *const SharedState;
                    
                    if unsafe { (*state).magic } != SharedState::MAGIC {
                        return Ok(true);
                    }
                    if unsafe { (*state).version } != SharedState::VERSION {
                        return Ok(true);
                    }
                    
                    let pid = unsafe { (*state).pid };
                    if !std::path::Path::new(&format!("/proc/{}", pid)).exists() {
                        return Ok(true);
                    }
                    
                    Ok(false)
                })().unwrap_or(true);

                if !is_stale {
                    return Err("Daemon already running".into());
                }
                
                #[cfg(target_os = "linux")]
                {
                    let _ = std::fs::remove_file(format!("/dev/shm/{}", os_id));
                }
                
                let shm = ShmemConf::new().size(size).os_id(os_id).create()?;
                let state = shm.as_ptr() as *mut SharedState;
                unsafe { (*state).init(std::process::id(), interval_ms, capacity); }
                Ok(Self { shm, state })
            }
            Err(e) => Err(e.into()),
        }
    }

    pub fn write(&mut self, sample: &ShmSample) {
        unsafe {
            let state = &mut *self.state;
            let cap = state.capacity;
            
            state.write_generation.fetch_add(1, Ordering::SeqCst);
            
            let head = state.head_index.load(Ordering::Relaxed);
            let idx = head % cap;
            
            state.get_buffer_mut(0)[idx] = sample.cpu;
            state.get_buffer_mut(1)[idx] = sample.mem;
            state.get_buffer_mut(2)[idx] = sample.net_rx;
            state.get_buffer_mut(3)[idx] = sample.net_tx;
            state.get_buffer_mut(4)[idx] = sample.io_read;
            state.get_buffer_mut(5)[idx] = sample.io_write;
            state.get_buffer_mut(6)[idx] = sample.gpu_usage;
            state.get_buffer_mut(7)[idx] = sample.gpu_mem;
            state.get_buffer_mut(8)[idx] = sample.gpu_decoder;
            state.get_buffer_mut(9)[idx] = sample.gpu_temp;
            state.get_buffer_mut(10)[idx] = sample.gpu_fan;
            state.get_buffer_mut(11)[idx] = sample.gpu_power;
            
            state.head_index.store(head.wrapping_add(1), Ordering::Release);
            state.write_generation.fetch_add(1, Ordering::SeqCst);
        }
    }
}

pub struct ShmReader {
    #[allow(dead_code)]
    pub shm: shared_memory::Shmem,
    pub state: *const SharedState,
}

impl ShmReader {
    pub fn attach() -> Result<Self, Box<dyn std::error::Error>> {
        let shm = ShmemConf::new()
            .os_id(SHM_NAME)
            .open()?;
            
        let state = shm.as_ptr() as *const SharedState;
        
        unsafe {
            if (*state).magic != SharedState::MAGIC {
                return Err("Invalid SHM magic or version mismatch".into());
            }
            if (*state).version != SharedState::VERSION {
                 return Err(format!("SHM version mismatch (expected {}, got {})", SharedState::VERSION, (*state).version).into());
            }
        }

        Ok(Self { shm, state })
    }

    pub fn is_alive(&self) -> bool {
        unsafe {
            let pid = (*self.state).pid;
            std::path::Path::new(&format!("/proc/{}", pid)).exists()
        }
    }

    pub fn get_interval(&self) -> u64 {
        unsafe { (*self.state).interval_ms }
    }

    pub fn get_pid(&self) -> u32 {
        unsafe { (*self.state).pid }
    }
    
    pub fn get_capacity(&self) -> usize {
        unsafe { (*self.state).capacity }
    }

    pub fn get_collected_mask(&self) -> usize {
        unsafe { (*self.state).collected_mask.load(Ordering::SeqCst) }
    }

    pub fn get_os_path(&self) -> String {
        let id = self.shm.get_os_id();
        if id.starts_with('/') {
            id.to_string()
        } else {
            format!("/dev/shm/{}", id)
        }
    }

    fn read_sample_at(&self, state: &SharedState, idx: usize) -> ShmSample {
        unsafe {
            ShmSample {
                cpu: state.get_buffer_ref(0)[idx],
                mem: state.get_buffer_ref(1)[idx],
                net_rx: state.get_buffer_ref(2)[idx],
                net_tx: state.get_buffer_ref(3)[idx],
                io_read: state.get_buffer_ref(4)[idx],
                io_write: state.get_buffer_ref(5)[idx],
                gpu_usage: state.get_buffer_ref(6)[idx],
                gpu_mem: state.get_buffer_ref(7)[idx],
                gpu_decoder: state.get_buffer_ref(8)[idx],
                gpu_temp: state.get_buffer_ref(9)[idx],
                gpu_fan: state.get_buffer_ref(10)[idx],
                gpu_power: state.get_buffer_ref(11)[idx],
            }
        }
    }

    /// Read up to `limit` recent history samples.
    pub fn read_recent(&self, limit: usize) -> (usize, Vec<ShmSample>) {
        unsafe {
            let state = &*self.state;
            let cap = state.capacity;
            let head = state.head_index.load(Ordering::Acquire);
            
            let valid_count = if head > cap { cap } else { head };
            let to_read = limit.min(valid_count);
            
            let mut result = Vec::with_capacity(to_read);

            for i in 0..to_read {
                let abs_index = head.wrapping_sub(to_read).wrapping_add(i);
                let idx = abs_index % cap;
                result.push(self.read_sample_at(state, idx));
            }
            (head, result)
        }
    }

    /// Read samples written since `last_head`.
    pub fn read_since(&self, last_head: usize) -> (usize, Vec<ShmSample>) {
        unsafe {
            let state = &*self.state;
            let cap = state.capacity;
            let head = state.head_index.load(Ordering::Acquire);
            
            if head <= last_head {
                return (head, Vec::new());
            }
            
            let new_count = head - last_head;
            
            if new_count > cap {
                 return self.read_recent(cap);
            }

            let mut result = Vec::with_capacity(new_count);

            for i in 0..new_count {
                let abs_index = last_head.wrapping_add(i);
                let idx = abs_index % cap;
                result.push(self.read_sample_at(state, idx));
            }
            (head, result)
        }
    }
}
