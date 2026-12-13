//! Жанры: строка тега разбирается на список по словарю составных названий.
//!
//! Тег жанра — одна строка («House, Techno»), а списку коллекции нужен список. Внутри строки
//! встречаются и наборы («Electro Dance Pop International Pop Disco»), и многословные названия
//! («Melodic House», «Drum & Bass»), поэтому слово словаря длиннее одного побеждает, а неизвестное
//! слово склеивается со стилем за ним. Стиль трека, у которого не осталось ни одного, — `<Unknown>`:
//! иначе композиция пропадает из фильтрации.

#![allow(clippy::expect_used)]

use dj_library::genres::{
    GenreName, MAX_GENRES, MAX_NAME_CHARS, UNKNOWN_STYLE, dictionary_len, split,
};

fn names(raw: &str) -> Vec<String> {
    split(raw).into_iter().map(|genre| genre.name).collect()
}

#[test]
fn a_comma_separated_tag_becomes_two_genres() {
    assert_eq!(names("House, Techno"), vec!["House", "Techno"]);
}

#[test]
fn an_ampersand_does_not_split_a_genre() {
    // «Drum & Bass» — один жанр: `&` соединяет слова, а не перечисляет жанры.
    let genres = split("Drum & Bass");
    assert_eq!(genres.len(), 1);
    assert_eq!(genres[0].name, "Drum & Bass");
    assert_eq!(genres[0].key, "drum bass", "ключ не зависит от разделителя");
}

#[test]
fn the_same_genre_in_another_case_is_one_genre() {
    // Побеждает не первое написание из тега, а имя словаря: иначе один жанр живёт в списке трижды.
    let genres = split("house; House ;HOUSE");
    assert_eq!(genres.len(), 1, "три написания — один жанр");
    assert_eq!(genres[0].name, "House");
    assert_eq!(genres[0].key, "house");
}

#[test]
fn a_slash_separates_and_the_second_name_keeps_its_space() {
    assert_eq!(names("House/Deep House"), vec!["House", "Deep House"]);
}

#[test]
fn an_empty_tag_still_names_a_style() {
    // Пустота в теге — не пустота в коллекции: трек должен находиться фильтром по стилю.
    for raw in ["", "   ", " , ; / "] {
        assert_eq!(names(raw), vec![UNKNOWN_STYLE], "тег {raw:?}");
    }
}

#[test]
fn spaces_inside_a_name_are_collapsed() {
    assert_eq!(names("  Deep   House  "), vec!["Deep House"]);
}

#[test]
fn cyrillic_is_folded_too() {
    let genres = split("Киберфолк, киберфолк");
    assert_eq!(genres.len(), 1);
    assert_eq!(genres[0].name, "Киберфолк");
    assert_eq!(genres[0].key, "киберфолк");
}

#[test]
fn a_russian_spelling_finds_the_english_name() {
    // Решение владельца (02.12): коллекция помечена по-русски, а стиль должен быть один на семейство.
    for (raw, expected) in [
        ("Техно", "Techno"),
        ("Хаус", "House"),
        ("Транс", "Trance"),
        ("Диско", "Disco"),
        ("Поп", "Pop"),
        ("Рок", "Rock"),
        ("Рэп", "Rap"),
        ("Хип-хоп", "Hip Hop"),
        ("Электронная Музыка", "Electronic"),
        ("Танцевальная Музыка", "Dance"),
    ] {
        assert_eq!(names(raw), vec![expected], "тег {raw:?}");
    }
    assert_eq!(names("Поп, Рок"), vec!["Pop", "Rock"]);
    assert_eq!(
        names("Альтернативная Музыка"),
        vec!["Альтернативная Музыка"],
        "голого «alternative» в словаре нет: имя остаётся как есть, но не распадается"
    );
}

#[test]
fn a_tag_with_forty_genres_keeps_the_first_sixteen() {
    let raw = (0..40)
        .map(|index| format!("Genre {index}"))
        .collect::<Vec<_>>()
        .join(",");
    let genres = split(&raw);
    assert_eq!(genres.len(), MAX_GENRES);
    assert_eq!(genres[0].name, "Genre 0");
    assert_eq!(genres[MAX_GENRES - 1].name, "Genre 15");
}

#[test]
fn a_name_longer_than_the_limit_is_not_a_genre() {
    let long = "x".repeat(MAX_NAME_CHARS + 1);
    assert_eq!(
        names(&long),
        vec![UNKNOWN_STYLE],
        "абзац в теге жанра — не жанр, но и не потерянный трек"
    );
}

#[test]
fn a_name_at_the_limit_is_kept() {
    let name = "x".repeat(MAX_NAME_CHARS);
    assert_eq!(split(&name).len(), 1);
}

#[test]
fn the_structured_form_is_public() {
    // Индексу нужны и написание, и ключ: оба приходят из одного вызова.
    let genres: Vec<GenreName> = split("Techno");
    assert_eq!(genres[0].name, "Techno");
    assert_eq!(genres[0].key, "techno");
}

// ---- словарь: составные названия, псевдонимы, склейка, стоп-слова, метка ------------------------

#[test]
fn the_owner_tag_splits_into_four_styles() {
    // Тег владельца (02.12): один набор из пяти слов, два из которых — части составных названий.
    assert_eq!(
        names("Electro Dance Pop International Pop Disco"),
        vec!["Electro", "Dance-Pop", "International Pop", "Disco"]
    );
}

#[test]
fn a_compound_name_from_the_dictionary_does_not_fall_apart() {
    for (raw, expected) in [
        ("Melodic House & Techno", vec!["Melodic House", "Techno"]),
        ("Tech House / Deep House", vec!["Tech House", "Deep House"]),
        ("Nu Skool Breaks", vec!["Nu Skool Breaks"]),
        ("Hip Hop; Trap", vec!["Hip Hop", "Trap"]),
        ("Russian Folk", vec!["Russian Folk"]),
    ] {
        assert_eq!(names(raw), expected, "тег {raw:?}");
    }
}

#[test]
fn a_spelling_the_tags_use_finds_the_canonical_name() {
    // Псевдонимы из `genres-extra.txt`: `dnb` в самом MusicBrainz есть, но это синоним, а не стиль.
    assert_eq!(names("DnB"), vec!["Drum & Bass"]);
    assert_eq!(names("d&b"), vec!["Drum & Bass"]);
    assert_eq!(names("Electro Pop"), vec!["Electro-Pop"]);
    assert_eq!(names("synthpop"), vec!["Synth-Pop"]);
    assert_eq!(names("R&B/Soul"), vec!["R&B", "Soul"]);
    assert_eq!(names("rnb"), vec!["R&B"]);
}

#[test]
fn an_unknown_word_takes_the_style_that_follows_it() {
    // Решение владельца: «International Pop» — один стиль, а не мусорное слово рядом с «Pop».
    assert_eq!(
        names("Electro Dance Pop International Pop Disco"),
        vec!["Electro", "Dance-Pop", "International Pop", "Disco"]
    );
    assert_eq!(
        names("Deep House International Techno"),
        vec!["Deep House", "International Techno"]
    );
}

#[test]
fn an_unknown_word_with_nothing_after_it_is_a_style() {
    assert_eq!(names("House International"), vec!["House", "International"]);
    assert_eq!(names("International"), vec!["International"]);
}

#[test]
fn a_run_of_unknown_words_is_one_name() {
    // Слова, которых нет в словаре, не рассыпаются на буквы: «Zorblax Krell» — одно имя.
    assert_eq!(names("Zorblax Krell"), vec!["Zorblax Krell"]);
}

#[test]
fn a_stop_word_is_not_a_style() {
    for raw in ["Various Artists", "misc", "UNKNOWN", "various-artists"] {
        assert_eq!(names(raw), vec![UNKNOWN_STYLE], "тег {raw:?}");
    }
    assert_eq!(
        names("House, Various Artists"),
        vec!["House"],
        "стоп-слово рядом с настоящим стилем не мешает"
    );
}

#[test]
fn a_track_without_a_style_gets_the_marker() {
    assert_eq!(names(""), vec![UNKNOWN_STYLE]);
    assert_eq!(names("Various Artists"), vec![UNKNOWN_STYLE]);
}

#[test]
fn the_marker_survives_another_split() {
    // Метка — не жанр и её ключ совпадает со стоп-словом, поэтому правило стоит после стоп-фильтра:
    // разбор метки приводит туда же, иначе переобработка меняла бы файлы при каждом прогоне.
    assert_eq!(names(UNKNOWN_STYLE), vec![UNKNOWN_STYLE]);
}

#[test]
fn splitting_does_not_change_the_dictionary() {
    let before = dictionary_len();
    for raw in [
        "Electro Dance Pop International Pop Disco",
        "Vendor Label Style",
        "DnB",
    ] {
        let _ = split(raw);
    }
    assert_eq!(
        dictionary_len(),
        before,
        "словарь — справочник для чтения; комбинированные имена в него не дописываются"
    );
    assert!(before > 2_900, "словарь загрузился: {before} имён");
}

#[test]
fn the_rules_hold_on_every_row_of_the_plan() {
    let rows: [(&str, &[&str]); 15] = [
        (
            "Electro Dance Pop International Pop Disco",
            &["Electro", "Dance-Pop", "International Pop", "Disco"],
        ),
        ("International", &["International"]),
        ("House International", &["House", "International"]),
        ("Nu Skool Breaks", &["Nu Skool Breaks"]),
        ("Melodic House & Techno", &["Melodic House", "Techno"]),
        ("Drum & Bass", &["Drum & Bass"]),
        ("R&B/Soul", &["R&B", "Soul"]),
        ("DnB", &["Drum & Bass"]),
        ("Electro Pop", &["Electro-Pop"]),
        ("Russian Folk", &["Russian Folk"]),
        ("Tech House / Deep House", &["Tech House", "Deep House"]),
        (
            "Pop / International / Disco",
            &["Pop", "International", "Disco"],
        ),
        ("Various Artists", &[UNKNOWN_STYLE]),
        ("", &[UNKNOWN_STYLE]),
        ("misc", &[UNKNOWN_STYLE]),
    ];
    for (raw, expected) in rows {
        assert_eq!(names(raw), expected, "тег {raw:?}");
    }
}

#[test]
fn splitting_twice_gives_the_same_list() {
    // Переобработка коллекции пишет `.djmeta` только при изменении: без этого свойства она писала бы
    // каждый файл при каждом прогоне.
    for raw in [
        "Electro Dance Pop International Pop Disco",
        "Melodic House & Techno",
        "Drum & Bass",
        "R&B/Soul",
        "DnB",
        "Electro Pop",
        "Russian Folk",
        "House International",
        "Zorblax Krell",
        "Various Artists",
        "",
    ] {
        let once = names(raw);
        let twice = names(&once.join(", "));
        assert_eq!(twice, once, "тег {raw:?} разобран дважды");
    }
}

// ---- индекс: жанры трека, список жанров, фильтр по ним -------------------------------------------

use std::path::PathBuf;

use dj_library::{Index, TrackRow};

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dj-genres-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch");
    dir
}

fn row(fingerprint: &str, title: &str) -> TrackRow {
    TrackRow {
        fingerprint: fingerprint.to_owned(),
        path: format!("/music/{fingerprint}.flac"),
        artist: "Artist".to_owned(),
        title: title.to_owned(),
        album: String::new(),
        genre: String::new(),
        year: None,
        bpm: None,
        musical_key: None,
        rating: 0,
        duration_frames: None,
        sample_rate: None,
        gain: 1.0,
        play_count: 0,
        last_played_ms: None,
        analysis_lock: false,
        bpm_trend: String::new(),
        analysis_level: "none".to_owned(),
    }
}

fn with_genres(index: &mut Index, fingerprint: &str, raw: &str) {
    index.upsert(&row(fingerprint, fingerprint)).expect("row");
    index.set_genres(fingerprint, &split(raw)).expect("genres");
}

#[test]
fn writing_the_row_again_keeps_the_genres_it_had() {
    // A metadata refresh carries names and no genres, and it writes the row again. The genres hang off that row by
    // the fingerprint, so a write that replaces the row takes them with it: the tag still says `Techno`, the genre
    // table still lists it, and the collection answers "0 genres" over rows that carry one.
    let dir = scratch("refresh");
    let mut index = Index::open(&dir.join("library.db")).expect("open");
    with_genres(&mut index, "a", "Techno");
    index.upsert(&row("a", "Renamed")).expect("row again");
    assert_eq!(
        index.genres_of("a").expect("genres"),
        vec!["Techno"],
        "the row was written again without genres, and the genres stayed"
    );
    assert_eq!(index.genre_list_in(&[]).expect("count").len(), 1);
}

#[test]
fn setting_the_same_genres_twice_leaves_one_link_each() {
    let dir = scratch("twice");
    let mut index = Index::open(&dir.join("library.db")).expect("open");
    with_genres(&mut index, "a", "House, Techno");
    index
        .set_genres("a", &split("House, Techno"))
        .expect("second set");
    assert_eq!(
        index.genres_of("a").expect("genres"),
        vec!["House", "Techno"]
    );
    assert_eq!(
        index.genre_list().expect("list"),
        vec![("House".to_owned(), 1), ("Techno".to_owned(), 1)]
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn setting_genres_replaces_them_instead_of_appending() {
    let dir = scratch("replace");
    let mut index = Index::open(&dir.join("library.db")).expect("open");
    with_genres(&mut index, "a", "House, Techno");
    index.set_genres("a", &split("House")).expect("narrow");
    assert_eq!(index.genres_of("a").expect("genres"), vec!["House"]);
    assert_eq!(
        index.genre_list().expect("list"),
        vec![("House".to_owned(), 1)],
        "a genre nobody carries any more is not in the list"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_genre_list_counts_the_tracks_that_carry_each_genre() {
    let dir = scratch("counts");
    let mut index = Index::open(&dir.join("library.db")).expect("open");
    with_genres(&mut index, "a", "House, Techno");
    with_genres(&mut index, "b", "House");
    with_genres(&mut index, "c", "Ambient");
    assert_eq!(
        index.genre_list().expect("list"),
        vec![
            ("Ambient".to_owned(), 1),
            ("House".to_owned(), 2),
            ("Techno".to_owned(), 1),
        ]
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn several_genres_are_a_union_of_tracks() {
    let dir = scratch("union");
    let mut index = Index::open(&dir.join("library.db")).expect("open");
    with_genres(&mut index, "a", "House");
    with_genres(&mut index, "b", "Techno");
    with_genres(&mut index, "c", "Ambient");
    let found = index
        .tracks_with_genres(&["Techno".to_owned(), "Ambient".to_owned()])
        .expect("tracks");
    assert_eq!(found, vec!["b", "c"]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_empty_genre_filter_selects_no_tracks() {
    let dir = scratch("empty");
    let mut index = Index::open(&dir.join("library.db")).expect("open");
    with_genres(&mut index, "a", "House");
    assert!(
        index.tracks_with_genres(&[]).expect("tracks").is_empty(),
        "no genres chosen is not «all genres»"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_genre_filter_ignores_case() {
    let dir = scratch("case");
    let mut index = Index::open(&dir.join("library.db")).expect("open");
    with_genres(&mut index, "a", "House");
    assert_eq!(
        index
            .tracks_with_genres(&["house".to_owned()])
            .expect("tracks"),
        vec!["a"]
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_rebuild_that_drops_the_tracks_drops_their_genres() {
    let dir = scratch("cascade");
    let mut index = Index::open(&dir.join("library.db")).expect("open");
    with_genres(&mut index, "a", "House");
    index.rebuild(&[]).expect("rebuild empty");
    assert_eq!(index.count().expect("count"), 0);
    assert!(
        index.genre_list().expect("list").is_empty(),
        "a genre left behind would point at a track that is gone"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_row_and_its_genres_are_written_together() {
    let dir = scratch("together");
    let mut index = Index::open(&dir.join("library.db")).expect("open");
    index
        .upsert_with_genres(&row("a", "Track"), &split("Deep House; Soulful"))
        .expect("upsert");
    assert_eq!(
        index.genres_of("a").expect("genres"),
        vec!["Deep House", "Soulful"]
    );
    assert_eq!(index.count().expect("count"), 1);
    std::fs::remove_dir_all(&dir).ok();
}

// ---- импорт: жанры в сайдкар и в индекс ----------------------------------------------------------

use dj_library::import::index_row;
use dj_library::sidecar;

/// Короткий тон с шагом по высоте: ровный тон даёт вырожденный отпечаток, а повторяющаяся гамма —
/// сдвиг не там, где он есть.
fn write_tone(path: &std::path::Path) {
    const PITCHES: [f64; 12] = [
        1.0, 1.122, 1.26, 1.335, 1.498, 1.682, 1.782, 2.0, 2.245, 2.52, 2.67, 2.997,
    ];
    let rate = 22_050_u32;
    let seconds = 2_u32;
    let samples = rate * seconds;
    let mut data = Vec::with_capacity(samples as usize * 2);
    let mut phase = 0.0_f64;
    let mut noise = 0x2545_F491_4F6C_DD1D_u64;
    let mut step = 440.0_f64;
    for index in 0..samples {
        if index.is_multiple_of(rate / 4) {
            noise = noise
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            step = 440.0 * PITCHES[(noise >> 33) as usize % PITCHES.len()];
        }
        phase += std::f64::consts::TAU * step / f64::from(rate);
        data.extend_from_slice(&((phase.sin() * 12_000.0) as i16).to_le_bytes());
    }
    let mut file = Vec::new();
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&(36_u32 + data.len() as u32).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    file.extend_from_slice(&16_u32.to_le_bytes());
    file.extend_from_slice(&1_u16.to_le_bytes());
    file.extend_from_slice(&1_u16.to_le_bytes());
    file.extend_from_slice(&rate.to_le_bytes());
    file.extend_from_slice(&(rate * 2).to_le_bytes());
    file.extend_from_slice(&2_u16.to_le_bytes());
    file.extend_from_slice(&16_u16.to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&(data.len() as u32).to_le_bytes());
    file.extend_from_slice(&data);
    std::fs::write(path, file).expect("wav");
}

#[test]
fn an_imported_track_is_listed_by_the_genres_of_its_tag() {
    let dir = scratch("import");
    let source = dir.join("Artist - Track.wav");
    write_tone(&source);
    let mut tag = dj_library::tags::read(&source).expect("read tags");
    tag.artist = "Artist".to_owned();
    tag.title = "Track".to_owned();
    tag.genre = "House, Techno".to_owned();
    dj_library::tags::write(&source, &tag).expect("write tags");
    assert_eq!(
        dj_library::tags::read(&source).expect("read back").genre,
        "House, Techno",
        "предпосылка: жанр должен читаться из файла"
    );

    let collection = dir.join("collection");
    std::fs::create_dir_all(&collection).expect("collection");
    let imported = dj_library::import(&source, &collection, 1_000).expect("import");
    let meta = sidecar::read(&imported.meta).expect("sidecar");
    assert_eq!(
        meta.tags.expect("tags in the sidecar").genres,
        vec!["House", "Techno"],
        "жанры в .djmeta"
    );

    let (row, genres) = index_row(&imported);
    assert_eq!(row.genre, "House, Techno", "the raw tag stays in the row");
    assert_eq!(row.path, imported.path.to_string_lossy());
    assert_eq!(
        genres
            .iter()
            .map(|genre| genre.name.clone())
            .collect::<Vec<_>>(),
        vec!["House", "Techno"]
    );

    let mut index = Index::open(&dir.join("library.db")).expect("index");
    index
        .upsert_with_genres(&row, &genres)
        .expect("index write");
    assert_eq!(
        index.genres_of(&row.fingerprint).expect("genres"),
        vec!["House", "Techno"],
        "the track is found by both genres it carries"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_imported_track_writes_an_empty_genre_list_when_the_tag_has_none() {
    let dir = scratch("import-empty");
    let source = dir.join("Artist - Track.wav");
    write_tone(&source);
    let collection = dir.join("collection");
    std::fs::create_dir_all(&collection).expect("collection");
    let imported = dj_library::import(&source, &collection, 1_000).expect("import");
    let meta = sidecar::read(&imported.meta).expect("sidecar");
    let written = meta.tags.expect("tags in the sidecar");
    assert_eq!(
        written.genres,
        vec![UNKNOWN_STYLE],
        "a track without a genre tag is still found by style, under the marker"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_sidecar_without_genres_still_reads() {
    // A record written before the field existed: the browser must read it, not fail on it.
    let record = r#"{"schema":"djp-track-v1","revision":1,"updated_at_ms":1000,
                     "fingerprint":{"size":1,"head":"a","tail":"b"},
                     "tags":{"artist":"A","album":"B","title":"C"}}"#;
    let meta: dj_library::TrackMeta = serde_json::from_str(record).expect("old sidecar");
    let written = meta.tags.expect("tags");
    assert!(
        written.genres.is_empty(),
        "старая запись — без жанров, не с ошибкой"
    );
}

// ---- запись: сырой тег, из которого получился список --------------------------------------------

#[test]
fn a_record_keeps_the_tag_its_styles_came_from() {
    // The list cannot be turned back into the tag: a reprocessing pass needs the tag itself, or a rule
    // change could never be applied to a collection that was already built.
    let tags = dj_library::meta::FileTags {
        artist: "A".to_owned(),
        album: "T".to_owned(),
        title: "One".to_owned(),
        genres: vec!["Electro".to_owned(), "Dance-Pop".to_owned()],
        genre_raw: dj_library::meta::FileTags::genre_raw_from("  Electro Dance Pop  "),
    };
    let json = serde_json::to_string(&tags).expect("json");
    assert!(
        json.contains("\"genre_raw\":\"Electro Dance Pop\""),
        "the tag is trimmed and written: {json}"
    );
    let read: dj_library::meta::FileTags = serde_json::from_str(&json).expect("read back");
    assert_eq!(read, tags);
}

#[test]
fn an_empty_tag_is_not_stored_at_all() {
    assert_eq!(dj_library::meta::FileTags::genre_raw_from("   "), None);
    let tags = dj_library::meta::FileTags {
        artist: String::new(),
        album: String::new(),
        title: String::new(),
        genres: vec![UNKNOWN_STYLE.to_owned()],
        genre_raw: None,
    };
    let json = serde_json::to_string(&tags).expect("json");
    assert!(
        !json.contains("genre_raw"),
        "a record without a tag does not carry the field: {json}"
    );
}
