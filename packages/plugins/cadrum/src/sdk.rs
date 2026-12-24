//! Native Rust modeling SDK. The caller owns the exact cadrum solid.
pub use cadrum::{DVec3,Solid};
use tessera_geometry::PreviewMesh;
pub fn box_solid(length:f64,width:f64,height:f64)->Result<Solid,String>{
    dimensions(&[length,width,height])?;
    Ok(Solid::cube(DVec3::ZERO,DVec3::new(length,width,height)))
}
pub fn cylinder(radius:f64,height:f64)->Result<Solid,String>{
    dimensions(&[radius,height])?;
    Ok(Solid::cylinder(radius,DVec3::Z*height))
}
fn dimensions(values:&[f64])->Result<(),String>{
    if values.iter().any(|v|!v.is_finite()||*v<=0.0||*v>1_000_000.0){return Err("Invalid model dimension".into());}
    Ok(())
}
pub fn preview(shape:&Solid)->Result<PreviewMesh,String>{
        let tess = Solid::mesh([shape], Default::default()).map_err(|e| e.to_string())?;
        let indices = tess.indices.into_iter()
            .map(|i| u32::try_from(i).map_err(|_| "Mesh index exceeds u32".to_owned()))
            .collect::<Result<Vec<_>, _>>()?;
        let artifact = PreviewMesh {
            vertices: tess.vertices.into_iter().map(|p| [p.x as f32, p.y as f32, p.z as f32]).collect(),
            normals: tess.normals.into_iter().map(|p| [p.x as f32, p.y as f32, p.z as f32]).collect(),
            indices,
            face_ids: tess.face_ids,
            edges: tess.edges.into_iter().map(|p| if p.is_nan() { None } else { Some([p.x as f32, p.y as f32, p.z as f32]) }).collect(),
            volume_mm3: shape.volume(),
            solid_id: shape.id(),
        };
        artifact.validate()?;

    Ok(artifact)
}
pub fn write_step(shape:&Solid,output:&mut dyn std::io::Write)->Result<(),String>{
    let mut writer=output;
    Solid::write_step([shape],&mut writer,Default::default()).map_err(|e|e.to_string())
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn parametric_native_box(){let w=30.0;let s=box_solid(w*2.0,w,5.0).unwrap();assert!((s.volume()-9000.0).abs()<1e-5);assert!(preview(&s).is_ok());}
    #[test]fn invalid_dimensions(){assert!(box_solid(0.0,1.0,1.0).is_err());assert!(cylinder(f64::NAN,1.0).is_err());}
}
