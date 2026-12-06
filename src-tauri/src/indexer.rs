use crate::db;
use crate::storage;
use chrono::{DateTime, Datelike, Local};
use exif::{In, Tag};
use image::imageops::FilterType;
use image::GenericImageView;
use rayon::prelude::*;
use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

#[derive(Debug, Serialize, Clone, Default)]
pub struct ScanProgress {
    pub phase: String,
    pub current: usize,
    pub total: usize,
    pub message: String,
    /// True while `total` can still grow because folders are being listed.
    pub open_ended: bool,
}

struct DiscoveredFile {
    full_path: String,
    folder_rel: String,
    filename: String,
    mtime: i64,
    size: i64,
}

struct ProcessedFile {
    full_path: String,
    folder_rel: String,
    filename: String,
    mtime: i64,
    size: i64,
    taken_at: String,
    year: i32,
    month: i32,
    caption: String,
    lat: Option<f64>,
    lon: Option<f64>,
    width: i64,
    height: i64,
    quick_hash: String,
    thumb_bytes: Option<Vec<u8>>,
}

struct ExifInfo {
    date: Option<(String, i32, i32)>,
    orientation: u32,
    embedded_thumb: Option<Vec<u8>>,
    lat: Option<f64>,
    lon: Option<f64>,
    caption: String,
}

pub fn should_skip_dir(name: &std::ffi::OsStr) -> bool {
    let Some(s) = name.to_str() else {
        return false;
    };
    s.starts_with('.')
        || s.starts_with('#')
        || s.starts_with('@')
        || s.starts_with('$')
        || s.eq_ignore_ascii_case("System Volume Information")
        || s.eq_ignore_ascii_case("__MACOSX")
        || s.eq_ignore_ascii_case("lost+found")
}

pub fn is_supported_image(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "gif"
    )
}

pub fn compute_quick_hash(path: &Path, size: u64) -> String {
    const CHUNK: usize = 65536;
    const FNV_OFFSET: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;

    let Ok(mut file) = File::open(path) else {
        return String::new();
    };
    let mut hash = FNV_OFFSET;
    let feed = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= b as u64;
            *h = h.wrapping_mul(FNV_PRIME);
        }
    };
    feed(&mut hash, &size.to_le_bytes());

    let mut buf = vec![0u8; CHUNK];
    let n_head = file.read(&mut buf).unwrap_or(0);
    feed(&mut hash, &buf[..n_head]);

    if size > CHUNK as u64 {
        let tail_start = size.saturating_sub(CHUNK as u64).max(n_head as u64);
        if tail_start < size && file.seek(SeekFrom::Start(tail_start)).is_ok() {
            let n_tail = file.read(&mut buf).unwrap_or(0);
            feed(&mut hash, &buf[..n_tail]);
        }
    }

    format!("{:016x}_{}", hash, size)
}

fn parse_gps_coord(field: Option<&exif::Field>, ref_field: Option<&exif::Field>, neg_char: char) -> Option<f64> {
    let field = field?;
    let exif::Value::Rational(ref parts) = field.value else {
        return None;
    };
    if parts.len() < 3 {
        return None;
    }
    let deg = parts[0].to_f64();
    let min = parts[1].to_f64();
    let sec = parts[2].to_f64();
    if !deg.is_finite() || !min.is_finite() || !sec.is_finite() {
        return None;
    }
    let mut val = deg + min / 60.0 + sec / 3600.0;
    if let Some(rf) = ref_field {
        let r = rf.display_value().to_string();
        if r.trim().to_ascii_uppercase().starts_with(neg_char) {
            val = -val;
        }
    }
    if val == 0.0 || val.abs() > 180.0 {
        return None;
    }
    Some(val)
}

fn read_exif_info(path: &Path) -> ExifInfo {
    let Ok(file) = File::open(path) else {
        return ExifInfo {
            date: None,
            orientation: 1,
            embedded_thumb: None,
            lat: None,
            lon: None,
            caption: String::new(),
        };
    };
    let mut reader = BufReader::new(file);
    let Ok(exif_data) = exif::Reader::new().read_from_container(&mut reader) else {
        return ExifInfo {
            date: None,
            orientation: 1,
            embedded_thumb: None,
            lat: None,
            lon: None,
            caption: String::new(),
        };
    };

    let orientation = exif_data
        .get_field(Tag::Orientation, In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
        .unwrap_or(1);

    let date_field = exif_data
        .get_field(Tag::DateTimeOriginal, In::PRIMARY)
        .or_else(|| exif_data.get_field(Tag::DateTime, In::PRIMARY));

    let parsed_date = date_field.and_then(|f| {
        let s = f.display_value().to_string();
        let normalized = if s.len() >= 10 {
            let date_part = s[..10].replace(':', "-");
            let rest = &s[10..];
            format!("{}{}", date_part, rest)
        } else {
            s
        };
        let year: i32 = normalized.get(0..4)?.parse().ok()?;
        let month: i32 = normalized.get(5..7)?.parse().ok()?;
        if (1..=12).contains(&month) && year > 1900 {
            Some((normalized, year, month))
        } else {
            None
        }
    });

    let lat = parse_gps_coord(
        exif_data.get_field(Tag::GPSLatitude, In::PRIMARY),
        exif_data.get_field(Tag::GPSLatitudeRef, In::PRIMARY),
        'S',
    )
    .filter(|v| v.abs() <= 90.0);
    let lon = parse_gps_coord(
        exif_data.get_field(Tag::GPSLongitude, In::PRIMARY),
        exif_data.get_field(Tag::GPSLongitudeRef, In::PRIMARY),
        'W',
    );
    let (lat, lon) = match (lat, lon) {
        (Some(la), Some(lo)) => (Some(la), Some(lo)),
        _ => (None, None),
    };

    let caption = exif_data
        .get_field(Tag::ImageDescription, In::PRIMARY)
        .map(clean_exif_text)
        .unwrap_or_default();

    let embedded_thumb = (|| -> Option<Vec<u8>> {
        let off = exif_data
            .get_field(Tag::JPEGInterchangeFormat, In::THUMBNAIL)?
            .value
            .get_uint(0)? as usize;
        let len = exif_data
            .get_field(Tag::JPEGInterchangeFormatLength, In::THUMBNAIL)?
            .value
            .get_uint(0)? as usize;
        let buf = exif_data.buf();
        if len > 512 && off.checked_add(len)? <= buf.len() {
            let slice = &buf[off..off + len];
            if slice.starts_with(&[0xFF, 0xD8]) {
                return Some(slice.to_vec());
            }
        }
        None
    })();

    ExifInfo {
        date: parsed_date,
        orientation,
        embedded_thumb,
        lat,
        lon,
        caption,
    }
}

#[derive(Debug, Serialize, Default)]
pub struct ExifDetails {
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub lens_model: Option<String>,
    pub exposure_time: Option<String>,
    pub f_number: Option<String>,
    pub iso: Option<String>,
    pub focal_length: Option<String>,
    pub focal_length_35mm: Option<String>,
    pub flash: Option<String>,
    pub orientation: Option<u32>,
}

fn clean_exif_text(field: &exif::Field) -> String {
    let raw = match &field.value {
        exif::Value::Ascii(chunks) => chunks
            .iter()
            .filter_map(|c| {
                let s = String::from_utf8_lossy(c)
                    .trim_matches(|ch: char| ch == '\0' || ch == '"' || ch == ',' || ch.is_whitespace())
                    .to_string();
                if s.is_empty() { None } else { Some(s) }
            })
            .collect::<Vec<_>>()
            .join(" "),
        _ => field
            .display_value()
            .to_string()
            .trim_matches(|ch: char| ch == '\0' || ch == '"' || ch == ',' || ch.is_whitespace())
            .to_string(),
    };
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.chars().all(|c| c == '"' || c == ',' || c.is_whitespace())
        || trimmed.eq_ignore_ascii_case("OLYMPUS DIGITAL CAMERA")
        || trimmed.eq_ignore_ascii_case("SONY DSC")
        || trimmed.eq_ignore_ascii_case("DIGITAL CAMERA")
    {
        String::new()
    } else {
        trimmed.to_string()
    }
}

pub fn read_exif_details(path: &Path) -> ExifDetails {
    let Ok(file) = File::open(path) else {
        return ExifDetails::default();
    };
    let mut reader = BufReader::new(file);
    let Ok(exif_data) = exif::Reader::new().read_from_container(&mut reader) else {
        return ExifDetails::default();
    };
    let text_tag = |tag: Tag| -> Option<String> {
        exif_data
            .get_field(tag, In::PRIMARY)
            .map(clean_exif_text)
            .filter(|s| !s.is_empty())
    };
    let disp_tag = |tag: Tag| -> Option<String> {
        exif_data
            .get_field(tag, In::PRIMARY)
            .map(|f| f.display_value().with_unit(&exif_data).to_string().trim().to_string())
            .filter(|s| !s.is_empty())
    };
    ExifDetails {
        camera_make: text_tag(Tag::Make),
        camera_model: text_tag(Tag::Model),
        lens_model: text_tag(Tag::LensModel),
        exposure_time: disp_tag(Tag::ExposureTime),
        f_number: disp_tag(Tag::FNumber),
        iso: disp_tag(Tag::PhotographicSensitivity).map(|s| format!("ISO {}", s)),
        focal_length: disp_tag(Tag::FocalLength),
        focal_length_35mm: disp_tag(Tag::FocalLengthIn35mmFilm),
        flash: disp_tag(Tag::Flash),
        orientation: exif_data
            .get_field(Tag::Orientation, In::PRIMARY)
            .and_then(|f| f.value.get_uint(0)),
    }
}

pub fn read_orientation(path: &Path) -> u32 {
    read_exif_info(path).orientation
}

pub fn apply_orientation(img: image::DynamicImage, orientation: u32) -> image::DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

fn encode_jpeg(img: &image::DynamicImage) -> Option<Vec<u8>> {
    let mut buf = std::io::Cursor::new(Vec::new());
    let rgb = img.to_rgb8();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 82);
    encoder.encode_image(&rgb).ok()?;
    Some(buf.into_inner())
}

fn build_thumbnail_bytes(
    path: &Path,
    orientation: u32,
    embedded_thumb: Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    // Fast path: reuse camera's embedded EXIF JPEG thumbnail when present.
    if let Some(raw) = embedded_thumb {
        if orientation <= 1 || orientation > 8 {
            return Some(raw);
        }
        if let Ok(thumb_img) = image::load_from_memory(&raw) {
            let oriented = apply_orientation(thumb_img, orientation);
            if let Some(encoded) = encode_jpeg(&oriented) {
                return Some(encoded);
            }
        }
    }

    // Fallback: decode full image, resize BEFORE rotating so we don't rotate megapixels.
    let img = image::open(path).ok()?;
    let (w, h) = img.dimensions();
    let small = if w > 360 || h > 360 {
        img.resize(360, 360, FilterType::Triangle)
    } else {
        img
    };
    let oriented = apply_orientation(small, orientation);
    encode_jpeg(&oriented)
}

pub fn rebuild_thumb_for_path(path: &Path, thumb_path: &Path) -> bool {
    let info = read_exif_info(path);
    if let Some(bytes) = build_thumbnail_bytes(path, info.orientation, info.embedded_thumb) {
        return fs::write(thumb_path, bytes).is_ok();
    }
    false
}

/// Builds a missing thumbnail for an already indexed photo. Returns the (oriented) pixel size on success.
/// Written via a temp file so the gallery never reads a half-written thumbnail while a scan writes the same id.
pub fn repair_thumb(path: &Path, thumb_path: &Path) -> Option<(i64, i64)> {
    let info = read_exif_info(path);
    let (raw_w, raw_h) = image::image_dimensions(path).unwrap_or((0, 0));
    let bytes = build_thumbnail_bytes(path, info.orientation, info.embedded_thumb)?;
    let tmp = thumb_path.with_extension("tmp");
    fs::write(&tmp, bytes).ok()?;
    if fs::rename(&tmp, thumb_path).is_err() {
        let _ = fs::remove_file(&tmp);
        return None;
    }
    Some(if (5..=8).contains(&info.orientation) {
        (raw_h as i64, raw_w as i64)
    } else {
        (raw_w as i64, raw_h as i64)
    })
}

pub fn write_thumb_from_rgb(rgb: &image::RgbImage, thumb_path: &Path) -> bool {
    let (w, h) = rgb.dimensions();
    let dyn_img = image::DynamicImage::ImageRgb8(rgb.clone());
    let small = if w > 360 || h > 360 {
        dyn_img.resize(360, 360, FilterType::Triangle)
    } else {
        dyn_img
    };
    if let Some(bytes) = encode_jpeg(&small) {
        return fs::write(thumb_path, bytes).is_ok();
    }
    false
}

pub fn scan_root(
    app: &AppHandle,
    db_path: &Path,
    thumbs_dir: &Path,
    root_id: i64,
    root_path: &str,
) -> Result<(), String> {
    scan_root_with_progress(db_path, thumbs_dir, root_id, root_path, &|p| {
        let _ = app.emit("scan-progress", p);
    })
}

const CHUNK_SIZE: usize = 120;

fn load_existing_thumbs(thumbs_dir: &Path) -> HashSet<i64> {
    let mut set = HashSet::new();
    let Ok(entries) = fs::read_dir(thumbs_dir) else {
        return set;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(s) = name.to_str() else { continue };
        if let Some(id_str) = s.strip_suffix(".jpg") {
            if let Ok(id) = id_str.parse::<i64>() {
                set.insert(id);
            }
        }
    }
    set
}

fn compute_folder_rel(dir: &Path, root: &Path, root_name: &str) -> String {
    let rel = dir
        .strip_prefix(root)
        .ok()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    if rel.is_empty() {
        root_name.to_string()
    } else {
        rel
    }
}

/// A busy share sometimes refuses a file for a moment. Retrying beats indexing a photo without thumbnail.
fn wait_until_readable(path: &Path) -> bool {
    for attempt in 0..4u64 {
        if File::open(path).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(300 * (attempt + 1)));
    }
    false
}

/// Returns how many files stayed unreadable; they are not indexed so the next scan picks them up again.
fn index_chunk_to_db(
    conn: &mut rusqlite::Connection,
    thumbs_dir: &Path,
    root_id: i64,
    chunk: &[DiscoveredFile],
) -> Result<usize, String> {
    if chunk.is_empty() {
        return Ok(0);
    }

    let _ = fs::create_dir_all(thumbs_dir);
    let hidden_rules = db::get_hidden_folders(conn).unwrap_or_default();
    let processed: Vec<ProcessedFile> = chunk
        .par_iter()
        .filter_map(|f| {
            let p = PathBuf::from(&f.full_path);
            if !wait_until_readable(&p) {
                return None;
            }
            let info = read_exif_info(&p);
            let (taken_at, year, month) = if let Some((dt, y, m)) = info.date {
                (dt, y, m)
            } else {
                let dt: DateTime<Local> = DateTime::from_timestamp(f.mtime, 0)
                    .map(|u| u.with_timezone(&Local))
                    .unwrap_or_else(Local::now);
                (
                    dt.format("%Y-%m-%d %H:%M:%S").to_string(),
                    dt.year(),
                    dt.month() as i32,
                )
            };

            let (raw_w, raw_h) = image::image_dimensions(&p).unwrap_or((0, 0));
            let (width, height) = if (5..=8).contains(&info.orientation) {
                (raw_h as i64, raw_w as i64)
            } else {
                (raw_w as i64, raw_h as i64)
            };

            let quick_hash = compute_quick_hash(&p, f.size.max(0) as u64);
            let thumb_bytes = build_thumbnail_bytes(&p, info.orientation, info.embedded_thumb);

            Some(ProcessedFile {
                full_path: f.full_path.clone(),
                folder_rel: f.folder_rel.clone(),
                filename: f.filename.clone(),
                mtime: f.mtime,
                size: f.size,
                taken_at,
                year,
                month,
                caption: info.caption,
                lat: info.lat,
                lon: info.lon,
                width,
                height,
                quick_hash,
                thumb_bytes,
            })
        })
        .collect();
    let unreadable = chunk.len() - processed.len();

    let tx = conn.transaction().map_err(|e| e.to_string())?;
    {
        let mut insert_stmt = tx
            .prepare_cached(
                "INSERT INTO photos (root_id, full_path, folder_rel, filename, mtime, size, taken_at, year, month, caption, lat, lon, width, height, quick_hash, is_hidden)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                 ON CONFLICT(full_path) DO UPDATE SET
                    folder_rel = excluded.folder_rel,
                    filename = excluded.filename,
                    mtime = excluded.mtime,
                    size = excluded.size,
                    taken_at = excluded.taken_at,
                    year = excluded.year,
                    month = excluded.month,
                    caption = CASE WHEN photos.caption = '' THEN excluded.caption ELSE photos.caption END,
                    lat = excluded.lat,
                    lon = excluded.lon,
                    width = excluded.width,
                    height = excluded.height,
                    quick_hash = excluded.quick_hash
                 RETURNING id",
            )
            .map_err(|e| e.to_string())?;

        for item in processed {
            let id: i64 = insert_stmt
                .query_row(
                    rusqlite::params![
                        root_id,
                        item.full_path,
                        item.folder_rel,
                        item.filename,
                        item.mtime,
                        item.size,
                        item.taken_at,
                        item.year,
                        item.month,
                        item.caption,
                        item.lat,
                        item.lon,
                        item.width,
                        item.height,
                        item.quick_hash,
                        db::in_hidden_folder(&hidden_rules, &item.folder_rel)
                    ],
                    |r| r.get(0),
                )
                .map_err(|e| e.to_string())?;

            if let Some(bytes) = item.thumb_bytes {
                let thumb_path = thumbs_dir.join(format!("{}.jpg", id));
                let _ = fs::write(thumb_path, bytes);
            }
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(unreadable)
}

#[derive(Default)]
struct WalkStats {
    dirs: AtomicUsize,
    found: AtomicUsize,
    needing: AtomicUsize,
    listing_done: AtomicBool,
    folder: Mutex<String>,
}

impl WalkStats {
    fn progress(&self, phase: &str, indexed: usize) -> ScanProgress {
        let needing = self.needing.load(Ordering::Relaxed);
        let message = if self.listing_done.load(Ordering::Relaxed) {
            "Reading metadata and creating thumbnails".to_string()
        } else {
            let folder = self.folder.lock().map(|f| f.clone()).unwrap_or_default();
            format!(
                "Scanning folders: {} done, {} photos found · {}",
                self.dirs.load(Ordering::Relaxed),
                self.found.load(Ordering::Relaxed),
                folder
            )
        };
        ScanProgress {
            phase: phase.into(),
            current: indexed,
            total: needing,
            message,
            open_ended: !self.listing_done.load(Ordering::Relaxed),
        }
    }
}

struct WalkOutcome {
    seen_paths: HashSet<String>,
    failed_dirs: Vec<PathBuf>,
    discovered_count: usize,
    dir_mtimes: HashMap<String, i64>,
}

type DirEntryItem = (PathBuf, i64);

fn dir_mtime_secs(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

struct WalkHints<'a> {
    known_dirs: &'a HashMap<String, i64>,
    hidden_rules: &'a [String],
    /// Folders (and their parents) that already have photos in the index.
    indexed_folders: &'a HashSet<String>,
}

type SubdirTiers = (Vec<DirEntryItem>, Vec<DirEntryItem>, Vec<DirEntryItem>);

/// Splits subfolders into (never imported, changed since the last scan, unchanged), each newest name first.
/// A folder with no indexed photos is listed before anything that only needs an update; a folder whose mtime
/// moved had files added, removed or renamed, so it is the likeliest of the rest to hold new photos.
fn split_subdirs(mut subdirs: Vec<DirEntryItem>, hints: &WalkHints, root: &Path, root_name: &str) -> SubdirTiers {
    subdirs.sort_by(|a, b| b.0.cmp(&a.0));
    let (mut new, mut changed, mut unchanged) = (Vec::new(), Vec::new(), Vec::new());
    for item in subdirs {
        let known = hints.known_dirs.get(item.0.to_string_lossy().as_ref());
        if known == Some(&item.1) {
            unchanged.push(item);
        } else if known.is_none() && !hints.indexed_folders.contains(&compute_folder_rel(&item.0, root, root_name)) {
            new.push(item);
        } else {
            changed.push(item);
        }
    }
    (new, changed, unchanged)
}

struct WalkQueue {
    new: VecDeque<DirEntryItem>,
    hot: VecDeque<DirEntryItem>,
    cold: VecDeque<DirEntryItem>,
    in_flight: usize,
}

struct WalkShared {
    queue: Mutex<WalkQueue>,
    wake: Condvar,
    abort: AtomicBool,
    root_error: Mutex<Option<String>>,
}

#[derive(Default)]
struct WorkerResult {
    seen_paths: HashSet<String>,
    failed_dirs: Vec<PathBuf>,
    discovered_count: usize,
    dir_mtimes: HashMap<String, i64>,
}

const REMOTE_WALK_WORKERS: usize = 6;
const FLUSH_INTERVAL: Duration = Duration::from_millis(1500);

/// Lists the tree with `workers` threads (a network share is latency bound, so several folders are read at once)
/// and hands new or changed photos to the importer in batches while it keeps listing.
fn walk_root(
    root: &Path,
    root_path: &str,
    root_name: &str,
    existing: &HashMap<String, (i64, i64, i64)>,
    existing_thumbs: &HashSet<i64>,
    hints: &WalkHints,
    workers: usize,
    tx: &mpsc::SyncSender<Vec<DiscoveredFile>>,
    stats: &WalkStats,
) -> Result<WalkOutcome, String> {
    let root_mtime = fs::metadata(root).map(|m| dir_mtime_secs(&m)).unwrap_or(0);
    let shared = WalkShared {
        queue: Mutex::new(WalkQueue {
            new: VecDeque::from([(root.to_path_buf(), root_mtime)]),
            hot: VecDeque::new(),
            cold: VecDeque::new(),
            in_flight: 0,
        }),
        wake: Condvar::new(),
        abort: AtomicBool::new(false),
        root_error: Mutex::new(None),
    };
    let found = AtomicUsize::new(0);

    let results: Vec<Result<WorkerResult, String>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers.max(1))
            .map(|_| {
                let tx = tx.clone();
                let (shared, found) = (&shared, &found);
                scope.spawn(move || {
                    walk_worker(root, root_path, root_name, existing, existing_thumbs, hints, &tx, stats, shared, found)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap_or_else(|_| Err("Folder listing thread panicked".to_string())))
            .collect()
    });

    if let Some(err) = shared.root_error.lock().ok().and_then(|mut e| e.take()) {
        return Err(err);
    }
    let mut outcome = WalkOutcome {
        seen_paths: HashSet::new(),
        failed_dirs: Vec::new(),
        discovered_count: 0,
        dir_mtimes: HashMap::new(),
    };
    for result in results {
        let part = result?;
        outcome.seen_paths.extend(part.seen_paths);
        outcome.failed_dirs.extend(part.failed_dirs);
        outcome.discovered_count += part.discovered_count;
        outcome.dir_mtimes.extend(part.dir_mtimes);
    }
    Ok(outcome)
}

fn next_dir(shared: &WalkShared) -> Option<DirEntryItem> {
    let mut q = shared.queue.lock().ok()?;
    loop {
        if shared.abort.load(Ordering::Relaxed) {
            return None;
        }
        if let Some(item) = q.new.pop_front().or_else(|| q.hot.pop_front()).or_else(|| q.cold.pop_front()) {
            q.in_flight += 1;
            return Some(item);
        }
        if q.in_flight == 0 {
            shared.wake.notify_all();
            return None;
        }
        q = shared.wake.wait(q).ok()?;
    }
}

#[allow(clippy::too_many_arguments)]
fn walk_worker(
    root: &Path,
    root_path: &str,
    root_name: &str,
    existing: &HashMap<String, (i64, i64, i64)>,
    existing_thumbs: &HashSet<i64>,
    hints: &WalkHints,
    tx: &mpsc::SyncSender<Vec<DiscoveredFile>>,
    stats: &WalkStats,
    shared: &WalkShared,
    found: &AtomicUsize,
) -> Result<WorkerResult, String> {
    let mut out = WorkerResult::default();
    let mut pending: Vec<DiscoveredFile> = Vec::with_capacity(CHUNK_SIZE);
    let mut last_flush = Instant::now();

    let flush = |pending: &mut Vec<DiscoveredFile>, last_flush: &mut Instant| -> Result<(), String> {
        *last_flush = Instant::now();
        if pending.is_empty() {
            return Ok(());
        }
        tx.send(std::mem::take(pending)).map_err(|_| {
            shared.abort.store(true, Ordering::Relaxed);
            shared.wake.notify_all();
            "Scan cancelled".to_string()
        })
    };

    while let Some((dir, dir_mtime)) = next_dir(shared) {
        let step = walk_dir(
            &dir, dir_mtime, root, root_name, existing, existing_thumbs, hints, stats, found,
            &mut out, &mut pending, &mut last_flush, &flush,
        );
        match step {
            Ok(Some((new, hot, cold))) => {
                if let Ok(mut q) = shared.queue.lock() {
                    for sub in new.into_iter().rev() {
                        q.new.push_front(sub);
                    }
                    for sub in hot.into_iter().rev() {
                        q.hot.push_front(sub);
                    }
                    for sub in cold.into_iter().rev() {
                        q.cold.push_front(sub);
                    }
                }
            }
            Ok(None) => {
                if dir == root {
                    if let Ok(mut e) = shared.root_error.lock() {
                        *e = Some(format!("Folder unavailable ({})", root_path));
                    }
                    shared.abort.store(true, Ordering::Relaxed);
                }
                out.failed_dirs.push(dir);
            }
            Err(e) => {
                if let Ok(mut q) = shared.queue.lock() {
                    q.in_flight -= 1;
                }
                shared.wake.notify_all();
                return Err(e);
            }
        }
        if pending.len() >= 32 || (!pending.is_empty() && last_flush.elapsed() >= FLUSH_INTERVAL) {
            flush(&mut pending, &mut last_flush)?;
        }
        if let Ok(mut q) = shared.queue.lock() {
            q.in_flight -= 1;
        }
        shared.wake.notify_all();
    }
    flush(&mut pending, &mut last_flush)?;
    Ok(out)
}

type FlushFn<'a> = dyn Fn(&mut Vec<DiscoveredFile>, &mut Instant) -> Result<(), String> + 'a;

/// Lists one folder. `Ok(None)` means the folder could not be read.
#[allow(clippy::too_many_arguments)]
fn walk_dir(
    dir: &Path,
    dir_mtime: i64,
    root: &Path,
    root_name: &str,
    existing: &HashMap<String, (i64, i64, i64)>,
    existing_thumbs: &HashSet<i64>,
    hints: &WalkHints,
    stats: &WalkStats,
    found: &AtomicUsize,
    out: &mut WorkerResult,
    pending: &mut Vec<DiscoveredFile>,
    last_flush: &mut Instant,
    flush: &FlushFn,
) -> Result<Option<SubdirTiers>, String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(None);
    };
    stats.dirs.fetch_add(1, Ordering::Relaxed);
    out.dir_mtimes.insert(dir.to_string_lossy().to_string(), dir_mtime);

    let folder_rel = compute_folder_rel(dir, root, root_name);
    if let Ok(mut f) = stats.folder.lock() {
        f.clone_from(&folder_rel);
    }

    let mut subdirs = Vec::new();
    for entry in entries {
        let Ok(entry) = entry else {
            out.failed_dirs.push(dir.to_path_buf());
            continue;
        };
        let Ok(ft) = entry.file_type() else {
            out.failed_dirs.push(dir.to_path_buf());
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            if should_skip_dir(&entry.file_name()) {
                continue;
            }
            if !hints.hidden_rules.is_empty() && db::in_hidden_folder(hints.hidden_rules, &compute_folder_rel(&path, root, root_name)) {
                out.failed_dirs.push(path);
                continue;
            }
            let sub_mtime = entry.metadata().map(|m| dir_mtime_secs(&m)).unwrap_or(0);
            subdirs.push((path, sub_mtime));
            continue;
        }
        if !ft.is_file() || !is_supported_image(&path) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            out.failed_dirs.push(dir.to_path_buf());
            continue;
        };
        let mtime = dir_mtime_secs(&meta);
        let size = meta.len() as i64;

        let full_path = path.to_string_lossy().to_string();
        let filename = entry.file_name().to_string_lossy().to_string();

        out.seen_paths.insert(full_path.clone());
        out.discovered_count += 1;
        stats.found.store(found.fetch_add(1, Ordering::Relaxed) + 1, Ordering::Relaxed);

        let needs_process = match existing.get(&full_path) {
            Some((id, old_mtime, old_size)) => *old_mtime != mtime || *old_size != size || !existing_thumbs.contains(id),
            None => true,
        };

        if needs_process {
            stats.needing.fetch_add(1, Ordering::Relaxed);
            pending.push(DiscoveredFile { full_path, folder_rel: folder_rel.clone(), filename, mtime, size });
            if pending.len() >= CHUNK_SIZE || last_flush.elapsed() >= FLUSH_INTERVAL {
                flush(pending, last_flush)?;
            }
        }
    }

    Ok(Some(split_subdirs(subdirs, hints, root, root_name)))
}

pub fn scan_root_with_progress(
    db_path: &Path,
    thumbs_dir: &Path,
    root_id: i64,
    root_path: &str,
    on_progress: &(dyn Fn(ScanProgress) + Sync + Send),
) -> Result<(), String> {
    let _ = fs::create_dir_all(thumbs_dir);

    on_progress(ScanProgress {
        phase: "discovering".into(),
        current: 0,
        total: 0,
        message: format!("Scanning {}...", root_path),
        ..Default::default()
    });

    let scan_start = Instant::now();
    let mut conn = db::init_db(db_path).map_err(|e| e.to_string())?;
    let remote = db::is_root_remote(&conn, root_id);
    if remote && !storage::probe_online(root_path) {
        on_progress(ScanProgress {
            phase: "done".into(),
            current: 0,
            total: 0,
            message: format!("{} is offline - index left unchanged", root_path),
            ..Default::default()
        });
        return Err(format!("Remote folder offline ({}): index left unchanged", root_path));
    }
    let _ = db::set_root_incomplete(&conn, root_id, true);
    let existing = db::get_existing_for_root(&conn, root_id).map_err(|e| e.to_string())?;
    let existing_thumbs = load_existing_thumbs(thumbs_dir);

    let root = Path::new(root_path);
    let root_name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Root".into());

    let stats = WalkStats::default();
    let mut processed_count: usize = 0;
    let mut unreadable_count: usize = 0;
    let walk_workers = if remote { REMOTE_WALK_WORKERS } else { 1 };
    let known_dirs = db::get_folder_mtimes(&conn, root_id).unwrap_or_default();
    let hidden_rules = db::get_hidden_folders(&conn).unwrap_or_default();
    let indexed_folders = db::get_indexed_folders(&conn, root_id).unwrap_or_default();
    let hints = WalkHints { known_dirs: &known_dirs, hidden_rules: &hidden_rules, indexed_folders: &indexed_folders };
    let hints_ref = &hints;
    let existing_ref = &existing;
    let thumbs_ref = &existing_thumbs;
    let stats_ref = &stats;
    let root_name_ref = root_name.as_str();

    let walked = std::thread::scope(|scope| -> Result<WalkOutcome, String> {
        let (tx, rx) = mpsc::sync_channel::<Vec<DiscoveredFile>>(4);
        let walker = scope.spawn(move || {
            let outcome = walk_root(root, root_path, root_name_ref, existing_ref, thumbs_ref, hints_ref, walk_workers, &tx, stats_ref);
            stats_ref.listing_done.store(true, Ordering::Relaxed);
            outcome
        });

        let importer = (|| -> Result<(), String> {
            loop {
                match rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(chunk) => {
                        let unreadable = index_chunk_to_db(&mut conn, thumbs_dir, root_id, &chunk)?;
                        unreadable_count += unreadable;
                        processed_count += chunk.len() - unreadable;
                        on_progress(stats_ref.progress("batch", processed_count));
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        on_progress(stats_ref.progress("discovering", processed_count));
                    }
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                }
            }
        })();
        drop(rx);
        let outcome = walker.join().map_err(|_| "Folder listing thread panicked".to_string())?;
        importer?;
        outcome
    })?;

    let WalkOutcome { seen_paths, failed_dirs, discovered_count, dir_mtimes } = walked;

    if remote_scan_looks_offline(remote, discovered_count, existing.len()) {
        let _ = db::set_root_incomplete(&conn, root_id, false);
        on_progress(ScanProgress {
            phase: "done".into(),
            current: processed_count,
            total: processed_count,
            message: format!("{} looks empty or offline - nothing removed", root_path),
            ..Default::default()
        });
        return Err(format!("Remote folder looks empty or offline ({}): nothing removed", root_path));
    }

    // Remove deleted files from DB only after full tree traversal completed
    let mut to_delete = missing_photo_ids(&existing, &seen_paths, &failed_dirs);

    if !to_delete.is_empty() {
        let known_ids: HashSet<i64> = existing.values().map(|(id, _, _)| *id).collect();
        if let Ok((relinked, superseded)) =
            db::relink_moved_photos(&mut conn, root_id, &to_delete, &known_ids)
        {
            to_delete.retain(|id| !relinked.contains(id));
            for id in superseded {
                let _ = fs::remove_file(thumbs_dir.join(format!("{}.jpg", id)));
            }
        }
    }

    if !to_delete.is_empty() {
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        for id in &to_delete {
            let _ = tx.execute("DELETE FROM photos WHERE id = ?1", [id]);
            let thumb_file = thumbs_dir.join(format!("{}.jpg", id));
            let _ = fs::remove_file(thumb_file);
        }
        tx.commit().map_err(|e| e.to_string())?;
    }

    let _ = db::save_folder_mtimes(&mut conn, root_id, &dir_mtimes);
    let _ = db::set_root_incomplete(&conn, root_id, false);
    let elapsed = scan_start.elapsed().as_secs_f64();
    let msg = if processed_count == 0 && to_delete.is_empty() {
        format!("Up to date ({} photos in {:.2} s)", discovered_count, elapsed)
    } else {
        format!("{} photos indexed ({:.2} s)", processed_count, elapsed)
    };
    let msg = if unreadable_count > 0 {
        format!("{msg} - {unreadable_count} unreadable, scan again to retry")
    } else {
        msg
    };
    on_progress(ScanProgress {
        phase: "done".into(),
        current: processed_count,
        total: processed_count,
        message: msg,
        ..Default::default()
    });

    Ok(())
}

fn remote_scan_looks_offline(remote: bool, discovered: usize, indexed: usize) -> bool {
    remote && discovered == 0 && indexed > 0
}

fn missing_photo_ids(
    existing: &HashMap<String, (i64, i64, i64)>,
    seen_paths: &HashSet<String>,
    unreadable_dirs: &[PathBuf],
) -> Vec<i64> {
    existing
        .iter()
        .filter(|(path, _)| !seen_paths.contains(*path))
        .filter(|(path, _)| !unreadable_dirs.iter().any(|dir| Path::new(path.as_str()).starts_with(dir)))
        .map(|(_, (id, _, _))| *id)
        .collect()
}

pub fn extract_import_date(path: &Path, mtime: i64) -> (i32, u32, u32) {
    if let Ok(file) = File::open(path) {
        let mut reader = BufReader::new(file);
        if let Ok(exif_data) = exif::Reader::new().read_from_container(&mut reader) {
            let date_field = exif_data
                .get_field(Tag::DateTimeOriginal, In::PRIMARY)
                .or_else(|| exif_data.get_field(Tag::DateTime, In::PRIMARY));
            if let Some(f) = date_field {
                let s = f.display_value().to_string();
                let clean = if s.len() >= 10 {
                    s[..10].replace(':', "-")
                } else {
                    s
                };
                let parts: Vec<&str> = clean.split('-').collect();
                if parts.len() >= 3 {
                    if let (Ok(y), Ok(m), Ok(d)) = (
                        parts[0].parse::<i32>(),
                        parts[1].parse::<u32>(),
                        parts[2].parse::<u32>(),
                    ) {
                        if y > 1900 && (1..=12).contains(&m) && (1..=31).contains(&d) {
                            return (y, m, d);
                        }
                    }
                }
            }
        }
    }
    let dt: DateTime<Local> = DateTime::from_timestamp(mtime, 0)
        .map(|u| u.with_timezone(&Local))
        .unwrap_or_else(Local::now);
    (dt.year(), dt.month(), dt.day())
}

pub fn format_import_rel(pattern: &str, year: i32, month: u32, day: u32) -> PathBuf {
    let raw = if pattern.trim().is_empty() {
        "{yyyy}/{yyyy}-{MM}"
    } else {
        pattern.trim()
    };
    let yy = format!("{:02}", year.rem_euclid(100));
    let replaced = raw
        .replace("{yyyy}", &format!("{:04}", year))
        .replace("{yy}", &yy)
        .replace("{MM}", &format!("{:02}", month))
        .replace("{M}", &month.to_string())
        .replace("{dd}", &format!("{:02}", day))
        .replace("{d}", &day.to_string())
        .replace('\\', "/");

    let mut rel = PathBuf::new();
    for seg in replaced.split('/') {
        let clean = seg
            .trim()
            .replace([':', '*', '?', '"', '<', '>', '|'], "_");
        if clean.is_empty() || clean == "." || clean == ".." {
            continue;
        }
        rel.push(clean);
    }
    if rel.as_os_str().is_empty() {
        rel.push(format!("{:04}", year));
        rel.push(format!("{:04}-{:02}", year, month));
    }
    rel
}

fn unique_dest_path(dest_dir: &Path, filename: &str) -> PathBuf {
    let candidate = dest_dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let src = Path::new(filename);
    let stem = src.file_stem().and_then(|s| s.to_str()).unwrap_or("photo");
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("");
    for idx in 2..10000 {
        let alt_name = if ext.is_empty() {
            format!("{}_{}", stem, idx)
        } else {
            format!("{}_{}.{}", stem, idx, ext)
        };
        let alt = dest_dir.join(alt_name);
        if !alt.exists() {
            return alt;
        }
    }
    dest_dir.join(filename)
}

pub fn import_folder_with_progress(
    db_path: &Path,
    thumbs_dir: &Path,
    target_root_id: i64,
    target_root_path: &str,
    source_dir: &Path,
    pattern: &str,
    on_progress: &(dyn Fn(ScanProgress) + Sync + Send),
) -> Result<(usize, usize), String> {
    if !source_dir.is_dir() {
        return Err(format!("Import folder unavailable: {}", source_dir.display()));
    }
    let target_root = Path::new(target_root_path);
    if !target_root.is_dir() {
        return Err(format!("Main Photo Library unavailable: {}", target_root_path));
    }
    let target_root_name = target_root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "Root".into());

    on_progress(ScanProgress {
        phase: "discovering".into(),
        current: 0,
        total: 0,
        message: format!("Scanning import source {}...", source_dir.display()),
        ..Default::default()
    });

    let mut source_files: Vec<(PathBuf, String, i64, i64)> = Vec::new();
    let mut dir_queue = VecDeque::new();
    dir_queue.push_back(source_dir.to_path_buf());

    while let Some(dir) = dir_queue.pop_front() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let p = entry.path();
            if ft.is_dir() {
                if should_skip_dir(&entry.file_name()) {
                    continue;
                }
                subdirs.push(p);
                continue;
            }
            if !ft.is_file() || !is_supported_image(&p) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let size = meta.len() as i64;
            let filename = entry.file_name().to_string_lossy().to_string();
            source_files.push((p, filename, mtime, size));
        }
        subdirs.sort();
        for s in subdirs.into_iter().rev() {
            dir_queue.push_front(s);
        }
    }

    let mut conn = db::init_db(db_path).map_err(|e| e.to_string())?;
    let (mut known_hashes, mut known_name_sizes) =
        db::get_existing_fingerprints_for_root(&conn, target_root_id).map_err(|e| e.to_string())?;

    const IMPORT_BATCH_SIZE: usize = 12;
    let total = source_files.len();
    let mut imported = 0usize;
    let mut skipped = 0usize;
    let mut pending_batch: Vec<DiscoveredFile> = Vec::with_capacity(IMPORT_BATCH_SIZE);
    let mut pending_folder: Option<String> = None;

    let flush_batch = |conn: &mut rusqlite::Connection,
                       batch: &mut Vec<DiscoveredFile>,
                       current: usize,
                       imported: usize,
                       skipped: usize|
     -> Result<(), String> {
        if batch.is_empty() {
            return Ok(());
        }
        index_chunk_to_db(conn, thumbs_dir, target_root_id, batch)?;
        batch.clear();
        on_progress(ScanProgress {
            phase: "import_batch".into(),
            current,
            total,
            message: format!("Copying photos: {} copied, {} skipped", imported, skipped),
            ..Default::default()
        });
        Ok(())
    };

    for (idx, (src_path, filename, mtime, size)) in source_files.into_iter().enumerate() {
        let mut flushed_this_step = false;
        let qhash = compute_quick_hash(&src_path, size.max(0) as u64);
        let name_key = (filename.to_ascii_lowercase(), size);

        if (!qhash.is_empty() && known_hashes.contains(&qhash)) || known_name_sizes.contains(&name_key) {
            skipped += 1;
        } else {
            let (year, month, day) = extract_import_date(&src_path, mtime);
            let rel_dir = format_import_rel(pattern, year, month, day);
            let dest_dir = target_root.join(&rel_dir);
            fs::create_dir_all(&dest_dir).map_err(|e| format!("Could not create folder: {e}"))?;
            let folder_rel = compute_folder_rel(&dest_dir, target_root, &target_root_name);

            if pending_folder.as_deref() != Some(folder_rel.as_str()) && !pending_batch.is_empty() {
                flush_batch(&mut conn, &mut pending_batch, idx, imported, skipped)?;
                flushed_this_step = true;
            }

            let direct_dest = dest_dir.join(&filename);
            let already_on_disk = if let Ok(meta) = fs::metadata(&direct_dest) {
                let d_size = meta.len() as u64;
                !qhash.is_empty() && compute_quick_hash(&direct_dest, d_size) == qhash
            } else {
                false
            };

            let indexed_path = if already_on_disk {
                skipped += 1;
                if !qhash.is_empty() {
                    known_hashes.insert(qhash);
                }
                known_name_sizes.insert(name_key);
                Some(direct_dest)
            } else {
                let dest_path = unique_dest_path(&dest_dir, &filename);
                fs::copy(&src_path, &dest_path).map_err(|e| format!("Copy failed ({}): {e}", filename))?;
                imported += 1;
                if !qhash.is_empty() {
                    known_hashes.insert(qhash);
                }
                known_name_sizes.insert(name_key);
                Some(dest_path)
            };

            if let Some(p) = indexed_path {
                let (dest_mtime, dest_size) = fs::metadata(&p)
                    .map(|m| {
                        let mt = m
                            .modified()
                            .ok()
                            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                            .map(|d| d.as_secs() as i64)
                            .unwrap_or(mtime);
                        (mt, m.len() as i64)
                    })
                    .unwrap_or((mtime, size));
                let dest_name = p
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or(filename);
                pending_folder = Some(folder_rel.clone());
                pending_batch.push(DiscoveredFile {
                    full_path: p.to_string_lossy().to_string(),
                    folder_rel,
                    filename: dest_name,
                    mtime: dest_mtime,
                    size: dest_size,
                });
                if pending_batch.len() >= IMPORT_BATCH_SIZE {
                    flush_batch(&mut conn, &mut pending_batch, idx + 1, imported, skipped)?;
                    flushed_this_step = true;
                }
            }
        }

        if idx + 1 == total && !pending_batch.is_empty() {
            flush_batch(&mut conn, &mut pending_batch, idx + 1, imported, skipped)?;
            flushed_this_step = true;
        }

        if !flushed_this_step && ((idx + 1) % 10 == 0 || idx + 1 == total) {
            on_progress(ScanProgress {
                phase: "importing".into(),
                current: idx + 1,
                total,
                message: format!("Copying photos: {} copied, {} skipped", imported, skipped),
                ..Default::default()
            });
        }
    }

    Ok((imported, skipped))
}

#[cfg(test)]
mod tests {
    #[test]
    fn missing_photo_ids_protects_photos_under_unreadable_dirs() {
        let mut existing = HashMap::new();
        existing.insert("D:/Fotos/a/gone.jpg".to_string(), (1, 0, 0));
        existing.insert("D:/Fotos/b/x/blocked.jpg".to_string(), (2, 0, 0));
        existing.insert("D:/Fotos/b2/other.jpg".to_string(), (3, 0, 0));
        existing.insert("D:/Fotos/a/kept.jpg".to_string(), (4, 0, 0));
        let seen: HashSet<String> = ["D:/Fotos/a/kept.jpg".to_string()].into_iter().collect();
        let unreadable = vec![PathBuf::from("D:/Fotos/b")];

        let mut ids = missing_photo_ids(&existing, &seen, &unreadable);
        ids.sort();
        assert_eq!(ids, vec![1, 3]);
    }

    #[test]
    fn remote_scan_looks_offline_only_for_remote_roots_that_lost_everything() {
        assert!(remote_scan_looks_offline(true, 0, 120));
        assert!(!remote_scan_looks_offline(false, 0, 120));
        assert!(!remote_scan_looks_offline(true, 0, 0));
        assert!(!remote_scan_looks_offline(true, 5, 120));
    }

    use super::*;
    use std::sync::Mutex;

    #[test]
    fn chunked_scan_discovers_subdirs_and_preserves_on_offline_root() {
        let base = std::env::temp_dir().join("picasang_chunked_scan_test");
        let _ = fs::remove_dir_all(&base);
        let photos_dir = base.join("fotos");
        let sub1 = photos_dir.join("2026/07");
        let sub2 = photos_dir.join("2026/08");
        fs::create_dir_all(&sub1).unwrap();
        fs::create_dir_all(&sub2).unwrap();

        let img = image::RgbImage::from_pixel(16, 16, image::Rgb([120, 140, 160]));
        img.save(sub1.join("a.jpg")).unwrap();
        img.save(sub2.join("b.jpg")).unwrap();

        // Excluded system / dot / recycle / NAS directories must be ignored
        for ignored in [".picasaoriginals", ".hidden", "#recycle", "@eaDir", "$RECYCLE.BIN"] {
            let d = photos_dir.join(ignored);
            fs::create_dir_all(&d).unwrap();
            img.save(d.join("skip.jpg")).unwrap();
        }

        let db_path = base.join("library.db");
        let thumbs_dir = base.join("thumbs");
        let conn = db::init_db(&db_path).unwrap();
        let root_str = photos_dir.to_string_lossy().to_string();
        let root_id = db::add_or_get_root(&conn, &root_str).unwrap();
        drop(conn);

        let phases = Mutex::new(Vec::<String>::new());
        scan_root_with_progress(&db_path, &thumbs_dir, root_id, &root_str, &|p| {
            phases.lock().unwrap().push(p.phase);
        })
        .unwrap();

        let conn = db::init_db(&db_path).unwrap();
        let tree = db::get_sidebar_tree(&conn).unwrap();
        assert_eq!(tree.total, 2);
        drop(conn);
        assert!(phases.lock().unwrap().contains(&"batch".to_string()));
        assert!(phases.lock().unwrap().contains(&"done".to_string()));

        // Offline/missing root must error instead of deleting existing rows
        fs::remove_dir_all(&photos_dir).unwrap();
        let res = scan_root_with_progress(&db_path, &thumbs_dir, root_id, &root_str, &|_| {});
        assert!(res.is_err());
        let conn = db::init_db(&db_path).unwrap();
        assert_eq!(db::get_sidebar_tree(&conn).unwrap().total, 2);
        drop(conn);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn split_subdirs_lists_new_folders_first_then_changed_then_unchanged_newest_name_first() {
        let known: HashMap<String, i64> =
            [("r/2024".to_string(), 10), ("r/2025".to_string(), 20), ("r/2026".to_string(), 30)].into_iter().collect();
        let indexed: HashSet<String> = ["2023".to_string(), "2024".to_string(), "2025".to_string(), "2026".to_string()].into_iter().collect();
        let hints = WalkHints { known_dirs: &known, hidden_rules: &[], indexed_folders: &indexed };
        let subdirs = vec![
            (PathBuf::from("r/2023"), 7),
            (PathBuf::from("r/2024"), 10),
            (PathBuf::from("r/2025"), 99),
            (PathBuf::from("r/2026"), 30),
            (PathBuf::from("r/2027"), 5),
            (PathBuf::from("r/2028"), 5),
        ];
        let (new, changed, unchanged) = split_subdirs(subdirs, &hints, Path::new("r"), "r");
        let names = |v: Vec<DirEntryItem>| v.into_iter().map(|(p, _)| p.to_string_lossy().to_string()).collect::<Vec<_>>();
        assert_eq!(names(new), vec!["r/2028", "r/2027"]);
        assert_eq!(names(changed), vec!["r/2025", "r/2023"], "indexed but without a saved mtime counts as changed");
        assert_eq!(names(unchanged), vec!["r/2026", "r/2024"]);
    }

    #[test]
    fn scan_remembers_folder_mtimes_and_still_finds_new_files_in_unchanged_looking_folders() {
        let base = std::env::temp_dir().join("picauri_folder_state_test");
        let _ = fs::remove_dir_all(&base);
        let root = base.join("fotos");
        fs::create_dir_all(root.join("2025/01")).unwrap();
        fs::create_dir_all(root.join("2026/01")).unwrap();
        let img = image::RgbImage::from_pixel(16, 16, image::Rgb([10, 20, 30]));
        img.save(root.join("2025/01/a.jpg")).unwrap();
        img.save(root.join("2026/01/b.jpg")).unwrap();

        let db_path = base.join("library.db");
        let thumbs_dir = base.join("thumbs");
        let root_str = root.to_string_lossy().to_string();
        let id = db::add_or_get_root(&db::init_db(&db_path).unwrap(), &root_str).unwrap();

        scan_root_with_progress(&db_path, &thumbs_dir, id, &root_str, &|_| {}).unwrap();
        let known = db::get_folder_mtimes(&db::init_db(&db_path).unwrap(), id).unwrap();
        assert_eq!(known.len(), 5);

        img.save(root.join("2025/01/new.jpg")).unwrap();
        scan_root_with_progress(&db_path, &thumbs_dir, id, &root_str, &|_| {}).unwrap();
        let conn = db::init_db(&db_path).unwrap();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM photos WHERE root_id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(count, 3);

        db::remove_root(&conn, id, &thumbs_dir).unwrap();
        assert!(db::get_folder_mtimes(&conn, id).unwrap().is_empty());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn repair_thumb_builds_the_missing_thumbnail_and_reports_the_size() {
        let dir = std::env::temp_dir().join("picauri_repair_thumb_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        image::RgbImage::from_pixel(40, 20, image::Rgb([9, 9, 9])).save(dir.join("a.jpg")).unwrap();
        let thumb = dir.join("7.jpg");

        assert_eq!(repair_thumb(&dir.join("a.jpg"), &thumb), Some((40, 20)));
        assert!(thumb.exists());
        assert!(!dir.join("7.tmp").exists());
        assert_eq!(repair_thumb(&dir.join("missing.jpg"), &dir.join("8.jpg")), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_skips_hidden_folders_keeps_their_photos_and_picks_them_up_after_unhide() {
        let base = std::env::temp_dir().join("picauri_hidden_skip_test");
        let _ = fs::remove_dir_all(&base);
        let root = base.join("fotos");
        fs::create_dir_all(root.join("keep")).unwrap();
        fs::create_dir_all(root.join("secret/sub")).unwrap();
        let img = image::RgbImage::from_pixel(16, 16, image::Rgb([1, 2, 3]));
        img.save(root.join("keep/a.jpg")).unwrap();
        img.save(root.join("secret/b.jpg")).unwrap();

        let db_path = base.join("library.db");
        let thumbs_dir = base.join("thumbs");
        let root_str = root.to_string_lossy().to_string();
        let mut conn = db::init_db(&db_path).unwrap();
        let id = db::add_or_get_root(&conn, &root_str).unwrap();
        let count = |conn: &rusqlite::Connection| -> i64 {
            conn.query_row("SELECT COUNT(*) FROM photos WHERE root_id = ?1", [id], |r| r.get(0)).unwrap()
        };

        scan_root_with_progress(&db_path, &thumbs_dir, id, &root_str, &|_| {}).unwrap();
        assert_eq!(count(&conn), 2);

        db::set_folder_hidden(&mut conn, "secret", true).unwrap();
        img.save(root.join("secret/sub/new.jpg")).unwrap();
        fs::remove_file(root.join("secret/b.jpg")).unwrap();
        scan_root_with_progress(&db_path, &thumbs_dir, id, &root_str, &|_| {}).unwrap();
        assert_eq!(count(&conn), 2, "hidden folder is neither read nor cleaned up");

        db::set_folder_hidden(&mut conn, "secret", false).unwrap();
        scan_root_with_progress(&db_path, &thumbs_dir, id, &root_str, &|_| {}).unwrap();
        assert_eq!(count(&conn), 2, "b.jpg is gone, sub/new.jpg is found");
        let found: i64 = conn
            .query_row("SELECT COUNT(*) FROM photos WHERE filename = 'new.jpg'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(found, 1);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn parallel_walk_of_a_remote_root_indexes_every_photo_once() {
        let base = std::env::temp_dir().join("picauri_parallel_walk_test");
        let _ = fs::remove_dir_all(&base);
        let root = base.join("share");
        let img = image::RgbImage::from_pixel(16, 16, image::Rgb([40, 50, 60]));
        for y in 0..4 {
            for m in 0..5 {
                let dir = root.join(format!("{}/{:02}", 2020 + y, m + 1));
                fs::create_dir_all(&dir).unwrap();
                for f in 0..3 {
                    img.save(dir.join(format!("p{f}.jpg"))).unwrap();
                }
            }
        }
        let db_path = base.join("library.db");
        let thumbs_dir = base.join("thumbs");
        let root_str = root.to_string_lossy().to_string();
        let conn = db::init_db(&db_path).unwrap();
        let id = db::add_or_get_root(&conn, &root_str).unwrap();
        db::set_root_remote(&conn, id, true).unwrap();
        drop(conn);

        scan_root_with_progress(&db_path, &thumbs_dir, id, &root_str, &|_| {}).unwrap();
        let conn = db::init_db(&db_path).unwrap();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM photos WHERE root_id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(count, 60);
        assert_eq!(db::get_folder_mtimes(&conn, id).unwrap().len(), 1 + 4 + 20);
        drop(conn);

        fs::remove_dir_all(root.join("2021")).unwrap();
        scan_root_with_progress(&db_path, &thumbs_dir, id, &root_str, &|_| {}).unwrap();
        let conn = db::init_db(&db_path).unwrap();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM photos WHERE root_id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(count, 45);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn scan_cleans_local_roots_but_protects_remote_roots_that_look_offline() {
        let base = std::env::temp_dir().join("picauri_remote_policy_test");
        let _ = fs::remove_dir_all(&base);
        let img = image::RgbImage::from_pixel(16, 16, image::Rgb([90, 100, 110]));
        let db_path = base.join("library.db");
        let thumbs_dir = base.join("thumbs");
        fs::create_dir_all(&base).unwrap();

        let setup = |name: &str| {
            let root = base.join(name);
            for sub in ["keep", "drop"] {
                fs::create_dir_all(root.join(sub)).unwrap();
                img.save(root.join(sub).join("p.jpg")).unwrap();
            }
            let conn = db::init_db(&db_path).unwrap();
            let id = db::add_or_get_root(&conn, &root.to_string_lossy()).unwrap();
            (root, id)
        };
        let count = |root_id: i64| -> i64 {
            let conn = db::init_db(&db_path).unwrap();
            conn.query_row("SELECT COUNT(*) FROM photos WHERE root_id = ?1", [root_id], |r| r.get(0)).unwrap()
        };
        let scan = |root: &Path, id: i64| {
            scan_root_with_progress(&db_path, &thumbs_dir, id, &root.to_string_lossy(), &|_| {})
        };

        let (local, local_id) = setup("local");
        scan(&local, local_id).unwrap();
        assert_eq!(count(local_id), 2);
        fs::remove_dir_all(local.join("drop")).unwrap();
        scan(&local, local_id).unwrap();
        assert_eq!(count(local_id), 1);
        fs::remove_dir_all(local.join("keep")).unwrap();
        scan(&local, local_id).unwrap();
        assert_eq!(count(local_id), 0);

        let (remote, remote_id) = setup("remote");
        db::set_root_remote(&db::init_db(&db_path).unwrap(), remote_id, true).unwrap();
        scan(&remote, remote_id).unwrap();
        assert_eq!(count(remote_id), 2);

        fs::remove_dir_all(remote.join("drop")).unwrap();
        scan(&remote, remote_id).unwrap();
        assert_eq!(count(remote_id), 1);

        fs::remove_dir_all(remote.join("keep")).unwrap();
        assert!(scan(&remote, remote_id).is_err());
        assert_eq!(count(remote_id), 1);

        fs::remove_dir_all(&remote).unwrap();
        assert!(scan(&remote, remote_id).is_err());
        assert_eq!(count(remote_id), 1);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn quick_hash_and_import_deduplicates() {
        let base = std::env::temp_dir().join("picasang_import_test");
        let _ = fs::remove_dir_all(&base);
        let lib_dir = base.join("library");
        let src_dir = base.join("phone_dcim");
        fs::create_dir_all(&lib_dir).unwrap();
        fs::create_dir_all(&src_dir).unwrap();

        let img = image::RgbImage::from_pixel(24, 24, image::Rgb([30, 120, 200]));
        let src1 = src_dir.join("IMG_001.jpg");
        img.save(&src1).unwrap();
        // Renamed copy with identical bytes should be skipped by quick_hash
        let src1_dup = src_dir.join("IMG_001_COPY.jpg");
        fs::copy(&src1, &src1_dup).unwrap();

        let img2 = image::RgbImage::from_pixel(32, 24, image::Rgb([210, 80, 40]));
        let src2 = src_dir.join("IMG_002.png");
        img2.save(&src2).unwrap();

        let h1 = compute_quick_hash(&src1, fs::metadata(&src1).unwrap().len());
        let h1_dup = compute_quick_hash(&src1_dup, fs::metadata(&src1_dup).unwrap().len());
        assert_eq!(h1, h1_dup);
        assert!(!h1.is_empty());

        let rel = format_import_rel("{yyyy}/{yyyy}-{MM}", 2026, 7, 5);
        assert_eq!(rel, PathBuf::from("2026").join("2026-07"));

        let db_path = base.join("library.db");
        let thumbs_dir = base.join("thumbs");
        let conn = db::init_db(&db_path).unwrap();
        let lib_str = lib_dir.to_string_lossy().to_string();
        let root_id = db::add_or_get_root(&conn, &lib_str).unwrap();
        drop(conn);

        let phases = std::sync::Mutex::new(Vec::new());
        let (imported, skipped) = import_folder_with_progress(
            &db_path,
            &thumbs_dir,
            root_id,
            &lib_str,
            &src_dir,
            "{yyyy}/{yyyy}-{MM}",
            &|p| {
                if let Ok(mut guard) = phases.lock() {
                    guard.push(p.phase);
                }
            },
        )
        .unwrap();
        assert_eq!(imported, 2);
        assert_eq!(skipped, 1);
        assert!(phases.lock().unwrap().iter().any(|p| p == "import_batch"));

        // Imported photos and thumbnails are already indexed live; re-importing skips all 3
        let conn_check = db::init_db(&db_path).unwrap();
        let tree = db::get_sidebar_tree(&conn_check).unwrap();
        assert_eq!(tree.total, 2);
        assert!(!tree.folders.is_empty());
        drop(conn_check);

        let (imported2, skipped2) = import_folder_with_progress(
            &db_path,
            &thumbs_dir,
            root_id,
            &lib_str,
            &src_dir,
            "{yyyy}/{yyyy}-{MM}",
            &|_| {},
        )
        .unwrap();
        assert_eq!(imported2, 0);
        assert_eq!(skipped2, 3);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    #[ignore]
    fn bench_south_africa() {
        let photo_root = r"C:\Users\kurt\Pictures\2026-07 South Africa";
        let temp_dir = std::env::temp_dir().join("picasang_tauri_bench");
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).unwrap();

        let db_path = temp_dir.join("library.db");
        let thumbs_dir = temp_dir.join("thumbs");
        let conn = db::init_db(&db_path).unwrap();
        let root_id = db::add_or_get_root(&conn, photo_root).unwrap();
        drop(conn);

        let t0 = Instant::now();
        scan_root_with_progress(&db_path, &thumbs_dir, root_id, photo_root, &|p| {
            if p.phase == "done" || p.phase == "discovering" {
                println!("[tauri] {}: {}", p.phase, p.message);
            }
        })
        .unwrap();
        println!("[tauri] TOTAL end-to-end: {:.3} s", t0.elapsed().as_secs_f64());

        let _ = fs::remove_dir_all(&temp_dir);
    }
}
