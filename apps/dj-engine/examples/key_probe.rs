//! One-file key probe: what openkeyscan3 says, and which path answered.
//!
//! `DJ_KEYMODEL=<file.onnx> ORT_DYLIB_PATH=<libonnxruntime.so> \
//!   cargo run -p dj-engine --example key_probe -- <audio>`

use std::path::Path;

fn main() {
    let Some(argument) = std::env::args().nth(1) else {
        eprintln!("usage: key_probe <audio>");
        std::process::exit(2);
    };
    let path = Path::new(&argument);
    match dj_engine::keymodel::analyse(path) {
        Some((key, confidence)) => {
            println!("{} {} {:.4}", key.name(), key.traktor(), confidence);
        }
        None => {
            println!("no key (source: {})", dj_engine::keymodel::source());
        }
    }
}
