// Tau viewer render profile on wgpu.
//
// Mirrors the Rust ports in `profile.rs`, `environment.rs` and `tonemap.rs`, which in turn carry the
// upstream literals and algorithms (viewer-render-profile.constants.ts, lights.utils.ts, backdrop.ts,
// Three.js NeutralToneMapping). Working space is linear; the target format decides final encoding.

struct Globals {
    center: vec4<f32>,
    rotation: vec4<f32>,
    projection: vec4<f32>,
    pan: vec4<f32>,
    viewport: vec4<f32>,        // width, height, target_is_srgb, reserved
    lighting: vec4<f32>,        // ambient, environment, headlamp, exposure
    headlamp: vec4<f32>,        // view-space direction toward the lamp
    material: vec4<f32>,        // linear base rgb, roughness
    material2: vec4<f32>,       // metalness, linear edge rgb
    backdrop_colors: array<vec4<f32>, 4>,
    backdrop_positions: vec4<f32>,
    backdrop_params: vec4<f32>, // dither (8-bit steps), active, reserved, reserved
    surround: vec4<f32>,        // zenith, horizon, nadir, card count
    sh: array<vec4<f32>, 25>,   // cosine-convolved irradiance SH coefficients in .x
    card_centre: array<vec4<f32>, 16>,
    card_right: array<vec4<f32>, 16>,
    card_up: array<vec4<f32>, 16>,
    card_params: array<vec4<f32>, 16>,   // half width, half height, corner, feather
    card_radiance: array<vec4<f32>, 16>, // radiance, cosine reach, reserved, reserved
    // Ground shadow, floor light and world-fixed key light (`ground.rs`, `ground-frame.ts`).
    ground_center: vec4<f32>,   // world centre of the floor frame (at floor level)
    ground_across: vec4<f32>,   // across xyz, areaSide w
    ground_along: vec4<f32>,    // along xyz, contactSide w
    ground_up: vec4<f32>,       // up xyz, halfExtents.x w
    ground_params: vec4<f32>,   // halfExtents.y, lightSigma, floor, diagonal
    ground_frame: vec4<f32>,    // coneDegrees, samples, hasKey, occlusionStrength
    ground_tint: vec4<f32>,     // shadow display rgb, areaGamma
    ground_opacity: vec4<f32>,  // areaOpacity, contactOpacity, lightOpacity, fade
    ground_light: vec4<f32>,    // light display rgb, active
    eye: vec4<f32>,             // world eye position (perspective) or direction (ortho); w = perspective
    key_dir: vec4<f32>,         // world direction toward the key xyz, intensity w
    key_atlas: vec4<f32>,       // floor, below, range, texel
    key_rect: vec4<f32>,        // corner.x, corner.y, size.x, size.y
    key_info: vec4<f32>,        // shadowEnabled, cols, rows, samples
    key_tile: vec4<f32>,        // tile, taps, spread, reserved
    depth: vec4<f32>,           // forward depth scale (c1), near, far, reserved
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var area_tex: texture_2d<f32>;
@group(0) @binding(2) var contact_tex: texture_2d<f32>;
@group(0) @binding(3) var key_atlas_tex: texture_2d<f32>;
@group(0) @binding(4) var linear_sampler: sampler;
@group(0) @binding(5) var nearest_sampler: sampler;

const PI: f32 = 3.141592653589793;
const SPECULAR_SAMPLES: u32 = 16u;

// ---------------------------------------------------------------------------------------------
// Colour encoding and tone mapping (`tonemap.rs`)
// ---------------------------------------------------------------------------------------------

fn linear_to_srgb_channel(c_in: f32) -> f32 {
    let c = clamp(c_in, 0.0, 1.0);
    if (c <= 0.0031308) {
        return 12.92 * c;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

fn srgb_to_linear_channel(c_in: f32) -> f32 {
    let c = clamp(c_in, 0.0, 1.0);
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

// Scene pass targets are linear Rgba16Float (plus the RGBA8 view-normal attachment); tone mapping,
// AO and FXAA run in `post.wgsl` on the resolved frame.

// Khronos PBR Neutral (Three.js `NeutralToneMapping`), exposure applied first. Mirrored in
// `post.wgsl`; kept here for the CPU-side reference tests and shader validation parity.
fn neutral_tonemap(color_in: vec3<f32>, exposure: f32) -> vec3<f32> {
    let start_compression = 0.8 - 0.04;
    var color = color_in * exposure;
    let x = min(min(color.r, color.g), color.b);
    let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
    color = color - vec3<f32>(offset);
    let peak = max(max(color.r, color.g), color.b);
    if (peak < start_compression) {
        return color;
    }
    let d = 1.0 - start_compression;
    let new_peak = 1.0 - d * d / (peak + d - start_compression);
    color = color * (new_peak / peak);
    let gg = 1.0 - 1.0 / (0.15 * (peak - new_peak) + 1.0);
    return color + (vec3<f32>(new_peak) - color) * gg;
}

// ---------------------------------------------------------------------------------------------
// Camera projection (Tau `camera-domain.ts` frame: orthographic at fov 0, perspective otherwise).
// `projection` = [scale_x, scale_y, depth_constant, 1/distance]; `depth.x` is the forward depth
// scale. Depth = depth_constant - depth_scale * q.z / w, mapped so near = 0 and far = 1.

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) selected: f32,
    @location(2) base_color: vec3<f32>,
    @location(3) roughness: f32,
    @location(4) metalness: f32,
    @location(5) world_pos: vec3<f32>,
    @location(6) world_normal: vec3<f32>,
}

fn rotate(p: vec3<f32>) -> vec3<f32> {
    let r = g.rotation;
    let x = p.y * r.x - p.x * r.y;
    let y = p.x * r.x + p.y * r.y;
    return vec3<f32>(x, p.z * r.w - y * r.z, y * r.w + p.z * r.z);
}

fn project(p: vec3<f32>, bias: f32) -> vec4<f32> {
    let q = rotate(p - g.center.xyz);
    let w = 1.0 - q.z * g.projection.w;
    return vec4<f32>(
        q.x * g.projection.x + g.pan.x * w,
        q.y * g.projection.y + g.pan.y * w,
        g.projection.z * w - q.z * g.depth.x - bias * w,
        w,
    );
}

@vertex fn vs(
    @location(0) p: vec3<f32>,
    @location(1) n: vec3<f32>,
    @location(2) selected: f32,
    @location(3) base_color: vec3<f32>,
    @location(4) roughness: f32,
    @location(5) metalness: f32,
) -> Out {
    return Out(project(p, 0.0), rotate(n), selected, base_color, roughness, metalness, p, n);
}

@vertex fn vs_edge(
    @location(0) p: vec3<f32>,
    @location(1) n: vec3<f32>,
    @location(2) selected: f32,
    @location(3) base_color: vec3<f32>,
    @location(4) roughness: f32,
    @location(5) metalness: f32,
) -> Out {
    return Out(project(p, 0.0001), n, selected, base_color, roughness, metalness, p, n);
}

// ---------------------------------------------------------------------------------------------
// Analytic softbox studio environment (`environment.rs`)
// ---------------------------------------------------------------------------------------------

fn smoothstep01(t: f32) -> f32 {
    let x = clamp(t, 0.0, 1.0);
    return x * x * (3.0 - 2.0 * x);
}

fn env_radiance(direction: vec3<f32>) -> f32 {
    let d = normalize(direction);
    let s = g.surround;
    var radiance = 0.0;
    if (d.y >= 0.0) {
        radiance = s.y + (s.x - s.y) * smoothstep01(d.y);
    } else {
        radiance = s.y + (s.z - s.y) * smoothstep01(-d.y);
    }
    let count = u32(s.w);
    for (var i = 0u; i < count; i = i + 1u) {
        let centre = g.card_centre[i].xyz;
        let facing = dot(d, centre);
        let rad = g.card_radiance[i];
        if (facing < rad.y) {
            continue;
        }
        // Gnomonic projection onto the card's tangent plane, relative to its centre.
        let p = d / facing - centre;
        let params = g.card_params[i];
        let u = abs(dot(p, g.card_right[i].xyz)) - params.x + params.z;
        let v = abs(dot(p, g.card_up[i].xyz)) - params.y + params.z;
        let distance = length(max(vec2<f32>(u, v), vec2<f32>(0.0, 0.0))) + min(max(u, v), 0.0) - params.z;
        var coverage = 0.0;
        if (params.w > 0.0) {
            coverage = 1.0 - smoothstep01(clamp((distance + params.w) / params.w, 0.0, 1.0));
        } else if (distance <= 0.0) {
            coverage = 1.0;
        }
        radiance += rad.x * coverage;
    }
    return radiance;
}

// Cosine-convolved irradiance from the SH coefficients: E(n) = sum sh[i] * Y_i(n), l <= 4.
fn sh_irradiance(n: vec3<f32>) -> f32 {
    let x = n.x;
    let y = n.y;
    let z = n.z;
    let x2 = x * x;
    let y2 = y * y;
    let z2 = z * z;
    var e = g.sh[0].x * 0.28209479;
    e += g.sh[1].x * (0.4886025 * y);
    e += g.sh[2].x * (0.4886025 * z);
    e += g.sh[3].x * (0.4886025 * x);
    e += g.sh[4].x * (1.0925484 * x * y);
    e += g.sh[5].x * (1.0925484 * y * z);
    e += g.sh[6].x * (0.31539157 * (3.0 * z2 - 1.0));
    e += g.sh[7].x * (1.0925484 * x * z);
    e += g.sh[8].x * (0.5462742 * (x2 - y2));
    e += g.sh[9].x * (0.59004359 * y * (3.0 * x2 - y2));
    e += g.sh[10].x * (2.8906114 * x * y * z);
    e += g.sh[11].x * (0.4570458 * y * (5.0 * z2 - 1.0));
    e += g.sh[12].x * (0.37317633 * (5.0 * z2 * z - 3.0 * z));
    e += g.sh[13].x * (0.4570458 * x * (5.0 * z2 - 1.0));
    e += g.sh[14].x * (1.4453057 * z * (x2 - y2));
    e += g.sh[15].x * (0.59004359 * x * (x2 - 3.0 * y2));
    e += g.sh[16].x * (2.5033429 * x * y * (x2 - y2));
    e += g.sh[17].x * (1.7701308 * y * z * (3.0 * x2 - y2));
    e += g.sh[18].x * (0.9461747 * x * y * (7.0 * z2 - 1.0));
    e += g.sh[19].x * (0.6690465 * y * z * (7.0 * z2 - 3.0));
    e += g.sh[20].x * (0.10578555 * (35.0 * z2 * z2 - 30.0 * z2 + 3.0));
    e += g.sh[21].x * (0.6690465 * x * z * (7.0 * z2 - 3.0));
    e += g.sh[22].x * (0.47308735 * (x2 - y2) * (7.0 * z2 - 1.0));
    e += g.sh[23].x * (1.7701308 * x * z * (x2 - 3.0 * y2));
    e += g.sh[24].x * (0.62583574 * (x2 * x2 - 6.0 * x2 * y2 + y2 * y2));
    return e;
}

// ---------------------------------------------------------------------------------------------
// PBR shading (GGX direct light, SH diffuse IBL, split-sum specular IBL)
// ---------------------------------------------------------------------------------------------

fn radical_inverse_vdc(bits_in: u32) -> f32 {
    var bits = bits_in;
    bits = (bits << 16u) | (bits >> 16u);
    bits = ((bits & 0x55555555u) << 1u) | ((bits & 0xAAAAAAAAu) >> 1u);
    bits = ((bits & 0x33333333u) << 2u) | ((bits & 0xCCCCCCCCu) >> 2u);
    bits = ((bits & 0x0F0F0F0Fu) << 4u) | ((bits & 0xF0F0F0F0u) >> 4u);
    bits = ((bits & 0x00FF00FFu) << 8u) | ((bits & 0xFF00FF00u) >> 8u);
    return f32(bits) * 2.3283064365386963e-10;
}

fn hammersley(i: u32, count: u32) -> vec2<f32> {
    return vec2<f32>(f32(i) / f32(count), radical_inverse_vdc(i));
}

fn importance_sample_ggx(xi: vec2<f32>, n: vec3<f32>, roughness: f32) -> vec3<f32> {
    let a = roughness * roughness;
    let phi = 2.0 * PI * xi.x;
    let cos_theta = sqrt((1.0 - xi.y) / (1.0 + (a * a - 1.0) * xi.y));
    let sin_theta = sqrt(max(0.0, 1.0 - cos_theta * cos_theta));
    let h = vec3<f32>(sin_theta * cos(phi), sin_theta * sin(phi), cos_theta);
    let up = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(n.z) < 0.999);
    let t = normalize(cross(up, n));
    let b = cross(n, t);
    return normalize(t * h.x + b * h.y + n * h.z);
}

// Split-sum prefiltered radiance: GGX importance sampling of the analytic softbox. A per-pixel rotation
// of the sample sequence trades banding for noise; Tau's PMREM stores the same integral in mips.
fn prefiltered_radiance(n: vec3<f32>, v: vec3<f32>, roughness: f32, rotation: f32) -> f32 {
    var radiance = 0.0;
    var weight = 0.0;
    for (var i = 0u; i < SPECULAR_SAMPLES; i = i + 1u) {
        var xi = hammersley(i, SPECULAR_SAMPLES);
        xi.x = fract(xi.x + rotation);
        let h = importance_sample_ggx(xi, n, roughness);
        let l = reflect(-v, h);
        let nl = dot(n, l);
        if (nl > 0.0) {
            radiance += env_radiance(l) * nl;
            weight += nl;
        }
    }
    return radiance / max(weight, 1e-5);
}

// Karis' environment BRDF fit (scale + bias) for the split-sum second term.
fn env_brdf_approx(f0: vec3<f32>, roughness: f32, n_dot_v: f32) -> vec3<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = roughness * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * n_dot_v)) * r.x + r.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + vec3<f32>(ab.y);
}

// Cook-Torrance direct light (GGX NDF, Schlick-GGX visibility, Schlick Fresnel).
fn direct_light(
    n: vec3<f32>,
    v: vec3<f32>,
    l_in: vec3<f32>,
    radiance: vec3<f32>,
    base: vec3<f32>,
    roughness: f32,
    metalness: f32,
) -> vec3<f32> {
    let l = normalize(l_in);
    let nl = max(dot(n, l), 0.0);
    if (nl <= 0.0) {
        return vec3<f32>(0.0);
    }
    let h = normalize(v + l);
    let nv = max(dot(n, v), 1e-4);
    let nh = max(dot(n, h), 0.0);
    let vh = max(dot(v, h), 0.0);
    let a = roughness * roughness;
    let a2 = a * a;
    let d0 = nh * nh * (a2 - 1.0) + 1.0;
    let d = a2 / max(PI * d0 * d0, 1e-6);
    let k = (roughness + 1.0) * (roughness + 1.0) / 8.0;
    let vis = (nv / (nv * (1.0 - k) + k)) * (nl / (nl * (1.0 - k) + k));
    let f0 = mix(vec3<f32>(0.04), base, vec3<f32>(metalness));
    let f = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - vh, 5.0);
    let specular = d * vis * f / max(4.0 * nv * nl, 1e-4);
    let diffuse = (vec3<f32>(1.0) - f) * (1.0 - metalness) * base / PI;
    return (diffuse + specular) * radiance * nl;
}

// ---------------------------------------------------------------------------------------------
// Ground occlusion and key light self-shadow (`ground-self-shadow.ts`, `ground-occlusion.ts`)
// ---------------------------------------------------------------------------------------------

const KEY_GOLDEN_ANGLE: f32 = 2.39996;
const KEY_PHASE: f32 = 0.37;
const OCCLUSION_STRENGTH: f32 = 0.3;
const OCCLUSION_FALLOFF: f32 = 0.05;
const OCCLUSION_UPWARD: f32 = 0.45;

// One key sample's shear across the floor per unit of height (`keyLightShears` in ground-frame.ts).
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

// How far the caster stands above the fragment's own surface where sample `index` reaches `at`.
fn key_clearance(at: vec2<f32>, height: f32, slope: vec2<f32>, facing: f32, index: u32) -> f32 {
    let cols = g.key_info.y;
    let rows = g.key_info.z;
    let tile = g.key_tile.x;
    let cell = floor((at - g.key_rect.xy) / g.key_rect.zw * tile);
    let inside = cell.x >= 0.0 && cell.y >= 0.0 && cell.x < tile && cell.y < tile;
    let place = (cell + vec2<f32>(0.5)) / tile;
    let slot = vec2<f32>(f32(index % u32(cols)), floor(f32(index) / cols));
    let coords = (place + slot) / vec2<f32>(cols, rows);
    let stored = textureSampleLevel(key_atlas_tex, nearest_sampler, coords, 0.0).r;
    // The texel holds the height at its own centre; the fragment's plane followed there needs no bias.
    let drift = g.key_rect.xy + place * g.key_rect.zw - at;
    let own = max(-dot(slope, drift) / max(facing, 0.02), 0.0);
    let above = stored * g.key_atlas.z - g.key_atlas.y - height - own;
    if (inside && stored > 0.0) {
        return above;
    }
    return -g.key_atlas.z;
}

// The part of the key's light that reaches a surface point, 0 to 1.
fn key_visibility(world_pos: vec3<f32>, world_normal: vec3<f32>) -> f32 {
    let samples = u32(g.key_info.w);
    let up = g.ground_up.xyz;
    let across = g.ground_across.xyz;
    let along = g.ground_along.xyz;
    let slope = vec2<f32>(dot(world_normal, across), dot(world_normal, along));
    let rise = dot(world_normal, up);
    let texel = g.key_atlas.w;
    // Lift walls clear of the facets of the plane their smooth normal describes (wallOffset = 1).
    let point = world_pos + world_normal * (texel * (1.0 - abs(rise)));
    let height = dot(point, up) - g.key_atlas.x;
    let plan = vec2<f32>(dot(point, across), dot(point, along));
    let start = texel * 0.5;        // key.bias
    let end = start + texel * 1.0;  // key.soft

    var total = 1e-4;
    var blocked = 0.0;
    var distance = 0.0;
    for (var i = 0u; i < samples; i = i + 1u) {
        let shear = key_shear(i, samples);
        let facing = max(dot(slope, shear) + rise, 0.0);
        total += facing;
        let above = key_clearance(plan - shear * height, height, slope, facing, i);
        let weight = smoothstep(start, end, above) * facing;
        blocked += weight;
        distance += weight * above;
    }
    if (blocked <= 0.0) {
        return 1.0;
    }
    let radius = max(distance / blocked * g.key_tile.z, texel * 0.75);
    let taps = u32(g.key_tile.y);
    var shade = 0.0;
    for (var i = 0u; i < samples; i = i + 1u) {
        let shear = key_shear(i, samples);
        let facing = max(dot(slope, shear) + rise, 0.0);
        let at = plan - shear * height;
        for (var tap = 0u; tap < taps; tap = tap + 1u) {
            let turn = f32(i) * KEY_GOLDEN_ANGLE + f32(tap) * 2.0 * PI / f32(taps);
            let step = vec2<f32>(cos(turn), sin(turn)) * radius;
            shade += smoothstep(start, end, key_clearance(at + step, height, slope, facing, i)) * facing;
        }
    }
    return clamp(1.0 - shade / (total * f32(taps)), 0.0, 1.0);
}

// `GroundOcclusionNode`: darken indirect light near the floor, most on faces turned toward it.
fn ground_occlusion(world_pos: vec3<f32>, world_normal: vec3<f32>) -> f32 {
    let strength = g.ground_frame.w;
    if (strength <= 0.0) {
        return 1.0;
    }
    let up = g.ground_up.xyz;
    let height = max(dot(world_pos, up) - g.ground_params.z, 0.0);
    let falloff = max(g.ground_params.w * OCCLUSION_FALLOFF, 1e-6);
    let near = exp(-height / falloff);
    let downward = clamp(0.5 - 0.5 * dot(world_normal, up), 0.0, 1.0);
    return 1.0 - strength * near * mix(OCCLUSION_UPWARD, 1.0, downward);
}

// Per-face material from the vertex stream (PreviewMesh.face_materials, Tau face-table defaults
// when unauthored); `g.material` / `g.material2.x` carry the same defaults for reference.
fn beauty(
    normal_in: vec3<f32>,
    frag: vec2<f32>,
    base_in: vec3<f32>,
    roughness_in: f32,
    metalness_in: f32,
    world_pos: vec3<f32>,
    world_normal: vec3<f32>,
) -> vec3<f32> {
    let n = normalize(normal_in);
    let v = vec3<f32>(0.0, 0.0, 1.0);
    let base = base_in;
    let roughness = clamp(roughness_in, 0.045, 1.0);
    let metalness = clamp(metalness_in, 0.0, 1.0);
    let diffuse_color = base * (1.0 - metalness);
    let f0 = mix(vec3<f32>(0.04), base, vec3<f32>(metalness));
    let nv = max(dot(n, v), 1e-4);
    let occlusion = ground_occlusion(world_pos, world_normal);

    // Direct: camera-relative headlamp plus the flat ambient fill (both scaled by the theme factor).
    var color = direct_light(n, v, g.headlamp.xyz, vec3<f32>(g.lighting.z), base, roughness, metalness);
    color += diffuse_color * (g.lighting.x / PI) * occlusion;

    // Indirect diffuse: cosine-convolved softbox irradiance.
    color += diffuse_color * (sh_irradiance(n) / PI) * g.lighting.y * occlusion;

    // Indirect specular: split-sum with the analytic softbox.
    let rotation = fract(52.9829189 * fract(dot(frag, vec2<f32>(0.06711056, 0.00583715))));
    let r = reflect(-v, n);
    let prefiltered = prefiltered_radiance(n, v, roughness, rotation);
    let brdf = env_brdf_approx(f0, roughness, nv);
    color += vec3<f32>(prefiltered) * brdf * g.lighting.y * occlusion;

    // World-fixed key light: a soft area light whose visibility comes from the baked height atlas.
    if (g.key_info.x > 0.5 && g.key_dir.w > 0.0) {
        let key_world = g.key_dir.xyz;
        if (dot(world_normal, key_world) > 0.0) {
            let visibility = key_visibility(world_pos, world_normal);
            color += direct_light(n, v, rotate(key_world), vec3<f32>(g.key_dir.w * visibility), base, roughness, metalness);
        }
    }
    return color;
}

// Octahedral view-normal encoding into two UNORM channels (`encodeAoNormal` in `ao-normal.ts`).
// The cleared normal attachment is zero, so every geometric normal is kept in 1/255..1.
fn encode_ao_normal(n: vec3<f32>) -> vec2<f32> {
    let projected = n / max(abs(n.x) + abs(n.y) + abs(n.z), 0.000001);
    let signs = vec2<f32>(select(-1.0, 1.0, projected.x >= 0.0), select(-1.0, 1.0, projected.y >= 0.0));
    let folded = (vec2<f32>(1.0) - abs(projected.yx)) * signs;
    let xy = select(folded, projected.xy, projected.z >= 0.0);
    return (xy * 0.5 + 0.5) * (254.0 / 255.0) + 1.0 / 255.0;
}

struct SceneOut {
    @location(0) color: vec4<f32>,
    @location(1) normal: vec4<f32>,
}

@fragment fn shade(input: Out) -> SceneOut {
    let lit = beauty(
        input.normal,
        input.position.xy,
        input.base_color,
        input.roughness,
        input.metalness,
        input.world_pos,
        input.world_normal,
    );
    // Live surfaces are never tinted for selection in Tau: selection emphasis is drawn on the
    // component's edges (yellow) after AA. `input.selected` stays available for overlays.
    let view_normal = normalize(input.normal);
    let encoded = encode_ao_normal(view_normal);
    return SceneOut(vec4<f32>(lit, 1.0), vec4<f32>(encoded, 0.0, 1.0));
}

// ---------------------------------------------------------------------------------------------
// Backdrop gradient (`ground/backdrop.ts`): four display-sRGB stops, dithered in 8-bit steps
// ---------------------------------------------------------------------------------------------

struct BackdropOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex fn vs_backdrop(@builtin(vertex_index) index: u32) -> BackdropOut {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let xy = corners[index];
    return BackdropOut(vec4<f32>(xy, 0.0, 1.0), vec2<f32>(xy.x * 0.5 + 0.5, 0.5 - xy.y * 0.5));
}

fn pixel_noise(frag: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(frag, vec2<f32>(0.06711056, 0.00583715))));
}

fn span(y: f32, start: f32, end: f32) -> f32 {
    return clamp((y - start) / max(end - start, 1e-6), 0.0, 1.0);
}

// The undithered display-sRGB backdrop colour at a screen uv (top = 0, bottom = 1).
fn backdrop_display(uv: vec2<f32>) -> vec3<f32> {
    let y = uv.y;
    let p = g.backdrop_positions;
    var value = g.backdrop_colors[0].rgb;
    value = mix(value, g.backdrop_colors[1].rgb, span(y, p.x, p.y));
    value = mix(value, g.backdrop_colors[2].rgb, span(y, p.y, p.z));
    value = mix(value, g.backdrop_colors[3].rgb, span(y, p.z, p.w));
    return clamp(value, vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment fn backdrop(input: BackdropOut) -> @location(0) vec4<f32> {
    var value = backdrop_display(input.uv);
    value += vec3<f32>((pixel_noise(input.position.xy) - 0.5) * g.backdrop_params.x / 255.0);
    let clamped = clamp(value, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(srgb_eotf3(clamped), 1.0);
}

// ---------------------------------------------------------------------------------------------
// Ground composite (`ground-shadow-composite.ts`): floor light, area shadow, contact seam
// ---------------------------------------------------------------------------------------------

struct GroundOut {
    @builtin(position) position: vec4<f32>,
    @location(0) world: vec3<f32>,
}

@vertex fn vs_ground(@location(0) p: vec3<f32>) -> GroundOut {
    return GroundOut(project(p, 0.0), p);
}

fn srgb_eotf3(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(srgb_to_linear_channel(c.x), srgb_to_linear_channel(c.y), srgb_to_linear_channel(c.z));
}

fn luminance3(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn ground_edge(uv: vec2<f32>) -> f32 {
    let offset = abs(uv - vec2<f32>(0.5)) * 2.0;
    return 1.0 - smoothstep(0.85, 1.0, max(offset.x, offset.y));
}

@fragment fn ground_composite(input: GroundOut) -> @location(0) vec4<f32> {
    let local = input.world - g.ground_center.xyz;
    let up = g.ground_up.xyz;
    var to_eye = normalize(g.eye.xyz);
    if (g.eye.w > 0.5) {
        to_eye = normalize(g.eye.xyz - input.world);
    }
    let facing = abs(dot(to_eye, up));
    // Fade the floor out as the view grazes it (grazingFade shadow [0.03, 0.2], light [0.08, 0.5]).
    let grazing = smoothstep(0.03, 0.2, facing);
    let light_grazing = smoothstep(0.08, 0.5, facing);
    let across = g.ground_across.xyz;
    let along = g.ground_along.xyz;
    let point = vec2<f32>(dot(local, across), dot(local, along));
    let sides = vec2<f32>(g.ground_across.w, g.ground_along.w);
    let half_extents = vec2<f32>(g.ground_up.w, g.ground_params.x);
    let fade = g.ground_opacity.w;

    let area_uv = point / sides.x + 0.5;
    var area = max(textureSampleLevel(area_tex, linear_sampler, area_uv, 0.0).a, 0.0);
    area = area * mix(0.8, 1.0, area);
    area = area * ground_edge(area_uv);
    area = pow(area, g.ground_tint.w) * g.ground_opacity.x * fade * grazing;

    // The seam was seen from below, so its `u` runs against `across`.
    let contact_uv = vec2<f32>(-point.x, point.y) / sides.y + 0.5;
    var contact = max(textureSampleLevel(contact_tex, linear_sampler, contact_uv, 0.0).a, 0.0);
    contact = contact * ground_edge(contact_uv) * g.ground_opacity.y * fade * grazing;

    // Distance outside the footprint's rounded rectangle, for the floor light.
    let radius = min(half_extents.x, half_extents.y);
    let outside = abs(point) - half_extents + radius;
    let distance = max(
        length(max(outside, vec2<f32>(0.0, 0.0))) + min(max(outside.x, outside.y), 0.0) - radius,
        0.0,
    );
    let light = g.ground_opacity.z * exp(-pow(distance / max(g.ground_params.y, 1e-6), 2.0)) * fade * light_grazing;

    let behind = backdrop_display(input.position.xy / g.viewport.xy);
    let shadow = g.ground_tint.rgb;
    let lit = g.ground_light.rgb;
    let shaded = mix(mix(mix(behind, lit, light), shadow, area), shadow, contact)
        + vec3<f32>((pixel_noise(input.position.xy) - 0.5) / 255.0);

    // Hand the display-space result to the linear framebuffer: one colour (the shadow's when it
    // darkens, the light's when it brightens) and the alpha that lands on the target over the backdrop.
    let behind_linear = luminance3(srgb_eotf3(behind));
    let target_linear = luminance3(srgb_eotf3(clamp(shaded, vec3<f32>(0.0), vec3<f32>(1.0))));
    let shadow_linear = srgb_eotf3(shadow);
    let light_linear = srgb_eotf3(lit);
    let darkens = target_linear < behind_linear;
    var alpha = 0.0;
    if (darkens) {
        alpha = (behind_linear - target_linear) / max(behind_linear - luminance3(shadow_linear), 1e-5);
    } else {
        alpha = (target_linear - behind_linear) / max(luminance3(light_linear) - behind_linear, 1e-5);
    }
    alpha = clamp(alpha, 0.0, 1.0);
    if (alpha <= 0.0) {
        discard;
    }
    return vec4<f32>(select(light_linear, shadow_linear, darkens), alpha);
}
