use super::*;

pub(super) fn before_append(frames: u64) -> Result<(), Failure> {
    if frames != 1 {
        return Ok(());
    }
    match std::env::var("ISDS_PTY_CASE").as_deref() {
        Ok("stall") if !std::path::Path::new("released").exists() => {
            std::fs::write("held", b"append").unwrap();
            let start = Instant::now();
            while !std::path::Path::new("released").exists() {
                assert!(
                    start.elapsed() < Duration::from_secs(8),
                    "writer barrier timed out"
                );
                thread::sleep(Duration::from_millis(2));
            }
            eprintln!("writer released");
        }
        Ok("append_fail") if !std::path::Path::new("retry").exists() => {
            return Err(Failure::new("recording_io", "injected append failure"));
        }
        _ => {}
    }
    Ok(())
}

#[test]
fn committed_cleanup_warning_retains_metadata_and_identifies_both_paths() {
    for committed in [false, true] {
        let mut library = Library::default();
        let saved = Saved {
            mixed_rate: false,
            capture: Capture {
                number: 1,
                path: "./capture.isds".into(),
                rate_hz: 1_000_000,
            },
            elapsed: Duration::from_secs(2),
            frames: 125,
        };
        let error = FileError::Cleanup {
            primary: (!committed).then(|| Box::new(FileError::Exists)),
            staging: "test.partial".into(),
            committed: committed.then(|| "capture.isds".into()),
            error: std::io::Error::other("unlink failed"),
        };
        let failure = library.publish(saved, Err(error)).unwrap_err();
        assert_eq!(library.saved.len(), usize::from(committed));
        assert!(
            failure.message.contains("test.partial") && failure.message.contains("unlink failed")
        );
        assert_eq!(
            failure
                .message
                .contains("already committed to \"capture.isds\""),
            committed
        );
        assert_eq!(
            failure.message.contains("choose a new recording path"),
            !committed
        );
    }
}
