# Picauri — UI Layout & Region Names

Status: **draft for discussion**. Names and rules here are proposals; once agreed, `ui/index.html` ids/classes and `app.js` function names should follow them.

## 1. Screen map

```
┌──────────────────────────────────────────────────────────────────────┐
│ A  COMMAND BAR   [+ Folder] [⚙]        [ Search……………… ]   [▶] [─ □ ✕] │
├───────────────┬──────────────────────────────────────────────────────┤
│ B  SIDEBAR    │ C  STAGE                                             │
│  (Collections)│  C1 View header   title · count · spinner            │
│               │  C2 Context bar   (album meta, folder path, …)       │
│  ★ Favorites  │  C3 Gallery       tiles of the active collection     │
│  ▾ Albums     │                                                      │
│  ▾ Timeline   │                                                      │
│  ▾ Folders    │                                                      │
├───────────────┴──────────────────────────────────────────────────────┤
│ D  VIEW BAR   status · selection │ view-options of this collection  │
└──────────────────────────────────────────────────────────────────────┘

Overlays:  E Viewer (full image) ─ F Details drawer (ⓘ) ─ G Dialogs ─ H Notices
```

## 2. Regions

| Id | Name | Purpose | Lives in today |
| :-- | :-- | :-- | :-- |
| **A** | **Command Bar** | App-level actions that do not depend on the current collection: Settings, Add folder, Search, (later: Import, …). Also hosts the window controls. | `header` (`#btn-add-folder`, `#btn-folders`, `#search-input`) |
| **B** | **Sidebar** | Navigation only. Lists the **collection types** and their entries; selecting one sets the active collection. Never shows photos. | `nav` (`#nav-*`, `#albums-tree`, `#years-tree`, `#folders-tree`) |
| **C** | **Stage** | Everything about the *active collection*. Fills the middle. | `main` |
| C1 | View header | Collection title, item count, busy spinner. | `#view-title`, `#view-count`, `#view-spinner` |
| C2 | Context bar | Optional strip with collection-specific info/edit (album cover, date, location, description; for folders: breadcrumb path). Hidden when empty. | `#album-meta-bar` |
| C3 | Gallery | The tiles. Tile kinds: **photo tile**, **collection card** (album / folder / month with cover), **group header** (day). | `#photo-grid`, `#collection-grid` |
| **D** | **View Bar** | Bottom strip. Left: status, selection info. Right: the **view-options** offered by the active collection type (see §4). Sort and thumbnail size are universal. | `footer` (`#status-text`, `#btn-group-day`, `#btn-sort`, `#thumb-size`) |
| **E** | **Viewer** | Full-image view with ←/→, Space, Esc, slideshow, favorite, tags. Opens from a photo tile, scoped to the current gallery order. | `#lightbox` |
| **F** | **Details drawer** | Opened from the **ⓘ** button in the Viewer (`I`). Properties (EXIF, path, size), caption, tags, edit tools (white balance, save/revert), Show in Explorer. | `#lb-drawer` |
| **G** | **Dialogs** | Modal: Settings & folder manager, Edit album, Import. | `#folder-modal`, `#album-modal` |
| **H** | **Notices** | Non-modal: indexing progress, update banner. | `#progress-wrap`, `#update-banner` |

## 3. Collections (what B can select)

| Collection | Children | C3 shows |
| :-- | :-- | :-- |
| **Favorites** | none | photos |
| **Albums** (parent) | albums | collection cards (album covers) |
| **Album** (single) | none | photos |
| **Timeline** (parent) | years | collection cards (years) |
| **Year** | months | collection cards (months) — or photos |
| **Month** | none | photos |
| **Folders** (parent) | root folders | collection cards |
| **Folder** | sub-folders | sub-folder cards **and/or** photos (see options) |
| **Search result** | none | photos |
| **Tag** | none | photos |

Rule: a collection is either a **parent** (gallery of cards) or a **leaf** (gallery of photos). Folder and Year are **hybrids** — the view-options decide.

## 4. View-options per collection type (region D, right side)

Each collection type declares which options it offers (`CAPS` in `ui/app.js`); D shows only those. Unsupported options are hidden, not greyed out. Option state is remembered **per collection type** (`picauri.viewOpts` in localStorage). Sort order and thumbnail size are global.

| Collection | Buttons in D | In the **View ▾** drop-up |
| :-- | :-- | :-- |
| All photos / Search / Tag / Album / Month | ★ Favorites, Group by day | – |
| Favorites / Hidden | Group by day | – |
| Year | ★ Favorites, Group by day | Show months as cards (default on) |
| Folder | ★ Favorites, Group by day | Show sub-folders as cards (default on), Include images of sub-folders (default off) |
| Albums / Folders overview | – (cards only) | – |

`▶ Slideshow` also lives in D: it plays the current view.

## 5. Sidebar tree behaviour (B)

- Each section header (Albums, Timeline, Folders) is both a **collapse toggle** (▾) and a **link** to its parent collection (card gallery).
- Folders in the tree are **expandable** to navigate sub-folders; selecting a node activates that Folder collection. The same hierarchy is reachable from the Stage via sub-folder cards, and the two stay in sync (the tree highlights the active folder).
- Counts are right-aligned.

## 6. Viewer & details (E/F)

- E opens on a photo tile; navigation order = current C3 order (after sort, group, filters).
- **ⓘ** toggles F. F never changes the collection; it only reads/edits the current photo.
- The Viewer keeps its own light toolbar (favorite, tags, slideshow); heavy stuff lives in F.

## 7. Command Bar (A)

- Left: **[+] Add content**, **⚙ Settings**. Reserved space for later commands.
- **[+] opens the Add-content dialog (G):**
  1. *Add a folder to the library* — scan mode **always** / **once**, then scan and show as a Folder collection.
  2. *Import photos into the main library* — one-off copy from a phone/SD folder, duplicates skipped.
  3. *More options* (collapsed) — *Import metadata from Picasa 3 database* (albums, stars, captions, tags). Planned: also derive folders from the Picasa file list and offer to add them as folder collections.
- Centre/right: **Search**. Search produces a *Search result* collection shown in C (title: `Search: "…"`); clearing returns to the previous collection.
- Window controls at the far right (custom title bar).

## 8. Open questions

1. *(decided)* Slideshow, favorites-only and the folder/month options live in D; the Photos | Folders toggle is gone.
2. *(decided)* **Tags** are a collection in B (a–z, collapsed by default). A tag chip in the Viewer opens that tag's gallery; search also matches tags.
3. *(decided)* **Multi-select actions** live in the context menu only (favorite, album, **add tag**, hide) — no selection strip.
4. *(decided)* A view option that leaves a collection empty (favorites-only without favorites) resets itself.
