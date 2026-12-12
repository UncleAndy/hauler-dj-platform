//! Внешняя модель удара в движке: уровень темпа от модели, если она установлена.
//!
//! Манифест живёт в репозитории и вшит в бинарник: весов там нет, только описание (ADR-0012).
//! Модель ищется в хранилище пользователя, библиотека ONNX Runtime — по `ORT_DYLIB_PATH` или рядом
//! с исполняемым файлом. Нет модели, нет библиотеки, модель не загрузилась, `DJ_BEATMODEL=off` —
//! работает классический детектор, и это не ошибка, а штатный путь.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use dj_analysis::tempo::{LevelPrior, Tempo};
use dj_beatmodel::{BeatModel, DbnConfig, prior_and_beats};
use dj_models::{ModelEntry, Store, parse_manifest, prefer};

/// Манифест моделей: только описание, весов в репозитории нет.
const MANIFEST: &str = include_str!("../../../models/model.toml");

/// Манифест универсальной сборки ONNX Runtime: описание, самой библиотеки в репозитории нет.
///
/// Одна и та же сборка обслуживает машины с картой и без: в её CUDA-провайдере ядра для sm_70…sm_121, а без карты
/// провайдер не регистрируется и сессия идёт на CPU (решение владельца, 11.12).
const RUNTIME_MANIFEST: &str = include_str!("../../../models/runtime.toml");

/// Установленная модель: запись манифеста и путь к артефакту.
struct Installed {
    entry: ModelEntry,
    path: PathBuf,
}

/// Что нашлось в хранилище: `full` важнее `small`, отсутствие — тоже ответ.
fn installed() -> Option<Installed> {
    if std::env::var("DJ_BEATMODEL").is_ok_and(|value| value == "off") {
        return None;
    }
    let manifest = parse_manifest(MANIFEST).ok()?;
    let store = Store::new(Store::default_root());
    let present: Vec<&ModelEntry> = manifest
        .model
        .iter()
        .filter(|entry| store.is_installed(entry))
        .collect();
    let entry = prefer(present)?.clone();
    let path = store.path(&entry);
    Some(Installed { entry, path })
}

/// Где лежит библиотека ONNX Runtime.
fn library() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("ORT_DYLIB_PATH") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    // The store first, then beside the engine: a copy beside the binary is what a dev shell leaves (the CPU-only
    // build from nixpkgs, `flake.nix:150`), and it must not shadow the universal one the app installed itself —
    // measured 11.12: the owner's card was present and the library that answered had no CUDA provider at all.
    if let Some(found) = stored_library() {
        return Some(found);
    }
    let directory = std::env::current_exe().ok()?.parent()?.to_path_buf();
    for name in library_names() {
        let candidate = directory.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Универсальная сборка ONNX Runtime, поставленная в хранилище приложения (`scripts/ort-runtime.sh`).
///
/// Раскладка та же, что у модели: `<хранилище>/<id>/<variant>/<version>/`, а библиотека лежит в `lib/` рядом со
/// своими провайдер-плагинами — ORT ищет плагины только рядом с собой, поэтому каталог целиком и распаковывается.
fn stored_library() -> Option<PathBuf> {
    let manifest = parse_manifest(RUNTIME_MANIFEST).ok()?;
    let store = Store::new(Store::default_root());
    let name = library_names().first()?;
    for entry in dj_models::entries_here(&manifest) {
        let candidate = store.payload_dir(entry).join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Записи рантайма, которые имеют смысл на этой платформе: сам ONNX Runtime и, на Windows, библиотеки NVIDIA.
fn runtime_entries() -> Vec<ModelEntry> {
    parse_manifest(RUNTIME_MANIFEST)
        .map(|manifest| dj_models::entries_here(&manifest).cloned().collect())
        .unwrap_or_default()
}

/// Всё, что нужно этому рантайму, уже в хранилище.
pub fn runtime_installed() -> bool {
    runtime_installed_at(&Store::default_root())
}

/// Скачать рантайм целиком: сам ONNX Runtime и, на Windows, cuDNN, cuBLAS, cuRAND и CUDA Runtime.
///
/// Одна кнопка на всё, потому что по отдельности это четыре загрузки на 1,7 ГБ: провайдер без библиотек NVIDIA не
/// поднимется, а библиотеки без провайдера не нужны никому.
pub fn install_runtime() -> Result<usize, String> {
    let installed = install_runtime_at(&Store::default_root())?;
    invalidate();
    Ok(installed)
}

/// Убрать рантайм из хранилища: следующий замер пойдёт на классическом детекторе или на том, что лежит рядом.
pub fn remove_runtime() -> Result<usize, String> {
    let removed = remove_runtime_at(&Store::default_root())?;
    invalidate();
    Ok(removed)
}

/// Windows: библиотеки NVIDIA провайдер грузит обычным `LoadLibrary`, а тот смотрит в PATH и рядом с exe, но не в
/// каталоге `onnxruntime.dll`. Поэтому каталоги поставленных записей кладутся в PATH до загрузки сессии — это
/// аналог `LD_LIBRARY_PATH`, который на Linux собирает `scripts/gpu-env.sh`.
///
/// На других платформах делать нечего: загрузчик находит зависимости по `RPATH`/`LD_LIBRARY_PATH`, а `ld` здесь не
/// участвует.
#[allow(unused_variables)]
fn prepare_dll_paths() {
    #[cfg(windows)]
    {
        let store = Store::new(Store::default_root());
        let mut directories: Vec<String> = Vec::new();
        for entry in runtime_entries() {
            if store.is_installed(&entry) {
                let dir = store.payload_dir(&entry);
                if let Some(text) = dir.to_str() {
                    directories.push(text.to_string());
                }
            }
        }
        if directories.is_empty() {
            return;
        }
        let current = std::env::var("PATH").unwrap_or_default();
        let joined = if current.is_empty() {
            directories.join(";")
        } else {
            format!("{};{current}", directories.join(";"))
        };
        // Single-threaded start-up, before the model is touched: this is the one place where the process environment
        // is the interface the loader reads, and there is no safe alternative for a DLL search path.
        unsafe {
            std::env::set_var("PATH", joined);
        }
        eprintln!(
            "dj-engine: windows dll path: {} director(y|ies) of onnxruntime and the cuda libraries",
            directories.len()
        );
    }
}

/// What the ONNX Runtime library is called on this platform.
///
/// The names differ, and telling a Windows user to look for `libonnxruntime.so` sends him after a file that
/// cannot exist there.
fn library_names() -> &'static [&'static str] {
    #[cfg(windows)]
    {
        &["onnxruntime.dll"]
    }
    #[cfg(target_os = "macos")]
    {
        &["libonnxruntime.dylib", "libonnxruntime.so"]
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        &["libonnxruntime.so"]
    }
}

/// Куда просить модель считать. Ставится один раз при старте: настройкой `analysis.beatmodel_device` или
/// переменной `DJ_BEATMODEL` (переменная важнее файла — так прогоны и гейт форсируют нужный путь).
static DEVICE: Mutex<dj_beatmodel::Device> = Mutex::new(dj_beatmodel::Device::Auto);

/// Чем на самом деле считает загруженная сессия (`cuda`/`cpu`) и почему не CUDA.
///
/// Отдельно от `SESSION`: та блокировка держится всё время инференса, и спрашивать по ней статус из снапшота
/// значило бы ждать шесть секунд на трек.
static LOADED: Mutex<Option<(&'static str, Option<String>)>> = Mutex::new(None);

/// Прочитать выбор из настроек и окружения: `DJ_BEATMODEL` (off|cpu|cuda|auto) важнее файла.
pub fn seed_device(configured: &str) {
    let value = std::env::var("DJ_BEATMODEL").unwrap_or_else(|_| configured.to_string());
    let device = match value.trim().to_ascii_lowercase().as_str() {
        "cpu" => dj_beatmodel::Device::Cpu,
        "cuda" | "gpu" => dj_beatmodel::Device::Cuda,
        _ => dj_beatmodel::Device::Auto,
    };
    *DEVICE.lock().unwrap_or_else(|error| error.into_inner()) = device;
    // The choice is said out loud at start, even when no model is installed: a card that is not used is otherwise
    // indistinguishable from a card that is used and slow.
    eprintln!(
        "dj-engine: beat model device: {} (from {})",
        asked_for(),
        if std::env::var("DJ_BEATMODEL").is_ok() {
            "DJ_BEATMODEL"
        } else {
            "settings"
        }
    );
}

/// Оставить GPU навсегда: сессия забывается, следующий замер идёт на CPU того же `.onnx`.
fn fall_back_to_cpu() {
    *DEVICE.lock().unwrap_or_else(|error| error.into_inner()) = dj_beatmodel::Device::Cpu;
    invalidate();
}

/// Что просили для этой сессии.
fn wanted() -> dj_beatmodel::Device {
    *DEVICE.lock().unwrap_or_else(|error| error.into_inner())
}

/// Что просили, словом: для журнала и статуса.
fn asked_for() -> &'static str {
    match wanted() {
        dj_beatmodel::Device::Cpu => "cpu",
        dj_beatmodel::Device::Cuda => "cuda",
        dj_beatmodel::Device::Auto => "auto",
    }
}

/// Чем считает загруженная модель: `cuda`, `cpu` или пусто, если ещё не грузили.
fn loaded_device() -> Option<String> {
    LOADED
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .map(|(device, note)| match note {
            Some(reason) => format!("{device} ({reason})"),
            None => (*device).to_string(),
        })
}

/// Состояние загрузки модели на процесс: загрузка стоит треть секунды, а треков за сеанс много.
///
/// `tried` не даёт загружать заново на каждом треке, если модель не загрузилась. После скачивания
/// или удаления состояние сбрасывается: следующая сетка перечитает хранилище.
#[derive(Default)]
struct Session {
    model: Option<BeatModel>,
    tried: bool,
}

static SESSION: Mutex<Session> = Mutex::new(Session {
    model: None,
    tried: false,
});

/// Забыть загруженную сессию: после скачивания или удаления модель другая.
fn invalidate() {
    let mut session = SESSION.lock().unwrap_or_else(|error| error.into_inner());
    session.model = None;
    session.tried = false;
}

/// Дать модели посчитать: загружает при первом обращении, `None` — модели нет или она не встала.
fn with_model<T>(work: impl FnOnce(&mut BeatModel) -> T) -> Option<T> {
    let mut session = SESSION.lock().unwrap_or_else(|error| error.into_inner());
    if !session.tried {
        session.tried = true;
        if let (Some(installed), Some(library)) = (installed(), library()) {
            prepare_dll_paths();
            match BeatModel::load(&library, &installed.path, wanted()) {
                Ok(model) => {
                    // Which provider actually took the session, and why not CUDA if it did not: a card that is
                    // present but unusable and a card that is absent look the same from outside otherwise.
                    match model.note() {
                        Some(reason) => eprintln!(
                            "dj-engine: beat model ready: {} ({}) — device {}, CUDA refused: {reason}",
                            installed.entry.variant,
                            installed.entry.license,
                            model.device()
                        ),
                        None => eprintln!(
                            "dj-engine: beat model ready: {} ({}) — device {}",
                            installed.entry.variant,
                            installed.entry.license,
                            model.device()
                        ),
                    }
                    *LOADED.lock().unwrap_or_else(|error| error.into_inner()) =
                        Some((model.device(), model.note().map(str::to_string)));
                    session.model = Some(model);
                }
                Err(error) => {
                    *LOADED.lock().unwrap_or_else(|error| error.into_inner()) = None;
                    eprintln!("dj-engine: {error}; using the built-in detector");
                }
            }
        }
    }
    session.model.as_mut().map(work)
}

/// Объявить установленную модель в состоянии движка: с первой публикации после старта.
///
/// Без этого снапшот молчит до первой команды модели, и экран после рестарта показывает «built-in»
/// поверх установленной модели.
pub fn seed_model(cells: &crate::StateCells, root: &Path) {
    cells.set_model(installed_status_at(root));
}

/// Сказать в журнал при старте, чем будет считаться сетка.
///
/// Без этой строки тихий откат неотличим от работающей модели: установленная модель без библиотеки
/// ONNX Runtime молчит, и «новые методы не помогли» ищут в детекторе, а не в отсутствующем файле.
pub fn announce() {
    let status = installed_status();
    if status.variant.is_empty() {
        eprintln!("dj-engine: no beat model installed — the grid comes from the built-in detector");
        return;
    }
    match library() {
        Some(path) => eprintln!(
            "dj-engine: beat model {} ({}) from {}, device asked for: {}",
            status.variant,
            status.license,
            path.display(),
            asked_for()
        ),
        None => eprintln!(
            "dj-engine: beat model {} is installed but {} was not found — using the built-in detector \
             (put the library next to the engine or set ORT_DYLIB_PATH)",
            status.variant,
            library_names()[0]
        ),
    }
}

/// Путь к артефакту установленной модели: для диагностических прогонов, которые грузят её сами.
pub fn installed_artifact() -> Option<PathBuf> {
    installed().map(|installed| installed.path)
}

/// Что известно про модель прямо сейчас: для снапшота.
pub fn installed_status() -> dj_domain::ModelStatus {
    installed_status_at(&Store::default_root())
}

/// То же, но для явно названного хранилища: так это проверяется без переменных окружения.
pub fn installed_status_at(root: &Path) -> dj_domain::ModelStatus {
    let Ok(manifest) = parse_manifest(MANIFEST) else {
        return dj_domain::ModelStatus::default();
    };
    let store = Store::new(root);
    let present: Vec<&ModelEntry> = manifest
        .model
        .iter()
        .filter(|entry| store.is_installed(entry))
        .collect();
    match prefer(present) {
        Some(entry) => dj_domain::ModelStatus {
            variant: entry.variant.clone(),
            license: entry.license.clone(),
            device: loaded_device().unwrap_or_default(),
            busy: false,
            runtime: runtime_installed_at(root),
            error: String::new(),
        },
        None => dj_domain::ModelStatus {
            runtime: runtime_installed_at(root),
            ..dj_domain::ModelStatus::default()
        },
    }
}

/// Всё, что нужно рантайму этой платформы, лежит в указанном хранилище.
pub fn runtime_installed_at(root: &Path) -> bool {
    let store = Store::new(root);
    let entries = runtime_entries();
    !entries.is_empty() && entries.iter().all(|entry| store.is_installed(entry))
}

/// Поставить рантайм в названное хранилище: одна кнопка — весь набор этой платформы.
pub fn install_runtime_at(root: &Path) -> Result<usize, String> {
    let store = Store::new(root);
    let mut installed = 0;
    for entry in runtime_entries() {
        if store.is_installed(&entry) {
            continue;
        }
        eprintln!(
            "dj-engine: installing {} {} ({:.0} MB)",
            entry.title,
            entry.version,
            entry.bytes as f64 / (1024.0 * 1024.0)
        );
        dj_models::install(&entry, &store).map_err(|error| format!("{}: {error}", entry.title))?;
        installed += 1;
    }
    Ok(installed)
}

/// Убрать рантайм из названного хранилища.
pub fn remove_runtime_at(root: &Path) -> Result<usize, String> {
    let store = Store::new(root);
    let mut removed = 0;
    for entry in runtime_entries() {
        if !store.is_installed(&entry) {
            continue;
        }
        store
            .remove(&entry)
            .map_err(|error| format!("{}: {error}", entry.title))?;
        removed += 1;
    }
    Ok(removed)
}

/// Скачать величину в хранилище пользователя.
pub fn download(variant: &str) -> Result<dj_domain::ModelStatus, String> {
    let manifest = parse_manifest(MANIFEST).map_err(|error| error.to_string())?;
    let entry = manifest
        .model
        .iter()
        .find(|entry| entry.variant == variant)
        .ok_or_else(|| format!("в манифесте нет величины {variant}"))?;
    let store = Store::new(Store::default_root());
    dj_models::install(entry, &store).map_err(|error| error.to_string())?;
    invalidate();
    Ok(installed_status())
}

/// Удалить величину из хранилища пользователя.
pub fn remove(variant: &str) -> Result<dj_domain::ModelStatus, String> {
    let manifest = parse_manifest(MANIFEST).map_err(|error| error.to_string())?;
    let entry = manifest
        .model
        .iter()
        .find(|entry| entry.variant == variant)
        .ok_or_else(|| format!("в манифесте нет величины {variant}"))?;
    let store = Store::new(Store::default_root());
    store.remove(entry).map_err(|error| error.to_string())?;
    invalidate();
    Ok(installed_status())
}

/// Каким путём считается сетка: для журнала и проверок.
pub fn source() -> &'static str {
    match installed() {
        Some(installed) if with_model(|_| ()).is_some() => match installed.entry.variant.as_str() {
            "full" => "beat model full",
            "small" => "beat model small",
            _ => "beat model",
        },
        _ => "built-in detector",
    }
}

/// How many files have been decoded for their tempo since the process started: the loader skips the
/// measurement when the record already holds a grid, and this is how a test knows it did.
static MEASURED: AtomicUsize = AtomicUsize::new(0);

/// Files decoded for tempo since the process started.
pub fn measurements() -> usize {
    MEASURED.load(Ordering::Relaxed)
}

/// Сетка трека: уровень от модели, если она есть, иначе свой замер.
pub fn analyse(path: &Path) -> Option<Tempo> {
    MEASURED.fetch_add(1, Ordering::Relaxed);
    // Which path measured this file: the external model or the built-in detector. Without this line a wrong grid on
    // a machine we cannot see is indistinguishable from a wrong grid anywhere, and the two have different causes
    // (owner's report, Windows, 2026-11-20).
    crate::log::info(format!("{}: grid by {}", path.display(), source()));
    let (mono, rate) = match dj_analysis::tempo::decode_mono(path) {
        Ok(decoded) => decoded,
        Err(error) => {
            crate::log::error(format!("{}: {error}", path.display()));
            return None;
        }
    };
    // Один проход по модели: из одних активаций и уровень, и доли. Два прохода стоили вдвое.
    //
    // Модель может не посчитать и после удачной загрузки: на 5060 Ti сессия с CUDA отказала в памяти посреди
    // MatMul (замер владельца, 11.12), и тогда весь трек уходил к классическому детектору. Теперь отказ пробует
    // тот же `.onnx` на CPU один раз и остаётся там до конца процесса: видеокарта, которая отказала, — не повод
    // мерить хуже, и не повод спрашивать её на каждом треке.
    let run_once =
        || with_model(|model| prior_and_beats(model, &mono, rate, &DbnConfig::default()));
    let (guess, model_beats) = match run_once() {
        Some(Ok(decoded)) => decoded,
        Some(Err(error)) => {
            crate::log::error(format!(
                "{}: {error}; the rest of the run counts on CPU",
                path.display()
            ));
            fall_back_to_cpu();
            match run_once() {
                Some(Ok(decoded)) => decoded,
                Some(Err(error)) => {
                    crate::log::error(format!("{}: {error}", path.display()));
                    (None, Vec::new())
                }
                None => (None, Vec::new()),
            }
        }
        None => (None, Vec::new()),
    };
    let prior = guess.map(|guess| LevelPrior {
        bpm: guess.bpm,
        tolerance: 0.02,
        anchor: Some(guess.anchor),
    });
    // Доли модели — предложение, а не ответ: сетку по ним принимает арбитраж по онсетам (провал
    // темпа проходит, дрожание декодера на ровном треке — нет). Без модели это прежний путь.
    dj_analysis::tempo::detect_with_prior_and_beats(&mono, rate, prior.as_ref(), Some(&model_beats))
}
