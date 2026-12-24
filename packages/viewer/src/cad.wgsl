struct Out { @builtin(position) position: vec4<f32>, @location(0) normal: vec3<f32>, @location(1) selected: f32 }
struct Camera { center: vec4<f32>, rotation: vec4<f32>, projection: vec4<f32>, pan: vec4<f32> }
@group(0) @binding(0) var<uniform> camera: Camera;
fn rotate(p: vec3<f32>) -> vec3<f32> {
    let r = camera.rotation;
    let x = p.x*r.y-p.y*r.x;
    let y = p.x*r.x+p.y*r.y;
    return vec3<f32>(x,y*r.z+p.z*r.w,y*r.w-p.z*r.z);
}
fn project(p: vec3<f32>, bias: f32) -> vec4<f32> {
    let q = rotate(p-camera.center.xyz);
    let w = 1.0-q.z*camera.projection.w;
    return vec4<f32>(q.x*camera.projection.x+camera.pan.x*w,q.y*camera.projection.y+camera.pan.y*w,0.5-q.z*camera.projection.z-bias*w,w);
}
@vertex fn vs(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) selected: f32) -> Out {
    return Out(project(p,0.0),rotate(n),selected);
}
@vertex fn vs_edge(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) selected: f32) -> Out {
    return Out(project(p,0.0001),n,selected);
}
// GGX microfacet BRDF with Schlick Fresnel and Smith visibility.
// Analytic studio ambient approximation, not HDR environment IBL.
fn beauty(n0: vec3<f32>) -> vec3<f32> {
    let n = normalize(n0);
    let l = normalize(vec3<f32>(-0.4,0.7,0.6));
    let v = vec3<f32>(0.0,0.0,1.0);
    let h = normalize(l+v);
    let nl = max(dot(n,l),0.0);
    let nv = max(dot(n,v),0.001);
    let nh = max(dot(n,h),0.0);
    let vh = max(dot(v,h),0.0);
    let roughness = 0.42;
    let metalness = 0.15;
    let base = vec3<f32>(0.42,0.48,0.56);
    let a2 = pow(roughness,4.0);
    let d0 = nh*nh*(a2-1.0)+1.0;
    let d = a2/max(3.14159265*d0*d0,0.00001);
    let k = pow(roughness+1.0,2.0)/8.0;
    let visibility = (nv/(nv*(1.0-k)+k))*(nl/max(nl*(1.0-k)+k,0.00001));
    let f0 = mix(vec3<f32>(0.04),base,vec3<f32>(metalness));
    let f = f0+(vec3<f32>(1.0)-f0)*pow(1.0-vh,5.0);
    let specular = d*visibility*f/max(4.0*nv*nl,0.0001);
    let diffuse = (vec3<f32>(1.0)-f)*(1.0-metalness)*base/3.14159265;
    let ambient = base*mix(0.20,0.48,clamp(n.y*0.5+0.5,0.0,1.0));
    let radiance = ambient+(diffuse+specular)*nl*2.5;
    return clamp(radiance,vec3<f32>(0.0),vec3<f32>(1.0));
}
@fragment fn shade_linear(input: Out) -> @location(0) vec4<f32> { return vec4<f32>(mix(beauty(input.normal),vec3<f32>(0.1,0.65,0.65),input.selected*0.65),1.0); }
@fragment fn shade_gamma(input: Out) -> @location(0) vec4<f32> { return vec4<f32>(pow(mix(beauty(input.normal),vec3<f32>(0.1,0.65,0.65),input.selected*0.65),vec3<f32>(1.0/2.2)),1.0); }
@fragment fn edge() -> @location(0) vec4<f32> { return vec4<f32>(0.12,0.15,0.19,1.0); }
