//! Библиотека ONNX Runtime рядом с бинарником движка.
//!
//! Модель удара (ADR-0012) грузится динамически: `ort` с `load-dynamic` берёт `libonnxruntime.so` из
//! `ORT_DYLIB_PATH` или из каталога исполняемого файла. Переменная окружения не переживает ни ярлык,
//! ни перезапуск сеанса, поэтому копия кладётся туда, где её ищет движок: в каталог сборки
//! (`<target>/<profile>/`), откуда cargo кладёт рядом и сам бинарник.
//!
//! Путь к библиотеке приходит из dev shell (`DJ_ORT_LIBRARY`). Нет переменной или файла — сборка
//! идёт как обычно, и движок просто остаётся без модели: она необязательна.

use std::path::{Path, PathBuf};
use std::process::Command;

/// `commit[-dirty]`, or `unknown` when git cannot be asked. It travels in the greeting, so the shell can say
/// which engine answered — «build it from the same tree» was given as advice twice without either side being
/// able to name its build (owner's report, 02.12).
fn build_stamp() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // A commit rewrites the index and the branch's own file; `.git/HEAD` alone holds the branch name and
    // never changes, so the stamp froze at the commit the binary was first built from (owner's report,
    // 03.12: two binaries of different code both said b129a295).
    for watched in [".git/HEAD", ".git/index", ".git/packed-refs"] {
        println!("cargo:rerun-if-changed={}", root.join(watched).display());
    }
    println!("cargo:rerun-if-changed=build.rs");
    let run = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(&root)
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    let commit = run(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".to_string());
    let dirty = run(&["status", "--porcelain"])
        .map(|changed| !changed.is_empty())
        .unwrap_or(false);
    let stamp = if dirty {
        format!("{commit}-dirty")
    } else {
        commit
    };
    println!("cargo:rustc-env=DJ_BUILD={stamp}");
}

fn main() {
    build_stamp();
    println!("cargo:rerun-if-env-changed=DJ_ORT_LIBRARY");
    let Ok(library) = std::env::var("DJ_ORT_LIBRARY") else {
        return;
    };
    let source = PathBuf::from(&library);
    if !source.is_file() {
        println!(
            "cargo:warning=DJ_ORT_LIBRARY={library} does not exist: the engine will run without the beat model"
        );
        return;
    }
    let Ok(out) = std::env::var("OUT_DIR") else {
        return;
    };
    // `<target>/<profile>/build/<пакет>-<хэш>/out` → `<target>/<profile>`
    let Some(profile) = Path::new(&out).ancestors().nth(3) else {
        return;
    };
    let Some(name) = source.file_name() else {
        return;
    };
    let destination = profile.join(name);
    // Прошлая копия пришла из хранилища nix и только для чтения: `fs::copy` поверх неё падает на
    // правах, поэтому старое имя убирается. Неудача удаления — тоже повод попробовать копию.
    let _ = std::fs::remove_file(&destination);
    if std::fs::copy(&source, &destination).is_err() {
        println!(
            "cargo:warning=could not place {} next to the engine",
            name.to_string_lossy()
        );
    }
}
