use anyhow::{Context, Result, bail};
use image::{ImageFormat, ImageReader, Limits, imageops::FilterType};
use serde::Serialize;
use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::BufReader;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

const MAX_ENTRIES: usize = 20_000;
const MAX_DEPTH: usize = 32;
const MAX_IMAGES: usize = 500;
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_DIMENSION: u32 = 4096;
const MAX_PIXELS: u64 = 512 * 1024 * 1024;
const MAX_PAIRS: usize = 2000;
const DISTANCE: u32 = 6;

#[derive(Debug, Clone, Serialize)]
pub struct Pair {
    pub left: PathBuf,
    pub right: PathBuf,
    pub distance: u32,
}
#[derive(Debug, Clone, Serialize)]
pub struct PhotoReport {
    pub pairs: Vec<Pair>,
    /// Number of successfully decoded images.
    pub scanned: usize,
    /// Entries skipped because of unsupported types, errors, or limits.
    pub skipped: usize,
    pub limited: bool,
}
struct Fingerprint {
    path: PathBuf,
    hash: u64,
    width: u32,
    height: u32,
}

fn image_type(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        ["jpg", "jpeg", "png"]
            .iter()
            .any(|s| e.eq_ignore_ascii_case(s))
    })
}
fn fingerprint(path: &Path, meta: &fs::Metadata, pixels: &mut u64) -> Result<Fingerprint> {
    let file: File = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)?;
    let opened = file.metadata()?;
    if !opened.is_file()
        || opened.dev() != meta.dev()
        || opened.ino() != meta.ino()
        || opened.len() != meta.len()
        || opened.mtime() != meta.mtime()
        || opened.mtime_nsec() != meta.mtime_nsec()
    {
        bail!("image changed");
    }
    let format = match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "png" => ImageFormat::Png,
        _ => bail!("unsupported image"),
    };
    // Read dimensions before allocating the decoded image.
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(64 * 1024 * 1024);
    let mut reader = ImageReader::with_format(BufReader::new(&file), format);
    reader.limits(limits.clone());
    let (width, height) = reader.into_dimensions()?;
    let count = u64::from(width).saturating_mul(u64::from(height));
    if width == 0
        || height == 0
        || width > MAX_DIMENSION
        || height > MAX_DIMENSION
        || count > MAX_PIXELS.saturating_sub(*pixels)
    {
        bail!("image dimensions exceed limits");
    }
    *pixels += count;
    use std::io::{Seek, SeekFrom};
    let mut file = file;
    file.seek(SeekFrom::Start(0))?;
    let mut reader = ImageReader::with_format(BufReader::new(&file), format);
    reader.limits(limits);
    let image = reader.decode()?;
    let after = file.metadata()?;
    if after.len() != meta.len()
        || after.mtime() != meta.mtime()
        || after.mtime_nsec() != meta.mtime_nsec()
        || after.ctime() != meta.ctime()
        || after.ctime_nsec() != meta.ctime_nsec()
    {
        bail!("image changed during decoding");
    }
    let thumb = image.resize_exact(9, 8, FilterType::Triangle).to_luma8();
    let mut hash = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            hash <<= 1;
            if thumb.get_pixel(x, y)[0] > thumb.get_pixel(x + 1, y)[0] {
                hash |= 1;
            }
        }
    }
    Ok(Fingerprint {
        path: path.into(),
        hash,
        width,
        height,
    })
}
fn mounts() -> Result<HashSet<PathBuf>> {
    let data = fs::read_to_string("/proc/self/mountinfo").context("read mount boundaries")?;
    let mut paths = HashSet::new();
    for line in data.lines() {
        if let Some(raw) = line.split_whitespace().nth(4) {
            let path = raw
                .replace("\\040", " ")
                .replace("\\011", "\t")
                .replace("\\012", "\n")
                .replace("\\134", "\\");
            paths.insert(PathBuf::from(path));
        }
    }
    if paths.is_empty() {
        bail!("mount boundaries unavailable");
    }
    Ok(paths)
}

/// Compare locally decoded JPEG and PNG images. Similarity is a visual hint
/// and never authorizes removal.
pub fn review(root: &Path) -> Result<PhotoReport> {
    let initial = fs::symlink_metadata(root).context("inspect selected directory")?;
    if !initial.is_dir() || initial.file_type().is_symlink() {
        bail!("select a real directory");
    }
    let root = root.canonicalize()?;
    let mounts = mounts()?;
    let mut report = PhotoReport {
        pairs: vec![],
        scanned: 0,
        skipped: 0,
        limited: false,
    };
    let mut seen = HashSet::new();
    let mut stack = vec![(root, 0usize)];
    let mut entries = 0usize;
    let mut pixels = 0u64;
    let mut images = vec![];
    'walk: while let Some((dir, depth)) = stack.pop() {
        if dir.canonicalize().ok().as_deref() != Some(dir.as_path()) {
            report.skipped += 1;
            continue;
        }
        let Ok(list) = fs::read_dir(&dir) else {
            report.skipped += 1;
            continue;
        };
        for entry in list {
            if entries >= MAX_ENTRIES || images.len() >= MAX_IMAGES {
                report.limited = true;
                break 'walk;
            }
            entries += 1;
            let Ok(entry) = entry else {
                report.skipped += 1;
                continue;
            };
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                report.skipped += 1;
                continue;
            };
            if meta.file_type().is_symlink()
                || meta.dev() != initial.dev()
                || mounts.contains(&path)
            {
                report.skipped += 1;
                continue;
            }
            if meta.is_dir() {
                if depth >= MAX_DEPTH {
                    report.skipped += 1;
                    report.limited = true;
                } else {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if !meta.is_file()
                || path.to_str().is_none()
                || !image_type(&path)
                || !seen.insert((meta.dev(), meta.ino()))
            {
                report.skipped += 1;
                continue;
            }
            if meta.len() > MAX_FILE_BYTES || pixels >= MAX_PIXELS {
                report.skipped += 1;
                report.limited = true;
                continue;
            }
            match fingerprint(&path, &meta, &mut pixels) {
                Ok(image) => {
                    images.push(image);
                    report.scanned += 1;
                }
                Err(_) => {
                    report.skipped += 1;
                    report.limited = true;
                }
            }
        }
    }
    images.sort_by(|a, b| a.path.cmp(&b.path));
    'pairs: for (i, a) in images.iter().enumerate() {
        for b in &images[i + 1..] {
            // Different aspect ratios can share a gradient hash by chance.
            let ar_a = f64::from(a.width) / f64::from(a.height);
            let ar_b = f64::from(b.width) / f64::from(b.height);
            if (ar_a / ar_b - 1.0).abs() > 0.05 {
                continue;
            }
            let distance = (a.hash ^ b.hash).count_ones();
            if distance <= DISTANCE {
                if report.pairs.len() == MAX_PAIRS {
                    report.limited = true;
                    break 'pairs;
                }
                report.pairs.push(Pair {
                    left: a.path.clone(),
                    right: b.path.clone(),
                    distance,
                });
            }
        }
    }
    report.pairs.sort_by(|a, b| {
        a.distance
            .cmp(&b.distance)
            .then(a.left.cmp(&b.left))
            .then(a.right.cmp(&b.right))
    });
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};
    use std::os::unix::fs::symlink;

    #[test]
    fn compares_local_images_without_modification() {
        let temp = tempfile::tempdir().unwrap();
        let a = temp.path().join("a.png");
        let b = temp.path().join("b.png");
        let mut img = RgbImage::new(80, 64);
        for (x, y, pixel) in img.enumerate_pixels_mut() {
            *pixel = Rgb([
                ((x * 3) % 256) as u8,
                ((y * 4) % 256) as u8,
                ((x + y) % 256) as u8,
            ]);
        }
        img.save(&a).unwrap();
        fs::copy(&a, &b).unwrap();
        let before = fs::read(&a).unwrap();
        fs::hard_link(&a, temp.path().join("hard.png")).unwrap();
        symlink(&a, temp.path().join("link.png")).unwrap();
        let report = review(temp.path()).unwrap();
        assert_eq!(report.scanned, 2);
        assert_eq!(report.pairs.len(), 1);
        assert_eq!(report.pairs[0].distance, 0);
        assert_eq!(fs::read(a).unwrap(), before);
        assert_eq!(fs::read(b).unwrap(), before);
    }

    #[test]
    fn skips_corrupt_and_rejects_symlink_root() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("bad.jpg"), b"invalid").unwrap();
        let report = review(temp.path()).unwrap();
        assert_eq!(report.scanned, 0);
        assert_eq!(report.skipped, 1);
        let link = temp.path().join("link");
        symlink(temp.path(), &link).unwrap();
        assert!(review(&link).is_err());
    }
}

/// Bounded, read-only display thumbnail. Pixels are tightly packed RGBA.
pub struct Preview {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

fn preview_parent(path: &Path) -> Result<std::os::fd::OwnedFd> {
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Component;
    let parent = path.parent().context("missing image parent")?;
    if !parent.is_absolute() {
        bail!("absolute image path required");
    }
    let raw = unsafe {
        libc::open(
            c"/".as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if raw < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut fd = unsafe { OwnedFd::from_raw_fd(raw) };
    for part in parent.components() {
        match part {
            Component::RootDir => (),
            Component::Normal(name) => {
                let name = CString::new(name.as_bytes())?;
                let raw = unsafe {
                    libc::openat(
                        fd.as_raw_fd(),
                        name.as_ptr(),
                        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                    )
                };
                if raw < 0 {
                    return Err(std::io::Error::last_os_error().into());
                }
                fd = unsafe { OwnedFd::from_raw_fd(raw) };
            }
            _ => bail!("non-canonical image path"),
        }
    }
    Ok(fd)
}

/// Decode one local image for display. No symlink components are followed.
/// Limits bound input size, decoder allocation and the returned pixel buffer.
pub fn preview(path: &Path) -> Result<Preview> {
    use std::ffi::CString;
    use std::io::{Seek, SeekFrom};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    let format = match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "png" => ImageFormat::Png,
        _ => bail!("only JPEG and PNG previews are supported"),
    };
    let parent = preview_parent(path)?;
    let name = CString::new(path.file_name().context("missing image name")?.as_bytes())?;
    let raw = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if raw < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut file = File::from(unsafe { OwnedFd::from_raw_fd(raw) });
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        bail!("image exceeds preview limits or is not a regular file");
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(64 * 1024 * 1024);
    let mut reader = ImageReader::with_format(BufReader::new(&file), format);
    reader.limits(limits.clone());
    let (w, h) = reader.into_dimensions()?;
    if w == 0 || h == 0 || w > MAX_DIMENSION || h > MAX_DIMENSION {
        bail!("image dimensions exceed preview limits");
    }
    file.seek(SeekFrom::Start(0))?;
    let mut reader = ImageReader::with_format(BufReader::new(&file), format);
    reader.limits(limits);
    let image = reader.decode()?.thumbnail(240, 160).to_rgba8();
    let after = file.metadata()?;
    if meta.dev() != after.dev()
        || meta.ino() != after.ino()
        || meta.len() != after.len()
        || meta.mtime() != after.mtime()
        || meta.mtime_nsec() != after.mtime_nsec()
        || meta.ctime() != after.ctime()
        || meta.ctime_nsec() != after.ctime_nsec()
    {
        bail!("image changed during preview");
    }
    Ok(Preview {
        width: image.width(),
        height: image.height(),
        rgba: image.into_raw(),
    })
}

#[cfg(test)]
mod preview_tests {
    use super::*;
    #[test]
    fn bounded_preview_and_link_rejection() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("photo.png");
        image::RgbImage::new(800, 600).save(&path).unwrap();
        let p = preview(&path).unwrap();
        assert!(p.width <= 240 && p.height <= 160);
        assert_eq!(p.rgba.len(), (p.width * p.height * 4) as usize);
        let link = temp.path().join("link.png");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(preview(&link).is_err());
        let dir = temp.path().join("dir");
        std::os::unix::fs::symlink(temp.path(), &dir).unwrap();
        assert!(preview(&dir.join("photo.png")).is_err());
    }
}
