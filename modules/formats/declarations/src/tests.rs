use super::*;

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
