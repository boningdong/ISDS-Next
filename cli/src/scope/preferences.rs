//! Local appearance only. A slow save never holds the session or input lock.
use super::{
    style::{LevelMarker, Outlines, Tint, TitleShape, TriggerLine},
    view::View,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Appearance {
    pub nerd_icons: bool,
    pub title_shape: TitleShape,
    pub outlines: Outlines,
    pub tint: Tint,
    pub motion: bool,
    pub trigger_line: TriggerLine,
    pub level_marker: LevelMarker,
}
impl Default for Appearance {
    fn default() -> Self {
        Self {
            nerd_icons: true,
            motion: true,
            title_shape: TitleShape::default(),
            outlines: Outlines::default(),
            tint: Tint::default(),
            trigger_line: TriggerLine::default(),
            level_marker: LevelMarker::default(),
        }
    }
}

const LIMIT: u64 = 8192;
fn load(path: &Path) -> io::Result<Appearance> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let value: Appearance = serde_json::from_reader(fs::File::open(path)?.take(LIMIT))?;
    if !value.tint.valid() || !value.trigger_line.valid() || !value.outlines.valid() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(value)
}

fn save(path: &Path, value: &Appearance) -> io::Result<()> {
    if fs::symlink_metadata(path).is_ok_and(|m| !m.is_file()) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let temp = path.with_extension(format!(
        "{}.tmp",
        getrandom::u64().map_err(|_| io::Error::other("temporary filename"))?
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        serde_json::to_writer_pretty(&mut file, value)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

pub struct Store {
    path: Option<PathBuf>,
    submitted: Appearance,
    writer: Option<JoinHandle<io::Result<()>>>,
}
impl Store {
    pub fn open(view: &mut View) -> Self {
        let path = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .map(|p| p.join(".isds-appearance.json"));
        if let Some(path) = &path {
            match load(path) {
                Ok(value) => view.appearance = value,
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(_) => view.preference_error = Some("Appearance unreadable · using defaults"),
            }
        }
        Self {
            path,
            submitted: view.appearance.clone(),
            writer: None,
        }
    }

    // Coalesce edits while a write is pending. Only one rename can be in flight.
    pub fn update(&mut self, view: &mut View, finish: bool) {
        if !finish && self.writer.as_ref().is_some_and(|h| !h.is_finished()) {
            return;
        }
        if let Some(writer) = self.writer.take() {
            view.preference_error = if matches!(writer.join(), Ok(Ok(()))) {
                None
            } else {
                Some("Appearance not saved · check HOME")
            };
        }
        if self.submitted == view.appearance {
            return;
        }
        self.submitted = view.appearance.clone();
        let Some(path) = self.path.clone() else {
            view.preference_error = Some("Appearance not saved · no absolute HOME");
            return;
        };
        let value = self.submitted.clone();
        match thread::Builder::new()
            .name("appearance".into())
            .spawn(move || save(&path, &value))
        {
            Ok(handle) => self.writer = Some(handle),
            Err(_) => view.preference_error = Some("Appearance not saved · worker unavailable"),
        }
        if finish && self.writer.is_some() {
            self.update(view, true);
        }
    }
}
