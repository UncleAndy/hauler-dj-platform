//! Внешние модели удара: манифест, хранилище, проверка и загрузка.
//!
//! В репозитории весов нет и не будет (ADR-0012). Здесь только то, что нужно, чтобы скачать модель
//! по запросу пользователя, убедиться, что пришли именно те байты, и решить, какую модель брать,
//! если их несколько. Сетевой клиент живёт в этом крейте и только здесь: путь анализа без модели
//! его не касается.
//!
//! Решение о выборе — по доступности (ADR-0012, «Две величины одной модели»): есть `full` — работает
//! он, есть только `small` — он, нет ни одного — классический детектор.

use std::fmt;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

/// A file that must sit beside the model, such as ONNX external data.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct Companion {
    /// The file name the graph expects; a bare name, never a path.
    pub filename: String,
    /// Where to download it.
    pub artifact: String,
    /// Size in bytes, as the check expects it.
    pub bytes: u64,
    /// SHA-256 of the file, lower-case hexadecimal.
    pub sha256: String,
}

/// Одна запись манифеста: что скачать, чем проверить и что показать пользователю.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct ModelEntry {
    /// Идентификатор модели, одинаковый у всех её величин.
    pub id: String,
    /// Величина: `full` или `small`. По ней решается выбор и лежит каталог.
    pub variant: String,
    /// Человеческое название для экрана загрузки.
    pub title: String,
    /// Версия артефакта.
    pub version: String,
    /// Формат артефакта: `onnx` — один файл, `tgz`/`zip` — архив, из которого берутся `files`.
    pub format: String,
    /// Платформа, на которой запись имеет смысл: `linux`, `windows`, `macos`. Пусто — на всех (модели).
    #[serde(default)]
    pub platform: Option<String>,
    /// Что взять из архива: имена или маски по имени файла (`onnxruntime.dll`, `cudnn*.dll`). Пусто — артефакт
    /// кладётся файлом, как модель.
    #[serde(default)]
    pub files: Vec<String>,
    /// Подкаталог каталога записи, куда лечь извлечённому: `lib`. Пусто — сам каталог записи.
    #[serde(default)]
    pub into: Option<String>,
    /// Размер артефакта в байтах, как его ждёт проверка.
    pub bytes: u64,
    /// SHA-256 артефакта, шестнадцатеричной строкой в нижнем регистре.
    pub sha256: String,
    /// Откуда скачивать.
    pub artifact: String,
    /// Files that must sit beside the model, such as ONNX external data.
    #[serde(default)]
    pub companions: Vec<Companion>,
    /// Первоисточник модели: по нему сверяют, что артефакт — производное именно его.
    pub source: String,
    /// Лицензия артефакта в нотации SPDX.
    pub license: String,
    /// Ссылка на текст лицензии.
    pub license_url: String,
    /// Атрибуция: кого называть.
    pub attribution: String,
}

/// Манифест целиком: версия схемы и записи.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct Manifest {
    /// Версия схемы манифеста.
    pub version: u32,
    /// Тег релиза, в котором лежат артефакты.
    #[serde(default)]
    pub release_tag: Option<String>,
    /// Записи моделей.
    #[serde(default)]
    pub model: Vec<ModelEntry>,
}

/// Что пошло не так при разборе, проверке или загрузке.
#[derive(Debug)]
pub enum ModelError {
    /// Манифест не читается или в нём нет записей.
    Manifest(String),
    /// Файл не найден там, где его ждут.
    Missing(PathBuf),
    /// Размер не тот, что в манифесте.
    Size {
        /// Сколько байт в манифесте.
        expected: u64,
        /// Сколько байт на диске.
        actual: u64,
    },
    /// Хэш не тот, что в манифесте.
    Checksum {
        /// Что ждали.
        expected: String,
        /// Что получили.
        actual: String,
    },
    /// Сеть или диск.
    Io(String),
}

impl fmt::Display for ModelError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ModelError::Manifest(reason) => write!(formatter, "манифест: {reason}"),
            ModelError::Missing(path) => write!(formatter, "нет файла {}", path.display()),
            ModelError::Size { expected, actual } => {
                write!(formatter, "размер {actual} вместо {expected}")
            }
            ModelError::Checksum { expected, actual } => {
                write!(formatter, "sha256 {actual} вместо {expected}")
            }
            ModelError::Io(reason) => write!(formatter, "{reason}"),
        }
    }
}

impl std::error::Error for ModelError {}

impl From<io::Error> for ModelError {
    fn from(error: io::Error) -> Self {
        ModelError::Io(error.to_string())
    }
}

/// Разобрать манифест из текста.
pub fn parse_manifest(text: &str) -> Result<Manifest, ModelError> {
    let manifest: Manifest =
        toml::from_str(text).map_err(|error| ModelError::Manifest(error.to_string()))?;
    if manifest.model.is_empty() {
        return Err(ModelError::Manifest("ни одной записи".to_string()));
    }
    for entry in &manifest.model {
        if entry.sha256.len() != 64 || !entry.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(ModelError::Manifest(format!(
                "у записи {} неверный sha256",
                entry.variant
            )));
        }
        if entry.bytes == 0 {
            return Err(ModelError::Manifest(format!(
                "у записи {} нулевой размер",
                entry.variant
            )));
        }
        for companion in &entry.companions {
            if companion.filename.is_empty()
                || companion.filename.contains('/')
                || companion.filename.contains('\\')
                || companion.filename == ".."
            {
                return Err(ModelError::Manifest(format!(
                    "у записи {} плохое имя компаньона",
                    entry.variant
                )));
            }
            if companion.bytes == 0
                || companion.sha256.len() != 64
                || !companion.sha256.chars().all(|c| c.is_ascii_hexdigit())
            {
                return Err(ModelError::Manifest(format!(
                    "у компаньона {} записи {} плохая проверка",
                    companion.filename, entry.variant
                )));
            }
        }
    }
    Ok(manifest)
}

/// Хранилище моделей: `<корень>/<id>/<величина>/<версия>/model.onnx`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// Хранилище в заданном каталоге.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Store { root: root.into() }
    }

    /// Хранилище по умолчанию: `$XDG_DATA_HOME/hauler-dj/models`.
    pub fn default_root() -> PathBuf {
        let base = dj_paths::data_dir().unwrap_or_else(|| PathBuf::from(".local/share"));
        base.join("hauler-dj").join("models")
    }

    /// Каталог записи.
    pub fn dir(&self, entry: &ModelEntry) -> PathBuf {
        self.root
            .join(&entry.id)
            .join(&entry.variant)
            .join(&entry.version)
    }

    /// Путь артефакта записи.
    pub fn path(&self, entry: &ModelEntry) -> PathBuf {
        let canonical = self.dir(entry).join("model.onnx");
        if canonical.is_file() {
            return canonical;
        }
        // The split export keeps its original name (`htdemucs_6s.onnx`). A manifest
        // artifact lands as `model.onnx`, but a locally copied model may not.
        let directory = self.dir(entry);
        if let Ok(entries) = fs::read_dir(directory) {
            let mut found = entries.flatten().filter_map(|item| {
                let path = item.path();
                let name = path.file_name()?.to_str()?;
                (path.is_file() && name.ends_with(".onnx")).then_some(path)
            });
            if let Some(path) = found.next()
                && found.next().is_none()
            {
                return path;
            }
        }
        canonical
    }

    /// Where a companion file lives: beside the model, under the name the graph names.
    pub fn companion_path(&self, entry: &ModelEntry, companion: &Companion) -> PathBuf {
        self.dir(entry).join(&companion.filename)
    }

    /// Куда лежит то, что извлекли из архива (или сам артефакт, если он — файл).
    pub fn payload_dir(&self, entry: &ModelEntry) -> PathBuf {
        match &entry.into {
            Some(inside) if !inside.is_empty() => self.dir(entry).join(inside),
            _ => self.dir(entry),
        }
    }

    /// Отметка «архив разложен»: хэш артефакта, из которого это сделано.
    pub fn marker(&self, entry: &ModelEntry) -> PathBuf {
        self.dir(entry).join(".installed")
    }

    /// Лежит ли файл и совпадает ли размер; для архива — разложен ли он из того самого артефакта.
    pub fn is_installed(&self, entry: &ModelEntry) -> bool {
        if entry.files.is_empty() {
            let Ok(metadata) = fs::metadata(self.path(entry)) else {
                return false;
            };
            if !metadata.is_file() || metadata.len() != entry.bytes {
                return false;
            }
            return entry.companions.iter().all(|companion| {
                fs::metadata(self.companion_path(entry, companion))
                    .is_ok_and(|metadata| metadata.is_file() && metadata.len() == companion.bytes)
            });
        }
        // Every name the entry asked for must be in the payload. The marker says which archive it came from; a
        // runtime unpacked by `scripts/ort-runtime.sh` carries no marker and is installed all the same, so the
        // payload is what decides.
        // A pin that moved is not an install: the archive on disk is the old one, and the next request must fetch the
        // new one instead of answering "already there".
        if let Ok(said) = fs::read_to_string(self.marker(entry))
            && !said.trim().eq_ignore_ascii_case(&entry.sha256)
        {
            return false;
        }
        let dir = self.payload_dir(entry);
        let Ok(read) = fs::read_dir(&dir) else {
            return false;
        };
        let names: Vec<String> = read
            .filter_map(|found| found.ok())
            .filter(|found| found.path().is_file())
            .filter_map(|found| found.file_name().into_string().ok())
            .collect();
        entry
            .files
            .iter()
            .all(|pattern| names.iter().any(|name| matches_name(pattern, name)))
            && entry.companions.iter().all(|companion| {
                fs::metadata(self.companion_path(entry, companion))
                    .is_ok_and(|metadata| metadata.is_file() && metadata.len() == companion.bytes)
            })
    }

    /// Сверить установленный файл с манифестом по размеру и SHA-256.
    pub fn verify(&self, entry: &ModelEntry) -> Result<(), ModelError> {
        let path = self.path(entry);
        let metadata = fs::metadata(&path).map_err(|_| ModelError::Missing(path.clone()))?;
        if metadata.len() != entry.bytes {
            return Err(ModelError::Size {
                expected: entry.bytes,
                actual: metadata.len(),
            });
        }
        let actual = sha256_of(&path)?;
        if actual != entry.sha256.to_lowercase() {
            return Err(ModelError::Checksum {
                expected: entry.sha256.clone(),
                actual,
            });
        }
        for companion in &entry.companions {
            let path = self.companion_path(entry, companion);
            let metadata = fs::metadata(&path).map_err(|_| ModelError::Missing(path.clone()))?;
            if metadata.len() != companion.bytes {
                return Err(ModelError::Size {
                    expected: companion.bytes,
                    actual: metadata.len(),
                });
            }
            let actual = sha256_of(&path)?;
            if actual != companion.sha256.to_lowercase() {
                return Err(ModelError::Checksum {
                    expected: companion.sha256.clone(),
                    actual,
                });
            }
        }
        Ok(())
    }

    /// Убрать установленный артефакт; отсутствие файла — не ошибка.
    pub fn remove(&self, entry: &ModelEntry) -> Result<(), ModelError> {
        let dir = self.dir(entry);
        match fs::remove_dir_all(&dir) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(ModelError::Io(error.to_string())),
        }
    }
}

/// SHA-256 файла, шестнадцатеричной строкой.
pub fn sha256_of(path: &Path) -> Result<String, ModelError> {
    let mut file = fs::File::open(path).map_err(|_| ModelError::Missing(path.to_path_buf()))?;
    let mut hasher = Sha256::new();
    let mut block = vec![0u8; 64 * 1024];
    loop {
        let read = file.read(&mut block)?;
        if read == 0 {
            break;
        }
        hasher.update(&block[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// Какую модель брать, когда их несколько: `full` важнее `small`, `small` важнее ничего.
pub fn prefer<'a>(installed: impl IntoIterator<Item = &'a ModelEntry>) -> Option<&'a ModelEntry> {
    let mut best: Option<&ModelEntry> = None;
    for entry in installed {
        let better = match best {
            None => true,
            Some(current) => rank(entry) > rank(current),
        };
        if better {
            best = Some(entry);
        }
    }
    best
}

/// Вес величины: больше — предпочтительнее.
fn rank(entry: &ModelEntry) -> u8 {
    match entry.variant.as_str() {
        "full" => 2,
        "small" => 1,
        _ => 0,
    }
}

/// Скачать артефакт записи в хранилище и проверить его.
///
/// Файл пишется рядом (`.part`) и переименовывается только после сверки хэша: недокачанный или
/// подменённый артефакт не должен оказаться там, откуда его возьмут. Запись с `files` — это архив: он
/// проверяется так же, а из него в `payload_dir` ложатся только названные файлы, и в каталоге остаётся отметка
/// с хэшем, по которой `is_installed` и отвечает.
pub fn install(entry: &ModelEntry, store: &Store) -> Result<PathBuf, ModelError> {
    if entry.files.is_empty() {
        return install_file(entry, store);
    }
    install_archive(entry, store)
}

/// Скачать артефакт-файл (модель) в хранилище.
pub fn install_file(entry: &ModelEntry, store: &Store) -> Result<PathBuf, ModelError> {
    let dir = store.dir(entry);
    fs::create_dir_all(&dir)?;
    let final_path = store.path(entry);
    let part_path = final_path.with_extension("onnx.part");

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(900)))
        .build()
        .new_agent();
    let mut response = agent
        .get(&entry.artifact)
        .call()
        .map_err(|error| ModelError::Io(format!("{}: {error}", entry.artifact)))?;
    let mut reader = response.body_mut().as_reader();
    let mut file = fs::File::create(&part_path)?;
    let mut hasher = Sha256::new();
    let mut block = vec![0u8; 64 * 1024];
    let mut written = 0u64;
    loop {
        let read = reader.read(&mut block)?;
        if read == 0 {
            break;
        }
        hasher.update(&block[..read]);
        file.write_all(&block[..read])?;
        written += read as u64;
    }
    file.flush()?;
    drop(file);

    if written != entry.bytes {
        let _ = fs::remove_file(&part_path);
        return Err(ModelError::Size {
            expected: entry.bytes,
            actual: written,
        });
    }
    let actual = format!("{:x}", hasher.finalize());
    if actual != entry.sha256.to_lowercase() {
        let _ = fs::remove_file(&part_path);
        return Err(ModelError::Checksum {
            expected: entry.sha256.clone(),
            actual,
        });
    }
    fs::rename(&part_path, &final_path)?;
    for companion in &entry.companions {
        let target = store.companion_path(entry, companion);
        if let Err(error) = download_checked(
            &companion.artifact,
            companion.bytes,
            &companion.sha256,
            &target,
        ) {
            let _ = fs::remove_file(&final_path);
            let _ = fs::remove_file(&target);
            return Err(error);
        }
    }
    Ok(final_path)
}

/// Скачать архив, сверить байты и хэш, разложить названные файлы и записать отметку.
fn install_archive(entry: &ModelEntry, store: &Store) -> Result<PathBuf, ModelError> {
    let dir = store.dir(entry);
    fs::create_dir_all(&dir)?;
    let payload = store.payload_dir(entry);
    // Распаковка идёт в соседний каталог и переезжает на место только целиком: недописанный (кончился диск, упал
    // процесс) архив не должен выглядеть установленным — проба 12.12 показала ровно это.
    let staging = dir.join(".payload.part");
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    let part = dir.join(".artifact.part");
    download_checked(&entry.artifact, entry.bytes, &entry.sha256, &part)?;
    let unpacked = match entry.format.to_ascii_lowercase().as_str() {
        "zip" => extract_zip(entry, &part, &staging),
        "tgz" | "tar.gz" => extract_tgz(entry, &part, &staging),
        other => Err(ModelError::Manifest(format!(
            "формат {other} не распаковывается"
        ))),
    };
    let _ = fs::remove_file(&part);
    if let Err(error) = unpacked {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    for companion in &entry.companions {
        if let Err(error) = download_checked(
            &companion.artifact,
            companion.bytes,
            &companion.sha256,
            &staging.join(&companion.filename),
        ) {
            let _ = fs::remove_dir_all(&staging);
            return Err(error);
        }
    }
    // Замена полезной нагрузки: старый каталог уходит только когда новый уже собран.
    if payload.exists() {
        let _ = fs::remove_dir_all(&payload);
    }
    if payload == staging {
        // `into` пустой: полезная нагрузка — сам каталог записи, тогда переезд невозможен.
        fs::write(
            store.marker(entry),
            format!("{}\n", entry.sha256.to_lowercase()),
        )?;
        return Ok(payload);
    }
    fs::rename(&staging, &payload)?;
    fs::write(
        store.marker(entry),
        format!("{}\n", entry.sha256.to_lowercase()),
    )?;
    Ok(payload)
}

/// Скачать артефакт в названный файл, сверяя размер и SHA-256 по дороге.
fn download_checked(url: &str, bytes: u64, sha256: &str, target: &Path) -> Result<(), ModelError> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(1800)))
        .build()
        .new_agent();
    let mut response = agent
        .get(url)
        .call()
        .map_err(|error| ModelError::Io(format!("{url}: {error}")))?;
    let mut reader = response.body_mut().as_reader();
    let mut file = fs::File::create(target)?;
    let mut hasher = Sha256::new();
    let mut block = vec![0u8; 64 * 1024];
    let mut written = 0u64;
    loop {
        let read = reader.read(&mut block)?;
        if read == 0 {
            break;
        }
        hasher.update(&block[..read]);
        file.write_all(&block[..read])?;
        written += read as u64;
    }
    file.flush()?;
    drop(file);
    if written != bytes {
        let _ = fs::remove_file(target);
        return Err(ModelError::Size {
            expected: bytes,
            actual: written,
        });
    }
    let actual = format!("{:x}", hasher.finalize());
    if actual != sha256.to_lowercase() {
        let _ = fs::remove_file(target);
        return Err(ModelError::Checksum {
            expected: sha256.to_string(),
            actual,
        });
    }
    Ok(())
}

/// Нужен ли файл из архива: запись перечисляет имена или маски по имени (`cudnn*.dll`).
fn wanted(entry: &ModelEntry, path: &str) -> Option<String> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_string();
    if name.is_empty() {
        return None;
    }
    let wanted = entry
        .files
        .iter()
        .any(|pattern| matches_name(pattern, &name));
    wanted.then_some(name)
}

/// Сравнение имени с маской: без `*` — точное, иначе куски между `*` идут по порядку, первый — от начала, последний
/// держит конец. Регистр не важен: это имена DLL.
fn matches_name(pattern: &str, name: &str) -> bool {
    let (pattern, name) = (pattern.to_ascii_lowercase(), name.to_ascii_lowercase());
    let pieces: Vec<&str> = pattern.split('*').collect();
    if pieces.len() == 1 {
        return pieces[0] == name;
    }
    let mut rest = name.as_str();
    for (index, piece) in pieces.iter().enumerate() {
        if piece.is_empty() {
            continue;
        }
        let last = index == pieces.len() - 1;
        if index == 0 {
            let Some(tail) = rest.strip_prefix(piece) else {
                return false;
            };
            rest = tail;
            continue;
        }
        if last {
            return rest.ends_with(piece) && rest.len() >= piece.len();
        }
        match rest.find(piece) {
            Some(at) => rest = &rest[at + piece.len()..],
            None => return false,
        }
    }
    true
}

/// Разложить zip: каталоги пропускаются, берутся только `files`.
fn extract_zip(entry: &ModelEntry, archive: &Path, payload: &Path) -> Result<(), ModelError> {
    let file = fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|error| ModelError::Io(format!("{}: {error}", archive.display())))?;
    for index in 0..zip.len() {
        let mut member = zip
            .by_index(index)
            .map_err(|error| ModelError::Io(error.to_string()))?;
        if member.is_dir() {
            continue;
        }
        let Some(name) = wanted(entry, member.name()) else {
            continue;
        };
        let mut out = fs::File::create(payload.join(&name))?;
        io::copy(&mut member, &mut out)?;
    }
    Ok(())
}

/// Разложить tgz: та же маска, и с одной оговоркой — в архиве ONNX Runtime `libonnxruntime.so` это **симлинк**, и не
/// один: `.so` → `.so.1` → `.so.1.32.0`. Загрузчик ищет короткое имя, поэтому цепочка разыменовывается до файла, и
/// этот файл ложится под коротким именем (проба 12.12: без этого в каталоге оказывались только два провайдера, и
/// рантайм честно считался неустановленным).
fn extract_tgz(entry: &ModelEntry, archive: &Path, payload: &Path) -> Result<(), ModelError> {
    // Сколько звеньев в цепочке — столько и разыменовываем; глубже восьми не бывает.
    const CHAIN: usize = 8;
    let basename =
        |path: &str| -> String { path.rsplit(['/', '\\']).next().unwrap_or(path).to_string() };

    // Проход первый: симлинки архива и имена, которые просят маски.
    let mut links: Vec<(String, String)> = Vec::new();
    let mut asked: Vec<String> = Vec::new();
    {
        let file = fs::File::open(archive)?;
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
        for member in tar
            .entries()
            .map_err(|error| ModelError::Io(error.to_string()))?
        {
            let member = member.map_err(|error| ModelError::Io(error.to_string()))?;
            let path = member
                .path()
                .map_err(|error| ModelError::Io(error.to_string()))?
                .to_string_lossy()
                .into_owned();
            if member.header().entry_type().is_symlink() {
                // Имя симлинка просится маской — он и есть то имя, под которым нужен файл.
                if let Some(named) = wanted(entry, &path) {
                    asked.push(named);
                }
                if let Ok(Some(target)) = member.link_name() {
                    links.push((basename(&path), basename(&target.to_string_lossy())));
                }
            } else if member.header().entry_type().is_file()
                && let Some(named) = wanted(entry, &path)
            {
                asked.push(named);
            }
        }
    }

    // Куда ведёт цепочка, начатая каждым звеном.
    let mut resolved: Vec<(String, String)> = Vec::new();
    for (start, _) in &links {
        let mut current = start.clone();
        for _ in 0..CHAIN {
            match links.iter().find(|(name, _)| name == &current) {
                Some((_, next)) => current = next.clone(),
                None => break,
            }
        }
        resolved.push((start.clone(), current));
    }

    // Проход второй: файл ложится под своим именем, если оно просится, и под каждым коротким именем, чья цепочка
    // ведёт сюда.
    let file = fs::File::open(archive)?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(file));
    for member in tar
        .entries()
        .map_err(|error| ModelError::Io(error.to_string()))?
    {
        let mut member = member.map_err(|error| ModelError::Io(error.to_string()))?;
        if !member.header().entry_type().is_file() {
            continue;
        }
        let path = member
            .path()
            .map_err(|error| ModelError::Io(error.to_string()))?
            .to_string_lossy()
            .into_owned();
        let name = basename(&path);
        let mut names: Vec<String> = Vec::new();
        if let Some(named) = wanted(entry, &path) {
            names.push(named);
        }
        for (short, target) in &resolved {
            if target == &name && asked.iter().any(|want| want == short) {
                names.push(short.clone());
            }
        }
        if names.is_empty() {
            continue;
        }
        let mut bytes = Vec::new();
        io::copy(&mut member, &mut bytes)?;
        names.sort();
        names.dedup();
        for name in names {
            fs::write(payload.join(name), &bytes)?;
        }
    }
    Ok(())
}

/// Платформа этой сборки так, как её пишет манифест.
pub fn platform() -> &'static str {
    std::env::consts::OS
}

/// Записи манифеста, которые имеют смысл на этой платформе.
pub fn entries_here<'a>(manifest: &'a Manifest) -> impl Iterator<Item = &'a ModelEntry> + 'a {
    let here = platform();
    manifest.model.iter().filter(move |entry| {
        entry
            .platform
            .as_deref()
            .is_none_or(|wanted| wanted.eq_ignore_ascii_case(here))
    })
}
