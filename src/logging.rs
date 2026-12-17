//! Debug builds log to the console. Release builds have no console (Windows)
//! or a detached one, so they log to a file in the data folder that keeps one
//! previous file.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

/// The log file is rotated once it passes this size.
const ROTATE_BYTES: u64 = 1024 * 1024;

struct RotatingLog {
    path: PathBuf,
    file: Option<File>,
    written: u64,
    limit: u64,
}

impl RotatingLog {
    fn open(path: PathBuf, limit: u64) -> std::io::Result<RotatingLog> {
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let written = file.metadata()?.len();
        Ok(RotatingLog {
            path,
            file: Some(file),
            written,
            limit,
        })
    }

    fn rotate(&mut self) {
        // Close first: Windows cannot rename a file that is still open.
        self.file = None;
        let _ = std::fs::rename(&self.path, self.path.with_extension("log.1"));
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .ok();
        self.written = 0;
    }
}

impl Write for RotatingLog {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.written >= self.limit {
            self.rotate();
        }
        match &mut self.file {
            Some(file) => {
                let written = file.write(buf)?;
                self.written += written as u64;
                Ok(written)
            }
            // Logging must never take the app down: drop the line instead.
            None => Ok(buf.len()),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.as_mut().map_or(Ok(()), File::flush)
    }
}

pub fn init(data_dir: &std::path::Path) {
    let mut builder =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"));
    if !cfg!(debug_assertions) {
        let path = crate::config::log_path(data_dir);
        match RotatingLog::open(path.clone(), ROTATE_BYTES) {
            Ok(log) => {
                builder.target(env_logger::Target::Pipe(Box::new(log)));
            }
            Err(e) => eprintln!("pixelforge: cannot open log file {}: {e}", path.display()),
        }
    }
    builder.init();
    // Release builds abort on panic: record why before the process dies.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("panic: {info}");
        default_hook(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn a_full_log_moves_aside_and_a_new_one_starts() {
        let folder = Folder::new("log");
        let path = folder.0.join("pixelforge.log");
        let mut log = RotatingLog::open(path.clone(), 10).unwrap();
        log.write_all(b"first line\n").unwrap();
        log.write_all(b"second\n").unwrap();
        log.flush().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second\n");
        assert_eq!(
            std::fs::read(path.with_extension("log.1")).unwrap(),
            b"first line\n"
        );
    }

    #[test]
    fn a_log_continues_after_a_restart() {
        let folder = Folder::new("log-again");
        let path = folder.0.join("pixelforge.log");
        for line in [b"one\n", b"two\n"] {
            RotatingLog::open(path.clone(), 100)
                .unwrap()
                .write_all(line)
                .unwrap();
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"one\ntwo\n");
    }
}
