//! Immutable static font metrics and quadratic glyph outlines.

use crate::ErrorReason;
use crate::services::asset_management::{
    Asset, AssetLoader, AssetTypeId, AsyncAssetLoader, IoReader,
};

/// Compiled identity for portable IPPF font assets.
pub const FONT_TYPE: AssetTypeId = AssetTypeId(17);

/// Metrics and closed outline contours for one original glyph ID.
#[derive(Clone, Debug, PartialEq)]
pub struct FontGlyph {
    /// Horizontal advance in font units.
    pub advance: f32,
    /// Horizontal bearing in font units.
    pub left_side_bearing: f32,
    /// Outline bounds `[min_x, min_y, max_x, max_y]` in font units.
    pub bounds: [f32; 4],
    /// Decomposed closed glyph contours.
    pub contours: Vec<super::quadratic::QuadraticContour>,
}

/// One sorted Unicode scalar to original glyph ID mapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontCmapEntry {
    /// Unicode scalar value.
    pub codepoint: u32,
    /// Index into [`FontAsset::glyphs`].
    pub glyph_id: u32,
}

/// One sorted horizontal pair adjustment in font units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontKerningPair {
    /// Original left glyph ID.
    pub left: u32,
    /// Original right glyph ID.
    pub right: u32,
    /// Added horizontal advance in font units.
    pub adjustment: f32,
}

/// Two or more original glyph IDs that are drawn as one joined glyph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontLigature {
    /// Original glyph IDs in reading order.
    pub components: Box<[u32]>,
    /// Original glyph ID that replaces them.
    pub glyph_id: u32,
}

/// Immutable decoded static TrueType data for headless layout and rendering.
#[derive(Debug)]
pub struct FontAsset {
    units_per_em: u32,
    ascender: f32,
    descender: f32,
    line_gap: f32,
    glyphs: Vec<FontGlyph>,
    cmap: Vec<FontCmapEntry>,
    kerning: Vec<FontKerningPair>,
    ligatures: Vec<FontLigature>,
}

impl FontAsset {
    /// Font coordinate units per em.
    pub fn units_per_em(&self) -> u32 {
        self.units_per_em
    }

    /// Typographic ascender in font units.
    pub fn ascender(&self) -> f32 {
        self.ascender
    }

    /// Typographic descender in font units.
    pub fn descender(&self) -> f32 {
        self.descender
    }

    /// Additional baseline gap in font units.
    pub fn line_gap(&self) -> f32 {
        self.line_gap
    }

    /// Glyphs in original glyph ID order, including `.notdef` at zero.
    pub fn glyphs(&self) -> &[FontGlyph] {
        &self.glyphs
    }

    /// Resolve an original glyph ID.
    pub fn glyph(&self, glyph_id: u32) -> Option<&FontGlyph> {
        self.glyphs.get(glyph_id as usize)
    }

    /// Sorted Unicode cmap entries.
    pub fn cmap(&self) -> &[FontCmapEntry] {
        &self.cmap
    }

    /// Sorted horizontal kerning pairs.
    pub fn kerning_pairs(&self) -> &[FontKerningPair] {
        &self.kerning
    }

    /// Resolve a Unicode scalar to its original glyph ID.
    pub fn glyph_id(&self, codepoint: char) -> Option<u32> {
        self.cmap
            .binary_search_by_key(&(codepoint as u32), |entry| entry.codepoint)
            .ok()
            .map(|index| self.cmap[index].glyph_id)
    }

    /// Find a pair adjustment, returning zero for an absent pair.
    pub fn kerning(&self, left: u32, right: u32) -> f32 {
        self.kerning
            .binary_search_by_key(&(left, right), |pair| (pair.left, pair.right))
            .ok()
            .map_or(0.0, |index| self.kerning[index].adjustment)
    }

    /// Every ligature, grouped by first component with longer runs first.
    pub fn ligatures(&self) -> &[FontLigature] {
        &self.ligatures
    }

    /// Ligatures that start with one glyph, longer runs first.
    pub fn ligatures_from(&self, glyph_id: u32) -> &[FontLigature] {
        let start = self
            .ligatures
            .partition_point(|ligature| ligature.components[0] < glyph_id);
        let length =
            self.ligatures[start..].partition_point(|ligature| ligature.components[0] == glyph_id);

        &self.ligatures[start..start + length]
    }

    /// Validate and decode one complete IPPF version 2 payload.
    pub fn decode(bytes: &[u8]) -> Result<Self, ErrorReason> {
        crate::services::asset_management::decode::asset_slice(bytes, Self::decode_reader)
    }
}

impl Asset for FontAsset {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn decoded(&self) -> &dyn std::any::Any {
        self
    }

    fn resident_bytes(&self) -> usize {
        self.glyphs
            .iter()
            .map(|glyph| {
                glyph
                    .contours
                    .iter()
                    .map(|contour| std::mem::size_of_val(contour.segments.as_slice()))
                    .sum::<usize>()
            })
            .sum::<usize>()
            + std::mem::size_of_val(self.glyphs.as_slice())
            + std::mem::size_of_val(self.cmap.as_slice())
            + std::mem::size_of_val(self.kerning.as_slice())
            + std::mem::size_of_val(self.ligatures.as_slice())
            + self
                .ligatures
                .iter()
                .map(|ligature| std::mem::size_of_val(&*ligature.components))
                .sum::<usize>()
    }
}

/// Construct a streaming buffered CPU loader.
pub fn cpu_font_loader() -> impl AssetLoader<Data = FontAsset> {
    AsyncAssetLoader::decode(
        |mut reader| async move { FontAsset::decode_reader(&mut *reader).await },
    )
}

impl FontAsset {
    /// Decode IPPF in source order without retaining the original encoding.
    pub async fn decode_reader(reader: &mut dyn IoReader) -> Result<Self, String> {
        use crate::services::asset_management::decode::{AssetReader, push};
        let mut input = AssetReader::new(reader);
        if input.array::<4>().await? != *b"IPPF" || input.u32().await? != 2 {
            return Err("Invalid font header".into());
        }
        let units_per_em = input.u32().await?;
        if units_per_em == 0 {
            return Err("Invalid font units".into());
        }
        let ascender = input.f32().await?;
        let descender = input.f32().await?;
        let line_gap = input.f32().await?;
        let glyph_count = input.u32().await?;
        let cmap_count = input.u32().await?;
        let kerning_count = input.u32().await?;
        let ligature_count = input.u32().await?;
        if glyph_count == 0 || glyph_count > 1_000_000 {
            return Err("Invalid font glyph count".into());
        }
        let mut glyphs = Vec::new();
        for _ in 0..glyph_count {
            let advance = input.f32().await?;
            let left_side_bearing = input.f32().await?;
            let bounds = input.bounds().await?;
            let contour_count = input.u32().await?;
            let contours = super::quadratic::read_contours(&mut input, contour_count).await?;
            push(
                &mut glyphs,
                FontGlyph {
                    advance,
                    left_side_bearing,
                    bounds,
                    contours,
                },
            )?;
        }
        let mut cmap: Vec<FontCmapEntry> = Vec::new();
        for _ in 0..cmap_count {
            let entry = FontCmapEntry {
                codepoint: input.u32().await?,
                glyph_id: input.u32().await?,
            };
            if entry.codepoint > 0x10ffff
                || entry.glyph_id >= glyph_count
                || cmap
                    .last()
                    .is_some_and(|previous| previous.codepoint >= entry.codepoint)
            {
                return Err("Invalid font character mapping".into());
            }
            push(&mut cmap, entry)?;
        }
        let mut kerning: Vec<FontKerningPair> = Vec::new();
        for _ in 0..kerning_count {
            let pair = FontKerningPair {
                left: input.u32().await?,
                right: input.u32().await?,
                adjustment: input.f32().await?,
            };
            if pair.left >= glyph_count
                || pair.right >= glyph_count
                || kerning.last().is_some_and(|previous| {
                    (previous.left, previous.right) >= (pair.left, pair.right)
                })
            {
                return Err("Invalid font kerning".into());
            }
            push(&mut kerning, pair)?;
        }
        let mut ligatures: Vec<FontLigature> = Vec::new();
        for _ in 0..ligature_count {
            let glyph_id = input.u32().await?;
            let component_count = input.u32().await?;
            if glyph_id >= glyph_count || component_count < 2 {
                return Err("Invalid font ligature".into());
            }
            let mut components = Vec::new();
            for _ in 0..component_count {
                let component = input.u32().await?;
                if component >= glyph_count {
                    return Err("Invalid font ligature".into());
                }
                push(&mut components, component)?;
            }
            let order = |components: &[u32]| (components[0], std::cmp::Reverse(components.len()));
            if ligatures.last().is_some_and(|previous| {
                (order(&previous.components), &previous.components[..])
                    >= (order(&components), &components[..])
            }) {
                return Err("Invalid font ligature order".into());
            }
            push(
                &mut ligatures,
                FontLigature {
                    components: components.into(),
                    glyph_id,
                },
            )?;
        }
        input.finish().await?;
        Ok(Self {
            units_per_em,
            ascender,
            descender,
            line_gap,
            glyphs,
            cmap,
            kerning,
            ligatures,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal_font() -> Vec<u8> {
        let mut bytes = b"IPPF".to_vec();
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&1000_u32.to_le_bytes());
        for value in [800.0_f32, -200.0, 100.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in [1_u32, 1, 0, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in [500.0_f32, 10.0, 0.0, 0.0, 0.0, 0.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&65_u32.to_le_bytes());
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes
    }

    #[test]
    fn decodes_original_glyph_identity_and_metrics() {
        let font = FontAsset::decode(&minimal_font()).unwrap();

        assert_eq!(font.glyph_id('A'), Some(0));
        assert_eq!(font.glyph(0).unwrap().advance, 500.0);
        assert_eq!(font.kerning(0, 0), 0.0);
    }

    /// Three glyphs without outlines, no characters and the given ligatures.
    fn ligature_font(ligatures: &[(u32, &[u32])]) -> Vec<u8> {
        let mut bytes = b"IPPF".to_vec();
        for value in [2_u32, 1000] {
            bytes.extend(value.to_le_bytes());
        }
        for value in [800.0_f32, -200.0, 100.0] {
            bytes.extend(value.to_le_bytes());
        }
        for value in [3, 0, 0, ligatures.len() as u32] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0; 3 * 28]);
        for (glyph_id, components) in ligatures {
            bytes.extend(glyph_id.to_le_bytes());
            bytes.extend((components.len() as u32).to_le_bytes());
            for component in *components {
                bytes.extend(component.to_le_bytes());
            }
        }
        bytes
    }

    #[test]
    fn groups_ligatures_by_their_first_glyph() {
        let font = FontAsset::decode(&ligature_font(&[
            (2, &[0, 1, 1]),
            (1, &[0, 1]),
            (0, &[2, 2]),
        ]))
        .unwrap();

        assert_eq!(font.ligatures().len(), 3);
        assert_eq!(font.ligatures_from(0).len(), 2);
        assert_eq!(font.ligatures_from(0)[0].glyph_id, 2);
        assert!(font.ligatures_from(1).is_empty());
        assert_eq!(&*font.ligatures_from(2)[0].components, [2, 2]);
    }

    #[test]
    fn rejects_short_unknown_and_unordered_ligatures() {
        for invalid in [
            ligature_font(&[(1, &[0])]),
            ligature_font(&[(3, &[0, 1])]),
            ligature_font(&[(1, &[0, 3])]),
            ligature_font(&[(1, &[0, 1]), (2, &[0, 1, 1])]),
            ligature_font(&[(1, &[0, 1]), (2, &[0, 1])]),
        ] {
            assert!(FontAsset::decode(&invalid).is_err());
        }
    }

    #[test]
    fn rejects_trailing_and_nonfinite_data() {
        let mut trailing = minimal_font();
        trailing.push(0);
        assert!(FontAsset::decode(&trailing).is_err());

        let mut nonfinite = minimal_font();
        nonfinite[12..16].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(FontAsset::decode(&nonfinite).is_err());
    }
}
