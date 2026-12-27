// Smooth pseudo-random noise. The same input gives the same noise on every GPU.

/// A pseudo-random value in [0, 1) for each point with whole-number coordinates.
///
/// ```
/// // Blocks 0.2 wide, each raised by its own amount, up to 0.05.
/// let block = vec3<i32>(floor(p / 0.2));
/// return d - 0.05 * hash(block);
/// ```
fn hash(cell: vec3<i32>) -> f32 {
    var h = (bitcast<u32>(cell.x) * 0x8da6b343u)
        ^ (bitcast<u32>(cell.y) * 0xd8163841u)
        ^ (bitcast<u32>(cell.z) * 0xcb1ab31fu);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h >> 8u) / 16777216.0;
}

/// Value noise in [-1, 1]. It has a random value at each point with whole-number coordinates,
/// and changes smoothly in between.
///
/// ```
/// // Soft dents and bumps about 0.25 apart.
/// return d - 0.03 * value_noise(p * 4.0);
/// ```
fn value_noise(p: vec3<f32>) -> f32 {
    let cell = vec3<i32>(floor(p));
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let n000 = hash(cell);
    let n100 = hash(cell + vec3<i32>(1, 0, 0));
    let n010 = hash(cell + vec3<i32>(0, 1, 0));
    let n110 = hash(cell + vec3<i32>(1, 1, 0));
    let n001 = hash(cell + vec3<i32>(0, 0, 1));
    let n101 = hash(cell + vec3<i32>(1, 0, 1));
    let n011 = hash(cell + vec3<i32>(0, 1, 1));
    let n111 = hash(cell + vec3<i32>(1, 1, 1));
    let x00 = mix(n000, n100, u.x);
    let x10 = mix(n010, n110, u.x);
    let x01 = mix(n001, n101, u.x);
    let x11 = mix(n011, n111, u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z) * 2.0 - 1.0;
}

// The most octaves that `fbm` adds up.
const MAX_OCTAVES: u32 = 8u;

/// Value noise at several scales added together. Each of the `octaves` (at most 8) has twice the
/// frequency and half the height of the one before. The sum is scaled back to [-1, 1]. Moving a
/// surface by this makes the field steeper than a true distance, as any displacement does.
///
/// ```
/// // Roughen the surface by up to 0.05, with bumps about half a unit apart.
/// return d - 0.05 * fbm(p * 2.0, 4u);
/// ```
fn fbm(p: vec3<f32>, octaves: u32) -> f32 {
    var total = 0.0;
    var weight = 0.0;
    var amplitude = 1.0;
    var q = p;
    for (var i = 0u; i < max(min(octaves, MAX_OCTAVES), 1u); i++) {
        total += amplitude * value_noise(q);
        weight += amplitude;
        q *= 2.0;
        amplitude *= 0.5;
    }
    return total / weight;
}
