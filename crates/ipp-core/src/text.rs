//! Shared headless text measurement with grapheme-aware caret metrics.
//!
//! One implementation serves Surface label preparation, GUI layout and GUI
//! text-input caret, selection and hit mapping. It is deliberately headless:
//! it borrows an immutable [`FontAsset`], never touches cameras, colours,
//! Worlds or sessions, and never synthesizes metrics for fonts that are not
//! ready.
//!
//! ## Units and coordinates
//!
//! All geometry is in **ems**. The caller scales to Surface metres by
//! multiplying with the validated `font_size` (metres per em) echoed on
//! [`TextLayout::font_size`]; GUI consumers additionally apply their
//! `unitsPerMetre` factor. Keeping measurement scale-free means wrapping,
//! kerning and advance decisions are identical at every size.
//!
//! Positions consume the shared top-left/Y-down Surface content convention:
//! the layout origin is the top-left of the first line, +X runs
//! right and +Y runs down. Each glyph origin sits on its line's alphabetic
//! baseline, which [`TextLine::baseline`] measures down from the layout origin.
//! Line tops, carets and selection rectangles remain line-box geometry. This
//! module leaves the layout origin at the first line's top-left and performs no
//! Y flip.
//!
//! ## Request inputs
//!
//! [`TextMeasureRequest`] carries the exact identified text revision (runtime
//! source ranges are half-open UTF-8 byte offsets into that revision), the
//! immutable font identity with its readiness ([`TextFont`]), the validated
//! font size, the explicit [`TextLinePolicy`] and the finite or unbounded
//! [`TextMaxWidth`] constraint in ems.
//!
//! ## Results
//!
//! [`TextLayout`] reports original IPPF glyph IDs, em placements and advances,
//! per-line extents and baselines, per-glyph source ranges, the legal caret
//! offsets ([`TextLayout::grapheme_boundaries`]) and caret/selection mappings
//! ([`TextLayout::caret_position`], [`TextLayout::selection_rects`]). Missing
//! scalars keep their source range and resolve to glyph `0` (`.notdef`) with
//! [`TextGlyph::missing`] set; see the missing-glyph policy below. A ligature
//! is one glyph whose source range covers all of its scalars.
//!
//! ## Readiness
//!
//! [`TextFont::Pending`] measures to [`TextOutcome::PendingFont`]. Dependent
//! layout/caret output must stay marked unavailable until the font is ready
//! and the text is rebuilt; metrics are never guessed. Missing glyphs in a
//! *ready* font are different: they are observable fallback inside a measured
//! layout, not unavailability.
//!
//! ## Cache keys
//!
//! [`TextCacheKey`] covers the text bytes, the font [`AssetKey`]
//! (slot plus generation, so font replacement invalidates), the line policy,
//! the width constraint and the font size. Camera state, colours, opacity and
//! other paint-only inputs are never key members: they must not trigger
//! remeasurement. Content, resource or constraint edits change the key and
//! rebuild; pending fonts rebuild on readiness.
//!
//! ## Recorded policies
//!
//! * Segmentation: complete UAX #29 extended grapheme clusters for the Unicode
//!   version in [`UNICODE_VERSION`] (see [`SEGMENTATION_SCOPE`] and
//!   [`is_grapheme_boundary`]), via the `unicode-segmentation` dependency
//!   justified below. Complex shaping, bidi and emoji-presentation
//!   rendering stay out of scope, and neither missing glyphs nor ligatures
//!   alter edit boundaries.
//! * Ligatures: the longest run of adjacent scalars on one line that the font
//!   joins becomes one glyph. Kerning and hard breaks treat it as a unit, so
//!   it never splits across lines. Carets between its letters share its advance
//!   evenly ([`TextLayout::pen_in_glyph`]).
//! * Missing glyphs: substitute `.notdef` (original ID `0`), retain the source
//!   range, set the missing flag. Never skip the scalar or invent an advance.
//! * Wrapping: greedy basic-LTR wrap at `U+0020` opportunities under a finite
//!   width; the opportunity space is consumed (no glyph emitted) and leading
//!   spaces after a soft wrap are skipped. Words wider than the constraint
//!   hard-break between scalars, keeping a combining mark with its base when
//!   the base already fits. Explicit breaks come from `LF`, `CRLF` (one break)
//!   and lone `CR`. `U+0009` and other controls have no special handling and
//!   flow through cmap/missing reporting. [`TextLinePolicy::SingleLine`]
//!   folds every line break to `U+0020` and never wraps.
//! * Kerning applies between adjacent emitted glyphs on one line by original
//!   glyph ID, including `.notdef` pairs (usually absent, contributing zero).
//!   Kerning never crosses a line boundary.
//! * Dependency cost: `unicode-segmentation` (established Unicode tables with
//!   no transitive dependencies, used for segmentation only) is linked into
//!   every build; GUI text editing needs complete boundaries.
//!
//! ## Browser offset conversion
//!
//! Runtime offsets are UTF-8 byte offsets. Browser adapters hold UTF-16
//! code-unit offsets into the *same text revision*. Convert with
//! [`utf16_to_utf8_offset`] and [`utf8_to_utf16_offset`]; both return `None`
//! when the input splits a scalar instead of silently rounding. Bytes, scalar
//! counts and glyph indices are never interchangeable.

use crate::services::asset_management::{AssetKey, formats::font::FontAsset};

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;

/// Unicode version whose `GraphemeBreakProperty` semantics the segmentation
/// follows. This is the table version exported by the selected
/// `unicode-segmentation` dependency, so dependency updates cannot leave the
/// runtime metadata stale.
pub const UNICODE_VERSION: (u64, u64, u64) = unicode_segmentation::UNICODE_VERSION;

/// Segmentation scope owned by this module: complete
/// UAX #29 extended grapheme clusters. Rendering guarantees stay limited to
/// basic LTR Latin; only edit boundaries are complete.
pub const SEGMENTATION_SCOPE: &str = "uax29-extended";

/// Extended grapheme segmentation for preserved source text.
use unicode_segmentation::UnicodeSegmentation;

/// Geometry unit used by every measurement result in this module.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextUnits {
    /// Font-relative units; multiply by `font_size` (metres per em) for
    /// Surface metres.
    Ems,
}

/// Immutable font identity with explicit readiness for measurement.
#[derive(Clone, Copy, Debug)]
pub enum TextFont<'a> {
    /// Ready immutable font; `key` (slot plus generation) identifies the
    /// exact asset incarnation for cache keys.
    Ready {
        /// Runtime slot handle of the ready font asset.
        key: AssetKey,
        /// Borrowed immutable decoded font metrics.
        font: &'a FontAsset,
    },
    /// Font not yet available; measurement stays unavailable until rebuilt.
    Pending {
        /// Runtime slot handle the caller waits on.
        key: AssetKey,
    },
}

/// Explicit line-break policy for measurement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextLinePolicy {
    /// Fold every line break to `U+0020` and never wrap, whatever the width
    /// constraint. Single-line inputs measure (and edit) on one line.
    SingleLine,
    /// Honour explicit breaks and wrap only under a finite width constraint.
    Multiline,
}

/// Width constraint in ems for measurement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextMaxWidth {
    /// No wrapping; lines grow without bound.
    Unbounded,
    /// Greedy wrap so finished lines end at or under this em width.
    /// Must be finite and positive; validated by [`TextMeasureRequest::new`].
    Ems(f32),
}

impl TextMaxWidth {
    fn bits(self) -> u32 {
        match self {
            Self::Unbounded => u32::MAX,
            Self::Ems(width) => width.to_bits(),
        }
    }
}

/// Rejected measurement request parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TextRequestError {
    /// `font_size` (metres per em) was not finite and positive.
    FontSize(f32),
    /// Finite width constraint was not finite and positive.
    MaxWidth(f32),
}

impl std::fmt::Display for TextRequestError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::FontSize(value) => {
                write!(
                    formatter,
                    "text font size must be finite and positive, got {value}"
                )
            }
            Self::MaxWidth(value) => {
                write!(
                    formatter,
                    "text max width must be finite and positive, got {value}"
                )
            }
        }
    }
}

/// Headless measurement request. See the module docs for units and policies.
#[derive(Clone, Copy, Debug)]
pub struct TextMeasureRequest<'a> {
    /// Exact text revision; all source ranges index these bytes.
    pub text: &'a str,
    /// Immutable font identity and readiness.
    pub font: TextFont<'a>,
    /// Metres per em for scaling em results; validated finite and positive.
    pub font_size: f32,
    /// Explicit line-break policy.
    pub line_policy: TextLinePolicy,
    /// Finite or unbounded width constraint in ems.
    pub max_width: TextMaxWidth,
}

impl<'a> TextMeasureRequest<'a> {
    /// Validate scalar parameters without touching font readiness.
    pub fn new(
        text: &'a str,
        font: TextFont<'a>,
        font_size: f32,
        line_policy: TextLinePolicy,
        max_width: TextMaxWidth,
    ) -> Result<Self, TextRequestError> {
        if !font_size.is_finite() || font_size <= 0.0 {
            return Err(TextRequestError::FontSize(font_size));
        }

        if let TextMaxWidth::Ems(width) = max_width
            && (!width.is_finite() || width <= 0.0)
        {
            return Err(TextRequestError::MaxWidth(width));
        }

        Ok(Self {
            text,
            font,
            font_size,
            line_policy,
            max_width,
        })
    }

    /// Cache identity for this request. Covers text, font incarnation, line
    /// policy, width constraint and font size; never camera or paint state.
    pub fn cache_key(&self) -> TextCacheKey<'a> {
        TextCacheKey {
            text: self.text,
            font: match self.font {
                TextFont::Ready {
                    key,
                    ..
                } => key,
                TextFont::Pending {
                    key,
                } => key,
            },
            line_policy: self.line_policy,
            max_width_bits: self.max_width.bits(),
            font_size_bits: self.font_size.to_bits(),
        }
    }
}

/// Cache identity for measured text. Compare (or hash) per retained item and
/// rebuild the layout whenever it differs; reuse it otherwise, including
/// across camera-only or paint-only changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TextCacheKey<'a> {
    /// Measured text bytes.
    pub text: &'a str,
    /// Font slot plus generation; replacement invalidates.
    pub font: AssetKey,
    /// Line-break policy.
    pub line_policy: TextLinePolicy,
    /// Width constraint bits (`u32::MAX` for unbounded).
    pub max_width_bits: u32,
    /// Font size bits (output scale member of the key).
    pub font_size_bits: u32,
}

/// Measured outcome. Pending fonts never produce guessed metrics.
#[derive(Clone, Debug)]
pub enum TextOutcome {
    /// Completed headless measurement in ems.
    Measured(TextLayout),
    /// Font not ready; keep dependent output unavailable and rebuild later.
    PendingFont {
        /// Runtime slot handle the caller waits on.
        key: AssetKey,
    },
}

/// One placed glyph with its source range and fallback status.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextGlyph {
    /// Original IPPF glyph ID; `0` (`.notdef`) when [`TextGlyph::missing`].
    pub glyph_id: u32,
    /// Em offset of the glyph origin from the layout origin (top-left,
    /// Y-down). The origin sits on the glyph's alphabetic line baseline.
    pub position: [f32; 2],
    /// Em advance of this glyph, excluding neighbouring kerning.
    pub advance: f32,
    /// Half-open UTF-8 byte offsets of the source scalar, or of every scalar
    /// that a ligature joins.
    pub source_range: [u32; 2],
    /// True when the font cmap lacked the scalar and `.notdef` was used.
    pub missing: bool,
}

/// One finished line: extents, baseline and source coverage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextLine {
    /// Half-open glyph indices into [`TextLayout::glyphs`].
    pub glyph_range: [u32; 2],
    /// Em offset of the line top from the layout origin.
    pub top: f32,
    /// Em offset of the alphabetic baseline from the layout origin.
    pub baseline: f32,
    /// Em line height (`ascender - descender + line_gap`).
    pub height: f32,
    /// Em advance width of emitted glyphs, excluding consumed wrap spaces.
    pub width: f32,
    /// Half-open UTF-8 byte offsets of emitted line content, excluding the
    /// terminating break and any consumed wrap space. Empty lines report
    /// `[offset, offset]` at their starting offset.
    pub source_range: [u32; 2],
    /// True when an explicit break (`LF`/`CRLF`/`CR`) ended this line.
    /// Soft-wrapped and final lines report false.
    pub terminated: bool,
}

/// Caret geometry for one legal boundary offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextCaret {
    /// Index into [`TextLayout::lines`].
    pub line: u32,
    /// Em caret position (pen location, top-left/Y-down space).
    pub position: [f32; 2],
    /// Em caret height (the line height).
    pub height: f32,
}

/// Measured headless text in ems. Multiply positions, advances, extents and
/// baselines by [`TextLayout::font_size`] for Surface metres.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLayout {
    /// Metres-per-em scale echoed from the request; the fixed output scale.
    pub font_size: f32,
    /// Placed glyphs in reading order, original IDs.
    pub glyphs: Vec<TextGlyph>,
    /// Finished lines; always at least one, even for empty text.
    pub lines: Vec<TextLine>,
    /// Sorted legal caret offsets: half-open UTF-8 byte boundaries at
    /// grapheme edges, always including `0` and the text length.
    pub grapheme_boundaries: Vec<u32>,
    /// Total `[width, height]` extents in ems.
    pub size: [f32; 2],
}

impl TextLayout {
    /// Geometry unit of every field; always ems.
    pub const fn units(&self) -> TextUnits {
        TextUnits::Ems
    }

    /// True when `offset` is a legal caret position (a grapheme edge,
    /// including `0` and the text length).
    pub fn is_caret_position(&self, offset: u32) -> bool {
        self.grapheme_boundaries.binary_search(&offset).is_ok()
    }

    /// Number of placed glyphs that fell back to `.notdef`.
    #[cfg(test)]
    pub(crate) fn missing_glyph_count(&self) -> usize {
        self.glyphs.iter().filter(|glyph| glyph.missing).count()
    }

    /// Caret geometry for a legal boundary offset, or `None` when `offset`
    /// splits a scalar or grapheme, or lies past the text. An offset shared
    /// by a line end and the next line start prefers the next line start.
    pub fn caret_position(&self, offset: u32) -> Option<TextCaret> {
        self.caret_with_affinity(offset, false)
    }

    /// Place a shared wrap boundary on its preceding line when requested by
    /// a visual End or pointer selection. Skipped wrap spaces stay at the
    /// preceding line's trailing pen, including trailing spaces at text end.
    pub fn caret_with_affinity(&self, offset: u32, upstream: bool) -> Option<TextCaret> {
        if !self.is_caret_position(offset) {
            return None;
        }
        let mut index = self
            .lines
            .partition_point(|line| line.source_range[0] <= offset)
            .saturating_sub(1);
        if upstream
            && index > 0
            && self.lines[index].source_range[0] == offset
            && !self.lines[index - 1].terminated
        {
            index -= 1;
        }
        let line = self.lines.get(index)?;
        Some(TextCaret {
            line: index as u32,
            position: [self.line_pen_at(line, offset), line.top],
            height: line.height,
        })
    }

    /// Last legal editing offset of a line, including visually consumed wrap
    /// whitespace. A line ending in an explicit break stops before that break.
    pub(crate) fn line_caret_end(&self, index: usize) -> u32 {
        let Some(next) = self.lines.get(index + 1) else {
            return self.grapheme_boundaries.last().copied().unwrap_or(0);
        };
        let boundary = next.source_range[0];
        if self.lines[index].terminated {
            let at = self
                .grapheme_boundaries
                .partition_point(|offset| *offset < boundary);
            self.grapheme_boundaries[at.saturating_sub(1)]
        } else {
            boundary
        }
    }

    /// Per-line `[x, y, width, height]` selection rectangles in ems for the
    /// half-open caret range `[start, end)`. The endpoints swap to normalise
    /// order; both must be legal caret positions or the result is empty.
    /// Zero-width lines contribute no rectangle.
    pub fn selection_rects(&self, start: u32, end: u32) -> Vec<[f32; 4]> {
        let (start, end) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };

        if start == end || !self.is_caret_position(start) || !self.is_caret_position(end) {
            return Vec::new();
        }

        let mut rects = Vec::new();

        for line in &self.lines {
            let [line_start, line_end] = line.source_range;

            if end <= line_start || start >= line_end {
                continue;
            }

            let from = start.max(line_start);
            let to = end.min(line_end);
            let x0 = self.line_pen_at(line, from);
            let x1 = self.line_pen_at(line, to);

            if x1 > x0 {
                rects.push([x0, line.top, x1 - x0, line.height]);
            }
        }

        rects
    }

    /// Pen x for an offset clamped inside one line's content range.
    fn line_pen_at(&self, line: &TextLine, offset: u32) -> f32 {
        let [start, end] = line.source_range;

        if offset <= start {
            return 0.0;
        }

        if offset >= end {
            return line.width;
        }

        let [first, last] = line.glyph_range.map(|index| index as usize);

        self.glyphs[first..last]
            .iter()
            .find(|glyph| glyph.source_range[1] > offset)
            .map_or(line.width, |glyph| self.pen_in_glyph(glyph, offset))
    }

    /// Pen x of a caret offset at the start of a glyph or between the letters
    /// that a ligature joins, which share its advance evenly.
    pub(crate) fn pen_in_glyph(&self, glyph: &TextGlyph, offset: u32) -> f32 {
        let [start, end] = glyph.source_range;

        if offset <= start {
            return glyph.position[0];
        }

        let letters = |offset| {
            self.grapheme_boundaries
                .partition_point(|boundary| *boundary < offset)
        };
        let first = letters(start);
        let share = (letters(offset) - first) as f32 / (letters(end) - first).max(1) as f32;

        glyph.position[0] + glyph.advance * share
    }
}

/// Resolve one scalar to its original glyph ID, falling back to `.notdef`.
fn resolve_glyph(font: &FontAsset, character: char) -> (u32, bool) {
    match font.glyph_id(character) {
        Some(glyph_id) => (glyph_id, false),
        None => (0, true),
    }
}

/// Glyph that draws the next scalars, whether it is `.notdef`, and how many
/// scalars it takes: more than one for a ligature.
fn next_glyph(font: &FontAsset, chars: &[(char, u32, u32)]) -> (u32, bool, usize) {
    let (first, missing) = resolve_glyph(font, chars[0].0);

    if missing {
        return (first, missing, 1);
    }

    for ligature in font.ligatures_from(first) {
        let length = ligature.components.len();
        let joined = chars.get(..length).is_some_and(|run| {
            run.iter()
                .zip(&ligature.components)
                .skip(1)
                .all(|((character, _, _), glyph_id)| font.glyph_id(*character) == Some(*glyph_id))
        });

        if joined {
            return (ligature.glyph_id, false, length);
        }
    }

    (first, missing, 1)
}

/// Em advance of one original glyph ID (`.notdef` always exists).
fn glyph_advance_ems(font: &FontAsset, glyph_id: u32, unit: f32) -> f32 {
    font.glyph(glyph_id)
        .map_or(0.0, |glyph| glyph.advance * unit)
}

/// One paragraph: scalar content with byte offsets, explicit-break flag and
/// the byte offset where the paragraph starts.
struct Paragraph {
    chars: Vec<(char, u32, u32)>,
    terminated: bool,
    start_byte: u32,
}

/// Split text into paragraphs on `LF`, `CRLF` (one break) and lone `CR`.
/// [`TextLinePolicy::SingleLine`] folds every break to `U+0020` instead.
fn split_paragraphs(text: &str, single_line: bool) -> Vec<Paragraph> {
    let mut paragraphs = Vec::new();
    let mut current: Vec<(char, u32, u32)> = Vec::new();
    let mut start_byte = 0_u32;
    let mut cursor = text.char_indices().peekable();

    while let Some((byte, character)) = cursor.next() {
        let byte = byte as u32;
        let length = character.len_utf8() as u32;

        if character == '\n' || character == '\r' {
            let break_end =
                if character == '\r' && cursor.peek().is_some_and(|(_, next)| *next == '\n') {
                    let (lf_byte, _) = cursor.next().unwrap();
                    lf_byte as u32 + 1
                } else {
                    byte + length
                };

            if single_line {
                current.push((' ', byte, break_end - byte));
                continue;
            }

            paragraphs.push(Paragraph {
                chars: std::mem::take(&mut current),
                terminated: true,
                start_byte,
            });
            start_byte = break_end;
            continue;
        }

        current.push((character, byte, length));
    }

    paragraphs.push(Paragraph {
        chars: current,
        terminated: false,
        start_byte,
    });

    paragraphs
}

/// Measure text headlessly against an immutable ready font, or report the
/// pending font without synthesizing metrics.
pub fn measure_text(request: &TextMeasureRequest<'_>) -> TextOutcome {
    let font = match request.font {
        TextFont::Ready {
            font,
            ..
        } => font,
        TextFont::Pending {
            key,
        } => {
            return TextOutcome::PendingFont {
                key,
            };
        }
    };

    let unit = 1.0 / font.units_per_em() as f32;
    let ascender = font.ascender() * unit;
    let line_height = (font.ascender() - font.descender() + font.line_gap()) * unit;
    let limit = match request.max_width {
        TextMaxWidth::Unbounded => None,
        TextMaxWidth::Ems(width) => Some(width),
    };
    let wrap = request.line_policy == TextLinePolicy::Multiline && limit.is_some();

    let mut glyphs: Vec<TextGlyph> = Vec::with_capacity(request.text.len());
    let mut lines: Vec<TextLine> = Vec::new();
    let mut line_top = 0.0;

    for paragraph in split_paragraphs(
        request.text,
        request.line_policy == TextLinePolicy::SingleLine,
    ) {
        if !wrap {
            line_top = push_plain_line(
                font,
                unit,
                ascender,
                line_height,
                &paragraph,
                line_top,
                &mut glyphs,
                &mut lines,
            );
            continue;
        }

        line_top = push_wrapped_lines(
            font,
            request.text,
            unit,
            ascender,
            line_height,
            limit.unwrap_or(f32::INFINITY),
            &paragraph,
            line_top,
            &mut glyphs,
            &mut lines,
        );
    }

    debug_assert!(!lines.is_empty());

    let width = lines.iter().map(|line| line.width).fold(0.0_f32, f32::max);

    TextOutcome::Measured(TextLayout {
        font_size: request.font_size,
        glyphs,
        lines,
        grapheme_boundaries: grapheme_boundaries(request.text),
        size: [width, line_top],
    })
}

/// Emit one unwrapped line: every glyph in order with pairwise kerning.
#[allow(clippy::too_many_arguments)]
fn push_plain_line(
    font: &FontAsset,
    unit: f32,
    ascender: f32,
    line_height: f32,
    paragraph: &Paragraph,
    line_top: f32,
    glyphs: &mut Vec<TextGlyph>,
    lines: &mut Vec<TextLine>,
) -> f32 {
    let glyph_start = glyphs.len() as u32;
    let baseline = line_top + ascender;
    let mut pen = 0.0;
    let mut previous: Option<u32> = None;

    let chars = &paragraph.chars;
    let mut index = 0;

    while index < chars.len() {
        let (glyph_id, missing, scalars) = next_glyph(font, &chars[index..]);
        let (_, last, length) = chars[index + scalars - 1];
        let kern = previous.map_or(0.0, |left| font.kerning(left, glyph_id) * unit);
        let advance = glyph_advance_ems(font, glyph_id, unit);

        glyphs.push(TextGlyph {
            glyph_id,
            position: [pen + kern, baseline],
            advance,
            source_range: [chars[index].1, last + length],
            missing,
        });
        pen += kern + advance;
        previous = Some(glyph_id);
        index += scalars;
    }

    let content_end = chars
        .last()
        .map_or(paragraph.start_byte, |(_, byte, length)| *byte + *length);

    lines.push(TextLine {
        glyph_range: [glyph_start, glyphs.len() as u32],
        top: line_top,
        baseline,
        height: line_height,
        width: pen,
        source_range: [paragraph.start_byte, content_end],
        terminated: paragraph.terminated,
    });

    line_top + line_height
}

/// Emit one paragraph as greedy wrapped lines. Returns the next line top.
///
/// `text` is the full measured revision: hard wrap breaks consult its
/// grapheme boundaries so multi-scalar clusters never split across lines.
#[allow(clippy::too_many_arguments)]
fn push_wrapped_lines(
    font: &FontAsset,
    text: &str,
    unit: f32,
    ascender: f32,
    line_height: f32,
    limit: f32,
    paragraph: &Paragraph,
    mut line_top: f32,
    glyphs: &mut Vec<TextGlyph>,
    lines: &mut Vec<TextLine>,
) -> f32 {
    let chars = &paragraph.chars;
    let mut index = 0_usize;
    let mut soft_wrap = false;

    loop {
        if soft_wrap {
            while chars
                .get(index)
                .is_some_and(|(character, _, _)| *character == ' ')
            {
                index += 1;
            }

            if index >= chars.len() {
                break;
            }
        }

        // Empty paragraphs still emit their one caret line here; exhausted
        // soft wraps break above without emitting trailing-space lines.
        let line_start_byte = chars
            .get(index)
            .map_or(paragraph.start_byte, |(_, byte, _)| *byte);

        let glyph_start = glyphs.len() as u32;
        let baseline = line_top + ascender;
        let mut pen = 0.0;
        let mut previous: Option<u32> = None;
        let mut emitted = 0_u32;
        let mut last_space_out: Option<u32> = None;
        let mut last_space_index = 0_usize;
        let mut next_index: Option<usize> = None;

        while index < chars.len() {
            let (character, byte, _) = chars[index];
            let (glyph_id, missing, scalars) = next_glyph(font, &chars[index..]);
            let (_, last, length) = chars[index + scalars - 1];
            let kern = previous.map_or(0.0, |left| font.kerning(left, glyph_id) * unit);
            let advance = glyph_advance_ems(font, glyph_id, unit);

            if pen + kern + advance > limit && emitted > 0 {
                if character == ' ' {
                    next_index = Some(index + 1);
                    break;
                }

                if let Some(out) = last_space_out {
                    glyphs.truncate(out as usize);
                    next_index = Some(last_space_index + 1);
                    break;
                }

                if may_hard_break_before(text, byte, character) {
                    next_index = Some(index);
                    break;
                }
                // Otherwise keep the grapheme with its base past the limit
                // rather than splitting it across lines.
            }

            glyphs.push(TextGlyph {
                glyph_id,
                position: [pen + kern, baseline],
                advance,
                source_range: [byte, last + length],
                missing,
            });
            pen += kern + advance;
            previous = Some(glyph_id);
            emitted += 1;

            if character == ' ' {
                last_space_out = Some(glyphs.len() as u32 - 1);
                last_space_index = index;
            }

            index += scalars;
        }

        let surviving = &glyphs[glyph_start as usize..];
        let (width, content_end) = surviving.last().map_or((0.0, line_start_byte), |glyph| {
            (glyph.position[0] + glyph.advance, glyph.source_range[1])
        });

        lines.push(TextLine {
            glyph_range: [glyph_start, glyphs.len() as u32],
            top: line_top,
            baseline,
            height: line_height,
            width,
            source_range: [line_start_byte, content_end],
            terminated: false,
        });
        line_top += line_height;

        match next_index {
            Some(next) => {
                index = next;
                soft_wrap = true;
            }
            None => break,
        }
    }

    if let Some(line) = lines.last_mut()
        && paragraph.terminated
    {
        // Only the paragraph-final line carries the explicit break.
        line.terminated = true;
    }

    line_top
}

/// Legal caret offsets for `text`: sorted UTF-8 byte offsets at complete UAX
/// #29 extended grapheme edges ([`SEGMENTATION_SCOPE`]), always including `0`
/// and the text length.
pub fn grapheme_boundaries(text: &str) -> Vec<u32> {
    if text.is_empty() {
        return vec![0];
    }

    let mut boundaries = Vec::with_capacity(text.len() + 1);
    for (byte, _) in text.grapheme_indices(true) {
        boundaries.push(byte as u32);
    }
    boundaries.push(text.len() as u32);

    boundaries
}

/// True when `offset` is a legal caret position in `text`: a UTF-8 scalar
/// boundary that does not split a complete UAX #29 extended grapheme.
pub fn is_grapheme_boundary(text: &str, offset: u32) -> bool {
    let offset = offset as usize;

    if offset > text.len() || !text.is_char_boundary(offset) {
        return false;
    }

    if offset == 0 || offset == text.len() {
        return true;
    }

    text.grapheme_indices(true).any(|(byte, _)| byte == offset)
}

/// Whether a wrapping hard break may split before the scalar starting at
/// `byte`. This is the full UAX #29 boundary in the same text revision, so
/// flags, modifier sequences, Hangul syllables, `ZWJ` sequences and conjuncts
/// never split across lines.
fn may_hard_break_before(text: &str, byte: u32, _character: char) -> bool {
    is_grapheme_boundary(text, byte)
}

/// Convert a browser UTF-16 code-unit offset into a runtime UTF-8 byte offset
/// for the same text revision. Returns `None` when the offset splits a
/// surrogate pair or lies past the text.
pub fn utf16_to_utf8_offset(text: &str, utf16_offset: usize) -> Option<u32> {
    let mut utf16 = 0_usize;

    for (byte, character) in text.char_indices() {
        if utf16 == utf16_offset {
            return Some(byte as u32);
        }

        utf16 += character.len_utf16();
    }

    if utf16 == utf16_offset {
        return Some(text.len() as u32);
    }

    None
}

/// Convert a runtime UTF-8 byte offset into a browser UTF-16 code-unit offset
/// for the same text revision. Returns `None` when the offset splits a
/// scalar.
pub fn utf8_to_utf16_offset(text: &str, utf8_offset: u32) -> Option<usize> {
    let utf8_offset = utf8_offset as usize;

    if utf8_offset > text.len() || !text.is_char_boundary(utf8_offset) {
        return None;
    }

    let mut utf16 = 0_usize;

    for (byte, character) in text.char_indices() {
        if byte == utf8_offset {
            return Some(utf16);
        }

        utf16 += character.len_utf16();
    }

    Some(utf16)
}
