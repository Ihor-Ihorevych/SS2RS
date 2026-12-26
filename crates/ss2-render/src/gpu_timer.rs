//! GPU time per pass with timestamp queries (T04-019b, RFC 0013 amendment 50, `docs/FRAME_TIMING.md`).
//!
//! Every render pass of a frame that asks (`stamp`) gets two slots of one query set, written by the GPU when the pass
//! begins and ends (`RenderPassTimestampWrites`, which needs only `Features::TIMESTAMP_QUERY`). At the end of the frame
//! the slots are resolved into a buffer and copied into one of a ring of read-back buffers; the copy is mapped after the
//! submit and read some frames later, when the GPU is done, so the CPU never waits for it ([`GpuTimer::collect`] only
//! polls). The tick period is the queue's. Passes that share a name (the bloom's passes, the world split by a
//! refraction) are added up.
//!
//! The passes do not know the timer: the renderer installs the frame's query set in a thread-local scope while it
//! encodes, and a pass asks [`stamp`] for its slots; outside a timed frame (timing off, a capture, a device without the
//! feature) that gives `None` and the pass descriptor carries no timestamps, as before.

use crate::made::NotedDevice;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ss2_render_api::frame_timing::{PassTiming, ticks_to_ms};

/// The most passes one frame times (two query slots each); later passes of the frame are not timed.
const MAX_PASSES: u32 = 32;
/// Pairs of query slots kept for what is not a pass of the frame's own: the pair of the whole frame (the first slot is
/// the start of the frame's first command when no outline pass came before, the second the end of its last) and the
/// outline pass, which is drawn before the frame begins (T04-159).
const RESERVED: u32 = 2;
const PAIRS: u32 = MAX_PASSES + RESERVED;
/// The frames in flight: the read-back buffers. With all of them waiting for the GPU a frame is not timed.
const RING: usize = 3;
const BYTES: u64 = PAIRS as u64 * 2 * 8;

/// The frame being encoded: its query set and the names of the passes that took slots, in order.
struct Current {
    query_set: wgpu::QuerySet,
    names: Vec<&'static str>,
}

thread_local! {
    static CURRENT: RefCell<Option<Current>> = const { RefCell::new(None) };
}

/// The two query slots of a pass: pass `writes()` as the pass descriptor's `timestamp_writes`.
pub(crate) struct PassStamp {
    query_set: wgpu::QuerySet,
    first: u32,
}

impl PassStamp {
    pub(crate) fn writes(&self) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            query_set: &self.query_set,
            beginning_of_pass_write_index: Some(self.first),
            end_of_pass_write_index: Some(self.first + 1),
        }
    }
}

/// Slots for the pass called `name` in the frame being timed, or `None` when no frame is (or the frame is full).
pub(crate) fn stamp(name: &'static str) -> Option<PassStamp> {
    CURRENT.with(|current| {
        let mut current = current.borrow_mut();
        let current = current.as_mut()?;
        let index = u32::try_from(current.names.len()).ok()?;
        if index >= MAX_PASSES {
            return None;
        }
        current.names.push(name);
        Some(PassStamp {
            query_set: current.query_set.clone(),
            first: (index + RESERVED) * 2,
        })
    })
}

/// Ends the frame's timing scope when dropped, so a frame that stops early leaves nothing behind.
pub(crate) struct Scope(());

impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.with(|current| *current.borrow_mut() = None);
    }
}

struct Slot {
    buffer: wgpu::Buffer,
    /// Set by the map callback when the buffer can be read.
    ready: Arc<AtomicBool>,
    /// The names of the passes whose ticks the buffer will hold, while a frame waits in it.
    names: Option<Vec<&'static str>>,
    /// Which frame it holds (counting from 1), so that the newest of several finished ones wins.
    frame: u64,
    /// Whether the outline pass was drawn for the frame and has its pair of slots.
    outlined: bool,
}

/// The query set, the buffers and the latest result.
pub(crate) struct GpuTimer {
    query_set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    slots: Vec<Slot>,
    /// The slot the frame being encoded will be copied into.
    recording: Option<usize>,
    frames: u64,
    latest_frame: u64,
    period_ns: f32,
    latest: Option<Vec<PassTiming>>,
    /// The GPU time from the first command of the newest frame read to its last.
    latest_frame_ms: Option<f64>,
    /// Whether the frame being encoded began with the outline pass.
    outlined: bool,
}

impl GpuTimer {
    /// The timer for `device`, or `None` when it was not given `Features::TIMESTAMP_QUERY`.
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let query_set = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("pass timestamps"),
            ty: wgpu::QueryType::Timestamp,
            count: PAIRS * 2,
        });
        let buffer = |label, usage| {
            device.noted_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: BYTES,
                usage,
                mapped_at_creation: false,
            })
        };
        let resolve = buffer(
            "pass timestamps resolve",
            wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
        );
        let slots = (0..RING)
            .map(|_| Slot {
                buffer: buffer(
                    "pass timestamps readback",
                    wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                ),
                ready: Arc::new(AtomicBool::new(false)),
                names: None,
                frame: 0,
                outlined: false,
            })
            .collect();
        Some(Self {
            query_set,
            resolve,
            slots,
            recording: None,
            frames: 0,
            latest_frame: 0,
            period_ns: queue.get_timestamp_period(),
            latest: None,
            latest_frame_ms: None,
            outlined: false,
        })
    }

    /// The slots of the outline pass, which is drawn before the frame it belongs to begins. What it writes is read only if
    /// the frame says it came first ([`GpuTimer::start_frame`]).
    pub(crate) fn outline_stamp(&self) -> PassStamp {
        PassStamp {
            query_set: self.query_set.clone(),
            first: 2,
        }
    }

    /// The frame being encoded in `encoder` begins here: when `outlined`, the outline pass was its first command (and
    /// wrote the start); else an empty pass writes it.
    pub(crate) fn start_frame(&mut self, encoder: &mut wgpu::CommandEncoder, outlined: bool) {
        self.outlined = outlined;
        if !outlined {
            drop(encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("frame start"),
                timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                    query_set: &self.query_set,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: None,
                }),
            }));
        }
    }

    /// Start timing the frame about to be encoded: the passes that ask for [`stamp`]s until the scope is dropped get
    /// slots. `None` (nothing is timed) when every read-back buffer still waits for the GPU.
    pub(crate) fn begin_frame(&mut self) -> Option<Scope> {
        // A frame that was resolved but never submitted (an error on the way) gives its buffer back.
        if let Some(abandoned) = self.recording.take() {
            self.slots[abandoned].names = None;
        }
        let free = self.slots.iter().position(|s| s.names.is_none())?;
        self.recording = Some(free);
        CURRENT.with(|current| {
            *current.borrow_mut() = Some(Current {
                query_set: self.query_set.clone(),
                names: Vec::new(),
            });
        });
        Some(Scope(()))
    }

    /// Resolve what the passes of the frame wrote and copy it to the read-back buffer, in `encoder`, which is
    /// submitted next ([`GpuTimer::submitted`]).
    pub(crate) fn resolve(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let names = CURRENT.with(|current| {
            current
                .borrow_mut()
                .as_mut()
                .map(|c| std::mem::take(&mut c.names))
        });
        let (Some(slot), Some(names)) = (self.recording, names) else {
            return;
        };
        if names.is_empty() {
            self.recording = None;
            return;
        }
        drop(encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("frame end"),
            timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                query_set: &self.query_set,
                beginning_of_pass_write_index: None,
                end_of_pass_write_index: Some(1),
            }),
        }));
        let count = (names.len() as u32 + RESERVED) * 2;
        encoder.resolve_query_set(&self.query_set, 0..count, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(
            &self.resolve,
            0,
            &self.slots[slot].buffer,
            0,
            u64::from(count) * 8,
        );
        self.frames += 1;
        self.slots[slot].frame = self.frames;
        self.slots[slot].outlined = self.outlined;
        self.slots[slot].names = Some(names);
    }

    /// The encoder given to [`GpuTimer::resolve`] was submitted: ask for the read-back to be mapped.
    pub(crate) fn submitted(&mut self) {
        let Some(slot) = self.recording.take() else {
            return;
        };
        let slot = &self.slots[slot];
        if slot.names.is_none() {
            return;
        }
        slot.ready.store(false, Ordering::Release);
        let ready = Arc::clone(&slot.ready);
        slot.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                ready.store(result.is_ok(), Ordering::Release);
            });
    }

    /// Without waiting, take in the frames the GPU has finished: the newest becomes [`GpuTimer::latest`].
    pub(crate) fn collect(&mut self, device: &wgpu::Device) {
        if self.slots.iter().all(|s| s.names.is_none()) {
            return;
        }
        let _ = device.poll(wgpu::PollType::Poll);
        let mut newest = self.latest_frame;
        for slot in &mut self.slots {
            if slot.names.is_none() || !slot.ready.swap(false, Ordering::AcqRel) {
                continue;
            }
            let names = slot.names.take().unwrap_or_default();
            let ticks: Vec<u64> = match slot.buffer.slice(..).get_mapped_range() {
                Ok(data) => data
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|b| u64::from_le_bytes(*b))
                    .collect(),
                Err(_) => Vec::new(),
            };
            slot.buffer.unmap();
            if slot.frame > newest && ticks.len() >= RESERVED as usize * 2 {
                newest = slot.frame;
                let (head, passes) = ticks.split_at(RESERVED as usize * 2);
                let start = if slot.outlined { head[2] } else { head[0] };
                self.latest_frame_ms = ticks_to_ms(start, head[1], self.period_ns);
                let mut times = sum_by_name(&names, passes, self.period_ns);
                if slot.outlined {
                    let ms = ticks_to_ms(head[2], head[3], self.period_ns);
                    times.insert(
                        0,
                        PassTiming {
                            name: "outlines".to_owned(),
                            ms,
                        },
                    );
                }
                self.latest = Some(times);
            }
        }
        self.latest_frame = newest;
    }

    /// The passes of the newest frame whose result was read, in the order they ran (same names added up).
    pub(crate) fn latest(&self) -> Option<&[PassTiming]> {
        self.latest.as_deref()
    }

    /// The GPU time from the first command of the newest frame read to its last, gaps between the passes included.
    pub(crate) fn latest_frame_ms(&self) -> Option<f64> {
        self.latest_frame_ms
    }

    /// Forget the result (timing was switched off).
    pub(crate) fn clear(&mut self) {
        self.latest = None;
        self.latest_frame_ms = None;
    }
}

/// The time of each named pass from its begin and end ticks (two per name, in order), passes of one name added up. A pass
/// whose ticks are not believable has no time, and neither has a name it is part of.
fn sum_by_name(names: &[&'static str], ticks: &[u64], period_ns: f32) -> Vec<PassTiming> {
    let mut out: Vec<PassTiming> = Vec::new();
    for (name, pair) in names.iter().zip(ticks.as_chunks::<2>().0) {
        let ms = ticks_to_ms(pair[0], pair[1], period_ns);
        match out.iter_mut().find(|p| p.name == *name) {
            Some(p) => p.ms = p.ms.zip(ms).map(|(a, b)| a + b),
            None => out.push(PassTiming {
                name: (*name).to_owned(),
                ms,
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_of_one_name_are_added_up_and_bad_ticks_spoil_only_their_name() {
        // 1000 ns a tick: 2000 ticks are 2 ms.
        let names = ["world", "bloom", "bloom", "ui", "world"];
        let ticks = [
            10, 2010, // world 2 ms
            2010, 3010, // bloom 1 ms
            3010, 4010, // bloom 1 ms
            0, 5000, // ui: a zero tick is "not written"
            5000, 6000, // world 1 ms more
        ];
        let timings = sum_by_name(&names, &ticks, 1000.0);
        let get = |name: &str| timings.iter().find(|p| p.name == name).unwrap().ms;
        assert_eq!(timings.len(), 3);
        assert!((get("world").unwrap() - 3.0).abs() < 1e-9);
        assert!((get("bloom").unwrap() - 2.0).abs() < 1e-9);
        assert_eq!(get("ui"), None);
        // The order is the order the names first ran in.
        assert_eq!(timings[0].name, "world");
        assert_eq!(timings[2].name, "ui");
        // Fewer ticks than the names say (a lost read-back) leaves the rest out.
        assert_eq!(sum_by_name(&names, &ticks[..2], 1000.0).len(), 1);
    }

    #[test]
    fn nothing_is_stamped_outside_a_timed_frame() {
        assert!(stamp("world").is_none());
    }
}
