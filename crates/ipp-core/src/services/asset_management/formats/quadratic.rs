//! Renderer-independent closed quadratic contours used by fonts and drawings.

use crate::services::asset_management::decode;

/// A finite line or quadratic Bezier ending at `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum QuadraticSegment {
    /// A straight edge from the previous endpoint.
    Line {
        /// Segment endpoint.
        to: [f32; 2],
    },
    /// A quadratic Bezier from the previous endpoint.
    Quadratic {
        /// Quadratic control point.
        control: [f32; 2],
        /// Segment endpoint.
        to: [f32; 2],
    },
}

/// One closed contour. The final segment ends at `start` implicitly when needed.
#[derive(Clone, Debug, PartialEq)]
pub struct QuadraticContour {
    /// First point in the contour.
    pub start: [f32; 2],
    /// Ordered edges; closure to `start` is implicit.
    pub segments: Vec<QuadraticSegment>,
}

/// Decode contours in order; final typed segments are the only retained content.
pub(super) async fn read_contours(
    input: &mut decode::AssetReader<'_>,
    count: u32,
) -> Result<Vec<QuadraticContour>, String> {
    let mut contours = Vec::new();
    for _ in 0..count {
        let start = input.floats().await?;
        let segment_count = input.u32().await?;
        if segment_count == 0 {
            return Err("Empty asset contour".into());
        }
        let mut segments = Vec::new();
        for _ in 0..segment_count {
            let kind = input.u8().await?;
            if input.array::<3>().await? != [0; 3] {
                return Err("Invalid contour reserved bytes".into());
            }
            let segment = match kind {
                0 => QuadraticSegment::Line {
                    to: input.floats().await?,
                },
                1 => QuadraticSegment::Quadratic {
                    control: input.floats().await?,
                    to: input.floats().await?,
                },
                _ => return Err("Invalid contour segment".into()),
            };
            decode::push(&mut segments, segment)?;
        }
        decode::push(
            &mut contours,
            QuadraticContour {
                start,
                segments,
            },
        )?;
    }
    Ok(contours)
}
