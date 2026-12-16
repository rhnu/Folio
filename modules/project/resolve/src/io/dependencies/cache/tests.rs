use super::*;

fn options() -> GenerationOptions<'static> {
    GenerationOptions {
        source: "dependency/1",
        dialect: PapyrusDialect::Skyrim,
    }
}

#[test]
fn projects_share_active_declarations_and_release_unused_entries() {
    let mut first = LoadCache::default();
    let mut second = LoadCache {
        shared: first.shared.clone(),
        ..LoadCache::default()
    };
    let home = FolioHome {
        path: "synthetic".into(),
    };
    let load = |cache: &mut LoadCache, index, docs| {
        let data = format!(
            r#"{{
            "format":"folio-declarations","schema":2,"profile":"papyrus-skyrim",
            "origin":{{"source":"api"}},
            "scripts":[{{"name":"Demo","documentation":"{docs}"}}]
        }}"#
        );
        let input = Inputs::Carrier(Arc::from(data.as_bytes()));
        cache
            .project(
                index,
                &home,
                &input,
                options().dialect,
                Path::new("api.json"),
                &format!("dependency/{index}"),
            )
            .unwrap()
    };
    let one = load(&mut first, 0, "Original");
    let two = load(&mut second, 1, "Original");
    assert!(Arc::ptr_eq(&one.bundle, &two.bundle));
    let changed = load(&mut second, 1, "Updated");
    assert_eq!(
        changed.bundle.scripts[0].documentation.as_deref(),
        Some("Updated")
    );
    assert_eq!(
        one.bundle.scripts[0].documentation.as_deref(),
        Some("Original")
    );
    assert_eq!(changed.digest, one.digest);
    let weak = Arc::downgrade(&one.bundle);
    drop((one, two, first));
    assert!(weak.upgrade().is_none());
}

#[test]
fn source_directory_identity_covers_encoding_path_bytes_and_generation_origin() {
    let key = |path: &str, text: &str, encoding, generation| {
        Inputs::Psc(encoding, vec![(path.into(), Arc::from(text.as_bytes()))]).key(generation)
    };
    let utf8 = SourceEncoding::Utf8;
    let original = key("a.psc", "aa", utf8, options());
    assert_ne!(
        original,
        key("a.psc", "aa", SourceEncoding::Windows1252, options())
    );
    assert_ne!(original, key("b.psc", "aa", utf8, options()));
    assert_ne!(original, key("a.psc", "ab", utf8, options()));
    assert_ne!(
        original,
        key(
            "a.psc",
            "aa",
            utf8,
            GenerationOptions {
                source: "dependency/2",
                ..options()
            }
        )
    );
}
