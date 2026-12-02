//! Жанры как список (DJP-MEDIA-004).
//!
//! Тег хранит одну строку, а коллекции нужен список: диджей фильтрует по жанру, и трек может
//! принадлежать нескольким. Разбор идёт по словарю составных названий: «Melodic House» и «Drum & Bass»
//! — один жанр, а не два слова, и «Electro Dance Pop International Pop Disco» — набор из четырёх.
//!
//! Правила (решения владельца 02.12):
//!
//! * куски тега делятся по `,` `;` `/` `|` и переводу строки; `&` внутри имени — часть имени;
//! * самое длинное известное словарю название побеждает: три слова, два, одно;
//! * неизвестное слово, за которым сразу идёт известный стиль, склеивается с ним в один стиль
//!   (`International` + `Pop` → `International Pop`), а если за ним ничего нет — остаётся своим стилем;
//! * стоп-слова (`various`, `misc`, `unknown`…) стилем не становятся;
//! * трек, у которого стиля не осталось, получает метку [`UNKNOWN_STYLE`], чтобы не пропасть из
//!   фильтрации;
//! * разбор идемпотентен: разобрать склеенный список ещё раз — тот же список.
//!
//! Словарь — справочник, а не содержимое таблицы: в базу попадают только стили, встреченные в треках.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// Самое длинное имя, которое ещё может быть жанром: абзац в теге — не список жанров.
pub const MAX_NAME_CHARS: usize = 64;

/// Сколько жанров может нести один трек. Дальше тег — описание, а не перечисление.
pub const MAX_GENRES: usize = 16;

/// Метка трека, у которого стиля не осталось: без неё он выпадает из фильтрации по стилям.
pub const UNKNOWN_STYLE: &str = "<Unknown>";

/// Сколько неизвестных слов подряд может слиться в одно название.
const MAX_UNKNOWN_RUN: usize = 3;

/// Словарь: два файла данных, вкомпилированных в библиотеку.
///
/// `genres-musicbrainz.txt` — список жанров MusicBrainz (имена, снимок), `genres-extra.txt` — имена,
/// которых там нет, и секция `[aliases]` с тем, как жанр пишут в тегах на самом деле.
const DICTIONARY_FILES: [&str; 2] = [
    include_str!("../data/genres-musicbrainz.txt"),
    include_str!("../data/genres-extra.txt"),
];

/// Стоп-слова: заполнители поля, а не стили.
const STOP_WORDS_FILE: &str = include_str!("../data/genres-stopwords.txt");

/// Слова, которые внутри названия пишутся строчными: «Drum and Bass», а не «Drum And Bass».
const SMALL_WORDS: [&str; 13] = [
    "and", "of", "the", "a", "an", "in", "on", "for", "with", "de", "da", "do", "vs",
];

/// Один жанр, готовый для индекса: написание и ключ, который делает два написания одним.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenreName {
    /// Имя так, как его называет словарь (или как его написал тег, если словарь не знает).
    pub name: String,
    /// `name`, приведённое к тождеству: `R&B` == `r b` == `R & B`.
    pub key: String,
}

/// Ключ жанра: нижний регистр, любой разделитель (`-`, `&`, `_`, `+`, `/`, `'`) — пробел.
///
/// Один ключ — один жанр: `Dance-Pop`, `dance pop` и `DANCE/POP` дают `dance pop`.
pub fn key_of(raw: &str) -> String {
    let mut key = String::with_capacity(raw.len());
    let mut space = true;
    for character in raw.chars() {
        if character.is_alphanumeric() {
            for lower in character.to_lowercase() {
                key.push(lower);
            }
            space = false;
        } else if !space {
            key.push(' ');
            space = true;
        }
    }
    while key.ends_with(' ') {
        key.pop();
    }
    key
}

/// Сколько имён знает словарь. Не меняется от разбора: словарь — только для чтения.
pub fn dictionary_len() -> usize {
    dictionary().len()
}

/// Знает ли словарь такое название. Нужно отчёту переобработки: имена, которых нет, — кандидаты в словарь.
pub fn is_known(name: &str) -> bool {
    dictionary().contains_key(&key_of(name))
}

/// Одно имя, готовое для индекса: обрезано, пробелы схлопнуты, в пределах длины.
///
/// Возвращает `None`, когда из строки жанр не получается: пусто или абзац вместо имени.
pub fn normalise(raw: &str) -> Option<GenreName> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return None;
    }
    let key = key_of(&name);
    if key.is_empty() {
        return None;
    }
    Some(GenreName { name, key })
}

/// Разобрать тег жанра на список жанров.
///
/// Отдельно идущие куски тега — всегда разные жанры; внутри куска самое длинное известное название
/// побеждает, неизвестное слово склеивается со стилем за ним, а одинокое неизвестное остаётся стилем.
/// Пустой тег и тег из одних стоп-слов дают метку [`UNKNOWN_STYLE`], а не пустой список: трек должен
/// находиться фильтром по стилю.
pub fn split(raw: &str) -> Vec<GenreName> {
    let mut genres: Vec<GenreName> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for piece in raw.split([',', ';', '/', '|', '\n']) {
        let words: Vec<&str> = piece.split_whitespace().collect();
        let mut at = 0;
        while at < words.len() && genres.len() < MAX_GENRES {
            if let Some((span, style)) = lookup(&words, at) {
                push(&mut genres, &mut seen, &style);
                at += span;
                continue;
            }
            let mut run = vec![words[at]];
            let mut after = at + 1;
            while after < words.len()
                && run.len() < MAX_UNKNOWN_RUN
                && lookup(&words, after).is_none()
            {
                run.push(words[after]);
                after += 1;
            }
            let unknown = title_case(&run);
            if let Some((span, style)) = lookup(&words, after) {
                // Unknown word, style right after it: one combined style, not a lone stray word.
                let combined = format!("{unknown} {style}");
                if push(&mut genres, &mut seen, &combined) {
                    at = after + span;
                    continue;
                }
            }
            push(&mut genres, &mut seen, &unknown);
            at = after;
        }
        if genres.len() >= MAX_GENRES {
            break;
        }
    }
    if !genres.is_empty() {
        return genres;
    }
    // Nothing usable in the tag at all: one visible mark, so the track is still reachable by style.
    if let Some(marker) = normalise(UNKNOWN_STYLE) {
        genres.push(marker);
    }
    genres
}

/// Положить жанр в список, если он настоящий и ещё не встречался. `false` — имя не годится.
fn push(genres: &mut Vec<GenreName>, seen: &mut HashSet<String>, raw: &str) -> bool {
    let Some(genre) = normalise(raw) else {
        return false;
    };
    if stop_words().contains(&genre.key) {
        return true;
    }
    if seen.insert(genre.key.clone()) {
        genres.push(genre);
    }
    true
}

/// Самое длинное известное название, начинающееся с `words[at]`: три слова, два, одно.
fn lookup(words: &[&str], at: usize) -> Option<(usize, String)> {
    let dictionary = dictionary();
    for span in (1..=3).rev() {
        let end = at + span;
        if end > words.len() {
            continue;
        }
        let phrase = words[at..end].join(" ");
        if let Some(display) = dictionary.get(&key_of(&phrase)) {
            return Some((span, display.clone()));
        }
    }
    None
}

/// «international pop» → «International Pop»: имя из тега приводится к виду, который читает человек.
fn title_case(words: &[&str]) -> String {
    let mut out = String::new();
    for (at, word) in words.iter().enumerate() {
        if at > 0 {
            out.push(' ');
        }
        if at > 0 && SMALL_WORDS.contains(&word.to_lowercase().as_str()) {
            out.push_str(&word.to_lowercase());
            continue;
        }
        let mut characters = word.chars();
        if let Some(first) = characters.next() {
            out.extend(first.to_uppercase());
        }
        out.push_str(&characters.as_str().to_lowercase());
    }
    out
}

/// Словарь ключ → написание. Строится один раз.
fn dictionary() -> &'static HashMap<String, String> {
    static DICTIONARY: OnceLock<HashMap<String, String>> = OnceLock::new();
    DICTIONARY.get_or_init(|| {
        let mut names: HashMap<String, String> = HashMap::new();
        let mut aliases: Vec<(String, String)> = Vec::new();
        for file in DICTIONARY_FILES {
            let mut in_aliases = false;
            for line in file.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if line == "[aliases]" {
                    in_aliases = true;
                    continue;
                }
                if in_aliases {
                    if let Some((left, right)) = line.split_once('=') {
                        aliases.push((key_of(left), key_of(right)));
                    }
                    continue;
                }
                let key = key_of(line);
                if !key.is_empty() {
                    names.entry(key).or_insert_with(|| line.to_owned());
                }
            }
        }
        // Псевдоним ведёт к каноническому имени и вытесняет одноимённую запись: `dnb` в списке
        // MusicBrainz есть, но тег `DnB` должен стать `Drum & Bass`, а не стилем «DnB».
        for (alias, target) in aliases {
            if let Some(display) = names.get(&target).cloned() {
                names.insert(alias, display);
            }
        }
        names
    })
}

/// Стоп-слова ключами: `Various Artists` и `various-artists` — одно и то же.
fn stop_words() -> &'static HashSet<String> {
    static WORDS: OnceLock<HashSet<String>> = OnceLock::new();
    WORDS.get_or_init(|| {
        STOP_WORDS_FILE
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(key_of)
            .filter(|key| !key.is_empty())
            .collect()
    })
}
