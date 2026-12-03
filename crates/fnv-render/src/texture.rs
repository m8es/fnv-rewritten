//! Texture upload from DDS.
//!
//! Block-compressed textures go to the GPU as they are when the device
//! supports BC formats (every desktop GPU does); otherwise, and for
//! uncompressed files, each mip is decoded to RGBA8 on the CPU.

use fnv_dds::{Dds, Format};

pub struct GpuTexture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub width: u32,
    pub height: u32,
}

fn bc_format(f: Format, srgb: bool) -> Option<wgpu::TextureFormat> {
    use wgpu::TextureFormat as T;
    Some(match (f, srgb) {
        (Format::Bc1, true) => T::Bc1RgbaUnormSrgb,
        (Format::Bc2, true) => T::Bc2RgbaUnormSrgb,
        (Format::Bc3, true) => T::Bc3RgbaUnormSrgb,
        (Format::Bc1, false) => T::Bc1RgbaUnorm,
        (Format::Bc2, false) => T::Bc2RgbaUnorm,
        (Format::Bc3, false) => T::Bc3RgbaUnorm,
        (Format::Bc4, _) => T::Bc4RUnorm,
        (Format::Bc5, _) => T::Bc5RgUnorm,
        (Format::Uncompressed { .. }, _) => return None,
    })
}

/// Upload the first face of `dds` (cube maps come later with environment
/// mapping). `srgb` selects colour-texture sampling; normal maps pass false.
pub fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    bc_supported: bool,
    dds: &Dds,
    srgb: bool,
    label: &str,
) -> GpuTexture {
    let mips = dds.mip_count.max(1);
    let gpu_bc = bc_format(dds.format, srgb).filter(|_| bc_supported);
    // BC textures need whole 4×4 blocks: drop mips whose size isn't a
    // multiple of 4 at the top level, which the GPU would reject.
    let usable_mips = match gpu_bc {
        Some(_) if !dds.width.is_multiple_of(4) || !dds.height.is_multiple_of(4) => 1,
        _ => mips,
    };
    let format = gpu_bc.unwrap_or(if srgb {
        wgpu::TextureFormat::Rgba8UnormSrgb
    } else {
        wgpu::TextureFormat::Rgba8Unorm
    });
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: dds.width,
            height: dds.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: usable_mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (mip, level) in dds.levels.iter().take(usable_mips as usize).enumerate() {
        let (bytes, bytes_per_row, rows) = if gpu_bc.is_some() {
            let block = dds.format.block_bytes().unwrap_or(16) as u32;
            let data = dds.level_data(level).to_vec();
            (
                data,
                level.width.div_ceil(4) * block,
                level.height.div_ceil(4),
            )
        } else {
            let rgba = fnv_dds::decode::to_rgba8(
                dds.format,
                level.width,
                level.height,
                dds.level_data(level),
            );
            (rgba, level.width * 4, level.height)
        };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: mip as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(rows),
            },
            wgpu::Extent3d {
                // Physical size for BC levels smaller than one block.
                width: if gpu_bc.is_some() {
                    level.width.max(4).next_multiple_of(4)
                } else {
                    level.width
                },
                height: if gpu_bc.is_some() {
                    level.height.max(4).next_multiple_of(4)
                } else {
                    level.height
                },
                depth_or_array_layers: 1,
            },
        );
    }
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    GpuTexture {
        texture,
        view,
        width: dds.width,
        height: dds.height,
    }
}

/// A 1×1 texture of one colour, used when a mesh has no texture or its
/// texture is missing. `srgb` as for [`upload`].
pub fn solid(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    rgba: [u8; 4],
    srgb: bool,
    label: &str,
) -> GpuTexture {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: if srgb {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        },
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    GpuTexture {
        texture,
        view,
        width: 1,
        height: 1,
    }
}
