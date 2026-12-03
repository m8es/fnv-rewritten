//! GPU meshes built from flattened NIF batches.

use fnv_nif::Batch;

/// Interleaved vertex: position, normal, UV, colour, then the surface
/// directions of increasing U and of increasing V (72 bytes).
///
/// The NIF tangent-space arrays are named the other way round from what
/// they hold: over the shipped meshes the array called "bitangents"
/// follows +U (dP/du) and the one called "tangents" follows +V. Missing
/// arrays pack as zero, which the shader reads as "no tangent space".
pub const VERTEX_STRIDE: u64 = 72;

pub fn vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
        0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4,
        8 => Float32x3, 9 => Float32x3
    ];
    wgpu::VertexBufferLayout {
        array_stride: VERTEX_STRIDE,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRS,
    }
}

/// Per-instance model matrix: four columns at locations 4–7 (64 bytes).
pub fn instance_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
        4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4
    ];
    wgpu::VertexBufferLayout {
        array_stride: 64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ATTRS,
    }
}

/// The GPU-driven path's instance: the matrix, then a material ID at
/// location 10 (68 bytes).
pub fn driven_instance_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
        4 => Float32x4, 5 => Float32x4, 6 => Float32x4, 7 => Float32x4, 10 => Uint32
    ];
    wgpu::VertexBufferLayout {
        array_stride: crate::driven::INSTANCE_STRIDE,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ATTRS,
    }
}

/// Pack a batch's vertices. Missing normals, UVs or colours get neutral
/// defaults so every batch uses the same pipeline.
pub fn pack_vertices(b: &Batch) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.positions.len() * VERTEX_STRIDE as usize);
    for (i, p) in b.positions.iter().enumerate() {
        let n = b.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]);
        let uv = b.uvs.get(i).copied().unwrap_or([0.0, 0.0]);
        let c = b.colors.get(i).copied().unwrap_or([1.0; 4]);
        let along_u = b.bitangents.get(i).copied().unwrap_or([0.0; 3]);
        let along_v = b.tangents.get(i).copied().unwrap_or([0.0; 3]);
        for v in p
            .iter()
            .chain(&n)
            .chain(&uv)
            .chain(&c)
            .chain(&along_u)
            .chain(&along_v)
        {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

/// Pack indices, dropping any that point past the vertex list (corrupt
/// files) so the GPU never reads out of bounds.
pub fn pack_indices(b: &Batch) -> Vec<u8> {
    let n = b.positions.len() as u32;
    b.indices
        .chunks_exact(3)
        .filter(|t| t.iter().all(|&i| i < n))
        .flatten()
        .flat_map(|i| i.to_le_bytes())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packs_with_defaults_and_drops_bad_triangles() {
        let b = Batch {
            positions: vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]],
            indices: vec![0, 1, 2, 0, 1, 9],
            ..Default::default()
        };
        let v = pack_vertices(&b);
        assert_eq!(v.len(), 3 * 72);
        let f = |o: usize| f32::from_le_bytes(v[o..o + 4].try_into().unwrap());
        assert_eq!((f(0), f(8), f(20), f(32), f(44)), (1.0, 3.0, 1.0, 1.0, 1.0)); // pos.z, normal.z, colour
        assert_eq!((f(48), f(68)), (0.0, 0.0), "no tangent space");
        assert_eq!(pack_indices(&b).len(), 3 * 4);
    }
}

#[cfg(test)]
mod tangent_tests {
    use super::*;

    #[test]
    fn bitangents_array_packs_as_u_direction() {
        let b = Batch {
            positions: vec![[0.0; 3]],
            tangents: vec![[0.0, 1.0, 0.0]],
            bitangents: vec![[1.0, 0.0, 0.0]],
            ..Default::default()
        };
        let v = pack_vertices(&b);
        let f = |o: usize| f32::from_le_bytes(v[o..o + 4].try_into().unwrap());
        assert_eq!([f(48), f(52), f(56)], [1.0, 0.0, 0.0], "along U");
        assert_eq!([f(60), f(64), f(68)], [0.0, 1.0, 0.0], "along V");
    }
}
