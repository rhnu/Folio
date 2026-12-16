use super::*;

#[test]
fn local_payload_keeps_source_and_documentation_and_rejects_truncation() {
    let bundle = decode(br#"{
        "format":"folio-declarations","schema":2,"profile":"papyrus-skyrim",
        "origin":{"source":"api"},
        "scripts":[{"name":"Demo","documentation":"Read me","source":{"path":"Demo.psc","line":1,"column":1}}]
    }"#).unwrap();
    let mut bytes = encode_cache_payload(&bundle).unwrap();
    assert_eq!(decode_cache_payload(&bytes).unwrap(), bundle);
    bytes.pop();
    assert!(decode_cache_payload(&bytes).is_err());
}

#[test]
fn selected_api_identity_tracks_only_visible_signatures() {
    let mut bundle = decode(
        br#"{
        "format": "folio-declarations", "schema": 2, "profile": "papyrus-skyrim",
        "origin": {"source":"fixture"},
        "scripts": [
            {"name": "Other", "members": [{"name": "Read", "kind": "function"}]},
            {"name": "Selected", "members": [{"name": "Read", "kind": "function"}]}
        ]
    }"#,
    )
    .unwrap();
    let visible = |script: &Script| script.name == "Selected";
    let selected = selected_semantic_digest(&bundle, visible);
    let whole = semantic_digest(&bundle);
    bundle.scripts[0].members[0].name = "Write".into();
    assert_ne!(semantic_digest(&bundle), whole);
    assert_eq!(selected_semantic_digest(&bundle, visible), selected);

    bundle.scripts.remove(0);
    assert_eq!(semantic_digest(&bundle), selected);
    bundle.scripts[0].members[0].name = "Write".into();
    assert_ne!(selected_semantic_digest(&bundle, visible), selected);
}
