fn main() {
    // The web interface is embedded. New files would otherwise go unnoticed.
    println!("cargo::rerun-if-changed=../../web/dist");
}
