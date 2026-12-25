//! Native Rust modeling SDK. The caller owns the exact cadrum solid.
pub use cadrum::{DVec3,Edge,Face,Solid};
use tessera_geometry::{FaceMaterial, PreviewMesh, TessellationQuality};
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
/// Translate the project's tessellation quality into cadrum's mesh options.
pub fn tessellation(quality: TessellationQuality) -> cadrum::Tessellation {
    cadrum::Tessellation {
        deflection_linear: quality.deflection_linear,
        deflection_angular: quality.deflection_angular,
        relative_linear: quality.relative_linear,
    }
}
pub fn preview(shape:&Solid)->Result<PreviewMesh,String>{
    preview_many(std::slice::from_ref(shape), TessellationQuality::default())
}
/// Tessellate each solid exactly once, merge the display streams and carry the colormap as the
/// per-face material table (cadrum colours are sRGB; the preview stores linear RGB).
pub fn preview_many(shapes:&[Solid], quality: TessellationQuality)->Result<PreviewMesh,String>{
        quality.validate()?;
        if shapes.is_empty(){return Err("No solids to preview".into());}
        let options = tessellation(quality);
        let mut vertices: Vec<[f32;3]> = Vec::new();
        let mut normals: Vec<[f32;3]> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let mut face_ids: Vec<u64> = Vec::new();
        let mut edges: Vec<Option<[f32;3]>> = Vec::new();
        let mut solid_wires = Vec::with_capacity(shapes.len());
        let mut face_materials = std::collections::BTreeMap::new();
        for shape in shapes {
            let mesh = Solid::mesh([shape], options).map_err(|e| e.to_string())?;
            let base = u32::try_from(vertices.len()).map_err(|_| "Mesh vertex count exceeds u32".to_owned())?;
            vertices.extend(mesh.vertices.iter().map(|p| [p.x as f32, p.y as f32, p.z as f32]));
            normals.extend(mesh.normals.iter().map(|p| [p.x as f32, p.y as f32, p.z as f32]));
            indices.reserve(mesh.indices.len());
            for index in mesh.indices {
                let local = u32::try_from(index).map_err(|_| "Mesh index exceeds u32".to_owned())?;
                indices.push(base.checked_add(local).ok_or_else(|| "Mesh index exceeds u32".to_owned())?);
            }
            face_ids.extend(mesh.face_ids.iter().copied());
            for (&face, color) in &mesh.colormap {
                face_materials.insert(face, FaceMaterial { base_color: color.to_linear(), ..FaceMaterial::DEFAULT });
            }
            let wire: Vec<Option<[f32;3]>> = mesh.edges.iter()
                .map(|p| if p.is_nan() { None } else { Some([p.x as f32, p.y as f32, p.z as f32]) })
                .collect();
            if !wire.is_empty() {
                if !edges.is_empty() { edges.push(None); }
                edges.extend(wire.iter().copied());
            }
            solid_wires.push(tessera_geometry::SolidWire {
                face_ids: shape.iter_face().map(|f| f.id()).collect(),
                points: wire,
            });
        }
        let artifact = PreviewMesh {
            solid_wires,
            vertices,
            normals,
            indices,
            face_ids,
            face_materials,
            edges,
            volume_mm3: shapes.iter().map(Solid::volume).sum(),
            solid_id: shapes[0].id(),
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

pub fn sphere(radius:f64)->Result<Solid,String>{
    dimensions(&[radius])?;
    Ok(Solid::sphere(radius))
}
pub fn cone(bottom:f64,top:f64,height:f64)->Result<Solid,String>{
    dimensions(&[height])?;
    if !bottom.is_finite()||!top.is_finite()||bottom<0.0||top<0.0||bottom.max(top)>1_000_000.0||bottom.max(top)==0.0{return Err("Invalid cone radii".into());}
    Ok(Solid::cone(bottom,top,DVec3::Z*height))
}
pub fn polygon(points:&[DVec3])->Result<Vec<Edge>,String>{
    if points.len()<3||points.len()>10000||points.iter().any(|p|!p.is_finite()){return Err("Invalid polygon".into());}
    (0..points.len()).map(|i|{
        let a=points[i];let b=points[(i+1)%points.len()];
        if a.distance(b)<=1e-9{return Err("Degenerate polygon edge".into());}
        Edge::line(a,b).map_err(|e|e.to_string())
    }).collect()
}
pub fn extrude(profile:&[Edge],direction:DVec3)->Result<Solid,String>{
    if profile.is_empty()||!direction.is_finite()||direction.length()<=1e-9{return Err("Invalid extrusion".into());}
    Solid::extrude(profile,direction).map_err(|e|e.to_string())
}
pub fn revolve(profile:&[Edge],origin:DVec3,axis:DVec3,angle:f64)->Result<Solid,String>{
    if profile.is_empty()||!origin.is_finite()||!axis.is_finite()||axis.length()<=1e-9||!angle.is_finite()||angle<=0.0||angle>std::f64::consts::TAU{return Err("Invalid revolution".into());}
    Solid::revolve(profile,origin,axis.normalize(),angle).map_err(|e|e.to_string())
}
pub fn fillet(solid:&Solid,radius:f64,ids:&[u64])->Result<Solid,String>{
    dimensions(&[radius])?;
    let edges=selected_edges(solid,ids)?;
    solid.fillet_edges(radius,edges).map_err(|e|e.to_string())
}
pub fn chamfer(solid:&Solid,distance:f64,ids:&[u64])->Result<Solid,String>{
    dimensions(&[distance])?;
    let edges=selected_edges(solid,ids)?;
    solid.chamfer_edges(distance,edges).map_err(|e|e.to_string())
}
fn selected_edges<'a>(solid:&'a Solid,ids:&[u64])->Result<Vec<&'a Edge>,String>{
    let wanted:std::collections::BTreeSet<_>=ids.iter().copied().collect();
    let edges:Vec<_>=solid.iter_edge().filter(|e|wanted.contains(&e.id())).collect();
    let found:std::collections::BTreeSet<_>=edges.iter().map(|e|e.id()).collect();
    if wanted.is_empty()||found!=wanted{return Err("Missing or stale edge selection".into());}
    Ok(edges)
}
#[cfg(test)]
mod operation_tests{
    use super::*;
    #[test]fn rectangular_extrusion(){
        let p=polygon(&[DVec3::ZERO,DVec3::new(10.,0.,0.),DVec3::new(10.,20.,0.),DVec3::new(0.,20.,0.)]).unwrap();
        let s=extrude(&p,DVec3::Z*5.).unwrap();
        assert!((s.volume()-1000.).abs()<1e-5);
    }
    #[test]fn sphere_volume(){let s=sphere(2.).unwrap();assert!((s.volume()-32.*std::f64::consts::PI/3.).abs()<1e-5);}
    #[test]fn invalid_edge_selection(){let s=box_solid(10.,10.,10.).unwrap();assert!(fillet(&s,1.,&[]).is_err());}
}

#[derive(Clone,Copy,Debug)]
pub enum BooleanOp { Union, Difference, Intersection }
/// Preserve all resulting solids, including disconnected components.
pub fn boolean(a:&Solid,b:&Solid,op:BooleanOp)->Result<Vec<Solid>,String>{
    let clauses:&[i64]=match op{
        BooleanOp::Union=>&[1,0,2,0],
        BooleanOp::Difference=>&[1,-2,0],
        BooleanOp::Intersection=>&[1,2,0],
    };
    Solid::boolean_build([a,b],clauses).map_err(|e|e.to_string())
}
pub fn loft(sections:&[Vec<Edge>],ruled:bool)->Result<Solid,String>{
    if sections.len()<2||sections.iter().any(Vec::is_empty){return Err("Loft requires at least two nonempty profiles".into());}
    Solid::loft(sections.iter().map(|s|s.iter()),ruled).map_err(|e|e.to_string())
}
pub fn sweep(profile:&[Edge],spine:&[Edge],frame:cadrum::Frame<'_>)->Result<Solid,String>{
    if profile.is_empty()||spine.is_empty(){return Err("Sweep requires profile and spine".into());}
    Solid::sweep(profile,spine,frame).map_err(|e|e.to_string())
}
pub fn shell(solid:&Solid,thickness:f64,ids:&[u64])->Result<Solid,String>{
    if !thickness.is_finite()||thickness.abs()<=1e-9{return Err("Invalid shell thickness".into());}
    let wanted:std::collections::BTreeSet<_>=ids.iter().copied().collect();
    let faces:Vec<_>=solid.iter_face().filter(|f|wanted.contains(&f.id())).collect();
    let found:std::collections::BTreeSet<_>=faces.iter().map(|f|f.id()).collect();
    if found!=wanted{return Err("Missing or stale face selection".into());}
    solid.shell(thickness,faces).map_err(|e|e.to_string())
}
pub fn translate(solid:Solid,offset:DVec3)->Result<Solid,String>{
    if !offset.is_finite(){return Err("Invalid translation".into());}
    Ok(solid.translate(offset))
}
pub fn torus(major_radius:f64,minor_radius:f64)->Result<Solid,String>{
    Ok(Solid::torus(major_radius,minor_radius,DVec3::Z))
}
pub fn rotate(solid:Solid,origin:DVec3,axis:DVec3,angle_radians:f64)->Result<Solid,String>{
    Ok(solid.rotate(origin,axis,angle_radians))
}
pub fn scale(solid:&Solid,center:DVec3,factor:f64)->Result<Solid,String>{
    Ok(solid.scale(center,factor))
}
pub fn mirror(solid:&Solid,origin:DVec3,normal:DVec3)->Result<Solid,String>{
    if !origin.is_finite()||!normal.is_finite()||normal.length()<=1e-9{return Err("Invalid mirror plane".into());}
    Ok(solid.mirror(origin,normal.normalize()))
}
#[cfg(test)]
mod composite_tests{
    use super::*;
    #[test]fn overlapping_boxes(){
        let a=box_solid(10.,10.,10.).unwrap();
        let b=translate(box_solid(10.,10.,10.).unwrap(),DVec3::X*5.).unwrap();
        for (op,expected) in [(BooleanOp::Union,1500.),(BooleanOp::Difference,500.),(BooleanOp::Intersection,500.)]{
            let result=boolean(&a,&b,op).unwrap();
            assert!((result.iter().map(Solid::volume).sum::<f64>()-expected).abs()<1e-5);
        }
    }
    #[test]fn mirror_volume(){let a=box_solid(10.,10.,10.).unwrap();let b=mirror(&a,DVec3::ZERO,DVec3::X).unwrap();assert!((b.volume()-a.volume()).abs()<1e-5);}
}

pub fn write_brep(shape:&Solid,output:&mut impl std::io::Write)->Result<(),String>{
    Solid::write_brep([shape],output).map_err(|e|e.to_string())
}
#[cfg(test)]
mod native_document_tests{
    use super::*;
    #[test]fn binary_brep_roundtrip(){
        let solid=box_solid(10.,20.,30.).unwrap();
        let mut bytes=Vec::new();write_brep(&solid,&mut bytes).unwrap();
        let mut runtime=tessera_runtime::DocumentRuntime::new(crate::CadrumKernel::default());
        runtime.evaluate_native(|k|k.load_brep(&mut bytes.as_slice())).unwrap();
        assert!((runtime.artifact.as_ref().unwrap().volume_mm3-6000.).abs()<1e-5);
        assert!(runtime.evaluate_native(|k|k.load_brep(&mut &b"invalid"[..])).is_err());
        assert!(runtime.export_step(&mut Vec::new()).is_err());
    }
}

pub fn write_brep_many(shapes:&[Solid],output:&mut impl std::io::Write)->Result<(),String>{
    if shapes.is_empty(){return Err("No solids to export".into());}
    Solid::write_brep(shapes.iter(),output).map_err(|e|e.to_string())
}
