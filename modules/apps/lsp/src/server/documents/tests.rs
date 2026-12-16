use std::collections::BTreeSet;

use super::*;

#[test]
fn missing_parent_keeps_the_open_path_only_until_close() {
    let mut documents = SessionDocuments::default();
    let path = PathBuf::from("project/sub/Folder Name.psc");
    let uri = "file:///link/Folder%20Name.psc";
    let equivalent = "file:///link/%46older%20Name.psc";
    documents
        .open(uri, 1, Arc::from("first"), |_| Some(path.clone()))
        .unwrap();
    documents.files.retain_disk_paths(&BTreeSet::new());
    let queried = documents.opened.clone();
    assert_eq!(queried.resolve(equivalent), Some(path.clone()));
    assert_eq!(queried.uri(&path).as_deref(), Some(uri));
    let changed = documents
        .change(
            equivalent,
            2,
            &[(None, "edited".into())],
            PositionEncoding::Utf16,
        )
        .unwrap();
    assert_eq!(changed, path);
    assert_eq!(documents.files.text(&path), Some("edited"));
    assert_eq!(documents.files.version(&path), Some(2));
    documents.close(equivalent).unwrap();
    assert!(documents.files.overlays().next().is_none());
    assert_eq!(documents.opened.path(uri), None);
    assert_eq!(queried.path(uri), Some(&path));
    let redirected = PathBuf::from("elsewhere/File.psc");
    documents
        .open(uri, 1, Arc::from("new"), |_| Some(redirected.clone()))
        .unwrap();
    assert_eq!(documents.opened.path(uri), Some(&redirected));
}

#[test]
fn duplicate_open_and_alias_notifications_cannot_steal_an_overlay() {
    let mut documents = SessionDocuments::default();
    let path = PathBuf::from("project/Owner.psc");
    let uri = "file:///link/Owner.psc";
    let alias = "file:///alias/Owner.psc";
    documents
        .open(uri, 1, Arc::from("first"), |_| Some(path.clone()))
        .unwrap();
    assert!(
        documents
            .open(uri, 2, Arc::from("different"), |_| panic!(
                "must not re-resolve"
            ))
            .is_none()
    );
    assert!(
        documents
            .open(alias, 3, Arc::from("alias"), |_| Some(path.clone()))
            .is_none()
    );
    assert_eq!(
        documents.change(
            alias,
            4,
            &[(None, "overwrite".into())],
            PositionEncoding::Utf16
        ),
        Err(EditError::NotOpen)
    );
    assert_eq!(documents.close(alias), Err(EditError::NotOpen));
    assert_eq!(documents.files.text(&path), Some("first"));
    assert_eq!(documents.opened.path(uri), Some(&path));
}

#[test]
fn closing_a_redirected_link_leaves_the_other_open_file_alone() {
    let mut documents = SessionDocuments::default();
    let original = PathBuf::from("original/Demo.psc");
    let other = PathBuf::from("destination/Demo.psc");
    let uri = "file:///link/Demo.psc";
    let destination = "file:///destination/Demo.psc";
    documents
        .open(uri, 1, Arc::from("source"), |_| Some(original.clone()))
        .unwrap();
    documents
        .open(destination, 1, Arc::from("other"), |_| Some(other.clone()))
        .unwrap();
    documents.close(uri).unwrap();
    assert_eq!(documents.files.version(&original), None);
    assert_eq!(documents.files.version(&other), Some(1));
    assert_eq!(documents.opened.path(destination), Some(&other));
}
