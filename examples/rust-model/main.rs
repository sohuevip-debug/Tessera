// Trusted local example. Emits a Tessera project; does not invoke a second CAD kernel.
fn main() {
    let width=60.0;
    let length=width*2.0;
    let height=12.0;
    println!(r#"{{"version":1,"model":{{"name":"Rust plate","units":"mm","shape":{{"kind":"box","length":{length},"width":{width},"height":{height}}}}}}}"#);
}
