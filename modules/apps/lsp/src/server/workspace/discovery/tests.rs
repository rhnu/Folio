use super::*;

#[test]
fn nearest_manifest_scope_checks_directory_components_and_extensions() {
    let manifest = folio_project_resolve::manifest::parse(
        "folio.toml",
        r#"
[package]
name="Demo"
version="1.0.0"
[paths]
source="src"
[languages.papyrus]
dialect="skyrim"
extensions=["psc"]
[build]
target="skyrim-se"
profile="dev"
emit=["pex"]
"#,
    )
    .unwrap();
    let layout = Layout {
        manifest,
        source: PathBuf::from("mods/One/src"),
        dependencies: vec![],
    };
    assert!(layout.contains(Path::new("mods/One/src/sub/Script.PSC")));
    assert!(!layout.contains(Path::new("mods/One/src-old/Script.psc")));
    assert!(!layout.contains(Path::new("mods/One/src/Script.pex")));
    assert!(!layout.contains(Path::new("mods/Two/src/Script.psc")));
}

#[test]
fn scoped_overrides_beat_cached_discovery_only_in_their_folder() {
    let mut discovery = Discovery {
        folders: vec!["mods/One".into(), "mods".into()],
        ..Discovery::default()
    };
    discovery
        .overrides
        .insert("mods/One".into(), "custom/folio.toml".into());
    discovery
        .ancestors
        .insert("mods/Two/src".into(), Some("mods/Two/folio.toml".into()));
    discovery.ancestors.insert("mods/unowned".into(), None);
    assert_eq!(
        discovery.find(Path::new("mods/One/x.psc")),
        Some("custom/folio.toml".into())
    );
    assert_eq!(
        discovery.find(Path::new("mods/Two/src/x.psc")),
        Some("mods/Two/folio.toml".into())
    );
    assert_eq!(discovery.find(Path::new("mods/unowned/x.psc")), None);
}
