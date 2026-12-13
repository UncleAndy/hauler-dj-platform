//! Smoke-test one ONNX graph on a chosen provider.
//!
//! Usage:
//!   ORT_DYLIB_PATH=<libonnxruntime.so> cargo run -p dj-ort --release --example bench_session -- \
//!       /tmp/tiny_add.onnx cuda 3
//!
//! The fixture is `x: float[1,4] -> y = x + 1`; it has no weights and no dynamic shape work. If this
//! finishes in milliseconds but htdemucs does not, the runtime/provider is fine and the problem is
//! in that graph. If this hangs too, the CUDA provider or its libraries are the problem.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::time::Instant;

use ort::value::Tensor;

fn main() {
    let model = std::env::args().nth(1).expect("an onnx path");
    let device = dj_ort::Device::parse(
        &std::env::args()
            .nth(2)
            .unwrap_or_else(|| "auto".to_string()),
    );
    let runs: usize = std::env::args()
        .nth(3)
        .unwrap_or_else(|| "3".to_string())
        .parse()
        .expect("runs");
    let library = std::env::var("ORT_DYLIB_PATH").expect("ORT_DYLIB_PATH");

    let environment = dj_ort::environment(std::path::Path::new(&library)).expect("environment");
    let started = Instant::now();
    let opened = dj_ort::open_session(
        environment,
        std::path::Path::new(&library),
        std::path::Path::new(&model),
        device,
    )
    .expect("session");
    let mut session = opened.session;
    println!(
        "load {} ms, device {}, note {}",
        started.elapsed().as_millis(),
        opened.device,
        opened.note.unwrap_or_else(|| "-".to_string())
    );

    let input_name = session
        .inputs()
        .first()
        .expect("an input")
        .name()
        .to_string();
    let output_name = session
        .outputs()
        .first()
        .expect("an output")
        .name()
        .to_string();
    let shape: Vec<usize> = match session.inputs()[0].dtype() {
        ort::value::ValueType::Tensor { shape, .. } => {
            shape.iter().map(|dimension| *dimension as usize).collect()
        }
        other => panic!("input is not a tensor: {other:?}"),
    };
    let count = shape.iter().product::<usize>();
    println!("input {input_name} {shape:?}, output {output_name}");

    for run in 1..=runs {
        let input = Tensor::from_array((shape.clone(), vec![1.0_f32; count])).expect("tensor");
        let started = Instant::now();
        let outputs = session
            .run(ort::inputs![input_name.as_str() => input])
            .expect("run");
        let (_, value) = outputs[output_name.as_str()]
            .try_extract_tensor::<f32>()
            .expect("output");
        println!(
            "run {run}: {} ms, out len {}",
            started.elapsed().as_millis(),
            value.len()
        );
    }
}
