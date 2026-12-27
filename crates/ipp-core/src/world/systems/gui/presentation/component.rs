use super::parts::validate_part_property;
use super::{GuiPaintPart, GuiPartId, GuiPartProperty, GuiPartStyle, GuiPrimitivePart};
use crate::components::rows::{Rows, SchemaRow, row_address, row_region_relative};
use crate::components::schema::ComponentLifecycle;
use crate::services::asset_management::AssetDemandSelection;
use crate::services::asset_management::formats::font::FONT_TYPE;
use crate::{EntityId, ErrorReason};
use ipp_schema_derive::{SchemaComponent, SchemaDefault};
use std::collections::BTreeSet;
use std::sync::Arc;

impl GuiPaintPart {
    /// Set a qualified theme part or an unqualified per-control override part.
    pub fn keyed(part: GuiPartId) -> Result<Self, ErrorReason> {
        Ok(Self {
            part: part.index().ok_or(ErrorReason::InvalidValue)?,
            ..Self::default()
        })
    }

    /// The row's properties with every length drawn `scale` times larger.
    pub(super) fn scaled_style(&self, scale: f32) -> GuiPartStyle {
        let mut style = self.style();
        if scale != 1.0 {
            style.scale_lengths(scale);
        }
        style
    }
}

fn validate_identity(row: &GuiPaintPart, overrides: bool) -> Result<(), ErrorReason> {
    let identity = GuiPartId::from_index(row.part).ok_or(ErrorReason::InvalidValue)?;
    if (overrides && identity.state.is_some())
        || row.asset.as_ref().is_some_and(|source| {
            !matches!(
                identity.part,
                GuiPrimitivePart::Background
                    | GuiPrimitivePart::Fill
                    | GuiPrimitivePart::Icon
                    | GuiPrimitivePart::FocusRing
            ) || (source.kind != crate::services::asset_management::formats::drawing::DRAWING_TYPE
                && source.kind != crate::TEXTURE_TYPE)
        })
    {
        return Err(ErrorReason::InvalidValue);
    }
    Ok(())
}

fn validate_property(row: &GuiPaintPart, property: GuiPartProperty) -> Result<(), ErrorReason> {
    if let Some(value) = row
        .property(property.index())
        .map_err(|_| ErrorReason::InvalidField)?
    {
        validate_part_property(property, &value)?;
    }
    Ok(())
}

fn validate_parts(parts: &Rows<GuiPaintPart>, overrides: bool) -> Result<(), ErrorReason> {
    let mut identities = BTreeSet::new();
    for (_, row) in parts.iter() {
        validate_identity(row, overrides)?;
        if !identities.insert(row.part) {
            return Err(ErrorReason::InvalidValue);
        }
        for property in GuiPartProperty::ALL {
            validate_property(row, property)?;
        }
    }
    Ok(())
}

/// Only the part key affects other rows. A key and its asset must agree
/// regardless of which field changed. Whole-table writes check every lane.
fn validate_parts_field(
    parts: &Rows<GuiPaintPart>,
    offset: u32,
    overrides: bool,
) -> Result<(), ErrorReason> {
    let Some(relative) = row_region_relative(offset, 0) else {
        return validate_parts(parts, overrides);
    };
    let address = row_address(relative, GuiPaintPart::LAYOUT.property_count())
        .ok_or(ErrorReason::InvalidField)?;
    let row = parts.get(address.slot).ok_or(ErrorReason::InvalidField)?;
    if let Some(property) = GuiPartProperty::from_index(address.property) {
        if property == GuiPartProperty::Asset {
            validate_identity(row, overrides)?;
        }
        return validate_property(row, property);
    }

    validate_identity(row, overrides)?;
    if parts
        .iter()
        .any(|(slot, other)| slot != address.slot && other.part == row.part)
    {
        return Err(ErrorReason::InvalidValue);
    }
    Ok(())
}

fn demand_parts(parts: &Rows<GuiPaintPart>, demand: &mut BTreeSet<AssetDemandSelection>) {
    for (_, row) in parts.iter() {
        if let Some(source) = &row.asset {
            AssetDemandSelection::insert_into(demand, source.kind, &source.uri, source.variant);
        }
    }
}

/// Label font size, in logical units per em, of an entity that inherits no
/// [`GuiFont`].
pub const GUI_DEFAULT_FONT_SIZE: f32 = 14.0;

/// A shared ordinary theme entity. Controls borrow its sparse qualified part rows.
///
/// With a zero `em` the rows' lengths are logical units. With a positive `em`
/// they were designed at that font size: every length property of the rows
/// (widths, radii, cuts, accents, glow reaches and gradient geometry) is drawn
/// `font_size / em` times larger, where `font_size` is the painted entity's
/// inherited [`GuiFont`] size, so the theme keeps its proportions to the text
/// in a World of any unit scale.
#[repr(C)]
#[derive(Clone, Debug, Default, PartialEq, SchemaComponent)]
pub struct GuiTheme {
    /// Base/state/variant appearance rows; no entity structure or control values.
    #[schema(rows)]
    pub parts: Rows<GuiPaintPart>,
    /// Font size the rows' lengths were designed at; zero keeps them absolute.
    pub em: f32,
}

impl GuiTheme {
    fn validate_em(&self) -> Result<(), ErrorReason> {
        if self.em.is_finite() && self.em >= 0.0 {
            Ok(())
        } else {
            Err(ErrorReason::InvalidValue)
        }
    }

    /// Factor applied to the rows' lengths at `font_size`.
    pub(in crate::world::systems::gui) fn length_scale(&self, font_size: f32) -> f32 {
        em_scale(self.em, font_size)
    }
}

/// Lengths designed at `em` drawn at `font_size`; a zero `em` keeps them absolute.
pub(in crate::world::systems::gui) fn em_scale(em: f32, font_size: f32) -> f32 {
    if em > 0.0 {
        font_size / em
    } else {
        1.0
    }
}

impl ComponentLifecycle for GuiTheme {
    fn validates_after_operation() -> bool {
        false
    }

    fn validate_field(&self, offset: u32) -> Result<(), ErrorReason> {
        if offset == std::mem::offset_of!(Self, em) as u32 {
            return self.validate_em();
        }
        validate_parts_field(&self.parts, offset, false)
    }

    fn validate(&self) -> Result<(), ErrorReason> {
        self.validate_em()?;
        validate_parts(&self.parts, false)
    }

    fn resource_demand(&self, demand: &mut BTreeSet<AssetDemandSelection>) {
        demand_parts(&self.parts, demand);
    }
}

/// One entity's shared-theme reference and sparse appearance overrides.
///
/// A control resolves every part through its interaction states, property by
/// property from the override row, then the theme's rows. Any other entity
/// with layout bounds or a `CanvasBox` paints only
/// its Background part over that box, before its content and children, from the
/// override row and the theme's unqualified base row; it gains no state, focus or
/// hit target.
#[repr(C)]
#[derive(Clone, Debug, Default, PartialEq, SchemaComponent)]
pub struct GuiSkin {
    /// Ordinary same-World generational theme entity; zero uses override rows alone.
    pub theme: EntityId,
    /// Unqualified part overrides win over every theme state and variant.
    #[schema(rows)]
    pub parts: Rows<GuiPaintPart>,
}

impl ComponentLifecycle for GuiSkin {
    fn accepts_null_entity(offset: u32) -> bool {
        offset == std::mem::offset_of!(Self, theme) as u32
    }

    fn validates_after_operation() -> bool {
        false
    }

    fn validate_field(&self, offset: u32) -> Result<(), ErrorReason> {
        if offset == std::mem::offset_of!(Self, theme) as u32 {
            return Ok(());
        }
        validate_parts_field(&self.parts, offset, true)
    }

    fn validate(&self) -> Result<(), ErrorReason> {
        validate_parts(&self.parts, true)
    }

    fn resource_demand(&self, demand: &mut BTreeSet<AssetDemandSelection>) {
        demand_parts(&self.parts, demand);
    }
}

/// Label typography inherited down the ordinary entity tree.
#[repr(C)]
#[derive(Clone, Debug, PartialEq, SchemaComponent, SchemaDefault)]
pub struct GuiFont {
    /// Immutable font source owned through the ordinary asset-demand lifecycle.
    pub source: Arc<str>,
    /// Source variant.
    pub variant: u32,
    /// Logical units per em, independent of Surface physical dimensions.
    #[default_value(GUI_DEFAULT_FONT_SIZE)]
    pub font_size: f32,
}

impl ComponentLifecycle for GuiFont {
    fn validate_field(&self, _offset: u32) -> Result<(), ErrorReason> {
        self.validate()
    }

    fn validate(&self) -> Result<(), ErrorReason> {
        if self.font_size.is_finite() && self.font_size > 0.0 {
            Ok(())
        } else {
            Err(ErrorReason::InvalidValue)
        }
    }

    crate::components::lifecycle::asset_fields!(FONT_TYPE => source, variant);
}

#[cfg(test)]
#[path = "component_tests.rs"]
mod tests;
