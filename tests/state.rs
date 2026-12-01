use herdr_snapshot::snapshot::{Snapshot, parse_lists};
use herdr_snapshot::state::Store;

fn snapshot() -> Snapshot {
    parse_lists(
        "default",
        include_bytes!("fixtures/workspace-list.json"),
        include_bytes!("fixtures/tab-list.json"),
        include_bytes!("fixtures/pane-list.json"),
    )
    .unwrap()
}

#[test]
fn persists_complete_snapshot_and_excludes_concurrent_writers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/default.json");
    let original = snapshot();
    let store = Store::open(&path, "default").unwrap();
    assert!(store.previous().is_none());
    store.save(&original).unwrap();
    assert!(Store::open(&path, "default").is_err());
    drop(store);
    let store = Store::open(&path, "default").unwrap();
    assert_eq!(store.previous(), Some(&original));
    drop(store);
    assert!(Store::open(&path, "other").is_err());
    assert_eq!(
        serde_json::from_slice::<Snapshot>(&std::fs::read(&path).unwrap()).unwrap(),
        original
    );
}

#[test]
fn corrupt_or_unsupported_state_is_preserved_instead_of_reset() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("default.json");
    for input in ["PRIVATE_CONTENT", "{}", "{\"schema_version\":2}"] {
        std::fs::write(&path, input).unwrap();
        let error = Store::open(&path, "default").unwrap_err();
        assert!(!error.contains("PRIVATE_CONTENT"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), input);
    }
    let mut value = serde_json::to_value(snapshot()).unwrap();
    value["entities"][0]["text"] = serde_json::json!("PRIVATE_CONTENT");
    std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
    assert!(Store::open(&path, "default").is_err());
}

#[test]
fn readers_observe_complete_json_during_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("default.json");
    let store = Store::open(&path, "default").unwrap();
    let original = snapshot();
    store.save(&original).unwrap();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for _ in 0..100 {
                let bytes = std::fs::read(&path).unwrap();
                serde_json::from_slice::<Snapshot>(&bytes)
                    .unwrap()
                    .validate()
                    .unwrap();
            }
        });
        let mut next = original;
        for i in 0..40 {
            next.reachable = i % 2 == 0;
            store.save(&next).unwrap();
        }
    });
}

#[cfg(unix)]
#[test]
fn private_permissions_and_symlink_refusal() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("private/default.json");
    let store = Store::open(&path, "default").unwrap();
    store.save(&snapshot()).unwrap();
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    drop(store);
    let link = dir.path().join("link.json");
    symlink(&path, &link).unwrap();
    assert!(Store::open(&link, "default").is_err());
}

#[test]
fn invalid_updates_leave_the_previous_snapshot_intact() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("default.json");
    let store = Store::open(&path, "default").unwrap();
    let original = snapshot();
    store.save(&original).unwrap();
    let before = std::fs::read(&path).unwrap();
    let mut invalid = original.clone();
    invalid.schema_version = 2;
    assert!(store.save(&invalid).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    invalid = original;
    invalid.session = "other".into();
    assert!(store.save(&invalid).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}
