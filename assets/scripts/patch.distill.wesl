// Puts a round patch of six-sided tiles on one side of a model.

import distill::pattern::hexagons;
import distill::script::surface_normal;
import distill::space::onto;

// The middle of the patch, on the surface, in model units.
override center_x: f32 = 0.0;
override center_y: f32 = 0.0;
override center_z: f32 = 1.0;
// The direction that the patch faces, which is +z unless changed.
override facing_x: f32 = 0.0;
override facing_y: f32 = 0.0;
override facing_z: f32 = 1.0;
// How far the tiles are turned, counterclockwise, in radians.
override turn: f32 = 0.0;
// How far the patch reaches from its middle, in model units.
override radius: f32 = 0.6;
// How far the tiles stand out, in model units.
override depth: f32 = 0.03;
// How wide a tile is, in model units.
override size: f32 = 0.2;

fn sdf(p: vec3<f32>, d: f32) -> f32 {
    let normal = normalize(vec3<f32>(facing_x, facing_y, facing_z));
    let q = onto(p, vec3<f32>(center_x, center_y, center_z), normal, turn);
    // Only cover the area near the middle, and no surfaces that face sideways or away from the
    // patch.
    let near = 1.0 - smoothstep(0.9, 1.0, length(q) / radius);
    let towards = smoothstep(0.3, 0.6, dot(surface_normal(p), normal));
    return d - depth * near * towards * hexagons(q.xy / size, 0.3);
}
