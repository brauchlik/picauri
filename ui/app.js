(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;
  const { getCurrentWindow } = window.__TAURI__.window;

  window.addEventListener("error", (e) => {
    const vt = document.getElementById("view-title");
    if (vt) vt.textContent = `JS error: ${e.message}`;
  });

  const MONTH_NAMES = [
    "", "January", "February", "March", "April", "May", "June",
    "July", "August", "September", "October", "November", "December"
  ];

  function loadViewOpts() {
    try {
      return JSON.parse(localStorage.getItem("picauri.viewOpts") || "{}") || {};
    } catch {
      return {};
    }
  }
  function legacyGroupByDay() {
    try {
      return localStorage.getItem("fotokiste.groupByDay") === "1";
    } catch {
      return false;
    }
  }

  const OFFLINE_SVG =
    '<svg class="offline-icon" width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 3l18 18"/><path d="M17.5 17.5H7a4.5 4.5 0 0 1-.6-8.96M9.9 5.4A6 6 0 0 1 18 9.6a4 4 0 0 1 3.4 4.5"/></svg>';

  const state = {
    libraryTotal: null,
    offlineRoots: new Set(),
    filter: {
      year: null,
      month: null,
      folder_rel: null,
      search: "",
      favorites_only: false,
      hidden_only: false,
      tag: null,
      album_id: null,
      sort_asc: false,
    },
    activeKey: "all",
    photos: [],
    allTags: [],
    albums: [],
    years: [],
    folderTree: null,
    roots: [],
    settings: { main_root_id: null, import_pattern: "{yyyy}/{yyyy}-{MM}" },
    photoCacheBust: new Map(),
    selectedIds: new Set(),
    lastSelectedIdx: -1,
    pendingAlbumPhotoIds: null,
    expandedYears: new Set(),
    expandedFolders: new Set(),
    didAutoExpandYear: false,
    didAutoExpandFolders: false,
    collapsedSections: new Set(JSON.parse(localStorage.getItem("fotokiste.collapsedSections") || "[]")),
    viewOpts: loadViewOpts(),
    lightboxIndex: -1,
    slideshowTimer: null,
    pipetteMode: false,
    wbBase: { r: 1, g: 1, b: 1 },
  };

  const el = (id) => document.getElementById(id);

  function photoUrl(kind, id) {
    const isWin = navigator.userAgent.includes("Windows");
    const base = isWin
      ? `http://photo.localhost/${kind}/${id}`
      : `photo://localhost/${kind}/${id}`;
    const v = state.photoCacheBust.get(id);
    return v ? `${base}?v=${v}` : base;
  }

  // Custom dark window controls
  const appWin = getCurrentWindow();
  el("win-min").onclick = () => appWin.minimize();
  el("win-max").onclick = () => appWin.toggleMaximize();
  el("win-close").onclick = () => appWin.close();

  // Thumbnail size slider (persisted in localStorage)
  const savedThumbSize = Number(localStorage.getItem("fotokiste.thumbSize")) || 175;
  function applyThumbSize(px) {
    const clamped = Math.max(100, Math.min(260, Number(px) || 175));
    document.documentElement.style.setProperty("--thumb-size", `${clamped}px`);
    el("thumb-size").value = String(clamped);
    el("thumb-size-val").textContent = `${clamped} px`;
    localStorage.setItem("fotokiste.thumbSize", String(clamped));
  }
  applyThumbSize(savedThumbSize);
  el("thumb-size").addEventListener("input", (e) => applyThumbSize(e.target.value));

  // Sort toggle
  function updateSortButton() {
    el("btn-sort").textContent = state.filter.sort_asc ? "↑ Oldest" : "↓ Newest";
  }
  el("btn-sort").onclick = () => {
    state.filter.sort_asc = !state.filter.sort_asc;
    updateSortButton();
    loadPhotos();
  };
  updateSortButton();

  // Per-collection view options (bottom bar)
  const OPTION_DEFAULTS = {
    groupByDay: legacyGroupByDay(),
    favOnly: false,
    includeSub: false,
    subCards: true,
    monthCards: true,
  };
  const CAPS = {
    all: ["groupByDay", "favOnly"],
    favorites: ["groupByDay"],
    album: ["groupByDay", "favOnly"],
    tag: ["groupByDay", "favOnly"],
    search: ["groupByDay", "favOnly"],
    hidden: ["groupByDay"],
    month: ["groupByDay", "favOnly"],
    year: ["groupByDay", "favOnly", "monthCards"],
    folder: ["groupByDay", "favOnly", "includeSub", "subCards"],
    albums: [],
    folders: [],
  };
  const MENU_ITEMS = {
    subCards: "Show sub-folders as cards",
    includeSub: "Include images of sub-folders",
    monthCards: "Show months as cards",
  };

  function collectionType() {
    const f = state.filter;
    if ((f.search || "").trim()) return "search";
    if (state.activeKey === "albums-overview") return "albums";
    if (state.activeKey === "folders-overview") return "folders";
    if (f.hidden_only) return "hidden";
    if (f.album_id != null) return "album";
    if (f.tag) return "tag";
    if (f.folder_rel) return "folder";
    if (f.year != null && f.month != null) return "month";
    if (f.year != null) return "year";
    if (state.activeKey === "favs") return "favorites";
    return "all";
  }
  const supports = (opt, type = collectionType()) => (CAPS[type] || []).includes(opt);
  function viewOpt(opt, type = collectionType()) {
    if (!supports(opt, type)) return false;
    return state.viewOpts[type]?.[opt] ?? OPTION_DEFAULTS[opt];
  }
  function setViewOpt(opt, value, type = collectionType()) {
    state.viewOpts[type] = { ...state.viewOpts[type], [opt]: value };
    try {
      localStorage.setItem("picauri.viewOpts", JSON.stringify(state.viewOpts));
    } catch {}
  }
  const favOnlyActive = () => viewOpt("favOnly");

  function closeViewMenu() {
    el("view-menu").classList.add("hidden");
    el("btn-view-menu").classList.remove("active");
  }

  function renderViewMenu() {
    const menu = el("view-menu");
    menu.innerHTML = "";
    for (const opt of Object.keys(MENU_ITEMS)) {
      if (!supports(opt)) continue;
      const item = document.createElement("button");
      item.type = "button";
      item.className = "ctx-item";
      const on = viewOpt(opt);
      item.innerHTML = `<span>${on ? "✓" : "&nbsp;&nbsp;"} ${MENU_ITEMS[opt]}</span>`;
      item.onclick = () => {
        setViewOpt(opt, !on);
        renderViewMenu();
        syncViewBar();
        loadPhotos();
      };
      menu.appendChild(item);
    }
  }

  function syncViewBar() {
    const show = (id, visible) => el(id).classList.toggle("hidden", !visible);
    const hasMenu = Object.keys(MENU_ITEMS).some((o) => supports(o));
    show("btn-fav-filter", supports("favOnly"));
    show("btn-group-day", supports("groupByDay"));
    show("btn-view-menu", hasMenu);
    el("btn-fav-filter").classList.toggle("active", favOnlyActive());
    el("btn-group-day").classList.toggle("active", viewOpt("groupByDay"));
    if (!hasMenu) closeViewMenu();
    else if (!el("view-menu").classList.contains("hidden")) renderViewMenu();
  }

  el("btn-fav-filter").onclick = () => {
    setViewOpt("favOnly", !favOnlyActive());
    syncViewBar();
    loadPhotos();
  };
  el("btn-group-day").onclick = () => {
    setViewOpt("groupByDay", !viewOpt("groupByDay"));
    syncViewBar();
    renderGrid();
  };
  el("btn-view-menu").onclick = (e) => {
    e.stopPropagation();
    const menu = el("view-menu");
    if (menu.classList.contains("hidden")) {
      renderViewMenu();
      menu.classList.remove("hidden");
      el("btn-view-menu").classList.add("active");
    } else {
      closeViewMenu();
    }
  };
  window.addEventListener("click", (e) => {
    if (!el("view-menu").contains(e.target)) closeViewMenu();
  });

  // SVG White-Balance Filter Helpers
  function hasWbOffset(r, g, b) {
    return Math.abs(r - 1) > 0.015 || Math.abs(g - 1) > 0.015 || Math.abs(b - 1) > 0.015;
  }

  function ensureWbFilter(id, r, g, b) {
    if (!hasWbOffset(r, g, b)) return "";
    const defs = el("wb-defs");
    const fid = `wb-p-${id}`;
    let filterEl = document.getElementById(fid);
    if (!filterEl) {
      filterEl = document.createElementNS("http://www.w3.org/2000/svg", "filter");
      filterEl.setAttribute("id", fid);
      filterEl.setAttribute("color-interpolation-filters", "sRGB");
      const mat = document.createElementNS("http://www.w3.org/2000/svg", "feColorMatrix");
      mat.setAttribute("type", "matrix");
      filterEl.appendChild(mat);
      defs.appendChild(filterEl);
    }
    const matrix = `${r.toFixed(4)} 0 0 0 0  0 ${g.toFixed(4)} 0 0 0  0 0 ${b.toFixed(4)} 0 0  0 0 0 1 0`;
    filterEl.firstChild.setAttribute("values", matrix);
    return `url(#${fid})`;
  }

  function updateTagDatalist() {
    const dl = el("tag-suggestions");
    dl.innerHTML = "";
    for (const t of state.allTags) {
      const opt = document.createElement("option");
      opt.value = t.name;
      dl.appendChild(opt);
    }
  }

  function updateSelectionUI() {
    const count = state.selectedIds.size;
    const clearBtn = el("btn-clear-sel");
    if (count > 0) {
      clearBtn.classList.remove("hidden");
      el("status-text").textContent = `${count} ${count === 1 ? "photo" : "photos"} selected (drag to album or right-click)`;
    } else {
      clearBtn.classList.add("hidden");
      const photoWord = state.photos.length === 1 ? "photo" : "photos";
      el("status-text").textContent = `${el("view-title").textContent} · ${state.photos.length} ${photoWord}`;
    }
    document.querySelectorAll(".photo-card").forEach((card) => {
      const id = Number(card.dataset.photoId);
      const isSel = state.selectedIds.has(id);
      card.classList.toggle("selected", isSel);
      const chk = card.querySelector(".card-check");
      if (chk) chk.textContent = isSel ? "✓" : "";
    });
    document.querySelectorAll(".day-select-btn").forEach((btn) => {
      const ids = btn._dayPhotoIds || [];
      const allSelected = ids.length > 0 && ids.every((id) => state.selectedIds.has(id));
      btn.textContent = allSelected ? "Deselect" : "Select all";
    });
  }

  function clearSelection() {
    if (state.selectedIds.size === 0) return;
    state.selectedIds.clear();
    state.lastSelectedIdx = -1;
    updateSelectionUI();
  }

  el("btn-clear-sel").onclick = clearSelection;

  function toggleSelectionAt(idx, { range = false, forceSelect = false } = {}) {
    const p = state.photos[idx];
    if (!p) return;
    if (range && state.lastSelectedIdx >= 0 && state.lastSelectedIdx < state.photos.length) {
      const from = Math.min(state.lastSelectedIdx, idx);
      const to = Math.max(state.lastSelectedIdx, idx);
      for (let i = from; i <= to; i++) {
        state.selectedIds.add(state.photos[i].id);
      }
    } else if (forceSelect) {
      state.selectedIds.add(p.id);
    } else if (state.selectedIds.has(p.id)) {
      state.selectedIds.delete(p.id);
    } else {
      state.selectedIds.add(p.id);
    }
    state.lastSelectedIdx = idx;
    updateSelectionUI();
  }

  async function addIdsToAlbum(albumId, photoIds) {
    if (!photoIds.length) return;
    await invoke("add_photos_to_album", { albumId, photoIds });
    await refreshSidebar();
    const alb = state.albums.find((a) => a.id === albumId);
    el("status-text").textContent = `Added ${photoIds.length} ${photoIds.length === 1 ? "photo" : "photos"} to "${alb?.name ?? "Album"}"`;
    if (state.filter.album_id === albumId) {
      await loadPhotos();
    }
  }

  async function refreshSidebar() {
    const tree = await invoke("get_sidebar_tree");
    el("count-all").textContent = tree.total;
    state.libraryTotal = tree.total;
    el("count-favs").textContent = tree.favorites ?? 0;
    state.hiddenCount = tree.hidden ?? 0;
    state.allTags = tree.tags || [];
    state.albums = tree.albums || [];
    state.roots = tree.roots || [];
    state.settings = tree.settings || { main_root_id: null, import_pattern: "{yyyy}/{yyyy}-{MM}" };
    updateTagDatalist();
    if (!el("folder-modal").classList.contains("hidden")) {
      renderFolderManager();
    }

    el("nav-all").classList.toggle("active", state.activeKey === "all");
    el("nav-favs").classList.toggle("active", state.activeKey === "favs");
    el("nav-albums-head")?.classList.toggle("active", state.activeKey === "albums-overview");
    el("nav-folders-head")?.classList.toggle("active", state.activeKey === "folders-overview");

    // Years & Months
    const yearsTree = el("years-tree");
    yearsTree.innerHTML = "";
    if (!state.didAutoExpandYear && tree.years.length > 0) {
      state.expandedYears.add(tree.years[0].year);
      state.didAutoExpandYear = true;
    }
    for (const y of tree.years) {
      const isExpanded = state.expandedYears.has(y.year);
      const yBtn = document.createElement("button");
      yBtn.className = `nav-item ${state.activeKey === `y:${y.year}` ? "active" : ""}`;
      yBtn.innerHTML = `
        <span class="nav-label">${isExpanded ? "▾" : "▸"} ${y.year}</span>
        <span class="count">${y.count}</span>
      `;
      yBtn.onclick = () => {
        if (state.expandedYears.has(y.year)) state.expandedYears.delete(y.year);
        else state.expandedYears.add(y.year);
        selectFilter(
          `y:${y.year}`,
          { year: y.year, month: null, folder_rel: null, favorites_only: false, tag: null, album_id: null },
          `${y.year}`
        );
      };
      yearsTree.appendChild(yBtn);

      if (isExpanded) {
        for (const m of y.months) {
          const mKey = `ym:${y.year}-${m.month}`;
          const mBtn = document.createElement("button");
          mBtn.className = `nav-item sub ${state.activeKey === mKey ? "active" : ""}`;
          mBtn.innerHTML = `
            <span class="nav-label">${MONTH_NAMES[m.month] || m.month}</span>
            <span class="count">${m.count}</span>
          `;
          mBtn.onclick = () => {
            selectFilter(
              mKey,
              { year: y.year, month: m.month, folder_rel: null, favorites_only: false, tag: null, album_id: null },
              `${y.year} · ${MONTH_NAMES[m.month] || m.month}`
            );
          };
          yearsTree.appendChild(mBtn);
        }
      }
    }

    // Tags
    const tagsSection = el("tags-section");
    const tagsTree = el("tags-tree");
    tagsTree.innerHTML = "";
    if (state.allTags.length > 0) {
      tagsSection.classList.remove("hidden");
      for (const t of state.allTags) {
        const tKey = `t:${t.name}`;
        const tBtn = document.createElement("button");
        tBtn.className = `nav-item ${state.activeKey === tKey ? "active" : ""}`;
        tBtn.innerHTML = `
          <span class="nav-label"># ${t.name}</span>
          <span class="count">${t.count}</span>
        `;
        tBtn.onclick = () => {
          selectFilter(
            tKey,
            { year: null, month: null, folder_rel: null, favorites_only: false, tag: t.name, album_id: null },
            `# ${t.name}`
          );
        };
        tagsTree.appendChild(tBtn);
      }
    } else {
      tagsSection.classList.add("hidden");
    }

    // Virtual Albums (also Drag & Drop targets)
    const albumsTree = el("albums-tree");
    albumsTree.innerHTML = "";
    for (const a of state.albums) {
      const aKey = `alb:${a.id}`;
      const row = document.createElement("button");
      row.className = `nav-item album-item ${state.activeKey === aKey ? "active" : ""}`;
      row.title = a.name;

      const label = document.createElement("span");
      label.className = "nav-label";
      label.textContent = a.name;

      const right = document.createElement("span");
      right.className = "album-right";

      const actions = document.createElement("span");
      actions.className = "album-actions";

      const cnt = document.createElement("span");
      cnt.className = "count";
      cnt.textContent = String(a.count);

      const editBtn = document.createElement("span");
      editBtn.className = "album-edit";
      editBtn.title = "Edit album info & cover";
      editBtn.textContent = "✎";
      editBtn.onclick = (e) => {
        e.stopPropagation();
        openAlbumModal(a);
      };

      const del = document.createElement("span");
      del.className = "album-del";
      del.title = "Delete virtual album";
      del.textContent = "×";
      del.onclick = async (e) => {
        e.stopPropagation();
        await invoke("delete_album", { albumId: a.id });
        if (state.filter.album_id === a.id) {
          await selectFilter("all", { year: null, month: null, folder_rel: null, favorites_only: false, tag: null, album_id: null }, "All Photos");
        } else {
          await refreshSidebar();
          if (state.activeKey === "albums-overview") await loadPhotos();
        }
      };

      actions.appendChild(editBtn);
      actions.appendChild(del);
      right.appendChild(actions);
      right.appendChild(cnt);
      row.appendChild(label);
      row.appendChild(right);

      row.onclick = () => {
        selectFilter(
          aKey,
          { year: null, month: null, folder_rel: null, favorites_only: false, tag: null, album_id: a.id },
          `Album: ${a.name}`
        );
      };

      row.addEventListener("dragover", (e) => {
        if (e.dataTransfer?.types.includes("application/x-fotokiste-ids")) {
          e.preventDefault();
          row.classList.add("drag-over");
        }
      });
      row.addEventListener("dragleave", () => row.classList.remove("drag-over"));
      row.addEventListener("drop", async (e) => {
        e.preventDefault();
        row.classList.remove("drag-over");
        const raw = e.dataTransfer?.getData("application/x-fotokiste-ids");
        if (!raw) return;
        try {
          const ids = JSON.parse(raw);
          if (Array.isArray(ids) && ids.length > 0) {
            await addIdsToAlbum(a.id, ids);
          }
        } catch { /* ignore */ }
      });

      albumsTree.appendChild(row);
    }

    // Hierarchical collapsible Folders tree
    const foldersTree = el("folders-tree");
    foldersTree.innerHTML = "";
    const rootNode = { name: "", fullPath: "", totalCount: 0, coverPhotoId: null, children: new Map() };
    for (const f of tree.folders) {
      const parts = f.folder_rel.split("/").filter(Boolean);
      let cur = rootNode;
      let acc = "";
      for (const part of parts) {
        acc = acc ? `${acc}/${part}` : part;
        if (!cur.children.has(part)) {
          cur.children.set(part, {
            name: part,
            fullPath: acc,
            totalCount: 0,
            coverPhotoId: null,
            rootIds: new Set(),
            children: new Map(),
          });
        }
        cur = cur.children.get(part);
        cur.totalCount += f.count;
        for (const rid of f.root_ids || []) cur.rootIds.add(rid);
        if (cur.coverPhotoId == null && f.cover_photo_id != null) {
          cur.coverPhotoId = f.cover_photo_id;
        }
      }
    }
    state.years = tree.years || [];
    state.folderTree = rootNode;

    if (!state.didAutoExpandFolders && rootNode.children.size > 0) {
      if (rootNode.children.size <= 3) {
        for (const child of rootNode.children.values()) {
          if (child.children.size > 0) state.expandedFolders.add(child.fullPath);
        }
      }
      state.didAutoExpandFolders = true;
    }

    function pruneEmptyFolders(node) {
      for (const [name, child] of Array.from(node.children)) {
        pruneEmptyFolders(child);
        if (child.totalCount === 0 && child.children.size === 0) node.children.delete(name);
      }
    }
    pruneEmptyFolders(rootNode);

    function renderFolderNode(node, depth) {
      const hasChildren = node.children.size > 0;
      const isExpanded = state.expandedFolders.has(node.fullPath);
      const fKey = `f:${node.fullPath}`;

      const fBtn = document.createElement("button");
      fBtn.className = `nav-item ${state.activeKey === fKey ? "active" : ""}`;
      fBtn.style.paddingLeft = `${10 + depth * 13}px`;
      fBtn.title = node.fullPath;

      const left = document.createElement("span");
      left.style.display = "inline-flex";
      left.style.alignItems = "center";
      left.style.minWidth = "0";
      left.style.flex = "1";

      if (hasChildren) {
        const arrow = document.createElement("span");
        arrow.className = "folder-toggle";
        arrow.textContent = isExpanded ? "▾" : "▸";
        arrow.title = isExpanded ? "Collapse" : "Expand";
        arrow.onclick = (e) => {
          e.stopPropagation();
          if (state.expandedFolders.has(node.fullPath)) state.expandedFolders.delete(node.fullPath);
          else state.expandedFolders.add(node.fullPath);
          refreshSidebar();
        };
        left.appendChild(arrow);
      } else {
        const sp = document.createElement("span");
        sp.className = "folder-spacer";
        left.appendChild(sp);
      }

      const label = document.createElement("span");
      label.className = "nav-label";
      label.textContent = node.name;
      left.appendChild(label);

      const cnt = document.createElement("span");
      cnt.className = "count";
      cnt.textContent = String(node.totalCount);

      fBtn.appendChild(left);
      if (node.rootIds.size > 0 && [...node.rootIds].every(rootOffline)) {
        const dot = document.createElement("span");
        dot.className = "offline-dot";
        dot.title = "Offline: folder not reachable";
        dot.innerHTML = OFFLINE_SVG;
        fBtn.appendChild(dot);
      }
      fBtn.appendChild(cnt);
      fBtn.onclick = () => {
        if (hasChildren && !isExpanded) {
          state.expandedFolders.add(node.fullPath);
        }
        selectFilter(
          fKey,
          { year: null, month: null, folder_rel: node.fullPath, favorites_only: false, tag: null, album_id: null },
          node.fullPath
        );
      };
      fBtn.addEventListener("contextmenu", (e) => {
        e.preventDefault();
        openFolderCtxMenu(e.clientX, e.clientY, node);
      });
      foldersTree.appendChild(fBtn);

      if (hasChildren && isExpanded) {
        const sortedChildren = Array.from(node.children.values()).sort((a, b) =>
          b.name.localeCompare(a.name, undefined, { numeric: true, sensitivity: "base" })
        );
        for (const child of sortedChildren) {
          renderFolderNode(child, depth + 1);
        }
      }
    }

    const topFolders = Array.from(rootNode.children.values()).sort((a, b) =>
      b.name.localeCompare(a.name, undefined, { numeric: true, sensitivity: "base" })
    );
    for (const child of topFolders) {
      renderFolderNode(child, 0);
    }
  }

  // New album inline creator
  function openNewAlbumInput(photoIdsToAssign = null) {
    state.pendingAlbumPhotoIds = photoIdsToAssign;
    const row = el("album-new-row");
    const input = el("album-new-input");
    row.classList.remove("hidden");
    input.value = "";
    input.focus();
  }

  el("btn-new-album").onclick = (e) => {
    e.stopPropagation();
    const albSection = document.querySelector('.nav-section[data-section="albums"]');
    if (albSection?.classList.contains("collapsed")) {
      albSection.classList.remove("collapsed");
      state.collapsedSections.delete("albums");
      localStorage.setItem("fotokiste.collapsedSections", JSON.stringify(Array.from(state.collapsedSections)));
      const arrow = albSection.querySelector(".sec-arrow");
      if (arrow) arrow.textContent = "▾";
    }
    const row = el("album-new-row");
    if (row.classList.contains("hidden")) openNewAlbumInput(null);
    else row.classList.add("hidden");
  };

  // Collapsible sidebar sections (Zeit, Tags, Alben, Ordner)
  function applySectionCollapseUI() {
    document.querySelectorAll(".nav-section[data-section]").forEach((sec) => {
      const key = sec.dataset.section;
      const collapsed = state.collapsedSections.has(key);
      sec.classList.toggle("collapsed", collapsed);
      const arrow = sec.querySelector(".sec-arrow");
      if (arrow) arrow.textContent = collapsed ? "▸" : "▾";
    });
  }
  try {
    if (!localStorage.getItem("picauri.tagsCollapsedDefault")) {
      state.collapsedSections.add("tags");
      localStorage.setItem("fotokiste.collapsedSections", JSON.stringify(Array.from(state.collapsedSections)));
      localStorage.setItem("picauri.tagsCollapsedDefault", "1");
    }
  } catch {}
  applySectionCollapseUI();
  function setSectionCollapsed(key, collapsed) {
    if (collapsed) state.collapsedSections.add(key);
    else state.collapsedSections.delete(key);
    localStorage.setItem("fotokiste.collapsedSections", JSON.stringify(Array.from(state.collapsedSections)));
    applySectionCollapseUI();
  }
  document.querySelectorAll(".nav-section-toggle[data-toggle]").forEach((hdr) => {
    hdr.onclick = () => {
      const key = hdr.dataset.toggle;
      setSectionCollapsed(key, !state.collapsedSections.has(key));
    };
  });
  el("nav-albums-head").onclick = (e) => {
    e.stopPropagation();
    setSectionCollapsed("albums", false);
    selectFilter(
      "albums-overview",
      { year: null, month: null, folder_rel: null, favorites_only: false, tag: null, album_id: null },
      "Albums"
    );
  };
  el("nav-folders-head").onclick = (e) => {
    e.stopPropagation();
    setSectionCollapsed("folders", false);
    selectFilter(
      "folders-overview",
      { year: null, month: null, folder_rel: null, favorites_only: false, tag: null, album_id: null },
      "Folders"
    );
  };

  el("album-new-input").addEventListener("keydown", async (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      const name = e.target.value.trim();
      if (!name) return;
      const alb = await invoke("create_album", { name });
      el("album-new-row").classList.add("hidden");
      e.target.value = "";
      const pending = state.pendingAlbumPhotoIds;
      state.pendingAlbumPhotoIds = null;
      if (pending && pending.length > 0) {
        await addIdsToAlbum(alb.id, pending);
      } else {
        await refreshSidebar();
      }
      if (state.activeKey === "albums-overview") await loadPhotos();
    } else if (e.key === "Escape") {
      state.pendingAlbumPhotoIds = null;
      el("album-new-row").classList.add("hidden");
    }
  });

  function syncAlbumMetaBar() {
    const bar = el("album-meta-bar");
    const covImg = el("alb-cover-img");
    const alb = state.filter.album_id != null
      ? state.albums.find((a) => a.id === state.filter.album_id)
      : null;
    if (!alb) {
      bar.classList.add("hidden");
      covImg.classList.add("hidden");
      return;
    }
    if (alb.cover_photo_id != null) {
      covImg.src = photoUrl("thumb", alb.cover_photo_id);
      covImg.classList.remove("hidden");
      covImg.onclick = () => openAlbumModal(alb);
    } else {
      covImg.classList.add("hidden");
    }
    el("alb-date").value = alb.album_date || "";
    el("alb-loc").value = alb.location || "";
    el("alb-desc").value = alb.description || "";
    bar.classList.remove("hidden");
  }

  async function saveActiveAlbumMeta() {
    if (state.filter.album_id == null) return;
    const alb = state.albums.find((a) => a.id === state.filter.album_id);
    if (!alb) return;
    const updated = await invoke("update_album_meta", {
      albumId: alb.id,
      name: alb.name,
      albumDate: el("alb-date").value,
      location: el("alb-loc").value,
      description: el("alb-desc").value,
    });
    Object.assign(alb, updated);
  }

  ["alb-date", "alb-loc", "alb-desc"].forEach((id) => {
    const inp = el(id);
    inp.addEventListener("change", saveActiveAlbumMeta);
    inp.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        inp.blur();
      }
    });
  });

  async function selectFilter(key, partialFilter, title) {
    state.activeKey = key;
    state.filter = { ...state.filter, hidden_only: false, ...partialFilter };
    state.selectedIds.clear();
    state.lastSelectedIdx = -1;
    if (title) {
      el("view-title").textContent = title;
    }
    await refreshSidebar();
    syncAlbumMetaBar();
    await loadPhotos();
  }

  async function toggleFavoriteOnPhoto(photo, cardStarBtn = null) {
    const newVal = await invoke("toggle_favorite", { photoId: photo.id });
    photo.is_favorite = Boolean(newVal);
    if (cardStarBtn) {
      cardStarBtn.classList.toggle("is-fav", photo.is_favorite);
      cardStarBtn.textContent = photo.is_favorite ? "★" : "☆";
    }
    if (state.lightboxIndex >= 0 && state.photos[state.lightboxIndex]?.id === photo.id) {
      renderLightboxFav(photo);
    }
    await refreshSidebar();
    if (state.activeKey === "favs" || favOnlyActive()) {
      if (!photo.is_favorite) {
        await loadPhotos();
      }
    }
  }

  // Context Menu
  function closeCtxMenu() {
    el("ctx-menu").classList.add("hidden");
  }

  function placeCtxMenu(menu, x, y) {
    menu.classList.remove("hidden");
    const rect = menu.getBoundingClientRect();
    menu.style.left = `${Math.max(8, Math.min(x, window.innerWidth - rect.width - 8))}px`;
    menu.style.top = `${Math.max(8, Math.min(y, window.innerHeight - rect.height - 8))}px`;
  }

  function openFolderCtxMenu(x, y, node) {
    const menu = el("ctx-menu");
    menu.innerHTML = "";
    const scanBtn = document.createElement("button");
    scanBtn.className = "ctx-item";
    scanBtn.title = "Look for new, changed and removed photos in this folder and its subfolders";
    scanBtn.innerHTML = "<span>Scan folder</span>";
    scanBtn.onclick = async () => {
      closeCtxMenu();
      try {
        const started = await invoke("scan_folder", { folderRel: node.fullPath });
        el("status-text").textContent = started
          ? `Scanning "${node.name}"...`
          : "A scan is already running - try again when it is done";
      } catch (err) {
        el("status-text").textContent = String(err);
      }
    };
    menu.appendChild(scanBtn);
    const btn = document.createElement("button");
    btn.className = "ctx-item";
    btn.title = "Hide this folder and its subfolders from all views; unhide later in Settings";
    btn.innerHTML = "<span>Hide folder</span>";
    btn.onclick = async () => {
      closeCtxMenu();
      const n = await invoke("set_folder_hidden", { folderRel: node.fullPath, hidden: true });
      el("status-text").textContent = `Hid folder "${node.name}" (${n} ${n === 1 ? "photo" : "photos"}) - unhide it in Settings`;
      const active = state.filter.folder_rel;
      if (active && (active === node.fullPath || active.startsWith(`${node.fullPath}/`))) {
        await selectFilter("all", { year: null, month: null, folder_rel: null, favorites_only: false, tag: null, album_id: null }, "All Photos");
      } else {
        await loadPhotos();
      }
      await refreshSidebar();
    };
    menu.appendChild(btn);
    placeCtxMenu(menu, x, y);
  }

  function openCtxMenu(x, y, clickedPhoto, clickedIdx) {
    const menu = el("ctx-menu");
    menu.innerHTML = "";

    const targetIds = state.selectedIds.has(clickedPhoto.id)
      ? Array.from(state.selectedIds)
      : [clickedPhoto.id];
    const targetPhotos = state.photos.filter((p) => targetIds.includes(p.id));

    const addItem = (label, handler, rightText = "") => {
      const btn = document.createElement("button");
      btn.className = "ctx-item";
      btn.innerHTML = `<span>${label}</span>${rightText ? `<span class="count">${rightText}</span>` : ""}`;
      btn.onclick = async () => {
        closeCtxMenu();
        await handler();
      };
      menu.appendChild(btn);
    };

    const addSep = () => {
      const s = document.createElement("div");
      s.className = "ctx-sep";
      menu.appendChild(s);
    };

    const addLabel = (txt) => {
      const d = document.createElement("div");
      d.className = "ctx-label";
      d.textContent = txt;
      menu.appendChild(d);
    };

    addItem("Open", () => openLightbox(clickedIdx, false));
    const allFav = targetPhotos.every((p) => p.is_favorite);
    addItem(allFav ? "☆ Remove favorite" : "★ Mark as favorite", async () => {
      for (const p of targetPhotos) {
        if (allFav ? p.is_favorite : !p.is_favorite) {
          await invoke("toggle_favorite", { photoId: p.id });
        }
      }
      await refreshSidebar();
      await loadPhotos();
    }, targetIds.length > 1 ? `${targetIds.length}` : "");

    addSep();
    addLabel(targetIds.length > 1 ? `Add to album (${targetIds.length} photos)` : "Add to album");
    for (const a of state.albums) {
      addItem(`+ ${a.name}`, () => addIdsToAlbum(a.id, targetIds), String(a.count));
    }
    addItem("⊕ New album...", () => openNewAlbumInput(targetIds));

    addSep();
    const tagRow = document.createElement("button");
    tagRow.className = "ctx-item";
    tagRow.innerHTML = `<span># Add tag...</span>${targetIds.length > 1 ? `<span class="count">${targetIds.length}</span>` : ""}`;
    tagRow.onclick = (e) => {
      e.stopPropagation();
      const input = document.createElement("input");
      input.type = "text";
      input.className = "ctx-tag-input";
      input.placeholder = targetIds.length > 1 ? `Tag for ${targetIds.length} photos` : "Tag";
      input.setAttribute("list", "tag-suggestions");
      let done = false;
      const commit = async () => {
        const name = input.value.trim();
        if (done || !name) return;
        done = true;
        closeCtxMenu();
        for (const id of targetIds) {
          await invoke("add_photo_tag", { photoId: id, tagName: name });
        }
        el("status-text").textContent = `Tagged ${targetIds.length} ${targetIds.length === 1 ? "photo" : "photos"} with "${name}"`;
        await refreshSidebar();
        await loadPhotos();
      };
      input.addEventListener("keydown", (ev) => {
        ev.stopPropagation();
        if (ev.key === "Enter") {
          ev.preventDefault();
          commit();
        } else if (ev.key === "Escape") {
          closeCtxMenu();
        }
      });
      input.addEventListener("input", (ev) => {
        if (!ev.inputType || ev.inputType === "insertReplacementText") {
          const val = input.value.trim().toLowerCase();
          if (state.allTags.some((t) => t.name.toLowerCase() === val)) commit();
        }
      });
      tagRow.replaceWith(input);
      input.focus();
    };
    menu.appendChild(tagRow);

    if (state.filter.album_id != null) {
      const curAlbId = state.filter.album_id;
      const curAlb = state.albums.find((a) => a.id === curAlbId);
      const isCover = curAlb?.cover_photo_id === clickedPhoto.id;
      addSep();
      addItem(isCover ? "✓ Album cover" : "★ Set as album cover", async () => {
        const updated = await invoke("set_album_cover", {
          albumId: curAlbId,
          photoId: clickedPhoto.id,
        });
        if (curAlb) Object.assign(curAlb, updated);
        await refreshSidebar();
        syncAlbumMetaBar();
        el("status-text").textContent = `Album cover set to ${clickedPhoto.filename}`;
      });
      addItem("Remove from this album", async () => {
        await invoke("remove_photos_from_album", { albumId: curAlbId, photoIds: targetIds });
        state.selectedIds.clear();
        await refreshSidebar();
        syncAlbumMetaBar();
        await loadPhotos();
      });
    }

    addSep();
    const isHiddenView = Boolean(state.filter.hidden_only);
    addItem(isHiddenView ? "Unhide" : "Hide (H)", async () => {
      await invoke("set_photos_hidden", { photoIds: targetIds, hidden: !isHiddenView });
      state.selectedIds.clear();
      await refreshSidebar();
      await loadPhotos();
    }, targetIds.length > 1 ? `${targetIds.length}` : "");
    if (isHiddenView && clickedPhoto.folder_rel) {
      const folderName = clickedPhoto.folder_rel.split("/").pop();
      addItem(`Unhide folder "${folderName}"`, async () => {
        await invoke("set_folder_hidden", { folderRel: clickedPhoto.folder_rel, hidden: false });
        state.selectedIds.clear();
        await refreshSidebar();
        await loadPhotos();
      });
    }
    addItem("Show in Explorer", () => invoke("reveal_in_explorer", { photoId: clickedPhoto.id }));
    addItem("Delete...", async () => {
      const gone = await deletePhotoFiles(targetIds);
      if (gone.length === 0) return;
      state.selectedIds.clear();
      await refreshSidebar();
      await loadPhotos();
    }, targetIds.length > 1 ? `${targetIds.length}` : "");

    placeCtxMenu(menu, x, y);
  }

  window.addEventListener("click", (e) => {
    const menu = el("ctx-menu");
    if (!menu.classList.contains("hidden") && !menu.contains(e.target)) {
      closeCtxMenu();
    }
  });

  function formatDayHeading(dayKey) {
    if (!dayKey || dayKey === "Unknown") return "Unknown date";
    const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(dayKey);
    if (!m) return dayKey;
    const dt = new Date(Number(m[1]), Number(m[2]) - 1, Number(m[3]));
    if (Number.isNaN(dt.getTime())) return dayKey;
    return dt.toLocaleDateString(undefined, {
      weekday: "short",
      year: "numeric",
      month: "short",
      day: "numeric",
    });
  }

  let loadingTimer = null;
  function setGridLoading(active) {
    const main = document.querySelector(".main-area");
    const sp = el("view-spinner");
    clearTimeout(loadingTimer);
    if (active) {
      loadingTimer = setTimeout(() => {
        sp.classList.remove("hidden");
        main?.classList.add("is-loading");
      }, 120);
    } else {
      sp.classList.add("hidden");
      main?.classList.remove("is-loading");
    }
  }

  function sortedFolderChildren(node) {
    if (!node?.children) return [];
    return Array.from(node.children.values()).sort((a, b) =>
      b.name.localeCompare(a.name, undefined, { numeric: true, sensitivity: "base" })
    );
  }

  function findFolderNode(fullPath) {
    if (!state.folderTree || !fullPath) return null;
    let cur = state.folderTree;
    for (const part of fullPath.split("/").filter(Boolean)) {
      cur = cur.children.get(part);
      if (!cur) return null;
    }
    return cur;
  }

  function getSubcollectionsForView() {
    const type = collectionType();
    if (type === "albums") {
      return { kind: "albums", items: state.albums };
    }
    if (type === "folders") {
      return { kind: "folders", items: sortedFolderChildren(state.folderTree), parentFolder: "" };
    }
    if (favOnlyActive()) return null;
    if (type === "folder" && viewOpt("subCards")) {
      const node = findFolderNode(state.filter.folder_rel);
      const children = sortedFolderChildren(node);
      if (children.length > 0) {
        return { kind: "folders", items: children, parentFolder: node.fullPath };
      }
    }
    if (type === "year" && viewOpt("monthCards")) {
      const y = state.years.find((yr) => yr.year === state.filter.year);
      if (y?.months?.length > 0) {
        return { kind: "months", items: y.months, year: y.year };
      }
    }
    return null;
  }

  function renderCollectionGrid(sub) {
    const colGrid = el("collection-grid");
    colGrid.innerHTML = "";
    if (!sub || sub.items.length === 0) {
      colGrid.classList.add("hidden");
      return 0;
    }
    colGrid.classList.remove("hidden");
    const frag = document.createDocumentFragment();

    for (const item of sub.items) {
      const card = document.createElement("button");
      card.type = "button";
      card.className = "collection-card";
      card.title = sub.kind === "folders" ? item.fullPath : (item.name ?? "");

      const thumb = document.createElement("div");
      thumb.className = "collection-thumb";
      const coverId = sub.kind === "folders" ? item.coverPhotoId : item.cover_photo_id;
      if (coverId != null) {
        const img = document.createElement("img");
        img.loading = "lazy";
        img.decoding = "async";
        img.src = photoUrl("thumb", coverId);
        img.alt = "";
        thumb.appendChild(img);
      } else {
        thumb.textContent = sub.kind === "albums" ? "▤" : "📁";
      }

      const info = document.createElement("div");
      info.className = "collection-info";
      const title = document.createElement("div");
      title.className = "collection-title";
      const subText = document.createElement("div");
      subText.className = "collection-sub";

      if (sub.kind === "albums") {
        title.textContent = item.name;
        const metaBits = [item.album_date, item.location, `${item.count} ${item.count === 1 ? "photo" : "photos"}`].filter(Boolean);
        subText.textContent = metaBits.join(" · ");
        card.onclick = () => {
          selectFilter(
            `alb:${item.id}`,
            { year: null, month: null, folder_rel: null, favorites_only: false, tag: null, album_id: item.id },
            `Album: ${item.name}`
          );
        };
        const editBtn = document.createElement("span");
        editBtn.className = "collection-edit-btn";
        editBtn.title = "Edit album info & cover";
        editBtn.textContent = "✎";
        editBtn.onclick = (e) => {
          e.stopPropagation();
          openAlbumModal(item);
        };
        card.appendChild(editBtn);
      } else if (sub.kind === "folders") {
        title.textContent = item.name;
        const subCount = item.children?.size || 0;
        const cntLabel = `${item.totalCount} ${item.totalCount === 1 ? "photo" : "photos"}`;
        subText.textContent = subCount > 0 ? `${subCount} subfolders · ${cntLabel}` : cntLabel;
        card.onclick = () => {
          state.expandedFolders.add(item.fullPath);
          selectFilter(
            `f:${item.fullPath}`,
            { year: null, month: null, folder_rel: item.fullPath, favorites_only: false, tag: null, album_id: null },
            item.fullPath
          );
        };
      } else if (sub.kind === "months") {
        title.textContent = `${MONTH_NAMES[item.month] || item.month} ${sub.year}`;
        subText.textContent = `${item.count} ${item.count === 1 ? "photo" : "photos"}`;
        card.onclick = () => {
          state.expandedYears.add(sub.year);
          selectFilter(
            `ym:${sub.year}-${item.month}`,
            { year: sub.year, month: item.month, folder_rel: null, favorites_only: false, tag: null, album_id: null },
            `${sub.year} · ${MONTH_NAMES[item.month] || item.month}`
          );
        };
      }

      info.appendChild(title);
      info.appendChild(subText);
      card.appendChild(thumb);
      card.appendChild(info);
      frag.appendChild(card);
    }

    colGrid.appendChild(frag);
    return sub.items.length;
  }

  const rootOffline = (rootId) => state.offlineRoots.has(rootId);

  function applyCardOffline(card, p) {
    const off = rootOffline(p.root_id);
    card.classList.toggle("offline", off);
    const badge = card.querySelector(".card-offline");
    if (off && !badge) {
      const b = document.createElement("span");
      b.className = "card-offline";
      b.title = "Offline: original not available";
      b.innerHTML = OFFLINE_SVG;
      card.appendChild(b);
    } else if (!off && badge) {
      badge.remove();
    }
  }

  function offlineRootNames() {
    return state.roots
      .filter((r) => rootOffline(r.id))
      .map((r) => r.path.split(/[\\/]/).filter(Boolean).pop() || r.path);
  }

  function renderOfflineUI() {
    const names = offlineRootNames();
    const note = el("offline-note");
    note.classList.toggle("hidden", names.length === 0);
    note.innerHTML = names.length ? `${OFFLINE_SVG} Offline: ${names.join(", ")}` : "";
    const byId = new Map(state.photos.map((p) => [p.id, p]));
    document.querySelectorAll(".photo-card").forEach((card) => {
      const p = byId.get(Number(card.dataset.photoId));
      if (p) applyCardOffline(card, p);
    });
    if (state.lightboxIndex >= 0) renderLightboxPhoto();
  }

  async function refreshRootStatus() {
    if (!state.roots.some((r) => r.is_remote)) {
      if (state.offlineRoots.size > 0) {
        state.offlineRoots = new Set();
        renderOfflineUI();
      }
      return;
    }
    const statuses = await invoke("check_roots").catch(() => null);
    if (!statuses) return;
    const next = new Set(statuses.filter((s) => !s.online).map((s) => s.root_id));
    const changed = next.size !== state.offlineRoots.size || [...next].some((id) => !state.offlineRoots.has(id));
    state.offlineRoots = next;
    if (changed) {
      renderOfflineUI();
      await refreshSidebar();
    }
  }

  // A thumbnail that fails to load is rebuilt in the background; the card reloads when it is ready.
  const thumbRequests = new Set();
  let thumbRequestTimer = null;
  function requestThumb(id) {
    thumbRequests.add(id);
    clearTimeout(thumbRequestTimer);
    thumbRequestTimer = setTimeout(() => {
      const ids = Array.from(thumbRequests);
      thumbRequests.clear();
      invoke("ensure_thumbs", { photoIds: ids }).catch(() => {});
    }, 300);
  }

  function createPhotoCard(p, idx, isSearching) {
    const card = document.createElement("div");
    const isSel = state.selectedIds.has(p.id);
    card.className = `photo-card${isSel ? " selected" : ""}`;
    card.dataset.photoId = String(p.id);
    card.draggable = true;
    const cap = (p.caption || "").trim();
    card.title = `${p.filename}\n${p.taken_at}${cap ? `\n${cap}` : ""}${p.tags?.length ? `\nTags: ${p.tags.join(", ")}` : ""}`;

    const img = document.createElement("img");
    img.loading = "lazy";
    img.decoding = "async";
    img.crossOrigin = "anonymous";
    img.src = photoUrl("thumb", p.id);
    img.alt = p.filename;
    img.addEventListener("error", () => requestThumb(p.id), { once: true });
    const wbFilter = ensureWbFilter(p.id, p.wb_r ?? 1, p.wb_g ?? 1, p.wb_b ?? 1);
    if (wbFilter) img.style.filter = wbFilter;

    const chk = document.createElement("button");
    chk.className = "card-check";
    chk.title = "Select (Click / Shift+Click)";
    chk.textContent = isSel ? "✓" : "";
    chk.onclick = (e) => {
      e.stopPropagation();
      toggleSelectionAt(idx, { range: e.shiftKey });
    };

    const star = document.createElement("button");
    star.className = `card-fav ${p.is_favorite ? "is-fav" : ""}`;
    star.title = "Favorite (F)";
    star.textContent = p.is_favorite ? "★" : "☆";
    star.onclick = (e) => {
      e.stopPropagation();
      toggleFavoriteOnPhoto(p, star);
    };

    card.appendChild(img);
    if (isSearching && cap) {
      const capEl = document.createElement("div");
      capEl.className = "card-caption";
      capEl.textContent = cap;
      card.appendChild(capEl);
    }
    card.appendChild(chk);
    card.appendChild(star);
    applyCardOffline(card, p);

    card.onclick = (e) => {
      if (e.ctrlKey || e.metaKey || e.shiftKey || state.selectedIds.size > 0) {
        toggleSelectionAt(idx, { range: e.shiftKey });
      } else {
        openLightbox(idx, false);
      }
    };

    card.ondblclick = () => openLightbox(idx, false);

    card.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      if (!state.selectedIds.has(p.id)) {
        state.selectedIds.clear();
        state.selectedIds.add(p.id);
        state.lastSelectedIdx = idx;
        updateSelectionUI();
      }
      openCtxMenu(e.clientX, e.clientY, p, idx);
    });

    card.addEventListener("dragstart", (e) => {
      const ids = state.selectedIds.has(p.id) ? Array.from(state.selectedIds) : [p.id];
      e.dataTransfer?.setData("application/x-fotokiste-ids", JSON.stringify(ids));
      if (e.dataTransfer) e.dataTransfer.effectAllowed = "copy";
    });

    return card;
  }

  function renderEmptyView(visible) {
    const box = el("empty-view");
    box.classList.toggle("hidden", !visible);
    if (!visible) return;
    const favOn = Boolean(state.filter.favorites_only || favOnlyActive());
    const query = (state.filter.search || "").trim();
    let title = "No photos here";
    if (query) title = `No results for "${query}"`;
    else if (favOn) title = "No favorites in this view";
    el("empty-view-title").textContent = title;
  }

  let gridRenderSeq = 0;
  function renderGrid({ collectionMode = false, collectionCount = 0 } = {}) {
    const renderId = ++gridRenderSeq;
    const photos = state.photos;
    if (!collectionMode) {
      el("view-count").textContent = `${photos.length} ${photos.length === 1 ? "photo" : "photos"}`;
    } else if (photos.length > 0) {
      el("view-count").textContent = `${collectionCount} items · ${photos.length} ${photos.length === 1 ? "photo" : "photos"}`;
    }
    el("btn-slideshow").disabled = photos.length === 0;

    const grid = el("photo-grid");
    const empty = el("empty-state");
    grid.innerHTML = "";
    const isSearching = Boolean((state.filter.search || "").trim());

    if (photos.length === 0) {
      const libraryEmpty = state.libraryTotal === 0;
      empty.classList.toggle("hidden", !libraryEmpty);
      renderEmptyView(!libraryEmpty && !(collectionMode && collectionCount > 0));
      updateSelectionUI();
      return;
    }
    empty.classList.add("hidden");
    renderEmptyView(false);

    const groupByDay = viewOpt("groupByDay");
    const dayBuckets = groupByDay ? new Map() : null;
    if (dayBuckets) {
      for (const p of photos) {
        const dk = (p.taken_at || "").slice(0, 10) || "Unknown";
        let arr = dayBuckets.get(dk);
        if (!arr) {
          arr = [];
          dayBuckets.set(dk, arr);
        }
        arr.push(p.id);
      }
    }

    let lastDay = null;
    let cursor = 0;
    const FIRST_CHUNK = 120;
    const NEXT_CHUNK = 240;

    function appendBatch(limit) {
      if (renderId !== gridRenderSeq) return;
      const frag = document.createDocumentFragment();
      let rendered = 0;
      while (cursor < photos.length && rendered < limit) {
        const idx = cursor++;
        const p = photos[idx];
        if (groupByDay) {
          const dk = (p.taken_at || "").slice(0, 10) || "Unknown";
          if (dk !== lastDay) {
            lastDay = dk;
            const ids = dayBuckets.get(dk) || [];
            const hdr = document.createElement("div");
            hdr.className = "day-header";
            const title = document.createElement("span");
            title.textContent = formatDayHeading(dk);

            const meta = document.createElement("span");
            meta.className = "day-meta";

            const selBtn = document.createElement("button");
            selBtn.type = "button";
            selBtn.className = "day-select-btn";
            selBtn._dayPhotoIds = ids;
            selBtn.textContent = "Select all";
            selBtn.title = "Select or deselect all photos of this day";
            selBtn.onclick = () => {
              const allSelected = ids.length > 0 && ids.every((id) => state.selectedIds.has(id));
              for (const id of ids) {
                if (allSelected) state.selectedIds.delete(id);
                else state.selectedIds.add(id);
              }
              updateSelectionUI();
            };

            const cnt = document.createElement("span");
            cnt.className = "day-count";
            cnt.textContent = `${ids.length} ${ids.length === 1 ? "photo" : "photos"}`;

            meta.appendChild(selBtn);
            meta.appendChild(cnt);
            hdr.appendChild(title);
            hdr.appendChild(meta);
            frag.appendChild(hdr);
          }
        }
        frag.appendChild(createPhotoCard(p, idx, isSearching));
        rendered++;
      }
      grid.appendChild(frag);

      if (cursor < photos.length) {
        requestAnimationFrame(() => appendBatch(NEXT_CHUNK));
      } else {
        updateSelectionUI();
      }
    }

    appendBatch(FIRST_CHUNK);
    updateSelectionUI();
  }

  function photosQueryFilter() {
    return {
      ...state.filter,
      favorites_only: Boolean(state.filter.favorites_only || favOnlyActive()),
      direct_only: collectionType() === "folder" && !viewOpt("includeSub"),
    };
  }

  async function fetchPhotos() {
    let photos = await invoke("get_photos", { filter: photosQueryFilter() });
    if (photos.length === 0 && favOnlyActive()) {
      setViewOpt("favOnly", false);
      syncViewBar();
      photos = await invoke("get_photos", { filter: photosQueryFilter() });
    }
    return photos;
  }

  let loadReqSeq = 0;
  // quiet: background refresh while a scan runs; no dimming, and the grid is only rebuilt when the photo list changed.
  async function loadPhotos({ quiet = false } = {}) {
    const reqId = ++loadReqSeq;
    syncViewBar();
    const sub = getSubcollectionsForView();

    if (sub) {
      const colCount = renderCollectionGrid(sub);
      const countLabel =
        sub.kind === "albums"
          ? `${colCount} ${colCount === 1 ? "album" : "albums"}`
          : sub.kind === "months"
            ? `${colCount} ${colCount === 1 ? "month" : "months"}`
            : `${colCount} ${colCount === 1 ? "folder" : "folders"}`;
      el("view-count").textContent = countLabel;

      if (sub.kind === "folders" && sub.parentFolder) {
        setGridLoading(true);
        try {
          const photos = await fetchPhotos();
          if (reqId !== loadReqSeq) return;
          state.photos = photos;
          renderGrid({ collectionMode: true, collectionCount: colCount });
        } finally {
          if (reqId === loadReqSeq) setGridLoading(false);
        }
      } else {
        state.photos = [];
        renderGrid({ collectionMode: true, collectionCount: colCount });
      }
      return;
    }

    el("collection-grid").classList.add("hidden");
    el("collection-grid").innerHTML = "";
    if (!quiet) setGridLoading(true);
    try {
      const photos = await fetchPhotos();
      if (reqId !== loadReqSeq) return;
      if (quiet && photos.length === state.photos.length && photos.every((p, i) => p.id === state.photos[i].id)) return;
      const main = document.querySelector(".main-area");
      const scrollTop = quiet && main ? main.scrollTop : null;
      state.photos = photos;
      const validIds = new Set(photos.map((p) => p.id));
      for (const id of Array.from(state.selectedIds)) {
        if (!validIds.has(id)) state.selectedIds.delete(id);
      }
      renderGrid();
      if (scrollTop !== null) main.scrollTop = scrollTop;
    } finally {
      if (reqId === loadReqSeq) setGridLoading(false);
    }
  }

  // Lightbox & Slideshow
  function openLightbox(index, startSlideshow = false) {
    if (state.photos.length === 0) return;
    closeCtxMenu();
    state.lightboxIndex = (index + state.photos.length) % state.photos.length;
    setPipetteMode(false);
    renderLightboxPhoto();
    el("lightbox").classList.remove("hidden");
    el("lightbox").focus();
    if (startSlideshow) startSlideshowTimer();
    else stopSlideshowTimer();
  }

  function closeLightbox() {
    // Hide first: closing must work even if a cleanup step below fails.
    el("lightbox").classList.add("hidden");
    state.lightboxIndex = -1;
    try {
      cancelLightboxLoad();
      trimOriginals([]);
      stopSlideshowTimer();
      setPipetteMode(false);
      el("lb-drawer").classList.add("hidden");
      el("lb-drawer-toggle").classList.remove("is-active");
    } catch (err) {
      console.error("closeLightbox cleanup failed", err);
    }
  }

  function formatBytes(bytes) {
    if (!bytes || bytes <= 0) return "";
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
    if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
    return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`;
  }

  function formatLbSummary(p) {
    const parts = [];
    if (p.taken_at) parts.push(p.taken_at);
    const sizeBits = [];
    if (p.width > 0 && p.height > 0) sizeBits.push(`${p.width}×${p.height}`);
    if (p.size > 0) sizeBits.push(formatBytes(p.size));
    if (sizeBits.length > 0) parts.push(sizeBits.join(" · "));
    const cap = (p.caption || "").trim();
    if (cap) parts.push(cap);
    return parts.join(" · ");
  }

  let propsReqSeq = 0;
  function makePropGroup(title, rows) {
    const valid = rows.filter(([, val]) => val != null && String(val).trim() !== "");
    if (valid.length === 0) return null;
    const grp = document.createElement("div");
    grp.className = "prop-group";
    const h = document.createElement("div");
    h.className = "prop-title";
    h.textContent = title;
    grp.appendChild(h);
    const grid = document.createElement("div");
    grid.className = "prop-grid";
    for (const [k, v, extraClass] of valid) {
      const kEl = document.createElement("div");
      kEl.className = "prop-key";
      kEl.textContent = k;
      const vEl = document.createElement("div");
      vEl.className = extraClass ? `prop-val ${extraClass}` : "prop-val";
      vEl.textContent = String(v);
      grid.appendChild(kEl);
      grid.appendChild(vEl);
    }
    grp.appendChild(grid);
    return grp;
  }

  async function renderPhotoProperties(p) {
    const panel = el("lb-drawer");
    const container = el("prop-content");
    if (!p || panel.classList.contains("hidden")) return;

    const reqId = ++propsReqSeq;
    const mp = p.width > 0 && p.height > 0 ? ` (${((p.width * p.height) / 1e6).toFixed(1)} MP)` : "";
    const wbAdjusted = Math.abs((p.wb_r ?? 1) - 1) > 0.005 || Math.abs((p.wb_b ?? 1) - 1) > 0.005;

    let props = null;
    try {
      if (!rootOffline(p.root_id)) props = await invoke("get_photo_properties", { photoId: p.id });
    } catch {
      props = null;
    }
    if (reqId !== propsReqSeq || panel.classList.contains("hidden")) return;

    container.innerHTML = "";
    const exif = props?.exif || {};
    const mtimeStr = props?.mtime ? new Date(props.mtime * 1000).toLocaleString() : "";
    const camName = [exif.camera_make, exif.camera_model].filter(Boolean).join(" ");
    const focal = [exif.focal_length, exif.focal_length_35mm ? `(${exif.focal_length_35mm} eq.)` : ""].filter(Boolean).join(" ");

    const groups = [
      makePropGroup("File", [
        ["Name", p.filename],
        ["Folder", p.folder_rel],
        ["Size", p.size > 0 ? `${formatBytes(p.size)} (${p.size.toLocaleString()} B)` : ""],
        ["Modified", mtimeStr],
        ["Path", props?.full_path || "", "prop-path"],
      ]),
      makePropGroup("Image", [
        ["Taken", p.taken_at],
        ["Dimensions", p.width > 0 && p.height > 0 ? `${p.width} × ${p.height}${mp}` : ""],
        ["White Bal.", wbAdjusted ? `R ${p.wb_r.toFixed(2)} · G ${p.wb_g.toFixed(2)} · B ${p.wb_b.toFixed(2)}` : ""],
        ["Original", p.has_original ? "Backed up in .picasaoriginals" : ""],
      ]),
      makePropGroup("Camera", [
        ["Camera", camName],
        ["Lens", exif.lens_model],
        ["Exposure", exif.exposure_time],
        ["Aperture", exif.f_number],
        ["ISO", exif.iso],
        ["Focal", focal],
        ["Flash", exif.flash],
      ]),
      makePropGroup("Location", [
        ["GPS", p.lat != null && p.lon != null ? `${p.lat.toFixed(5)}, ${p.lon.toFixed(5)}` : ""],
      ]),
      makePropGroup("Tags & Favorite", [
        ["Tags", (p.tags || []).map((t) => `#${t}`).join(" ")],
        ["Favorite", p.is_favorite ? "★ Yes" : ""],
      ]),
    ];

    for (const g of groups) {
      if (g) container.appendChild(g);
    }
  }

  function renderLightboxFav(p) {
    const btn = el("lb-fav");
    btn.textContent = p.is_favorite ? "★ Favorite" : "☆ Favorite";
    btn.classList.toggle("btn-fav-active", Boolean(p.is_favorite));
  }

  async function openTagGallery(tagName) {
    closeLightbox();
    state.filter.search = "";
    el("search-input").value = "";
    setSectionCollapsed("tags", false);
    await selectFilter(
      `t:${tagName}`,
      { year: null, month: null, folder_rel: null, favorites_only: false, tag: tagName, album_id: null },
      `# ${tagName}`
    );
  }

  function renderLightboxTags(p) {
    const wrap = el("lb-tag-chips");
    wrap.innerHTML = "";
    for (const tagName of p.tags || []) {
      const chip = document.createElement("span");
      chip.className = "tag-chip";
      const label = document.createElement("button");
      label.className = "tag-chip-link";
      label.title = `Show all photos tagged "${tagName}"`;
      label.textContent = `#${tagName}`;
      label.onclick = () => openTagGallery(tagName);
      const del = document.createElement("button");
      del.className = "tag-chip-del";
      del.title = "Remove tag";
      del.textContent = "×";
      del.onclick = async () => {
        p.tags = await invoke("remove_photo_tag", { photoId: p.id, tagName });
        renderLightboxTags(p);
        await refreshSidebar();
      };
      chip.appendChild(label);
      chip.appendChild(del);
      wrap.appendChild(chip);
    }
  }

  // The original is fetched (and can be aborted) while the thumbnail is already on screen, so a slow share
  // never leaves a black page and closing or paging away cancels the load.
  let lbSpinTimer = null;
  let lbLoadSeq = 0;
  let lbObjectUrl = null;

  function setLightboxLoading(visible, text = "Loading...", failed = false) {
    el("lb-loading").classList.toggle("hidden", !visible);
    el("lb-loading").classList.toggle("is-failed", failed);
    el("lb-spinner-big").classList.toggle("hidden", !visible || failed);
    el("lb-loading-text").textContent = text;
  }

  function cancelLightboxLoad() {
    lbLoadSeq++;
    clearTimeout(lbSpinTimer);
    setLightboxLoading(false);
  }

  // Originals fetched ahead of time (current + neighbours), keyed by URL so an edited photo is fetched again.
  const lbCache = new Map();
  let lbDirection = 1;

  function fetchOriginal(photoId) {
    const url = photoUrl("full", photoId);
    const cached = lbCache.get(url);
    if (cached) return cached.promise;
    const entry = { done: false, controller: new AbortController() };
    entry.promise = fetch(url, { signal: entry.controller.signal })
      .then((r) => {
        if (!r.ok) throw new Error("not available");
        return r.blob();
      })
      .then((blob) => {
        entry.done = true;
        return blob;
      })
      .catch((err) => {
        lbCache.delete(url);
        throw err;
      });
    lbCache.set(url, entry);
    return entry.promise;
  }

  // Aborts running fetches the viewer no longer needs and drops finished ones outside the keep set.
  function trimOriginals(keepIds) {
    const keep = new Set(keepIds.map((id) => photoUrl("full", id)));
    for (const [url, entry] of lbCache) {
      if (keep.has(url)) continue;
      if (!entry.done) entry.controller.abort();
      lbCache.delete(url);
    }
  }

  function neighbourIds(index) {
    const n = state.photos.length;
    if (n < 2) return { next: null, prev: null };
    return { next: state.photos[(index + 1) % n].id, prev: state.photos[(index - 1 + n) % n].id };
  }

  // Started once the current original is on screen so it never competes with it for a slow share.
  function preloadNeighbour(index) {
    const { next, prev } = neighbourIds(index);
    const id = lbDirection >= 0 ? next : prev;
    const p = state.photos.find((x) => x.id === id);
    if (id == null || !p || rootOffline(p.root_id)) return;
    fetchOriginal(id).catch(() => {});
  }

  function loadLightboxOriginal(photoId) {
    cancelLightboxLoad();
    const seq = lbLoadSeq;
    const index = state.lightboxIndex;
    const { next, prev } = neighbourIds(index);
    trimOriginals([photoId, next, prev].filter((id) => id != null));
    const lbImg = el("lb-img");
    // A preloaded original is swapped in directly: no thumbnail flash, no spinner.
    if (!lbCache.get(photoUrl("full", photoId))?.done) {
      lbImg.src = photoUrl("thumb", photoId);
      lbImg.classList.add("is-placeholder");
      lbSpinTimer = setTimeout(() => setLightboxLoading(true, "Loading original..."), 150);
    }
    fetchOriginal(photoId)
      .then((blob) => {
        if (seq !== lbLoadSeq) return;
        const url = URL.createObjectURL(blob);
        if (lbObjectUrl) URL.revokeObjectURL(lbObjectUrl);
        lbObjectUrl = url;
        lbImg.src = url;
        lbImg.classList.remove("is-placeholder");
        clearTimeout(lbSpinTimer);
        setLightboxLoading(false);
        preloadNeighbour(index);
      })
      .catch(() => {
        if (seq !== lbLoadSeq) return;
        clearTimeout(lbSpinTimer);
        setLightboxLoading(true, "Original could not be loaded - showing thumbnail", true);
        preloadNeighbour(index);
      });
  }

  function renderLightboxPhoto() {
    const p = state.photos[state.lightboxIndex];
    if (!p) return;

    const lbImg = el("lb-img");
    const offline = rootOffline(p.root_id);
    el("lb-stage").classList.toggle("is-offline", offline);
    el("lb-offline").classList.toggle("hidden", !offline);
    el("lb-offline").innerHTML = offline ? `${OFFLINE_SVG} Offline: showing thumbnail, original not available` : "";
    el("lb-reveal").disabled = offline;
    el("wb-save").disabled = offline;
    if (offline) {
      cancelLightboxLoad();
      lbImg.classList.remove("is-placeholder");
      lbImg.src = photoUrl("thumb", p.id);
    } else {
      loadLightboxOriginal(p.id);
    }
    const r = p.wb_r ?? 1;
    const g = p.wb_g ?? 1;
    const b = p.wb_b ?? 1;
    state.wbBase = { r, g, b };
    lbImg.style.filter = ensureWbFilter(p.id, r, g, b);
    el("wb-warmth").value = "0";
    el("wb-warmth-val").textContent = "0";

    el("lb-details").textContent = formatLbSummary(p) + (offline ? " · ⚠ Offline" : "");
    el("lb-index").textContent = `${state.lightboxIndex + 1} / ${state.photos.length}`;

    el("lb-caption").value = p.caption || "";
    el("wb-revert").disabled = !p.has_original || offline;
    el("wb-save-status").textContent = p.has_original ? "Original backed up in .picasaoriginals" : "";

    renderLightboxFav(p);
    renderLightboxTags(p);
    renderPhotoProperties(p);
    if (!offline && !p.meta_synced) syncEmbeddedMeta(p);

    if (state.photos.length > 1 && !offline) {
      const next = state.photos[(state.lightboxIndex + 1) % state.photos.length];
      const preload = new Image();
      preload.crossOrigin = "anonymous";
      preload.src = photoUrl("full", next.id);
    }
  }

  // Asks in a native dialog first; a photo on a network share is gone for good (no Recycle Bin there).
  async function deletePhotoFiles(ids) {
    try {
      const r = await invoke("delete_photos", { photoIds: ids });
      const count = r.deleted.length;
      if (count > 0) {
        const done = `Deleted ${count} ${count === 1 ? "photo" : "photos"}`;
        el("status-text").textContent = r.message ? `${done} - ${r.message}` : done;
      } else if (r.message) {
        el("status-text").textContent = r.message;
      }
      return r.deleted;
    } catch (err) {
      el("status-text").textContent = String(err);
      return [];
    }
  }

  async function copyText(text) {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const box = document.createElement("textarea");
      box.value = text;
      document.body.appendChild(box);
      box.select();
      document.execCommand("copy");
      box.remove();
    }
  }

  async function copyLightboxImage() {
    const img = el("lb-img");
    if (!img.naturalWidth || img.classList.contains("is-placeholder")) {
      el("status-text").textContent = "The photo is still loading - try again in a moment";
      return;
    }
    try {
      const canvas = document.createElement("canvas");
      canvas.width = img.naturalWidth;
      canvas.height = img.naturalHeight;
      canvas.getContext("2d").drawImage(img, 0, 0);
      const blob = await new Promise((resolve) => canvas.toBlob(resolve, "image/png"));
      await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
      el("status-text").textContent = "Image copied";
    } catch (err) {
      el("status-text").textContent = `Could not copy the image: ${err}`;
    }
  }

  async function dropCurrentFromViewer() {
    const idx = state.lightboxIndex;
    await refreshSidebar();
    await loadPhotos({ quiet: true });
    if (state.photos.length === 0) {
      closeLightbox();
      return;
    }
    state.lightboxIndex = Math.min(idx, state.photos.length - 1);
    renderLightboxPhoto();
  }

  function openLightboxCtxMenu(x, y) {
    const p = state.photos[state.lightboxIndex];
    if (!p) return;
    const offline = rootOffline(p.root_id);
    const menu = el("ctx-menu");
    menu.innerHTML = "";
    const addItem = (label, handler, { disabled = false, right = "" } = {}) => {
      const btn = document.createElement("button");
      btn.className = "ctx-item";
      btn.disabled = disabled;
      btn.innerHTML = `<span>${label}</span>${right ? `<span class="count">${right}</span>` : ""}`;
      btn.onclick = async () => {
        closeCtxMenu();
        await handler();
      };
      menu.appendChild(btn);
    };
    const addSep = () => {
      const sep = document.createElement("div");
      sep.className = "ctx-sep";
      menu.appendChild(sep);
    };

    addItem("Show in Explorer", () => invoke("reveal_in_explorer", { photoId: p.id }), { disabled: offline });
    addItem("Copy path", async () => {
      await copyText(await invoke("get_photo_path", { photoId: p.id }));
      el("status-text").textContent = "Path copied";
    });
    addItem("Copy image", copyLightboxImage, { disabled: offline });

    if (state.albums.length > 0) {
      addSep();
      const label = document.createElement("div");
      label.className = "ctx-label";
      label.textContent = "Add to album";
      menu.appendChild(label);
      for (const a of state.albums) {
        addItem(`+ ${a.name}`, () => addIdsToAlbum(a.id, [p.id]), { right: String(a.count) });
      }
    }

    addSep();
    const unhide = Boolean(state.filter.hidden_only);
    addItem(unhide ? "Unhide" : "Hide (H)", async () => {
      await invoke("set_photos_hidden", { photoIds: [p.id], hidden: !unhide });
      await dropCurrentFromViewer();
    });
    addItem("Delete...", async () => {
      const gone = await deletePhotoFiles([p.id]);
      if (gone.length > 0) await dropCurrentFromViewer();
    });
    placeCtxMenu(menu, x, y);
  }

  el("lightbox").addEventListener("contextmenu", (e) => {
    if (e.target.closest("input, textarea, #lb-drawer")) return;
    e.preventDefault();
    openLightboxCtxMenu(e.clientX, e.clientY);
  });

  const metaSyncing = new Set();
  async function syncEmbeddedMeta(p) {
    if (metaSyncing.has(p.id)) return;
    metaSyncing.add(p.id);
    try {
      const r = await invoke("sync_photo_metadata", { photoId: p.id });
      if (!r) return;
      p.meta_synced = true;
      p.tags = r.tags;
      p.is_favorite = r.is_favorite;
      if (!(p.caption || "").trim()) p.caption = r.caption;
      const card = document.querySelector(`.photo-card[data-photo-id="${p.id}"]`);
      if (card) {
        const star = card.querySelector(".card-fav");
        if (star) {
          star.classList.toggle("is-fav", p.is_favorite);
          star.textContent = p.is_favorite ? "★" : "☆";
        }
        const cap = (p.caption || "").trim();
        card.title = `${p.filename}
${p.taken_at}${cap ? `
${cap}` : ""}${p.tags.length ? `
Tags: ${p.tags.join(", ")}` : ""}`;
      }
      if (state.photos[state.lightboxIndex]?.id === p.id) {
        const box = el("lb-caption");
        if (!box.value.trim()) box.value = p.caption || "";
        el("lb-details").textContent = formatLbSummary(p);
        renderLightboxFav(p);
        renderLightboxTags(p);
        renderPhotoProperties(p);
      }
      if (r.tags.length || r.is_favorite) await refreshSidebar();
    } catch {
      // unreadable right now; the next time the photo is opened tries again
    } finally {
      metaSyncing.delete(p.id);
    }
  }

  function stepLightbox(delta) {
    if (state.photos.length === 0) return;
    setPipetteMode(false);
    lbDirection = delta >= 0 ? 1 : -1;
    state.lightboxIndex = (state.lightboxIndex + delta + state.photos.length) % state.photos.length;
    renderLightboxPhoto();
  }

  function startSlideshowTimer() {
    stopSlideshowTimer();
    el("lb-play").textContent = "⏸ Pause";
    state.slideshowTimer = setInterval(() => stepLightbox(1), 4000);
  }

  function stopSlideshowTimer() {
    if (state.slideshowTimer) {
      clearInterval(state.slideshowTimer);
      state.slideshowTimer = null;
    }
    el("lb-play").textContent = "▶ Slideshow";
  }

  function toggleSlideshow() {
    if (state.slideshowTimer) stopSlideshowTimer();
    else startSlideshowTimer();
  }

  // White Balance Logic
  function updateGridCardFilter(photoId, filterStr) {
    const img = document.querySelector(`.photo-card[data-photo-id="${photoId}"] img`);
    if (img) img.style.filter = filterStr;
  }

  async function savePhotoWb(p, r, g, b, updateBase = true) {
    p.wb_r = r;
    p.wb_g = g;
    p.wb_b = b;
    if (updateBase) state.wbBase = { r, g, b };
    const filterStr = ensureWbFilter(p.id, r, g, b);
    el("lb-img").style.filter = filterStr;
    updateGridCardFilter(p.id, filterStr);
    await invoke("set_white_balance", { photoId: p.id, wbR: r, wbG: g, wbB: b });
  }

  function drawLbToCanvas(maxDim = 320) {
    const img = el("lb-img");
    if (!img.naturalWidth || !img.naturalHeight) return null;
    const scale = Math.min(1, maxDim / Math.max(img.naturalWidth, img.naturalHeight));
    const w = Math.max(1, Math.round(img.naturalWidth * scale));
    const h = Math.max(1, Math.round(img.naturalHeight * scale));
    const canvas = document.createElement("canvas");
    canvas.width = w;
    canvas.height = h;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    ctx.drawImage(img, 0, 0, w, h);
    return { canvas, ctx, w, h };
  }

  function computeGainsFromRgb(rVal, gVal, bVal) {
    const sr = Math.max(8, rVal);
    const sg = Math.max(8, gVal);
    const sb = Math.max(8, bVal);
    const gray = (sr + sg + sb) / 3;
    const clamp = (v) => Math.max(0.5, Math.min(2.0, v));
    const r = clamp(gray / sr);
    const g = clamp(gray / sg);
    const b = clamp(gray / sb);
    const norm = (r + g + b) / 3;
    return { r: r / norm, g: g / norm, b: b / norm };
  }

  el("wb-auto").onclick = async () => {
    const p = state.photos[state.lightboxIndex];
    if (!p) return;
    const drawn = drawLbToCanvas(180);
    if (!drawn) return;
    const data = drawn.ctx.getImageData(0, 0, drawn.w, drawn.h).data;
    let sumR = 0, sumG = 0, sumB = 0, cnt = 0;
    for (let i = 0; i < data.length; i += 4) {
      const r = data[i], g = data[i + 1], b = data[i + 2];
      const maxC = Math.max(r, g, b);
      const minC = Math.min(r, g, b);
      if (minC > 12 && maxC < 245) {
        sumR += r;
        sumG += g;
        sumB += b;
        cnt++;
      }
    }
    if (cnt === 0) return;
    const gains = computeGainsFromRgb(sumR / cnt, sumG / cnt, sumB / cnt);
    el("wb-warmth").value = "0";
    el("wb-warmth-val").textContent = "0";
    await savePhotoWb(p, gains.r, gains.g, gains.b, true);
  };

  function setPipetteMode(active) {
    state.pipetteMode = active;
    el("lb-img").classList.toggle("pipette-active", active);
    el("wb-pipette").classList.toggle("is-active", active);
  }

  el("wb-pipette").onclick = () => setPipetteMode(!state.pipetteMode);

  el("lb-img").addEventListener("click", async (e) => {
    if (!state.pipetteMode) return;
    const p = state.photos[state.lightboxIndex];
    if (!p) return;

    const img = el("lb-img");
    const rect = img.getBoundingClientRect();
    if (!rect.width || !rect.height) return;

    const drawn = drawLbToCanvas(640);
    if (!drawn) return;
    const nx = Math.max(0, Math.min(1, (e.clientX - rect.left) / rect.width));
    const ny = Math.max(0, Math.min(1, (e.clientY - rect.top) / rect.height));
    const cx = Math.round(nx * (drawn.w - 1));
    const cy = Math.round(ny * (drawn.h - 1));

    let sumR = 0, sumG = 0, sumB = 0, cnt = 0;
    for (let dy = -2; dy <= 2; dy++) {
      for (let dx = -2; dx <= 2; dx++) {
        const px = cx + dx;
        const py = cy + dy;
        if (px >= 0 && px < drawn.w && py >= 0 && py < drawn.h) {
          const d = drawn.ctx.getImageData(px, py, 1, 1).data;
          sumR += d[0];
          sumG += d[1];
          sumB += d[2];
          cnt++;
        }
      }
    }
    if (cnt === 0) return;
    const gains = computeGainsFromRgb(sumR / cnt, sumG / cnt, sumB / cnt);
    el("wb-warmth").value = "0";
    el("wb-warmth-val").textContent = "0";
    setPipetteMode(false);
    await savePhotoWb(p, gains.r, gains.g, gains.b, true);
  });

  let wbSaveTimer = null;
  el("wb-warmth").addEventListener("input", (e) => {
    const p = state.photos[state.lightboxIndex];
    if (!p) return;
    const val = Number(e.target.value);
    el("wb-warmth-val").textContent = String(val);
    const delta = val / 100;
    const r = Math.max(0.4, Math.min(2.5, state.wbBase.r * (1 + delta)));
    const g = state.wbBase.g;
    const b = Math.max(0.4, Math.min(2.5, state.wbBase.b * (1 - delta)));

    p.wb_r = r;
    p.wb_g = g;
    p.wb_b = b;
    const filterStr = ensureWbFilter(p.id, r, g, b);
    el("lb-img").style.filter = filterStr;
    updateGridCardFilter(p.id, filterStr);

    clearTimeout(wbSaveTimer);
    wbSaveTimer = setTimeout(() => {
      invoke("set_white_balance", { photoId: p.id, wbR: r, wbG: g, wbB: b }).catch(() => {});
    }, 120);
  });

  el("wb-reset").onclick = async () => {
    const p = state.photos[state.lightboxIndex];
    if (!p) return;
    setPipetteMode(false);
    el("wb-warmth").value = "0";
    el("wb-warmth-val").textContent = "0";
    await savePhotoWb(p, 1.0, 1.0, 1.0, true);
  };

  el("wb-save").onclick = async () => {
    const p = state.photos[state.lightboxIndex];
    if (!p) return;
    const status = el("wb-save-status");
    const saveBtn = el("wb-save");
    const revBtn = el("wb-revert");
    saveBtn.disabled = true;
    revBtn.disabled = true;
    status.textContent = "Saving...";
    try {
      const outcome = await invoke("save_photo_edits", {
        photoId: p.id,
        wbR: p.wb_r ?? 1.0,
        wbG: p.wb_g ?? 1.0,
        wbB: p.wb_b ?? 1.0,
      });
      if (outcome === "noop") {
        status.textContent = "No adjustments to save";
        return;
      }
      p.wb_r = 1.0;
      p.wb_g = 1.0;
      p.wb_b = 1.0;
      p.has_original = outcome === "saved";
      state.wbBase = { r: 1, g: 1, b: 1 };
      el("wb-warmth").value = "0";
      el("wb-warmth-val").textContent = "0";
      state.photoCacheBust.set(p.id, Date.now());
      el("lb-img").style.filter = "";
      updateGridCardFilter(p.id, "");
      await loadPhotos();
      const newIdx = state.photos.findIndex((x) => x.id === p.id);
      if (newIdx >= 0) {
        state.lightboxIndex = newIdx;
        renderLightboxPhoto();
      }
      el("wb-save-status").textContent =
        outcome === "reverted"
          ? "Original restored"
          : "Original backed up (.picasaoriginals) & saved";
    } catch (err) {
      status.textContent = `Error: ${err?.message || err}`;
    } finally {
      saveBtn.disabled = false;
      const cur = state.photos[state.lightboxIndex];
      revBtn.disabled = !cur?.has_original;
    }
  };

  el("wb-revert").onclick = async () => {
    const p = state.photos[state.lightboxIndex];
    if (!p || !p.has_original) return;
    const status = el("wb-save-status");
    const saveBtn = el("wb-save");
    const revBtn = el("wb-revert");
    saveBtn.disabled = true;
    revBtn.disabled = true;
    status.textContent = "Restoring original...";
    try {
      await invoke("revert_photo_edits", { photoId: p.id });
      p.wb_r = 1.0;
      p.wb_g = 1.0;
      p.wb_b = 1.0;
      p.has_original = false;
      state.wbBase = { r: 1, g: 1, b: 1 };
      state.photoCacheBust.set(p.id, Date.now());
      await loadPhotos();
      const newIdx = state.photos.findIndex((x) => x.id === p.id);
      if (newIdx >= 0) {
        state.lightboxIndex = newIdx;
        renderLightboxPhoto();
      }
      el("wb-save-status").textContent = "Original restored";
    } catch (err) {
      status.textContent = `Error: ${err?.message || err}`;
    } finally {
      saveBtn.disabled = false;
      const cur = state.photos[state.lightboxIndex];
      revBtn.disabled = !cur?.has_original;
    }
  };

  let captionSaveTimer = null;
  el("lb-caption").addEventListener("input", (e) => {
    const p = state.photos[state.lightboxIndex];
    if (!p) return;
    p.caption = e.target.value;
    el("lb-details").textContent = formatLbSummary(p);
    const card = document.querySelector(`.photo-card[data-photo-id="${p.id}"]`);
    if (card) {
      const cap = (p.caption || "").trim();
      card.title = `${p.filename}\n${p.taken_at}${cap ? `\n${cap}` : ""}${p.tags?.length ? `\nTags: ${p.tags.join(", ")}` : ""}`;
      const capEl = card.querySelector(".card-caption");
      if (capEl) {
        if (cap) capEl.textContent = cap;
        else capEl.remove();
      }
    }
    clearTimeout(captionSaveTimer);
    captionSaveTimer = setTimeout(() => {
      invoke("set_photo_caption", { photoId: p.id, caption: p.caption }).catch(() => {});
    }, 250);
  });

  function toggleDrawer() {
    const panel = el("lb-drawer");
    const open = panel.classList.toggle("hidden") === false;
    el("lb-drawer-toggle").classList.toggle("is-active", open);
    if (open) {
      renderPhotoProperties(state.photos[state.lightboxIndex]);
    } else {
      setPipetteMode(false);
    }
  }
  el("lb-drawer-toggle").onclick = toggleDrawer;
  el("lb-drawer-close").onclick = () => {
    el("lb-drawer").classList.add("hidden");
    el("lb-drawer-toggle").classList.remove("is-active");
    setPipetteMode(false);
  };

  // Navigation & Actions
  el("nav-all").onclick = () => {
    selectFilter("all", { year: null, month: null, folder_rel: null, favorites_only: false, tag: null, album_id: null }, "All Photos");
  };
  el("nav-favs").onclick = () => {
    selectFilter("favs", { year: null, month: null, folder_rel: null, favorites_only: true, tag: null, album_id: null }, "★ Favorites");
  };
  function showHiddenPhotos() {
    closeFolderManager();
    selectFilter("hidden", { year: null, month: null, folder_rel: null, favorites_only: false, hidden_only: true, tag: null, album_id: null }, "Hidden");
  }

  const triggerPick = async (scanMode = null) => {
    try {
      await invoke("pick_and_scan_folder", { scanMode });
    } catch (err) {
      showProgress({ phase: "done", message: `Error: ${err?.message || err}` });
      el("progress-fill").style.width = "0%";
    }
  };
  el("btn-empty-pick").onclick = () => triggerPick();

  // Add content dialog
  let addScanMode = "auto";
  function openAddModal() {
    const hasMain = !!state.settings?.main_root_id;
    el("add-import-go").disabled = !hasMain;
    el("add-import-hint").textContent = hasMain ? "" : "Set a main library folder in Settings first.";
    el("fm-picasa-status").textContent = "";
    el("add-modal").classList.remove("hidden");
  }
  function closeAddModal() {
    el("add-modal").classList.add("hidden");
  }
  el("btn-add-folder").onclick = openAddModal;
  el("add-close-x").onclick = closeAddModal;
  el("add-modal").addEventListener("click", (e) => {
    if (e.target === el("add-modal")) closeAddModal();
  });
  el("add-scan-seg").addEventListener("click", (e) => {
    const btn = e.target.closest(".seg-btn");
    if (!btn) return;
    addScanMode = btn.dataset.mode;
    for (const b of el("add-scan-seg").children) b.classList.toggle("active", b === btn);
  });
  el("add-folder-go").onclick = async () => {
    closeAddModal();
    await triggerPick(addScanMode);
  };
  el("add-import-go").onclick = async () => {
    try {
      await invoke("import_from_folder");
      closeAddModal();
    } catch (err) {
      el("add-import-hint").textContent = String(err?.message || err);
    }
  };
  let lastScanEventAt = 0;
  const SCAN_BUSY_MESSAGE = "A scan is already running. Try again when it has finished.";

  // Line 1 = "Importing x / nn" while photos are counted, else the message; line 2 = what is going on.
  function showProgress({ phase, current = 0, total = 0, message = "", open_ended: openEnded = false }) {
    const counting = phase !== "done" && total > 0;
    const headline = counting ? `Importing ${current} / ${total}` : message;
    const wrap = el("progress-wrap");
    wrap.classList.remove("hidden");
    wrap.classList.toggle("is-done", phase === "done");
    el("progress-text").textContent = headline;
    el("progress-detail").textContent = counting ? message : "";
    el("status-text").textContent = headline;
    // While folders are still being listed the total keeps growing and the importer is usually ahead of it,
    // so a percentage would sit near 100%; show a moving bar until the listing is complete.
    const fill = el("progress-fill");
    const indeterminate = phase !== "done" && (openEnded || !counting);
    fill.classList.toggle("indeterminate", indeterminate);
    fill.style.width = indeterminate
      ? ""
      : counting
        ? `${Math.min(100, Math.round((current / total) * 100))}%`
        : "100%";
  }

  function showScanStarting(message) {
    showProgress({ phase: "starting", message });
  }

  function showScanNotStarted() {
    const askedAt = Date.now();
    showProgress({ phase: "done", message: SCAN_BUSY_MESSAGE });
    el("progress-fill").style.width = "0%";
    setTimeout(() => {
      if (lastScanEventAt < askedAt) el("progress-wrap").classList.add("hidden");
    }, 3000);
  }

  el("btn-rescan").onclick = async () => {
    closeFolderManager();
    showScanStarting("Starting rescan...");
    const started = await invoke("rescan_all").catch(() => false);
    if (!started) showScanNotStarted();
  };

  let hiddenListSeq = 0;
  async function renderHiddenFolders() {
    const seq = ++hiddenListSeq;
    const folders = await invoke("list_hidden_folders").catch(() => []);
    if (seq !== hiddenListSeq) return;
    const hiddenPhotos = state.hiddenCount ?? 0;
    el("fm-hidden-status").textContent = folders.length
      ? `${folders.length} hidden ${folders.length === 1 ? "folder" : "folders"} (with subfolders)`
      : "None - right-click a folder in the sidebar to hide it";
    const showBtn = el("fm-hidden-show");
    showBtn.textContent = `Show hidden photos (${hiddenPhotos})`;
    showBtn.disabled = hiddenPhotos === 0;

    const list = el("fm-hidden-list");
    list.innerHTML = "";
    for (const f of folders) {
      const row = document.createElement("div");
      row.className = "fm-row";
      const info = document.createElement("div");
      info.className = "fm-info";
      const path = document.createElement("div");
      path.className = "fm-path";
      path.title = f.folder_rel;
      path.textContent = f.folder_rel;
      const meta = document.createElement("div");
      meta.className = "fm-meta";
      meta.textContent = `${f.photo_count} ${f.photo_count === 1 ? "photo" : "photos"}`;
      info.appendChild(path);
      info.appendChild(meta);
      const unhide = document.createElement("button");
      unhide.className = "btn btn-sm";
      unhide.textContent = "Unhide";
      unhide.title = "Show this folder and its subfolders in all views again";
      unhide.onclick = async () => {
        await invoke("set_folder_hidden", { folderRel: f.folder_rel, hidden: false });
        await refreshSidebar();
        await loadPhotos();
      };
      row.appendChild(info);
      row.appendChild(unhide);
      list.appendChild(row);
    }
  }

  el("fm-hidden-show").onclick = showHiddenPhotos;

  // Settings & Folder Manager
  function renderFolderManager() {
    renderHiddenFolders();
    const list = el("fm-list");
    list.innerHTML = "";
    el("fm-import-pattern").value = state.settings?.import_pattern || "{yyyy}/{yyyy}-{MM}";

    if (!state.roots.length) {
      const empty = document.createElement("div");
      empty.className = "fm-empty";
      empty.textContent = "No photo folders added yet.";
      list.appendChild(empty);
      return;
    }

    const modes = [
      { key: "always", label: "Always", tip: "Rescan this folder at every start and on Rescan; missing photos are removed from the index" },
      { key: "once", label: "Once", tip: "Scan once, then only on demand (↻). Only resumes if a scan was interrupted" },
      { key: "never", label: "Off", tip: "Never scan this folder automatically; the index is kept as is" },
    ];

    for (const r of state.roots) {
      const row = document.createElement("div");
      row.className = "fm-row";

      const info = document.createElement("div");
      info.className = "fm-info";

      const pathEl = document.createElement("div");
      pathEl.className = "fm-path";
      pathEl.title = r.path;
      pathEl.textContent = r.path;

      const isMain = state.settings?.main_root_id === r.id;
      const metaEl = document.createElement("div");
      metaEl.className = "fm-meta";
      const countText = `${r.photo_count ?? 0} ${(r.photo_count ?? 0) === 1 ? "photo" : "photos"}`;
      const parts = [countText];
      if (isMain) parts.push("Main Photo Library");
      if (r.is_remote) parts.push(rootOffline(r.id) ? "Remote · offline" : "Remote");
      if (r.scan_incomplete) parts.push("Scan incomplete");
      metaEl.textContent = parts.join(" · ");

      info.appendChild(pathEl);
      info.appendChild(metaEl);

      const actions = document.createElement("div");
      actions.className = "fm-actions";

      const libBtn = document.createElement("button");
      libBtn.className = `btn btn-sm fm-lib-btn ${isMain ? "active" : ""}`;
      libBtn.textContent = isMain ? "★ Library" : "Set Library";
      libBtn.title = "Use this folder as destination when importing new photos";
      libBtn.onclick = async () => {
        await invoke("set_main_root", { rootId: r.id });
        await refreshSidebar();
      };

      const remoteBtn = document.createElement("button");
      remoteBtn.className = `btn btn-sm fm-remote-btn ${r.is_remote ? "active" : ""}`;
      remoteBtn.textContent = "Remote";
      remoteBtn.title =
        "Network or removable folder. Missing photos are only removed from the index while the folder is online; remote folders default to scan once.";
      remoteBtn.onclick = async () => {
        await invoke("set_root_remote", { rootId: r.id, remote: !r.is_remote });
        await refreshSidebar();
        await refreshRootStatus();
      };

      const seg = document.createElement("div");
      seg.className = "seg-group";
      for (const m of modes) {
        const b = document.createElement("button");
        b.className = `seg-btn ${r.scan_mode === m.key ? "active" : ""}`;
        b.textContent = m.label;
        b.title = m.tip;
        b.onclick = async () => {
          await invoke("set_root_scan_mode", { rootId: r.id, scanMode: m.key });
          r.scan_mode = m.key;
          renderFolderManager();
        };
        seg.appendChild(b);
      }

      const scanBtn = document.createElement("button");
      scanBtn.className = "btn btn-sm";
      scanBtn.title = "Scan this folder now";
      scanBtn.textContent = "↻";
      scanBtn.onclick = async () => {
        closeFolderManager();
        showScanStarting(`Scanning ${r.path}...`);
        const started = await invoke("scan_single_root", { rootId: r.id }).catch(() => false);
        if (!started) showScanNotStarted();
      };

      const delBtn = document.createElement("button");
      delBtn.className = "btn btn-sm";
      delBtn.title = "Remove folder from Picauri (original files stay untouched)";
      delBtn.textContent = "×";
      delBtn.onclick = async () => {
        await invoke("remove_root", { rootId: r.id });
        await refreshSidebar();
        await loadPhotos();
      };

      actions.appendChild(libBtn);
      actions.appendChild(remoteBtn);
      actions.appendChild(seg);
      actions.appendChild(scanBtn);
      actions.appendChild(delBtn);

      row.appendChild(info);
      row.appendChild(actions);
      list.appendChild(row);
    }
  }

  let activeFmTab = "folders";
  function selectFmTab(name) {
    activeFmTab = name;
    document.querySelectorAll(".fm-tab").forEach((t) => t.classList.toggle("active", t.dataset.tab === name));
    document.querySelectorAll(".fm-pane").forEach((p) => p.classList.toggle("active", p.dataset.pane === name));
  }
  document.querySelectorAll(".fm-tab").forEach((t) => {
    t.onclick = () => selectFmTab(t.dataset.tab);
  });

  async function openFolderManager() {
    selectFmTab(activeFmTab);
    el("fm-pattern-status").textContent = "";
    el("fm-picasa-status").textContent = "";
    await refreshSidebar();
    renderFolderManager();
    const dd = await invoke("get_data_dir").catch(() => "");
    el("fm-datadir-path").textContent = dd;
    el("fm-datadir-path").title = dd;
    el("folder-modal").classList.remove("hidden");
  }

  function closeFolderManager() {
    el("folder-modal").classList.add("hidden");
  }

  el("btn-folders").onclick = openFolderManager;
  el("fm-close").onclick = closeFolderManager;
  el("fm-close-x").onclick = closeFolderManager;
  async function openAbout() {
    el("about-version").textContent = `v${await invoke("app_version").catch(() => "")}`;
    el("about-modal").classList.remove("hidden");
  }
  function closeAbout() {
    el("about-modal").classList.add("hidden");
  }
  el("fm-about").onclick = () => {
    closeFolderManager();
    openAbout();
  };
  el("about-close").onclick = closeAbout;
  el("about-close-x").onclick = closeAbout;
  el("about-modal").addEventListener("click", (e) => {
    if (e.target === el("about-modal")) closeAbout();
  });
  for (const [id, path] of [
    ["about-link-home", ""],
    ["about-link-releases", "/releases"],
    ["about-link-issues", "/issues"],
  ]) {
    el(id).onclick = (e) => {
      e.preventDefault();
      invoke("open_project_page", { path }).catch(() => {});
    };
  }
  el("fm-add").onclick = () => {
    closeFolderManager();
    openAddModal();
  };
  el("fm-import-pattern").addEventListener("change", async (e) => {
    const saved = await invoke("set_import_pattern", { pattern: e.target.value }).catch(() => null);
    if (saved != null) {
      e.target.value = saved;
      state.settings.import_pattern = saved;
      el("fm-pattern-status").textContent = `Saved: ${saved}`;
    }
  });
  el("fm-datadir-pick").onclick = async () => {
    const chosen = await invoke("pick_data_dir").catch(() => null);
    if (chosen) {
      el("fm-datadir-path").textContent = `${chosen} (applies on restart)`;
      el("fm-datadir-path").title = chosen;
    }
  };
  el("fm-datadir-reset").onclick = async () => {
    await invoke("reset_data_dir").catch(() => {});
    el("fm-datadir-path").textContent = "Default (active on next start)";
  };
  let picasaDiscovery = null;
  let picasaScanMode = "auto";
  const picasaStatus = (msg) => { el("fm-picasa-status").textContent = msg; };

  function renderPicasaPanel(d) {
    const list = el("picasa-folder-list");
    list.innerHTML = "";
    for (const f of d.folders) {
      const row = document.createElement("label");
      row.className = "picasa-folder-row";
      const cb = document.createElement("input");
      cb.type = "checkbox";
      cb.checked = true;
      cb.dataset.path = f.path;
      const name = document.createElement("span");
      name.className = "picasa-folder-path";
      name.textContent = f.path;
      name.title = f.path;
      const n = document.createElement("span");
      n.className = "fm-datadir-sub";
      n.textContent = `${f.photos.toLocaleString()} photos`;
      row.append(cb, name, n);
      list.appendChild(row);
    }
    const parts = [`${d.entries.toLocaleString()} images in the Picasa database.`];
    if (d.already_indexed) parts.push(`${d.already_indexed.toLocaleString()} are in folders already in the library.`);
    if (d.unavailable) parts.push(`${d.unavailable.toLocaleString()} are in folders not found on this computer.`);
    parts.push(d.folders.length ? "Folders found:" : "No new folders found.");
    el("picasa-summary").textContent = parts.join(" ");
    el("picasa-go").disabled = !d.folders.length;
    el("picasa-panel").classList.remove("hidden");
  }

  async function runPicasaImport(folders) {
    el("picasa-panel").classList.add("hidden");
    el("fm-picasa-import").disabled = true;
    picasaStatus(folders.length ? "Scanning folders, then importing metadata..." : "Importing metadata...");
    try {
      await invoke("picasa_run_import", {
        picasaDir: picasaDiscovery.picasa_dir,
        folders,
        scanMode: picasaScanMode,
      });
    } catch (err) {
      picasaStatus(String(err?.message || err));
      el("fm-picasa-import").disabled = false;
    }
  }

  el("fm-picasa-import").onclick = async () => {
    const btn = el("fm-picasa-import");
    btn.disabled = true;
    picasaStatus("Reading Picasa database...");
    el("picasa-panel").classList.add("hidden");
    try {
      picasaDiscovery = await invoke("picasa_pick_and_discover");
      if (!picasaDiscovery) {
        picasaStatus("");
        return;
      }
      picasaStatus("");
      if (picasaDiscovery.folders.length) {
        renderPicasaPanel(picasaDiscovery);
      } else {
        await runPicasaImport([]);
        return;
      }
    } catch (err) {
      picasaStatus(String(err?.message || err));
    }
    btn.disabled = false;
  };
  el("picasa-scan-seg").addEventListener("click", (e) => {
    const btn = e.target.closest(".seg-btn");
    if (!btn) return;
    picasaScanMode = btn.dataset.mode;
    for (const b of el("picasa-scan-seg").children) b.classList.toggle("active", b === btn);
  });
  el("picasa-meta-only").onclick = () => runPicasaImport([]);
  el("picasa-go").onclick = () => {
    const picked = [...el("picasa-folder-list").querySelectorAll("input:checked")].map((cb) => cb.dataset.path);
    runPicasaImport(picked);
  };
  listen("picasa-import-done", async (event) => {
    el("fm-picasa-import").disabled = false;
    const { report: rep, error } = event.payload || {};
    if (error) {
      picasaStatus(error);
      return;
    }
    picasaStatus(`Imported ${rep.albums_imported} albums (${rep.album_links_added} photos), ${rep.favorites_added} ★, ${rep.captions_added} captions, ${rep.tags_added} tags`);
    await refreshSidebar();
    await loadPhotos();
  });
  el("folder-modal").addEventListener("click", (e) => {
    if (e.target === el("folder-modal")) closeFolderManager();
  });

  // Album Info / Edit Modal
  let editingAlbumId = null;
  let editingAlbumCoverId = null;

  function updateAlbumCoverRow() {
    const cover =
      albumPickerPhotos.find((p) => p.id === editingAlbumCoverId) ?? (editingAlbumCoverId == null ? albumPickerPhotos[0] : null);
    const preview = el("alb-cover-preview");
    preview.classList.toggle("hidden", !cover);
    if (cover) preview.src = photoUrl("thumb", cover.id);
    el("alb-cover-label").textContent =
      editingAlbumCoverId == null ? "Automatic: newest photo" : cover ? cover.filename : "Selected photo";
    el("alb-cover-choose").disabled = albumPickerPhotos.length === 0;
  }

  function renderAlbumCoverPicker(photos) {
    const picker = el("cover-pick-grid");
    picker.innerHTML = "";
    if (!photos.length) {
      const msg = document.createElement("div");
      msg.className = "alb-cover-empty";
      msg.textContent = "No photos in this album yet.";
      picker.appendChild(msg);
      return;
    }
    for (const p of photos) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `alb-cover-opt ${p.id === editingAlbumCoverId ? "selected" : ""}`;
      btn.title = p.filename;
      const img = document.createElement("img");
      img.src = photoUrl("thumb", p.id);
      img.alt = p.filename;
      img.loading = "lazy";
      btn.appendChild(img);
      btn.onclick = () => {
        editingAlbumCoverId = p.id;
        closeCoverPicker();
        updateAlbumCoverRow();
      };
      picker.appendChild(btn);
    }
  }

  let albumPickerPhotos = [];
  async function openAlbumModal(alb) {
    if (!alb) return;
    editingAlbumId = alb.id;
    editingAlbumCoverId = alb.cover_photo_id ?? null;
    el("alb-edit-name").value = alb.name || "";
    el("alb-edit-date").value = alb.album_date || "";
    el("alb-edit-loc").value = alb.location || "";
    el("alb-edit-desc").value = alb.description || "";
    el("alb-edit-err").textContent = "";
    albumPickerPhotos = [];
    updateAlbumCoverRow();
    el("album-modal").classList.remove("hidden");

    albumPickerPhotos = await invoke("get_photos", {
      filter: { album_id: alb.id, hidden_only: false },
    }).catch(() => []);
    updateAlbumCoverRow();
  }

  function closeCoverPicker() {
    el("cover-modal").classList.add("hidden");
  }

  function closeAlbumModal() {
    closeCoverPicker();
    el("album-modal").classList.add("hidden");
    editingAlbumId = null;
    albumPickerPhotos = [];
  }

  el("btn-edit-album").onclick = () => {
    if (state.filter.album_id == null) return;
    const alb = state.albums.find((a) => a.id === state.filter.album_id);
    if (alb) openAlbumModal(alb);
  };
  el("alb-close-x").onclick = closeAlbumModal;
  el("alb-edit-cancel").onclick = closeAlbumModal;
  el("album-modal").addEventListener("click", (e) => {
    if (e.target === el("album-modal")) closeAlbumModal();
  });
  el("alb-cover-auto").onclick = () => {
    editingAlbumCoverId = null;
    updateAlbumCoverRow();
  };
  el("alb-cover-choose").onclick = () => {
    renderAlbumCoverPicker(albumPickerPhotos);
    el("cover-modal").classList.remove("hidden");
  };
  el("cover-close-x").onclick = closeCoverPicker;
  el("cover-modal").addEventListener("click", (e) => {
    if (e.target === el("cover-modal")) closeCoverPicker();
  });
  el("alb-edit-save").onclick = async () => {
    if (editingAlbumId == null) return;
    const name = el("alb-edit-name").value.trim();
    if (!name) {
      el("alb-edit-err").textContent = "Please enter an album title.";
      return;
    }
    try {
      await invoke("update_album_meta", {
        albumId: editingAlbumId,
        name,
        albumDate: el("alb-edit-date").value,
        location: el("alb-edit-loc").value,
        description: el("alb-edit-desc").value,
      });
      const updated = await invoke("set_album_cover", {
        albumId: editingAlbumId,
        photoId: editingAlbumCoverId,
      });
      const savedId = editingAlbumId;
      closeAlbumModal();
      await refreshSidebar();
      if (state.filter.album_id === savedId) {
        el("view-title").textContent = `Album: ${updated.name}`;
        syncAlbumMetaBar();
      } else if (state.activeKey === "albums-overview") {
        await loadPhotos();
      }
    } catch (err) {
      el("alb-edit-err").textContent = String(err?.message || err);
    }
  };

  // Portable Self-Updater (asks user before downloading/replacing)
  let availableUpdate = null;

  async function runUpdateCheck(manual = false) {
    const fmStatus = el("fm-update-status");
    const fmInstall = el("fm-update-install");
    const fmCheck = el("fm-update-check");
    if (manual) {
      fmCheck.disabled = true;
      fmStatus.textContent = "Checking GitHub Releases...";
    }
    try {
      const info = await invoke("check_for_update");
      availableUpdate = info;
      if (info.has_update && info.download_url) {
        fmStatus.textContent = `v${info.latest_version} available (current: v${info.current_version})`;
        fmInstall.classList.remove("hidden");
        const dismissed = sessionStorage.getItem("picauri.dismissedUpdate");
        if (dismissed !== info.latest_version) {
          el("update-banner-text").textContent =
            `Picauri v${info.latest_version} is available (installed: v${info.current_version}).`;
          el("update-banner").classList.remove("hidden");
        }
      } else {
        fmInstall.classList.add("hidden");
        if (manual) {
          fmStatus.textContent = `Up to date (v${info.current_version})`;
        }
      }
    } catch (err) {
      if (manual) {
        fmStatus.textContent = String(err?.message || err);
      }
    } finally {
      if (manual) fmCheck.disabled = false;
    }
  }

  async function triggerInstallUpdate(btn, statusEl) {
    if (!availableUpdate?.download_url) return;
    btn.disabled = true;
    const oldText = btn.textContent;
    btn.textContent = "Updating...";
    if (statusEl) statusEl.textContent = "Downloading update & restarting...";
    try {
      await invoke("install_update", { downloadUrl: availableUpdate.download_url });
    } catch (err) {
      btn.disabled = false;
      btn.textContent = oldText;
      if (statusEl) statusEl.textContent = String(err?.message || err);
    }
  }

  el("fm-update-check").onclick = () => runUpdateCheck(true);
  el("fm-update-install").onclick = () =>
    triggerInstallUpdate(el("fm-update-install"), el("fm-update-status"));
  el("btn-update-install").onclick = () =>
    triggerInstallUpdate(el("btn-update-install"), el("update-banner-text"));
  el("btn-update-later").onclick = () => {
    if (availableUpdate?.latest_version) {
      sessionStorage.setItem("picauri.dismissedUpdate", availableUpdate.latest_version);
    }
    el("update-banner").classList.add("hidden");
  };

  let searchDebounce = null;
  el("search-input").addEventListener("input", (e) => {
    clearTimeout(searchDebounce);
    searchDebounce = setTimeout(() => {
      state.filter.search = e.target.value;
      loadPhotos();
    }, 180);
  });

  el("btn-slideshow").onclick = () => openLightbox(0, true);
  el("lb-close").onclick = closeLightbox;
  el("lb-prev").onclick = () => { stopSlideshowTimer(); stepLightbox(-1); };
  el("lb-next").onclick = () => { stopSlideshowTimer(); stepLightbox(1); };
  el("lb-play").onclick = toggleSlideshow;
  el("lb-fav").onclick = () => {
    const p = state.photos[state.lightboxIndex];
    if (!p) return;
    const cardStar = document.querySelector(`.photo-card[data-photo-id="${p.id}"] .card-fav`);
    toggleFavoriteOnPhoto(p, cardStar);
  };
  el("lb-reveal").onclick = () => {
    const p = state.photos[state.lightboxIndex];
    if (p) invoke("reveal_in_explorer", { photoId: p.id }).catch(() => {});
  };

  // Tag input in Lightbox: instant commit on datalist pick OR Enter
  let tagSubmitting = false;
  async function commitTagInput(inputEl) {
    if (tagSubmitting) return;
    const p = state.photos[state.lightboxIndex];
    const tagName = inputEl.value.trim();
    if (!p || !tagName) return;
    tagSubmitting = true;
    try {
      p.tags = await invoke("add_photo_tag", { photoId: p.id, tagName });
      inputEl.value = "";
      renderLightboxTags(p);
      await refreshSidebar();
    } finally {
      tagSubmitting = false;
    }
  }

  const tagInput = el("lb-tag-input");
  tagInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      commitTagInput(e.target);
    } else if (e.key === "Escape") {
      e.target.blur();
    }
  });
  tagInput.addEventListener("input", (e) => {
    const val = e.target.value.trim();
    if (!val) return;
    // Selecting an entry from <datalist> fires input with insertReplacementText or undefined inputType
    if (!e.inputType || e.inputType === "insertReplacementText") {
      if (state.allTags.some((t) => t.name.toLowerCase() === val.toLowerCase())) {
        commitTagInput(e.target);
      }
    }
  });
  tagInput.addEventListener("change", (e) => {
    const val = e.target.value.trim();
    if (val && state.allTags.some((t) => t.name.toLowerCase() === val.toLowerCase())) {
      commitTagInput(e.target);
    }
  });

  window.addEventListener("keydown", (e) => {
    const lbHidden = el("lightbox").classList.contains("hidden");
    const tagName = document.activeElement?.tagName;
    const inInput = tagName === "INPUT" || tagName === "TEXTAREA";

    if (lbHidden) {
      if (!inInput && e.key === "Escape") {
        if (!el("view-menu").classList.contains("hidden")) {
          closeViewMenu();
          return;
        }
        if (!el("about-modal").classList.contains("hidden")) {
          closeAbout();
          return;
        }
        if (!el("add-modal").classList.contains("hidden")) {
          closeAddModal();
          return;
        }
        if (!el("cover-modal").classList.contains("hidden")) {
          closeCoverPicker();
          return;
        }
        if (!el("album-modal").classList.contains("hidden")) {
          closeAlbumModal();
          return;
        }
        if (!el("folder-modal").classList.contains("hidden")) {
          closeFolderManager();
          return;
        }
        closeCtxMenu();
        clearSelection();
      } else if (!inInput && (e.ctrlKey || e.metaKey) && (e.key === "a" || e.key === "A")) {
        e.preventDefault();
        state.photos.forEach((p) => state.selectedIds.add(p.id));
        updateSelectionUI();
      } else if (!inInput && (e.key === "Home" || e.key === "End")) {
        if (
          el("album-modal").classList.contains("hidden") &&
          el("folder-modal").classList.contains("hidden")
        ) {
          const main = document.querySelector(".main-area");
          if (main) {
            e.preventDefault();
            main.scrollTop = e.key === "Home" ? 0 : main.scrollHeight;
          }
        }
      } else if (!inInput && (e.key === "h" || e.key === "H") && state.selectedIds.size > 0) {
        e.preventDefault();
        const hide = !state.filter.hidden_only;
        invoke("set_photos_hidden", { photoIds: Array.from(state.selectedIds), hidden: hide }).then(async () => {
          state.selectedIds.clear();
          await refreshSidebar();
          await loadPhotos();
        });
      }
      return;
    }

    if (inInput) return;

    if (e.key === "Escape") closeLightbox();
    else if (e.key === "ArrowLeft") { stopSlideshowTimer(); stepLightbox(-1); }
    else if (e.key === "ArrowRight") { stopSlideshowTimer(); stepLightbox(1); }
    else if (e.key === "Home" && state.photos.length > 0) {
      e.preventDefault();
      stopSlideshowTimer();
      state.lightboxIndex = 0;
      renderLightboxPhoto();
    } else if (e.key === "End" && state.photos.length > 0) {
      e.preventDefault();
      stopSlideshowTimer();
      state.lightboxIndex = state.photos.length - 1;
      renderLightboxPhoto();
    }
    else if (e.key === " ") { e.preventDefault(); toggleSlideshow(); }
    else if (e.key === "h" || e.key === "H") {
      const p = state.photos[state.lightboxIndex];
      if (p) {
        const hide = !state.filter.hidden_only;
        invoke("set_photos_hidden", { photoIds: [p.id], hidden: hide }).then(async () => {
          await refreshSidebar();
          await loadPhotos();
          if (state.photos.length === 0) closeLightbox();
          else {
            state.lightboxIndex = Math.min(state.lightboxIndex, state.photos.length - 1);
            renderLightboxPhoto();
          }
        });
      }
    } else if (e.key === "f" || e.key === "F") {
      const p = state.photos[state.lightboxIndex];
      if (p) {
        const cardStar = document.querySelector(`.photo-card[data-photo-id="${p.id}"] .card-fav`);
        toggleFavoriteOnPhoto(p, cardStar);
      }
    } else if (e.key === "t" || e.key === "T") {
      e.preventDefault();
      tagInput.focus();
    } else if (e.key === "i" || e.key === "I" || e.key === "e" || e.key === "E" || e.key === "w" || e.key === "W") {
      e.preventDefault();
      toggleDrawer();
    }
  });

  // Listen for indexer progress (with live batch UI refresh throttled)
  let lastBatchRefresh = 0;
  let batchRefreshInFlight = false;
  listen("scan-progress", async (event) => {
    lastScanEventAt = Date.now();
    const { phase } = event.payload;
    const wrap = el("progress-wrap");
    showProgress(event.payload);

    if (phase === "batch" || phase === "import_batch") {
      const now = Date.now();
      if (!batchRefreshInFlight && now - lastBatchRefresh >= 4000) {
        batchRefreshInFlight = true;
        lastBatchRefresh = now;
        try {
          await refreshSidebar();
          if (state.lightboxIndex < 0) {
            await loadPhotos({ quiet: true });
          }
        } finally {
          batchRefreshInFlight = false;
        }
      }
    } else if (phase === "done") {
      await refreshSidebar();
      await loadPhotos();
      setTimeout(() => wrap.classList.add("hidden"), 2500);
    }
  });

  listen("thumbs-ready", (event) => {
    for (const id of event.payload) {
      const img = document.querySelector(`.photo-card[data-photo-id="${id}"] img`);
      state.photoCacheBust.set(id, Date.now());
      if (img) img.src = photoUrl("thumb", id);
    }
  });

  listen("roots-changed", async () => {
    showScanStarting("Preparing scan...");
    await refreshSidebar();
    await refreshRootStatus();
  });

  // Initial load + automatic background scan for "always" / interrupted "once" roots
  (async () => {
    await refreshSidebar();
    await loadPhotos();
    invoke("auto_scan_on_start").catch(() => {});
    refreshRootStatus();
    setInterval(() => {
      if (document.visibilityState === "visible") refreshRootStatus();
    }, 30000);
    window.addEventListener("focus", () => refreshRootStatus());
    setTimeout(() => runUpdateCheck(false), 2500);
  })();
})();
