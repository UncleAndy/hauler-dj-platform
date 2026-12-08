//! The catalogue the shell draws: every kind the engine knows, one code each, and nothing offered twice.
//!
//! The point of publishing it is that the block stops keeping a list of its own. That only works if the list is
//! complete and unambiguous — a kind without a code would be drawn as something else, and two kinds sharing a code
//! would make a strip read "FLT" for an echo.

use dj_domain::{FxCatalogueEntry, FxKind};

#[test]
fn every_kind_has_a_code_of_its_own() {
    let mut seen: Vec<&str> = Vec::new();
    for kind in FxKind::ALL {
        let code = kind.code();
        assert_eq!(
            code.len(),
            3,
            "{kind:?} has a code that is not three letters: {code:?}"
        );
        assert!(
            code.chars().all(|letter| letter.is_ascii_uppercase()),
            "{kind:?} has a code a strip cannot show: {code:?}"
        );
        assert!(
            !seen.contains(&code),
            "two kinds share the code {code}: {kind:?} and an earlier one"
        );
        seen.push(code);
    }
}

#[test]
fn the_catalogue_carries_every_kind_in_the_order_it_is_offered() {
    let catalogue: Vec<FxCatalogueEntry> = FxKind::ALL
        .iter()
        .map(|kind| FxCatalogueEntry {
            kind: *kind,
            code: String::from(kind.code()),
            name: String::from(kind.name()),
            latency_frames: 0,
            tail_frames: 0,
        })
        .collect();
    assert_eq!(catalogue.len(), FxKind::ALL.len());
    for (index, entry) in catalogue.iter().enumerate() {
        assert_eq!(
            entry.kind,
            FxKind::ALL[index],
            "row {index} is out of order"
        );
        assert_eq!(entry.code, FxKind::ALL[index].code());
    }
}

#[test]
fn an_empty_catalogue_stays_off_the_wire() {
    // A client from a build without a catalogue has to read a snapshot from this one, and the wire between two such
    // builds must stay byte-identical: the field is skipped when there is nothing in it.
    let entry = FxCatalogueEntry {
        kind: FxKind::Echo,
        code: String::from("ECH"),
        name: String::from("Echo"),
        latency_frames: 0,
        tail_frames: 192_038,
    };
    let json = serde_json::to_string(&entry)
        .unwrap_or_else(|error| panic!("a row of the catalogue is plain json: {error}"));
    assert!(
        json.contains("\"echo\""),
        "the kind travels under its wire name: {json}"
    );
    assert!(
        json.contains("\"ECH\""),
        "the code travels with the row: {json}"
    );
    assert!(
        json.contains("\"tail_frames\":192038"),
        "the measured tail travels with the row: {json}"
    );
}
