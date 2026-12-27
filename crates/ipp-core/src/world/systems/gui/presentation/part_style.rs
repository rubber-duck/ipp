//! Resolved appearance of one GUI paint part and its interaction state.

use super::GuiPartStyle;

/// Resolved interaction state with fixed precedence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GuiSkinState {
    /// The control cannot interact.
    Disabled,
    /// A pointer currently presses the control.
    Pressed,
    /// A pointer currently hovers the control.
    Hovered,
    /// The enabled control has no pointer interaction.
    Idle,
}

impl GuiSkinState {
    /// Resolve disabled over pressed over hovered over idle.
    pub fn resolve(disabled: bool, pressed: bool, hovered: bool) -> Self {
        if disabled {
            Self::Disabled
        } else if pressed {
            Self::Pressed
        } else if hovered {
            Self::Hovered
        } else {
            Self::Idle
        }
    }
}

impl GuiPartStyle {
    /// Return whether no property is present.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Multiply every length property by `factor`: border and accent widths,
    /// corner radii, cuts and accent spans, both glow reaches, the gradient
    /// geometry and the checker's cells. Colours, opacity, `scale`, alignment,
    /// modes, the normalised stroke points, the arc's angles and dash pattern and
    /// the fill hue are not lengths.
    pub(in crate::world::systems::gui) fn scale_lengths(&mut self, factor: f32) {
        fn each<const N: usize>(value: &mut Option<[f32; N]>, factor: f32) {
            if let Some(lanes) = value {
                lanes.iter_mut().for_each(|lane| *lane *= factor);
            }
        }

        for length in [
            &mut self.border_width,
            &mut self.gradient_radius,
            &mut self.glow_radius,
            &mut self.glow_inner_radius,
            &mut self.corner_accent_width,
            &mut self.checker_size,
        ]
        .into_iter()
        .flatten()
        {
            *length *= factor;
        }
        each(&mut self.outset, factor);
        each(&mut self.corner_radius, factor);
        each(&mut self.gradient_start, factor);
        each(&mut self.gradient_end, factor);
        each(&mut self.corner_cut, factor);
        each(&mut self.corner_accent, factor);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_precedence_is_disabled_over_pressed_over_hovered_over_idle() {
        use GuiSkinState::*;

        for (disabled, pressed, hovered, expected) in [
            (true, true, true, Disabled),
            (true, false, false, Disabled),
            (false, true, true, Pressed),
            (false, true, false, Pressed),
            (false, false, true, Hovered),
            (false, false, false, Idle),
        ] {
            assert_eq!(
                GuiSkinState::resolve(disabled, pressed, hovered),
                expected,
                "disabled={disabled}, pressed={pressed}, hovered={hovered}"
            );
        }
    }

    #[test]
    fn inherit_fills_only_absent_properties_from_the_less_specific_source() {
        let mut specific = GuiPartStyle {
            color: Some([1.0, 0.0, 0.0, 1.0]),
            fill_mode: Some(0.0),
            ..Default::default()
        };
        specific.corner_cut = Some([1.0, 0.0, 1.0, 0.0]);
        specific.inherit(&GuiPartStyle {
            color: Some([0.0, 0.0, 1.0, 1.0]),
            opacity: Some(0.5),
            fill_mode: Some(1.0),
            glow_radius: Some(4.0),
            corner_cut: Some([2.0; 4]),
            corner_accent: Some([3.0; 4]),
            stroke_b: Some([0.0, 0.0, 1.0, 1.0]),
            arc_sweep: Some(0.75),
            arc_dashes: Some([48.0, 0.25]),
            ..Default::default()
        });
        assert_eq!(
            specific,
            GuiPartStyle {
                color: Some([1.0, 0.0, 0.0, 1.0]),
                opacity: Some(0.5),
                fill_mode: Some(0.0),
                glow_radius: Some(4.0),
                corner_cut: Some([1.0, 0.0, 1.0, 0.0]),
                corner_accent: Some([3.0; 4]),
                stroke_b: Some([0.0, 0.0, 1.0, 1.0]),
                arc_sweep: Some(0.75),
                arc_dashes: Some([48.0, 0.25]),
                ..Default::default()
            }
        );
    }
}
