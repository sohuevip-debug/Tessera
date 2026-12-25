// Tessera post-processing chain on wgpu, ported from Tau's WebGPU post-processing graph:
//   scene pass (cad.wgsl: linear radiance + view normal + forward depth)
//   -> GTAO half-res (gtao-node.ts with XeGTAO smooth falloff)
//   -> AO denoise half-res (ao-denoise.ts visibility)
//   -> AO upsample + Neutral tone mapping + display-stage AO (ao-denoise.ts upsample)
//   -> viewport FXAA (fxaa.ts, linear tone-mapped input)
//   -> grid overlay (infinite-grid-material.node.ts) + 1 CSS px fat edges (gltf-edges.ts)
//   -> present (linear -> sRGB target).
//
// All off-screen colour targets are linear Rgba16Float; the normal attachment is Rgba8Unorm and the
// scene depth is Depth32Float in the forward [0, 1] convention (>= 1 is background).
//
// One group(0) layout serves every off-screen pass. A pass that renders into one of the bound
// textures binds a 1x1 dummy in its place, so no subresource is an attachment and a binding at the
// same time. Present reads the final image through group(1).

struct PostGlobals {
    center: vec4<f32>,
    rotation: vec4<f32>,
    projection: vec4<f32>,
    pan: vec4<f32>,
    viewport: vec4<f32>,        // physical width, height, 1/width, 1/height
    viewport_css: vec4<f32>,    // CSS width, height, dpr, reserved
    lighting: vec4<f32>,        // exposure, reserved, reserved, reserved
    ao_params: vec4<f32>,       // world radius, depth phi, gtao intensity, distance falloff
    ao_meta: vec4<f32>,         // enabled, display mode (0 combined, 1 ao, 2 no-ao), composite stage (0 scene, 1 display), resolution scale
    grid_params: vec4<f32>,     // small size, large size, small thickness, large thickness
    grid_params2: vec4<f32>,    // line opacity, fade start, fade end, grid distance
    grid_center: vec4<f32>,     // centre x, centre y, plane offset, alpha threshold
    grid_phase: vec4<f32>,      // small phase x/y, large phase x/y
    grid_tint: vec4<f32>,       // linear tint rgb, active
    edge_base: vec4<f32>,       // linear rgb, width CSS px
    edge_selected: vec4<f32>,   // linear rgb, width CSS px
    backdrop_colors: array<vec4<f32>, 4>,
    backdrop_positions: vec4<f32>,
    depth: vec4<f32>,           // forward depth scale, near, far, grid visible
};

@group(0) @binding(0) var<uniform> g: PostGlobals;
@group(0) @binding(1) var scene_color_tex: texture_2d<f32>;
@group(0) @binding(2) var scene_depth_tex: texture_depth_2d;
@group(0) @binding(3) var scene_normal_tex: texture_2d<f32>;
@group(0) @binding(4) var ao_raw_tex: texture_2d<f32>;
@group(0) @binding(5) var ao_filtered_tex: texture_2d<f32>;
@group(0) @binding(6) var composed_tex: texture_2d<f32>;
@group(0) @binding(7) var noise_tex: texture_2d<f32>;
@group(0) @binding(8) var linear_sampler: sampler;

const PI: f32 = 3.141592653589793;
const AO_SAMPLES: u32 = 16u;
const AO_NOISE_SIZE: f32 = 5.0;

// ---------------------------------------------------------------------------------------------
// Shared camera / colour helpers
// ---------------------------------------------------------------------------------------------

fn rotate(p: vec3<f32>, r: vec4<f32>) -> vec3<f32> {
    let x = p.y * r.x - p.x * r.y;
    let y = p.x * r.x + p.y * r.y;
    return vec3<f32>(x, p.z * r.w - y * r.z, y * r.w + p.z * r.z);
}

fn project_post(p: vec3<f32>, bias: f32) -> vec4<f32> {
    let q = rotate(p - g.center.xyz, g.rotation);
    let w = 1.0 - q.z * g.projection.w;
    return vec4<f32>(
        q.x * g.projection.x + g.pan.x * w,
        q.y * g.projection.y + g.pan.y * w,
        g.projection.z * w - q.z * g.depth.x - bias * w,
        w,
    );
}

// Project a point that is already in view space (`view_from_depth` output + world-unit offsets).
// `project_post` expects a world position and applies the camera rotation, so it must not be used
// here; doing so sampled unrelated pixels and produced noisy/blobby occlusion on flat faces.
fn project_view(v: vec3<f32>) -> vec4<f32> {
    let w = 1.0 - v.z * g.projection.w;
    return vec4<f32>(
        v.x * g.projection.x + g.pan.x * w,
        v.y * g.projection.y + g.pan.y * w,
        g.projection.z * w - v.z * g.depth.x,
        w,
    );
}

fn view_from_depth(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc_x = uv.x * 2.0 - 1.0;
    let ndc_y = 1.0 - uv.y * 2.0;
    let depth_constant = g.projection.z;
    let depth_scale = max(g.depth.x, 1e-12);
    let w = 1.0 / (1.0 + (depth_constant - depth) * g.projection.w / depth_scale);
    return vec3<f32>(
        (ndc_x - g.pan.x) * w / max(g.projection.x, 1e-12),
        (ndc_y - g.pan.y) * w / max(g.projection.y, 1e-12),
        (depth_constant - depth) * w / depth_scale,
    );
}

fn srgb_to_linear_channel(c_in: f32) -> f32 {
    let c = clamp(c_in, 0.0, 1.0);
    if (c <= 0.04045) {
        return c / 12.92;
    }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn linear_to_srgb_channel(c_in: f32) -> f32 {
    let c = clamp(c_in, 0.0, 1.0);
    if (c <= 0.0031308) {
        return 12.92 * c;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

fn srgb_eotf3(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(srgb_to_linear_channel(c.x), srgb_to_linear_channel(c.y), srgb_to_linear_channel(c.z));
}

fn srgb_oetf3(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(linear_to_srgb_channel(c.x), linear_to_srgb_channel(c.y), linear_to_srgb_channel(c.z));
}

// Khronos PBR Neutral (Three.js `NeutralToneMapping`), exposure applied first.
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

fn backdrop_display(uv: vec2<f32>) -> vec3<f32> {
    let y = uv.y;
    let p = g.backdrop_positions;
    var value = g.backdrop_colors[0].rgb;
    value = mix(value, g.backdrop_colors[1].rgb, clamp((y - p.x) / max(p.y - p.x, 1e-6), 0.0, 1.0));
    value = mix(value, g.backdrop_colors[2].rgb, clamp((y - p.y) / max(p.z - p.y, 1e-6), 0.0, 1.0));
    value = mix(value, g.backdrop_colors[3].rgb, clamp((y - p.z) / max(p.w - p.z, 1e-6), 0.0, 1.0));
    return clamp(value, vec3<f32>(0.0), vec3<f32>(1.0));
}

struct FullscreenOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex fn vs_fullscreen(@builtin(vertex_index) index: u32) -> FullscreenOut {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let xy = corners[index];
    return FullscreenOut(vec4<f32>(xy, 0.0, 1.0), vec2<f32>(xy.x * 0.5 + 0.5, 0.5 - xy.y * 0.5));
}

fn scene_dims() -> vec2<f32> {
    return vec2<f32>(textureDimensions(scene_depth_tex));
}

fn ao_dims() -> vec2<f32> {
    return max(vec2<f32>(1.0), ceil(scene_dims() * g.ao_meta.w));
}

fn clamp_pixel(pixel: vec2<f32>, dims: vec2<f32>) -> vec2<i32> {
    return vec2<i32>(clamp(pixel, vec2<f32>(0.0), dims - vec2<f32>(1.0)));
}

fn depth_at(uv: vec2<f32>) -> f32 {
    let dims = scene_dims();
    let pixel = clamp_pixel(floor(uv * dims), dims);
    return textureLoad(scene_depth_tex, pixel, 0);
}

fn decode_ao_normal(encoded: vec2<f32>) -> vec3<f32> {
    if (encoded.x == 0.0 && encoded.y == 0.0) {
        return vec3<f32>(-1.0, -1.0, -1.0);
    }
    let xy = (encoded * 255.0 - 1.0) / 254.0 * 2.0 - 1.0;
    let normal = vec3<f32>(xy, 1.0 - abs(xy.x) - abs(xy.y));
    let fold = max(-normal.z, 0.0);
    let decoded = vec3<f32>(
        normal.x + select(fold, -fold, normal.x >= 0.0),
        normal.y + select(fold, -fold, normal.y >= 0.0),
        normal.z,
    );
    return normalize(decoded);
}

fn normal_at(uv: vec2<f32>) -> vec3<f32> {
    let dims = scene_dims();
    let pixel = clamp_pixel(floor(uv * dims), dims);
    return decode_ao_normal(textureLoad(scene_normal_tex, pixel, 0).rg);
}

fn ao_at(uv: vec2<f32>) -> f32 {
    let dims = ao_dims();
    let pixel = clamp_pixel(floor(uv * dims), dims);
    return textureLoad(ao_raw_tex, pixel, 0).r;
}

fn filtered_ao_at(uv: vec2<f32>) -> f32 {
    let dims = ao_dims();
    let pixel = clamp_pixel(floor(uv * dims), dims);
    return textureLoad(ao_filtered_tex, pixel, 0).r;
}

// ---------------------------------------------------------------------------------------------
// GTAO (`gtao-node.ts` with XeGTAO smooth 3D-distance falloff)
// ---------------------------------------------------------------------------------------------

fn raise_horizon(cos_horizon: f32, tangent_cos: f32, view_delta: vec3<f32>, view_dir: vec3<f32>, j: f32) -> f32 {
    let sample_distance = max(length(view_delta), 1e-9);
    let falloff_mul = -1.0 / (g.ao_params.x * 22.0 * 0.8);
    let falloff_add = 1.0 / 0.8;
    let weight = clamp(sample_distance * falloff_mul + falloff_add, 0.0, 1.0);
    let sample_cos = mix(tangent_cos, dot(view_dir, view_delta / sample_distance), weight);
    let step_falloff = mix(1.0, 2.0 / (j + 2.0), g.ao_params.w);
    return cos_horizon + max(0.0, (sample_cos - cos_horizon) * step_falloff);
}

fn march_horizon(view_position: vec3<f32>, offset: vec3<f32>, view_dir: vec3<f32>, tangent_cos: f32, cos_horizon: f32, j: f32) -> f32 {
    let clip = project_view(view_position + offset);
    let uv = vec2<f32>(clip.x / clip.w * 0.5 + 0.5, 0.5 - clip.y / clip.w * 0.5);
    let sample_depth = depth_at(uv);
    let sample_view = view_from_depth(uv, sample_depth);
    return raise_horizon(cos_horizon, tangent_cos, sample_view - view_position, view_dir, j);
}

@fragment fn fs_gtao(input: FullscreenOut) -> @location(0) vec4<f32> {
    // Tau's composition uses the upsample only while `scale > 0`; with a zero exponent the
    // visibility is 1 everywhere, so skip the trace entirely.
    if (g.ao_meta.x < 0.5 || g.ao_params.z <= 0.0) {
        return vec4<f32>(1.0, 0.0, 0.0, 1.0);
    }
    let dims = ao_dims();
    let uv = (floor(input.position.xy) + 0.5) / dims;
    let depth = depth_at(uv);
    if (depth >= 1.0) {
        return vec4<f32>(1.0, 0.0, 0.0, 1.0);
    }
    let view_position = view_from_depth(uv, depth);
    let view_normal = normal_at(uv);
    let radius = g.ao_params.x;

    let noise_uv = vec2<f32>(uv.x, 1.0 - uv.y) * (dims / vec2<f32>(AO_NOISE_SIZE, AO_NOISE_SIZE));
    let noise_pixel = vec2<i32>(floor(noise_uv)) % vec2<i32>(5, 5);
    let noise_texel = textureLoad(noise_tex, noise_pixel, 0);
    let random_vec = noise_texel.xyz * 2.0 - 1.0;
    let tangent = normalize(vec3<f32>(random_vec.xy, 0.0));
    let bitangent = vec3<f32>(-tangent.y, tangent.x, 0.0);
    let step_scale = 0.5 + 0.5 * noise_texel.w;

    let directions = 3u;
    let steps = (AO_SAMPLES + directions - 1u) / directions;
    // The view-space camera sits at (0, 0, 1/projection.w) for perspective (Tessera's view space is
    // centred on the orbit target, not on the eye); orthographic looks along -Z from infinity.
    let eye_view = vec3<f32>(0.0, 0.0, 1.0 / max(g.projection.w, 1e-9));
    let view_dir = select(normalize(eye_view - view_position), vec3<f32>(0.0, 0.0, 1.0), g.projection.w <= 1e-9);

    var ao = 0.0;
    for (var i = 0u; i < directions; i = i + 1u) {
        let angle = (f32(i) / f32(directions)) * PI;
        let direction = normalize(tangent * cos(angle) + bitangent * sin(angle));
        let slice_bitangent = normalize(cross(direction, view_dir));
        let slice_tangent = cross(slice_bitangent, view_dir);
        let normal_in_slice = normalize(view_normal - dot(view_normal, slice_bitangent) * slice_bitangent);
        let tangent_to_normal = cross(normal_in_slice, slice_bitangent);
        let cos_tangent = dot(view_dir, tangent_to_normal);
        var cos_x = cos_tangent;
        var cos_y = dot(view_dir, -tangent_to_normal);

        for (var j = 0u; j < steps; j = j + 1u) {
            let step_distance = pow((f32(j) + 1.0) / f32(steps), 1.0);
            let sample_offset = direction * radius * step_scale * step_distance;
            cos_x = march_horizon(view_position, sample_offset, view_dir, cos_tangent, cos_x, f32(j));
            cos_y = march_horizon(view_position, -sample_offset, view_dir, -cos_tangent, cos_y, f32(j));
        }

        let sin_x = sqrt(max(1.0 - cos_x * cos_x, 0.0));
        let sin_y = sqrt(max(1.0 - cos_y * cos_y, 0.0));
        let acos_x = acos(clamp(cos_x, -1.0, 1.0));
        let acos_y = acos(clamp(cos_y, -1.0, 1.0));
        let nx = dot(normal_in_slice, slice_tangent);
        let ny = dot(normal_in_slice, view_dir);
        let nxb = 0.5 * ((acos_y - acos_x) + (sin_x * cos_x - sin_y * cos_y));
        let nyb = 0.5 * (2.0 - cos_x * cos_x - cos_y * cos_y);
        ao += nx * nxb + ny * nyb;
    }
    ao = clamp(ao / f32(directions), 0.0, 1.0);
    ao = pow(ao, g.ao_params.z);
    return vec4<f32>(ao, 0.0, 0.0, 1.0);
}

// ---------------------------------------------------------------------------------------------
// AO denoise (`createAoDenoise.visibility` in `ao-denoise.ts`)
// ---------------------------------------------------------------------------------------------

@fragment fn fs_ao_denoise(input: FullscreenOut) -> @location(0) vec4<f32> {
    if (g.ao_meta.x < 0.5) {
        return vec4<f32>(1.0, 0.0, 0.0, 1.0);
    }
    let dims = ao_dims();
    let uv = (floor(input.position.xy) + 0.5) / dims;
    let center_depth = depth_at(uv);
    if (center_depth >= 1.0) {
        return vec4<f32>(1.0, 0.0, 0.0, 1.0);
    }
    let center_position = view_from_depth(uv, center_depth);
    let center_normal = normal_at(uv);
    let step = 1.0 / dims;
    let depth_phi = max(g.ao_params.y, 1e-9);
    var sum = 0.0;
    var weight_sum = 0.0;
    for (var y = -2; y <= 2; y = y + 1) {
        for (var x = -2; x <= 2; x = x + 1) {
            if ((x + y) % 2 != 0) {
                continue;
            }
            let neighbor_uv = uv + vec2<f32>(f32(x), f32(y)) * step;
            let neighbor_depth = depth_at(neighbor_uv);
            let neighbor_position = view_from_depth(neighbor_uv, neighbor_depth);
            let neighbor_normal = normal_at(neighbor_uv);
            let plane_distance = abs(dot(center_position - neighbor_position, center_normal));
            let depth_weight = max(1.0 - plane_distance / depth_phi, 0.0);
            let normal_weight = pow(max(dot(center_normal, neighbor_normal), 0.0), 8.0);
            let weight = depth_weight * normal_weight;
            let value = ao_at(neighbor_uv);
            sum += value * weight;
            weight_sum += weight;
        }
    }
    var result = ao_at(uv);
    if (weight_sum > 0.0) {
        result = sum / max(weight_sum, 0.0001);
    }
    return vec4<f32>(result, 0.0, 0.0, 1.0);
}

// ---------------------------------------------------------------------------------------------
// AO upsample + Neutral tone mapping + AO composite stage
// ---------------------------------------------------------------------------------------------

fn ao_upsample(uv: vec2<f32>) -> f32 {
    let center_depth = depth_at(uv);
    if (center_depth >= 1.0) {
        return 1.0;
    }
    let dims = ao_dims();
    let texel = uv * dims - 0.5;
    let base = floor(texel);
    let fraction = texel - base;
    let center_position = view_from_depth(uv, center_depth);
    let center_normal = normal_at(uv);
    let depth_phi = max(g.ao_params.y, 1e-9);
    var sum = 0.0;
    var weight_sum = 0.0;
    var nearest_distance = 1e30;
    var nearest = 1.0;
    for (var y = 0; y < 2; y = y + 1) {
        for (var x = 0; x < 2; x = x + 1) {
            let neighbor_uv = (base + vec2<f32>(f32(x) + 0.5, f32(y) + 0.5)) / dims;
            let neighbor_normal = normal_at(neighbor_uv);
            let agreement = dot(center_normal, neighbor_normal);
            let value = filtered_ao_at(neighbor_uv);
            let neighbor_depth = depth_at(neighbor_uv);
            let neighbor_position = view_from_depth(neighbor_uv, neighbor_depth);
            let distance = abs(dot(center_position - neighbor_position, center_normal));
            let depth_weight = max(1.0 - distance / depth_phi, 0.0);
            if (distance < nearest_distance) {
                nearest_distance = distance;
                nearest = value;
            }
            let normal_weight = pow(max(agreement, 0.0), 8.0);
            let bilinear = select(1.0 - fraction.x, fraction.x, x == 1) * select(1.0 - fraction.y, fraction.y, y == 1);
            let weight = depth_weight * normal_weight * bilinear;
            sum += value * weight;
            weight_sum += weight;
        }
    }
    var filtered = nearest;
    if (weight_sum > 0.0) {
        filtered = sum / max(weight_sum, 0.0001);
    }
    // GTAO's horizon search is undefined for a face seen edge-on: fade AO out there.
    let ray = normalize(view_from_depth(uv, 0.75) - view_from_depth(uv, 0.25));
    let facing = abs(dot(center_normal, ray));
    let grazing = smoothstep(0.03, 0.12, facing);
    return mix(1.0, filtered, grazing);
}

@fragment fn fs_composite(input: FullscreenOut) -> @location(0) vec4<f32> {
    let dims = scene_dims();
    let uv = (floor(input.position.xy) + 0.5) / dims;
    let pixel = vec2<i32>(floor(input.position.xy));
    let scene = textureLoad(scene_color_tex, pixel, 0).rgb;
    let ao_on = g.ao_meta.x > 0.5;
    let display_mode = g.ao_meta.y;
    let stage = g.ao_meta.z;
    var visibility = 1.0;
    if (ao_on && g.ao_params.z > 0.0) {
        visibility = ao_upsample(uv);
    }
    if (display_mode > 0.5 && display_mode < 1.5) {
        return vec4<f32>(vec3<f32>(visibility), 1.0);
    }
    if (display_mode > 1.5) {
        visibility = 1.0;
    }
    let before = select(1.0, visibility, stage < 0.5);
    let after = select(1.0, visibility, stage >= 0.5);
    var tone = neutral_tonemap(scene * before, g.lighting.x) * after;
    // Tau's `createPageBackground`: where the scene pass kept its clear depth (no opaque surface), the
    // page backdrop is shown exactly as the page paints it instead of tone-mapped. Anything blended
    // there without depth (the ground composite) survives as the offset from the tone-mapped backdrop.
    let clear_depth = textureLoad(scene_depth_tex, pixel, 0);
    if (clear_depth >= 1.0) {
        let shown = srgb_eotf3(backdrop_display(uv));
        let drawn = neutral_tonemap(shown, g.lighting.x);
        tone = tone - drawn + shown;
    }
    return vec4<f32>(tone, 1.0);
}

// ---------------------------------------------------------------------------------------------
// Viewport FXAA (`createViewportFxaa` in `fxaa.ts`, six search steps)
// ---------------------------------------------------------------------------------------------

fn fxaa_sample(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(composed_tex, linear_sampler, uv, 0.0).rgb;
}

fn fxaa_luma(uv: vec2<f32>) -> f32 {
    return dot(fxaa_sample(uv), vec3<f32>(0.2126, 0.7152, 0.0722));
}

@fragment fn fs_fxaa(input: FullscreenOut) -> @location(0) vec4<f32> {
    let dims = vec2<f32>(textureDimensions(composed_tex));
    let uv = input.uv;
    let texel = vec2<f32>(1.0) / dims;
    let color = fxaa_sample(uv);
    let center = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
    let down = fxaa_luma(uv + texel * vec2<f32>(0.0, -1.0));
    let up = fxaa_luma(uv + texel * vec2<f32>(0.0, 1.0));
    let left = fxaa_luma(uv + texel * vec2<f32>(-1.0, 0.0));
    let right = fxaa_luma(uv + texel * vec2<f32>(1.0, 0.0));
    let highest = max(max(center, down), max(max(up, left), right));
    let lowest = min(min(center, down), min(min(up, left), right));
    let range = highest - lowest;
    var result = color;
    if (range >= max(0.0312, highest * 0.125)) {
        let down_left = fxaa_luma(uv + texel * vec2<f32>(-1.0, -1.0));
        let down_right = fxaa_luma(uv + texel * vec2<f32>(1.0, -1.0));
        let up_left = fxaa_luma(uv + texel * vec2<f32>(-1.0, 1.0));
        let up_right = fxaa_luma(uv + texel * vec2<f32>(1.0, 1.0));
        let down_up = down + up;
        let left_right = left + right;
        let left_corners = down_left + up_left;
        let right_corners = down_right + up_right;
        let horizontal = abs(left_corners - left * 2.0)
            + abs(down_up - center * 2.0) * 2.0
            + abs(right_corners - right * 2.0);
        let vertical = abs(up_right + up_left - up * 2.0)
            + abs(left_right - center * 2.0) * 2.0
            + abs(down_left + down_right - down * 2.0);
        let is_horizontal = horizontal >= vertical;
        let first = select(left, down, is_horizontal);
        let second = select(right, up, is_horizontal);
        let gradient1 = abs(first - center);
        let gradient2 = abs(second - center);
        let first_steepest = gradient1 >= gradient2;
        let step = select(texel.x, texel.y, is_horizontal) * select(1.0, -1.0, first_steepest);
        let average = (select(second, first, first_steepest) + center) * 0.5;
        let threshold = max(gradient1, gradient2) * 0.25;
        let perpendicular = select(vec2<f32>(step, 0.0), vec2<f32>(0.0, step), is_horizontal);
        let along = select(vec2<f32>(0.0, texel.y), vec2<f32>(texel.x, 0.0), is_horizontal);
        let edge_uv = uv + perpendicular * 0.5;
        var uv1 = edge_uv - along;
        var uv2 = edge_uv + along;
        var end1 = fxaa_luma(uv1) - average;
        var end2 = fxaa_luma(uv2) - average;
        var reached1 = abs(end1) >= threshold;
        var reached2 = abs(end2) >= threshold;
        if (!reached1) {
            uv1 = uv1 - along;
        }
        if (!reached2) {
            uv2 = uv2 + along;
        }
        for (var i = 2u; i < 6u; i = i + 1u) {
            if (reached1 && reached2) {
                break;
            }
            if (!reached1) {
                end1 = fxaa_luma(uv1) - average;
            }
            if (!reached2) {
                end2 = fxaa_luma(uv2) - average;
            }
            reached1 = abs(end1) >= threshold;
            reached2 = abs(end2) >= threshold;
            var quality = 8.0;
            if (i == 2u) {
                quality = 1.5;
            } else if (i == 3u) {
                quality = 2.0;
            } else if (i == 4u) {
                quality = 4.0;
            }
            if (!reached1) {
                uv1 = uv1 - along * quality;
            }
            if (!reached2) {
                uv2 = uv2 + along * quality;
            }
        }
        let distance1 = select(uv.y - uv1.y, uv.x - uv1.x, is_horizontal);
        let distance2 = select(uv2.y - uv.y, uv2.x - uv.x, is_horizontal);
        let end = select(end2, end1, distance1 < distance2);
        let correct = (end < 0.0) != (center < average);
        var edge_offset = 0.0;
        if (correct) {
            edge_offset = 0.5 - min(distance1, distance2) / (distance1 + distance2);
        }
        let neighborhood = (down_up + left_right) * 2.0 + left_corners + right_corners;
        let neighborhood_avg = neighborhood / 12.0;
        let subpixel = clamp(abs(neighborhood_avg - center) / range, 0.0, 1.0);
        let subpixel_curve = subpixel * subpixel * (3.0 - subpixel * 2.0);
        let offset = max(edge_offset, subpixel_curve * subpixel_curve * 0.75);
        result = fxaa_sample(uv + perpendicular * offset);
    }
    return vec4<f32>(result, 1.0);
}

// ---------------------------------------------------------------------------------------------
// Grid overlay (`infinite-grid-material.node.ts`): Y-up XZ plane, Pristine Grid
// ---------------------------------------------------------------------------------------------

fn grid_smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (abs(edge1 - edge0) < 1e-12) {
        return select(0.0, 1.0, x >= edge0);
    }
    let t = clamp((x - edge0) / (edge1 - edge0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn pristine_grid(uv: vec2<f32>, uv_deriv: vec2<f32>, thickness: f32) -> f32 {
    let target_width = clamp(uv_deriv * thickness, vec2<f32>(0.0), vec2<f32>(1.0));
    let draw_width = clamp(target_width, uv_deriv, vec2<f32>(0.5));
    let line_aa = max(uv_deriv, vec2<f32>(1e-6)) * 1.5;
    let grid_uv = vec2<f32>(1.0) - abs(fract(uv) * 2.0 - vec2<f32>(1.0));
    var axes = vec2<f32>(
        1.0 - grid_smoothstep(draw_width.x - line_aa.x, draw_width.x + line_aa.x, grid_uv.x),
        1.0 - grid_smoothstep(draw_width.y - line_aa.y, draw_width.y + line_aa.y, grid_uv.y),
    );
    axes = axes * clamp(target_width / max(draw_width, vec2<f32>(1e-9)), vec2<f32>(0.0), vec2<f32>(1.0));
    let deriv_scale = max(uv_deriv.x, uv_deriv.y);
    let line_blend = clamp(deriv_scale * 2.0 - 1.0, 0.0, 1.0);
    axes = mix(axes, target_width, vec2<f32>(line_blend));
    return mix(axes.x, 1.0, axes.y);
}

struct GridOut {
    @builtin(position) position: vec4<f32>,
    @location(0) plane_pos: vec2<f32>,
    @location(1) proxy_pos: vec2<f32>,
};

@vertex fn vs_grid(@builtin(vertex_index) index: u32) -> GridOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, 1.0),
    );
    let local = corners[index];
    let plane_pos = g.grid_center.xy + local * g.grid_params2.w;
    // Z-up grid plane XY at `plane_offset` (Tessera's stage is Z-up: the floor is z = 0).
    let world = vec3<f32>(plane_pos.x, plane_pos.y, g.grid_center.z);
    let clip = project_post(world, 0.0);
    return GridOut(clip, plane_pos, local);
}

@fragment fn fs_grid(input: GridOut) -> @location(0) vec4<f32> {
    if (g.depth.w < 0.5) {
        return vec4<f32>(0.0);
    }
    let small_size = g.grid_params.x;
    let large_size = g.grid_params.y;
    let uv_small = input.plane_pos / small_size + g.grid_phase.xy;
    let uv_large = input.plane_pos / large_size + g.grid_phase.zw;
    let plane_ddx = dpdx(input.plane_pos);
    let plane_ddy = dpdy(input.plane_pos);
    let derivatives = vec2<f32>(length(vec2<f32>(plane_ddx.x, plane_ddy.x)), length(vec2<f32>(plane_ddx.y, plane_ddy.y)));
    let grid_small = pristine_grid(uv_small, derivatives / small_size, g.grid_params.z);
    let grid_large = pristine_grid(uv_large, derivatives / large_size, g.grid_params.w);
    let combined = mix(grid_small, 1.0, grid_large);
    let radial = length(input.proxy_pos);
    let fade = 1.0 - smoothstep(g.grid_params2.y, g.grid_params2.z, radial);
    let alpha = combined * fade * g.grid_params2.x;
    if (alpha < g.grid_center.w) {
        discard;
    }
    // Tau's WebGPU grid writes the colour whose linear blend lands where the sRGB-space blend over
    // the page would, so the grid matches a gamma-space composite over the backdrop gradient.
    let page_uv = input.position.xy / g.viewport.xy;
    let page_linear = srgb_eotf3(backdrop_display(page_uv));
    let tint = g.grid_tint.rgb;
    let srgb_blend = srgb_eotf3(mix(srgb_oetf3(page_linear), srgb_oetf3(tint), alpha));
    let over_page = max((srgb_blend - page_linear * (1.0 - alpha)) / max(alpha, 1e-5), vec3<f32>(0.0));
    let color = mix(tint, over_page, g.grid_tint.w);
    return vec4<f32>(color, alpha);
}

// ---------------------------------------------------------------------------------------------
// Fat characteristic edges (`gltf-edges.ts`): 1 CSS px quads expanded in screen space
// ---------------------------------------------------------------------------------------------

struct EdgeOut {
    @builtin(position) position: vec4<f32>,
    @location(0) offset: f32,
    @location(1) @interpolate(flat) half_width: f32,
    @location(2) @interpolate(flat) selected: f32,
};

@vertex fn vs_edge(
    @location(0) p0: vec3<f32>,
    @location(1) p1: vec3<f32>,
    @location(2) side: f32,
    @location(3) end: f32,
    @location(4) selected: f32,
) -> EdgeOut {
    // Bias enough to cover the depth gradient of a planar face across the 1 px quad width; the
    // old 1e-4 bias lost half the quad to the face depth (dashed edges on flat CAD faces).
    let clip0 = project_post(p0, 0.0015);
    let clip1 = project_post(p1, 0.0015);
    let ndc0 = clip0.xy / clip0.w;
    let ndc1 = clip1.xy / clip1.w;
    let px0 = ndc0 * g.viewport.xy * 0.5;
    let px1 = ndc1 * g.viewport.xy * 0.5;
    let delta = px1 - px0;
    let dir = delta / max(length(delta), 1e-5);
    let perp = vec2<f32>(-dir.y, dir.x);
    let width_css = select(g.edge_base.w, g.edge_selected.w, selected > 0.5);
    let half_width = width_css * g.viewport_css.z * 0.5;
    let half_extent = half_width + 0.5;
    let base_clip = select(clip0, clip1, end > 0.5);
    let base_ndc = base_clip.xy / base_clip.w;
    let cap = select(-half_extent, half_extent, end > 0.5);
    let offset_px = perp * side * half_extent + dir * cap;
    let ndc_offset = offset_px * 2.0 / g.viewport.xy;
    let out_clip = vec4<f32>((base_ndc + ndc_offset) * base_clip.w, base_clip.z, base_clip.w);
    return EdgeOut(out_clip, side * half_extent, half_width, selected);
}

@fragment fn fs_edge(input: EdgeOut) -> @location(0) vec4<f32> {
    let coverage = clamp(input.half_width + 0.5 - abs(input.offset), 0.0, 1.0);
    if (coverage <= 0.0) {
        discard;
    }
    let color = select(g.edge_base.rgb, g.edge_selected.rgb, input.selected > 0.5);
    return vec4<f32>(color, coverage);
}

// ---------------------------------------------------------------------------------------------
// Present: 10 final linear image, 11 linear clamp sampler (separate present layout on group 0)
// ---------------------------------------------------------------------------------------------

@group(0) @binding(10) var final_tex: texture_2d<f32>;
@group(0) @binding(11) var present_sampler: sampler;

@fragment fn fs_present_srgb(input: FullscreenOut) -> @location(0) vec4<f32> {
    let linear = textureSampleLevel(final_tex, present_sampler, input.uv, 0.0).rgb;
    // Target is sRGB: hardware encodes the linear display value.
    return vec4<f32>(linear, 1.0);
}

@fragment fn fs_present_unorm(input: FullscreenOut) -> @location(0) vec4<f32> {
    let linear = clamp(textureSampleLevel(final_tex, present_sampler, input.uv, 0.0).rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(srgb_oetf3(linear), 1.0);
}
