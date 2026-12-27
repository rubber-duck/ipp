//! One back-to-front order for a Camera's entire composed domain.

use ipp_core::systems::{particles::ParticleRenderData, render::plot_presentation::RenderEntity};

/// Indices keep device resources in the backend while the shared list is sorted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blended {
    /// Published mesh, including particle geometry.
    Mesh(usize),
    /// Camera-facing particle sprite.
    Sprite(usize),
    /// Generated chart geometry.
    Plot(usize),
    /// Attached Canvas or Camera image.
    Surface(usize),
}

/// Ordered draw references collected across one Camera domain.
pub struct Transparency {
    view: [f32; 16],
    entries: Vec<(f32, RenderEntity, Option<u64>, Blended)>,
}

impl Transparency {
    /// Collect draws for this Camera projection.
    pub fn new(view: [f32; 16]) -> Self {
        Self {
            view,
            entries: Vec::new(),
        }
    }

    /// The model already includes the spatial attachment chain. Additive sprites
    /// form a depth-independent group ahead of alpha draws.
    pub fn push(
        &mut self,
        model: [f32; 16],
        entity: RenderEntity,
        particle: Option<ParticleRenderData>,
        draw: Blended,
    ) {
        let depth = if particle.is_some_and(|p| p.sprite && p.additive) {
            f32::INFINITY
        } else {
            (0..4).map(|i| self.view[4 * i + 2] * model[12 + i]).sum()
        };
        let tie = match draw {
            Blended::Surface(_) => None,
            _ => Some(particle.map_or(0, |p| p.id)),
        };
        self.entries.push((depth, entity, tie, draw));
    }

    /// Preserve publication order within equal keys. A Surface precedes a mesh
    /// at identical depth and identity.
    pub fn ordered(mut self) -> impl Iterator<Item = Blended> {
        self.entries.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| (a.1, a.2).cmp(&(b.1, b.2)))
        });
        self.entries.into_iter().map(|(_, _, _, draw)| draw)
    }
}

#[cfg(test)]
#[path = "transparency_tests.rs"]
mod tests;
