//! The `.tmind` text a map is read from and written back as.
//!
//! The files under `saved/` are what a save writes for each input, recorded once: the derived
//! reader and writer this crate used before wrote exactly these bytes for the fixtures, and
//! `edges.tmind` adds what a derived one could not keep (the explicit `null`s).

use localmindmap_model::MindMap;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../io/tests/fixtures");
const SAVED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/saved");

/// Unknown fields before `nodes`, floats a lossy writer would change, the largest `u64`, an
/// explicit `null` in a known field, and a repeated unknown key.
const EDGES: &str = r#"{"zeta":1,"meta":{"f":0.1,"g":1.0,"h":-0.0,"e":1e300,"max":18446744073709551615,"over":12345678901234567890},"title":null,"zeta":2,"nodes":[{"id":"r","text":"Raiz – ação","parentId":null,"width":0.1,"zz":[1.0,-0.0,0.30000000000000004]},{"id":"c","text":"C","parentId":"r","fontSize":14}],"id":"m","updatedAt":null,"createdAt":1700000000000}"#;

fn saved(name: &str) -> String {
    std::fs::read_to_string(format!("{SAVED}/{name}")).expect("the recorded save")
}

fn round_trip(text: &str) -> String {
    let map: MindMap = serde_json::from_str(text).expect("the map reads");
    serde_json::to_string_pretty(&map).expect("the map writes")
}

#[test]
fn the_fixtures_save_byte_for_byte_as_recorded() {
    for name in ["raiz-duplicada.tmind", "real-app.tmind", "sepse.tmind"] {
        let text = std::fs::read_to_string(format!("{FIXTURES}/{name}")).expect("the fixture");
        assert_eq!(round_trip(&text), saved(name), "{name}");
    }
}

#[test]
fn the_edges_save_byte_for_byte_as_recorded() {
    let once = round_trip(EDGES);
    assert_eq!(once, saved("edges.tmind"));
    assert_eq!(round_trip(&once), once, "a second save changes the file");
}

#[test]
fn a_repeated_key_is_refused() {
    for key in ["id", "title", "createdAt", "updatedAt"] {
        let value = if key.ends_with("At") { "1" } else { "\"x\"" };
        for (first, second) in [(value, value), ("null", value), (value, "null")] {
            let text = format!(r#"{{"{key}":{first},"nodes":[],"{key}":{second}}}"#);
            let error = serde_json::from_str::<MindMap>(&text).expect_err(&text).to_string();
            assert!(error.contains(&format!("duplicate field `{key}`")), "{text}: {error}");
        }
    }
    let text = r#"{"nodes":[{"id":"r","text":"R","parentId":null}],"nodes":[]}"#;
    let error = serde_json::from_str::<MindMap>(text).expect_err("two `nodes`").to_string();
    assert!(error.contains("duplicate field `nodes`"), "{error}");
}

#[test]
fn an_error_says_where_it_is() {
    let cases = [
        ("{\n  \"nodes\": [\n    { \"id\": \"r\" }\n  ]\n}", "missing field `text` at line 3 column"),
        ("{\n  \"title\": 5,\n  \"nodes\": []\n}", "at line 2 column"),
        ("{\n  \"title\": \"t\"\n}", "missing field `nodes` at line 3 column"),
        ("[1]", "at line 1 column"),
    ];
    for (text, says) in cases {
        let error = serde_json::from_str::<MindMap>(text).expect_err(text).to_string();
        assert!(error.contains(says), "{text}: {error}");
    }
}
