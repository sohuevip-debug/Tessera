// Separable nine-tap Gaussian blur for the baked ground shadow textures
// (Tau `createBlurMaterial` in `ground-shadow-bake.ts`).

struct BlurDir {
    dir: vec4<f32>, // xy = uv step per tap
}

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var<uniform> blur: BlurDir;

struct BlurOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex fn vs_blur(@builtin(vertex_index) index: u32) -> BlurOut {
    var corners = array<vec2<f32>, 3>(vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    let xy = corners[index];
    return BlurOut(vec4<f32>(xy, 0.0, 1.0), vec2<f32>(xy.x * 0.5 + 0.5, 0.5 - xy.y * 0.5));
}

@fragment fn fs_blur(input: BlurOut) -> @location(0) vec4<f32> {
    // ground.kernel mirrored around its centre: 0.051, 0.0918, 0.12245, 0.1531, 0.1633, ...
    var kernel = array<f32, 9>(0.051, 0.0918, 0.12245, 0.1531, 0.1633, 0.1531, 0.12245, 0.0918, 0.051);
    var sum = vec4<f32>(0.0);
    for (var tap = -4; tap <= 4; tap = tap + 1) {
        let uv = input.uv + blur.dir.xy * f32(tap);
        sum += textureSampleLevel(src_tex, src_sampler, uv, 0.0) * kernel[tap + 4];
    }
    return sum;
}
