//! The blocks of [`crate::astc`] read by graphics hardware (T04-176): the test beside them decodes them by our own reading of the
//! definition, a chip by its maker's. Runs on every adapter that has ASTC (Intel's of some years, a phone's, lavapipe) and
//! says so when there is none.

use ss2_render_api::scene_data::{TexelFormat, TextureData};
use wgpu::util::DeviceExt as _;

use crate::gpu::{GpuConfig, gpu_test_guard, make_instance};

const SIDE: u32 = 256;

const COPY: &str = "
@group(0) @binding(0) var picture: texture_2d<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    return textureLoad(picture, vec2<i32>(at.xy), 0);
}";

/// What a shader reads from a texture of `format` with `data`, drawn texel by texel into one of `target`.
fn as_read(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    format: wgpu::TextureFormat,
    target: wgpu::TextureFormat,
    data: &[u8],
) -> Vec<u8> {
    let size = wgpu::Extent3d {
        width: SIDE,
        height: SIDE,
        depth_or_array_layers: 1,
    };
    let descriptor = |format, usage| wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    };
    let picture = device.create_texture_with_data(
        queue,
        &descriptor(format, wgpu::TextureUsages::TEXTURE_BINDING),
        wgpu::util::TextureDataOrder::LayerMajor,
        data,
    );
    let drawn = device.create_texture(&descriptor(
        target,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    ));
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(COPY.into()),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: None,
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: None,
            compilation_options: Default::default(),
            targets: &[Some(target.into())],
        }),
        multiview_mask: None,
        cache: None,
    });
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&picture.create_view(&Default::default())),
        }],
    });
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(SIDE * SIDE * 4),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &drawn.create_view(&Default::default()),
                depth_slice: None,
                resolve_target: None,
                ops: Default::default(),
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
    encoder.copy_texture_to_buffer(
        drawn.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIDE * 4),
                rows_per_image: Some(SIDE),
            },
        },
        size,
    );
    queue.submit(Some(encoder.finish()));
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    buffer.slice(..).get_mapped_range().unwrap().to_vec()
}

#[test]
fn a_gpu_reads_the_same_colours_as_from_the_original_blocks() {
    let _gpu = gpu_test_guard();
    // A picture with chance in every block: half of them with four colours, half with three.
    let blocks: Vec<u8> = super::astc::tests::numbers()
        .take((SIDE * SIDE / 16) as usize)
        .flat_map(super::astc::tests::opaque)
        .collect();
    let picture = TextureData {
        width: SIDE,
        height: SIDE,
        format: TexelFormat::Bc1,
        mips: vec![blocks],
        cube: false,
        repeat_u: false,
        repeat_v: false,
        border: false,
    };
    let want = crate::bc::to_rgba8(&picture, SIDE).texture.mips.remove(0);
    let repacked = crate::astc::from_bc1(&picture).unwrap().remove(0);
    let instance = make_instance(&GpuConfig::from_env(), None);
    let mut tried = 0;
    for adapter in pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all())) {
        let astc = wgpu::Features::TEXTURE_COMPRESSION_ASTC;
        if !adapter.features().contains(astc) {
            continue;
        }
        let info = adapter.get_info();
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: astc,
            ..Default::default()
        }))
        .unwrap();
        for (channel, target) in [
            (wgpu::AstcChannel::Unorm, wgpu::TextureFormat::Rgba8Unorm),
            (
                wgpu::AstcChannel::UnormSrgb,
                wgpu::TextureFormat::Rgba8UnormSrgb,
            ),
        ] {
            let block = wgpu::AstcBlock::B4x4;
            let format = wgpu::TextureFormat::Astc { block, channel };
            let read = as_read(&device, &queue, format, target, &repacked);
            let off = read.iter().zip(&want).map(|(a, b)| a.abs_diff(*b)).max();
            eprintln!(
                "{} ({:?}), {channel:?}: at most {off:?} of 255 off",
                info.name, info.backend
            );
            assert!(off <= Some(3), "{} reads other colours: {off:?}", info.name);
        }
        tried += 1;
    }
    if tried == 0 {
        eprintln!("SKIPPED (no graphics adapter here reads ASTC)");
    }
}
