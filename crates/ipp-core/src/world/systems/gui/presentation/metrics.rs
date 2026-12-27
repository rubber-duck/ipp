//! Authored control measurement shared by layout, paint and routed input.

use crate::components::schema::ComponentLifecycle;
use crate::world::WorldSimulationState;
use crate::{EntityId, ErrorReason};
use ipp_schema_derive::{SchemaComponent, SchemaDefault};

enum MetricUnit {
    Length,
    Ratio,
}

macro_rules! gui_metrics {
    ($($(#[$doc:meta])* $name:ident: $unit:ident),+ $(,)?) => {
        /// Skin geometry on a shared theme entity or directly on a control.
        /// Negative one leaves a field unspecified. A control overrides its
        /// theme, and absent geometry resolves to zero.
        #[repr(C)]
        #[derive(Clone, Copy, Debug, PartialEq, SchemaComponent, SchemaDefault)]
        pub struct GuiMetrics {
            /// Design em of shared lengths. Zero keeps them absolute.
            pub em: f32,
            $(
                $(#[$doc])*
                #[default_value(-1.0)]
                pub $name: f32,
            )+
        }

        impl ComponentLifecycle for GuiMetrics {
            fn validate_field(&self, _offset: u32) -> Result<(), ErrorReason> {
                self.validate()
            }

            fn validate(&self) -> Result<(), ErrorReason> {
                if self.em.is_finite() && self.em >= 0.0
                    && [$(self.$name),+].into_iter().all(|v| v.is_finite() && (v == -1.0 || v >= 0.0))
                {
                    Ok(())
                } else {
                    Err(ErrorReason::InvalidValue)
                }
            }
        }

        impl GuiMetrics {
            fn resolved(field: impl Fn(fn(&Self) -> f32, MetricUnit) -> f32) -> Self {
                Self {
                    em: 0.0,
                    $($name: field(|value| value.$name, MetricUnit::$unit),)+
                }
            }
        }
    };
}

gui_metrics! {
    /// Minimum intrinsic control width.
    min_width: Length,
    /// Minimum intrinsic control height.
    min_height: Length,
    /// Text input left inset.
    label_inset: Length,
    /// Gap between a checkbox box and label.
    label_gap: Length,
    /// Slider rail thickness.
    rail_thickness: Length,
    /// Slider thumb side relative to the smaller control side.
    thumb_ratio: Ratio,
    /// Checkbox indicator side relative to its box.
    checkbox_ratio: Ratio,
    /// Button or text input icon side relative to control height.
    icon_ratio: Ratio,
    /// Numeric step cell width relative to control height.
    number_step_ratio: Ratio,
    /// Inset of a dial tick ring.
    dial_inset: Length,
    /// Gap between dial ticks and value ring.
    dial_gap: Length,
    /// Caret and composition underline thickness.
    caret_width: Length,
    /// Numeric step mark side.
    step_mark: Length,
    /// Colour control surface inset.
    color_inset: Length,
    /// Gap between colour surfaces.
    color_gap: Length,
    /// Colour rail width.
    color_rail: Length,
    /// Colour swatch height.
    color_swatch: Length,
    /// Intrinsic colour field side.
    color_field: Length,
    /// Colour field marker diameter.
    color_marker: Length,
    /// Colour rail thumb height.
    color_thumb: Length,
    /// Scroll track thickness.
    scroll_thickness: Length,
    /// Scroll track inset from the far side.
    scroll_inset: Length,
    /// Scroll track inset at each end.
    scroll_end_inset: Length,
    /// Scroll track tip inset relative to thickness.
    scroll_tip_ratio: Ratio,
    /// Minimum scroll thumb length relative to thickness.
    scroll_min_thumb_ratio: Ratio,
}

impl GuiMetrics {
    /// Resolve authored geometry once at the consumer's current font size.
    pub(in crate::world::systems) fn resolve(
        world: &WorldSimulationState,
        entity: EntityId,
        font_size: f32,
    ) -> Self {
        let own = world.components.gui_metrics(entity.index() as usize);
        let theme = world
            .components
            .gui_skin(entity.index() as usize)
            .map(|skin| skin.theme)
            .filter(|theme| world.state.entities.contains_key(theme));
        let shared = theme.and_then(|theme| world.components.gui_metrics(theme.index() as usize));
        let scale = shared.map_or(1.0, |metrics| {
            super::component::em_scale(metrics.em, font_size)
        });

        Self::resolved(|get, unit| {
            own.map(get).filter(|v| *v >= 0.0).unwrap_or_else(|| {
                let value = shared.map(get).filter(|v| *v >= 0.0).unwrap_or(0.0);
                match unit {
                    MetricUnit::Length => value * scale,
                    MetricUnit::Ratio => value,
                }
            })
        })
    }
}
