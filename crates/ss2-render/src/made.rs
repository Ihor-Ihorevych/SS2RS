//! What was made on the graphics card, counted on the thread that made it (T03-109). A texture, a mesh, a pipeline or a
//! large buffer made in a frame of play holds that frame, whether or not a file was read for it; a level is meant to
//! have all of them before it is played. The game asks once a frame ([`take`]) and names what a hitch made.
//!
//! Everything the renderer makes goes through `NotedDevice` or `guarded.rs`. A buffer counts from `LARGE` on: small
//! ones come and go with what is drawn. What a mesh is made of is one mesh, however many buffers it takes.

use std::cell::Cell;

/// A buffer of this many bytes is worth counting: 1 MiB.
pub const LARGE: u64 = 1 << 20;

/// How many things of each kind were made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Made {
    pub textures: u32,
    pub meshes: u32,
    /// Buffers of `LARGE` bytes or more, those of meshes among them.
    pub buffers: u32,
    pub pipelines: u32,
    pub shaders: u32,
    /// The bytes of all buffers, the small ones too, and of the textures that were made with their picture.
    pub bytes: u64,
}

impl Made {
    /// This and `other` together.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        Self {
            textures: self.textures + other.textures,
            meshes: self.meshes + other.meshes,
            buffers: self.buffers + other.buffers,
            pipelines: self.pipelines + other.pipelines,
            shaders: self.shaders + other.shaders,
            bytes: self.bytes + other.bytes,
        }
    }

    /// How many things in all.
    pub fn count(&self) -> u32 {
        self.textures + self.meshes + self.buffers + self.pipelines + self.shaders
    }
}

impl std::fmt::Display for Made {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kinds = [
            (self.textures, "textures"),
            (self.meshes, "meshes"),
            (self.buffers, "large buffers"),
            (self.pipelines, "pipelines"),
            (self.shaders, "shaders"),
        ];
        for (count, kind) in kinds.into_iter().filter(|(count, _)| *count > 0) {
            write!(f, "{count} {kind}, ")?;
        }
        write!(f, "{:.1} MB", self.bytes as f64 / 1e6)
    }
}

thread_local! {
    static MADE: Cell<Made> = const { Cell::new(Made { textures: 0, meshes: 0, buffers: 0, pipelines: 0, shaders: 0, bytes: 0 }) };
}

/// What this thread made since it last asked.
pub fn take() -> Made {
    MADE.with(Cell::take)
}

fn note(add: impl FnOnce(&mut Made)) {
    MADE.with(|made| {
        let mut now = made.get();
        add(&mut now);
        made.set(now);
    });
}

/// A texture was made, of `bytes` when its picture came with it.
pub(crate) fn texture(bytes: u64) {
    note(|made| {
        made.textures += 1;
        made.bytes += bytes;
    });
}

/// A mesh was made.
pub(crate) fn mesh() {
    note(|made| made.meshes += 1);
}

/// A pipeline was made.
pub(crate) fn pipeline() {
    note(|made| made.pipelines += 1);
}

pub(crate) fn buffer(bytes: u64) {
    note(|made| {
        made.buffers += u32::from(bytes >= LARGE);
        made.bytes += bytes;
    });
}

/// What a [`Device`](wgpu::Device) makes, counted. Textures and pipelines that a driver may refuse are made by
/// `guarded.rs`, which counts them too.
pub(crate) trait NotedDevice {
    fn noted_buffer(&self, desc: &wgpu::BufferDescriptor<'_>) -> wgpu::Buffer;
    fn noted_buffer_init(&self, desc: &wgpu::util::BufferInitDescriptor<'_>) -> wgpu::Buffer;
    fn noted_texture(&self, desc: &wgpu::TextureDescriptor<'_>) -> wgpu::Texture;
    fn noted_shader(&self, desc: wgpu::ShaderModuleDescriptor<'_>) -> wgpu::ShaderModule;
}

impl NotedDevice for wgpu::Device {
    fn noted_buffer(&self, desc: &wgpu::BufferDescriptor<'_>) -> wgpu::Buffer {
        buffer(desc.size);
        self.create_buffer(desc)
    }

    fn noted_buffer_init(&self, desc: &wgpu::util::BufferInitDescriptor<'_>) -> wgpu::Buffer {
        use wgpu::util::DeviceExt;
        buffer(desc.contents.len() as u64);
        self.create_buffer_init(desc)
    }

    fn noted_texture(&self, desc: &wgpu::TextureDescriptor<'_>) -> wgpu::Texture {
        texture(0);
        self.create_texture(desc)
    }

    fn noted_shader(&self, desc: wgpu::ShaderModuleDescriptor<'_>) -> wgpu::ShaderModule {
        note(|made| made.shaders += 1);
        self.create_shader_module(desc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_made_is_counted_until_it_is_asked_for() {
        take();
        texture(100);
        texture(0);
        mesh();
        buffer(LARGE - 1);
        buffer(LARGE);
        pipeline();
        let made = take();
        assert_eq!((made.textures, made.meshes), (2, 1));
        assert_eq!(
            (made.buffers, made.pipelines),
            (1, 1),
            "a small one is not told"
        );
        assert_eq!(made.bytes, 100 + 2 * LARGE - 1);
        assert_eq!(made.count(), 5);
        assert_eq!(
            made.to_string(),
            "2 textures, 1 meshes, 1 large buffers, 1 pipelines, 2.1 MB"
        );
        assert_eq!(take(), Made::default(), "and forgotten");
    }

    #[test]
    fn another_thread_s_work_is_its_own() {
        take();
        std::thread::spawn(|| texture(1)).join().unwrap();
        assert_eq!(take().count(), 0);
    }
}
