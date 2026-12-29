use super::*;
use crate::arguments::Context;
use isds_acquisition::{Capabilities, Frame, Settings, Simulator, Source, SourceError};
#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;
use std::{
    fs,
    process::Command,
    time::{Duration, Instant},
};

#[test]
fn source_must_be_explicit_and_exclusive() {
    for line in [
        "mcp",
        "mcp --json",
        "mcp --device --simulate",
        "mcp --simulate --json",
        "mcp --input clip",
        "mcp --simulate --rate 1000000",
    ] {
        let args = line
            .split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>();
        let ctx = Context::inspect(&args);
        assert!(!ctx.json && ctx.parse(&args).is_err());
    }
}

struct Broken;
impl Source for Broken {
    fn capabilities(&self) -> Capabilities<'_> {
        Simulator::profile()
    }
    fn start(&mut self, _: Settings) -> Result<(), SourceError> {
        Ok(())
    }
    fn configure(&mut self, _: Settings) -> Result<(), SourceError> {
        unreachable!()
    }
    fn pull(&mut self) -> Result<Frame, SourceError> {
        Err(SourceError::Disconnected)
    }
    fn stop(&mut self) -> Result<(), SourceError> {
        Err(SourceError::Timeout)
    }
}

#[test]
fn host_reports_acquisition_and_cleanup_errors() {
    if std::env::var_os("ISDS_MCP_FAILURE_CHILD").is_none() {
        let home = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("m{:x}", getrandom::u32().unwrap()));
        #[cfg(unix)]
        fs::DirBuilder::new().mode(0o700).create(&home).unwrap();
        #[cfg(windows)]
        fs::create_dir(&home).unwrap();
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "mcp::tests::host_reports_acquisition_and_cleanup_errors",
                "--nocapture",
            ])
            .env("ISDS_MCP_FAILURE_CHILD", "1")
            .env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, &home)
            .current_dir(&home)
            .status()
            .unwrap();
        assert!(status.success());
        fs::remove_dir_all(home).unwrap();
        return;
    }
    assert_eq!(
        std::env::home_dir().unwrap(),
        std::env::current_dir().unwrap()
    );
    let settings = Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 1600,
    };
    let start =
        || isds_session::fixture::simulated(settings, &[1, 2], |_| Box::new(Broken)).unwrap();
    let (host, client) = start();
    drop(client);
    let ai = isds_session::attach_shared(isds_session::Source::Simulator, Role::Ai).unwrap();
    let result = run(host, ai, |client, owner| {
        assert!(owner);
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            let status = tools::call("status", &serde_json::json!({}), client, owner)?;
            if status["fault"] == "disconnected" {
                break;
            }
            assert!(Instant::now() < until);
        }
        Ok(())
    });
    let Err(error) = result else {
        panic!("lost worker failure")
    };
    println!("{error:?}");
    assert_eq!(error.code, "disconnected");
    assert_eq!(serde_json::json!(error)["cleanup"][0]["code"], "timeout");
    let (host, _) = start();
    assert!(host.unwrap().shutdown().is_ok());
}
