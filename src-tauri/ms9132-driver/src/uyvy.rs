//! RGB565 -> UYVY (YUV 4:2:2, BT.601 studio swing) lookup-table converter.

pub struct UyvyTables {
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
}

impl UyvyTables {
    pub fn new() -> Self {
        let mut y = vec![0u8; 65536];
        let mut u = vec![0u8; 65536];
        let mut v = vec![0u8; 65536];
        for value in 0..=0xFFFFu32 {
            let r5 = (value >> 11) & 0x1F;
            let g6 = (value >> 5) & 0x3F;
            let b5 = value & 0x1F;
            // Expand to 8-bit with bit replication (matches the reference PIL implementation).
            let r = ((r5 << 3) | (r5 >> 2)) as f32;
            let g = ((g6 << 2) | (g6 >> 4)) as f32;
            let b = ((b5 << 3) | (b5 >> 2)) as f32;
            // Same BT.601 studio-swing formulas as valkyrie-240-lcd/color.py.
            let yy = 0.257 * r + 0.504 * g + 0.098 * b + 16.0;
            let uu = -0.148 * r - 0.291 * g + 0.439 * b + 128.0;
            let vv = 0.439 * r - 0.368 * g - 0.071 * b + 128.0;
            let idx = value as usize;
            y[idx] = yy.clamp(0.0, 255.0) as u8;
            u[idx] = uu.clamp(0.0, 255.0) as u8;
            v[idx] = vv.clamp(0.0, 255.0) as u8;
        }
        Self { y, u, v }
    }

    /// Convert `src` (width*height little-endian RGB565 u16) into `dst` (UYVY: U Y0 V Y1).
    ///
    /// Width must be even (480 for the V36 AMG). Chroma is averaged over each horizontal pair.
    pub fn rgb565le_to_uyvy(&self, src: &[u8], dst: &mut [u8]) {
        debug_assert_eq!(src.len(), dst.len());
        debug_assert_eq!(src.len() % 4, 0);
        for (s, d) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
            let p0 = u16::from_le_bytes([s[0], s[1]]) as usize;
            let p1 = u16::from_le_bytes([s[2], s[3]]) as usize;
            let u = ((self.u[p0] as u16 + self.u[p1] as u16) >> 1) as u8;
            let v = ((self.v[p0] as u16 + self.v[p1] as u16) >> 1) as u8;
            d[0] = u;
            d[1] = self.y[p0];
            d[2] = v;
            d[3] = self.y[p1];
        }
    }
}

impl Default for UyvyTables {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le(px: u16) -> [u8; 2] {
        px.to_le_bytes()
    }

    #[test]
    fn pure_colors_match_bt601() {
        let t = UyvyTables::new();
        let red = 0xF800u16;
        let green = 0x07E0u16;
        let blue = 0x001Fu16;
        let white = 0xFFFFu16;
        let black = 0x0000u16;
        let mut src = Vec::new();
        for px in [red, red, green, green, blue, blue, white, white, black, black] {
            src.extend_from_slice(&le(px));
        }
        let mut dst = vec![0u8; src.len()];
        t.rgb565le_to_uyvy(&src, &mut dst);
        let pairs: Vec<[u8; 4]> = dst.chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
        // Expected UYVY values for BT.601 studio swing (see reference color.py).
        assert_eq!(pairs[0], [90, 81, 239, 81]); // red
        assert_eq!(pairs[1], [53, 144, 34, 144]); // green
        assert_eq!(pairs[2], [239, 40, 109, 40]); // blue
        assert_eq!(pairs[3], [127, 235, 127, 235]); // white
        assert_eq!(pairs[4], [128, 16, 128, 16]); // black
    }

    #[test]
    fn chroma_averages_over_two_pixels() {
        let t = UyvyTables::new();
        let red = 0xF800u16;
        let blue = 0x001Fu16;
        let mut src = Vec::new();
        src.extend_from_slice(&le(red));
        src.extend_from_slice(&le(blue));
        let mut dst = vec![0u8; 4];
        t.rgb565le_to_uyvy(&src, &mut dst);
        // U: (90+239)/2=164, V: (239+109)/2=174, Y unchanged per pixel.
        assert_eq!(dst, [164, 81, 174, 40]);
    }
}
