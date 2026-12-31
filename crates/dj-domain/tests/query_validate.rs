//! The collection query contract: key normalisation and the bounds that the engine refuses.
#![allow(clippy::expect_used)]

use dj_domain::{CollectionQuery, normalize_key};

#[test]
fn normalize_key_accepts_traktor_spelling_and_trims_and_lowercases() {
    assert_eq!(normalize_key("8d"), Some("8d".to_owned()));
    assert_eq!(normalize_key(" 8M "), Some("8m".to_owned()));
    assert_eq!(normalize_key("12d"), Some("12d".to_owned()));
    assert_eq!(normalize_key("1m"), Some("1m".to_owned()));
}

#[test]
fn normalize_key_refuses_everything_else() {
    assert_eq!(normalize_key(""), None);
    assert_eq!(normalize_key("8"), None);
    assert_eq!(normalize_key("13d"), None);
    assert_eq!(normalize_key("0d"), None);
    assert_eq!(normalize_key("8x"), None);
    assert_eq!(
        normalize_key("8a"),
        None,
        "Camelot spelling is not the stored one"
    );
    assert_eq!(normalize_key("12"), None);
}

#[test]
fn validate_refuses_an_inverted_non_finite_or_non_positive_bounds() {
    let query = CollectionQuery {
        bpm_min: Some(130.0),
        bpm_max: Some(120.0),
        ..CollectionQuery::default()
    };
    assert!(query.validate().is_err());
    let query = CollectionQuery {
        bpm_min: Some(f64::NAN),
        ..CollectionQuery::default()
    };
    assert!(query.validate().is_err());
    let query = CollectionQuery {
        bpm_max: Some(0.0),
        ..CollectionQuery::default()
    };
    assert!(query.validate().is_err());
}

#[test]
fn validate_accepts_open_bounds_and_valid_keys() {
    let query = CollectionQuery {
        bpm_min: Some(120.0),
        keys: vec!["8d".to_owned(), " 8M ".to_owned()],
        ..CollectionQuery::default()
    };
    assert!(query.validate().is_ok());
}

#[test]
fn validate_refuses_bad_keys() {
    let query = CollectionQuery {
        keys: vec!["8a".to_owned()],
        ..CollectionQuery::default()
    };
    assert!(query.validate().is_err());
}
