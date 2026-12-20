//! Picture scaling and conversion on the CPU, for PCs where the GPU cannot do
//! it. NV12 is BT.709 in TV range throughout.

#[allow(clippy::too_many_arguments)]
pub fn scale_nv12(
    src: &[u8],
    src_stride: usize,
    src_coded_h: usize,
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
    dst: &mut [u8],
) {
    let stride = src_stride.max(src_w).max(1);
    let buf_h = ((src.len() * 2) / (3 * stride)) & !1;
    let plane_h = if src_coded_h > src_h && stride * src_coded_h * 3 / 2 <= src.len() {
        src_coded_h
    } else {
        buf_h.max(src_coded_h).max(src_h)
    };
    let src_uv_base = stride * plane_h;
    let dst_uv_base = dst_w * dst_h;
    let src_len = src.len();

    if src_w == dst_w && src_h == dst_h {
        for y in 0..dst_h {
            let s_off = y * stride;
            let d_off = y * dst_w;
            if s_off + dst_w <= src_len {
                dst[d_off..d_off + dst_w].copy_from_slice(&src[s_off..s_off + dst_w]);
            }
        }
        let uv_h = dst_h / 2;
        for y in 0..uv_h {
            let s_off = src_uv_base + y * stride;
            let d_off = dst_uv_base + y * dst_w;
            if s_off + dst_w <= src_len {
                dst[d_off..d_off + dst_w].copy_from_slice(&src[s_off..s_off + dst_w]);
            }
        }
        return;
    }

    let y_x_ranges: Vec<(usize, usize)> = (0..dst_w)
        .map(|dx| {
            let sx0 = (dx * src_w) / dst_w;
            let sx1 = (((dx + 1) * src_w) / dst_w).max(sx0 + 1).min(src_w);
            (sx0, sx1)
        })
        .collect();

    for dy in 0..dst_h {
        let sy0 = (dy * src_h) / dst_h;
        let sy1 = (((dy + 1) * src_h) / dst_h).max(sy0 + 1).min(src_h);
        let d_row = dy * dst_w;
        if (sy1 - 1) * stride + src_w > src_len {
            dst[d_row..d_row + dst_w].fill(16);
            continue;
        }
        for (dx, &(sx0, sx1)) in y_x_ranges.iter().enumerate() {
            let mut sum = 0_u32;
            let mut cnt = 0_u32;
            for sy in sy0..sy1 {
                let row = sy * stride;
                for sx in sx0..sx1 {
                    sum += src[row + sx] as u32;
                    cnt += 1;
                }
            }
            dst[d_row + dx] = ((sum + (cnt >> 1)) / cnt) as u8;
        }
    }

    let dst_uv_h = dst_h / 2;
    let src_uv_h = (src_h / 2).max(1);
    let dst_uv_pairs = dst_w / 2;
    let src_uv_pairs = (src_w / 2).max(1);
    let uv_x_ranges: Vec<(usize, usize)> = (0..dst_uv_pairs)
        .map(|px| {
            let sx0 = (px * src_uv_pairs) / dst_uv_pairs;
            let sx1 = (((px + 1) * src_uv_pairs) / dst_uv_pairs)
                .max(sx0 + 1)
                .min(src_uv_pairs);
            (sx0, sx1)
        })
        .collect();
    for dy in 0..dst_uv_h {
        let sy0 = (dy * src_uv_h) / dst_uv_h;
        let sy1 = (((dy + 1) * src_uv_h) / dst_uv_h)
            .max(sy0 + 1)
            .min(src_uv_h);
        let d_row = dst_uv_base + dy * dst_w;
        if src_uv_base + (sy1 - 1) * stride + src_uv_pairs * 2 > src_len {
            dst[d_row..d_row + dst_w].fill(128);
            continue;
        }
        for (px, &(sx0, sx1)) in uv_x_ranges.iter().enumerate() {
            let mut sum_u = 0_u32;
            let mut sum_v = 0_u32;
            let mut cnt = 0_u32;
            for sy in sy0..sy1 {
                let row = src_uv_base + sy * stride;
                for sx in sx0..sx1 {
                    sum_u += src[row + sx * 2] as u32;
                    sum_v += src[row + sx * 2 + 1] as u32;
                    cnt += 1;
                }
            }
            let half = cnt >> 1;
            dst[d_row + px * 2] = ((sum_u + half) / cnt) as u8;
            dst[d_row + px * 2 + 1] = ((sum_v + half) / cnt) as u8;
        }
    }
}

pub fn p010_to_nv12(
    src: &[u8],
    src_stride: usize,
    coded_w: usize,
    coded_h: usize,
    vis_w: usize,
    vis_h: usize,
    dst: &mut Vec<u8>,
) {
    let dst_len = vis_w * vis_h * 3 / 2;
    dst.resize(dst_len, 0);
    let stride = if src_stride >= coded_w * 2 {
        src_stride
    } else {
        src_stride.max(coded_w) * 2
    };
    let buf_h = ((src.len() * 2) / (3 * stride.max(1))) & !1;
    let plane_h = if coded_h > 0 && stride * coded_h * 3 / 2 <= src.len() {
        coded_h.max(vis_h)
    } else {
        buf_h.max(coded_h).max(vis_h)
    };
    let src_uv_base = stride * plane_h;
    let src_len = src.len();

    for y in 0..vis_h {
        let s_row = y * stride;
        let d_row = y * vis_w;
        if s_row + vis_w * 2 > src_len {
            dst[d_row..d_row + vis_w].fill(16);
            continue;
        }
        for x in 0..vis_w {
            let v10 = u16::from_le_bytes([src[s_row + x * 2], src[s_row + x * 2 + 1]]) >> 6;
            dst[d_row + x] = (v10 >> 2) as u8;
        }
    }

    let uv_h = vis_h / 2;
    let dst_uv_base = vis_w * vis_h;
    for y in 0..uv_h {
        let s_row = src_uv_base + y * stride;
        let d_row = dst_uv_base + y * vis_w;
        if s_row + vis_w * 2 > src_len {
            dst[d_row..d_row + vis_w].fill(128);
            continue;
        }
        for x in 0..vis_w {
            let v10 = u16::from_le_bytes([src[s_row + x * 2], src[s_row + x * 2 + 1]]) >> 6;
            dst[d_row + x] = (v10 >> 2) as u8;
        }
    }
}

pub fn bgra_to_nv12(
    src: &[u8],
    src_stride: usize,
    coded_w: usize,
    vis_w: usize,
    vis_h: usize,
    dst: &mut Vec<u8>,
) {
    let dst_len = vis_w * vis_h * 3 / 2;
    dst.resize(dst_len, 0);
    let stride = if src_stride >= coded_w * 4 {
        src_stride
    } else {
        src_stride.max(coded_w) * 4
    };
    let src_len = src.len();

    for y in 0..vis_h {
        let s_row = y * stride;
        let d_row = y * vis_w;
        if s_row + vis_w * 4 > src_len {
            dst[d_row..d_row + vis_w].fill(16);
            continue;
        }
        for x in 0..vis_w {
            let off = s_row + x * 4;
            let b = src[off] as i32;
            let g = src[off + 1] as i32;
            let r = src[off + 2] as i32;
            dst[d_row + x] = (((47 * r + 157 * g + 16 * b + 128) >> 8) + 16).clamp(16, 235) as u8;
        }
    }

    let uv_h = vis_h / 2;
    let uv_pairs = vis_w / 2;
    let dst_uv_base = vis_w * vis_h;
    for py in 0..uv_h {
        let r0 = (py * 2) * stride;
        let r1 = (py * 2 + 1) * stride;
        let d_row = dst_uv_base + py * vis_w;
        if r1 + vis_w * 4 > src_len {
            dst[d_row..d_row + vis_w].fill(128);
            continue;
        }
        for px in 0..uv_pairs {
            let x0 = px * 8;
            let x1 = x0 + 4;
            let b = (src[r0 + x0] as i32
                + src[r0 + x1] as i32
                + src[r1 + x0] as i32
                + src[r1 + x1] as i32
                + 2)
                >> 2;
            let g = (src[r0 + x0 + 1] as i32
                + src[r0 + x1 + 1] as i32
                + src[r1 + x0 + 1] as i32
                + src[r1 + x1 + 1] as i32
                + 2)
                >> 2;
            let r = (src[r0 + x0 + 2] as i32
                + src[r0 + x1 + 2] as i32
                + src[r1 + x0 + 2] as i32
                + src[r1 + x1 + 2] as i32
                + 2)
                >> 2;
            let cb = (((-26 * r - 87 * g + 112 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
            let cr = (((112 * r - 102 * g - 10 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
            dst[d_row + px * 2] = cb;
            dst[d_row + px * 2 + 1] = cr;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nv12_1440x1080_padded_plane_h_uses_real_uv_offset() {
        let w = 1440_usize;
        let h = 1080_usize;
        let coded_h = 1088_usize;
        let mut src = vec![16_u8; w * coded_h * 3 / 2];
        src[..w * h].fill(200);
        src[w * coded_h..].fill(128);
        let mut dst = vec![0_u8; w * h * 3 / 2];
        scale_nv12(&src, w, h, w, h, w, h, &mut dst);
        assert_eq!(dst[0], 200);
        assert_eq!(dst[w * h], 128);
        assert_eq!(dst[w * h + 1], 128);
    }
}
