mod db;
mod indexer;
mod photo_meta;
mod picasa;
mod storage;
mod window_state;

use db::{PhotoFilter, PhotoItem, SidebarTree};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};
use tauri::http::{header, Response, StatusCode};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

struct AppState {
    data_dir: PathBuf,
    db_path: PathBuf,
    thumbs_dir: PathBuf,
    scanning: Arc<AtomicBool>,
    thumb_repair: Arc<ThumbRepair>,
}

/// Photos the gallery asked a thumbnail for. `attempted` keeps unreadable files from being retried in a loop.
#[derive(Default)]
struct ThumbRepair {
    queue: Mutex<VecDeque<i64>>,
    attempted: Mutex<HashSet<i64>>,
    running: AtomicBool,
}

fn run_thumb_repair(app: AppHandle, db_path: PathBuf, thumbs_dir: PathBuf, repair: Arc<ThumbRepair>, scanning: Arc<AtomicBool>) {
    let mut online: HashMap<i64, (bool, Instant)> = HashMap::new();
    let mut done: Vec<i64> = Vec::new();
    let mut last_emit = Instant::now();
    let emit = |done: &mut Vec<i64>| {
        if !done.is_empty() {
            let _ = app.emit("thumbs-ready", std::mem::take(done));
        }
    };
    loop {
        let next = repair.queue.lock().ok().and_then(|mut q| q.pop_front());
        let Some(id) = next else {
            emit(&mut done);
            repair.running.store(false, Ordering::SeqCst);
            let idle = repair.queue.lock().map(|q| q.is_empty()).unwrap_or(true);
            if idle || repair.running.swap(true, Ordering::SeqCst) {
                break;
            }
            continue;
        };
        let Ok(conn) = db::init_db(&db_path) else {
            continue;
        };
        let Ok(Some(loc)) = db::get_photo_location(&conn, id) else {
            continue;
        };
        if loc.remote {
            let entry = online.get(&loc.root_id).copied();
            let is_online = match entry {
                Some((v, at)) if at.elapsed() < Duration::from_secs(30) => v,
                _ => {
                    let v = storage::probe_online(&loc.root_path);
                    online.insert(loc.root_id, (v, Instant::now()));
                    v
                }
            };
            if !is_online {
                continue;
            }
        }
        if let Ok(mut attempted) = repair.attempted.lock() {
            attempted.insert(id);
        }
        let thumb_path = thumbs_dir.join(format!("{id}.jpg"));
        if thumb_path.exists() {
            done.push(id);
        } else if let Some((w, h)) = indexer::repair_thumb(Path::new(&loc.full_path), &thumb_path) {
            let _ = db::set_photo_size_if_unknown(&conn, id, w, h);
            done.push(id);
        }
        if last_emit.elapsed() >= Duration::from_millis(500) {
            emit(&mut done);
            last_emit = Instant::now();
        }
        if scanning.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(40));
        }
    }
}

#[tauri::command(async)]
fn ensure_thumbs(app: AppHandle, state: State<AppState>, photo_ids: Vec<i64>) {
    let repair = state.thumb_repair.clone();
    if let (Ok(mut queue), Ok(attempted)) = (repair.queue.lock(), repair.attempted.lock()) {
        for id in photo_ids {
            if !attempted.contains(&id) && !queue.contains(&id) {
                queue.push_back(id);
            }
        }
    }
    if repair.running.swap(true, Ordering::SeqCst) {
        return;
    }
    let (db_path, thumbs_dir, scanning) = (state.db_path.clone(), state.thumbs_dir.clone(), state.scanning.clone());
    std::thread::spawn(move || run_thumb_repair(app, db_path, thumbs_dir, repair, scanning));
}

fn pointer_file_path(default_dir: &Path) -> PathBuf {
    default_dir.with_file_name("ch.picauri.datadir")
}

// The WebView profile already occupies default_dir at this point, so move the data files, not the directory.
fn move_library_data(from: &Path, to: &Path) -> bool {
    if fs::create_dir_all(to).is_err() {
        return false;
    }
    let moved_db = fs::rename(from.join("library.db"), to.join("library.db")).is_ok();
    if moved_db {
        for name in ["library.db-wal", "library.db-shm", "thumbs"] {
            let _ = fs::rename(from.join(name), to.join(name));
        }
    }
    moved_db
}

fn resolve_data_dir(default_dir: &Path) -> PathBuf {
    if let Ok(env_dir) = std::env::var("PICAURI_DATA_DIR").or_else(|_| std::env::var("PHOTAURI_DATA_DIR")) {
        let p = PathBuf::from(env_dir.trim());
        if !env_dir.trim().is_empty() {
            return p;
        }
    }
    let ptr = pointer_file_path(default_dir);
    if !ptr.exists() {
        for legacy in ["ch.gaston.picauri.datadir", "ch.gaston.photauri.datadir"] {
            let legacy_ptr = default_dir.with_file_name(legacy);
            if legacy_ptr.exists() && fs::rename(&legacy_ptr, &ptr).is_ok() {
                break;
            }
        }
    }
    if let Ok(raw) = fs::read_to_string(&ptr) {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if !default_dir.join("library.db").exists() {
        for legacy in ["ch.gaston.picauri", "ch.gaston.photauri", "ch.gaston.fotokiste"] {
            let legacy_dir = default_dir.with_file_name(legacy);
            if legacy_dir.join("library.db").exists() && move_library_data(&legacy_dir, default_dir) {
                break;
            }
        }
    }
    default_dir.to_path_buf()
}

fn register_root(conn: &rusqlite::Connection, path: &str, scan_mode: Option<&str>) -> rusqlite::Result<i64> {
    let existed = db::get_roots(conn)?.iter().any(|r| r.path == path);
    let root_id = db::add_or_get_root(conn, path)?;
    let explicit = scan_mode.filter(|m| matches!(*m, "always" | "once" | "never"));
    if !existed {
        let remote = storage::detect_remote(path);
        let _ = db::set_root_remote(conn, root_id, remote);
        let default_mode = if remote { "once" } else { "always" };
        let _ = db::set_root_scan_mode(conn, root_id, explicit.unwrap_or(default_mode));
    } else if let Some(mode) = explicit {
        let _ = db::set_root_scan_mode(conn, root_id, mode);
    }
    Ok(root_id)
}

fn spawn_scan(app: AppHandle, db_path: PathBuf, thumbs_dir: PathBuf, scanning: Arc<AtomicBool>, root_id: i64, root_path: String) -> bool {
    if scanning.swap(true, Ordering::SeqCst) {
        return false;
    }
    std::thread::spawn(move || {
        let _ = indexer::scan_root(&app, &db_path, &thumbs_dir, root_id, &root_path);
        scanning.store(false, Ordering::SeqCst);
    });
    true
}

#[tauri::command(async)]
fn pick_and_scan_folder(app: AppHandle, state: State<AppState>, scan_mode: Option<String>) -> Result<Option<String>, String> {
    let db_path = state.db_path.clone();
    let thumbs_dir = state.thumbs_dir.clone();
    let scanning = state.scanning.clone();
    let app_for_cb = app.clone();

    let mut builder = app.dialog().file().set_title("Select photo folder");
    if let Some(win) = app.get_webview_window("main") {
        builder = builder.set_parent(&win);
    }

    builder.pick_folder(move |folder| {
        let Some(file_path) = folder else {
            return;
        };
        let path_str = file_path.to_string();
        if let Ok(conn) = db::init_db(&db_path) {
            if let Ok(root_id) = register_root(&conn, &path_str, scan_mode.as_deref()) {
                let _ = app_for_cb.emit("roots-changed", ());
                if let Ok(settings) = db::get_app_settings(&conn) {
                    if settings.main_root_id.is_none() {
                        let _ = db::set_setting(&conn, "main_root_id", &root_id.to_string());
                    }
                }
                spawn_scan(app_for_cb, db_path, thumbs_dir, scanning, root_id, path_str);
            }
        }
    });

    Ok(None)
}

fn spawn_auto_roots_scan(
    app: AppHandle,
    db_path: PathBuf,
    thumbs_dir: PathBuf,
    scanning: Arc<AtomicBool>,
    emit_when_empty: bool,
) -> bool {
    if scanning.swap(true, Ordering::SeqCst) {
        return false;
    }
    std::thread::spawn(move || {
        if let Ok(conn) = db::init_db(&db_path) {
            if let Ok(roots) = db::get_roots_for_auto_scan(&conn) {
                if roots.is_empty() && emit_when_empty {
                    let _ = app.emit(
                        "scan-progress",
                        indexer::ScanProgress {
                            phase: "done".into(),
                            current: 0,
                            total: 0,
                            message: "No folders set to Always scan".into(),
                            ..Default::default()
                        },
                    );
                } else {
                    for r in roots {
                        let _ = indexer::scan_root(&app, &db_path, &thumbs_dir, r.id, &r.path);
                    }
                }
            }
        }
        scanning.store(false, Ordering::SeqCst);
    });
    true
}

#[tauri::command(async)]
fn rescan_all(app: AppHandle, state: State<AppState>) -> Result<bool, String> {
    Ok(spawn_auto_roots_scan(
        app,
        state.db_path.clone(),
        state.thumbs_dir.clone(),
        state.scanning.clone(),
        true,
    ))
}

#[tauri::command(async)]
fn auto_scan_on_start(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    spawn_auto_roots_scan(
        app,
        state.db_path.clone(),
        state.thumbs_dir.clone(),
        state.scanning.clone(),
        false,
    );
    Ok(())
}

#[tauri::command(async)]
fn set_root_scan_mode(state: State<AppState>, root_id: i64, scan_mode: String) -> Result<(), String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::set_root_scan_mode(&conn, root_id, &scan_mode).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn set_root_remote(state: State<AppState>, root_id: i64, remote: bool) -> Result<(), String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::set_root_remote(&conn, root_id, remote).map_err(|e| e.to_string())?;
    let roots = db::get_roots(&conn).map_err(|e| e.to_string())?;
    if let Some(root) = roots.iter().find(|r| r.id == root_id) {
        let preset = match (remote, root.scan_mode.as_str()) {
            (true, "always") => Some("once"),
            (false, "once") => Some("always"),
            _ => None,
        };
        if let Some(mode) = preset {
            db::set_root_scan_mode(&conn, root_id, mode).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[derive(serde::Serialize)]
struct RootStatus {
    root_id: i64,
    online: bool,
}

#[tauri::command(async)]
async fn check_roots(state: State<'_, AppState>) -> Result<Vec<RootStatus>, String> {
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let conn = db::init_db(&db_path).map_err(|e| e.to_string())?;
        let roots = db::get_roots(&conn).map_err(|e| e.to_string())?;
        let probes: Vec<_> = roots
            .into_iter()
            .filter(|r| r.is_remote)
            .map(|r| {
                std::thread::spawn(move || RootStatus {
                    root_id: r.id,
                    online: storage::probe_online(&r.path),
                })
            })
            .collect();
        Ok(probes.into_iter().filter_map(|p| p.join().ok()).collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command(async)]
fn remove_root(state: State<AppState>, root_id: i64) -> Result<(), String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::remove_root(&conn, root_id, &state.thumbs_dir).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn scan_single_root(app: AppHandle, state: State<AppState>, root_id: i64) -> Result<bool, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    let roots = db::get_roots(&conn).map_err(|e| e.to_string())?;
    let Some(r) = roots.into_iter().find(|r| r.id == root_id) else {
        return Ok(false);
    };
    Ok(spawn_scan(
        app,
        state.db_path.clone(),
        state.thumbs_dir.clone(),
        state.scanning.clone(),
        r.id,
        r.path,
    ))
}

#[tauri::command(async)]
fn set_main_root(state: State<AppState>, root_id: i64) -> Result<(), String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    let roots = db::get_roots(&conn).map_err(|e| e.to_string())?;
    if !roots.iter().any(|r| r.id == root_id) {
        return Err("Folder not found".into());
    }
    db::set_setting(&conn, "main_root_id", &root_id.to_string()).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn set_import_pattern(state: State<AppState>, pattern: String) -> Result<String, String> {
    let clean = pattern.trim();
    let final_pat = if clean.is_empty() {
        "{yyyy}/{yyyy}-{MM}".to_string()
    } else {
        clean.to_string()
    };
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::set_setting(&conn, "import_pattern", &final_pat).map_err(|e| e.to_string())?;
    Ok(final_pat)
}

#[tauri::command(async)]
fn import_from_folder(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    let settings = db::get_app_settings(&conn).map_err(|e| e.to_string())?;
    let Some(main_id) = settings.main_root_id else {
        return Err("Please set a Main Photo Library folder in Settings first.".into());
    };
    let roots = db::get_roots(&conn).map_err(|e| e.to_string())?;
    let Some(main_root) = roots.into_iter().find(|r| r.id == main_id) else {
        return Err("Main Photo Library folder not found. Please pick one in Settings.".into());
    };
    let import_pattern = settings.import_pattern;

    let db_path = state.db_path.clone();
    let thumbs_dir = state.thumbs_dir.clone();
    let scanning = state.scanning.clone();
    let app_for_cb = app.clone();

    let mut builder = app
        .dialog()
        .file()
        .set_title("Select folder to import into Photo Library");
    if let Some(win) = app.get_webview_window("main") {
        builder = builder.set_parent(&win);
    }

    builder.pick_folder(move |folder| {
        let Some(file_path) = folder else {
            return;
        };
        let source_path = PathBuf::from(file_path.to_string());
        if scanning.swap(true, Ordering::SeqCst) {
            let _ = app_for_cb.emit(
                "scan-progress",
                indexer::ScanProgress {
                    phase: "done".into(),
                    current: 0,
                    total: 0,
                    message: "Another scan or import is already in progress.".into(),
                    ..Default::default()
                },
            );
            return;
        }
        std::thread::spawn(move || {
            let res = indexer::import_folder_with_progress(
                &db_path,
                &thumbs_dir,
                main_root.id,
                &main_root.path,
                &source_path,
                &import_pattern,
                &|p| {
                    let _ = app_for_cb.emit("scan-progress", p);
                },
            );
            match res {
                Ok((imported, skipped)) => {
                    let _ = app_for_cb.emit(
                        "scan-progress",
                        indexer::ScanProgress {
                            phase: "done".into(),
                            current: imported,
                            total: imported + skipped,
                            message: format!(
                                "Import finished: {} copied, {} duplicate{} skipped",
                                imported,
                                skipped,
                                if skipped == 1 { "" } else { "s" }
                            ),
                            ..Default::default()
                        },
                    );
                }
                Err(err) => {
                    let _ = app_for_cb.emit(
                        "scan-progress",
                        indexer::ScanProgress {
                            phase: "done".into(),
                            current: 0,
                            total: 0,
                            message: format!("Import error: {}", err),
                            ..Default::default()
                        },
                    );
                }
            }
            scanning.store(false, Ordering::SeqCst);
        });
    });

    Ok(())
}

#[tauri::command(async)]
async fn get_sidebar_tree(state: State<'_, AppState>) -> Result<SidebarTree, String> {
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let conn = db::open_db(&db_path).map_err(|e| e.to_string())?;
        db::get_sidebar_tree(&conn).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command(async)]
async fn get_photos(state: State<'_, AppState>, filter: PhotoFilter) -> Result<Vec<PhotoItem>, String> {
    let db_path = state.db_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let conn = db::open_db(&db_path).map_err(|e| e.to_string())?;
        db::get_photos(&conn, &filter).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command(async)]
fn toggle_favorite(state: State<AppState>, photo_id: i64) -> Result<bool, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::toggle_favorite(&conn, photo_id).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn add_photo_tag(state: State<AppState>, photo_id: i64, tag_name: String) -> Result<Vec<String>, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::add_photo_tag(&conn, photo_id, &tag_name).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn remove_photo_tag(state: State<AppState>, photo_id: i64, tag_name: String) -> Result<Vec<String>, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::remove_photo_tag(&conn, photo_id, &tag_name).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn set_white_balance(
    state: State<AppState>,
    photo_id: i64,
    wb_r: f64,
    wb_g: f64,
    wb_b: f64,
) -> Result<(), String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::set_white_balance(&conn, photo_id, wb_r, wb_g, wb_b).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn set_photo_caption(state: State<AppState>, photo_id: i64, caption: String) -> Result<(), String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::set_photo_caption(&conn, photo_id, &caption).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn sync_photo_metadata(state: State<AppState>, photo_id: i64) -> Result<Option<db::SyncedMeta>, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    if db::is_meta_synced(&conn, photo_id).map_err(|e| e.to_string())? {
        return Ok(None);
    }
    let Some(loc) = db::get_photo_location(&conn, photo_id).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    let Some(meta) = indexer::read_photo_meta(Path::new(&loc.full_path)) else {
        return Ok(None);
    };
    db::apply_embedded_meta(&conn, photo_id, &meta.caption, &meta.keywords, meta.is_favorite())
        .map(Some)
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn set_photos_hidden(state: State<AppState>, photo_ids: Vec<i64>, hidden: bool) -> Result<usize, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::set_photos_hidden(&conn, &photo_ids, hidden).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn set_folder_hidden(app: AppHandle, state: State<AppState>, folder_rel: String, hidden: bool) -> Result<usize, String> {
    let mut conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    let changed = db::set_folder_hidden(&mut conn, &folder_rel, hidden).map_err(|e| e.to_string())?;
    if !hidden {
        spawn_auto_roots_scan(app, state.db_path.clone(), state.thumbs_dir.clone(), state.scanning.clone(), false);
    }
    Ok(changed)
}

#[tauri::command(async)]
fn list_hidden_folders(state: State<AppState>) -> Result<Vec<db::HiddenFolder>, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::list_hidden_folders(&conn).map_err(|e| e.to_string())
}

fn restore_original_sync(
    db_path: &Path,
    thumbs_dir: &Path,
    photo_id: i64,
) -> Result<(), String> {
    let conn = db::init_db(db_path).map_err(|e| e.to_string())?;
    let Some(full_path_str) = db::get_photo_full_path(&conn, photo_id).map_err(|e| e.to_string())? else {
        return Err("Photo not found".into());
    };
    let full_path = Path::new(&full_path_str);
    let parent = full_path.parent().ok_or("Missing parent folder")?;
    let filename = full_path.file_name().ok_or("Missing filename")?;
    let orig_dir = parent.join(".picasaoriginals");
    let backup_path = orig_dir.join(filename);
    if !backup_path.exists() {
        return Err("No original found in .picasaoriginals".into());
    }

    fs::copy(&backup_path, full_path).map_err(|e| format!("Restore failed: {e}"))?;
    let _ = fs::remove_file(&backup_path);
    if let Ok(mut entries) = fs::read_dir(&orig_dir) {
        if entries.next().is_none() {
            let _ = fs::remove_dir(&orig_dir);
        }
    }

    let thumb_path = thumbs_dir.join(format!("{photo_id}.jpg"));
    let _ = indexer::rebuild_thumb_for_path(full_path, &thumb_path);

    let ori = indexer::read_orientation(full_path);
    let (rw, rh) = image::image_dimensions(full_path).unwrap_or((0, 0));
    let (w, h) = if (5..=8).contains(&ori) {
        (rh as i64, rw as i64)
    } else {
        (rw as i64, rh as i64)
    };
    let meta = fs::metadata(full_path).map_err(|e| e.to_string())?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let size = meta.len() as i64;
    let qhash = indexer::compute_quick_hash(full_path, size.max(0) as u64);
    db::mark_photo_saved(&conn, photo_id, false, mtime, size, w, h, &qhash)
        .map_err(|e| e.to_string())?;

    Ok(())
}

#[tauri::command(async)]
async fn save_photo_edits(
    state: State<'_, AppState>,
    photo_id: i64,
    wb_r: f64,
    wb_g: f64,
    wb_b: f64,
) -> Result<String, String> {
    let db_path = state.db_path.clone();
    let thumbs_dir = state.thumbs_dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let is_neutral = (wb_r - 1.0).abs() <= 0.005
            && (wb_g - 1.0).abs() <= 0.005
            && (wb_b - 1.0).abs() <= 0.005;

        let conn = db::init_db(&db_path).map_err(|e| e.to_string())?;
        let Some(full_path_str) = db::get_photo_full_path(&conn, photo_id).map_err(|e| e.to_string())? else {
            return Err("Photo not found".into());
        };
        let full_path = Path::new(&full_path_str);
        let parent = full_path.parent().ok_or("Missing parent folder")?;
        let filename = full_path.file_name().ok_or("Missing filename")?;

        let orig_dir = parent.join(".picasaoriginals");
        let backup_path = orig_dir.join(filename);

        if is_neutral {
            if backup_path.exists() {
                drop(conn);
                restore_original_sync(&db_path, &thumbs_dir, photo_id)?;
                return Ok("reverted".to_string());
            }
            return Ok("noop".to_string());
        }

        if !backup_path.exists() {
            fs::create_dir_all(&orig_dir).map_err(|e| format!("Backup folder failed: {e}"))?;
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x08000000;
                let _ = std::process::Command::new("attrib")
                    .args(["+h", &orig_dir.to_string_lossy()])
                    .creation_flags(CREATE_NO_WINDOW)
                    .output();
            }
            fs::copy(full_path, &backup_path).map_err(|e| format!("Saving original failed: {e}"))?;
        }

        let orientation = indexer::read_orientation(&backup_path);
        let dyn_img = image::open(&backup_path).map_err(|e| e.to_string())?;
        let oriented = indexer::apply_orientation(dyn_img, orientation);
        let mut rgb = oriented.to_rgb8();

        let rg = wb_r.clamp(0.4, 2.5);
        let gg = wb_g.clamp(0.4, 2.5);
        let bg = wb_b.clamp(0.4, 2.5);
        for px in rgb.pixels_mut() {
            px[0] = ((px[0] as f64) * rg).round().clamp(0.0, 255.0) as u8;
            px[1] = ((px[1] as f64) * gg).round().clamp(0.0, 255.0) as u8;
            px[2] = ((px[2] as f64) * bg).round().clamp(0.0, 255.0) as u8;
        }

        let (w, h) = rgb.dimensions();
        let tmp_path = parent.join(format!(".picauri_tmp_{}.jpg", photo_id));
        {
            let out_file = fs::File::create(&tmp_path).map_err(|e| format!("Write failed: {e}"))?;
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(out_file, 92);
            enc.encode_image(&rgb).map_err(|e| e.to_string())?;
        }
        fs::rename(&tmp_path, full_path).map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            format!("Overwrite failed: {e}")
        })?;

        let thumb_path = thumbs_dir.join(format!("{photo_id}.jpg"));
        let _ = indexer::write_thumb_from_rgb(&rgb, &thumb_path);

        let meta = fs::metadata(full_path).map_err(|e| e.to_string())?;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let size = meta.len() as i64;
        let qhash = indexer::compute_quick_hash(full_path, size.max(0) as u64);
        db::mark_photo_saved(&conn, photo_id, true, mtime, size, w as i64, h as i64, &qhash)
            .map_err(|e| e.to_string())?;

        Ok("saved".to_string())
    })
    .await
    .map_err(|e| format!("Save task failed: {e}"))?
}

#[tauri::command(async)]
async fn revert_photo_edits(state: State<'_, AppState>, photo_id: i64) -> Result<(), String> {
    let db_path = state.db_path.clone();
    let thumbs_dir = state.thumbs_dir.clone();
    tauri::async_runtime::spawn_blocking(move || restore_original_sync(&db_path, &thumbs_dir, photo_id))
        .await
        .map_err(|e| format!("Revert task failed: {e}"))?
}

#[tauri::command(async)]
fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command(async)]
fn open_project_page(path: Option<String>) -> Result<(), String> {
    let suffix = path.unwrap_or_default();
    if suffix.contains(|c: char| !(c.is_ascii_alphanumeric() || "/-._".contains(c))) {
        return Err("Invalid link".into());
    }
    let url = format!("https://github.com/brauchlik/picauri{suffix}");
    std::process::Command::new("explorer.exe")
        .arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn get_data_dir(state: State<AppState>) -> String {
    state.data_dir.to_string_lossy().to_string()
}

#[tauri::command(async)]
fn pick_data_dir(app: AppHandle, state: State<AppState>) -> Result<Option<String>, String> {
    let mut builder = app.dialog().file().set_title("Select shared database folder");
    if let Some(win) = app.get_webview_window("main") {
        builder = builder.set_parent(&win);
    }
    let Some(chosen) = builder.blocking_pick_folder() else {
        return Ok(None);
    };
    let chosen_str = chosen.to_string();
    let default_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let ptr = pointer_file_path(&default_dir);
    fs::write(&ptr, &chosen_str).map_err(|e| e.to_string())?;

    // Seed empty target folder with current DB if no DB exists there yet
    let target_path = PathBuf::from(&chosen_str);
    let _ = fs::create_dir_all(&target_path);
    if !target_path.join("library.db").exists() && state.db_path.exists() {
        let _ = fs::copy(&state.db_path, target_path.join("library.db"));
    }
    Ok(Some(chosen_str))
}

#[tauri::command(async)]
fn reset_data_dir(app: AppHandle) -> Result<(), String> {
    let default_dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let ptr = pointer_file_path(&default_dir);
    if ptr.exists() {
        fs::remove_file(&ptr).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command(async)]
fn create_album(state: State<AppState>, name: String) -> Result<db::AlbumCount, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::create_album(&conn, &name).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn update_album_meta(
    state: State<AppState>,
    album_id: i64,
    name: String,
    album_date: String,
    location: String,
    description: String,
) -> Result<db::AlbumCount, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::update_album_meta(&conn, album_id, &name, &album_date, &location, &description)
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn set_album_cover(
    state: State<AppState>,
    album_id: i64,
    photo_id: Option<i64>,
) -> Result<db::AlbumCount, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::set_album_cover(&conn, album_id, photo_id).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn delete_album(state: State<AppState>, album_id: i64) -> Result<(), String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::delete_album(&conn, album_id).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn add_photos_to_album(state: State<AppState>, album_id: i64, photo_ids: Vec<i64>) -> Result<usize, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::add_photos_to_album(&conn, album_id, &photo_ids).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn remove_photos_from_album(state: State<AppState>, album_id: i64, photo_ids: Vec<i64>) -> Result<usize, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::remove_photos_from_album(&conn, album_id, &photo_ids).map_err(|e| e.to_string())
}

#[derive(serde::Serialize)]
struct PhotoProperties {
    full_path: String,
    mtime: i64,
    exif: indexer::ExifDetails,
}

#[tauri::command(async)]
fn get_photo_properties(state: State<AppState>, photo_id: i64) -> Result<PhotoProperties, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    let Some(meta) = db::get_photo_db_meta(&conn, photo_id).map_err(|e| e.to_string())? else {
        return Err("Photo not found".into());
    };
    let exif = indexer::read_exif_details(Path::new(&meta.full_path));
    Ok(PhotoProperties {
        full_path: meta.full_path,
        mtime: meta.mtime,
        exif,
    })
}

#[derive(serde::Serialize)]
struct UpdateInfo {
    current_version: String,
    latest_version: String,
    has_update: bool,
    release_url: String,
    download_url: Option<String>,
    notes: String,
}

fn parse_semver(tag: &str) -> Option<(u64, u64, u64)> {
    let clean = tag.trim().trim_start_matches(['v', 'V']);
    let core = clean.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let maj = parts.next()?.parse::<u64>().ok()?;
    let min = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let pat = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((maj, min, pat))
}

fn silent_curl_command() -> std::process::Command {
    let mut cmd = std::process::Command::new("curl.exe");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[derive(serde::Serialize, Clone)]
struct PicasaImportDone {
    report: Option<picasa::PicasaImportReport>,
    error: Option<String>,
}

#[tauri::command(async)]
async fn picasa_pick_and_discover(app: AppHandle, state: State<'_, AppState>) -> Result<Option<picasa::PicasaDiscovery>, String> {
    let mut builder = app
        .dialog()
        .file()
        .set_title("Select Picasa database folder (Picasa2 or db3)");
    if let Some(win) = app.get_webview_window("main") {
        builder = builder.set_parent(&win);
    }
    #[cfg(target_os = "windows")]
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        let candidate = PathBuf::from(local_app).join("Google").join("Picasa2");
        if candidate.is_dir() {
            builder = builder.set_directory(candidate);
        }
    }
    let Some(chosen) = builder.blocking_pick_folder() else {
        return Ok(None);
    };
    let chosen_path = PathBuf::from(chosen.to_string());
    let db_path = state.db_path.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let conn = db::init_db(&db_path).map_err(|e| e.to_string())?;
        let roots: Vec<String> = db::get_roots(&conn)
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|r| r.path)
            .collect();
        picasa::discover_folders(&chosen_path, &roots).map(Some)
    })
    .await
    .map_err(|e| format!("Picasa scan failed: {e}"))?
}

#[tauri::command(async)]
fn picasa_run_import(
    app: AppHandle,
    state: State<AppState>,
    picasa_dir: String,
    folders: Vec<String>,
    scan_mode: String,
) -> Result<(), String> {
    let db_path = state.db_path.clone();
    let thumbs_dir = state.thumbs_dir.clone();
    let scanning = state.scanning.clone();
    let has_folders = !folders.is_empty();
    if has_folders && scanning.swap(true, Ordering::SeqCst) {
        return Err("A scan is already running. Try again when it has finished.".into());
    }

    std::thread::spawn(move || {
        let run = || -> Result<picasa::PicasaImportReport, String> {
            let mut to_scan: Vec<(i64, String)> = Vec::new();
            {
                let conn = db::init_db(&db_path).map_err(|e| e.to_string())?;
                let settings = db::get_app_settings(&conn).map_err(|e| e.to_string())?;
                let mut main_missing = settings.main_root_id.is_none();
                for folder in &folders {
                    let root_id = register_root(&conn, folder, Some(&scan_mode)).map_err(|e| e.to_string())?;
                    let _ = app.emit("roots-changed", ());
                    if main_missing {
                        let _ = db::set_setting(&conn, "main_root_id", &root_id.to_string());
                        main_missing = false;
                    }
                    to_scan.push((root_id, folder.clone()));
                }
            }
            for (root_id, path) in &to_scan {
                let _ = indexer::scan_root(&app, &db_path, &thumbs_dir, *root_id, path);
            }
            let mut conn = db::init_db(&db_path).map_err(|e| e.to_string())?;
            picasa::import_picasa_db(&mut conn, Path::new(&picasa_dir))
        };
        let outcome = run();
        if has_folders {
            scanning.store(false, Ordering::SeqCst);
        }
        let payload = match outcome {
            Ok(report) => PicasaImportDone { report: Some(report), error: None },
            Err(error) => PicasaImportDone { report: None, error: Some(error) },
        };
        let _ = app.emit("picasa-import-done", payload);
    });
    Ok(())
}

#[tauri::command(async)]
async fn check_for_update() -> Result<UpdateInfo, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let current = env!("CARGO_PKG_VERSION").to_string();
        let out = silent_curl_command()
            .args([
                "-fsSL",
                "-A",
                "Picauri-Updater",
                "--connect-timeout",
                "5",
                "--max-time",
                "12",
                "https://api.github.com/repos/brauchlik/picauri/releases/latest",
            ])
            .output()
            .map_err(|e| format!("Update check failed: {e}"))?;

        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if stderr.is_empty() {
                "Could not reach GitHub Releases".into()
            } else {
                stderr
            });
        }

        let json: serde_json::Value =
            serde_json::from_slice(&out.stdout).map_err(|e| format!("Invalid response: {e}"))?;
        let tag_name = json["tag_name"].as_str().unwrap_or("").trim().to_string();
        let latest = tag_name.trim_start_matches(['v', 'V']).to_string();
        let release_url = json["html_url"]
            .as_str()
            .unwrap_or("https://github.com/brauchlik/picauri/releases")
            .to_string();
        let notes = json["body"].as_str().unwrap_or("").trim().to_string();

        let download_url = json["assets"]
            .as_array()
            .and_then(|arr| {
                arr.iter().find_map(|a| {
                    let name = a["name"].as_str()?;
                    if name.eq_ignore_ascii_case("picauri.exe") {
                        a["browser_download_url"].as_str().map(|s| s.to_string())
                    } else {
                        None
                    }
                })
            });

        let has_update = match (parse_semver(&current), parse_semver(&tag_name)) {
            (Some(cur_v), Some(lat_v)) => lat_v > cur_v && download_url.is_some(),
            _ => false,
        };

        Ok(UpdateInfo {
            current_version: current,
            latest_version: if latest.is_empty() {
                tag_name
            } else {
                latest
            },
            has_update,
            release_url,
            download_url,
            notes,
        })
    })
    .await
    .map_err(|e| format!("Update check failed: {e}"))?
}

#[tauri::command(async)]
async fn install_update(app: AppHandle, download_url: String) -> Result<(), String> {
    let allowed = download_url.starts_with("https://github.com/brauchlik/picauri/")
        || download_url.starts_with("https://objects.githubusercontent.com/");
    if !allowed {
        return Err("Refusing update from unexpected host.".into());
    }

    let cur_exe = tauri::async_runtime::spawn_blocking(move || -> Result<PathBuf, String> {
        let cur_exe = std::env::current_exe().map_err(|e| format!("Exe path error: {e}"))?;
        let tmp_exe = cur_exe.with_extension("exe.new");
        let old_exe = cur_exe.with_extension("exe.old");
        let _ = fs::remove_file(&tmp_exe);

        let out = silent_curl_command()
            .args([
                "-fSL",
                "-A",
                "Picauri-Updater",
                "--connect-timeout",
                "10",
                "--max-time",
                "120",
                "-o",
            ])
            .arg(&tmp_exe)
            .arg(&download_url)
            .output()
            .map_err(|e| format!("Download failed: {e}"))?;

        if !out.status.success() {
            let _ = fs::remove_file(&tmp_exe);
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if stderr.is_empty() {
                "Download failed".into()
            } else {
                stderr
            });
        }

        // Verify downloaded binary is a real PE executable (> 1 MB, starts with MZ)
        let meta = fs::metadata(&tmp_exe).map_err(|e| format!("Verify failed: {e}"))?;
        if meta.len() < 1_000_000 {
            let _ = fs::remove_file(&tmp_exe);
            return Err("Downloaded update looks incomplete.".into());
        }
        let mut hdr = [0u8; 2];
        if let Ok(mut f) = fs::File::open(&tmp_exe) {
            use std::io::Read;
            let _ = f.read_exact(&mut hdr);
        }
        if &hdr != b"MZ" {
            let _ = fs::remove_file(&tmp_exe);
            return Err("Downloaded file is not a valid Windows executable.".into());
        }

        let _ = fs::remove_file(&old_exe);
        fs::rename(&cur_exe, &old_exe).map_err(|e| {
            let _ = fs::remove_file(&tmp_exe);
            format!("Could not stage current executable: {e}")
        })?;

        if let Err(e) = fs::rename(&tmp_exe, &cur_exe) {
            let _ = fs::rename(&old_exe, &cur_exe);
            let _ = fs::remove_file(&tmp_exe);
            return Err(format!("Could not install update: {e}"));
        }

        std::process::Command::new(&cur_exe)
            .spawn()
            .map_err(|e| format!("Updated, but relaunch failed: {e}"))?;

        Ok(cur_exe)
    })
    .await
    .map_err(|e| format!("Update failed: {e}"))??;

    let _ = cur_exe;
    app.exit(0);
    Ok(())
}

#[tauri::command(async)]
fn get_photo_path(state: State<AppState>, photo_id: i64) -> Result<String, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    db::get_photo_full_path(&conn, photo_id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "Photo not found".to_string())
}

#[cfg(windows)]
fn move_to_recycle_bin(path: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW,
    };
    let mut from: Vec<u16> = path.as_os_str().encode_wide().collect();
    from.extend([0, 0]);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: std::ptr::null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: std::ptr::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as _,
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: std::ptr::null(),
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.fAnyOperationsAborted != 0 {
        return Err(format!("Windows could not delete the file (code {code:#x})"));
    }
    Ok(())
}

#[cfg(not(windows))]
fn move_to_recycle_bin(_path: &Path) -> Result<(), String> {
    Err("Deleting photos is only supported on Windows".into())
}

#[derive(serde::Serialize)]
struct DeleteResult {
    deleted: Vec<i64>,
    failed: usize,
    message: String,
}

/// Asks before anything happens. Network shares have no Recycle Bin, so the warning says when a delete is final.
#[tauri::command(async)]
fn delete_photos(app: AppHandle, state: State<AppState>, photo_ids: Vec<i64>) -> Result<DeleteResult, String> {
    use tauri_plugin_dialog::{MessageDialogButtons, MessageDialogKind};
    let mut conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    let mut items = Vec::new();
    for id in photo_ids {
        if let Some(loc) = db::get_photo_location(&conn, id).map_err(|e| e.to_string())? {
            items.push((id, loc));
        }
    }
    let nothing = |message: &str| DeleteResult { deleted: Vec::new(), failed: 0, message: message.to_string() };
    if items.is_empty() {
        return Ok(nothing("Photo not found"));
    }
    for (_, loc) in items.iter().filter(|(_, l)| l.remote) {
        if !storage::probe_online(&loc.root_path) {
            return Err(format!("{} is offline - nothing deleted", loc.root_path));
        }
    }

    let remote = items.iter().filter(|(_, l)| l.remote).count();
    let what = match items.as_slice() {
        [(_, loc)] => format!("\"{}\"", Path::new(&loc.full_path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()),
        many => format!("{} photos", many.len()),
    };
    let text = if remote == 0 {
        format!("Really delete {what}?

It is moved to the Windows Recycle Bin.")
    } else {
        format!("Really delete {what}?

Network folders have no Recycle Bin: {} on the network will be deleted for good.", if remote == 1 { "this photo" } else { "these photos" })
    };
    let confirmed = app
        .dialog()
        .message(text)
        .title("Delete photo")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom("Delete".into(), "Cancel".into()))
        .blocking_show();
    if !confirmed {
        return Ok(nothing(""));
    }

    let (mut gone, mut failed, mut last_error) = (Vec::new(), 0usize, String::new());
    for (id, loc) in &items {
        let path = Path::new(&loc.full_path);
        match if path.exists() { move_to_recycle_bin(path) } else { Ok(()) } {
            Ok(()) => gone.push(*id),
            Err(e) => {
                failed += 1;
                last_error = e;
            }
        }
    }
    let deleted = db::delete_photos(&mut conn, &gone, &state.thumbs_dir).map_err(|e| e.to_string())?;
    let message = if failed == 0 { String::new() } else { format!("{failed} could not be deleted: {last_error}") };
    Ok(DeleteResult { deleted, failed, message })
}

/// Rescans one folder with its subfolders. Returns false while another scan is running.
#[tauri::command(async)]
fn scan_folder(app: AppHandle, state: State<AppState>, folder_rel: String) -> Result<bool, String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    let with_folder = db::roots_with_folder(&conn, &folder_rel).map_err(|e| e.to_string())?;
    let mut targets: Vec<(i64, String, Option<PathBuf>)> = Vec::new();
    for root in db::get_roots(&conn).map_err(|e| e.to_string())? {
        let dir = folder_rel.split('/').fold(PathBuf::from(&root.path), |p, part| p.join(part));
        let root_name = Path::new(&root.path).file_name().map(|n| n.to_string_lossy().to_string());
        if with_folder.contains(&root.id) && dir.is_dir() {
            targets.push((root.id, root.path, Some(dir)));
        } else if root_name.as_deref() == Some(folder_rel.as_str()) {
            targets.push((root.id, root.path, None));
        }
    }
    if targets.is_empty() {
        return Err(format!("Folder \"{folder_rel}\" was not found on disk"));
    }
    if state.scanning.swap(true, Ordering::SeqCst) {
        return Ok(false);
    }
    let (db_path, thumbs_dir, scanning) = (state.db_path.clone(), state.thumbs_dir.clone(), state.scanning.clone());
    std::thread::spawn(move || {
        for (root_id, root_path, dir) in targets {
            let _ = match dir {
                Some(d) => indexer::scan_folder(&app, &db_path, &thumbs_dir, root_id, &root_path, &d),
                None => indexer::scan_root(&app, &db_path, &thumbs_dir, root_id, &root_path),
            };
        }
        scanning.store(false, Ordering::SeqCst);
    });
    Ok(true)
}

#[tauri::command(async)]
fn reveal_in_explorer(state: State<AppState>, photo_id: i64) -> Result<(), String> {
    let conn = db::init_db(&state.db_path).map_err(|e| e.to_string())?;
    let Some(full_path) = db::get_photo_full_path(&conn, photo_id).map_err(|e| e.to_string())? else {
        return Err("Photo not found".into());
    };
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .args(["/select,", &full_path])
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn mime_for_path(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else {
        "image/jpeg"
    }
}

fn photo_response(state: &AppState, path: &str) -> Response<Vec<u8>> {
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    if parts.len() == 2 {
        if let Ok(id) = parts[1].parse::<i64>() {
            if parts[0] == "thumb" {
                if let Ok(bytes) = fs::read(state.thumbs_dir.join(format!("{}.jpg", id))) {
                    return Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, "image/jpeg")
                        .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                        .header(header::CACHE_CONTROL, "max-age=86400")
                        .body(bytes)
                        .unwrap();
                }
            } else if parts[0] == "full" {
                if let Ok(conn) = db::init_db(&state.db_path) {
                    if let Ok(Some(full_path)) = db::get_photo_full_path(&conn, id) {
                        if let Ok(bytes) = fs::read(&full_path) {
                            return Response::builder()
                                .status(StatusCode::OK)
                                .header(header::CONTENT_TYPE, mime_for_path(&full_path))
                                .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*")
                                .header(header::CACHE_CONTROL, "no-cache")
                                .body(bytes)
                                .unwrap();
                        }
                    }
                }
            }
        }
    }
    Response::builder().status(StatusCode::NOT_FOUND).body(Vec::new()).unwrap()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            if let Ok(cur_exe) = std::env::current_exe() {
                let _ = fs::remove_file(cur_exe.with_extension("exe.old"));
            }
            let default_dir = app.path().app_local_data_dir()?;
            let data_dir = resolve_data_dir(&default_dir);
            fs::create_dir_all(&data_dir)?;
            let thumbs_dir = data_dir.join("thumbs");
            fs::create_dir_all(&thumbs_dir)?;
            let db_path = data_dir.join("library.db");
            let _ = db::init_db(&db_path)?;

            app.manage(AppState {
                data_dir,
                db_path,
                thumbs_dir,
                scanning: Arc::new(AtomicBool::new(false)),
                thumb_repair: Arc::default(),
            });
            if let Some(win) = app.get_webview_window("main") {
                window_state::restore(&win, &default_dir.join("window-state.json"));
                if let Ok(img) = image::load_from_memory(include_bytes!("../icons/128x128.png")) {
                    let rgba = img.to_rgba8();
                    let (w, h) = rgba.dimensions();
                    let _ = win.set_icon(tauri::image::Image::new_owned(rgba.into_raw(), w, h));
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if matches!(event, tauri::WindowEvent::CloseRequested { .. }) {
                let app = window.app_handle();
                if let (Some(win), Ok(dir)) = (app.get_webview_window(window.label()), app.path().app_local_data_dir()) {
                    window_state::save(&win, &dir.join("window-state.json"));
                }
            }
        })
        .register_asynchronous_uri_scheme_protocol("photo", |ctx, request, responder| {
            // Reading a photo from a slow share must never block the UI thread.
            let app = ctx.app_handle().clone();
            let path = request.uri().path().to_string();
            std::thread::spawn(move || responder.respond(photo_response(&app.state::<AppState>(), &path)));
        })
        .invoke_handler(tauri::generate_handler![
            pick_and_scan_folder,
            rescan_all,
            auto_scan_on_start,
            set_root_scan_mode,
            set_root_remote,
            check_roots,
            remove_root,
            scan_single_root,
            set_main_root,
            set_import_pattern,
            import_from_folder,
            get_sidebar_tree,
            get_photos,
            toggle_favorite,
            set_photos_hidden,
            set_folder_hidden,
            list_hidden_folders,
            ensure_thumbs,
            set_photo_caption,
            sync_photo_metadata,
            get_photo_path,
            delete_photos,
            scan_folder,
            add_photo_tag,
            remove_photo_tag,
            set_white_balance,
            save_photo_edits,
            revert_photo_edits,
            get_data_dir,
            app_version,
            open_project_page,
            pick_data_dir,
            reset_data_dir,
            create_album,
            update_album_meta,
            set_album_cover,
            delete_album,
            add_photos_to_album,
            remove_photos_from_album,
            get_photo_properties,
            picasa_pick_and_discover,
            picasa_run_import,
            check_for_update,
            install_update,
            reveal_in_explorer
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {

    #[cfg(windows)]
    #[test]
    fn move_to_recycle_bin_takes_the_file_away() {
        let dir = std::env::temp_dir().join("picauri_recycle_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("weg.jpg");
        std::fs::write(&file, b"tiny").unwrap();
        super::move_to_recycle_bin(&file).unwrap();
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
    use super::parse_semver;

    #[test]
    fn semver_comparison_handles_v_prefix() {
        assert!(parse_semver("v0.2.0").unwrap() > parse_semver("0.1.0").unwrap());
        assert!(parse_semver("0.1.0").unwrap() == parse_semver("v0.1.0").unwrap());
        assert!(parse_semver("v0.10.0").unwrap() > parse_semver("v0.2.9").unwrap());
    }
}
