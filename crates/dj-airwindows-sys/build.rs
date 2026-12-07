use std::path::Path;

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir");
    let crate_dir = Path::new(&manifest);
    let vendor = crate_dir.join("../../vendor");
    let airwindows = vendor.join("airwindows/plugins/LinuxVST/src");

    let effects = ["verbity", "galactic", "chamber", "purestecho", "echojam", "tapedelay2"];
    let mut build = cc::Build::new();
    build.include(crate_dir.join("src/aw"));
    for effect in effects {
        build.file(crate_dir.join(format!("src/aw/{effect}.cpp")));
        // The effect's own sources are included by the wrapper, so only the include path changes.
        let name = match effect {
            "verbity" => "Verbity",
            "galactic" => "Galactic",
            "chamber" => "Chamber",
            "purestecho" => "PurestEcho",
            "echojam" => "Echojam",
            _ => "TapeDelay2",
        };
        build.include(airwindows.join(name));
        println!("cargo:rerun-if-changed={}", airwindows.join(name).display());
    }
    build.cpp(true).std("c++17").warnings(false);
    build.compile("dj_vendor_fx");

    println!("cargo:rerun-if-changed={}", crate_dir.join("src/aw").display());
    println!("cargo:rerun-if-changed={}", vendor.join("airwindows").display());
}
