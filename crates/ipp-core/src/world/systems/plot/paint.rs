//! Independent component lifetimes for axis and callout Canvas paints.
use crate::systems::canvas::paint_component;

paint_component!(
    /// Chart axis stroke paint, independent of grids, text and marks.
    PlotAxisPaint
);

paint_component!(
    /// Chart panel paint, independent of data marks and axes.
    PlotCalloutPaint
);

/// Exact lifetime of the requested paint on this chart.
pub(in crate::world::systems) fn paint_target(
    world: &crate::world::WorldSimulationState,
    entity: crate::EntityId,
    component: u16,
) -> Option<crate::systems::canvas::CanvasTarget> {
    Some(crate::systems::canvas::CanvasTarget {
        entity,
        component,
        incarnation: world
            .state
            .entities
            .get(&entity)?
            .input(component)?
            .incarnation,
    })
}
