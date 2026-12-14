"use strict";
const { invoke } = window.__TAURI__.core;
const $ = (id) => document.getElementById(id);
const h = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };
const store = { get: (k) => { try { return localStorage.getItem(k); } catch { return null; } }, set: (k, v) => { try { localStorage.setItem(k, v); } catch {} } };

const S = { movies: [], shown: [], info: {}, poster: {}, watched: new Set(), cur: -1, snap: null };

/* ---------- theme (A = light, B = dark) ---------- */
function theme() { return document.documentElement.dataset.theme || (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light"); }
function setLook(l) { document.documentElement.dataset.look = l; store.set("look", l); $("lookBtn").textContent = l === "archive" ? "Classic style" : "Archive style"; }
function setTheme(t) { document.documentElement.dataset.theme = t; store.set("theme", t); $("themeBtn").textContent = t === "dark" ? "Light mode" : "Dark mode"; }

/* ---------- formatting ---------- */
const dur = (m) => (m ? `${Math.floor(m / 60)}h ${m % 60}m` : "");
const gb = (b) => (b / 2 ** 30).toFixed(2) + " GB";
const sz = (b) => (b >= 2 ** 30 ? gb(b) : b >= 2 ** 20 ? (b / 2 ** 20).toFixed(1) + " MB" : Math.ceil(b / 1024) + " KB");
const langs = (a) => [...new Set(a.map((l) => l.toUpperCase()))].join(", ");
const label = (m) => `${m.title}${m.year ? ` (${m.year})` : ""}`;
function notice(msg) { $("notice").hidden = !msg; $("notice").textContent = msg || ""; }

/* ---------- library ---------- */
const NEW_DAYS = 14;
const isNew = (m) => m.modified * 1000 > Date.now() - NEW_DAYS * 864e5;
const inf = (m) => S.info[m.key];
const filters = {
  all: () => true, new: isNew, bg: (m) => m.bgSubs || m.bgSubsIn || m.bgAudio,
  nobg: (m) => !m.bgSubs && !m.bgSubsIn, "4k": (m) => m.res >= 2160, dup: (m) => m.copies > 1,
};
// Movies without TMDB details go last when sorting by release date or length.
const by = (f, dir) => (a, b) => { const x = f(a), y = f(b); return !x && !y ? a.title.localeCompare(b.title) : !x ? 1 : !y ? -1 : dir * (x < y ? -1 : x > y ? 1 : 0); };
const sorts = {
  title: (a, b) => a.title.localeCompare(b.title), added: (a, b) => b.modified - a.modified,
  year: (a, b) => (b.year || 0) - (a.year || 0), size: (a, b) => b.size - a.size,
  release: by((m) => inf(m)?.release || m.year, -1), long: by((m) => inf(m)?.runtime, -1), short: by((m) => inf(m)?.runtime, 1),
};
const ui = ["kind", "genre", "seen", "filter", "sort"];
const io = new IntersectionObserver((entries) => {
  for (const e of entries) if (e.isIntersecting) { io.unobserve(e.target); fill(e.target); }
}, { rootMargin: "400px" });

async function fill(card) {
  const m = S.shown[+card.dataset.i];
  if (!m) return;
  try {
    await getInfo(m);
    const inf = S.info[m.key];
    if (!inf) return;
    const meta = card.querySelector(".m");
    meta.textContent = `★ ${inf.rating.toFixed(1)}${inf.runtime ? " · " + dur(inf.runtime) : ""}${inf.genres.length ? " · " + inf.genres.slice(0, 3).join(", ") : ""}`;
    if (inf.poster) {
      if (!(inf.tid in S.poster)) S.poster[inf.tid] = await invoke("poster", { tid: inf.tid, path: inf.poster });
      const art = card.querySelector(".art");
      art.style.backgroundImage = `url("${S.poster[inf.tid]}")`;
      art.textContent = "";
    }
  } catch (e) { notice(String(e)); }
}

const getInfo = async (m) => { if (!(m.key in S.info)) S.info[m.key] = await invoke("movie_info", { key: m.key, title: m.title, year: m.year, kind: m.kind }); };

function render() {
  const q = $("search").value.trim().toLowerCase(), kind = $("kind").value, genre = $("genre").value, seen = $("seen").value;
  for (const id of ui) if (id !== "genre" || $("genre").options.length > 1) store.set("f_" + id, $(id).value);
  S.shown = S.movies.filter(filters[$("filter").value] || filters.all)
    .filter((m) => kind === "all" || m.kind === kind)
    .filter((m) => seen === "all" || S.watched.has(m.key) === (seen === "yes"))
    .filter((m) => !genre || (inf(m)?.genres || []).includes(genre))
    .filter((m) => !q || label(m).toLowerCase().includes(q))
    .sort(sorts[$("sort").value] || sorts.title);
  const grid = $("grid");
  grid.replaceChildren();
  S.shown.forEach((m, i) => {
    const c = h("div", "card" + (S.watched.has(m.key) ? " seen" : "") + (isNew(m) ? " isnew" : ""));
    c.dataset.i = i; c.tabIndex = 0; c.setAttribute("role", "button");
    c.append(h("div", "art", m.title), h("div", "t", label(m)), h("div", "m", m.label));
    if (isNew(m)) c.append(h("span", "b new", "NEW"));
    for (const [on, txt] of [[m.res >= 2160, "4K"], [m.hdr, "HDR"], [m.bgAudio, "BG audio"], [m.bgSubs, "BG subs"], [m.bgSubsIn && !m.bgSubs, "BG subs in file"], [m.copies > 1, m.copies + " copies"]])
      if (on) c.append(h("span", "b", txt));
    c.onclick = () => openMovie(i);
    c.onkeydown = (e) => { if (e.key === "Enter") openMovie(i); };
    grid.append(c); io.observe(c);
  });
  showCount();
}
function showCount() {
  const tv = S.movies.filter((m) => m.kind === "tv").length;
  const left = S.movies.filter((m) => !(m.key in S.info)).length;
  $("count").textContent = `Showing ${S.shown.length} · ${S.movies.length - tv} movies, ${tv} TV series` + (S.loading && left ? ` · Loading details ${S.movies.length - left}/${S.movies.length}` : "");
}

/* Fetch TMDB details for everything (cached after the first time), so genre, release date and length work. */
function fillGenres() {
  const sel = $("genre"), keep = sel.value || store.get("f_genre") || "";
  const all = [...new Set(S.movies.flatMap((m) => inf(m)?.genres || []))].sort();
  sel.replaceChildren(h("option", null, "All genres"), ...all.map((g) => h("option", null, g)));
  sel.options[0].value = "";
  sel.value = all.includes(keep) ? keep : "";
}
async function prefetch(run) {
  S.loading = run;
  const todo = S.movies.filter((m) => !(m.key in S.info));
  let i = 0, fails = 0, added = 0;
  const worker = async () => {
    while (i < todo.length && S.loading === run && fails < 5) {
      try { await getInfo(todo[i++]); added++; } catch (e) { fails++; notice(String(e)); }
      if (added % 20 === 0) showCount();
    }
  };
  await Promise.all([worker(), worker(), worker(), worker()]);
  if (S.loading !== run) return;
  S.loading = 0;
  if (added) invoke("save_cache");
  fillGenres();
  render();
}

/* Audio/subtitle languages inside .mkv files, read in small batches in the background (cached by the app). */
const isBg = (l) => /^(bul|bg)(-|$)|bulgarian/i.test(l);
async function readTracks(list) {
  const run = (S.trackRun = Date.now());
  const todo = list.filter((m) => m.kind === "movie" && /\.mkv$/i.test(m.path));
  let changed = false;
  for (let i = 0; i < todo.length && S.trackRun === run; i += 30) {
    const part = todo.slice(i, i + 30);
    let res;
    try { res = await invoke("track_info", { files: part.map((m) => [m.path, m.size, m.modified]) }); } catch { return; }
    for (const m of part) {
      const t = res[m.path]; if (!t) continue;
      m.audio = t.audio; m.subs = t.subs; m.tracks = t.details || [];
      if (t.audio.some(isBg) && !m.bgAudio) { m.bgAudio = true; changed = true; }
      if (t.subs.some(isBg) && !m.bgSubsIn) { m.bgSubsIn = true; changed = true; }
    }
    if (changed && i % 300 === 0) { changed = false; render(); }
  }
  if (changed && S.trackRun === run) render();
}

const ANDROID = () => S.snap?.platform === "android";
async function load() {
  S.snap = await invoke("snapshot");
  document.documentElement.dataset.platform = S.snap.platform;
  S.watched = new Set(S.snap.watched);
  $("path").textContent = S.snap.folder || "No folder chosen";
  if (!S.snap.folder) return openSettings();
  if (!S.snap.hasTmdb) notice("Add your TMDB API key in Settings to see posters and ratings.");
  $("count").textContent = "Scanning…";
  if (!S.movies.length) {
    // show the last scan at once; the new one replaces it (a NAS over Wi-Fi takes a while)
    try { const c = await invoke("cached_library"); if (c.items.length) { S.movies = c.items; fillGenres(); render(); $("count").textContent += " · Updating…"; } } catch {}
  }
  try {
    const lib = await invoke("scan_library");
    S.movies = lib.items;
    notice(lib.note || (S.snap.hasTmdb ? "" : $("notice").textContent));
    fillGenres(); render();
    syncWatched();
    if (S.snap.hasTmdb) prefetch(Date.now());
    readTracks(S.movies);
  }
  catch (e) { showCount(); notice(String(e)); }
}

/* ---------- movie popup ---------- */
function status(el, msg, err) { el.textContent = msg; el.classList.toggle("err", !!err); }
async function openMovie(i) {
  const m = S.shown[i]; if (!m) return;
  S.cur = i;
  try { await getInfo(m); } catch (e) { status($("mStatus"), String(e), true); }
  const inf = S.info[m.key], tv = m.kind === "tv";
  $("mTitle").textContent = label(m);
  $("mMeta").textContent = inf ? [`★ ${inf.rating.toFixed(1)}`, inf.release && new Date(inf.release).toLocaleDateString(), dur(inf.runtime) + (tv && inf.runtime ? " per episode" : ""), inf.genres.join(", ")].filter(Boolean).join(" · ") : "No TMDB info";
  $("mText").textContent = inf ? inf.overview : "";
  $("mFacts").textContent = [isNew(m) && "NEW", m.label, m.bgAudio && "BG audio", m.bgSubs && "BG subs", `added ${new Date(m.modified * 1000).toLocaleDateString()}`, gb(m.size)].filter(Boolean).join(" · ");
  showTracks(m);
  $("mFile").textContent = m.path;
  const art = $("mArt");
  art.textContent = m.title; art.style.backgroundImage = "";
  if (inf && inf.poster && S.poster[inf.tid]) { art.style.backgroundImage = `url("${S.poster[inf.tid]}")`; art.textContent = ""; }
  $("mWatch").textContent = S.watched.has(m.key) ? "Mark not watched" : "Mark watched";
  $("mSub").disabled = !inf; $("mSub").hidden = tv; $("mPlay").hidden = tv;
  $("mOpen").textContent = tv ? "Open series folder" : "Open folder";
  status($("mStatus"), "");
  if (!$("movieDlg").open) show($("movieDlg"));
}
/* Track list: "BUL AC3 5.1 default, ENG DTS 5.1 + 3 more" (Bulgarian first; hover shows all). */
const chan = (n) => ({ 1: "1.0", 2: "2.0", 6: "5.1", 7: "6.1", 8: "7.1" })[n] || (n ? n + "ch" : "");
const trackText = (t) => [t.lang.toUpperCase(), t.codec, chan(t.channels), t.default && "default", t.forced && "forced", t.name && `“${t.name}”`].filter(Boolean).join(" ");
function trackLine(title, list, n = 3) {
  if (!list.length) return null;
  const all = [...list].sort((a, b) => isBg(b.lang) - isBg(a.lang)).map(trackText);
  const d = h("div", null, `${title}: ${all.slice(0, n).join(", ")}${all.length > n ? ` + ${all.length - n} more` : ""}`);
  d.title = all.join("\n");
  return d;
}
function showTracks(m) {
  const t = m.tracks || [], box = $("mTracks");
  box.replaceChildren(...[trackLine("Audio", t.filter((x) => x.kind === "audio")), trackLine("Subs in file", t.filter((x) => x.kind === "subs"))].filter(Boolean));
  box.hidden = !box.childElementCount;
}
const cur = () => S.shown[S.cur];
$("mClose").onclick = () => $("movieDlg").close();
$("mPrev").onclick = () => openMovie(Math.max(0, S.cur - 1));
$("mNext").onclick = () => openMovie(Math.min(S.shown.length - 1, S.cur + 1));
$("mOpen").onclick = () => cur().kind === "tv" ? invoke("play", { path: cur().dir }) : invoke("reveal", { path: cur().path });
$("mPlay").onclick = async () => { try { await invoke("play", { path: cur().path }); } catch (e) { status($("mStatus"), String(e), true); } };
$("mCopy").onclick = async () => { try { await navigator.clipboard.writeText(cur().path); status($("mStatus"), "File location copied."); } catch { status($("mStatus"), "Could not copy. The path is shown above.", true); } };
$("mWatch").onclick = async () => {
  const m = cur(), now = await invoke("toggle_watched", { key: m.key });
  now ? S.watched.add(m.key) : S.watched.delete(m.key);
  $("mWatch").textContent = now ? "Mark not watched" : "Mark watched";
  render();
  syncWatched();
};
/* Watched marks are shared with the other device through a small file in the movie folder (newest change wins). */
async function syncWatched() {
  try {
    const w = new Set(await invoke("sync_watched"));
    const same = w.size === S.watched.size && [...w].every((k) => S.watched.has(k));
    if (!same) { S.watched = w; render(); }
  } catch {}
}
$("mSub").onclick = async () => {
  const m = cur(), inf = S.info[m.key];
  $("mSub").disabled = true; status($("mStatus"), "Looking for a Bulgarian subtitle…");
  try {
    const name = await invoke("download_sub", { path: m.path, tid: inf.tid });
    m.bgSubs = true; status($("mStatus"), `Saved ${name} next to the movie.`); render();
  } catch (e) { status($("mStatus"), String(e), true); }
  $("mSub").disabled = false;
};

/* ---------- settings ---------- */
function openSettings() {
  const s = S.snap || {};
  $("fFolder").value = s.folder || ""; $("fTv").value = s.tvFolder || ""; $("fPlain").checked = !!s.plainSrt; $("fUser").value = s.osUser || "";
  $("fTmdb").placeholder = s.hasTmdb ? "Saved" : ""; $("fOsKey").placeholder = s.hasOsKey ? "Saved" : ""; $("fOsPass").placeholder = s.hasOsPass ? "Saved" : "";
  for (const id of ["fTmdb", "fOsKey", "fOsPass", "fNasPass"]) $(id).value = "";
  $("fNasUser").value = s.nasUser || ""; $("fNasPass").placeholder = s.hasNasPass ? "Saved" : "";
  const nas = s.platform === "android";
  $("fFolder").placeholder = nas ? "\\\\192.168.1.2\\video\\Movies" : "Z:\\Movies";
  $("fTv").placeholder = nas ? "\\\\192.168.1.2\\video\\TV" : "Z:\\TV";
  status($("fStatus"), "");
  show($("setDlg"));
}
const browse = (field, title) => async () => {
  const d = window.__TAURI__.dialog;
  const p = d && await d.open({ directory: true, title });
  if (p) $(field).value = p;
};
/* Network browser (Android): devices on the Wi-Fi -> shares -> folders. Paths are "/host/share/folder". */
const N = { field: "", path: "", run: 0 };
const toUnc = (p) => "\\\\" + p.split("/").filter(Boolean).join("\\");
const fromUnc = (v) => { const p = v.trim().replace(/^smb:\/\/|^\\\\|^\/\//, "").split(/[\\/]/).filter(Boolean); return p.length ? "/" + p.join("/") : ""; };
function nasItems(names, cls, onPick) {
  $("nList").replaceChildren(...names.map((n) => { const b = h("button", cls, n); b.type = "button"; b.onclick = () => onPick(n); return b; }));
}
async function nasOpen(path) {
  const run = ++N.run;
  N.path = path;
  const depth = path.split("/").filter(Boolean).length;
  $("nPath").textContent = path ? toUnc(path) : "Devices on your Wi-Fi";
  $("nUse").disabled = depth < 2; $("nUp").disabled = !path;
  $("nList").replaceChildren();
  status($("nStatus"), path ? "Reading…" : "Looking for devices with shared folders (a few seconds)…");
  try {
    if (!path) {
      const r = await invoke("nas_hosts");
      if (run !== N.run) return;
      status($("nStatus"), r.hosts.length ? "Tap your NAS." : "No devices found. Type the NAS address below.", !r.hosts.length);
      return nasItems(r.hosts, "host", (ip) => nasOpen("/" + ip));
    }
    const names = await invoke("nas_list", { path, user: $("fNasUser").value.trim(), pass: $("fNasPass").value });
    if (run !== N.run) return;
    status($("nStatus"), names.length ? "" : (depth < 2 ? "No shared folders found." : "No folders here. Tap \"Use this folder\"."));
    nasItems(names, "", (n) => nasOpen(path + "/" + n));
  } catch (e) { if (run === N.run) status($("nStatus"), String(e), true); }
}
const nasBrowse = (field) => () => {
  N.field = field;
  const cur = fromUnc($(field).value || $("fFolder").value);
  show($("nasDlg"));
  nasOpen(cur && field === "fTv" && !$(field).value ? cur.split("/").slice(0, -1).join("/") : cur);
};
$("nBrowse").onclick = nasBrowse("fFolder");
$("nBrowseTv").onclick = nasBrowse("fTv");
$("nUp").onclick = () => nasOpen(N.path.split("/").slice(0, -1).join("/"));
$("nUse").onclick = () => { $(N.field).value = toUnc(N.path); $("nasDlg").close(); };
$("nGo").onclick = () => { const a = fromUnc($("nAddr").value); if (a) nasOpen(a); };
$("nClose").onclick = () => $("nasDlg").close();
$("nasDlg").addEventListener("close", () => N.run++);
$("browse").onclick = browse("fFolder", "Choose your movie folder");
$("browseTv").onclick = browse("fTv", "Choose your TV folder");
$("setForm").onsubmit = async (e) => {
  e.preventDefault();
  if (!e.submitter || e.submitter.value !== "save") return $("setDlg").close();
  try {
    await invoke("save_settings", { folder: $("fFolder").value, tvFolder: $("fTv").value, plainSrt: $("fPlain").checked, osUser: $("fUser").value, tmdbKey: $("fTmdb").value, osKey: $("fOsKey").value, osPass: $("fOsPass").value, nasUser: $("fNasUser").value, nasPass: $("fNasPass").value });
    $("setDlg").close(); S.loading = 0; S.info = {}; D.groups = []; load();
  } catch (err) { status($("fStatus"), String(err), true); }
};
$("fForget").onclick = async () => { await invoke("forget_secrets"); S.snap = await invoke("snapshot"); openSettings(); status($("fStatus"), "Saved keys removed."); };
$("settingsBtn").onclick = openSettings;

/* ---------- duplicates ---------- */
const D = { groups: [], keep: [], on: [] };
function tab(t) {
  for (const [b, v, n] of [["tabLib", "libView", "lib"], ["tabDup", "dupView", "dup"], ["tabOrg", "orgView", "org"], ["tabJunk", "junkView", "junk"]]) { $(b).classList.toggle("on", t === n); $(v).hidden = t !== n; }
  if (t === "dup" && !D.groups.length && !D.busy) findDups();
  if (t === "org") orgCount();
  if (t === "junk") { if (!J.shown && !J.busy) junkFind(); else junkCount(); }
  if (t === "lib" && D.dirty) { D.dirty = false; S.loading = 0; load(); }
}
$("tabLib").onclick = () => tab("lib");
$("tabDup").onclick = () => tab("dup");
$("tabOrg").onclick = () => tab("org");
$("tabJunk").onclick = () => tab("junk");
const moving = () => D.groups.flatMap((g, i) => (D.on[i] ? g.copies.filter((_, j) => j !== D.keep[i]) : []));
function dupCount() {
  const mv = moving(), size = mv.reduce((a, c) => a + c.size, 0);
  $("dCount").textContent = D.busy ? D.busy : D.groups.length ? `${D.groups.length} movies with copies · ${mv.length} to move (${gb(size)})` : "No duplicates found";
  $("dMove").disabled = !!D.busy || !mv.length;
  $("dUndo").disabled = !!D.busy || !S.snap?.undoCount;
}
function renderDups() {
  const list = $("dList");
  list.replaceChildren();
  D.groups.forEach((g, i) => {
    const box = h("div", "grp" + (D.on[i] ? "" : " off"));
    const head = h("h3");
    const inc = h("input"); inc.type = "checkbox"; inc.checked = D.on[i]; inc.setAttribute("aria-label", "Include " + g.title);
    inc.onchange = () => { D.on[i] = inc.checked; renderDups(); };
    head.append(inc, h("span", null, `${g.title}${g.year ? ` (${g.year})` : ""}`), h("small", null, `${g.copies.length} copies`));
    box.append(head);
    g.copies.forEach((c, j) => {
      const row = h("div", "cp"), lab = h("label"), r = h("input");
      r.type = "radio"; r.name = "keep" + i; r.checked = D.keep[i] === j; r.disabled = !D.on[i];
      r.onchange = () => { D.keep[i] = j; renderDups(); };
      lab.append(r, h("span", null, "Keep"));
      const keep = D.keep[i] === j;
      row.append(lab, h("span", "t", c.label || "Unknown quality"), h("span", null, gb(c.size)));
      for (const [on, txt] of [[c.res >= 2160, "4K"], [c.hdr, "HDR"], [c.bgAudio, "BG audio"], [c.bgSubs, "BG subs"]]) if (on) row.append(h("span", "b", txt));
      if (c.audio.length) row.append(h("span", "go", "Audio: " + langs(c.audio)));
      row.append(h("span", "go" + (keep ? " keep" : ""), !D.on[i] ? "" : keep ? "stays" : "→ _Duplicates"));
      const open = h("button", "btn out sm desk", "Open folder"); open.type = "button"; open.onclick = () => invoke("reveal", { path: c.path });
      row.append(h("div", "p", c.path), open);
      box.append(row);
    });
    const kept = g.copies[D.keep[i]];
    if (D.on[i] && !kept.bgAudio && g.copies.some((c, j) => j !== D.keep[i] && c.bgAudio))
      box.append(h("div", "warn", "⚠ A copy you are moving has Bulgarian audio. The copy you keep does not."));
    list.append(box);
  });
  dupCount();
}
async function findDups() {
  const pref = $("dPrefer").value;
  store.set("d_prefer", pref);
  D.busy = "Looking for duplicates…"; D.groups = []; renderDups();
  try {
    D.groups = await invoke("find_duplicates", { prefer1080: pref === "1080" });
    D.keep = D.groups.map(() => 0); D.on = D.groups.map(() => true);
  } catch (e) { notice(String(e)); }
  D.busy = ""; renderDups();
}
async function afterMove(r, what) {
  S.snap.undoCount = r.undoCount; D.dirty = true;
  notice(`${what} ${r.moved} file${r.moved === 1 ? "" : "s"}.` + (r.errors.length ? " " + r.errors.join(" ") : ""));
  await findDups();
}
$("dFind").onclick = findDups;
$("dPrefer").onchange = findDups;
function ask(title, text, yes, fn) { $("askTitle").textContent = title; $("askText").textContent = text; $("askYes").textContent = yes; S.ask = fn; show($("askDlg")); }
$("askNo").onclick = () => $("askDlg").close();
$("askYes").onclick = () => { $("askDlg").close(); S.ask?.(); };
$("dMove").onclick = () => {
  const mv = moving();
  ask("Move extra copies?", `${mv.length} file${mv.length === 1 ? "" : "s"} (${gb(mv.reduce((a, c) => a + c.size, 0))}) will be moved to ${S.snap.folder}\\_Duplicates. Nothing is deleted, and you can undo this.`, "Move", moveDups);
};
const moveDups = async () => {
  const plans = D.groups.map((g, i) => D.on[i] && { keep: g.copies[D.keep[i]].path, moves: g.copies.filter((_, j) => j !== D.keep[i]).map((c) => c.path) }).filter(Boolean);
  D.busy = "Moving…"; dupCount();
  try { await afterMove(await invoke("move_duplicates", { plans }), "Moved"); } catch (e) { D.busy = ""; dupCount(); notice(String(e)); }
};
$("dUndo").onclick = async () => {
  D.busy = "Moving back…"; dupCount();
  try { await afterMove(await invoke("undo_duplicates"), "Moved back"); } catch (e) { D.busy = ""; dupCount(); notice(String(e)); }
};
{ const p = store.get("d_prefer"); if (p) $("dPrefer").value = p; }
/* ---------- organize ---------- */
const O = { items: [], skipped: [], on: [], shown: false, open: {} };
const base = (p) => p.split(/[\\/]/).pop();
const rel = (p) => { for (const r of [S.snap?.folder, S.snap?.tvFolder]) if (r && p.toLowerCase().startsWith(r.toLowerCase())) return p.slice(r.length).replace(/^[\\/]/, ""); return p; };
const oOpts = () => ({ subfolders: $("oSub").checked, renameFolders: $("oFold").checked, withSubs: $("oSubs").checked, tv: $("oTv").checked, matchSubs: $("oMatch").checked });
function orgCount() {
  const n = O.on.filter(Boolean).length;
  $("oCount").textContent = O.busy || (O.shown ? `${O.items.length} to rename · ${n} selected` + (O.skipped.length ? ` · ${O.skipped.length} left as they are` : "") : "");
  $("oApply").disabled = !!O.busy || !n;
  $("oUndo").disabled = !!O.busy || !S.snap?.orgUndoCount;
  $("oAll").checked = O.items.length > 0 && n === O.items.length;
}
function orgRow(i) {
  const it = O.items[i], row = h("label", "orow"), cb = h("input");
  cb.type = "checkbox"; cb.checked = O.on[i];
  cb.onchange = () => { O.on[i] = cb.checked; orgCount(); };
  const txt = h("div", "otxt");
  txt.append(h("div", "old", rel(it.from)), h("div", "new", "→ " + rel(it.to)));
  if (it.notes.length) txt.append(h("div", "note", it.notes.join(" · ")));
  row.append(cb, txt);
  return row;
}
function renderOrg() {
  const list = $("oList");
  list.replaceChildren();
  if (O.shown && !O.items.length) list.append(h("p", "hint", "Everything already has a clean name."));
  const movies = O.items.map((_, i) => i).filter((i) => O.items[i].kind === "movie");
  if (movies.length) { const g = h("div", "grp"); g.append(h("h3", null, `Movies (${movies.length})`), ...movies.map(orgRow)); list.append(g); }
  const shows = new Map();
  O.items.forEach((it, i) => { if (it.kind === "tv") { if (!shows.has(it.group)) shows.set(it.group, []); shows.get(it.group).push(i); } });
  for (const [name, idx] of shows) {
    const g = h("details", "grp"), sum = h("summary"), cb = h("input");
    cb.type = "checkbox"; cb.checked = idx.every((i) => O.on[i]); cb.setAttribute("aria-label", "Include " + name);
    cb.onclick = (e) => e.stopPropagation();
    cb.onchange = () => { idx.forEach((i) => (O.on[i] = cb.checked)); renderOrg(); };
    sum.append(cb, h("b", null, ` ${name}`), h("small", null, ` ${idx.length} episode${idx.length === 1 ? "" : "s"}`));
    g.append(sum, ...idx.map(orgRow));
    g.ontoggle = () => (O.open[name] = g.open);
    g.open = !!O.open[name];
    list.append(g);
  }
  if (O.skipped.length) {
    const g = h("details", "grp off");
    g.append(h("summary", null, `Left as they are (${O.skipped.length})`), ...O.skipped.map((k) => { const d = h("div", "orow"); d.append(h("div", "otxt", `${rel(k.path)} — ${k.why}`)); return d; }));
    list.append(g);
  }
  orgCount();
}
async function orgPreview() {
  O.busy = "Looking…"; orgCount();
  try {
    const p = await invoke("organize_preview", { options: oOpts() });
    O.items = p.items; O.skipped = p.skipped; O.on = p.items.map(() => true); O.shown = true;
  } catch (e) { notice(String(e)); }
  O.busy = ""; renderOrg();
}
async function afterOrg(r, what) {
  S.snap.orgUndoCount = r.undoCount; D.dirty = true; D.groups = []; J.shown = false;
  notice(`${what} ${r.moved} file${r.moved === 1 ? "" : "s"} or folder${r.moved === 1 ? "" : "s"}.` + (r.errors.length ? " " + r.errors.join(" ") : ""));
  await orgPreview();
}
$("oFind").onclick = orgPreview;
for (const id of ["oSub", "oFold", "oTv", "oSubs", "oMatch"]) { const v = store.get(id); if (v) $(id).checked = v === "1"; $(id).onchange = () => { store.set(id, $(id).checked ? "1" : "0"); if (O.shown) orgPreview(); }; }
for (const l of document.querySelectorAll(".opts label[data-tip]")) {
  l.title = l.dataset.tip;
  const show = () => ($("oTip").textContent = l.dataset.tip), hide = () => ($("oTip").textContent = "");
  l.onmouseenter = show; l.onmouseleave = hide; l.onfocusin = show; l.onfocusout = hide;
}
$("oAll").onchange = () => { O.on = O.items.map(() => $("oAll").checked); renderOrg(); };
$("oApply").onclick = () => {
  const n = O.on.filter(Boolean).length;
  ask("Rename and move?", `${n} movie${n === 1 ? "" : "s"} or episode${n === 1 ? "" : "s"} will get the new names shown. Nothing is deleted or overwritten, and Undo puts everything back.`, "Rename", async () => {
    O.busy = "Renaming…"; orgCount();
    try { await afterOrg(await invoke("organize_apply", { items: O.items.filter((_, i) => O.on[i]) }), "Renamed"); } catch (e) { O.busy = ""; orgCount(); notice(String(e)); }
  });
};
$("oUndo").onclick = async () => {
  O.busy = "Putting back…"; orgCount();
  try { await afterOrg(await invoke("organize_undo"), "Put back"); } catch (e) { O.busy = ""; orgCount(); notice(String(e)); }
};
/* ---------- clean up ---------- */
const J = { items: [], on: [], shown: false };
function junkCount() {
  const sel = J.items.filter((_, i) => J.on[i]), n = sel.length;
  $("jCount").textContent = J.busy || (J.shown ? (J.items.length ? `${J.items.length} leftovers · ${n} selected (${sz(sel.reduce((a, j) => a + j.size, 0))})` : "No leftovers found") : "");
  $("jMove").disabled = !!J.busy || !n;
  $("jUndo").disabled = !!J.busy || !S.snap?.junkUndoCount;
  $("jAll").checked = J.items.length > 0 && n === J.items.length;
}
function renderJunk() {
  const list = $("jList");
  list.replaceChildren();
  const groups = new Map();
  J.items.forEach((j, i) => { if (!groups.has(j.why)) groups.set(j.why, []); groups.get(j.why).push(i); });
  for (const [why, idx] of groups) {
    const g = h("div", "grp"), head = h("h3"), cb = h("input");
    cb.type = "checkbox"; cb.checked = idx.every((i) => J.on[i]); cb.setAttribute("aria-label", "Include all: " + why);
    cb.onchange = () => { idx.forEach((i) => (J.on[i] = cb.checked)); renderJunk(); };
    head.append(cb, h("span", null, why[0].toUpperCase() + why.slice(1)), h("small", null, `${idx.length} file${idx.length === 1 ? "" : "s"}`));
    g.append(head);
    for (const i of idx) {
      const row = h("label", "orow"), c = h("input");
      c.type = "checkbox"; c.checked = J.on[i];
      c.onchange = () => { J.on[i] = c.checked; renderJunk(); };
      const txt = h("div", "otxt");
      txt.append(h("div", "old", rel(J.items[i].path)), h("div", "note", sz(J.items[i].size)));
      row.append(c, txt);
      g.append(row);
    }
    list.append(g);
  }
  junkCount();
}
async function junkFind() {
  J.busy = "Looking…"; junkCount();
  try { J.items = await invoke("junk_find"); J.on = J.items.map(() => true); J.shown = true; } catch (e) { notice(String(e)); }
  J.busy = ""; renderJunk();
}
async function afterJunk(r, what) {
  S.snap.junkUndoCount = r.undoCount; D.dirty = true; D.groups = [];
  notice(`${what} ${r.moved} file${r.moved === 1 ? "" : "s"}.` + (r.errors.length ? " " + r.errors.join(" ") : ""));
  await junkFind();
}
$("jFind").onclick = junkFind;
$("jAll").onchange = () => { J.on = J.items.map(() => $("jAll").checked); renderJunk(); };
$("jMove").onclick = () => {
  const sel = J.items.filter((_, i) => J.on[i]);
  ask("Move leftovers to _Junk?", `${sel.length} file${sel.length === 1 ? "" : "s"} (${sz(sel.reduce((a, j) => a + j.size, 0))}) will be moved to the _Junk folder. Nothing is deleted, and you can undo this.`, "Move", async () => {
    J.busy = "Moving…"; junkCount();
    try { await afterJunk(await invoke("junk_move", { paths: sel.map((j) => j.path) }), "Moved"); } catch (e) { J.busy = ""; junkCount(); notice(String(e)); }
  });
};
$("jUndo").onclick = async () => {
  J.busy = "Moving back…"; junkCount();
  try { await afterJunk(await invoke("junk_undo"), "Moved back"); } catch (e) { J.busy = ""; junkCount(); notice(String(e)); }
};
$("rescanBtn").onclick = () => { S.loading = 0; load(); };
$("surprise").onclick = () => {
  const pool = S.shown.filter((m) => !S.watched.has(m.key));
  const list = pool.length ? pool : S.shown;
  if (!list.length) return notice("Nothing to pick from. Change the filters.");
  openMovie(S.shown.indexOf(list[Math.floor(Math.random() * list.length)]));
};
$("helpBtn").onclick = () => { $("ver").textContent = "Version " + (S.snap?.version || "?"); show($("helpDlg")); };
$("helpClose").onclick = () => $("helpDlg").close();

/* ---------- dialogs: on Android the Back button closes the open window ---------- */
const dlgStack = [];
let skipPop = 0;
function show(dlg) {
  if (dlg.open) return;
  dlg.showModal();
  dlgStack.push(dlg);
  if (ANDROID()) history.pushState({ dlg: dlg.id }, "");
}
for (const d of document.querySelectorAll("dialog")) d.addEventListener("close", () => {
  const i = dlgStack.indexOf(d); if (i >= 0) dlgStack.splice(i, 1);
  if (history.state?.dlg === d.id) { skipPop++; history.back(); }
});
// Back closes only the window on top (e.g. the NAS browser over Settings).
addEventListener("popstate", () => { if (skipPop) { skipPop--; return; } const d = dlgStack.pop(); if (d?.open) d.close(); });

/* ---------- wiring ---------- */
new ResizeObserver(() => document.documentElement.style.setProperty("--pinh", $("pin").offsetHeight + "px")).observe($("pin"));
for (const id of ui) { const v = store.get("f_" + id); if (v && id !== "genre" && [...$(id).options].some((o) => o.value === v)) $(id).value = v; }
for (const id of ["search", ...ui]) $(id).oninput = render;
$("zoom").oninput = (e) => { document.documentElement.style.setProperty("--z", e.target.value + "px"); store.set("zoom", e.target.value); };
$("lookBtn").onclick = () => setLook(document.documentElement.dataset.look === "archive" ? "classic" : "archive");
$("themeBtn").onclick = () => setTheme(theme() === "dark" ? "light" : "dark");
const z = store.get("zoom"); if (z) { $("zoom").value = z; document.documentElement.style.setProperty("--z", z + "px"); }
setTheme(store.get("theme") || theme());
setLook(store.get("look") || "classic");
load();
