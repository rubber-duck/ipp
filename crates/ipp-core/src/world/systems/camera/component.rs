use ipp_schema_derive::{SchemaComponent, SchemaDefault};

/// Projection of a scene camera; its effective Transform supplies its pose.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, SchemaComponent, SchemaDefault)]
pub struct Camera {
    /// 0 selects perspective; 1 selects orthographic projection.
    pub projection: u32,
    /// Perspective vertical field of view in radians, strictly between 0 and pi.
    #[default_value(std::f32::consts::FRAC_PI_4)]
    pub fov_y: f32,
    /// Positive distance to the near clipping plane in camera space.
    #[default_value(0.1)]
    pub near: f32,
    /// Distance to the far clipping plane, greater than near.
    #[default_value(100.0)]
    pub far: f32,
    /// Full vertical orthographic extent in camera space.
    #[default_value(2.0)]
    pub ortho_height: f32,
    /// Positive camera-space distance along local -Z to the navigation pivot.
    #[default_value(6.0)]
    pub focus_distance: f32,
    /// Linear highlight bloom strength, zero disables the pass.
    pub bloom: f32,
    /// Reflection gain on reflective receivers, zero disables the pass.
    pub reflections: f32,
}

impl crate::components::schema::ComponentLifecycle for Camera {
    fn validate(&self) -> Result<(), crate::ErrorReason> {
        if self.projection > 1
            || ![
                self.fov_y,
                self.near,
                self.far,
                self.ortho_height,
                self.focus_distance,
            ]
            .iter()
            .all(|value| value.is_finite())
            || self.near <= 0.0
            || self.far <= self.near
            || self.fov_y <= 0.0
            || self.fov_y >= std::f32::consts::PI
            || self.ortho_height <= 0.0
            || self.focus_distance <= 0.0
            || !(0.0..=4.0).contains(&self.bloom)
            || !(0.0..=1.0).contains(&self.reflections)
        {
            return Err(crate::ErrorReason::InvalidValue);
        }
        Ok(())
    }
}
