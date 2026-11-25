//! A device's driver pipeline cache kept in a file across runs
//! ([`GPUDevice::install_driver_pipeline_cache`]): a run starts with the machine code of the
//! pipelines the runs before it compiled, and the driver skips compiling those again. Useful
//! where the drivers keep no such cache of their own (Android's Vulkan drivers); only Vulkan has
//! the cache (wgpu), elsewhere nothing is installed and no file is made. Whether to keep it, and
//! where, is the caller's.
//!
//! - **File**: `<dir>/<key>.bin`, the key naming the GPU and its driver
//!   ([`GPUDevice::driver_pipeline_cache_key`]). It holds a magic, the data's length and its
//!   xxh3, then the data: wgpu checks the data's header and length, not its content. Written
//!   whole, into a temp file renamed over the old one.
//! - **Growth**: the cache only grows (the driver drops no entry), so a file over
//!   [`MAX_FILE_BYTES`] is dropped at the load: the run starts empty and its file then holds only
//!   the pipelines it compiled.
//! - **Crash**: `<key>.loading` exists from the install until
//!   [`PipelineDiskCache::startup_finished`] (the startup's pipelines, e.g. a preflight). Found at
//!   the load, the run before crashed there, maybe on the cache's data: the file is dropped.
//! - **Saved**: at [`PipelineDiskCache::startup_finished`] (on a thread of its own) and at each
//!   [`PipelineDiskCache::save`] (e.g. when the app goes to the background, as it may be killed
//!   there); each time only when the data changed since the last write.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use rendiation_webgpu::{GPU, GPUDevice};
use twox_hash::XxHash3_64;

/// A cache file over this is dropped at the load.
pub const MAX_FILE_BYTES: u64 = 32 << 20;

/// A device's driver pipeline cache and its file.
#[derive(Clone)]
pub struct PipelineDiskCache {
  device: GPUDevice,
  file: PathBuf,
  /// Exists from the install until the startup finished.
  marker: PathBuf,
  /// The length of the data last written or loaded; the lock also keeps two writes apart.
  written: Arc<Mutex<usize>>,
}

impl PipelineDiskCache {
  /// `gpu`'s driver pipeline cache installed from its file in `dir`; call it before any
  /// pipeline is created (the ones before are not in the cache). `None`: the backend has no
  /// driver pipeline cache, the device lacks the feature, or `dir` can not be written.
  pub fn install(gpu: &GPU, dir: &Path) -> Option<Self> {
    let key = gpu.device.driver_pipeline_cache_key()?;
    let file = dir.join(format!("{key}.bin"));
    let marker = dir.join(format!("{key}.loading"));

    let data = load(&file, &marker);
    if let Err(e) = fs::create_dir_all(dir).and_then(|()| fs::write(&marker, [])) {
      log::warn!("pipeline disk cache: {}: {e}", marker.display());
      return None;
    }

    // SAFETY: the data is a previous run's `driver_pipeline_cache_data`, its xxh3 checked
    let installed = unsafe { gpu.device.install_driver_pipeline_cache(data.as_deref()) };
    if !installed {
      let _ = fs::remove_file(&marker);
      return None;
    }

    let loaded = data.as_ref().map_or(0, Vec::len);
    log::info!(
      "pipeline disk cache: {loaded} bytes loaded from {}",
      file.display()
    );
    Some(Self {
      device: gpu.device.clone(),
      file,
      marker,
      written: Arc::new(Mutex::new(loaded)),
    })
  }

  /// The startup created its pipelines (or failed without crashing): the marker goes, and the
  /// cache is saved on a thread of its own.
  pub fn startup_finished(&self) {
    let _ = fs::remove_file(&self.marker);
    let cache = self.clone();
    std::thread::spawn(move || cache.save());
  }

  /// Writes the cache's data when it changed since the last write.
  pub fn save(&self) {
    let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
    let t0 = Instant::now();
    let Some(data) = self.device.driver_pipeline_cache_data() else {
      return;
    };
    if data.len() == *written {
      return;
    }

    match write(&self.file, &data) {
      Ok(()) => {
        *written = data.len();
        log::info!(
          "pipeline disk cache: {} bytes saved in {:.1} ms",
          data.len(),
          t0.elapsed().as_secs_f64() * 1000.0
        );
      }
      Err(e) => log::warn!("pipeline disk cache: {}: {e}", self.file.display()),
    }
  }
}

/// The file's leading bytes: the format's name and version.
const MAGIC: [u8; 8] = *b"RDPLC001";
/// The magic, the data's length and its xxh3.
const HEADER_BYTES: usize = MAGIC.len() + 8 + 8;

/// The data in `file`; `None` (the file dropped when there is one) when the run before crashed
/// before its startup finished (`marker`), or the file is too large or damaged.
fn load(file: &Path, marker: &Path) -> Option<Vec<u8>> {
  if marker.exists() {
    log::warn!("pipeline disk cache: the last run crashed in its startup, dropped");
    let _ = fs::remove_file(file);
    return None;
  }

  let mut bytes = match fs::read(file) {
    Ok(bytes) => bytes,
    Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
    Err(e) => {
      log::warn!("pipeline disk cache: {}: {e}", file.display());
      return None;
    }
  };

  let dropped = if bytes.len() as u64 > MAX_FILE_BYTES {
    Some("over the size limit")
  } else if !is_intact(&bytes) {
    Some("damaged")
  } else {
    None
  };
  if let Some(reason) = dropped {
    log::info!(
      "pipeline disk cache: {} bytes {reason}, dropped",
      bytes.len()
    );
    let _ = fs::remove_file(file);
    return None;
  }

  Some(bytes.split_off(HEADER_BYTES))
}

/// Whether `bytes` are a whole file of [`write`]: the magic, and the data of the length and
/// xxh3 the header says.
fn is_intact(bytes: &[u8]) -> bool {
  let Some((header, data)) = bytes.split_at_checked(HEADER_BYTES) else {
    return false;
  };
  let (magic, rest) = header.split_at(MAGIC.len());
  let (len, hash) = rest.split_at(8);
  let len = u64::from_le_bytes(len.try_into().unwrap());
  let hash = u64::from_le_bytes(hash.try_into().unwrap());

  magic == MAGIC && len == data.len() as u64 && hash == XxHash3_64::oneshot(data)
}

/// `data` into `file` with its header, through a temp file renamed over it.
fn write(file: &Path, data: &[u8]) -> io::Result<()> {
  let temp = file.with_extension("tmp");
  let mut out = fs::File::create(&temp)?;
  out.write_all(&MAGIC)?;
  out.write_all(&(data.len() as u64).to_le_bytes())?;
  out.write_all(&XxHash3_64::oneshot(data).to_le_bytes())?;
  out.write_all(data)?;
  out.sync_all()?;
  drop(out);
  fs::rename(&temp, file)
}

#[cfg(test)]
mod tests {
  use super::*;

  fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("rdplc-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
  }

  #[test]
  fn a_written_file_loads_back() {
    let dir = temp_dir("roundtrip");
    let (file, marker) = (dir.join("k.bin"), dir.join("k.loading"));
    write(&file, b"pipelines").unwrap();
    assert_eq!(load(&file, &marker).as_deref(), Some(&b"pipelines"[..]));
  }

  #[test]
  fn a_damaged_file_is_dropped() {
    let dir = temp_dir("damaged");
    let (file, marker) = (dir.join("k.bin"), dir.join("k.loading"));
    write(&file, b"pipelines").unwrap();
    let mut bytes = fs::read(&file).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&file, &bytes).unwrap();

    assert_eq!(load(&file, &marker), None);
    assert!(!file.exists());
  }

  #[test]
  fn a_crash_in_the_startup_drops_the_file() {
    let dir = temp_dir("crash");
    let (file, marker) = (dir.join("k.bin"), dir.join("k.loading"));
    write(&file, b"pipelines").unwrap();
    fs::write(&marker, []).unwrap();

    assert_eq!(load(&file, &marker), None);
    assert!(!file.exists());
  }
}
