use rusqlite::{params, Connection, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

#[derive(Debug, Serialize, Clone)]
pub struct RootFolder {
    pub id: i64,
    pub path: String,
    pub scan_mode: String,
    pub scan_incomplete: bool,
    pub photo_count: i64,
    pub is_remote: bool,
}

#[derive(Debug, Serialize, Clone)]
pub struct MonthCount {
    pub month: i32,
    pub count: i64,
    pub cover_photo_id: Option<i64>,
}

#[derive(Debug, Serialize, Clone)]
pub struct YearCount {
    pub year: i32,
    pub count: i64,
    pub months: Vec<MonthCount>,
}

#[derive(Debug, Serialize, Clone)]
pub struct FolderCount {
    pub folder_rel: String,
    pub count: i64,
    pub cover_photo_id: Option<i64>,
    pub root_ids: Vec<i64>,
}

#[derive(Debug, Serialize, Clone)]
pub struct TagCount {
    pub name: String,
    pub count: i64,
}

#[derive(Debug, Serialize, Clone)]
pub struct AlbumCount {
    pub id: i64,
    pub name: String,
    pub album_date: String,
    pub location: String,
    pub description: String,
    pub cover_photo_id: Option<i64>,
    pub count: i64,
}

#[derive(Debug, Serialize, Clone)]
pub struct AppSettings {
    pub main_root_id: Option<i64>,
    pub import_pattern: String,
}

#[derive(Debug, Serialize, Clone)]
pub struct SidebarTree {
    pub total: i64,
    pub favorites: i64,
    pub hidden: i64,
    pub roots: Vec<RootFolder>,
    pub years: Vec<YearCount>,
    pub folders: Vec<FolderCount>,
    pub tags: Vec<TagCount>,
    pub albums: Vec<AlbumCount>,
    pub settings: AppSettings,
}

#[derive(Debug, Serialize, Clone)]
pub struct PhotoItem {
    pub id: i64,
    pub root_id: i64,
    pub filename: String,
    pub folder_rel: String,
    pub taken_at: String,
    pub year: i32,
    pub month: i32,
    pub size: i64,
    pub is_favorite: bool,
    pub is_hidden: bool,
    pub has_original: bool,
    pub caption: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub width: i64,
    pub height: i64,
    pub wb_r: f64,
    pub wb_g: f64,
    pub wb_b: f64,
    pub tags: Vec<String>,
    pub meta_synced: bool,
}

#[derive(Debug, Deserialize)]
pub struct PhotoFilter {
    pub year: Option<i32>,
    pub month: Option<i32>,
    pub folder_rel: Option<String>,
    pub search: Option<String>,
    pub favorites_only: Option<bool>,
    pub hidden_only: Option<bool>,
    pub tag: Option<String>,
    pub album_id: Option<i64>,
    pub sort_asc: Option<bool>,
    pub direct_only: Option<bool>,
}

fn ensure_table_columns(conn: &Connection, table: &str, migrations: &[(&str, &str)]) -> Result<()> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let cols: HashSet<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<Result<HashSet<_>>>()?;

    for &(col, ddl) in migrations {
        if !cols.contains(col) {
            conn.execute(ddl, [])?;
        }
    }
    Ok(())
}

pub fn open_db(db_path: &Path) -> Result<Connection> {
    let conn = Connection::open(db_path)?;
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA foreign_keys = ON;",
    )?;
    Ok(conn)
}

pub fn init_db(db_path: &Path) -> Result<Connection> {
    let conn = Connection::open(db_path)?;
    conn.execute_batch(
        "PRAGMA busy_timeout = 5000;
         PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         CREATE TABLE IF NOT EXISTS roots (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             path TEXT NOT NULL UNIQUE,
             added_at INTEGER NOT NULL,
             scan_mode TEXT NOT NULL DEFAULT 'always',
             scan_incomplete INTEGER NOT NULL DEFAULT 0,
             is_remote INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS settings (
             key TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS photos (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             root_id INTEGER NOT NULL,
             full_path TEXT NOT NULL UNIQUE,
             folder_rel TEXT NOT NULL,
             filename TEXT NOT NULL,
             mtime INTEGER NOT NULL,
             size INTEGER NOT NULL,
             taken_at TEXT NOT NULL,
             year INTEGER NOT NULL,
             month INTEGER NOT NULL,
             is_favorite INTEGER NOT NULL DEFAULT 0,
             is_hidden INTEGER NOT NULL DEFAULT 0,
             has_original INTEGER NOT NULL DEFAULT 0,
             caption TEXT NOT NULL DEFAULT '',
             lat REAL,
             lon REAL,
             width INTEGER NOT NULL DEFAULT 0,
             height INTEGER NOT NULL DEFAULT 0,
             wb_r REAL NOT NULL DEFAULT 1.0,
             wb_g REAL NOT NULL DEFAULT 1.0,
             wb_b REAL NOT NULL DEFAULT 1.0,
             quick_hash TEXT NOT NULL DEFAULT '',
             FOREIGN KEY(root_id) REFERENCES roots(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS tags (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             name TEXT NOT NULL UNIQUE COLLATE NOCASE
         );
         CREATE TABLE IF NOT EXISTS photo_tags (
             photo_id INTEGER NOT NULL,
             tag_id INTEGER NOT NULL,
             PRIMARY KEY (photo_id, tag_id),
             FOREIGN KEY(photo_id) REFERENCES photos(id) ON DELETE CASCADE,
             FOREIGN KEY(tag_id) REFERENCES tags(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS albums (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             name TEXT NOT NULL UNIQUE COLLATE NOCASE,
             album_date TEXT NOT NULL DEFAULT '',
             location TEXT NOT NULL DEFAULT '',
             description TEXT NOT NULL DEFAULT '',
             cover_photo_id INTEGER,
             created_at INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS album_photos (
             album_id INTEGER NOT NULL,
             photo_id INTEGER NOT NULL,
             added_at INTEGER NOT NULL,
             PRIMARY KEY (album_id, photo_id),
             FOREIGN KEY(album_id) REFERENCES albums(id) ON DELETE CASCADE,
             FOREIGN KEY(photo_id) REFERENCES photos(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS folder_state (
             root_id INTEGER NOT NULL,
             path TEXT NOT NULL,
             mtime INTEGER NOT NULL,
             PRIMARY KEY (root_id, path),
             FOREIGN KEY(root_id) REFERENCES roots(id) ON DELETE CASCADE
         );
         CREATE TABLE IF NOT EXISTS hidden_folders (
             folder_rel TEXT PRIMARY KEY
         );
         CREATE INDEX IF NOT EXISTS idx_photos_year_month ON photos(year, month);
         CREATE INDEX IF NOT EXISTS idx_photos_folder ON photos(folder_rel);
         CREATE INDEX IF NOT EXISTS idx_photos_taken_at ON photos(taken_at DESC);
         CREATE INDEX IF NOT EXISTS idx_photo_tags_tag ON photo_tags(tag_id);
         CREATE INDEX IF NOT EXISTS idx_album_photos_album ON album_photos(album_id);",
    )?;
    ensure_table_columns(
        &conn,
        "roots",
        &[
            ("scan_mode", "ALTER TABLE roots ADD COLUMN scan_mode TEXT NOT NULL DEFAULT 'always'"),
            ("scan_incomplete", "ALTER TABLE roots ADD COLUMN scan_incomplete INTEGER NOT NULL DEFAULT 0"),
            ("is_remote", "ALTER TABLE roots ADD COLUMN is_remote INTEGER NOT NULL DEFAULT 0"),
        ],
    )?;
    ensure_table_columns(
        &conn,
        "photos",
        &[
            ("is_favorite", "ALTER TABLE photos ADD COLUMN is_favorite INTEGER NOT NULL DEFAULT 0"),
            ("is_hidden", "ALTER TABLE photos ADD COLUMN is_hidden INTEGER NOT NULL DEFAULT 0"),
            ("has_original", "ALTER TABLE photos ADD COLUMN has_original INTEGER NOT NULL DEFAULT 0"),
            ("caption", "ALTER TABLE photos ADD COLUMN caption TEXT NOT NULL DEFAULT ''"),
            ("lat", "ALTER TABLE photos ADD COLUMN lat REAL"),
            ("lon", "ALTER TABLE photos ADD COLUMN lon REAL"),
            ("width", "ALTER TABLE photos ADD COLUMN width INTEGER NOT NULL DEFAULT 0"),
            ("height", "ALTER TABLE photos ADD COLUMN height INTEGER NOT NULL DEFAULT 0"),
            ("wb_r", "ALTER TABLE photos ADD COLUMN wb_r REAL NOT NULL DEFAULT 1.0"),
            ("wb_g", "ALTER TABLE photos ADD COLUMN wb_g REAL NOT NULL DEFAULT 1.0"),
            ("wb_b", "ALTER TABLE photos ADD COLUMN wb_b REAL NOT NULL DEFAULT 1.0"),
            ("quick_hash", "ALTER TABLE photos ADD COLUMN quick_hash TEXT NOT NULL DEFAULT ''"),
            ("meta_synced", "ALTER TABLE photos ADD COLUMN meta_synced INTEGER NOT NULL DEFAULT 0"),
        ],
    )?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_photos_quick_hash ON photos(quick_hash)",
        [],
    )?;
    ensure_table_columns(
        &conn,
        "albums",
        &[
            ("album_date", "ALTER TABLE albums ADD COLUMN album_date TEXT NOT NULL DEFAULT ''"),
            ("location", "ALTER TABLE albums ADD COLUMN location TEXT NOT NULL DEFAULT ''"),
            ("description", "ALTER TABLE albums ADD COLUMN description TEXT NOT NULL DEFAULT ''"),
            ("cover_photo_id", "ALTER TABLE albums ADD COLUMN cover_photo_id INTEGER"),
        ],
    )?;
    // Strip stale EXIF placeholder captions made solely of quotes/commas/whitespace
    conn.execute(
        "UPDATE photos SET caption = '' WHERE caption != '' AND TRIM(REPLACE(REPLACE(caption, '\"', ''), ',', '')) = ''",
        [],
    )?;
    Ok(conn)
}

pub fn add_or_get_root(conn: &Connection, path: &str) -> Result<i64> {
    let now = chrono::Utc::now().timestamp();
    conn.execute(
        "INSERT OR IGNORE INTO roots (path, added_at) VALUES (?1, ?2)",
        params![path, now],
    )?;
    conn.query_row(
        "SELECT id FROM roots WHERE path = ?1",
        params![path],
        |row| row.get(0),
    )
}

pub fn get_roots(conn: &Connection) -> Result<Vec<RootFolder>> {
    let mut stmt = conn.prepare(
        "SELECT r.id, r.path, r.scan_mode, r.scan_incomplete, COUNT(p.id), r.is_remote
         FROM roots r
         LEFT JOIN photos p ON p.root_id = r.id
         GROUP BY r.id
         ORDER BY r.id ASC",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(RootFolder {
            id: row.get(0)?,
            path: row.get(1)?,
            scan_mode: row.get(2)?,
            scan_incomplete: row.get::<_, i64>(3)? != 0,
            photo_count: row.get(4)?,
            is_remote: row.get::<_, i64>(5)? != 0,
        })
    })?;
    rows.collect()
}

pub fn get_roots_for_auto_scan(conn: &Connection) -> Result<Vec<RootFolder>> {
    Ok(get_roots(conn)?
        .into_iter()
        .filter(|r| r.scan_mode == "always" || (r.scan_mode == "once" && r.scan_incomplete))
        .collect())
}

pub fn set_root_remote(conn: &Connection, root_id: i64, remote: bool) -> Result<()> {
    conn.execute(
        "UPDATE roots SET is_remote = ?1 WHERE id = ?2",
        params![remote as i64, root_id],
    )?;
    Ok(())
}

pub fn is_root_remote(conn: &Connection, root_id: i64) -> bool {
    conn.query_row("SELECT is_remote FROM roots WHERE id = ?1", params![root_id], |r| r.get::<_, i64>(0))
        .map(|v| v != 0)
        .unwrap_or(false)
}

pub fn set_root_scan_mode(conn: &Connection, root_id: i64, scan_mode: &str) -> Result<()> {
    let mode = match scan_mode {
        "always" | "once" | "never" => scan_mode,
        _ => return Err(rusqlite::Error::InvalidQuery),
    };
    conn.execute(
        "UPDATE roots SET scan_mode = ?1 WHERE id = ?2",
        params![mode, root_id],
    )?;
    Ok(())
}

pub fn set_root_incomplete(conn: &Connection, root_id: i64, incomplete: bool) -> Result<()> {
    conn.execute(
        "UPDATE roots SET scan_incomplete = ?1 WHERE id = ?2",
        params![if incomplete { 1 } else { 0 }, root_id],
    )?;
    Ok(())
}

pub fn get_folder_mtimes(conn: &Connection, root_id: i64) -> Result<HashMap<String, i64>> {
    let mut stmt = conn.prepare("SELECT path, mtime FROM folder_state WHERE root_id = ?1")?;
    let rows = stmt.query_map(params![root_id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    rows.collect()
}

/// Folders of this root that hold indexed photos, together with all their parent folders.
pub fn get_indexed_folders(conn: &Connection, root_id: i64) -> Result<HashSet<String>> {
    let mut stmt = conn.prepare("SELECT DISTINCT folder_rel FROM photos WHERE root_id = ?1")?;
    let folders: Vec<String> = stmt.query_map(params![root_id], |r| r.get(0))?.collect::<Result<_>>()?;
    let mut all = HashSet::new();
    for folder in folders {
        let mut path = folder.as_str();
        while all.insert(path.to_string()) {
            match path.rsplit_once('/') {
                Some((parent, _)) => path = parent,
                None => break,
            }
        }
    }
    Ok(all)
}

pub fn save_folder_mtimes(conn: &mut Connection, root_id: i64, mtimes: &HashMap<String, i64>) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM folder_state WHERE root_id = ?1", params![root_id])?;
    {
        let mut insert = tx.prepare("INSERT INTO folder_state (root_id, path, mtime) VALUES (?1, ?2, ?3)")?;
        for (path, mtime) in mtimes {
            insert.execute(params![root_id, path, mtime])?;
        }
    }
    tx.commit()
}

pub fn remove_root(conn: &Connection, root_id: i64, thumbs_dir: &Path) -> Result<()> {
    let mut stmt = conn.prepare("SELECT id FROM photos WHERE root_id = ?1")?;
    let ids: Vec<i64> = stmt
        .query_map(params![root_id], |r| r.get(0))?
        .collect::<Result<Vec<_>>>()?;
    for id in ids {
        let _ = std::fs::remove_file(thumbs_dir.join(format!("{id}.jpg")));
    }
    conn.execute("DELETE FROM folder_state WHERE root_id = ?1", params![root_id])?;
    conn.execute("DELETE FROM roots WHERE id = ?1", params![root_id])?;
    if get_setting(conn, "main_root_id")?.as_deref() == Some(&root_id.to_string()) {
        conn.execute("DELETE FROM settings WHERE key = 'main_root_id'", [])?;
    }
    Ok(())
}

pub fn get_setting(conn: &Connection, key: &str) -> Result<Option<String>> {
    let mut stmt = conn.prepare("SELECT value FROM settings WHERE key = ?1")?;
    let mut rows = stmt.query(params![key])?;
    if let Some(row) = rows.next()? {
        Ok(Some(row.get(0)?))
    } else {
        Ok(None)
    }
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn get_app_settings(conn: &Connection) -> Result<AppSettings> {
    let main_root_id = get_setting(conn, "main_root_id")?.and_then(|s| s.parse::<i64>().ok());
    let import_pattern = get_setting(conn, "import_pattern")?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "{yyyy}/{yyyy}-{MM}".to_string());
    Ok(AppSettings {
        main_root_id,
        import_pattern,
    })
}

pub fn get_existing_fingerprints_for_root(
    conn: &Connection,
    root_id: i64,
) -> Result<(HashSet<String>, HashSet<(String, i64)>)> {
    let mut stmt = conn.prepare("SELECT quick_hash, filename, size FROM photos WHERE root_id = ?1")?;
    let mut hashes = HashSet::new();
    let mut name_sizes = HashSet::new();
    let mut rows = stmt.query(params![root_id])?;
    while let Some(r) = rows.next()? {
        let qh: String = r.get(0)?;
        let name: String = r.get(1)?;
        let size: i64 = r.get(2)?;
        if !qh.is_empty() {
            hashes.insert(qh);
        }
        name_sizes.insert((name.to_ascii_lowercase(), size));
    }
    Ok((hashes, name_sizes))
}

pub fn get_existing_for_root(
    conn: &Connection,
    root_id: i64,
) -> Result<HashMap<String, (i64, i64, i64)>> {
    let mut stmt =
        conn.prepare("SELECT id, full_path, mtime, size FROM photos WHERE root_id = ?1")?;
    let rows = stmt.query_map(params![root_id], |row| {
        Ok((
            row.get::<_, String>(1)?,
            (
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ),
        ))
    })?;
    let mut map = HashMap::new();
    for item in rows {
        let (path, meta) = item?;
        map.insert(path, meta);
    }
    Ok(map)
}

/// Re-points photos that vanished from their path to a newly indexed file with the same
/// content fingerprint, keeping the old row (favorites, albums, tags). Returns
/// (relinked old ids, superseded new ids whose rows were removed).
pub fn relink_moved_photos(
    conn: &mut Connection,
    root_id: i64,
    missing_ids: &[i64],
    known_ids: &HashSet<i64>,
) -> Result<(HashSet<i64>, Vec<i64>)> {
    let mut relinked = HashSet::new();
    let mut superseded = Vec::new();
    let tx = conn.transaction()?;
    for &old_id in missing_ids {
        let (hash, size): (String, i64) = tx.query_row(
            "SELECT quick_hash, size FROM photos WHERE id = ?1",
            [old_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if hash.is_empty() {
            continue;
        }
        let candidates: Vec<(i64, String, String, String, i64)> = {
            let mut stmt = tx.prepare(
                "SELECT id, full_path, folder_rel, filename, mtime FROM photos
                 WHERE root_id = ?1 AND quick_hash = ?2 AND size = ?3 AND id != ?4",
            )?;
            let rows = stmt.query_map(params![root_id, hash, size, old_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?;
            rows.collect::<Result<_>>()?
        };
        let Some((new_id, path, folder_rel, filename, mtime)) = candidates
            .into_iter()
            .find(|(id, ..)| !known_ids.contains(id) && !superseded.contains(id))
        else {
            continue;
        };
        tx.execute("DELETE FROM photos WHERE id = ?1", [new_id])?;
        tx.execute(
            "UPDATE photos SET full_path = ?1, folder_rel = ?2, filename = ?3, mtime = ?4 WHERE id = ?5",
            params![path, folder_rel, filename, mtime, old_id],
        )?;
        relinked.insert(old_id);
        superseded.push(new_id);
    }
    tx.commit()?;
    Ok((relinked, superseded))
}

pub fn get_sidebar_tree(conn: &Connection) -> Result<SidebarTree> {
    let total: i64 = conn.query_row(
        "SELECT COUNT(*) FROM photos WHERE is_hidden = 0",
        [],
        |r| r.get(0),
    )?;
    let favorites: i64 = conn.query_row(
        "SELECT COUNT(*) FROM photos WHERE is_hidden = 0 AND is_favorite = 1",
        [],
        |r| r.get(0),
    )?;
    let hidden: i64 = conn.query_row(
        "SELECT COUNT(*) FROM photos WHERE is_hidden = 1",
        [],
        |r| r.get(0),
    )?;
    let roots = get_roots(conn)?;

    // Single newest-first scan collects totals, year/month covers, and folder covers together
    let mut scan_stmt = conn.prepare(
        "SELECT id, year, month, folder_rel, root_id FROM photos WHERE is_hidden = 0 ORDER BY taken_at DESC, filename ASC",
    )?;
    let scan_rows = scan_stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i32>(1)?,
            r.get::<_, i32>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
        ))
    })?;

    let mut ym_map: BTreeMap<i32, BTreeMap<i32, (i64, Option<i64>)>> = BTreeMap::new();
    let mut folder_map: BTreeMap<String, (i64, Option<i64>, Vec<i64>)> = BTreeMap::new();

    for row in scan_rows {
        let (id, y, m, f_rel, root_id) = row?;
        let ym_entry = ym_map.entry(y).or_default().entry(m).or_insert((0, None));
        ym_entry.0 += 1;
        if ym_entry.1.is_none() {
            ym_entry.1 = Some(id);
        }
        let f_entry = folder_map.entry(f_rel).or_insert((0, None, Vec::new()));
        f_entry.0 += 1;
        if !f_entry.2.contains(&root_id) {
            f_entry.2.push(root_id);
        }
        if f_entry.1.is_none() {
            f_entry.1 = Some(id);
        }
    }

    let years: Vec<YearCount> = ym_map
        .into_iter()
        .rev()
        .map(|(year, months_map)| {
            let months: Vec<MonthCount> = months_map
                .into_iter()
                .rev()
                .map(|(month, (count, cover_photo_id))| MonthCount {
                    month,
                    count,
                    cover_photo_id,
                })
                .collect();
            let count = months.iter().map(|m| m.count).sum();
            YearCount {
                year,
                count,
                months,
            }
        })
        .collect();

    let folders: Vec<FolderCount> = folder_map
        .into_iter()
        .rev()
        .map(|(folder_rel, (count, cover_photo_id, root_ids))| FolderCount {
            folder_rel,
            count,
            cover_photo_id,
            root_ids,
        })
        .collect();

    let mut t_stmt = conn.prepare(
        "SELECT t.name, COUNT(p.id) AS cnt
         FROM tags t
         JOIN photo_tags pt ON pt.tag_id = t.id
         JOIN photos p ON p.id = pt.photo_id AND p.is_hidden = 0
         GROUP BY t.id
         ORDER BY t.name COLLATE NOCASE ASC",
    )?;
    let tags: Vec<TagCount> = t_stmt
        .query_map([], |r| {
            Ok(TagCount {
                name: r.get(0)?,
                count: r.get(1)?,
            })
        })?
        .collect::<Result<Vec<_>>>()?;

    let mut a_stmt = conn.prepare(
        "SELECT a.id, a.name, a.album_date, a.location, a.description,
                COALESCE(
                    (SELECT p_cov.id FROM photos p_cov
                     JOIN album_photos ap_cov ON ap_cov.photo_id = p_cov.id
                     WHERE ap_cov.album_id = a.id AND p_cov.id = a.cover_photo_id AND p_cov.is_hidden = 0
                     LIMIT 1),
                    (SELECT ap2.photo_id FROM album_photos ap2
                     JOIN photos p2 ON p2.id = ap2.photo_id AND p2.is_hidden = 0
                     WHERE ap2.album_id = a.id
                     ORDER BY p2.taken_at DESC, p2.filename ASC
                     LIMIT 1)
                ) AS cover_id,
                COUNT(p.id) AS cnt
         FROM albums a
         LEFT JOIN album_photos ap ON ap.album_id = a.id
         LEFT JOIN photos p ON p.id = ap.photo_id AND p.is_hidden = 0
         GROUP BY a.id
         ORDER BY a.name COLLATE NOCASE ASC",
    )?;
    let albums: Vec<AlbumCount> = a_stmt
        .query_map([], |r| {
            Ok(AlbumCount {
                id: r.get(0)?,
                name: r.get(1)?,
                album_date: r.get(2)?,
                location: r.get(3)?,
                description: r.get(4)?,
                cover_photo_id: r.get(5)?,
                count: r.get(6)?,
            })
        })?
        .collect::<Result<Vec<_>>>()?;

    let settings = get_app_settings(conn)?;

    Ok(SidebarTree {
        total,
        favorites,
        hidden,
        roots,
        years,
        folders,
        tags,
        albums,
        settings,
    })
}

fn load_all_photo_tags(conn: &Connection) -> Result<HashMap<i64, Vec<String>>> {
    let mut stmt = conn.prepare(
        "SELECT pt.photo_id, t.name
         FROM photo_tags pt
         JOIN tags t ON t.id = pt.tag_id
         ORDER BY t.name ASC",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
    let mut map: HashMap<i64, Vec<String>> = HashMap::new();
    for row in rows {
        let (photo_id, name) = row?;
        map.entry(photo_id).or_default().push(name);
    }
    Ok(map)
}

pub fn get_photos(conn: &Connection, filter: &PhotoFilter) -> Result<Vec<PhotoItem>> {
    let mut sql = String::from(
        "SELECT id, filename, folder_rel, taken_at, year, month, size,
                is_favorite, is_hidden, has_original, caption, lat, lon, width, height,
                wb_r, wb_g, wb_b, root_id, meta_synced
         FROM photos WHERE 1=1",
    );
    let mut args: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();

    if filter.hidden_only == Some(true) {
        sql.push_str(" AND is_hidden = 1");
    } else {
        sql.push_str(" AND is_hidden = 0");
    }

    if filter.favorites_only == Some(true) {
        sql.push_str(" AND is_favorite = 1");
    }
    if let Some(y) = filter.year {
        sql.push_str(" AND year = ?");
        args.push(Box::new(y));
    }
    if let Some(m) = filter.month {
        sql.push_str(" AND month = ?");
        args.push(Box::new(m));
    }
    if let Some(ref f) = filter.folder_rel {
        if !f.is_empty() && filter.direct_only == Some(true) {
            sql.push_str(" AND folder_rel = ?");
            args.push(Box::new(f.clone()));
        } else if !f.is_empty() {
            sql.push_str(
                " AND (folder_rel = ? OR (length(folder_rel) > length(?) AND substr(folder_rel, 1, length(?) + 1) = ? || '/'))",
            );
            args.push(Box::new(f.clone()));
            args.push(Box::new(f.clone()));
            args.push(Box::new(f.clone()));
            args.push(Box::new(f.clone()));
        }
    }
    if let Some(ref tag) = filter.tag {
        let trimmed = tag.trim();
        if !trimmed.is_empty() {
            sql.push_str(
                " AND EXISTS (
                    SELECT 1 FROM photo_tags pt
                    JOIN tags t ON t.id = pt.tag_id
                    WHERE pt.photo_id = photos.id AND t.name = ?
                )",
            );
            args.push(Box::new(trimmed.to_string()));
        }
    }
    if let Some(album_id) = filter.album_id {
        sql.push_str(
            " AND EXISTS (
                SELECT 1 FROM album_photos ap
                WHERE ap.photo_id = photos.id AND ap.album_id = ?
            )",
        );
        args.push(Box::new(album_id));
    }
    if let Some(ref s) = filter.search {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            let pattern = format!("%{}%", trimmed);
            sql.push_str(
                " AND (
                    filename LIKE ? OR folder_rel LIKE ? OR taken_at LIKE ? OR caption LIKE ?
                    OR EXISTS (
                        SELECT 1 FROM photo_tags pt
                        JOIN tags t ON t.id = pt.tag_id
                        WHERE pt.photo_id = photos.id AND t.name LIKE ?
                    )
                )",
            );
            args.push(Box::new(pattern.clone()));
            args.push(Box::new(pattern.clone()));
            args.push(Box::new(pattern.clone()));
            args.push(Box::new(pattern.clone()));
            args.push(Box::new(pattern));
        }
    }

    if filter.sort_asc == Some(true) {
        sql.push_str(" ORDER BY taken_at ASC, filename ASC");
    } else {
        sql.push_str(" ORDER BY taken_at DESC, filename ASC");
    }

    let mut tag_map = load_all_photo_tags(conn)?;
    let mut stmt = conn.prepare(&sql)?;
    let param_refs: Vec<&dyn rusqlite::ToSql> = args.iter().map(|b| b.as_ref()).collect();
    let rows = stmt.query_map(param_refs.as_slice(), |r| {
        let id: i64 = r.get(0)?;
        Ok(PhotoItem {
            id,
            root_id: r.get(18)?,
            filename: r.get(1)?,
            folder_rel: r.get(2)?,
            taken_at: r.get(3)?,
            year: r.get(4)?,
            month: r.get(5)?,
            size: r.get(6)?,
            is_favorite: r.get::<_, i64>(7)? != 0,
            is_hidden: r.get::<_, i64>(8)? != 0,
            has_original: r.get::<_, i64>(9)? != 0,
            caption: r.get(10)?,
            lat: r.get(11)?,
            lon: r.get(12)?,
            width: r.get(13)?,
            height: r.get(14)?,
            wb_r: r.get(15)?,
            wb_g: r.get(16)?,
            wb_b: r.get(17)?,
            tags: Vec::new(),
            meta_synced: r.get::<_, i64>(19)? != 0,
        })
    })?;

    let mut out = Vec::new();
    for item in rows {
        let mut p = item?;
        if let Some(t) = tag_map.remove(&p.id) {
            p.tags = t;
        }
        out.push(p);
    }
    Ok(out)
}

pub fn toggle_favorite(conn: &Connection, photo_id: i64) -> Result<bool> {
    conn.execute(
        "UPDATE photos SET is_favorite = CASE WHEN is_favorite = 0 THEN 1 ELSE 0 END WHERE id = ?1",
        params![photo_id],
    )?;
    let val: i64 = conn.query_row(
        "SELECT is_favorite FROM photos WHERE id = ?1",
        params![photo_id],
        |r| r.get(0),
    )?;
    Ok(val != 0)
}

pub fn set_photos_hidden(conn: &Connection, photo_ids: &[i64], hidden: bool) -> Result<usize> {
    let val = if hidden { 1 } else { 0 };
    let mut updated = 0;
    let mut stmt = conn.prepare_cached("UPDATE photos SET is_hidden = ?1 WHERE id = ?2")?;
    for &id in photo_ids {
        updated += stmt.execute(params![val, id])?;
    }
    Ok(updated)
}

fn folder_matches(folder_rel: &str, rule: &str) -> bool {
    folder_rel == rule || folder_rel.strip_prefix(rule).is_some_and(|rest| rest.starts_with('/'))
}

pub fn get_hidden_folders(conn: &Connection) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT folder_rel FROM hidden_folders")?;
    let rows = stmt.query_map([], |r| r.get(0))?;
    rows.collect()
}

pub fn in_hidden_folder(rules: &[String], folder_rel: &str) -> bool {
    rules.iter().any(|rule| folder_matches(folder_rel, rule))
}

#[derive(Debug, Serialize)]
pub struct HiddenFolder {
    pub folder_rel: String,
    pub photo_count: i64,
}

pub fn list_hidden_folders(conn: &Connection) -> Result<Vec<HiddenFolder>> {
    let mut rules = get_hidden_folders(conn)?;
    rules.sort_by_key(|r| r.to_lowercase());
    let mut count = conn.prepare(
        "SELECT COUNT(*) FROM photos WHERE folder_rel = ?1 OR substr(folder_rel, 1, length(?1) + 1) = ?1 || '/'",
    )?;
    rules
        .into_iter()
        .map(|folder_rel| {
            let photo_count = count.query_row(params![folder_rel], |r| r.get(0))?;
            Ok(HiddenFolder { folder_rel, photo_count })
        })
        .collect()
}

/// Hides or unhides a folder with all its subfolders. The rule is remembered so photos that show up
/// there later are indexed as hidden too.
pub fn set_folder_hidden(conn: &mut Connection, folder_rel: &str, hidden: bool) -> Result<usize> {
    let tx = conn.transaction()?;
    if hidden {
        tx.execute("INSERT OR IGNORE INTO hidden_folders (folder_rel) VALUES (?1)", params![folder_rel])?;
    } else {
        tx.execute(
            "DELETE FROM hidden_folders WHERE folder_rel = ?1 OR substr(folder_rel, 1, length(?1) + 1) = ?1 || '/'",
            params![folder_rel],
        )?;
        // Scans skip hidden folders, so whatever changed there meanwhile is picked up by the next scan.
        tx.execute("UPDATE roots SET scan_incomplete = 1 WHERE scan_mode != 'never'", [])?;
    }
    let val = if hidden { 1 } else { 0 };
    let changed = tx.execute(
        "UPDATE photos SET is_hidden = ?2
         WHERE is_hidden != ?2 AND (folder_rel = ?1 OR substr(folder_rel, 1, length(?1) + 1) = ?1 || '/')",
        params![folder_rel, val],
    )?;
    tx.commit()?;
    Ok(changed)
}

pub fn set_photo_caption(conn: &Connection, photo_id: i64, caption: &str) -> Result<()> {
    conn.execute(
        "UPDATE photos SET caption = ?1 WHERE id = ?2",
        params![caption.trim(), photo_id],
    )?;
    Ok(())
}

pub fn get_tags_for_photo(conn: &Connection, photo_id: i64) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT t.name FROM photo_tags pt
         JOIN tags t ON t.id = pt.tag_id
         WHERE pt.photo_id = ?1
         ORDER BY t.name ASC",
    )?;
    let rows = stmt.query_map(params![photo_id], |r| r.get(0))?;
    rows.collect()
}

pub fn add_photo_tag(conn: &Connection, photo_id: i64, tag_name: &str) -> Result<Vec<String>> {
    let clean = tag_name.trim();
    if !clean.is_empty() {
        conn.execute("INSERT OR IGNORE INTO tags (name) VALUES (?1)", params![clean])?;
        let tag_id: i64 = conn.query_row(
            "SELECT id FROM tags WHERE name = ?1",
            params![clean],
            |r| r.get(0),
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO photo_tags (photo_id, tag_id) VALUES (?1, ?2)",
            params![photo_id, tag_id],
        )?;
    }
    get_tags_for_photo(conn, photo_id)
}

pub fn remove_photo_tag(conn: &Connection, photo_id: i64, tag_name: &str) -> Result<Vec<String>> {
    let clean = tag_name.trim();
    if !clean.is_empty() {
        conn.execute(
            "DELETE FROM photo_tags
             WHERE photo_id = ?1
               AND tag_id IN (SELECT id FROM tags WHERE name = ?2)",
            params![photo_id, clean],
        )?;
        conn.execute(
            "DELETE FROM tags WHERE id NOT IN (SELECT DISTINCT tag_id FROM photo_tags)",
            [],
        )?;
    }
    get_tags_for_photo(conn, photo_id)
}

pub fn set_white_balance(
    conn: &Connection,
    photo_id: i64,
    wb_r: f64,
    wb_g: f64,
    wb_b: f64,
) -> Result<()> {
    conn.execute(
        "UPDATE photos SET wb_r = ?1, wb_g = ?2, wb_b = ?3 WHERE id = ?4",
        params![
            wb_r.clamp(0.4, 2.5),
            wb_g.clamp(0.4, 2.5),
            wb_b.clamp(0.4, 2.5),
            photo_id
        ],
    )?;
    Ok(())
}

pub fn mark_photo_saved(
    conn: &Connection,
    photo_id: i64,
    has_original: bool,
    mtime: i64,
    size: i64,
    width: i64,
    height: i64,
    quick_hash: &str,
) -> Result<()> {
    conn.execute(
        "UPDATE photos
         SET has_original = ?1, wb_r = 1.0, wb_g = 1.0, wb_b = 1.0, mtime = ?2, size = ?3, width = ?4, height = ?5, quick_hash = ?6
         WHERE id = ?7",
        params![if has_original { 1 } else { 0 }, mtime, size, width, height, quick_hash, photo_id],
    )?;
    Ok(())
}

fn fetch_album_by_where(conn: &Connection, where_clause: &str, param: &dyn rusqlite::ToSql) -> Result<AlbumCount> {
    let sql = format!(
        "SELECT a.id, a.name, a.album_date, a.location, a.description,
                COALESCE(
                    (SELECT p_cov.id FROM photos p_cov
                     JOIN album_photos ap_cov ON ap_cov.photo_id = p_cov.id
                     WHERE ap_cov.album_id = a.id AND p_cov.id = a.cover_photo_id AND p_cov.is_hidden = 0
                     LIMIT 1),
                    (SELECT ap2.photo_id FROM album_photos ap2
                     JOIN photos p2 ON p2.id = ap2.photo_id AND p2.is_hidden = 0
                     WHERE ap2.album_id = a.id
                     ORDER BY p2.taken_at DESC, p2.filename ASC
                     LIMIT 1)
                ) AS cover_id,
                COUNT(p.id) AS cnt
         FROM albums a
         LEFT JOIN album_photos ap ON ap.album_id = a.id
         LEFT JOIN photos p ON p.id = ap.photo_id AND p.is_hidden = 0
         WHERE {where_clause}
         GROUP BY a.id"
    );
    conn.query_row(&sql, [param], |r| {
        Ok(AlbumCount {
            id: r.get(0)?,
            name: r.get(1)?,
            album_date: r.get(2)?,
            location: r.get(3)?,
            description: r.get(4)?,
            cover_photo_id: r.get(5)?,
            count: r.get(6)?,
        })
    })
}

pub fn create_album(conn: &Connection, name: &str) -> Result<AlbumCount> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let now = chrono::Utc::now().timestamp();
    conn.execute(
        "INSERT OR IGNORE INTO albums (name, created_at) VALUES (?1, ?2)",
        params![clean, now],
    )?;
    fetch_album_by_where(conn, "a.name = ?1", &clean)
}

pub fn update_album_meta(
    conn: &Connection,
    album_id: i64,
    name: &str,
    album_date: &str,
    location: &str,
    description: &str,
) -> Result<AlbumCount> {
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    conn.execute(
        "UPDATE albums SET name = ?1, album_date = ?2, location = ?3, description = ?4 WHERE id = ?5",
        params![clean_name, album_date.trim(), location.trim(), description.trim(), album_id],
    )?;
    fetch_album_by_where(conn, "a.id = ?1", &album_id)
}

pub fn set_album_cover(conn: &Connection, album_id: i64, photo_id: Option<i64>) -> Result<AlbumCount> {
    if let Some(pid) = photo_id {
        let now = chrono::Utc::now().timestamp();
        conn.execute(
            "INSERT OR IGNORE INTO album_photos (album_id, photo_id, added_at) VALUES (?1, ?2, ?3)",
            params![album_id, pid, now],
        )?;
    }
    conn.execute(
        "UPDATE albums SET cover_photo_id = ?1 WHERE id = ?2",
        params![photo_id, album_id],
    )?;
    fetch_album_by_where(conn, "a.id = ?1", &album_id)
}

pub fn delete_album(conn: &Connection, album_id: i64) -> Result<()> {
    conn.execute("DELETE FROM albums WHERE id = ?1", params![album_id])?;
    Ok(())
}

pub fn add_photos_to_album(conn: &Connection, album_id: i64, photo_ids: &[i64]) -> Result<usize> {
    let now = chrono::Utc::now().timestamp();
    let mut added = 0;
    let mut stmt = conn.prepare_cached(
        "INSERT OR IGNORE INTO album_photos (album_id, photo_id, added_at) VALUES (?1, ?2, ?3)",
    )?;
    for &photo_id in photo_ids {
        added += stmt.execute(params![album_id, photo_id, now])?;
    }
    Ok(added)
}

pub fn remove_photos_from_album(conn: &Connection, album_id: i64, photo_ids: &[i64]) -> Result<usize> {
    let mut removed = 0;
    let mut stmt = conn.prepare_cached(
        "DELETE FROM album_photos WHERE album_id = ?1 AND photo_id = ?2",
    )?;
    for &photo_id in photo_ids {
        removed += stmt.execute(params![album_id, photo_id])?;
    }
    Ok(removed)
}

pub struct PhotoDbMeta {
    pub full_path: String,
    pub mtime: i64,
}

pub fn get_photo_db_meta(conn: &Connection, id: i64) -> Result<Option<PhotoDbMeta>> {
    let mut stmt = conn.prepare("SELECT full_path, mtime FROM photos WHERE id = ?1")?;
    let mut rows = stmt.query(params![id])?;
    if let Some(row) = rows.next()? {
        Ok(Some(PhotoDbMeta {
            full_path: row.get(0)?,
            mtime: row.get(1)?,
        }))
    } else {
        Ok(None)
    }
}

pub struct PhotoLocation {
    pub full_path: String,
    pub root_id: i64,
    pub root_path: String,
    pub remote: bool,
}

pub fn get_photo_location(conn: &Connection, id: i64) -> Result<Option<PhotoLocation>> {
    let mut stmt = conn.prepare(
        "SELECT p.full_path, r.id, r.path, r.is_remote FROM photos p JOIN roots r ON r.id = p.root_id WHERE p.id = ?1",
    )?;
    let mut rows = stmt.query(params![id])?;
    match rows.next()? {
        Some(row) => Ok(Some(PhotoLocation {
            full_path: row.get(0)?,
            root_id: row.get(1)?,
            root_path: row.get(2)?,
            remote: row.get::<_, i64>(3)? != 0,
        })),
        None => Ok(None),
    }
}

pub fn set_photo_size_if_unknown(conn: &Connection, id: i64, width: i64, height: i64) -> Result<()> {
    conn.execute(
        "UPDATE photos SET width = ?2, height = ?3 WHERE id = ?1 AND width = 0",
        params![id, width, height],
    )?;
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct SyncedMeta {
    pub caption: String,
    pub tags: Vec<String>,
    pub is_favorite: bool,
}

pub fn is_meta_synced(conn: &Connection, photo_id: i64) -> Result<bool> {
    conn.query_row("SELECT meta_synced FROM photos WHERE id = ?1", params![photo_id], |r| r.get::<_, i64>(0))
        .map(|v| v != 0)
        .or_else(|e| if matches!(e, rusqlite::Error::QueryReturnedNoRows) { Ok(true) } else { Err(e) })
}

/// Takes over what the file itself carries: only fills an empty caption, only adds tags and only turns the star on.
/// Marks the photo so this happens once, at first import or when an older photo is first opened.
pub fn apply_embedded_meta(conn: &Connection, photo_id: i64, caption: &str, keywords: &[String], favorite: bool) -> Result<SyncedMeta> {
    if !caption.is_empty() {
        conn.execute("UPDATE photos SET caption = ?2 WHERE id = ?1 AND caption = ''", params![photo_id, caption])?;
    }
    for k in keywords {
        add_photo_tag(conn, photo_id, k)?;
    }
    if favorite {
        conn.execute("UPDATE photos SET is_favorite = 1 WHERE id = ?1", params![photo_id])?;
    }
    conn.execute("UPDATE photos SET meta_synced = 1 WHERE id = ?1", params![photo_id])?;
    let (caption, is_favorite) = conn.query_row(
        "SELECT caption, is_favorite FROM photos WHERE id = ?1",
        params![photo_id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? != 0)),
    )?;
    Ok(SyncedMeta { caption, tags: get_tags_for_photo(conn, photo_id)?, is_favorite })
}

/// Drops the photos from the index (tags, albums and favorites go with them) and returns the ids that existed.
pub fn delete_photos(conn: &mut Connection, photo_ids: &[i64], thumbs_dir: &Path) -> Result<Vec<i64>> {
    let tx = conn.transaction()?;
    let mut deleted = Vec::new();
    for id in photo_ids {
        if tx.execute("DELETE FROM photos WHERE id = ?1", params![id])? > 0 {
            deleted.push(*id);
        }
    }
    tx.execute("DELETE FROM tags WHERE id NOT IN (SELECT DISTINCT tag_id FROM photo_tags)", [])?;
    tx.commit()?;
    for id in &deleted {
        let _ = std::fs::remove_file(thumbs_dir.join(format!("{id}.jpg")));
    }
    Ok(deleted)
}

/// Roots that hold photos of this folder (`folder_rel` is relative to the root, so several roots can share a name).
pub fn roots_with_folder(conn: &Connection, folder_rel: &str) -> Result<Vec<i64>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT root_id FROM photos
         WHERE folder_rel = ?1 OR (length(folder_rel) > length(?1) AND substr(folder_rel, 1, length(?1) + 1) = ?1 || '/')",
    )?;
    let rows = stmt.query_map(params![folder_rel], |r| r.get(0))?;
    rows.collect()
}

pub fn get_photo_full_path(conn: &Connection, id: i64) -> Result<Option<String>> {
    let mut stmt = conn.prepare("SELECT full_path FROM photos WHERE id = ?1")?;
    let mut rows = stmt.query(params![id])?;
    if let Some(row) = rows.next()? {
        Ok(Some(row.get(0)?))
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn favorites_tags_wb_hidden_albums_and_sort_roundtrip() {
        let dir = std::env::temp_dir().join("picasang_db_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("test.db");

        let conn = init_db(&db_path).unwrap();
        let root_id = add_or_get_root(&conn, r"C:\Fotos").unwrap();

        conn.execute(
            "INSERT INTO photos (root_id, full_path, folder_rel, filename, mtime, size, taken_at, year, month, lat, lon, width, height)
             VALUES (?1, 'C:\\Fotos\\a.jpg', '2026/07', 'a.jpg', 10, 100, '2026-07-01 10:00:00', 2026, 7, -33.9249, 18.4241, 4000, 3000)",
            params![root_id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO photos (root_id, full_path, folder_rel, filename, mtime, size, taken_at, year, month)
             VALUES (?1, 'C:\\Fotos\\b.jpg', '2026/08', 'b.jpg', 20, 200, '2026-07-02 10:00:00', 2026, 7)",
            params![root_id],
        )
        .unwrap();

        set_photo_caption(&conn, 1, "Kapstadt Hafen").unwrap();
        let parent_match = get_photos(
            &conn,
            &PhotoFilter {
                year: None,
                month: None,
                folder_rel: Some("2026".into()),
                search: Some("Kapstadt".into()),
                favorites_only: None,
                hidden_only: None,
                tag: None,
                album_id: None,
                sort_asc: Some(true),
                direct_only: None,
            },
        )
        .unwrap();
        assert_eq!(parent_match.len(), 1);
        assert_eq!(parent_match[0].width, 4000);
        assert!((parent_match[0].lat.unwrap() - (-33.9249)).abs() < 1e-4);

        assert!(toggle_favorite(&conn, 1).unwrap());
        let tags = add_photo_tag(&conn, 1, "Safari").unwrap();
        assert_eq!(tags, vec!["Safari".to_string()]);
        set_white_balance(&conn, 1, 1.15, 1.0, 0.85).unwrap();

        // Hide photo 2 and verify counts & hidden_only filter
        assert_eq!(set_photos_hidden(&conn, &[2], true).unwrap(), 1);
        let tree = get_sidebar_tree(&conn).unwrap();
        assert_eq!(tree.total, 1);
        assert_eq!(tree.hidden, 1);
        assert_eq!(tree.favorites, 1);

        let hidden_list = get_photos(
            &conn,
            &PhotoFilter {
                year: None,
                month: None,
                folder_rel: None,
                search: None,
                favorites_only: None,
                hidden_only: Some(true),
                tag: None,
                album_id: None,
                sort_asc: Some(true),
                direct_only: None,
            },
        )
        .unwrap();
        assert_eq!(hidden_list.len(), 1);
        assert_eq!(hidden_list[0].filename, "b.jpg");
        assert_eq!(set_photos_hidden(&conn, &[2], false).unwrap(), 1);

        let alb = create_album(&conn, "Highlights").unwrap();
        let updated_alb = update_album_meta(&conn, alb.id, "Südafrika", "2026-07", "Kapstadt", "Beste Shots").unwrap();
        assert_eq!(updated_alb.location, "Kapstadt");
        assert_eq!(add_photos_to_album(&conn, alb.id, &[1, 2]).unwrap(), 2);
        let with_cover = set_album_cover(&conn, alb.id, Some(2)).unwrap();
        assert_eq!(with_cover.cover_photo_id, Some(2));
        assert_eq!(remove_photos_from_album(&conn, alb.id, &[2]).unwrap(), 1);
        let tree_alb = &get_sidebar_tree(&conn).unwrap().albums[0];
        assert_eq!(tree_alb.count, 1);
        assert_eq!(tree_alb.cover_photo_id, Some(1));
        delete_album(&conn, alb.id).unwrap();

        assert_eq!(get_roots_for_auto_scan(&conn).unwrap().len(), 1);
        set_root_scan_mode(&conn, root_id, "once").unwrap();
        assert!(get_roots_for_auto_scan(&conn).unwrap().is_empty());
        set_root_incomplete(&conn, root_id, true).unwrap();
        assert_eq!(get_roots_for_auto_scan(&conn).unwrap().len(), 1);
        set_root_scan_mode(&conn, root_id, "never").unwrap();
        assert!(get_roots_for_auto_scan(&conn).unwrap().is_empty());
        set_setting(&conn, "import_pattern", "{yyyy}/{MM}").unwrap();
        set_setting(&conn, "main_root_id", &root_id.to_string()).unwrap();
        let s = get_app_settings(&conn).unwrap();
        assert_eq!(s.main_root_id, Some(root_id));
        assert_eq!(s.import_pattern, "{yyyy}/{MM}");

        remove_root(&conn, root_id, &dir).unwrap();
        assert_eq!(get_sidebar_tree(&conn).unwrap().total, 0);
        assert_eq!(get_app_settings(&conn).unwrap().main_root_id, None);

        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn direct_only_folder_filter_excludes_subfolders() {
        let dir = std::env::temp_dir().join("picauri_db_direct_only_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let conn = init_db(&dir.join("test.db")).unwrap();
        let root_id = add_or_get_root(&conn, "C:/Fotos").unwrap();
        for (name, folder) in [("a.jpg", "Trips"), ("b.jpg", "Trips/Rome"), ("c.jpg", "TripsExtra")] {
            conn.execute(
                "INSERT INTO photos (root_id, full_path, folder_rel, filename, mtime, size, taken_at, year, month)
                 VALUES (?1, ?2, ?3, ?4, 1, 1, '2026-01-01 10:00:00', 2026, 1)",
                params![root_id, format!("C:/Fotos/{folder}/{name}"), folder, name],
            )
            .unwrap();
        }
        let query = |direct_only: Option<bool>| {
            get_photos(
                &conn,
                &PhotoFilter {
                    year: None,
                    month: None,
                    folder_rel: Some("Trips".into()),
                    search: None,
                    favorites_only: None,
                    hidden_only: None,
                    tag: None,
                    album_id: None,
                    sort_asc: None,
                    direct_only,
                },
            )
            .unwrap()
            .into_iter()
            .map(|p| p.filename)
            .collect::<Vec<_>>()
        };
        let mut all = query(None);
        all.sort();
        assert_eq!(all, ["a.jpg", "b.jpg"]);
        assert_eq!(query(Some(true)), ["a.jpg"]);
    }

    #[test]
    fn relink_moved_photos_keeps_old_row_and_drops_new_duplicate() {
        let dir = std::env::temp_dir().join("picauri_db_relink_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut conn = init_db(&dir.join("test.db")).unwrap();
        let root_id = add_or_get_root(&conn, "C:/Fotos").unwrap();
        let insert = |path: &str, folder: &str, name: &str, hash: &str| {
            conn.execute(
                "INSERT INTO photos (root_id, full_path, folder_rel, filename, mtime, size, taken_at, year, month, quick_hash)
                 VALUES (?1, ?2, ?3, ?4, 1, 500, '2026-01-01 10:00:00', 2026, 1, ?5)",
                params![root_id, path, folder, name, hash],
            )
            .unwrap();
            conn.last_insert_rowid()
        };
        let old_id = insert("C:/Fotos/Old/a.jpg", "Old", "a.jpg", "h1");
        let other_id = insert("C:/Fotos/Keep/b.jpg", "Keep", "b.jpg", "h2");
        let new_id = insert("C:/Fotos/New/a.jpg", "New", "a.jpg", "h1");
        conn.execute("UPDATE photos SET is_favorite = 1 WHERE id = ?1", [old_id]).unwrap();

        let known: HashSet<i64> = [old_id, other_id].into_iter().collect();
        let (relinked, superseded) = relink_moved_photos(&mut conn, root_id, &[old_id], &known).unwrap();

        assert!(relinked.contains(&old_id));
        assert_eq!(superseded, vec![new_id]);
        let (path, folder, fav): (String, String, i64) = conn
            .query_row(
                "SELECT full_path, folder_rel, is_favorite FROM photos WHERE id = ?1",
                [old_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((path.as_str(), folder.as_str(), fav), ("C:/Fotos/New/a.jpg", "New", 1));
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM photos", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn tags_are_sorted_alphabetically_and_found_by_search() {
        let dir = std::env::temp_dir().join("picauri_db_tags_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let conn = init_db(&dir.join("test.db")).unwrap();
        let root_id = add_or_get_root(&conn, "C:/Fotos").unwrap();
        for name in ["a.jpg", "b.jpg"] {
            conn.execute(
                "INSERT INTO photos (root_id, full_path, folder_rel, filename, mtime, size, taken_at, year, month)
                 VALUES (?1, ?2, 'F', ?3, 1, 1, '2026-01-01 10:00:00', 2026, 1)",
                params![root_id, format!("C:/Fotos/F/{name}"), name],
            )
            .unwrap();
        }
        add_photo_tag(&conn, 1, "zebra").unwrap();
        add_photo_tag(&conn, 1, "Apfel").unwrap();
        add_photo_tag(&conn, 2, "apfel").unwrap();
        add_photo_tag(&conn, 2, "Mond").unwrap();

        let names: Vec<String> = get_sidebar_tree(&conn).unwrap().tags.into_iter().map(|t| t.name).collect();
        assert_eq!(names, ["Apfel", "Mond", "zebra"]);

        let found = get_photos(
            &conn,
            &PhotoFilter {
                year: None,
                month: None,
                folder_rel: None,
                search: Some("zebr".into()),
                favorites_only: None,
                hidden_only: None,
                tag: None,
                album_id: None,
                sort_asc: None,
                direct_only: None,
            },
        )
        .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].filename, "a.jpg");
    }

    #[test]
    fn migrates_legacy_db_before_creating_quick_hash_index() {
        let dir = std::env::temp_dir().join("picasang_legacy_migration_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("legacy.db");

        let conn = Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE roots (id INTEGER PRIMARY KEY AUTOINCREMENT, path TEXT NOT NULL UNIQUE, added_at INTEGER NOT NULL);
             CREATE TABLE photos (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 root_id INTEGER NOT NULL,
                 full_path TEXT NOT NULL UNIQUE,
                 folder_rel TEXT NOT NULL,
                 filename TEXT NOT NULL,
                 mtime INTEGER NOT NULL,
                 size INTEGER NOT NULL,
                 taken_at TEXT NOT NULL,
                 year INTEGER NOT NULL,
                 month INTEGER NOT NULL
             );
             CREATE TABLE albums (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, created_at INTEGER NOT NULL);",
        )
        .unwrap();
        drop(conn);

        let migrated = init_db(&db_path).unwrap();
        let s = get_app_settings(&migrated).unwrap();
        assert_eq!(s.import_pattern, "{yyyy}/{yyyy}-{MM}");
        drop(migrated);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn indexed_folders_include_the_parents_of_folders_with_photos() {
        let dir = std::env::temp_dir().join("picauri_indexed_folders_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let conn = init_db(&dir.join("test.db")).unwrap();
        let root_id = add_or_get_root(&conn, r"C:\Fotos").unwrap();
        conn.execute(
            "INSERT INTO photos (root_id, full_path, folder_rel, filename, mtime, size, taken_at, year, month)
             VALUES (?1, 'p', '2025/2025-10 Elba', 'x.jpg', 1, 1, '2025-10-01 00:00:00', 2025, 10)",
            params![root_id],
        )
        .unwrap();
        let mut folders: Vec<String> = get_indexed_folders(&conn, root_id).unwrap().into_iter().collect();
        folders.sort();
        assert_eq!(folders, vec!["2025", "2025/2025-10 Elba"]);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hiding_a_folder_covers_subfolders_and_remembers_the_rule_for_new_photos() {
        let dir = std::env::temp_dir().join("picauri_hide_folder_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut conn = init_db(&dir.join("test.db")).unwrap();
        let root_id = add_or_get_root(&conn, r"C:\Fotos").unwrap();
        for (i, folder) in ["Fotos/Shots", "Fotos/Shots/2026", "Fotos/Shots2", "Fotos/Keep"].iter().enumerate() {
            conn.execute(
                "INSERT INTO photos (root_id, full_path, folder_rel, filename, mtime, size, taken_at, year, month)
                 VALUES (?1, ?2, ?3, 'x.jpg', 1, 1, '2026-01-01 00:00:00', 2026, 1)",
                params![root_id, format!("p{i}"), folder],
            )
            .unwrap();
        }

        assert_eq!(set_folder_hidden(&mut conn, "Fotos/Shots", true).unwrap(), 2);
        assert_eq!(get_sidebar_tree(&conn).unwrap().hidden, 2);
        let rules = get_hidden_folders(&conn).unwrap();
        assert!(in_hidden_folder(&rules, "Fotos/Shots/2027"));
        assert!(!in_hidden_folder(&rules, "Fotos/Shots2"));
        let listed = list_hidden_folders(&conn).unwrap();
        assert_eq!((listed[0].folder_rel.as_str(), listed[0].photo_count), ("Fotos/Shots", 2));

        assert_eq!(set_folder_hidden(&mut conn, "Fotos/Shots", false).unwrap(), 2);
        assert_eq!(get_sidebar_tree(&conn).unwrap().hidden, 0);
        assert!(get_hidden_folders(&conn).unwrap().is_empty());
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_photos_removes_rows_thumbnails_and_unused_tags() {
        let dir = std::env::temp_dir().join("picauri_db_delete_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("thumbs")).unwrap();
        let mut conn = init_db(&dir.join("library.db")).unwrap();
        let root = add_or_get_root(&conn, "D:/Fotos").unwrap();
        for (i, name) in ["a.jpg", "b.jpg"].iter().enumerate() {
            conn.execute(
                "INSERT INTO photos (root_id, full_path, folder_rel, filename, mtime, size, taken_at, year, month, is_hidden)
                 VALUES (?1, ?2, '2020/01', ?3, 0, 1, '2020-01-01 00:00:00', 2020, 1, 0)",
                params![root, format!("D:/Fotos/2020/01/{name}"), name],
            )
            .unwrap();
            std::fs::write(dir.join("thumbs").join(format!("{}.jpg", i as i64 + 1)), b"x").unwrap();
        }
        add_photo_tag(&conn, 1, "Nur-a").unwrap();
        add_photo_tag(&conn, 2, "Geteilt").unwrap();
        add_photo_tag(&conn, 1, "Geteilt").unwrap();

        assert_eq!(roots_with_folder(&conn, "2020").unwrap(), vec![root]);
        assert!(roots_with_folder(&conn, "2021").unwrap().is_empty());

        let deleted = delete_photos(&mut conn, &[1, 99], &dir.join("thumbs")).unwrap();
        assert_eq!(deleted, vec![1]);
        assert!(!dir.join("thumbs/1.jpg").exists());
        assert!(dir.join("thumbs/2.jpg").exists());
        let tags: Vec<String> = get_sidebar_tree(&conn).unwrap().tags.into_iter().map(|t| t.name).collect();
        assert_eq!(tags, vec!["Geteilt".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
