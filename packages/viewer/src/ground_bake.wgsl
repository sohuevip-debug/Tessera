// Ground shadow and key-light shadow atlas bakes (Tau `ground-shadow-bake.ts`, `ground-self-shadow.ts`).
//
// All three passes draw the drawn-surface caster with a positions-only vertex layout (attribute 0 of
// the 48-byte viewer vertex) into Rgba16Float off-screen targets that live in `gpu::Resources`.

struct Globals {
    center: vec4<f32>,
    rotation: vec4<f32>,
    projection: vec4<f32>,
    pan: vec4<f32>,
    viewport: vec4<f32>,
    lighting: vec4<f32>,
    headlamp: vec4<f32>,
    material: vec4<f32>,
    material2: vec4<f32>,
    backdrop_colors: array<vec4<f32>, 4>,
    backdrop_positions: vec4<f32>,
    backdrop_params: vec4<f32>,
    surround: vec4<f32>,
    sh: array<vec4<f32>, 25>,
    card_centre: array<vec4<f32>, 16>,
    card_right: array<vec4<f32>, 16>,
    card_up: array<vec4<f32>, 16>,
    card_params: array<vec4<f32>, 16>,
    card_radiance: array<vec4<f32>, 16>,
    ground_center: vec4<f32>,
    ground_across: vec4<f32>,
    ground_along: vec4<f32>,
    ground_up: vec4<f32>,
    ground_params: vec4<f32>,
    ground_frame: vec4<f32>,
    ground_tint: vec4<f32>,
    ground_opacity: vec4<f32>,
    ground_light: vec4<f32>,
    eye: vec4<f32>,
    key_dir: vec4<f32>,
    key_atlas: vec4<f32>,
    key_rect: vec4<f32>,
    key_info: vec4<f32>,
    key_tile: vec4<f32>,
    depth: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;

const KEY_GOLDEN_ANGLE: f32 = 2.39996;
const KEY_PHASE: f32 = 0.37;

// `groundSamples`: the overhead area light's shear for one sample.
fn overhead_shear(index: u32, samples: u32, cone_degrees: f32) -> vec2<f32> {
    let cos_cone = cos(radians(cone_degrees));
    let t = (f32(index) + 0.5) / f32(samples);
    let cz = 1.0 - t * (1.0 - cos_cone);
    let sz = sqrt(1.0 - cz * cz);
    let angle = KEY_PHASE + f32(index) * KEY_GOLDEN_ANGLE;
    return vec2<f32>(-sz * sin(angle) / cz, sz * cos(angle) / cz);
}

// `keyLightShears`: one sample over the key's cone (Fibonacci spiral about its direction).
fn key_shear(index: u32, samples: u32) -> vec2<f32> {
    let azimuth = radians(165.0);
    let tilt = radians(90.0 - 50.0);
    let cos_cone = cos(radians(10.0));
    let cz = 1.0 - ((f32(index) + 0.5) / f32(samples)) * (1.0 - cos_cone);
    let sz = sqrt(1.0 - cz * cz);
    let angle = KEY_PHASE + f32(index) * KEY_GOLDEN_ANGLE;
    let x = sz * cos(angle) * cos(tilt) + cz * sin(tilt);
    let y = sz * sin(angle);
    let z = cz * cos(tilt) - sz * cos(angle) * sin(tilt);
    return vec2<f32>(x * cos(azimuth) - y * sin(azimuth), x * sin(azimuth) + y * cos(azimuth)) / z;
}

// ---------------------------------------------------------------------------------------------
// Area shadow: the caster sheared onto the floor once per light sample, one depth layer each
// ---------------------------------------------------------------------------------------------

struct AreaOut {
    @builtin(position) position: vec4<f32>,
    @location(0) height: f32,
}

@vertex fn vs_area(@location(0) p: vec3<f32>, @builtin(instance_index) instance: u32) -> AreaOut {
    let frame = g.ground_frame;
    let samples = u32(frame.y);
    let height = dot(p, g.ground_up.xyz) - g.ground_params.z;
    var shear = overhead_shear(instance, samples, frame.x);
    if (frame.z > 0.5 && (instance % 2u) == 1u) {
        let key_samples = samples / 2u;
        if (instance / 2u < key_samples) {
            shear = key_shear(instance / 2u, key_samples);
        }
    }
    let across = dot(p, g.ground_across.xyz) - shear.x * height;
    let along = dot(p, g.ground_along.xyz) - shear.y * height;
    let center = vec2<f32>(
        dot(g.ground_center.xyz, g.ground_across.xyz),
        dot(g.ground_center.xyz, g.ground_along.xyz),
    );
    let side = g.ground_across.w;
    let uv = (vec2<f32>(across, along) - center) / side + vec2<f32>(0.5);
    // Each sample owns one depth layer: the first fragment of that layer wins, so a texel counts
    // each sample once however many faces cover it.
    let layer = 1.0 - (f32(instance) + 1.0) / (f32(samples) + 1.0);
    return AreaOut(vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, layer, 1.0), height);
}

@fragment fn fs_area(input: AreaOut) -> @location(0) vec4<f32> {
    // cut = -ground.cutBelowFloor * diagonal
    if (input.height <= -1e-4 * g.ground_params.w) {
        discard;
    }
    return vec4<f32>(0.0, 0.0, 0.0, 1.0 / g.ground_frame.y);
}

// ---------------------------------------------------------------------------------------------
// Contact seam: seen from just under the floor; alpha is (1 - seam)^2 for the nearest surface
// ---------------------------------------------------------------------------------------------

struct ContactOut {
    @builtin(position) position: vec4<f32>,
    @location(0) seam: f32,
}

@vertex fn vs_contact(@location(0) p: vec3<f32>) -> ContactOut {
    let up = g.ground_up.xyz;
    let diagonal = g.ground_params.w;
    let near_offset = 0.004 * diagonal; // contact.nearOffset
    let range = 0.064 * diagonal;       // contact.range
    let height = dot(p, up);
    let seam = (height - (g.ground_params.z - near_offset)) / range;
    let across = dot(p, g.ground_across.xyz);
    let along = dot(p, g.ground_along.xyz);
    let center = vec2<f32>(
        dot(g.ground_center.xyz, g.ground_across.xyz),
        dot(g.ground_center.xyz, g.ground_along.xyz),
    );
    let side = g.ground_along.w;
    let uv = (vec2<f32>(across, along) - center) / side + vec2<f32>(0.5);
    return ContactOut(vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, clamp(seam, 0.0, 1.0), 1.0), seam);
}

@fragment fn fs_contact(input: ContactOut) -> @location(0) vec4<f32> {
    if (input.seam > 1.0 || input.seam < 0.0) {
        discard;
    }
    let near = clamp(1.0 - input.seam, 0.0, 1.0);
    return vec4<f32>(0.0, 0.0, 0.0, near * near);
}

// ---------------------------------------------------------------------------------------------
// Key light height atlas: one tile per sample; the highest surface wins the depth test
// ---------------------------------------------------------------------------------------------

struct KeyOut {
    @builtin(position) position: vec4<f32>,
    @location(0) stored: f32,
}

@vertex fn vs_key(@location(0) p: vec3<f32>, @builtin(instance_index) instance: u32) -> KeyOut {
    let samples = u32(g.key_info.w);
    let shear = key_shear(instance, samples);
    let height = dot(p, g.ground_up.xyz) - g.key_atlas.x;
    let plan = vec2<f32>(dot(p, g.ground_across.xyz), dot(p, g.ground_along.xyz));
    let place = (plan - shear * height - g.key_rect.xy) / g.key_rect.zw;
    let stored = (height + g.key_atlas.y) / g.key_atlas.z;
    // Nearer (smaller depth) means higher: depth = 1 - stored, compared with Less.
    return KeyOut(vec4<f32>(place.x * 2.0 - 1.0, 1.0 - place.y * 2.0, 1.0 - clamp(stored, 0.0, 1.0), 1.0), stored);
}

@fragment fn fs_key(input: KeyOut) -> @location(0) vec4<f32> {
    return vec4<f32>(max(input.stored, 0.0), 0.0, 0.0, 1.0);
}
