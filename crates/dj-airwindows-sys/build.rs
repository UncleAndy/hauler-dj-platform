use std::path::Path;

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir");
    let crate_dir = Path::new(&manifest);
    let vendor = crate_dir.join("../../vendor");
    let airwindows = vendor.join("airwindows/plugins/LinuxVST/src");

    let effects = [
        "verbity",
        "galactic",
        "chamber",
        "purestecho",
        "echojam",
        "tapedelay2",
        "chorus",
        "tremolo",
        "vibrato",
        "autopan",
        "ringmodulator",
        "phasenudge",
        "lowpass",
        "highpass",
        "biquadplus",
        "lowpass2",
        "highpass2",
        "purestdrive",
        "gatelope",
        "buttercomp2",
        "adclip8",
        "bitglitter",
        "drive",
        "pressure6",
    ];
    let mut build = cc::Build::new();
    // Airwindows sources use M_PI, which glibc hands out for free and the mingw math header does not: there the
    // constant appears only when this define is asked for. Without it the Windows build stops on TapeDelay2.
    build.define("_USE_MATH_DEFINES", None);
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
            "tapedelay2" => "TapeDelay2",
            "chorus" => "Chorus",
            "tremolo" => "Tremolo",
            "vibrato" => "Vibrato",
            "autopan" => "AutoPan",
            "ringmodulator" => "RingModulator",
            "phasenudge" => "PhaseNudge",
            "lowpass" => "Lowpass",
            "highpass" => "Highpass",
            "biquadplus" => "BiquadPlus",
            "lowpass2" => "Lowpass2",
            "highpass2" => "Highpass2",
            "purestdrive" => "PurestDrive",
            "gatelope" => "Gatelope",
            "buttercomp2" => "ButterComp2",
            "adclip8" => "ADClip8",
            "bitglitter" => "BitGlitter",
            "drive" => "Drive",
            "pressure6" => "Pressure6",
            other => panic!("unknown effect in the build list: {other}"),
        };
        build.include(airwindows.join(name));
        println!("cargo:rerun-if-changed={}", airwindows.join(name).display());
    }
    build.cpp(true).std("c++17").warnings(false);
    build.compile("dj_vendor_fx");

    println!(
        "cargo:rerun-if-changed={}",
        crate_dir.join("src/aw").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        vendor.join("airwindows").display()
    );
}
