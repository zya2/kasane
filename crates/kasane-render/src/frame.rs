//! Straight-alpha f32 RGBA frame buffer.

#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// RGBA, straight alpha, 0.0..=1.0 (values may exceed during
    /// additive work; clamped on output).
    pub px: Vec<f32>,
}

fn cap_dims(width: u32, height: u32) -> (u32, u32) {
    let w = width.clamp(1, 16384) as u64;
    let h = height.clamp(1, 16384) as u64;
    if w * h <= 64_000_000 {
        return (w as u32, h as u32);
    }
    let scale = (64_000_000f64 / (w * h) as f64).sqrt();
    (((w as f64 * scale) as u32).max(1), ((h as f64 * scale) as u32).max(1))
}

impl Frame {
    pub fn new(width: u32, height: u32) -> Frame {
        // Cap total pixels so corrupt dimensions cannot overflow
        // or abort on allocation (64M px = 1GB f32 RGBA ceiling).
        let (width, height) = cap_dims(width, height);
        Frame {
            width,
            height,
            px: vec![0.0; width as usize * height as usize * 4],
        }
    }

    pub fn filled(width: u32, height: u32, rgba: [f64; 4]) -> Frame {
        let (width, height) = cap_dims(width, height);
        let pixel = [rgba[0] as f32, rgba[1] as f32, rgba[2] as f32, rgba[3] as f32];
        Frame {
            width,
            height,
            // slice::repeat is memcpy-based; much faster than a
            // per-pixel chunk loop for full-screen solids.
            px: pixel.repeat(width as usize * height as usize),
        }
    }

    pub fn from_rgba8(width: u32, height: u32, data: &[u8]) -> Frame {
        let mut f = Frame::new(width, height);
        const INV255: f32 = 1.0 / 255.0;
        for (dst, src) in f.px.chunks_exact_mut(4).zip(data.chunks_exact(4)) {
            dst[0] = src[0] as f32 * INV255;
            dst[1] = src[1] as f32 * INV255;
            dst[2] = src[2] as f32 * INV255;
            dst[3] = src[3] as f32 * INV255;
        }
        f
    }

    pub fn to_rgba8(&self) -> Vec<u8> {
        let mut out = vec![0u8; self.px.len()];
        for (dst, src) in out.chunks_exact_mut(4).zip(self.px.chunks_exact(4)) {
            dst[0] = (src[0].clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[1] = (src[1].clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[2] = (src[2].clamp(0.0, 1.0) * 255.0).round() as u8;
            dst[3] = (src[3].clamp(0.0, 1.0) * 255.0).round() as u8;
        }
        // px length is always a multiple of 4 for frames built by
        // this crate; cover a hand-mutated buffer just in case.
        let rem = self.px.len() % 4;
        if rem != 0 {
            let start = self.px.len() - rem;
            for (dst, src) in out[start..].iter_mut().zip(&self.px[start..]) {
                *dst = (src.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
        out
    }

    #[inline]
    pub fn pixel(&self, x: u32, y: u32) -> [f32; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [self.px[i], self.px[i + 1], self.px[i + 2], self.px[i + 3]]
    }

    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [f32; 4]) {
        let i = ((y * self.width + x) * 4) as usize;
        self.px[i..i + 4].copy_from_slice(&rgba);
    }

    /// Bilinear sample at fractional pixel coordinates; outside the
    /// image is transparent.
    #[inline]
    pub fn sample(&self, x: f64, y: f64) -> [f32; 4] {
        self.sample_f32(x as f32, y as f32)
    }

    /// f32-coordinate bilinear sample (hot path). Coordinates are
    /// pixel-space, so f32 precision is far below one pixel for any
    /// realistic frame size.
    #[inline]
    pub(crate) fn sample_f32(&self, x: f32, y: f32) -> [f32; 4] {
        let w = self.width as i64;
        let h = self.height as i64;
        if w == 0 || h == 0 || x < -0.5 || y < -0.5 || x > w as f32 - 0.5 || y > h as f32 - 0.5 {
            return [0.0; 4];
        }
        let x0f = x.floor();
        let y0f = y.floor();
        let fx = x - x0f;
        let fy = y - y0f;
        let x0 = x0f as i64;
        let y0 = y0f as i64;
        let px = &self.px;
        let stride = (w * 4) as usize;
        if x0 >= 0 && y0 >= 0 && x0 + 1 < w && y0 + 1 < h {
            // Interior fast path: four direct loads, no bounds
            // checks beyond the slice indexing the compiler elides.
            let i = (y0 as usize) * stride + (x0 as usize) * 4;
            let (w00, w10) = ((1.0 - fx) * (1.0 - fy), fx * (1.0 - fy));
            let (w01, w11) = ((1.0 - fx) * fy, fx * fy);
            let mut out = [0.0f32; 4];
            for c in 0..4 {
                out[c] = px[i + c] * w00
                    + px[i + 4 + c] * w10
                    + px[i + stride + c] * w01
                    + px[i + stride + 4 + c] * w11;
            }
            return out;
        }
        // Edge path: neighbours outside the image are transparent.
        let get = |xi: i64, yi: i64| -> [f32; 4] {
            if xi < 0 || yi < 0 || xi >= w || yi >= h {
                [0.0; 4]
            } else {
                let i = (yi as usize) * stride + (xi as usize) * 4;
                [px[i], px[i + 1], px[i + 2], px[i + 3]]
            }
        };
        let p00 = get(x0, y0);
        let p10 = get(x0 + 1, y0);
        let p01 = get(x0, y0 + 1);
        let p11 = get(x0 + 1, y0 + 1);
        let mut out = [0.0f32; 4];
        for c in 0..4 {
            out[c] = p00[c] * (1.0 - fx) * (1.0 - fy)
                + p10[c] * fx * (1.0 - fy)
                + p01[c] * (1.0 - fx) * fy
                + p11[c] * fx * fy;
        }
        out
    }

    pub fn scaled(&self, width: u32, height: u32) -> Frame {
        if width == self.width && height == self.height {
            return self.clone();
        }
        let mut out = Frame::new(width, height);
        let sx = self.width as f64 / width.max(1) as f64;
        let sy = self.height as f64 / height.max(1) as f64;
        for y in 0..height {
            let v = (y as f64 + 0.5) * sy - 0.5;
            let row = (y * width * 4) as usize;
            let mut u = 0.5 * sx - 0.5;
            for x in 0..width {
                let p = self.sample_f32(u as f32, v as f32);
                let i = row + (x * 4) as usize;
                out.px[i..i + 4].copy_from_slice(&p);
                u += sx;
            }
        }
        out
    }

    /// Multiply alpha (and keep straight colour) by `factor`.
    pub fn scale_alpha(&mut self, factor: f32) {
        for chunk in self.px.chunks_exact_mut(4) {
            chunk[3] *= factor;
        }
    }
}
