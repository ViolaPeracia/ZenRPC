//! Size-rotating file writer for persistent diagnostics logging.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tracing_subscriber::fmt::MakeWriter;

/// Default maximum size (1 MiB) for the active log file before rotation.
pub const DEFAULT_LOG_MAX_BYTES: u64 = 1_048_576;
/// Default number of rotated backup log files to keep (`zenrpc.log.1`, `zenrpc.log.2`).
pub const DEFAULT_LOG_BACKUP_COUNT: usize = 2;

struct RotatingInner {
    base_path: PathBuf,
    file: Option<File>,
    current_len: u64,
    max_bytes: u64,
    backups: usize,
}

impl RotatingInner {
    fn open_append(path: &Path) -> io::Result<(File, u64)> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        Ok((file, len))
    }

    fn backup_path(&self, index: usize) -> PathBuf {
        let mut os = self.base_path.as_os_str().to_os_string();
        os.push(format!(".{index}"));
        PathBuf::from(os)
    }

    fn rotate(&mut self) -> io::Result<()> {
        if let Some(mut file) = self.file.take() {
            let _ = file.flush();
        }

        if self.backups == 0 {
            let file = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&self.base_path)?;
            self.file = Some(file);
            self.current_len = 0;
            return Ok(());
        }

        let oldest = self.backup_path(self.backups);
        if oldest.exists() {
            let _ = fs::remove_file(&oldest);
        }

        for idx in (1..self.backups).rev() {
            let src = self.backup_path(idx);
            if src.exists() {
                let dst = self.backup_path(idx + 1);
                let _ = fs::rename(&src, &dst);
            }
        }

        if self.base_path.exists() {
            let _ = fs::rename(&self.base_path, self.backup_path(1));
        }

        let (file, len) = Self::open_append(&self.base_path)?;
        self.file = Some(file);
        self.current_len = len;
        Ok(())
    }

    fn write_bytes(&mut self, buf: &[u8]) -> io::Result<usize> {
        let incoming = u64::try_from(buf.len()).unwrap_or(u64::MAX);
        if self.current_len > 0 && self.current_len.saturating_add(incoming) > self.max_bytes {
            // Degrade silently on rotation failure so logging never panics or blocks callers.
            let _ = self.rotate();
        }

        let Some(file) = self.file.as_mut() else {
            return Ok(buf.len());
        };
        match file.write(buf) {
            Ok(n) => {
                self.current_len = self
                    .current_len
                    .saturating_add(u64::try_from(n).unwrap_or(u64::MAX));
                Ok(n)
            }
            Err(_) => Ok(buf.len()),
        }
    }

    fn flush_inner(&mut self) -> io::Result<()> {
        if let Some(file) = self.file.as_mut() {
            let _ = file.flush();
        }
        Ok(())
    }
}

/// Thread-safe, size-rotating `std::io::Write` and `tracing_subscriber` `MakeWriter` sink.
#[derive(Clone)]
pub struct RotatingFileWriter {
    inner: Arc<Mutex<RotatingInner>>,
}

impl RotatingFileWriter {
    /// Opens or creates `<dir>/<file_name>` with size-based rotation.
    pub fn open(dir: &Path, file_name: &str, max_bytes: u64, backups: usize) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let base_path = dir.join(file_name);
        let (file, current_len) = RotatingInner::open_append(&base_path)?;
        Ok(Self {
            inner: Arc::new(Mutex::new(RotatingInner {
                base_path,
                file: Some(file),
                current_len,
                max_bytes: max_bytes.max(1),
                backups,
            })),
        })
    }
}

impl Write for RotatingFileWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let Ok(mut guard) = self.inner.lock() else {
            return Ok(buf.len());
        };
        guard.write_bytes(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        let Ok(mut guard) = self.inner.lock() else {
            return Ok(());
        };
        guard.flush_inner()
    }
}

impl<'a> MakeWriter<'a> for RotatingFileWriter {
    type Writer = RotatingFileWriter;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}
