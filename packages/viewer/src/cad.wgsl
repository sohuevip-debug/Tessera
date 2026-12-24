struct Out { @builtin(position) position: vec4<f32>, @location(0) normal: vec3<f32> }
@vertex fn vs(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>) -> Out {
    return Out(vec4<f32>(p,1.0),n);
}
fn beauty(n0: vec3<f32>) -> vec3<f32> {
    let n = normalize(n0);
    let l = normalize(vec3<f32>(-0.4,0.7,0.6));
    let v = vec3<f32>(0.0,0.0,1.0);
    let h = normalize(l+v);
    let diffuse = max(dot(n,l),0.0);
    let specular = pow(max(dot(n,h),0.0),32.0);
    return vec3<f32>(0.42,0.48,0.56)*(0.45+0.55*diffuse)+vec3<f32>(0.18*specular);
}
@fragment fn shade_linear(in: Out) -> @location(0) vec4<f32> { return vec4<f32>(beauty(in.normal),1.0); }
@fragment fn shade_gamma(in: Out) -> @location(0) vec4<f32> { return vec4<f32>(pow(beauty(in.normal),vec3<f32>(1.0/2.2)),1.0); }
@fragment fn edge() -> @location(0) vec4<f32> { return vec4<f32>(0.12,0.15,0.19,1.0); }
