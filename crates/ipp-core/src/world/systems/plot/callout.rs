//! Authored callout appearance, independent of data-mark paint and data binding.
use crate::ErrorReason;
use crate::components::schema::ComponentLifecycle;
use ipp_schema_derive::{SchemaComponent, SchemaDefault};

/// Optional chart-local panel and leader appearance; dimensions scale with the frame font.
#[repr(C)]
#[derive(Clone, Debug, PartialEq, SchemaComponent, SchemaDefault)]
pub struct PlotCalloutStyle {
    /// Horizontal padding in font-size units.
    #[default_value(0.65)]
    pub padding_x: f32,
    /// Vertical padding in font-size units.
    #[default_value(0.4)]
    pub padding_y: f32,
    /// Corner radius in font-size units.
    #[default_value(0.35)]
    pub radius: f32,
    /// Border width in font-size units; zero delegates edges entirely to the paint.
    pub border_width: f32,
    /// Fallback panel red.
    #[default_value(0.025)]
    pub red: f32,
    /// Fallback panel green.
    #[default_value(0.04)]
    pub green: f32,
    /// Fallback panel blue.
    #[default_value(0.05)]
    pub blue: f32,
    /// Fallback panel alpha.
    #[default_value(0.94)]
    pub alpha: f32,
    /// Text red.
    #[default_value(0.8)]
    pub text_red: f32,
    /// Text green.
    #[default_value(0.9)]
    pub text_green: f32,
    /// Text blue.
    #[default_value(0.94)]
    pub text_blue: f32,
    /// Text alpha.
    #[default_value(1.0)]
    pub text_alpha: f32,
    /// Connector red.
    #[default_value(0.4)]
    pub leader_red: f32,
    /// Connector green.
    #[default_value(0.5)]
    pub leader_green: f32,
    /// Connector blue.
    #[default_value(0.55)]
    pub leader_blue: f32,
    /// Connector alpha.
    #[default_value(0.5)]
    pub leader_alpha: f32,
    /// Connector width in font-size units.
    #[default_value(0.035)]
    pub leader_width: f32,
}

impl ComponentLifecycle for PlotCalloutStyle {
    fn validate(&self) -> Result<(), ErrorReason> {
        if [
            self.padding_x,
            self.padding_y,
            self.radius,
            self.border_width,
            self.leader_width,
        ]
        .iter()
        .any(|v| !v.is_finite() || *v < 0.0)
            || [
                self.red,
                self.green,
                self.blue,
                self.alpha,
                self.text_red,
                self.text_green,
                self.text_blue,
                self.text_alpha,
                self.leader_red,
                self.leader_green,
                self.leader_blue,
                self.leader_alpha,
            ]
            .iter()
            .any(|v| !v.is_finite() || !(0.0..=1.0).contains(v))
        {
            return Err(ErrorReason::InvalidValue);
        }
        Ok(())
    }
}

impl PlotCalloutStyle {
    pub(super) fn color(&self) -> [f32; 4] {
        [self.red, self.green, self.blue, self.alpha]
    }

    pub(super) fn text_color(&self) -> [f32; 4] {
        [
            self.text_red,
            self.text_green,
            self.text_blue,
            self.text_alpha,
        ]
    }

    pub(super) fn leader_color(&self) -> [f32; 4] {
        [
            self.leader_red,
            self.leader_green,
            self.leader_blue,
            self.leader_alpha,
        ]
    }
}

/// Native sizing includes every authored line without changing the label text.
pub(super) fn text_extent(text: &str, font: f32) -> [f32; 2] {
    [
        text.lines()
            .map(|line| line.chars().count())
            .max()
            .unwrap_or(0) as f32
            * font
            * 0.62,
        text.lines().count().max(1) as f32 * font * 1.2,
    ]
}
