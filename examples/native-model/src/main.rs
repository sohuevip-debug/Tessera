use tessera_cadrum::sdk;
fn main()->Result<(),String>{
    let width=60.0;
    let solid=sdk::box_solid(width*2.0,width,12.0)?;
    let mesh=sdk::preview(&solid)?;
    println!("Native OCCT volume: {} mm³",mesh.volume_mm3);
    let mut brep=std::fs::File::create("native-model.brep").map_err(|e|e.to_string())?;
    sdk::write_brep(&solid,&mut brep)?;
    let mut file=std::fs::File::create("native-model.step").map_err(|e|e.to_string())?;
    sdk::write_step(&solid,&mut file)
}
