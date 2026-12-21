use super::*;
use crate::Reader;
use isds_acquisition::{Settings, Simulator, Source};

fn directory() -> PathBuf {
    let path = std::env::temp_dir().join(format!("isds-{:x}", getrandom::u64().unwrap()));
    fs::create_dir(&path).unwrap();
    path
}

fn begin(path: &Path) -> Destination {
    let mut sim = Simulator::new(1);
    sim.start(Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 8,
    })
    .unwrap();
    let mut destination = Destination::begin(path).unwrap();
    destination.append(&sim.pull().unwrap()).unwrap();
    destination
}

#[test]
fn reject_directory_operands_and_reserved_staging_names_before_open() {
    let dir = directory();
    for name in [
        "plain/.",
        "slash/",
        "many//./",
        "parent/..",
        ".isds-0123456789abcdef.partial",
        ".ISDS-ABCDEF0123456789.PARTIAL",
    ] {
        assert!(
            matches!(
                Destination::begin(dir.join(name)),
                Err(FileError::InvalidPath(_))
            ),
            "{name}"
        );
        assert_eq!(dir.read_dir().unwrap().count(), 0);
    }
    for name in [
        "./-ok",
        "µ.isds",
        "ordinary.partial",
        ".isds-123.partial",
        ".isds-0123456789abcdeg.partial",
    ] {
        let path = dir.join(name);
        assert_eq!(begin(&path).finish().unwrap(), 1);
        assert_eq!(
            Reader::open(File::open(&path).unwrap())
                .unwrap()
                .validate()
                .unwrap(),
            1
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn existing_entries_and_competing_publish_are_preserved() {
    let dir = directory();
    let path = dir.join("record");
    assert!(matches!(Destination::begin(&dir), Err(FileError::Exists)));
    assert!(Destination::begin(dir.join("missing/file")).is_err());
    drop(begin(&path));
    begin(&path).abort().unwrap();
    assert_eq!(dir.read_dir().unwrap().count(), 0);
    let first = begin(&path);
    let second = begin(&path);
    fs::write(&path, b"sentinel").unwrap();
    assert!(matches!(first.finish(), Err(FileError::Exists)));
    assert!(matches!(second.finish(), Err(FileError::Exists)));
    assert!(matches!(Destination::begin(&path), Err(FileError::Exists)));
    #[cfg(unix)]
    for target in [&path, &dir.join("absent")] {
        let link = dir.join("link");
        std::os::unix::fs::symlink(target, &link).unwrap();
        assert!(matches!(Destination::begin(&link), Err(FileError::Exists)));
        assert_eq!(fs::read_link(&link).unwrap(), *target);
        fs::remove_file(link).unwrap();
    }
    assert_eq!(fs::read(path).unwrap(), b"sentinel");
    assert_eq!(dir.read_dir().unwrap().count(), 1);
    let retry = dir.join("retry");
    let winner = begin(&retry);
    let loser = begin(&retry);
    assert_eq!(winner.finish().unwrap(), 1);
    let bytes = fs::read(&retry).unwrap();
    assert!(matches!(loser.finish(), Err(FileError::Exists)));
    assert_eq!(fs::read(&retry).unwrap(), bytes);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn sync_and_cleanup_failures_distinguish_commit_point() {
    let dir = directory();
    let path = dir.join("record");
    let failure = || Err(io::Error::other("injected"));
    assert!(matches!(
        begin(&path).finalize(|_| failure(), |p| fs::remove_file(p)),
        Err(FileError::Write(Error::Io(_)))
    ));
    assert_eq!(dir.read_dir().unwrap().count(), 0);
    for success in [false, true] {
        let error = begin(&path)
            .finalize(
                |f| if success { f.sync_all() } else { failure() },
                |_| failure(),
            )
            .unwrap_err();
        let FileError::Cleanup {
            primary,
            staging,
            committed,
            ..
        } = error
        else {
            panic!()
        };
        assert_eq!(primary.is_none(), success);
        assert_eq!(committed, success.then(|| path.clone()));
        assert!(staging.exists());
        assert_eq!(path.exists(), success);
        fs::remove_file(staging).unwrap();
    }
    assert_eq!(
        Reader::open(File::open(path).unwrap())
            .unwrap()
            .validate()
            .unwrap(),
        1
    );
    fs::remove_dir_all(dir).unwrap();
}
