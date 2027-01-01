//! The SQLite index over portable metadata (DJP-DATA-004, DJP-DATA-006).
//!
//! Only what a library is searched and sorted by lives here. Cue points and grids stay in the
//! metadata files, so this database can be deleted and rebuilt by scanning without losing one bit of
//! what the user decided. Writes happen off the audio thread; the audio path never touches a file.

use std::path::{Path, PathBuf};

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use crate::Progress;
use crate::genres::{self, GenreName};
use crate::meta::{DetailedFeatures, TrackMeta};
use crate::sidecar;

/// How far the analysis of one track has gone, spelled as the wire carries it.
///
/// Four levels: `none`, `base`, `detailed` and `deep` for the stems-or-mood layer. The level is read off the side
/// tables — it is never written to the tracks table — so the answer a row gets cannot drift from the measurements it
/// summarises. The SQL expression and the `of_record` rule below are the same rule written twice: the SQL one serves
/// queries over the database, the other serves a `.djmeta` record on the way in, and the tests compare the two.
pub mod analysis_level {
    /// `none` — nothing measured.
    pub const NONE: &str = "none";
    /// `base` — tempo and key measured.
    pub const BASE: &str = "base";
    /// `detailed` — the cheap Detailed pass ran.
    pub const DETAILED: &str = "detailed";
    /// `deep` — the stems or the mood layers ran.
    pub const DEEP: &str = "deep";

    /// The joins that make the two side tables visible to a row query over `tracks` aliased `alias`.
    pub fn joins(alias: &str) -> String {
        format!(
            "LEFT JOIN track_analysis ta ON ta.fingerprint = {alias}.fingerprint \
             LEFT JOIN track_detailed td ON td.fingerprint = {alias}.fingerprint"
        )
    }

    /// The level, computed in SQL from the same two tables `of_record` reads. Kept in one const so the four row queries
    /// cannot spell it differently.
    pub const SELECT_SQL: &str = "CASE \
        WHEN td.stem_balance IS NOT NULL OR td.vocal_score IS NOT NULL \
             OR td.mood_clap2_label IS NOT NULL OR td.lead_score IS NOT NULL THEN 'deep' \
        WHEN td.fingerprint IS NOT NULL THEN 'detailed' \
        WHEN ta.fingerprint IS NOT NULL THEN 'base' \
        ELSE 'none' \
    END";

    /// The same rule, applied to a record on its way in. Reads the same fields `refresh_row` decides by, so the
    /// level a row built from the record is the level a row built from the side tables: the two are never
    /// allowed to disagree.
    pub fn of_record(meta: &crate::meta::TrackMeta) -> &'static str {
        if let Some(detailed) = meta.detailed.as_ref() {
            if detailed.stem_balance.is_some()
                || detailed.vocal_score.is_some()
                || detailed.mood_clap2_label.is_some()
                || detailed.lead_score.is_some()
            {
                return DEEP;
            }
            return DETAILED;
        }
        if meta.beatgrid.is_some()
            || meta.key.is_some()
            || meta.tempo_confidence.is_some()
            || meta.key_confidence.is_some()
        {
            return BASE;
        }
        NONE
    }
}

/// A row of the index: the searchable face of one track.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackRow {
    /// Fingerprint key: the same bytes on another machine land on the same row.
    pub fingerprint: String,
    /// Where the file is now.
    pub path: String,
    /// Tags, when the file carries them.
    pub artist: String,
    /// Title, falling back to the file name.
    pub title: String,
    /// Album.
    pub album: String,
    /// Genre.
    pub genre: String,
    /// Year, when known.
    pub year: Option<i64>,
    /// Tempo, when analysed.
    pub bpm: Option<f64>,
    /// Musical key, when analysed.
    pub musical_key: Option<String>,
    /// Rating 0..=5.
    pub rating: u8,
    /// Length in frames of the source file.
    pub duration_frames: Option<u64>,
    /// Native sample rate of the file: without it the frames are a number, not a length.
    pub sample_rate: Option<u32>,
    /// Channel gain from the metadata file.
    pub gain: f64,
    /// How many times the track was played.
    pub play_count: u64,
    /// When it was last played, milliseconds since the epoch.
    pub last_played_ms: Option<u64>,
    /// True when analysis must not overwrite the grid.
    pub analysis_lock: bool,
    /// The symbol the list puts after the tempo: `↗` for a track that only gets faster, `↘` for one that only slows
    /// down, `~` for one that does both, and nothing for a track of one tempo (`BeatGrid::bpm_trend`).
    ///
    /// `bpm` above is then the stretch that plays longest (`dj_domain::BeatGrid::dominant_bpm`), and the symbol says the
    /// number is not the whole track (owner's request, 26.11).
    pub bpm_trend: String,
    /// How deep the analysis of this track has gone: `none`, `base`, `detailed` or `deep`.
    ///
    /// Read off the side tables, never written to the tracks table: a row rebuilt from the file gets the same answer a
    /// row read from the database gets, because both read the same two tables.
    pub analysis_level: String,
}

/// The trust and provenance of a track's measurements, kept apart from the row the list renders.
///
/// A row is rebuilt from `.djmeta` on every rescan; the confidence and the model are measurements, not
/// identity, so they live in a side table the generator can filter on without widening `TrackRow`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TrackAnalysis {
    /// Softmax of the winning key class, 0…1.
    pub key_confidence: Option<f32>,
    /// Which detector produced the key: `openkeyscan3`, `built-in detector`, `manual`.
    pub key_model: String,
    /// How much of the onset energy the grid explains, 0…1.
    pub tempo_confidence: Option<f32>,
    /// Which path produced the grid: `beat model full`, `built-in detector`, `manual`.
    pub tempo_model: String,
    /// Version of the measured feature set; 0 means "written before the version existed".
    pub analysis_version: u32,
}

/// One finished play, as the index keeps it (DJP-MEDIA-004).
///
/// The library has its own type rather than the protocol's, the same way `TrackRow` is its own: the
/// wire says what a client needs, the index says what it stores, and the engine is the one that knows
/// both.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayRecord {
    /// Content fingerprint of the track.
    pub fingerprint: String,
    /// Where the file was when it was played.
    pub path: String,
    /// Which deck played it (A = 0).
    pub deck: u8,
    /// When the interval started, milliseconds since the epoch.
    pub started_at_ms: u64,
    /// How long the deck played, in seconds.
    pub seconds: f64,
}

/// One playlist, as the index keeps it (DJP-MEDIA-004).
#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistRow {
    pub id: i64,
    pub name: String,
    /// The folder it sits in, as a path like `Warm up/Disco`; empty is the root.
    pub folder: String,
    pub position: i64,
    /// Older revisions lose to newer ones when the file mirror and the database disagree.
    pub revision: i64,
    pub updated_at_ms: i64,
    /// How many rows it holds: the tree shows the count, and a count is cheaper than the rows.
    pub tracks: usize,
}

/// One row of a playlist: the track and where its file is.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistTrackRow {
    pub fingerprint: String,
    pub path: String,
}

/// What the index can fail at.
#[derive(Debug)]
pub enum IndexError {
    /// SQLite refused.
    Sqlite(rusqlite::Error),
    /// The file could not be created or opened.
    Io(std::io::Error),
    /// A plan was asked for but no track matched.
    EmptyPlan,
}

impl std::fmt::Display for IndexError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlite(error) => write!(formatter, "sqlite: {error}"),
            Self::Io(error) => write!(formatter, "{error}"),
            Self::EmptyPlan => write!(formatter, "no track matched the plan"),
        }
    }
}

impl std::error::Error for IndexError {}

impl From<rusqlite::Error> for IndexError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

impl From<std::io::Error> for IndexError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

/// The schema, version 2.
///
/// It only ever grows: a table added here is added to every existing database on the next open, and
/// nothing the DJ already has is dropped. The database is a cache over the metadata files, so a broken
/// one is rebuilt by scanning — but a cache that throws away a working row forces a rescan of the whole
/// collection, which is not something a version bump may do.
const SCHEMA: &str = "\
CREATE TABLE IF NOT EXISTS tracks (
    fingerprint TEXT PRIMARY KEY,
    path TEXT NOT NULL,
    artist TEXT NOT NULL DEFAULT '',
    title TEXT NOT NULL DEFAULT '',
    album TEXT NOT NULL DEFAULT '',
    genre TEXT NOT NULL DEFAULT '',
    year INTEGER,
    bpm REAL,
    musical_key TEXT,
    rating INTEGER NOT NULL DEFAULT 0,
    duration_frames INTEGER,
    sample_rate INTEGER,
    gain REAL NOT NULL DEFAULT 1.0,
    play_count INTEGER NOT NULL DEFAULT 0,
    last_played_ms INTEGER,
    analysis_lock INTEGER NOT NULL DEFAULT 0,
    bpm_trend TEXT NOT NULL DEFAULT '',
    start_frame INTEGER,
    stop_frame INTEGER
);
CREATE TABLE IF NOT EXISTS track_analysis (
    fingerprint TEXT PRIMARY KEY REFERENCES tracks(fingerprint) ON DELETE CASCADE,
    key_confidence REAL,
    key_model TEXT NOT NULL DEFAULT '',
    tempo_confidence REAL,
    tempo_model TEXT NOT NULL DEFAULT '',
    analysis_version INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS track_detailed (
    fingerprint TEXT PRIMARY KEY REFERENCES tracks(fingerprint) ON DELETE CASCADE,
    energy REAL,
    loudness_db REAL,
    band_balance BLOB,
    onset_density REAL,
    bass_punch REAL,
    danceability REAL,
    arousal REAL,
    valence_proxy REAL,
    harmonic_ratio REAL,
    vocal_score REAL,
    valence REAL,
    energy_curve BLOB,
    timbre_vec BLOB,
    vocal_activity BLOB,
    mood_tags TEXT,
    clean_intro INTEGER,
    clean_outro INTEGER,
    analysis_version INTEGER NOT NULL DEFAULT 0,
    model TEXT NOT NULL DEFAULT '',
    lra REAL,
    crest_factor REAL,
    stem_balance BLOB,
    mood_clap2_label TEXT,
    mood_clap2_scores BLOB,
    mood_clap2_margin REAL,
    mood_proxy_label TEXT,
    mood_agreement INTEGER,
    mood_model TEXT NOT NULL DEFAULT '',
    drum_onset_density REAL,
    intro_end_ms INTEGER,
    outro_start_ms INTEGER,
    lead_score REAL,
    backing_score REAL,
    lead_activity BLOB,
    backing_activity BLOB
);
CREATE TABLE IF NOT EXISTS genres (
    id   INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    key  TEXT NOT NULL UNIQUE
);
CREATE TABLE IF NOT EXISTS track_genres (
    fingerprint TEXT NOT NULL REFERENCES tracks(fingerprint) ON DELETE CASCADE,
    genre_id    INTEGER NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    PRIMARY KEY (fingerprint, genre_id)
);
CREATE INDEX IF NOT EXISTS genres_key         ON genres(key);
CREATE TABLE IF NOT EXISTS plays (
    id            INTEGER PRIMARY KEY,
    fingerprint   TEXT NOT NULL,
    path          TEXT NOT NULL DEFAULT '',
    deck          INTEGER NOT NULL DEFAULT 0,
    started_at_ms INTEGER NOT NULL,
    seconds       REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS playlist_folders (
    path     TEXT PRIMARY KEY,
    position INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS playlists (
    id            INTEGER PRIMARY KEY,
    name          TEXT NOT NULL,
    folder        TEXT NOT NULL DEFAULT '',
    position      INTEGER NOT NULL DEFAULT 0,
    revision      INTEGER NOT NULL DEFAULT 1,
    updated_at_ms INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS playlist_tracks (
    id          INTEGER PRIMARY KEY,
    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    position    INTEGER NOT NULL,
    fingerprint TEXT NOT NULL,
    path        TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS track_genres_genre ON track_genres(genre_id, fingerprint);
CREATE INDEX IF NOT EXISTS plays_recent        ON plays(started_at_ms DESC, fingerprint);
CREATE INDEX IF NOT EXISTS playlist_tracks_of  ON playlist_tracks(playlist_id, position);
PRAGMA user_version = 7;
";

/// A stored path, spelled the way the platform spells paths.
///
/// Rows written by an earlier build carry the shell's spelling: `C:/Users/uncle/…/collection/7/K/x.flac` with forward
/// slashes, while the folder the page asks about is spelled with backslashes. `LIKE` matches one and not the other,
/// and the collection looks empty while the files sit in it (owner's machine, Windows, 2026-11-19). On Unix a
/// backslash is an ordinary character in a name, so only Windows is rewritten.
pub fn platform_path(path: &str) -> String {
    if cfg!(windows) {
        path.replace('/', "\\")
    } else {
        path.to_owned()
    }
}

/// The database file. One writer, opened off the audio path.
pub struct Index {
    connection: Connection,
}

impl Index {
    /// Open (or create) the index at `path`.
    pub fn open(path: &Path) -> Result<Self, IndexError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let connection = Connection::open(path)?;
        Self::teach_lowering(&connection)?;
        // WAL keeps a reader from blocking the writer; the schema is versioned so a migration can
        // rebuild rather than guess.
        connection.pragma_update(None, "journal_mode", "WAL")?;
        // Two processes touch this file — the engine writes while the browser reads — so a lock is
        // waited for instead of failing, and a link row cannot be left half-written.
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        connection.pragma_update(None, "busy_timeout", 3000)?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        // The version is read before the schema runs: the schema stamps the current one, and a
        // database from before a column existed would then look up to date.
        let previous: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        connection.execute_batch(SCHEMA)?;
        if previous < 7 {
            // A column added to a database that already exists: the default is the whole answer for rows written
            // before it, and a rebuild fills the real one.
            let mut statement = connection.prepare("PRAGMA table_info(tracks)")?;
            let columns: Vec<String> = statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?;
            if !columns.iter().any(|name| name == "bpm_trend") {
                connection.execute_batch(
                    "ALTER TABLE tracks ADD COLUMN bpm_trend TEXT NOT NULL DEFAULT ''",
                )?;
            }
        }
        if (1..3).contains(&previous) {
            let mut statement = connection.prepare("PRAGMA table_info(tracks)")?;
            let columns: Vec<String> = statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?;
            if !columns.iter().any(|name| name == "sample_rate") {
                connection.execute_batch("ALTER TABLE tracks ADD COLUMN sample_rate INTEGER")?;
            }
        }
        // The track table gained the useful bounds after the first build. They are nullable: an
        // old row keeps its duration until the next refresh fills them.
        let mut statement = connection.prepare("PRAGMA table_info(tracks)")?;
        let columns: Vec<String> = statement
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<_>, _>>()?;
        for (name, definition) in [("start_frame", "INTEGER"), ("stop_frame", "INTEGER")] {
            if !columns.iter().any(|column| column == name) {
                connection.execute_batch(&format!(
                    "ALTER TABLE tracks ADD COLUMN {name} {definition}"
                ))?;
            }
        }
        drop(statement);
        // The Detailed side table grew after the first build that created it. `CREATE TABLE IF NOT
        // EXISTS` leaves an existing table alone, so the new columns are added here; the values for
        // rows written before them are the defaults (`NULL`).
        let mut statement = connection.prepare("PRAGMA table_info(track_detailed)")?;
        let columns: Vec<String> = statement
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<_>, _>>()?;
        for (name, definition) in [
            ("lra", "REAL"),
            ("crest_factor", "REAL"),
            ("stem_balance", "BLOB"),
            ("mood_clap2_label", "TEXT"),
            ("mood_clap2_scores", "BLOB"),
            ("mood_clap2_margin", "REAL"),
            ("mood_proxy_label", "TEXT"),
            ("mood_agreement", "INTEGER"),
            ("mood_model", "TEXT NOT NULL DEFAULT ''"),
            ("drum_onset_density", "REAL"),
            ("intro_end_ms", "INTEGER"),
            ("outro_start_ms", "INTEGER"),
            ("lead_score", "REAL"),
            ("backing_score", "REAL"),
            ("lead_activity", "BLOB"),
            ("backing_activity", "BLOB"),
        ] {
            if !columns.iter().any(|column| column == name) {
                connection.execute_batch(&format!(
                    "ALTER TABLE track_detailed ADD COLUMN {name} {definition}"
                ))?;
            }
        }
        drop(statement);
        #[cfg(windows)]
        {
            // Written on every open, and only when there is something to rewrite: the database is a cache, but a
            // cache that hides the rows it holds is worse than an empty one.
            connection.execute_batch(
                "UPDATE tracks SET path = replace(path, '/', '\\') WHERE path LIKE '%/%';",
            )?;
            connection.execute_batch(
                "UPDATE playlist_tracks SET path = replace(path, '/', '\\') WHERE path LIKE '%/%';",
            )?;
            connection.execute_batch(
                "UPDATE plays SET path = replace(path, '/', '\\') WHERE path LIKE '%/%';",
            )?;
        }
        Ok(Self { connection })
    }

    /// Store the confidence and the model beside the track.
    ///
    /// The row must already exist: the notes have a foreign key to `tracks`, so this is called after
    /// `upsert` and never invents a track of its own.
    pub fn set_analysis(
        &mut self,
        fingerprint: &str,
        analysis: &TrackAnalysis,
    ) -> Result<(), IndexError> {
        self.connection.execute(
            "INSERT INTO track_analysis
                 (fingerprint, key_confidence, key_model, tempo_confidence, tempo_model, analysis_version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(fingerprint) DO UPDATE SET
                 key_confidence = excluded.key_confidence,
                 key_model = excluded.key_model,
                 tempo_confidence = excluded.tempo_confidence,
                 tempo_model = excluded.tempo_model,
                 analysis_version = excluded.analysis_version",
            params![
                fingerprint,
                analysis.key_confidence.map(f64::from),
                analysis.key_model,
                analysis.tempo_confidence.map(f64::from),
                analysis.tempo_model,
                i64::from(analysis.analysis_version),
            ],
        )?;
        Ok(())
    }

    /// The notes for one track, or `None` when nothing has been measured yet.
    pub fn analysis(&self, fingerprint: &str) -> Result<Option<TrackAnalysis>, IndexError> {
        let mut statement = self.connection.prepare(
            "SELECT key_confidence, key_model, tempo_confidence, tempo_model, analysis_version
             FROM track_analysis WHERE fingerprint = ?1",
        )?;
        let mut rows = statement.query([fingerprint])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        Ok(Some(TrackAnalysis {
            key_confidence: row.get::<_, Option<f64>>(0)?.map(|value| value as f32),
            key_model: row.get(1)?,
            tempo_confidence: row.get::<_, Option<f64>>(2)?.map(|value| value as f32),
            tempo_model: row.get(3)?,
            analysis_version: row.get::<_, i64>(4)? as u32,
        }))
    }

    /// Store the Detailed features beside the track.
    ///
    /// The same side-table rule as the trust notes: a row is rebuilt from `.djmeta`, while these are
    /// measurements the playlist generator filters on. Vectors travel as little-endian `f32` blobs.
    pub fn set_detailed(
        &mut self,
        fingerprint: &str,
        detailed: &DetailedFeatures,
    ) -> Result<(), IndexError> {
        let mood = detailed
            .mood_tags
            .as_ref()
            .and_then(|tags| serde_json::to_string(tags).ok());
        self.connection.execute(
            "INSERT INTO track_detailed
                 (fingerprint, energy, loudness_db, band_balance, onset_density, bass_punch,
                  danceability, arousal, valence_proxy, harmonic_ratio, vocal_score, valence,
                  energy_curve, timbre_vec, vocal_activity, mood_tags, clean_intro, clean_outro,
                  analysis_version, model, lra, crest_factor, stem_balance,
                  mood_clap2_label, mood_clap2_scores, mood_clap2_margin, mood_proxy_label,
                  mood_agreement, mood_model, drum_onset_density, intro_end_ms, outro_start_ms,
                  lead_score, backing_score, lead_activity, backing_activity)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                     ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32,
                     ?33, ?34, ?35, ?36)
             ON CONFLICT(fingerprint) DO UPDATE SET
                 energy = excluded.energy,
                 loudness_db = excluded.loudness_db,
                 band_balance = excluded.band_balance,
                 onset_density = excluded.onset_density,
                 bass_punch = excluded.bass_punch,
                 danceability = excluded.danceability,
                 arousal = excluded.arousal,
                 valence_proxy = excluded.valence_proxy,
                 harmonic_ratio = excluded.harmonic_ratio,
                 vocal_score = excluded.vocal_score,
                 valence = excluded.valence,
                 energy_curve = excluded.energy_curve,
                 timbre_vec = excluded.timbre_vec,
                 vocal_activity = excluded.vocal_activity,
                 mood_tags = excluded.mood_tags,
                 clean_intro = excluded.clean_intro,
                 clean_outro = excluded.clean_outro,
                 analysis_version = excluded.analysis_version,
                 model = excluded.model,
                 lra = excluded.lra,
                 crest_factor = excluded.crest_factor,
                 stem_balance = excluded.stem_balance,
                 mood_clap2_label = excluded.mood_clap2_label,
                 mood_clap2_scores = excluded.mood_clap2_scores,
                 mood_clap2_margin = excluded.mood_clap2_margin,
                 mood_proxy_label = excluded.mood_proxy_label,
                 mood_agreement = excluded.mood_agreement,
                 mood_model = excluded.mood_model,
                 drum_onset_density = excluded.drum_onset_density,
                 intro_end_ms = excluded.intro_end_ms,
                 outro_start_ms = excluded.outro_start_ms,
                 lead_score = excluded.lead_score,
                 backing_score = excluded.backing_score,
                 lead_activity = excluded.lead_activity,
                 backing_activity = excluded.backing_activity",
            params![
                fingerprint,
                f64::from(detailed.energy),
                f64::from(detailed.loudness_db),
                floats_to_blob(&detailed.band_balance),
                f64::from(detailed.onset_density),
                f64::from(detailed.bass_punch),
                f64::from(detailed.danceability),
                f64::from(detailed.arousal),
                f64::from(detailed.valence_proxy),
                detailed.harmonic_ratio.map(f64::from),
                detailed.vocal_score.map(f64::from),
                detailed.valence.map(f64::from),
                floats_to_blob(&detailed.energy_curve),
                floats_to_blob(&detailed.timbre_vec),
                detailed
                    .vocal_activity
                    .as_ref()
                    .map(|values| floats_to_blob(values)),
                mood,
                detailed.clean_intro.map(i64::from),
                detailed.clean_outro.map(i64::from),
                i64::from(detailed.version),
                detailed.model.as_deref().unwrap_or(""),
                f64::from(detailed.lra),
                f64::from(detailed.crest_factor),
                detailed
                    .stem_balance
                    .as_ref()
                    .map(|values| floats_to_blob(values)),
                detailed.mood_clap2_label.as_deref(),
                detailed
                    .mood_clap2_scores
                    .as_ref()
                    .map(|values| floats_to_blob(values)),
                detailed.mood_clap2_margin.map(f64::from),
                detailed.mood_proxy_label.as_deref(),
                detailed.mood_agreement.map(i64::from),
                detailed.mood_model.as_deref().unwrap_or(""),
                detailed.drum_onset_density.map(f64::from),
                detailed.intro_end_ms.map(i64::from),
                detailed.outro_start_ms.map(i64::from),
                detailed.lead_score.map(f64::from),
                detailed.backing_score.map(f64::from),
                detailed.lead_activity.as_deref().map(floats_to_blob),
                detailed.backing_activity.as_deref().map(floats_to_blob),
            ],
        )?;
        Ok(())
    }

    /// The Detailed features for one track, or `None` when the pass has not run.
    pub fn detailed(&self, fingerprint: &str) -> Result<Option<DetailedFeatures>, IndexError> {
        let mut statement = self.connection.prepare(
            "SELECT energy, loudness_db, band_balance, onset_density, bass_punch, danceability,
                    arousal, valence_proxy, harmonic_ratio, vocal_score, valence, energy_curve,
                    timbre_vec, vocal_activity, mood_tags, clean_intro, clean_outro,
                    analysis_version, model, lra, crest_factor, stem_balance,
                    mood_clap2_label, mood_clap2_scores, mood_clap2_margin,
                    mood_proxy_label, mood_agreement, mood_model, drum_onset_density,
                    intro_end_ms, outro_start_ms, lead_score, backing_score, lead_activity,
                    backing_activity
             FROM track_detailed WHERE fingerprint = ?1",
        )?;
        let mut rows = statement.query([fingerprint])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let model: String = row.get(18)?;
        Ok(Some(DetailedFeatures {
            version: row.get::<_, i64>(17)? as u32,
            energy: row.get::<_, Option<f64>>(0)?.unwrap_or(0.0) as f32,
            loudness_db: row.get::<_, Option<f64>>(1)?.unwrap_or(0.0) as f32,
            band_balance: row
                .get::<_, Option<Vec<u8>>>(2)?
                .map(|bytes| balance_of(&bytes))
                .unwrap_or([0.0; 3]),
            onset_density: row.get::<_, Option<f64>>(3)?.unwrap_or(0.0) as f32,
            bass_punch: row.get::<_, Option<f64>>(4)?.unwrap_or(0.0) as f32,
            danceability: row.get::<_, Option<f64>>(5)?.unwrap_or(0.0) as f32,
            arousal: row.get::<_, Option<f64>>(6)?.unwrap_or(0.0) as f32,
            valence_proxy: row.get::<_, Option<f64>>(7)?.unwrap_or(0.0) as f32,
            harmonic_ratio: row.get::<_, Option<f64>>(8)?.map(|value| value as f32),
            vocal_score: row.get::<_, Option<f64>>(9)?.map(|value| value as f32),
            valence: row.get::<_, Option<f64>>(10)?.map(|value| value as f32),
            energy_curve: row
                .get::<_, Option<Vec<u8>>>(11)?
                .map(|bytes| blob_to_floats(&bytes))
                .unwrap_or_default(),
            timbre_vec: row
                .get::<_, Option<Vec<u8>>>(12)?
                .map(|bytes| blob_to_floats(&bytes))
                .unwrap_or_default(),
            vocal_activity: row
                .get::<_, Option<Vec<u8>>>(13)?
                .map(|bytes| blob_to_floats(&bytes)),
            mood_tags: row
                .get::<_, Option<String>>(14)?
                .and_then(|text| serde_json::from_str(&text).ok()),
            clean_intro: row.get::<_, Option<i64>>(15)?.map(|value| value != 0),
            clean_outro: row.get::<_, Option<i64>>(16)?.map(|value| value != 0),
            model: (!model.is_empty()).then_some(model),
            lra: row.get::<_, Option<f64>>(19)?.unwrap_or(0.0) as f32,
            crest_factor: row.get::<_, Option<f64>>(20)?.unwrap_or(0.0) as f32,
            stem_balance: row
                .get::<_, Option<Vec<u8>>>(21)?
                .map(|bytes| shares_of(&bytes)),
            mood_clap2_label: row.get::<_, Option<String>>(22)?,
            mood_clap2_scores: row
                .get::<_, Option<Vec<u8>>>(23)?
                .map(|bytes| four_of(&bytes)),
            mood_clap2_margin: row.get::<_, Option<f64>>(24)?.map(|value| value as f32),
            mood_proxy_label: row.get::<_, Option<String>>(25)?,
            mood_agreement: row.get::<_, Option<i64>>(26)?.map(|value| value != 0),
            mood_model: row
                .get::<_, Option<String>>(27)?
                .filter(|value| !value.is_empty()),
            drum_onset_density: row.get::<_, Option<f64>>(28)?.map(|value| value as f32),
            intro_end_ms: row
                .get::<_, Option<i64>>(29)?
                .and_then(|value| u32::try_from(value).ok()),
            outro_start_ms: row
                .get::<_, Option<i64>>(30)?
                .and_then(|value| u32::try_from(value).ok()),
            lead_score: row.get::<_, Option<f64>>(31)?.map(|value| value as f32),
            backing_score: row.get::<_, Option<f64>>(32)?.map(|value| value as f32),
            lead_activity: row
                .get::<_, Option<Vec<u8>>>(33)?
                .map(|bytes| blob_to_floats(&bytes)),
            backing_activity: row
                .get::<_, Option<Vec<u8>>>(34)?
                .map(|bytes| blob_to_floats(&bytes)),
        }))
    }

    /// The index in the user's data folder: `$XDG_DATA_HOME/hauler-dj/db/library.db`, or
    /// `~/.local/share/hauler-dj/db/library.db` when the variable is unset.
    ///
    /// The database is a cache over the metadata files, so a missing one is not an error to report:
    /// the caller opens it, writes what it has, and a rebuild fills the rest.
    pub fn open_default() -> Result<Self, IndexError> {
        let folder = data_folder()
            .ok_or_else(|| IndexError::Io(std::io::Error::other("no data folder for the index")))?;
        Self::open_in(&folder)
    }

    /// `dj_lower(text)`: the same case folding Rust does, for both sides of a search.
    ///
    /// SQLite's own `lower()` folds ASCII only: `lower('Дорога')` is `'Дорога'`, so a needle lowered in Rust
    /// never matched a Cyrillic tag and the search looked broken in Russian while working in English. The
    /// function is registered on every connection that can run a search, writer and reader alike.
    fn teach_lowering(connection: &Connection) -> Result<(), IndexError> {
        connection.create_scalar_function(
            "dj_lower",
            1,
            rusqlite::functions::FunctionFlags::SQLITE_UTF8
                | rusqlite::functions::FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                let text: String = context.get(0)?;
                Ok(text.to_lowercase())
            },
        )?;
        Ok(())
    }

    /// A needle for `LIKE`, with the wildcards in it taken literally: a search for `100%` looks for the
    /// text, not for every row. The escape character is the one the queries name.
    fn like_needle(needle: &str) -> String {
        let mut out = String::with_capacity(needle.len() + 2);
        out.push('%');
        for character in needle.to_lowercase().chars() {
            if matches!(character, '%' | '_' | '\\') {
                out.push('\\');
            }
            out.push(character);
        }
        out.push('%');
        out
    }

    /// The index for a reader: opened read-only, with no schema and no migrations.
    ///
    /// `open` runs the schema and the older-column migration, which is a write. A reader that does this
    /// while the engine's loader is writing metadata takes the writer's lock away for a moment — and a
    /// load that cannot record its names drops the track it was loading. The deck then keeps the file it
    /// had, which looks like a card that ignores its buttons. A reader gets exactly these rights: if the
    /// file or the column is not there, the answer is "nothing to show", and the writer builds it.
    pub fn reader_default() -> Result<Self, IndexError> {
        let folder = data_folder()
            .ok_or_else(|| IndexError::Io(std::io::Error::other("no data folder for the index")))?;
        Self::reader_in(&folder)
    }

    /// The reader's door under a data folder: the same file as `open_in`, opened read-only.
    pub fn reader_in(folder: &Path) -> Result<Self, IndexError> {
        let path = folder.join("hauler-dj").join("db").join("library.db");
        if !path.exists() {
            return Err(IndexError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no index yet",
            )));
        }
        let connection =
            Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        connection.pragma_update(None, "busy_timeout", 3000)?;
        Self::teach_lowering(&connection)?;
        Ok(Self { connection })
    }

    /// The index under a data folder: `<folder>/hauler-dj/db/library.db`, with the folders made.
    ///
    /// Every caller — the engine writing, the browser reading, the rebuild — comes through here, so
    /// there is one path and one file. A caller that builds the path itself is a second truth.
    pub fn open_in(folder: &Path) -> Result<Self, IndexError> {
        Self::open(&folder.join("hauler-dj").join("db").join("library.db"))
    }

    /// Replace the whole index with these rows: the rebuild path after the database is deleted.
    pub fn rebuild(&mut self, rows: &[TrackRow]) -> Result<usize, IndexError> {
        let transaction = self.connection.transaction()?;
        transaction.execute("DELETE FROM tracks", [])?;
        {
            let mut statement = transaction.prepare(INSERT)?;
            for row in rows {
                bind(&mut statement, row)?;
            }
        }
        transaction.commit()?;
        Ok(rows.len())
    }

    /// Make the index out of the `.djmeta` records under these roots.
    ///
    /// The records are the source of truth and the database is a cache, so a rebuild starts from
    /// nothing: rows whose records are gone must not survive. The audio is never opened — a record
    /// carries the fingerprint, the names and the genres already.
    pub fn rebuild_from(&mut self, roots: &[PathBuf]) -> Result<RebuildReport, IndexError> {
        self.rebuild_from_with(roots, &mut |_| {})
    }

    /// Fill the index from the records under these roots, keeping every row it already holds.
    ///
    /// A rebuild starts from nothing because the records are the truth; this one is for the other case —
    /// the list reads the database, the database was never built, and the folders do hold records. Rows
    /// that are already there stay, so filling one folder cannot erase another.
    pub fn fill_from(&mut self, roots: &[PathBuf]) -> Result<RebuildReport, IndexError> {
        let records = records_under(roots);
        let mut report = RebuildReport::default();
        let mut batch: Vec<(TrackRow, Vec<GenreName>)> = Vec::new();
        for record in records {
            match read_record(&record) {
                Some((row, genres)) => {
                    report.tracks += 1;
                    report.genres += genres.len();
                    batch.push((row, genres));
                }
                None => report.skipped += 1,
            }
            if batch.len() >= REBUILD_BATCH {
                // `false`: this is a fill, not a rebuild — nothing is deleted.
                self.write_batch(&mut batch, false)?;
            }
        }
        self.write_batch(&mut batch, false)?;
        Ok(report)
    }

    /// The same rebuild, reporting how far it has come: the same [`Progress`] the import uses, so the
    /// window that shows an import can show this too.
    pub fn rebuild_from_with(
        &mut self,
        roots: &[PathBuf],
        progress: &mut dyn FnMut(&Progress),
    ) -> Result<RebuildReport, IndexError> {
        let records = records_under(roots);
        let mut state = Progress {
            total: records.len(),
            running: true,
            ..Progress::default()
        };
        progress(&state);
        let mut report = RebuildReport::default();
        let mut batch: Vec<(TrackRow, Vec<GenreName>)> = Vec::new();
        let mut clear = true;
        for record in records {
            state.current = Some(record.clone());
            match read_record(&record) {
                Some((row, genres)) => {
                    report.tracks += 1;
                    report.genres += genres.len();
                    state.done = report.tracks;
                    batch.push((row, genres));
                }
                None => {
                    report.skipped += 1;
                    state.failed += 1;
                }
            }
            if batch.len() >= REBUILD_BATCH {
                self.write_batch(&mut batch, clear)?;
                clear = false;
                progress(&state);
            }
        }
        self.write_batch(&mut batch, clear)?;
        state.running = false;
        progress(&state);
        Ok(report)
    }

    /// Write one batch in one transaction. The first batch also empties the index.
    fn write_batch(
        &mut self,
        batch: &mut Vec<(TrackRow, Vec<GenreName>)>,
        clear: bool,
    ) -> Result<(), IndexError> {
        if batch.is_empty() && !clear {
            return Ok(());
        }
        let transaction = self.connection.transaction()?;
        if clear {
            transaction.execute("DELETE FROM tracks", [])?;
        }
        {
            let mut statement = transaction.prepare(INSERT)?;
            for (row, _) in batch.iter() {
                bind(&mut statement, row)?;
            }
        }
        for (row, genres) in batch.iter() {
            Self::write_genres(&transaction, &row.fingerprint, genres)?;
        }
        transaction.commit()?;
        batch.clear();
        Ok(())
    }

    /// Insert or replace one row, leaving the rest of the index alone.
    pub fn upsert(&mut self, row: &TrackRow) -> Result<(), IndexError> {
        let transaction = self.connection.transaction()?;
        {
            let mut statement = transaction.prepare(INSERT)?;
            bind(&mut statement, row)?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// Record one finished play (DJP-MEDIA-004).
    ///
    /// Two writes in one transaction: the journal keeps the play itself, and the track row keeps the
    /// summary the collection sorts by — how many times, and when last. A track the index does not
    /// know (played from the files section) keeps its journal row and gets no summary: the summary
    /// belongs to a row, and there is no row.
    pub fn record_play(&mut self, play: &PlayRecord) -> Result<(), IndexError> {
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "INSERT INTO plays (fingerprint, path, deck, started_at_ms, seconds) \
             VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![
                play.fingerprint,
                play.path,
                i64::from(play.deck),
                play.started_at_ms as i64,
                play.seconds
            ],
        )?;
        transaction.execute(
            "UPDATE tracks SET play_count = play_count + 1, last_played_ms = ?2 \
             WHERE fingerprint = ?1",
            rusqlite::params![play.fingerprint, play.started_at_ms as i64],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// The journal, newest first.
    pub fn plays(&self, limit: usize) -> Result<Vec<PlayRecord>, IndexError> {
        let mut statement = self.connection.prepare(
            "SELECT fingerprint, path, deck, started_at_ms, seconds FROM plays \
             ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = statement.query_map([limit as i64], |raw| {
            Ok(PlayRecord {
                fingerprint: raw.get(0)?,
                path: raw.get(1)?,
                deck: raw.get::<_, i64>(2)?.clamp(0, 255) as u8,
                started_at_ms: raw.get::<_, i64>(3)?.max(0) as u64,
                seconds: raw.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The folders the playlists are organised into, as paths, in the order the DJ set.
    pub fn playlist_folders(&self) -> Result<Vec<String>, IndexError> {
        let mut statement = self
            .connection
            .prepare("SELECT path FROM playlist_folders ORDER BY position, path")?;
        let rows = statement.query_map([], |raw| raw.get::<_, String>(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Make a folder. An empty folder is a real thing: it is where the next playlist goes.
    pub fn playlist_folder_create(&mut self, path: &str) -> Result<(), IndexError> {
        let path = path.trim_matches('/');
        if path.is_empty() {
            return Ok(());
        }
        let position: i64 = self.connection.query_row(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM playlist_folders",
            [],
            |row| row.get(0),
        )?;
        self.connection.execute(
            "INSERT OR IGNORE INTO playlist_folders (path, position) VALUES (?1, ?2)",
            rusqlite::params![path, position],
        )?;
        Ok(())
    }

    /// Rename a folder and everything under it: a folder is a path, and its playlists carry it.
    pub fn playlist_folder_rename(&mut self, from: &str, to: &str) -> Result<(), IndexError> {
        let from = from.trim_matches('/');
        let to = to.trim_matches('/');
        if from.is_empty() || to.is_empty() || from == to {
            return Ok(());
        }
        let transaction = self.connection.transaction()?;
        let under = format!("{from}/%");
        transaction.execute(
            // The folder itself and everything under it: `LIKE` alone would rename the children and
            // leave the parent behind.
            "UPDATE playlist_folders SET path = ?2 || SUBSTR(path, ?3) WHERE path = ?1 OR path LIKE ?4",
            rusqlite::params![from, to, from.len() + 1, under],
        )?;
        transaction.execute(
            "UPDATE playlists SET folder = ?2 || SUBSTR(folder, ?3), revision = revision + 1 \
             WHERE folder = ?1 OR folder LIKE ?4",
            rusqlite::params![from, to, from.len() + 1, under],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Delete a folder. Its playlists are not thrown away with it: they move to the root, which is what
    /// a DJ means by "delete this folder" — the folder is the arrangement, not the records.
    pub fn playlist_folder_delete(&mut self, path: &str) -> Result<(), IndexError> {
        let path = path.trim_matches('/');
        if path.is_empty() {
            return Ok(());
        }
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "DELETE FROM playlist_folders WHERE path = ?1 OR path LIKE ?2",
            rusqlite::params![path, format!("{path}/%")],
        )?;
        transaction.execute(
            "UPDATE playlists SET folder = '', revision = revision + 1 \
             WHERE folder = ?1 OR folder LIKE ?2",
            rusqlite::params![path, format!("{path}/%")],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Keep the revision a file brought with it: when a file that is ahead wins the argument, the index
    /// carries the file's revision on, so the next comparison is between equals (DJP-MEDIA-004).
    pub fn playlist_set_revision(
        &mut self,
        playlist: i64,
        revision: i64,
    ) -> Result<(), IndexError> {
        self.connection.execute(
            "UPDATE playlists SET revision = ?2 WHERE id = ?1",
            rusqlite::params![playlist, revision],
        )?;
        Ok(())
    }

    /// Every playlist, in the order of its folder and then of the DJ.
    pub fn playlists(&self) -> Result<Vec<PlaylistRow>, IndexError> {
        let mut statement = self.connection.prepare(
            "SELECT p.id, p.name, p.folder, p.position, p.revision, p.updated_at_ms, \
                    (SELECT COUNT(*) FROM playlist_tracks t WHERE t.playlist_id = p.id) \
             FROM playlists p ORDER BY p.folder, p.position, p.id",
        )?;
        let rows = statement.query_map([], |raw| {
            Ok(PlaylistRow {
                id: raw.get(0)?,
                name: raw.get(1)?,
                folder: raw.get(2)?,
                position: raw.get(3)?,
                revision: raw.get(4)?,
                updated_at_ms: raw.get(5)?,
                tracks: raw.get::<_, i64>(6)?.max(0) as usize,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The rows of a playlist as a page of the collection's shape: the names, the tempo and the key come
    /// from the track row, so the table that draws the collection draws a playlist with the same cells.
    ///
    /// The playlist's own order is the order — no sorting, no filters (owner's decision, 14.11.2026).
    pub fn playlist_page(&self, playlist: i64, query: &PageQuery) -> Result<Page, IndexError> {
        let mut count = String::from(
            "SELECT COUNT(*) FROM playlist_tracks t LEFT JOIN tracks r ON r.fingerprint = t.fingerprint \
             WHERE t.playlist_id = ?1",
        );
        // The join is a LEFT one on purpose: a row whose file has gone is still a row of the playlist, and
        // the DJ must see it to know what he lost. Its empty path is how the panel marks it.
        let mut sql = format!(
            "SELECT COALESCE(r.fingerprint, t.fingerprint), COALESCE(t.path, ''), \
                    COALESCE(r.artist, ''), COALESCE(r.title, ''), COALESCE(r.album, ''), \
                    COALESCE((SELECT group_concat(name, ', ') FROM (
                        SELECT g.name AS name FROM track_genres tg
                        JOIN genres g ON g.id = tg.genre_id
                        WHERE tg.fingerprint = r.fingerprint ORDER BY g.name)),
                        COALESCE(r.genre, '')),
                    COALESCE(r.year, 0), COALESCE(r.bpm, 0), \
                    COALESCE(r.musical_key, ''), COALESCE(r.rating, 0), COALESCE(r.duration_frames, 0), \
                    COALESCE(r.sample_rate, 0), COALESCE(r.gain, 0), COALESCE(r.play_count, 0), \
                    COALESCE(r.last_played_ms, 0), COALESCE(r.analysis_lock, 0), \
                    COALESCE(r.bpm_trend, ''), {SELECT_SQL} \
             FROM playlist_tracks t LEFT JOIN tracks r ON r.fingerprint = t.fingerprint \
             {joins} WHERE t.playlist_id = ?1",
            SELECT_SQL = analysis_level::SELECT_SQL,
            joins = analysis_level::joins("r"),
        );
        let mut args: Vec<Value> = vec![Value::Integer(playlist)];
        if let Some(search) = query
            .search
            .as_ref()
            .filter(|needle| !needle.trim().is_empty())
        {
            let needle = Self::like_needle(search);
            let clause = " AND (dj_lower(COALESCE(r.artist, '')) LIKE ?2 ESCAPE '\\' \
                           OR dj_lower(COALESCE(r.album, '')) LIKE ?2 ESCAPE '\\' \
                           OR dj_lower(COALESCE(r.title, '')) LIKE ?2 ESCAPE '\\' \
                           OR dj_lower(COALESCE(t.path, '')) LIKE ?2 ESCAPE '\\')";
            count.push_str(clause);
            sql.push_str(clause);
            args.push(Value::Text(needle));
        }
        sql.push_str(" ORDER BY t.position, t.id");
        // A page of zero is not a page of nothing: it is a caller that did not choose a width.
        let limit = if query.limit == 0 { 100 } else { query.limit };
        sql.push_str(&format!(" LIMIT {limit} OFFSET {}", query.offset));
        let total: i64 =
            self.connection
                .query_row(&count, params_from_iter(args.iter()), |row| row.get(0))?;
        let mut statement = self.connection.prepare(&sql)?;
        let rows = statement.query_map(params_from_iter(args.iter()), Self::row)?;
        let rows: Vec<TrackRow> = rows.collect::<Result<Vec<_>, _>>()?;
        Ok(Page {
            rows,
            total: total.max(0) as usize,
        })
    }

    /// The rows of one playlist, in order.
    pub fn playlist_tracks(&self, playlist: i64) -> Result<Vec<PlaylistTrackRow>, IndexError> {
        let mut statement = self.connection.prepare(
            "SELECT fingerprint, path FROM playlist_tracks WHERE playlist_id = ?1 \
             ORDER BY position, id",
        )?;
        let rows = statement.query_map([playlist], |raw| {
            Ok(PlaylistTrackRow {
                fingerprint: raw.get(0)?,
                path: raw.get(1)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Store the useful bounds of a track: the frames a load would play.
    ///
    /// The fields live in `.djmeta`; the index keeps them so the generator can filter a whole
    /// collection without opening one file per candidate.
    pub fn set_bounds(
        &mut self,
        fingerprint: &str,
        start_frame: Option<u64>,
        stop_frame: Option<u64>,
    ) -> Result<(), IndexError> {
        self.connection.execute(
            "UPDATE tracks SET start_frame = ?2, stop_frame = ?3 WHERE fingerprint = ?1",
            params![
                fingerprint,
                start_frame.map(|value| i64::try_from(value).unwrap_or(i64::MAX)),
                stop_frame.map(|value| i64::try_from(value).unwrap_or(i64::MAX))
            ],
        )?;
        Ok(())
    }

    /// Make a playlist and answer with its id.
    pub fn playlist_create(
        &mut self,
        name: &str,
        folder: &str,
        now_ms: i64,
    ) -> Result<i64, IndexError> {
        let folder = folder.trim_matches('/');
        let position: i64 = self.connection.query_row(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM playlists WHERE folder = ?1",
            [folder],
            |row| row.get(0),
        )?;
        self.connection.execute(
            "INSERT INTO playlists (name, folder, position, revision, updated_at_ms) \
             VALUES (?1, ?2, ?3, 1, ?4)",
            rusqlite::params![name, folder, position, now_ms],
        )?;
        Ok(self.connection.last_insert_rowid())
    }

    /// Rename a playlist. The name is what the DJ reads; the file mirror follows it.
    pub fn playlist_rename(
        &mut self,
        playlist: i64,
        name: &str,
        now_ms: i64,
    ) -> Result<(), IndexError> {
        self.connection.execute(
            "UPDATE playlists SET name = ?2, revision = revision + 1, updated_at_ms = ?3 WHERE id = ?1",
            rusqlite::params![playlist, name, now_ms],
        )?;
        Ok(())
    }

    /// Delete a playlist and its rows.
    pub fn playlist_delete(&mut self, playlist: i64) -> Result<(), IndexError> {
        self.connection
            .execute("DELETE FROM playlists WHERE id = ?1", [playlist])?;
        Ok(())
    }

    /// Move a playlist to the end of another folder.
    pub fn playlist_move(
        &mut self,
        playlist: i64,
        folder: &str,
        now_ms: i64,
    ) -> Result<(), IndexError> {
        let folder = folder.trim_matches('/');
        let position: i64 = self.connection.query_row(
            "SELECT COALESCE(MAX(position), -1) + 1 FROM playlists WHERE folder = ?1",
            [folder],
            |row| row.get(0),
        )?;
        self.connection.execute(
            "UPDATE playlists SET folder = ?2, position = ?3, revision = revision + 1, \
             updated_at_ms = ?4 WHERE id = ?1",
            rusqlite::params![playlist, folder, position, now_ms],
        )?;
        Ok(())
    }

    /// The whole list of a playlist in one transaction: adding, removing and reordering all end in the
    /// same shape, and the shape is what is written.
    pub fn playlist_set_tracks(
        &mut self,
        playlist: i64,
        tracks: &[PlaylistTrackRow],
        now_ms: i64,
    ) -> Result<(), IndexError> {
        let transaction = self.connection.transaction()?;
        transaction.execute(
            "DELETE FROM playlist_tracks WHERE playlist_id = ?1",
            [playlist],
        )?;
        for (position, track) in tracks.iter().enumerate() {
            transaction.execute(
                "INSERT INTO playlist_tracks (playlist_id, position, fingerprint, path) \
                 VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![playlist, position as i64, track.fingerprint, track.path],
            )?;
        }
        transaction.execute(
            "UPDATE playlists SET revision = revision + 1, updated_at_ms = ?2 WHERE id = ?1",
            rusqlite::params![playlist, now_ms],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Drop the repeats of a track from a playlist, keeping the first of each and the order of the rest.
    /// A duplicate is the same fingerprint — the same sound, even from another path — and the answer says
    /// how many rows went, so the DJ is told what the tool did instead of guessing.
    pub fn playlist_remove_duplicates(
        &mut self,
        playlist: i64,
        now_ms: i64,
    ) -> Result<usize, IndexError> {
        let tracks = self.playlist_tracks(playlist)?;
        let mut seen: Vec<String> = Vec::new();
        let mut kept: Vec<PlaylistTrackRow> = Vec::new();
        for track in tracks {
            if seen.iter().any(|key| key == &track.fingerprint) {
                continue;
            }
            seen.push(track.fingerprint.clone());
            kept.push(track);
        }
        let removed = seen.len();
        let total: usize = self.connection.query_row(
            "SELECT COUNT(*) FROM playlist_tracks WHERE playlist_id = ?1",
            [playlist],
            |row| row.get::<_, i64>(0),
        )? as usize;
        let removed = total.saturating_sub(removed);
        if removed > 0 {
            self.playlist_set_tracks(playlist, &kept, now_ms)?;
        }
        Ok(removed)
    }

    /// Replace the genres of one track.
    ///
    /// A tag is a statement about the track, not a growing list: setting the genres of a track that
    /// already has some replaces them, or a retagged track would keep both the old and the new genre.
    pub fn set_genres(
        &mut self,
        fingerprint: &str,
        genres: &[GenreName],
    ) -> Result<(), IndexError> {
        let transaction = self.connection.transaction()?;
        Self::write_genres(&transaction, fingerprint, genres)?;
        transaction.commit()?;
        Ok(())
    }

    /// A row and its genres in one transaction: a track is never listed without the genres its tag
    /// carried, and a genre is never left pointing at a row that was rolled back.
    pub fn upsert_with_genres(
        &mut self,
        row: &TrackRow,
        genres: &[GenreName],
    ) -> Result<(), IndexError> {
        let transaction = self.connection.transaction()?;
        {
            let mut statement = transaction.prepare(INSERT)?;
            bind(&mut statement, row)?;
        }
        Self::write_genres(&transaction, &row.fingerprint, genres)?;
        transaction.commit()?;
        Ok(())
    }

    /// The genres of one track, by name.
    pub fn genres_of(&self, fingerprint: &str) -> Result<Vec<String>, IndexError> {
        let mut statement = self.connection.prepare(
            "SELECT g.name FROM track_genres tg JOIN genres g ON g.id = tg.genre_id
             WHERE tg.fingerprint = ?1 ORDER BY g.name COLLATE NOCASE",
        )?;
        let names = statement
            .query_map([fingerprint], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(names)
    }

    /// Every genre the collection carries, with the number of tracks, sorted by name.
    pub fn genre_list(&self) -> Result<Vec<(String, u64)>, IndexError> {
        let mut statement = self.connection.prepare(
            "SELECT g.name, COUNT(*) FROM genres g
             JOIN track_genres tg ON tg.genre_id = g.id
             GROUP BY g.id ORDER BY g.name COLLATE NOCASE",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?.max(0) as u64,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// A few paths as the index stores them.
    ///
    /// For the case where the folders were walked and the rows were written, and the page for those very
    /// folders is still empty: what is stored and what was asked have to be compared, not guessed.
    pub fn sample_paths(&self, limit: usize) -> Result<Vec<String>, IndexError> {
        let mut statement = self
            .connection
            .prepare("SELECT path FROM tracks ORDER BY path LIMIT ?1")?;
        let rows = statement.query_map([limit as i64], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// The genres carried under these roots, with how many tracks carry each.
    ///
    /// Empty roots is the whole index. This is what the genre boxes ask: the answer comes from the
    /// `genres` table and its links, never from counting the rows of one page.
    pub fn genre_list_in(
        &self,
        roots: &[std::path::PathBuf],
    ) -> Result<Vec<(String, u64)>, IndexError> {
        let mut args: Vec<Value> = Vec::new();
        let mut filter = String::new();
        if !roots.is_empty() {
            let mut marks = Vec::with_capacity(roots.len() * 2);
            for folder in roots {
                for prefix in Self::root_prefixes(folder) {
                    args.push(Value::Text(prefix));
                    marks.push(format!("t.path LIKE ?{} || '%'", args.len()));
                }
            }
            filter = format!(" WHERE ({})", marks.join(" OR "));
        }
        let sql = format!(
            "SELECT g.name, COUNT(*) FROM genres g
             JOIN track_genres tg ON tg.genre_id = g.id
             JOIN tracks t ON t.fingerprint = tg.fingerprint{filter}
             GROUP BY g.id ORDER BY g.name COLLATE NOCASE"
        );
        let mut statement = self.connection.prepare(&sql)?;
        let rows = statement.query_map(rusqlite::params_from_iter(args.iter()), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?.max(0) as u64,
            ))
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Fingerprints of the tracks carrying any of these genres.
    ///
    /// An empty list selects nothing: «no genre chosen» is the whole collection, and a filter that
    /// returned every track for an empty list would make the caller's mistake look like a feature.
    pub fn tracks_with_genres(&self, wanted: &[String]) -> Result<Vec<String>, IndexError> {
        let mut keys: Vec<String> = Vec::new();
        for raw in wanted {
            let Some(genre) = genres::normalise(raw) else {
                continue;
            };
            if !keys.contains(&genre.key) {
                keys.push(genre.key);
            }
        }
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = (1..=keys.len())
            .map(|index| format!("?{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT DISTINCT tg.fingerprint FROM track_genres tg
             JOIN genres g ON g.id = tg.genre_id
             WHERE g.key IN ({placeholders}) ORDER BY tg.fingerprint"
        );
        let mut statement = self.connection.prepare(&sql)?;
        let bound: Vec<&dyn rusqlite::ToSql> =
            keys.iter().map(|key| key as &dyn rusqlite::ToSql).collect();
        let rows = statement
            .query_map(bound.as_slice(), |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Write the links of one track: replace what was there, reuse genres that already exist.
    fn write_genres(
        transaction: &rusqlite::Transaction<'_>,
        fingerprint: &str,
        genres: &[GenreName],
    ) -> Result<(), IndexError> {
        transaction.execute(
            "DELETE FROM track_genres WHERE fingerprint = ?1",
            [fingerprint],
        )?;
        for genre in genres {
            // The first spelling of a genre wins: `key` is unique, so a later `House` does not
            // overwrite the name the collection already shows.
            transaction.execute(
                "INSERT INTO genres (name, key) VALUES (?1, ?2) ON CONFLICT(key) DO NOTHING",
                params![genre.name, genre.key],
            )?;
            let id: i64 = transaction.query_row(
                "SELECT id FROM genres WHERE key = ?1",
                [&genre.key],
                |row| row.get(0),
            )?;
            transaction.execute(
                "INSERT OR IGNORE INTO track_genres (fingerprint, genre_id) VALUES (?1, ?2)",
                params![fingerprint, id],
            )?;
        }
        Ok(())
    }

    /// How many tracks the index knows.
    pub fn count(&self) -> Result<u64, IndexError> {
        let count: i64 = self
            .connection
            .query_row("SELECT COUNT(*) FROM tracks", [], |row| row.get(0))?;
        Ok(u64::try_from(count).unwrap_or(0))
    }

    /// Find a track by fingerprint, which survives renames and moves.
    pub fn by_fingerprint(&self, fingerprint: &str) -> Result<Option<TrackRow>, IndexError> {
        let row = self
            .connection
            .query_row(
                &format!(
                    "SELECT tracks.fingerprint, tracks.path, tracks.artist, tracks.title, tracks.album, tracks.genre, \
                            tracks.year, tracks.bpm, tracks.musical_key, \
                            tracks.rating, tracks.duration_frames, tracks.sample_rate, tracks.gain, tracks.play_count, \
                            tracks.last_played_ms, tracks.analysis_lock, tracks.bpm_trend, {SELECT_SQL} \
                     FROM tracks {joins} WHERE tracks.fingerprint = ?1",
                    SELECT_SQL = analysis_level::SELECT_SQL,
                    joins = analysis_level::joins("tracks"),
                ),
                [fingerprint],
                Self::row,
            )
            .optional()?;
        Ok(row)
    }

    /// Search titles, artists and albums.
    pub fn search(&self, needle: &str) -> Result<Vec<TrackRow>, IndexError> {
        let pattern = Self::like_needle(needle);
        let mut statement = self.connection.prepare(
            &format!(
                "SELECT tracks.fingerprint, tracks.path, tracks.artist, tracks.title, tracks.album, tracks.genre, \
                        tracks.year, tracks.bpm, tracks.musical_key, \
                        tracks.rating, tracks.duration_frames, tracks.sample_rate, tracks.gain, \
                        tracks.play_count, tracks.last_played_ms, tracks.analysis_lock, tracks.bpm_trend, {SELECT_SQL} \
                 FROM tracks {joins}
                 WHERE dj_lower(tracks.title) LIKE ?1 ESCAPE '\\' OR dj_lower(tracks.artist) LIKE ?1 ESCAPE '\\'
                    OR dj_lower(tracks.album) LIKE ?1 ESCAPE '\\'
                 ORDER BY tracks.artist, tracks.album, tracks.title",
                SELECT_SQL = analysis_level::SELECT_SQL,
                joins = analysis_level::joins("tracks"),
            ),
        )?;
        let rows = statement
            .query_map([pattern], Self::row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The prefixes that make a row belong to a folder.
    ///
    /// A row belongs to a root when its path starts with the folder and then a separator: without the separator
    /// a sibling like `/music/one2` would pass for `/music/one`. Both separators are offered, because the index
    /// can hold rows written on either platform and Windows paths use `\`.
    fn root_prefixes(folder: &std::path::Path) -> [String; 2] {
        let text = folder.to_string_lossy();
        let trimmed = text.trim_end_matches(['/', '\\']);
        [format!("{trimmed}/"), format!("{trimmed}\\")]
    }

    /// One page of the collection: ordered, filtered and searched **in SQL**.
    ///
    /// This is the question the interface asks over the bridge. A page keeps the cost of opening the
    /// section the same on a hundred thousand rows as on a thousand, and the ordering is the database's
    /// job — a second sort in the caller is a second opinion about what the DJ clicked.
    pub fn page(&self, query: &PageQuery) -> Result<Page, IndexError> {
        let mut args: Vec<Value> = Vec::new();
        let mut filters: Vec<String> = Vec::new();

        // The index is one for the whole machine; the list is one for the roots the DJ opened. Without
        // this, a collection of forty records would show whatever else the index happens to hold.
        if !query.roots.is_empty() {
            let mut marks = Vec::with_capacity(query.roots.len() * 2);
            for folder in &query.roots {
                for prefix in Self::root_prefixes(folder) {
                    args.push(Value::Text(prefix));
                    marks.push(format!("path LIKE ?{} || '%'", args.len()));
                }
            }
            filters.push(format!("({})", marks.join(" OR ")));
        }

        if let Some(search) = query
            .search
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            args.push(Value::Text(Self::like_needle(search)));
            let at = args.len();
            filters.push(format!(
                "(dj_lower(artist) LIKE ?{at} ESCAPE '\\' OR dj_lower(album) LIKE ?{at} ESCAPE '\\' \
                 OR dj_lower(title) LIKE ?{at} ESCAPE '\\')"
            ));
        }

        let keys: Vec<String> = query
            .genres
            .iter()
            .filter_map(|raw| genres::normalise(raw))
            .map(|genre| genre.key)
            .collect();
        if !keys.is_empty() {
            let mut marks = Vec::with_capacity(keys.len());
            for key in keys {
                args.push(Value::Text(key));
                marks.push(format!("?{}", args.len()));
            }
            // One genre is enough: the chips are a union, not a demand that a track be both at once.
            filters.push(format!(
                "EXISTS (SELECT 1 FROM track_genres tg JOIN genres g ON g.id = tg.genre_id \
                 WHERE tg.fingerprint = tracks.fingerprint AND g.key IN ({}))",
                marks.join(", ")
            ));
        }

        if let Some(min) = query.bpm_min {
            args.push(Value::Real(min));
            filters.push(format!(
                "tracks.bpm IS NOT NULL AND tracks.bpm >= ?{}",
                args.len()
            ));
        }
        if let Some(max) = query.bpm_max {
            args.push(Value::Real(max));
            filters.push(format!(
                "tracks.bpm IS NOT NULL AND tracks.bpm <= ?{}",
                args.len()
            ));
        }
        if let Some(lock) = query.lock {
            args.push(Value::Integer(i64::from(lock)));
            filters.push(format!("tracks.analysis_lock = ?{}", args.len()));
        }
        let keys: Vec<String> = query
            .keys
            .iter()
            .map(|key| key.trim().to_lowercase())
            .filter(|key| !key.is_empty())
            .collect();
        if !keys.is_empty() {
            let mut marks = Vec::with_capacity(keys.len());
            for key in keys {
                args.push(Value::Text(key));
                marks.push(format!("?{}", args.len()));
            }
            filters.push(format!(
                "dj_lower(COALESCE(tracks.musical_key, '')) IN ({})",
                marks.join(", ")
            ));
        }

        let where_sql = if filters.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", filters.join(" AND "))
        };

        // The count is what the filter found, not what the page holds: the list needs to know how long
        // it is before it has been scrolled to the end.
        let total: i64 = self.connection.query_row(
            &format!("SELECT COUNT(*) FROM tracks{where_sql}"),
            params_from_iter(args.iter()),
            |row| row.get(0),
        )?;

        // A page of zero is not a page of nothing: it is a caller that did not choose a width.
        let limit = if query.limit == 0 { 100 } else { query.limit };
        args.push(Value::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
        let limit_at = args.len();
        args.push(Value::Integer(
            i64::try_from(query.offset).unwrap_or(i64::MAX),
        ));
        let offset_at = args.len();

        // The genre a row shows is the one the links say, not the string the row was imported with: the
        // filter reads `track_genres`, and a list that read `tracks.genre` showed nothing for every track
        // whose styles were split after the import (owner's report, 02.12).
        let sql = format!(
            "SELECT tracks.fingerprint, tracks.path, tracks.artist, tracks.title, tracks.album,
                    COALESCE((SELECT group_concat(name, ', ') FROM (
                        SELECT g.name AS name FROM track_genres tg
                        JOIN genres g ON g.id = tg.genre_id
                        WHERE tg.fingerprint = tracks.fingerprint ORDER BY g.name)),
                        COALESCE(tracks.genre, '')),
                    tracks.year, tracks.bpm, tracks.musical_key,
                    tracks.rating, tracks.duration_frames, tracks.sample_rate, tracks.gain, tracks.play_count, tracks.last_played_ms, tracks.analysis_lock, tracks.bpm_trend, {SELECT_SQL}
             FROM tracks {joins}{where_sql}{} LIMIT ?{limit_at} OFFSET ?{offset_at}",
            order_clause(&query.order),
            SELECT_SQL = analysis_level::SELECT_SQL,
            joins = analysis_level::joins("tracks"),
        );
        let mut statement = self.connection.prepare(&sql)?;
        let rows = statement
            .query_map(params_from_iter(args.iter()), Self::row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Page {
            rows,
            total: usize::try_from(total).unwrap_or(usize::MAX),
        })
    }

    /// One page for the playlist generator: tracks joined with their Detailed features.
    ///
    /// This is deliberately a separate query from [`Index::page`]: the collection list is the DJ's
    /// view and has its own wire shape, while the generator asks by measurements. Only rows whose
    /// detailed pass exists can match a feature filter; an empty filter still shows all tracks that
    /// have a detailed row.
    pub fn detailed_page(&self, query: &DetailedQuery) -> Result<DetailedPage, IndexError> {
        let mut args: Vec<Value> = Vec::new();
        let mut filters: Vec<String> = Vec::new();

        if !query.roots.is_empty() {
            let mut marks = Vec::with_capacity(query.roots.len() * 2);
            for folder in &query.roots {
                for prefix in Self::root_prefixes(folder) {
                    args.push(Value::Text(prefix));
                    marks.push(format!("tracks.path LIKE ?{} || '%'", args.len()));
                }
            }
            filters.push(format!("({})", marks.join(" OR ")));
        }
        if let Some(search) = query
            .search
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            args.push(Value::Text(Self::like_needle(search)));
            let at = args.len();
            filters.push(format!(
                "(dj_lower(tracks.artist) LIKE ?{at} ESCAPE '\\' OR dj_lower(tracks.album) LIKE ?{at} ESCAPE '\\' OR dj_lower(tracks.title) LIKE ?{at} ESCAPE '\\')"
            ));
        }

        macro_rules! range {
            ($field:literal, $min:expr, $max:expr) => {
                if let Some(value) = $min {
                    args.push(Value::Real(f64::from(value)));
                    filters.push(format!("track_detailed.{} >= ?{}", $field, args.len()));
                }
                if let Some(value) = $max {
                    args.push(Value::Real(f64::from(value)));
                    filters.push(format!("track_detailed.{} <= ?{}", $field, args.len()));
                }
            };
        }
        if let Some(value) = query.bpm_min {
            args.push(Value::Real(f64::from(value)));
            filters.push(format!("tracks.bpm >= ?{}", args.len()));
        }
        if let Some(value) = query.bpm_max {
            args.push(Value::Real(f64::from(value)));
            filters.push(format!("tracks.bpm <= ?{}", args.len()));
        }
        range!("energy", query.energy_min, query.energy_max);
        range!("valence_proxy", query.valence_min, query.valence_max);
        range!("arousal", query.arousal_min, query.arousal_max);
        range!("vocal_score", query.vocal_min, query.vocal_max);
        range!("harmonic_ratio", query.harmonic_min, query.harmonic_max);
        range!("drum_onset_density", query.drum_min, query.drum_max);
        range!("lead_score", query.lead_min, query.lead_max);
        range!("backing_score", query.backing_min, query.backing_max);
        range!("lra", query.lra_min, query.lra_max);
        range!("onset_density", query.onset_min, query.onset_max);
        range!("bass_punch", query.bass_min, query.bass_max);
        range!(
            "danceability",
            query.danceability_min,
            query.danceability_max
        );
        for (column, min, max) in [
            (
                "tempo_confidence",
                query.tempo_confidence_min,
                query.tempo_confidence_max,
            ),
            (
                "key_confidence",
                query.key_confidence_min,
                query.key_confidence_max,
            ),
        ] {
            if let Some(value) = min {
                args.push(Value::Real(f64::from(value)));
                filters.push(format!("ta.{column} >= ?{}", args.len()));
            }
            if let Some(value) = max {
                args.push(Value::Real(f64::from(value)));
                filters.push(format!("ta.{column} <= ?{}", args.len()));
            }
        }

        if let Some(value) = query.rating_min {
            args.push(Value::Integer(i64::from(value)));
            filters.push(format!("tracks.rating >= ?{}", args.len()));
        }
        if let Some(value) = query.rating_max {
            args.push(Value::Integer(i64::from(value)));
            filters.push(format!("tracks.rating <= ?{}", args.len()));
        }
        if let Some(value) = query.year_min {
            args.push(Value::Integer(value));
            filters.push(format!("tracks.year >= ?{}", args.len()));
        }
        if let Some(value) = query.year_max {
            args.push(Value::Integer(value));
            filters.push(format!("tracks.year <= ?{}", args.len()));
        }
        if let Some(value) = query.play_min {
            args.push(Value::Integer(i64::try_from(value).unwrap_or(i64::MAX)));
            filters.push(format!("tracks.play_count >= ?{}", args.len()));
        }
        if let Some(value) = query.play_max {
            args.push(Value::Integer(i64::try_from(value).unwrap_or(i64::MAX)));
            filters.push(format!("tracks.play_count <= ?{}", args.len()));
        }
        if let Some(value) = query.duration_min {
            args.push(Value::Real(f64::from(value)));
            filters.push(format!(
                "(CAST(CASE WHEN tracks.stop_frame > tracks.start_frame THEN tracks.stop_frame - tracks.start_frame ELSE tracks.duration_frames END AS REAL) / NULLIF(tracks.sample_rate, 0)) >= ?{}",
                args.len()
            ));
        }
        if let Some(value) = query.duration_max {
            args.push(Value::Real(f64::from(value)));
            filters.push(format!(
                "(CAST(CASE WHEN tracks.stop_frame > tracks.start_frame THEN tracks.stop_frame - tracks.start_frame ELSE tracks.duration_frames END AS REAL) / NULLIF(tracks.sample_rate, 0)) <= ?{}",
                args.len()
            ));
        }
        if !query.genres.is_empty() {
            let mut marks = Vec::with_capacity(query.genres.len());
            for genre in &query.genres {
                args.push(Value::Text(genre.clone()));
                marks.push(format!("?{}", args.len()));
            }
            filters.push(format!(
                "EXISTS (SELECT 1 FROM track_genres tg JOIN genres g ON g.id = tg.genre_id                  WHERE tg.fingerprint = tracks.fingerprint AND g.name IN ({}))",
                marks.join(", ")
            ));
        }

        if let Some(mood) = query
            .mood
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            args.push(Value::Text(mood.to_string()));
            filters.push(format!("track_detailed.mood_clap2_label = ?{}", args.len()));
        }
        if let Some(agreement) = query.agreement {
            args.push(Value::Integer(i64::from(agreement)));
            filters.push(format!("track_detailed.mood_agreement = ?{}", args.len()));
        }
        if let Some(status) = query.mood_status {
            match status {
                crate::meta::MoodStatus::NoOpinion => {
                    filters.push("track_detailed.mood_clap2_label IS NULL".to_string());
                }
                crate::meta::MoodStatus::Agreed => {
                    filters.push("track_detailed.mood_clap2_label IS NOT NULL AND track_detailed.mood_agreement = 1".to_string());
                }
                crate::meta::MoodStatus::Uncertain => {
                    filters.push("track_detailed.mood_clap2_label IS NOT NULL AND track_detailed.mood_agreement = 0".to_string());
                }
            }
        }
        for (column, wanted) in [
            ("clean_intro", query.clean_intro),
            ("clean_outro", query.clean_outro),
        ] {
            if let Some(value) = wanted {
                args.push(Value::Integer(i64::from(value)));
                filters.push(format!("track_detailed.{column} = ?{}", args.len()));
            }
        }

        let mut where_sql = " WHERE track_detailed.fingerprint IS NOT NULL".to_string();
        if !filters.is_empty() {
            where_sql.push_str(&format!(" AND {}", filters.join(" AND ")));
        }
        let total: i64 = self.connection.query_row(
            &format!(
                "SELECT COUNT(*) FROM tracks JOIN track_detailed ON track_detailed.fingerprint = tracks.fingerprint                  LEFT JOIN track_analysis ta ON ta.fingerprint = tracks.fingerprint{where_sql}"
            ),
            params_from_iter(args.iter()),
            |row| row.get(0),
        )?;

        let limit = if query.limit == 0 { 100 } else { query.limit };
        args.push(Value::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
        let limit_at = args.len();
        args.push(Value::Integer(
            i64::try_from(query.offset).unwrap_or(i64::MAX),
        ));
        let offset_at = args.len();
        let direction = if query.ascending { "ASC" } else { "DESC" };
        let (null_guard, order) = match query.order {
            DetailedOrder::Artist => ("trim(tracks.artist) = ''", "tracks.artist COLLATE NOCASE"),
            DetailedOrder::Bpm => ("tracks.bpm IS NULL", "tracks.bpm"),
            DetailedOrder::Energy => ("track_detailed.energy IS NULL", "track_detailed.energy"),
            DetailedOrder::Valence => (
                "track_detailed.valence_proxy IS NULL",
                "track_detailed.valence_proxy",
            ),
            DetailedOrder::Arousal => ("track_detailed.arousal IS NULL", "track_detailed.arousal"),
            DetailedOrder::Vocal => (
                "track_detailed.vocal_score IS NULL",
                "track_detailed.vocal_score",
            ),
            DetailedOrder::Drum => (
                "track_detailed.drum_onset_density IS NULL",
                "track_detailed.drum_onset_density",
            ),
        };
        let sql = format!(
            "SELECT tracks.fingerprint, tracks.path, tracks.artist, tracks.title, tracks.album,
                    tracks.bpm, tracks.musical_key, track_detailed.energy, track_detailed.loudness_db,
                    track_detailed.valence_proxy, track_detailed.arousal, track_detailed.vocal_score,
                    track_detailed.harmonic_ratio, track_detailed.clean_intro,
                    track_detailed.clean_outro, track_detailed.mood_clap2_label,
                    track_detailed.mood_clap2_margin, track_detailed.mood_proxy_label,
                    track_detailed.mood_agreement, track_detailed.drum_onset_density,
                    track_detailed.intro_end_ms, track_detailed.outro_start_ms,
                    track_detailed.lead_score, track_detailed.backing_score,
                    track_detailed.lead_activity, track_detailed.backing_activity,
                    track_detailed.valence,
                    tracks.bpm_trend, tracks.duration_frames, tracks.sample_rate,
                    tracks.start_frame, tracks.stop_frame, tracks.rating, tracks.year,
                    tracks.play_count, tracks.last_played_ms, tracks.gain,
                    COALESCE((SELECT group_concat(g.name, ', ')
                              FROM track_genres tg JOIN genres g ON g.id = tg.genre_id
                              WHERE tg.fingerprint = tracks.fingerprint), ''),
                    ta.tempo_confidence, ta.key_confidence,
                    track_detailed.lra, track_detailed.onset_density,
                    track_detailed.bass_punch, track_detailed.danceability,
                    track_detailed.band_balance, track_detailed.timbre_vec,
                    track_detailed.energy_curve, track_detailed.vocal_activity,
                    track_detailed.stem_balance
             FROM tracks JOIN track_detailed ON track_detailed.fingerprint = tracks.fingerprint
             LEFT JOIN track_analysis ta ON ta.fingerprint = tracks.fingerprint
             {where_sql}
             ORDER BY CASE WHEN {null_guard} THEN 1 ELSE 0 END, {order} {direction},
                      tracks.artist COLLATE NOCASE, tracks.album COLLATE NOCASE,
                      tracks.title COLLATE NOCASE
             LIMIT ?{limit_at} OFFSET ?{offset_at}"
        );
        let mut statement = self.connection.prepare(&sql)?;
        let rows = statement
            .query_map(params_from_iter(args.iter()), Self::detailed_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(DetailedPage {
            rows,
            total: usize::try_from(total).unwrap_or(usize::MAX),
        })
    }

    fn detailed_row(raw: &rusqlite::Row<'_>) -> rusqlite::Result<DetailedRow> {
        Ok(DetailedRow {
            fingerprint: raw.get(0)?,
            path: raw.get(1)?,
            artist: raw.get(2)?,
            title: raw.get(3)?,
            album: raw.get(4)?,
            bpm: raw.get(5)?,
            musical_key: raw.get(6)?,
            energy: raw.get::<_, Option<f64>>(7)?.map(|value| value as f32),
            loudness_db: raw.get::<_, Option<f64>>(8)?.map(|value| value as f32),
            valence_proxy: raw.get::<_, Option<f64>>(9)?.map(|value| value as f32),
            arousal: raw.get::<_, Option<f64>>(10)?.map(|value| value as f32),
            vocal_score: raw.get::<_, Option<f64>>(11)?.map(|value| value as f32),
            harmonic_ratio: raw.get::<_, Option<f64>>(12)?.map(|value| value as f32),
            clean_intro: raw.get::<_, Option<i64>>(13)?.map(|value| value != 0),
            clean_outro: raw.get::<_, Option<i64>>(14)?.map(|value| value != 0),
            mood_clap2_label: raw.get::<_, Option<String>>(15)?,
            mood_clap2_margin: raw.get::<_, Option<f64>>(16)?.map(|value| value as f32),
            mood_proxy_label: raw.get::<_, Option<String>>(17)?,
            mood_agreement: raw.get::<_, Option<i64>>(18)?.map(|value| value != 0),
            drum_onset_density: raw.get::<_, Option<f64>>(19)?.map(|value| value as f32),
            intro_end_ms: raw
                .get::<_, Option<i64>>(20)?
                .and_then(|value| u32::try_from(value).ok()),
            outro_start_ms: raw
                .get::<_, Option<i64>>(21)?
                .and_then(|value| u32::try_from(value).ok()),
            lead_score: raw.get::<_, Option<f64>>(22)?.map(|value| value as f32),
            backing_score: raw.get::<_, Option<f64>>(23)?.map(|value| value as f32),
            lead_activity: raw
                .get::<_, Option<Vec<u8>>>(24)?
                .map(|bytes| blob_to_floats(&bytes)),
            backing_activity: raw
                .get::<_, Option<Vec<u8>>>(25)?
                .map(|bytes| blob_to_floats(&bytes)),
            valence: raw.get::<_, Option<f64>>(26)?.map(|value| value as f32),
            bpm_trend: raw.get(27)?,
            duration_frames: raw
                .get::<_, Option<i64>>(28)?
                .and_then(|value| u64::try_from(value).ok()),
            sample_rate: raw
                .get::<_, Option<i64>>(29)?
                .and_then(|value| u32::try_from(value).ok()),
            start_frame: raw
                .get::<_, Option<i64>>(30)?
                .and_then(|value| u64::try_from(value).ok()),
            stop_frame: raw
                .get::<_, Option<i64>>(31)?
                .and_then(|value| u64::try_from(value).ok()),
            rating: flow_u8(raw.get::<_, i64>(32)?),
            year: raw.get(33)?,
            play_count: raw.get::<_, i64>(34)?.try_into().unwrap_or(u64::MAX),
            last_played_ms: raw
                .get::<_, Option<i64>>(35)?
                .and_then(|value| u64::try_from(value).ok()),
            auto_gain_db: db_of_gain(raw.get::<_, f64>(36)?),
            genres: raw.get(37)?,
            tempo_confidence: raw.get::<_, Option<f64>>(38)?.map(|value| value as f32),
            key_confidence: raw.get::<_, Option<f64>>(39)?.map(|value| value as f32),
            lra: raw.get::<_, Option<f64>>(40)?.map(|value| value as f32),
            onset_density: raw.get::<_, Option<f64>>(41)?.map(|value| value as f32),
            bass_punch: raw.get::<_, Option<f64>>(42)?.map(|value| value as f32),
            danceability: raw.get::<_, Option<f64>>(43)?.map(|value| value as f32),
            band_balance: raw
                .get::<_, Option<Vec<u8>>>(44)?
                .map(|bytes| three_of(&bytes)),
            timbre_vec: raw
                .get::<_, Option<Vec<u8>>>(45)?
                .map(|bytes| blob_to_floats(&bytes)),
            energy_curve: raw
                .get::<_, Option<Vec<u8>>>(46)?
                .map(|bytes| blob_to_floats(&bytes)),
            vocal_activity: raw
                .get::<_, Option<Vec<u8>>>(47)?
                .map(|bytes| blob_to_floats(&bytes)),
            stem_balance: raw
                .get::<_, Option<Vec<u8>>>(48)?
                .map(|bytes| six_of(&bytes)),
        })
    }

    /// Column names, so a test can prove that cue points do not live here.
    pub fn columns(&self) -> Result<Vec<String>, IndexError> {
        let mut statement = self.connection.prepare("PRAGMA table_info(tracks)")?;
        let names = statement
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(names)
    }

    fn row(raw: &rusqlite::Row<'_>) -> rusqlite::Result<TrackRow> {
        Ok(TrackRow {
            fingerprint: raw.get(0)?,
            path: raw.get(1)?,
            artist: raw.get(2)?,
            title: raw.get(3)?,
            album: raw.get(4)?,
            genre: raw.get(5)?,
            year: raw.get(6)?,
            bpm: raw.get(7)?,
            musical_key: raw.get(8)?,
            rating: raw.get::<_, i64>(9)?.clamp(0, 255) as u8,
            duration_frames: raw
                .get::<_, Option<i64>>(10)?
                .map(|frames| frames.max(0) as u64),
            sample_rate: raw
                .get::<_, Option<i64>>(11)?
                .map(|rate| rate.clamp(0, i64::from(u32::MAX)) as u32),
            gain: raw.get(12)?,
            play_count: raw.get::<_, i64>(13)?.max(0) as u64,
            last_played_ms: raw.get::<_, Option<i64>>(14)?.map(|ms| ms.max(0) as u64),
            analysis_lock: raw.get(15)?,
            bpm_trend: raw.get(16)?,
            analysis_level: raw.get(17)?,
        })
    }
}

/// One statement for both paths: a rebuild and a single row must write the same columns.
/// The user's data folder: `$XDG_DATA_HOME` when it is absolute, else `$HOME/.local/share`.
///
/// The environment is read here and nowhere else: a second reader of `XDG_DATA_HOME` is a second
/// opinion about where the database lives.
pub fn data_folder() -> Option<PathBuf> {
    dj_paths::data_dir()
}

/// The same decision, taken from values instead of the environment.
///
/// A relative `XDG_DATA_HOME` is not a data folder: the spec says so, and a database that follows the
/// working directory is a database found twice.
pub fn data_folder_from(xdg: Option<&Path>, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(folder) = xdg.filter(|folder| folder.is_absolute()) {
        return Some(folder.to_path_buf());
    }
    home.map(|home| home.join(".local").join("share"))
}

/// A column the collection can be ordered by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrderBy {
    Artist,
    Album,
    Title,
    Bpm,
    Key,
    Time,
}

/// One question about a page of the collection.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PageQuery {
    /// The sort keys in order, each with its direction. Empty means artist, album, title.
    pub order: Vec<(OrderBy, bool)>,
    /// Genres to narrow to: a track is kept when it carries any of them. Empty is the whole collection.
    pub genres: Vec<String>,
    /// What the DJ typed: artist, album or title.
    pub search: Option<String>,
    pub offset: usize,
    /// How many rows the page holds. Zero means a hundred — a caller that did not choose a width.
    pub limit: usize,
    /// The folders the list is opened on: a row outside them is not in this collection. Empty means
    /// every row, which is what a rebuild or a probe wants.
    pub roots: Vec<std::path::PathBuf>,
    /// Lower bound of the tempo range; omitted keeps every tempo.
    pub bpm_min: Option<f64>,
    /// Upper bound of the tempo range; omitted keeps every tempo.
    pub bpm_max: Option<f64>,
    /// Keys to keep, trimmed and lower-cased by the caller; a track with no musical_key never matches.
    pub keys: Vec<String>,
    /// Restrict to tracks whose grid lock state matches; `None` keeps every lock state.
    pub lock: Option<bool>,
}

/// What the playlist generator orders a Detailed page by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DetailedOrder {
    /// The DJ's default: artist, album, title.
    #[default]
    Artist,
    /// Tempo.
    Bpm,
    /// Deep-1 energy.
    Energy,
    /// Deep-1 valence proxy.
    Valence,
    /// Deep-1 arousal.
    Arousal,
    /// Deep-2 vocal share.
    Vocal,
    /// Deep-2 drum onset density.
    Drum,
}

/// One question about tracks and their Detailed features.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DetailedQuery {
    /// The folders the generator is working in; empty means every root.
    pub roots: Vec<std::path::PathBuf>,
    /// Matched against artist, album and title.
    pub search: Option<String>,
    /// Tempo range, BPM.
    pub bpm_min: Option<f32>,
    pub bpm_max: Option<f32>,
    /// Deep-1 energy, 0…1.
    pub energy_min: Option<f32>,
    pub energy_max: Option<f32>,
    /// Deep-1 valence/arousal, 0…1.
    pub valence_min: Option<f32>,
    pub valence_max: Option<f32>,
    pub arousal_min: Option<f32>,
    pub arousal_max: Option<f32>,
    /// Deep-2 vocal share, 0…1.
    pub vocal_min: Option<f32>,
    pub vocal_max: Option<f32>,
    /// Deep-2 drum onset density, peaks per second.
    pub drum_min: Option<f32>,
    pub drum_max: Option<f32>,
    /// Share of lead vocals, when Duality ran.
    pub lead_min: Option<f32>,
    pub lead_max: Option<f32>,
    /// Share of backing vocals, when Duality ran.
    pub backing_min: Option<f32>,
    pub backing_max: Option<f32>,
    /// Loudness range, LU.
    pub lra_min: Option<f32>,
    pub lra_max: Option<f32>,
    /// Onsets per second.
    pub onset_min: Option<f32>,
    pub onset_max: Option<f32>,
    /// Low-band onset strength.
    pub bass_min: Option<f32>,
    pub bass_max: Option<f32>,
    /// Danceability proxy.
    pub danceability_min: Option<f32>,
    pub danceability_max: Option<f32>,
    /// The DJ's rating.
    pub rating_min: Option<u8>,
    pub rating_max: Option<u8>,
    /// Release year.
    pub year_min: Option<i64>,
    pub year_max: Option<i64>,
    /// Play count.
    pub play_min: Option<u64>,
    pub play_max: Option<u64>,
    /// Useful length in seconds.
    pub duration_min: Option<f32>,
    pub duration_max: Option<f32>,
    /// Grid confidence.
    pub tempo_confidence_min: Option<f32>,
    pub tempo_confidence_max: Option<f32>,
    /// Key confidence.
    pub key_confidence_min: Option<f32>,
    pub key_confidence_max: Option<f32>,
    /// Style names, any of them.
    pub genres: Vec<String>,
    /// Deep-2 harmonic ratio, 0…1.
    pub harmonic_min: Option<f32>,
    pub harmonic_max: Option<f32>,
    /// The CLAP2 opinion, one of calm/sad/aggressive/euphoric.
    pub mood: Option<String>,
    /// `Some(false)` is the uncertain set: CLAP2 and the proxy disagree.
    pub agreement: Option<bool>,
    /// The same policy as `DetailedRow::mood_status`: no opinion, agreed or uncertain.
    pub mood_status: Option<crate::meta::MoodStatus>,
    /// Clean intro/outro flags; `Some(true)` keeps only clean ones.
    pub clean_intro: Option<bool>,
    pub clean_outro: Option<bool>,
    /// Which feature orders the page.
    pub order: DetailedOrder,
    /// True for A→Z / low→high.
    pub ascending: bool,
    pub offset: usize,
    /// Zero means a hundred.
    pub limit: usize,
}

/// One row for the generator: the names plus the measurements it filters on.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailedRow {
    pub fingerprint: String,
    pub path: String,
    pub artist: String,
    pub title: String,
    pub album: String,
    pub bpm: Option<f64>,
    pub musical_key: Option<String>,
    pub energy: Option<f32>,
    pub loudness_db: Option<f32>,
    pub valence_proxy: Option<f32>,
    pub arousal: Option<f32>,
    pub vocal_score: Option<f32>,
    pub drum_onset_density: Option<f32>,
    pub intro_end_ms: Option<u32>,
    pub outro_start_ms: Option<u32>,
    /// Lead share of the vocal energy, when Duality ran.
    pub lead_score: Option<f32>,
    /// Backing share of the vocal energy, when Duality ran.
    pub backing_score: Option<f32>,
    /// Lead curve in 64 bar positions.
    pub lead_activity: Option<Vec<f32>>,
    /// Backing curve in 64 bar positions.
    pub backing_activity: Option<Vec<f32>>,
    /// The refined valence, when CLAP2 projected its four scores onto the axis.
    pub valence: Option<f32>,
    pub harmonic_ratio: Option<f32>,
    pub clean_intro: Option<bool>,
    pub clean_outro: Option<bool>,
    pub mood_clap2_label: Option<String>,
    pub mood_clap2_margin: Option<f32>,
    pub mood_proxy_label: Option<String>,
    pub mood_agreement: Option<bool>,
    /// The symbol after the tempo: `↗`, `↘`, `~` or empty.
    pub bpm_trend: String,
    /// Confidence of the grid that produced the tempo.
    pub tempo_confidence: Option<f32>,
    /// Confidence of the key detector.
    pub key_confidence: Option<f32>,
    /// Loudness range, LU.
    pub lra: Option<f32>,
    /// Spectral-flux onsets per second.
    pub onset_density: Option<f32>,
    /// Low-band onset strength, 0…1.
    pub bass_punch: Option<f32>,
    /// Tempo confidence weighted by onset density.
    pub danceability: Option<f32>,
    /// Low / mid / high share of the spectrum.
    pub band_balance: Option<[f32; 3]>,
    /// MFCC means/deviations and spectral shape.
    pub timbre_vec: Option<Vec<f32>>,
    /// Share of each stem's energy.
    pub stem_balance: Option<[f32; 6]>,
    /// Names of every style the track belongs to.
    pub genres: String,
    /// Frames in the file.
    pub duration_frames: Option<u64>,
    /// Native sample rate.
    pub sample_rate: Option<u32>,
    /// First frame a load would play.
    pub start_frame: Option<u64>,
    /// Last frame a load would play.
    pub stop_frame: Option<u64>,
    /// The DJ's rating.
    pub rating: u8,
    /// Release year.
    pub year: Option<i64>,
    /// How many times the track was played.
    pub play_count: u64,
    /// When it was last played, milliseconds since the epoch.
    pub last_played_ms: Option<u64>,
    /// Linear gain in the index, expressed in dB.
    pub auto_gain_db: f32,
    /// RMS over 32 bar positions, normalised.
    pub energy_curve: Option<Vec<f32>>,
    /// Vocal share in 64 bar positions.
    pub vocal_activity: Option<Vec<f32>>,
}

impl DetailedRow {
    /// The part a load would actually play, when the bounds are known.
    pub fn useful_frames(&self) -> Option<u64> {
        match (self.start_frame, self.stop_frame) {
            (Some(start), Some(stop)) if stop > start => Some(stop - start),
            _ => self.duration_frames,
        }
    }

    /// The useful length in seconds, when the sample rate is known.
    pub fn useful_seconds(&self) -> Option<f64> {
        let rate = self.sample_rate?;
        (rate > 0).then(|| {
            self.useful_frames()
                .map(|frames| frames as f64 / f64::from(rate))
        })?
    }
}

impl DetailedRow {
    /// The policy the generator reads: only an explicit agreement is accepted.
    pub fn mood_status(&self) -> crate::meta::MoodStatus {
        match (&self.mood_clap2_label, self.mood_agreement) {
            (None, _) => crate::meta::MoodStatus::NoOpinion,
            (Some(_), Some(true)) => crate::meta::MoodStatus::Agreed,
            (Some(_), Some(false) | None) => crate::meta::MoodStatus::Uncertain,
        }
    }
}

/// The answer for the generator.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DetailedPage {
    pub rows: Vec<DetailedRow>,
    pub total: usize,
}

/// The answer: the rows of the page, and how many the filter found in all.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub rows: Vec<TrackRow>,
    pub total: usize,
}

/// The ORDER BY the sort keys ask for.
///
/// A row with nothing to say in the column goes last whichever way the sort runs: an empty BPM at the
/// top of a descending sort is not the fastest track, it is a missing number.
fn order_clause(order: &[(OrderBy, bool)]) -> String {
    if order.is_empty() {
        return " ORDER BY artist COLLATE NOCASE, album COLLATE NOCASE, title COLLATE NOCASE"
            .to_string();
    }
    let mut parts: Vec<String> = Vec::with_capacity(order.len() * 2);
    for (column, ascending) in order {
        let (empty, name) = match column {
            OrderBy::Artist => ("trim(artist) = ''", "artist COLLATE NOCASE"),
            OrderBy::Album => ("trim(album) = ''", "album COLLATE NOCASE"),
            OrderBy::Title => ("trim(title) = ''", "title COLLATE NOCASE"),
            // Tempo is compared to a hundredth, the precision the measurement has: `142.0` and `142.004`
            // are the same tempo to a DJ, and the name decides between them — the list says so, and the
            // index has to say the same or the order changes when an answer arrives.
            OrderBy::Bpm => ("bpm IS NULL", "CAST(round(bpm * 100) AS INTEGER)"),
            // A key is read on the circle, not in the alphabet: `2d` is the first, `10d` is the tenth, and
            // sorting the text puts ten before two. The wheel number and the side are what a DJ hears as
            // near, so the index sorts by them and falls back to the text only for keys it cannot read.
            OrderBy::Key => (
                "trim(musical_key) = ''",
                "CASE WHEN musical_key GLOB '*[0-9][dDmAaBb]' THEN CAST(substr(trim(musical_key), 1, \
                 length(trim(musical_key)) - 1) AS INTEGER) * 2 + CASE WHEN \
                 lower(substr(trim(musical_key), -1)) IN ('m', 'b') THEN 1 ELSE 0 END ELSE 999 END, \
                 musical_key COLLATE NOCASE",
            ),
            OrderBy::Time => ("duration_frames IS NULL", "duration_frames"),
        };
        parts.push(format!("CASE WHEN {empty} THEN 1 ELSE 0 END"));
        parts.push(format!(
            "{name} {}",
            if *ascending { "ASC" } else { "DESC" }
        ));
    }
    // Rows the keys cannot tell apart stand in name order: equal tempos keep their albums together, and a
    // list that reshuffles between them jumps under the hand. The fallback comes last, so a second key the
    // DJ chose still decides before it.
    parts.push("artist COLLATE NOCASE".to_string());
    parts.push("album COLLATE NOCASE".to_string());
    parts.push("title COLLATE NOCASE".to_string());
    format!(" ORDER BY {}", parts.join(", "))
}

/// What a rebuild found and wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RebuildReport {
    /// Rows written: one per readable record.
    pub tracks: usize,
    /// Genre links written, counting one per genre a track carries.
    pub genres: usize,
    /// Records that could not be read: a broken `.djmeta` costs its own row, not the rebuild.
    pub skipped: usize,
}

/// How many records one transaction holds: a batch keeps the write fast without holding a lock over
/// a whole collection.
const REBUILD_BATCH: usize = 500;

/// The index row for a record: what the browser sorts by and a search looks in.
///
/// The row is built from the record, not from the file: a name the DJ corrected is the name the list
/// shows. `genre` is the split names joined back together — the links, not this column, decide what
/// the track belongs to.
pub fn row_of(meta: &TrackMeta, path: &Path) -> TrackRow {
    let tags = meta.tags.clone().unwrap_or_default();
    TrackRow {
        fingerprint: meta.fingerprint.key(),
        path: path.to_string_lossy().into_owned(),
        artist: tags.artist,
        title: tags.title,
        album: tags.album,
        genre: tags.genres.join(", "),
        year: None,
        bpm: meta.beatgrid.as_ref().map(|grid| grid.bpm),
        musical_key: meta.key.clone(),
        rating: meta.rating,
        duration_frames: meta.fingerprint.duration_frames,
        sample_rate: meta.fingerprint.sample_rate,
        gain: meta.gain,
        play_count: 0,
        last_played_ms: None,
        analysis_lock: meta.analysis_lock,
        // Derived, not stored again: the symbol is a reading of the grid, and a second copy of it would be a second
        // thing to keep true.
        bpm_trend: meta
            .beatgrid
            .as_ref()
            .map(crate::meta::BeatGrid::bpm_trend)
            .unwrap_or_default()
            .to_owned(),
        // The same rule the side tables apply, read off the record.
        analysis_level: analysis_level::of_record(meta).to_owned(),
    }
}

/// One record and its genres, or nothing when the record cannot be read.
fn read_record(record: &Path) -> Option<(TrackRow, Vec<GenreName>)> {
    let mut meta = sidecar::read(record).ok()?;
    // The track sits next to the record's directory: `.djmeta/<name>.json` describes `<dir>/<name>`.
    let name = record.file_stem()?;
    let dir = record.parent()?.parent()?;
    let track = dir.join(name);
    if meta.tags.is_none() {
        // A record written before tags were kept carries none, and the list would show file names and no
        // genres for the life of the collection — a rescan skips a record that exists. The file still has
        // them, so they are read here, once, on the way into the index.
        if let Ok(tags) = crate::tags::read(&track)
            && (!tags.is_empty() || !tags.genre.trim().is_empty())
        {
            meta.tags = Some(crate::meta::FileTags {
                artist: tags.artist,
                album: tags.album,
                title: tags.title,
                genres: genres::split(&tags.genre)
                    .into_iter()
                    .map(|genre| genre.name)
                    .collect(),
                genre_raw: crate::meta::FileTags::genre_raw_from(&tags.genre),
            });
        }
    }
    let genres: Vec<GenreName> = meta
        .tags
        .as_ref()
        .map(|tags| {
            tags.genres
                .iter()
                .filter_map(|name| genres::normalise(name))
                .collect()
        })
        .unwrap_or_default();
    Some((row_of(&meta, &track), genres))
}

/// Every audio file under these roots, without opening one.
///
/// The rescan needs the files themselves, not the records: a track that arrived without a `.djmeta`
/// is exactly the one it has to measure.
pub fn audio_files_under(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in roots {
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    let name = path.file_name().and_then(|name| name.to_str());
                    if name != Some(sidecar::DIRECTORY)
                        && name != Some(crate::import::DUPLICATES_DIR)
                    {
                        stack.push(path);
                    }
                    continue;
                }
                let audio = path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .and_then(dj_codec::MediaFormat::from_extension)
                    .is_some();
                if audio {
                    found.push(path);
                }
            }
        }
    }
    found.sort();
    found
}

/// Every `.djmeta` record under these roots, as file paths.
///
/// A rebuild needs the files themselves, and so does the reprocessing tool: both walk the same way, and a
/// second walker would eventually disagree with the first about what a record is.
pub fn records_under(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in roots {
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let name = path.file_name().and_then(|name| name.to_str());
                if name == Some(sidecar::DIRECTORY) {
                    let Ok(records) = std::fs::read_dir(&path) else {
                        continue;
                    };
                    for record in records.flatten() {
                        let record = record.path();
                        if record
                            .extension()
                            .is_some_and(|extension| extension == "json")
                        {
                            found.push(record);
                        }
                    }
                } else if name != Some(crate::import::DUPLICATES_DIR) {
                    stack.push(path);
                }
            }
        }
    }
    found.sort();
    found
}

// An update, not a replacement. `INSERT OR REPLACE` deletes the row it conflicts with, and the genres of that row
// hang off it with `ON DELETE CASCADE`: a metadata refresh that carried no genres therefore wiped the genres of a
// track that had them, and the collection answered "0 genres" over rows that carry one (owner's machine, Windows,
// 2026-11-19). A row that is written again keeps its children.
const INSERT: &str = "INSERT INTO tracks
     (fingerprint, path, artist, title, album, genre, year, bpm, musical_key, rating,
      duration_frames, sample_rate, gain, play_count, last_played_ms, analysis_lock, bpm_trend)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
     ON CONFLICT(fingerprint) DO UPDATE SET
        path = excluded.path, artist = excluded.artist, title = excluded.title,
        album = excluded.album, genre = excluded.genre, year = excluded.year, bpm = excluded.bpm,
        musical_key = excluded.musical_key, rating = excluded.rating,
        duration_frames = excluded.duration_frames, sample_rate = excluded.sample_rate,
        gain = excluded.gain, play_count = excluded.play_count,
        last_played_ms = excluded.last_played_ms, analysis_lock = excluded.analysis_lock,
        bpm_trend = excluded.bpm_trend";

fn bind(statement: &mut rusqlite::Statement<'_>, row: &TrackRow) -> Result<(), IndexError> {
    statement.execute(params![
        row.fingerprint,
        row.path,
        row.artist,
        row.title,
        row.album,
        row.genre,
        row.year,
        row.bpm,
        row.musical_key,
        row.rating,
        row.duration_frames.map(|frames| frames as i64),
        row.sample_rate.map(i64::from),
        row.gain,
        row.play_count as i64,
        row.last_played_ms.map(|ms| ms as i64),
        row.analysis_lock,
        row.bpm_trend,
    ])?;
    Ok(())
}

/// `f32` values as a little-endian blob.
fn floats_to_blob(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// The blob back as `f32` values.
fn blob_to_floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

/// A linear gain as dBFS-style decibels.
fn db_of_gain(gain: f64) -> f32 {
    if gain.is_finite() && gain > 0.0 {
        (20.0 * gain.log10()) as f32
    } else {
        0.0
    }
}

fn flow_u8(value: i64) -> u8 {
    u8::try_from(value).unwrap_or(0)
}

/// Three normalised band shares; a short blob pads with zero.
fn three_of(bytes: &[u8]) -> [f32; 3] {
    let values = blob_to_floats(bytes);
    let mut out = [0.0; 3];
    for (slot, value) in out.iter_mut().zip(values) {
        *slot = value;
    }
    out
}

/// Six stem shares; a short blob pads with zero.
fn six_of(bytes: &[u8]) -> [f32; 6] {
    let values = blob_to_floats(bytes);
    let mut out = [0.0; 6];
    for (slot, value) in out.iter_mut().zip(values) {
        *slot = value;
    }
    out
}

/// Four mood scores; a short or missing blob reads as zeros.
fn four_of(bytes: &[u8]) -> [f32; 4] {
    let values = blob_to_floats(bytes);
    let mut scores = [0.0_f32; 4];
    for (slot, value) in scores.iter_mut().zip(values) {
        *slot = value;
    }
    scores
}

/// Six stem shares; a short or missing blob reads as zeros.
fn shares_of(bytes: &[u8]) -> [f32; 6] {
    let values = blob_to_floats(bytes);
    let mut shares = [0.0_f32; 6];
    for (slot, value) in shares.iter_mut().zip(values) {
        *slot = value;
    }
    shares
}

/// The three band shares; a short or missing blob reads as zeros.
fn balance_of(bytes: &[u8]) -> [f32; 3] {
    let values = blob_to_floats(bytes);
    let mut balance = [0.0_f32; 3];
    for (slot, value) in balance.iter_mut().zip(values) {
        *slot = value;
    }
    balance
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn an_old_detailed_table_gains_its_new_columns() {
        let dir = scratch("detailed-old");
        let path = dir.join("library.db");
        let connection = Connection::open(&path).expect("open");
        connection.execute_batch(SCHEMA).expect("schema");
        // The shape the first Detailed build left behind: the table exists, the three later
        // columns do not.
        connection
            .execute_batch(
                "ALTER TABLE track_detailed DROP COLUMN lra;
                 ALTER TABLE track_detailed DROP COLUMN crest_factor;
                 ALTER TABLE track_detailed DROP COLUMN stem_balance;
                 ALTER TABLE track_detailed DROP COLUMN mood_clap2_label;
                 ALTER TABLE track_detailed DROP COLUMN mood_clap2_scores;
                 ALTER TABLE track_detailed DROP COLUMN mood_clap2_margin;
                 ALTER TABLE track_detailed DROP COLUMN mood_proxy_label;
                 ALTER TABLE track_detailed DROP COLUMN mood_agreement;
                 ALTER TABLE track_detailed DROP COLUMN mood_model;
                 ALTER TABLE track_detailed DROP COLUMN drum_onset_density;
                 ALTER TABLE track_detailed DROP COLUMN intro_end_ms;
                 ALTER TABLE track_detailed DROP COLUMN outro_start_ms;
                 ALTER TABLE track_detailed DROP COLUMN lead_score;
                 ALTER TABLE track_detailed DROP COLUMN backing_score;
                 ALTER TABLE track_detailed DROP COLUMN lead_activity;
                 ALTER TABLE track_detailed DROP COLUMN backing_activity;",
            )
            .expect("drop the new columns");
        drop(connection);

        let mut index = Index::open(&path).expect("reopen");
        index
            .connection
            .execute(
                "INSERT INTO tracks (fingerprint, path) VALUES ('d', '/music/d.flac')",
                [],
            )
            .expect("track");
        let notes = DetailedFeatures {
            version: 1,
            loudness_db: -12.0,
            lra: 6.0,
            crest_factor: 12.0,
            energy: 0.8,
            band_balance: [0.3, 0.3, 0.4],
            onset_density: 4.0,
            bass_punch: 0.5,
            danceability: 0.6,
            arousal: 0.8,
            valence_proxy: 0.2,
            energy_curve: vec![0.1, 0.2],
            timbre_vec: vec![0.3, 0.4],
            stem_balance: Some([0.1, 0.2, 0.0, 0.5, 0.1, 0.1]),
            drum_onset_density: Some(4.0),
            intro_end_ms: Some(1_500),
            outro_start_ms: Some(3_000),
            lead_score: Some(0.6),
            backing_score: Some(0.4),
            lead_activity: Some(vec![0.6; 64]),
            backing_activity: Some(vec![0.4; 64]),
            harmonic_ratio: Some(0.7),
            vocal_score: Some(0.1),
            vocal_activity: Some(vec![0.0, 0.2]),
            valence: Some(0.4),
            mood_tags: Some(vec!["dark".to_string()]),
            mood_clap2_label: Some("calm".to_string()),
            mood_clap2_scores: Some([0.4, 0.3, 0.2, 0.1]),
            mood_clap2_margin: Some(0.1),
            mood_proxy_label: Some("calm".to_string()),
            mood_agreement: Some(true),
            mood_model: Some("clap2-large-audioxl-s1B".to_string()),
            clean_intro: Some(true),
            clean_outro: Some(false),
            model: Some("deep-1".to_string()),
        };
        index.set_detailed("d", &notes).expect("write");
        assert_eq!(index.detailed("d").expect("query"), Some(notes));
    }

    #[test]
    fn a_detailed_page_filters_on_measurements() {
        let dir = scratch("detailed-page");
        let mut index = Index::open(&dir.join("library.db")).expect("open");
        for (fingerprint, path, bpm) in [
            ("a", "/music/a.flac", 128.0),
            ("b", "/music/b.flac", 90.0),
            ("c", "/music/c.flac", 140.0),
        ] {
            index
                .connection
                .execute(
                    "INSERT INTO tracks (fingerprint, path, bpm) VALUES (?1, ?2, ?3)",
                    params![fingerprint, path, bpm],
                )
                .expect("track");
        }
        let mut loud = DetailedFeatures {
            version: 1,
            energy: 0.9,
            arousal: 0.8,
            valence_proxy: 0.8,
            vocal_score: Some(0.1),
            harmonic_ratio: Some(0.6),
            clean_intro: Some(true),
            mood_clap2_label: Some("euphoric".to_string()),
            mood_clap2_margin: Some(0.2),
            mood_proxy_label: Some("euphoric".to_string()),
            mood_agreement: Some(true),
            ..DetailedFeatures::default()
        };
        let mut quiet = DetailedFeatures {
            version: 1,
            energy: 0.2,
            arousal: 0.2,
            valence_proxy: 0.3,
            vocal_score: Some(0.8),
            harmonic_ratio: Some(0.9),
            clean_intro: Some(false),
            mood_clap2_label: Some("calm".to_string()),
            mood_clap2_margin: Some(0.01),
            mood_proxy_label: Some("aggressive".to_string()),
            mood_agreement: Some(false),
            ..DetailedFeatures::default()
        };
        let mut middle = DetailedFeatures {
            version: 1,
            energy: 0.5,
            arousal: 0.9,
            valence_proxy: 0.1,
            vocal_score: Some(0.2),
            harmonic_ratio: Some(0.2),
            clean_intro: Some(true),
            mood_clap2_label: Some("aggressive".to_string()),
            mood_clap2_margin: Some(0.1),
            mood_proxy_label: Some("aggressive".to_string()),
            mood_agreement: Some(true),
            ..DetailedFeatures::default()
        };
        loud.mood_clap2_scores = Some([0.4, 0.1, 0.1, 0.4]);
        quiet.mood_clap2_scores = Some([0.4, 0.3, 0.2, 0.1]);
        middle.mood_clap2_scores = Some([0.1, 0.1, 0.5, 0.2]);
        index.set_detailed("a", &loud).expect("loud");
        index.set_detailed("b", &quiet).expect("quiet");
        index.set_detailed("c", &middle).expect("middle");

        let page = index
            .detailed_page(&DetailedQuery {
                order: DetailedOrder::Energy,
                ascending: false,
                ..DetailedQuery::default()
            })
            .expect("all");
        assert_eq!(page.total, 3);
        assert_eq!(
            page.rows
                .iter()
                .map(|row| row.fingerprint.as_str())
                .collect::<Vec<_>>(),
            ["a", "c", "b"]
        );

        let euphoric = index
            .detailed_page(&DetailedQuery {
                mood: Some("euphoric".to_string()),
                ..DetailedQuery::default()
            })
            .expect("mood");
        assert_eq!(euphoric.total, 1);
        assert_eq!(euphoric.rows[0].fingerprint, "a");

        let uncertain = index
            .detailed_page(&DetailedQuery {
                agreement: Some(false),
                ..DetailedQuery::default()
            })
            .expect("uncertain");
        assert_eq!(uncertain.total, 1);
        assert_eq!(uncertain.rows[0].fingerprint, "b");

        let fast = index
            .detailed_page(&DetailedQuery {
                bpm_min: Some(120.0),
                ..DetailedQuery::default()
            })
            .expect("fast");
        assert_eq!(fast.total, 2);

        let vocal = index
            .detailed_page(&DetailedQuery {
                vocal_min: Some(0.5),
                ..DetailedQuery::default()
            })
            .expect("vocal");
        assert_eq!(vocal.total, 1);
        assert_eq!(vocal.rows[0].fingerprint, "b");

        let agreed = index
            .detailed_page(&DetailedQuery {
                mood_status: Some(crate::meta::MoodStatus::Agreed),
                ..DetailedQuery::default()
            })
            .expect("agreed");
        assert_eq!(agreed.total, 2);
        assert_eq!(
            agreed.rows[0].mood_status(),
            crate::meta::MoodStatus::Agreed
        );
    }

    #[test]
    fn the_detailed_page_carries_the_wider_contract() {
        let dir = scratch("detailed-contract");
        let mut index = Index::open(&dir.join("library.db")).expect("open");
        for (fingerprint, rating, year, plays, duration, start, stop, gain, bpm) in [
            (
                "a",
                5_i64,
                2020_i64,
                10_i64,
                441_000_i64,
                44_100_i64,
                396_900_i64,
                0.5_f64,
                128.0_f64,
            ),
            (
                "b",
                1_i64,
                2010_i64,
                1_i64,
                441_000_i64,
                0_i64,
                441_000_i64,
                1.0_f64,
                90.0_f64,
            ),
        ] {
            index
                .connection
                .execute(
                    "INSERT INTO tracks (fingerprint, path, rating, year, play_count, \
                     duration_frames, sample_rate, start_frame, stop_frame, gain, bpm, bpm_trend) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 44100, ?7, ?8, ?9, ?10, '')",
                    params![
                        fingerprint,
                        format!("/music/{fingerprint}.flac"),
                        rating,
                        year,
                        plays,
                        duration,
                        start,
                        stop,
                        gain,
                        bpm
                    ],
                )
                .expect("track");
            index
                .set_analysis(
                    fingerprint,
                    &TrackAnalysis {
                        key_confidence: Some(0.8),
                        key_model: "test".to_string(),
                        tempo_confidence: Some(0.9),
                        tempo_model: "test".to_string(),
                        analysis_version: 1,
                    },
                )
                .expect("analysis");
            index
                .set_detailed(
                    fingerprint,
                    &DetailedFeatures {
                        version: 1,
                        energy: 0.5,
                        lra: 7.0,
                        onset_density: 4.0,
                        bass_punch: 0.5,
                        danceability: 0.6,
                        band_balance: [0.3, 0.4, 0.3],
                        timbre_vec: vec![0.1; 32],
                        stem_balance: Some([0.1; 6]),
                        energy_curve: vec![0.5; 32],
                        vocal_activity: Some(vec![0.2; 64]),
                        backing_score: Some(0.6),
                        mood_clap2_label: Some("calm".to_string()),
                        mood_clap2_scores: Some([0.4, 0.3, 0.2, 0.1]),
                        mood_clap2_margin: Some(0.2),
                        mood_proxy_label: Some("calm".to_string()),
                        mood_agreement: Some(true),
                        ..DetailedFeatures::default()
                    },
                )
                .expect("detailed");
        }
        index
            .connection
            .execute(
                "INSERT INTO genres (name, key) VALUES ('House', 'house')",
                [],
            )
            .expect("genre");
        let genre = index.connection.last_insert_rowid();
        index
            .connection
            .execute(
                "INSERT INTO track_genres (fingerprint, genre_id) VALUES ('a', ?1)",
                [genre],
            )
            .expect("track genre");
        let page = index
            .detailed_page(&DetailedQuery {
                rating_min: Some(4),
                duration_min: Some(7.0),
                tempo_confidence_min: Some(0.8),
                key_confidence_min: Some(0.7),
                backing_min: Some(0.5),
                lra_min: Some(6.0),
                onset_min: Some(3.0),
                bass_min: Some(0.4),
                danceability_min: Some(0.5),
                genres: vec!["House".to_string()],
                ..DetailedQuery::default()
            })
            .expect("filtered");
        assert_eq!(page.total, 1);
        let row = &page.rows[0];
        assert_eq!(row.fingerprint, "a");
        assert_eq!(row.genres, "House");
        assert_eq!(row.rating, 5);
        assert_eq!(row.year, Some(2020));
        assert_eq!(row.play_count, 10);
        assert_eq!(row.useful_seconds(), Some(8.0));
        assert!((row.auto_gain_db - -6.0206).abs() < 0.01);
        assert_eq!(row.timbre_vec.as_ref().map(Vec::len), Some(32));
        assert_eq!(row.energy_curve.as_ref().map(Vec::len), Some(32));
        assert_eq!(row.vocal_activity.as_ref().map(Vec::len), Some(64));
        assert_eq!(row.band_balance, Some([0.3, 0.4, 0.3]));
        assert_eq!(row.stem_balance, Some([0.1; 6]));
    }

    #[test]
    fn a_detailed_note_is_stored_beside_the_track() {
        let dir = scratch("detailed");
        let mut index = Index::open(&dir.join("library.db")).expect("open");
        index
            .connection
            .execute(
                "INSERT INTO tracks (fingerprint, path) VALUES ('d', '/music/d.flac')",
                [],
            )
            .expect("track");
        let notes = DetailedFeatures {
            version: 1,
            loudness_db: -12.0,
            lra: 6.0,
            crest_factor: 12.0,
            energy: 0.8,
            band_balance: [0.3, 0.3, 0.4],
            onset_density: 4.0,
            bass_punch: 0.5,
            danceability: 0.6,
            arousal: 0.8,
            valence_proxy: 0.2,
            energy_curve: vec![0.1, 0.2],
            timbre_vec: vec![0.3, 0.4],
            stem_balance: Some([0.1, 0.2, 0.0, 0.5, 0.1, 0.1]),
            drum_onset_density: Some(4.0),
            intro_end_ms: Some(1_500),
            outro_start_ms: Some(3_000),
            lead_score: Some(0.6),
            backing_score: Some(0.4),
            lead_activity: Some(vec![0.6; 64]),
            backing_activity: Some(vec![0.4; 64]),
            harmonic_ratio: Some(0.7),
            vocal_score: Some(0.1),
            vocal_activity: Some(vec![0.0, 0.2]),
            valence: Some(0.4),
            mood_tags: Some(vec!["dark".to_string()]),
            mood_clap2_label: Some("calm".to_string()),
            mood_clap2_scores: Some([0.4, 0.3, 0.2, 0.1]),
            mood_clap2_margin: Some(0.1),
            mood_proxy_label: Some("calm".to_string()),
            mood_agreement: Some(true),
            mood_model: Some("clap2-large-audioxl-s1B".to_string()),
            clean_intro: Some(true),
            clean_outro: Some(false),
            model: Some("deep-1".to_string()),
        };
        index.set_detailed("d", &notes).expect("write");
        assert_eq!(index.detailed("d").expect("query"), Some(notes));
        assert_eq!(index.detailed("missing").expect("query"), None);
    }

    #[test]
    fn an_analysis_note_is_stored_beside_the_track() {
        let dir = scratch("analysis");
        let mut index = Index::open(&dir.join("library.db")).expect("open");
        index
            .connection
            .execute(
                "INSERT INTO tracks (fingerprint, path) VALUES ('f', '/music/a.flac')",
                [],
            )
            .expect("track");
        let notes = TrackAnalysis {
            key_confidence: Some(0.8),
            key_model: "openkeyscan3".to_string(),
            tempo_confidence: Some(0.9),
            tempo_model: "beat model full".to_string(),
            analysis_version: 1,
        };
        index.set_analysis("f", &notes).expect("write");
        assert_eq!(index.analysis("f").expect("query"), Some(notes));
        assert_eq!(index.analysis("missing").expect("query"), None);
    }

    #[test]
    fn a_path_is_spelled_the_way_the_platform_spells_it() {
        // A row written by an older shell: a Windows path with forward slashes, which no folder spelled with
        // backslashes can match.
        let written = "C:/Users/uncle/AppData/Roaming/hauler-dj/collection/B/A/track.flac";
        let spelled = platform_path(written);
        if cfg!(windows) {
            assert_eq!(
                spelled,
                "C:\\Users\\uncle\\AppData\\Roaming\\hauler-dj\\collection\\B\\A\\track.flac"
            );
            assert!(
                !spelled.contains('/'),
                "no forward slash is left on Windows"
            );
        } else {
            assert_eq!(spelled, written, "on Unix a backslash is part of a name");
        }
    }

    /// A database as the previous build left it: the `tracks` table, one row, version 1.
    fn version_one(path: &Path) {
        let connection = Connection::open(path).expect("open");
        connection
            .execute_batch(
                "CREATE TABLE tracks (
                    fingerprint TEXT PRIMARY KEY,
                    path TEXT NOT NULL,
                    artist TEXT NOT NULL DEFAULT '',
                    title TEXT NOT NULL DEFAULT '',
                    album TEXT NOT NULL DEFAULT '',
                    genre TEXT NOT NULL DEFAULT '',
                    year INTEGER,
                    bpm REAL,
                    musical_key TEXT,
                    rating INTEGER NOT NULL DEFAULT 0,
                    duration_frames INTEGER,
                    gain REAL NOT NULL DEFAULT 1.0,
                    play_count INTEGER NOT NULL DEFAULT 0,
                    last_played_ms INTEGER,
                    analysis_lock INTEGER NOT NULL DEFAULT 0
                );
                INSERT INTO tracks (fingerprint, path, artist, title)
                    VALUES ('abc', '/music/a.flac', 'Artist', 'Title');
                PRAGMA user_version = 1;",
            )
            .expect("version one schema");
    }

    fn table_exists(index: &Index, name: &str) -> bool {
        index
            .connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [name],
                |row| row.get::<_, i64>(0),
            )
            .expect("sqlite_master")
            == 1
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("dj-index-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    /// The schema moves forward on open, and nothing the DJ already had is lost: the database is a
    /// cache over the metadata files, but a cache that throws away a working row is a cache that
    /// forces a rescan of the whole collection.
    #[test]
    fn a_version_one_index_gains_genres_and_keeps_its_rows() {
        let dir = scratch("schema");
        let path = dir.join("library.db");
        version_one(&path);

        let index = Index::open(&path).expect("open");
        let version: i64 = index
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("user_version");
        assert_eq!(
            version, 7,
            "the schema must move to version 7: the row says which way a track's tempo moves"
        );
        assert!(
            index
                .columns()
                .expect("columns")
                .iter()
                .any(|name| name == "sample_rate"),
            "an older database gains the rate column"
        );
        assert!(table_exists(&index, "genres"), "genres table");
        assert!(table_exists(&index, "track_genres"), "track_genres table");
        assert_eq!(
            index.count().expect("count"),
            1,
            "the row from version one survives"
        );
        let row = index.by_fingerprint("abc").expect("read").expect("row");
        assert_eq!(row.artist, "Artist");
        assert_eq!(row.title, "Title");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Opening twice is what every start does: the second open must not undo the first.
    #[test]
    fn opening_an_index_twice_is_harmless() {
        let dir = scratch("twice");
        let path = dir.join("library.db");
        {
            let index = Index::open(&path).expect("first open");
            assert_eq!(index.count().expect("count"), 0);
        }
        let index = Index::open(&path).expect("second open");
        let version: i64 = index
            .connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("user_version");
        assert_eq!(version, 7);
        assert!(table_exists(&index, "track_genres"));
        assert!(table_exists(&index, "plays"));
        assert!(table_exists(&index, "playlists"));
        assert!(table_exists(&index, "playlist_tracks"));
        assert!(table_exists(&index, "playlist_folders"));
        std::fs::remove_dir_all(&dir).ok();
    }
}
