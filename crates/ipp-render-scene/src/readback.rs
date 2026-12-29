//! Shared bounds and row layout for full-frame and rectangular offscreen reads.

/// A nonempty rectangle within a root target and its tightly packed RGBA8 destination.
pub struct RgbaReadback<'a> {
    origin: [u32; 2],
    size: [u32; 2],
    pixels: &'a mut [u8],
}

impl<'a> RgbaReadback<'a> {
    /// Position and extent are in physical pixels from the top left of the target.
    pub fn new(
        target: [u32; 2],
        origin: [u32; 2],
        size: [u32; 2],
        pixels: &'a mut [u8],
    ) -> Option<Self> {
        if size.contains(&0)
            || (0..2).any(|axis| target[axis].saturating_sub(origin[axis]) < size[axis])
        {
            return None;
        }
        let length = (size[0] as usize)
            .checked_mul(size[1] as usize)?
            .checked_mul(4)?;
        (pixels.len() == length).then_some(Self {
            origin,
            size,
            pixels,
        })
    }

    /// Left and top of the selected rectangle.
    pub fn origin(&self) -> [u32; 2] {
        self.origin
    }

    /// Width and height of the selected rectangle.
    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// Destination rows in top-to-bottom order, with no GPU alignment padding.
    pub fn rows(self) -> impl Iterator<Item = &'a mut [u8]> {
        self.pixels.chunks_exact_mut(self.size[0] as usize * 4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_boundary_and_packed_rows() {
        let mut bytes = [0; 24];
        let request = RgbaReadback::new([12, 8], [9, 6], [3, 2], &mut bytes).unwrap();
        for (row, dst) in request.rows().enumerate() {
            dst.fill(row as u8 + 1);
        }

        assert_eq!(&bytes[..12], &[1; 12]);
        assert_eq!(&bytes[12..], &[2; 12]);
    }

    #[test]
    fn empty_overflow_outside_and_length_mismatch_are_rejected() {
        assert!(RgbaReadback::new([16; 2], [0; 2], [0, 3], &mut []).is_none());
        assert!(RgbaReadback::new([u32::MAX; 2], [0; 2], [u32::MAX; 2], &mut []).is_none());
        for origin in [[0, 1], [1, 0], [u32::MAX, 0]] {
            assert!(RgbaReadback::new([16; 2], origin, [16; 2], &mut [0; 1024]).is_none());
        }
        assert!(RgbaReadback::new([16; 2], [0; 2], [16; 2], &mut [0; 1023]).is_none());
    }
}
