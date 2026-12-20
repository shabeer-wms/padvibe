use padvibe_lib::storage::library::Library;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

fn setup() -> (tempfile::TempDir, Library, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let lib_dir = root.path().join("pads_audio");
    let originals = root.path().join("originals");
    fs::create_dir_all(&originals).unwrap();
    (root, Library::new(lib_dir), originals)
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn set(paths: &[&Path]) -> HashSet<PathBuf> {
    paths.iter().map(|p| p.to_path_buf()).collect()
}

#[test]
fn import_copies_and_renames_on_collision() {
    let (_root, lib, originals) = setup();
    let src = originals.join("clap.mp3");
    write(&src, b"one");

    let first = lib.import(&src).unwrap();
    assert_eq!(first.file_name().unwrap(), "clap.mp3");
    assert_eq!(fs::read(&first).unwrap(), b"one");
    assert!(src.exists(), "the original is kept");

    write(&src, b"two");
    let second = lib.import(&src).unwrap();
    assert_ne!(first, second);
    let name = second.file_name().unwrap().to_str().unwrap();
    let stamp = name.strip_prefix("clap_").and_then(|n| n.strip_suffix(".mp3")).unwrap();
    assert!(stamp.parse::<u128>().is_ok(), "epoch ms suffix, got {name}");
    assert_eq!(fs::read(&first).unwrap(), b"one");
    assert_eq!(fs::read(&second).unwrap(), b"two");
}

#[test]
fn import_handles_unicode_and_spaces_in_names() {
    let (_root, lib, originals) = setup();
    for name in ["കൈയടി 01.mp3", "مقدمة.wav"] {
        let src = originals.join(name);
        write(&src, name.as_bytes());
        let dst = lib.import(&src).unwrap();
        assert_eq!(dst.file_name().unwrap().to_str().unwrap(), name);
        assert_eq!(fs::read(&dst).unwrap(), name.as_bytes());
        assert!(lib.is_inside(&dst));
        assert_eq!(lib.relocate(&originals.join(name)), Some(dst));
    }
}

#[test]
fn import_missing_source_is_an_error() {
    let (_root, lib, originals) = setup();
    assert!(lib.import(&originals.join("nope.mp3")).is_err());
}

#[test]
fn is_inside_tells_library_from_outside() {
    let (_root, lib, originals) = setup();
    let src = originals.join("a.wav");
    write(&src, b"a");
    let inside = lib.import(&src).unwrap();
    assert!(lib.is_inside(&inside));
    assert!(!lib.is_inside(&src));
    // not yet existing (deleted) library file still counts as inside
    assert!(lib.is_inside(&inside.with_file_name("gone.wav")));
    // path tricks do not escape
    assert!(!lib.is_inside(&inside.join("../../originals/a.wav")));
}

#[test]
fn files_outside_library_never_deleted() {
    let (_root, lib, originals) = setup();
    let src = originals.join("keep.mp3");
    write(&src, b"x");
    fs::create_dir_all(&lib.dir).unwrap();

    assert!(!lib.remove_if_unreferenced(&src, &HashSet::new()).unwrap());
    assert!(src.exists());

    // prune only looks inside the library
    let in_lib = lib.import(&originals.join("keep.mp3")).unwrap();
    let removed = lib
        .prune(&set(&[&in_lib]), SystemTime::now() + Duration::from_secs(3600))
        .unwrap();
    assert_eq!(removed, 0);
    assert!(src.exists());
}

#[test]
fn remove_keeps_file_still_referenced() {
    let (_root, lib, originals) = setup();
    let src = originals.join("s.wav");
    write(&src, b"s");
    let copy = lib.import(&src).unwrap();

    assert!(!lib.remove_if_unreferenced(&copy, &set(&[&copy])).unwrap());
    assert!(copy.exists());

    assert!(lib.remove_if_unreferenced(&copy, &HashSet::new()).unwrap());
    assert!(!copy.exists());

    // already gone: nothing deleted, no error
    assert!(!lib.remove_if_unreferenced(&copy, &HashSet::new()).unwrap());
}

#[test]
fn prune_skips_when_nothing_references_the_library() {
    let (_root, lib, originals) = setup();
    let src = originals.join("a.wav");
    write(&src, b"a");
    let copy = lib.import(&src).unwrap();
    let far_future = SystemTime::now() + Duration::from_secs(86_400);

    assert_eq!(lib.prune(&HashSet::new(), far_future).unwrap(), 0);
    assert_eq!(lib.prune(&set(&[&src]), far_future).unwrap(), 0);
    assert!(copy.exists());
}

#[test]
fn prune_removes_only_unreferenced_older_than_10_minutes() {
    let (_root, lib, originals) = setup();
    let mut copies = vec![];
    for n in ["used.wav", "orphan.wav"] {
        let src = originals.join(n);
        write(&src, n.as_bytes());
        copies.push(lib.import(&src).unwrap());
    }
    let (used, orphan) = (&copies[0], &copies[1]);
    let now = SystemTime::now();

    // too fresh: kept
    assert_eq!(lib.prune(&set(&[used]), now + Duration::from_secs(9 * 60)).unwrap(), 0);
    assert!(orphan.exists());

    // old enough: only the orphan goes
    assert_eq!(lib.prune(&set(&[used]), now + Duration::from_secs(11 * 60)).unwrap(), 1);
    assert!(used.exists());
    assert!(!orphan.exists());
}

#[test]
fn relocate_finds_basename() {
    let (_root, lib, originals) = setup();
    let src = originals.join("snare.ogg");
    write(&src, b"s");
    let copy = lib.import(&src).unwrap();

    assert_eq!(lib.relocate(Path::new("/old/machine/snare.ogg")), Some(copy));
    assert_eq!(lib.relocate(Path::new("/old/machine/other.ogg")), None);
}

#[cfg(unix)]
#[test]
fn remove_deletes_the_normalized_path_not_the_symlink_target() {
    let (_root, lib, originals) = setup();
    // `<lib>/link -> originals/sub`, so the raw `<lib>/link/../x.wav` is `originals/x.wav` on disk
    // while its lexical form (the one checked) is `<lib>/x.wav`.
    let sub = originals.join("sub");
    fs::create_dir_all(&sub).unwrap();
    fs::create_dir_all(&lib.dir).unwrap();
    std::os::unix::fs::symlink(&sub, lib.dir.join("link")).unwrap();
    let inside = lib.dir.join("x.wav");
    let outside = originals.join("x.wav");
    write(&inside, b"lib");
    write(&outside, b"user");

    assert!(lib.remove_if_unreferenced(&lib.dir.join("link").join("..").join("x.wav"), &HashSet::new()).unwrap());
    assert!(!inside.exists(), "the library copy is the one deleted");
    assert_eq!(fs::read(&outside).unwrap(), b"user", "a file outside the library is never deleted");
}

#[test]
fn importing_the_same_file_again_reuses_the_library_copy() {
    let (_root, lib, originals) = setup();
    let src = originals.join("clap.mp3");
    write(&src, b"same bytes");
    let first = lib.import(&src).unwrap();
    assert_eq!(lib.import(&src).unwrap(), first);
    let other = originals.join("sub");
    fs::create_dir_all(&other).unwrap();
    write(&other.join("clap.mp3"), b"same bytes");
    assert_eq!(lib.import(&other.join("clap.mp3")).unwrap(), first, "another folder, same content");
}
