//! The key model loads after an ONNX Runtime environment already exists.
//!
//! This is the order the engine hits: the beat model creates the environment on the first grid
//! measurement, and the key model is asked for a key afterwards. ORT allows one environment per
//! process, so before `dj-ort` this failed with "only one environment is allowed per process".
//!
//! `ORT_DYLIB_PATH=<libonnxruntime.so> DJ_KEYMODEL=<openkeyscan3.onnx> \
//!   cargo run -p dj-keymodel --example first_env_probe`

use std::path::Path;

fn main() {
    let Ok(library) = std::env::var("ORT_DYLIB_PATH") else {
        eprintln!("set ORT_DYLIB_PATH to libonnxruntime.so");
        return;
    };
    let Ok(model) = std::env::var("DJ_KEYMODEL") else {
        eprintln!("set DJ_KEYMODEL to openkeyscan3.onnx");
        return;
    };
    let Ok(_environment) = dj_ort::environment(Path::new(&library)) else {
        eprintln!("the first environment did not load: {library}");
        return;
    };
    match dj_keymodel::KeyModel::load(Path::new(&library), Path::new(&model)) {
        Ok(_) => println!("key model loaded on the shared environment"),
        Err(error) => eprintln!("{error}"),
    }
}
