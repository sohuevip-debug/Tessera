use tessera_cadrum::sdk;
fn main()->Result<(),String>{
    let width=60.0;
    let solid=sdk::box_solid(width*2.0,width,12.0)?;
    let mesh=sdk::preview(&solid)?;
    println!("Native OCCT volume: {} mm³",mesh.volume_mm3);
    let output=std::env::args_os().nth(1).unwrap_or_else(||"native-model.brep".into());
    let mut brep=std::fs::File::create(output).map_err(|e|e.to_string())?;
    sdk::write_brep(&solid,&mut brep)?;
    Ok(())
}
