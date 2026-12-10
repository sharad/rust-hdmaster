use std::{fs, path::Path};

use rust_hdmaster::fuse::BackingStore;

#[test]
fn operations_survive_root_rename() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("root");

    fs::create_dir(&root).unwrap();
    fs::write(root.join("a.txt"), b"hello").unwrap();
    fs::create_dir(root.join("sub")).unwrap();

    let store = BackingStore::new(&root).unwrap();

    // The path is gone, but the descriptor still refers to the directory.
    fs::rename(&root, tmp.path().join("moved")).unwrap();

    assert_eq!(
        store.read_range(Path::new("/a.txt"), 0, 16).unwrap(),
        b"hello"
    );
    assert!(store.metadata(Path::new("/sub")).unwrap().is_dir());

    let names: Vec<String> = store
        .read_dir(Path::new("/"))
        .unwrap()
        .into_iter()
        .map(|(name, _)| name)
        .collect();

    assert_eq!(names, vec!["a.txt".to_string(), "sub".to_string()]);
}

#[test]
fn mutating_operations_are_relative_to_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("root");

    fs::create_dir(&root).unwrap();

    let store = BackingStore::new(&root).unwrap();

    store.create(Path::new("/f"), 0o644).unwrap();
    assert_eq!(store.write(Path::new("/f"), 0, b"abc").unwrap(), 3);
    assert_eq!(store.read_range(Path::new("/f"), 1, 2).unwrap(), b"bc");

    store.mkdir(Path::new("/d"), 0o755).unwrap();
    store.rename(Path::new("/f"), Path::new("/d/g")).unwrap();
    assert_eq!(store.read_range(Path::new("/d/g"), 0, 3).unwrap(), b"abc");

    store.remove_file(Path::new("/d/g")).unwrap();
    store.remove_dir(Path::new("/d")).unwrap();
    assert!(store.metadata(Path::new("/d")).is_err());
}

#[test]
fn paths_cannot_escape_root() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("root");

    fs::create_dir(&root).unwrap();

    let store = BackingStore::new(&root).unwrap();

    assert!(store.metadata(Path::new("/../root")).is_err());
    assert!(store.read_range(Path::new("/../root"), 0, 1).is_err());
}
