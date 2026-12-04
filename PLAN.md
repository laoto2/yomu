# Yomu — build plan

A new Rust manga reader, taking Mihon's UX and features as the reference, not
its codebase. `rust-anything` is the proof harness: the engine is a checked
Rust surface, then the UI consumes it.

## 1. Decisions

| Decision | Value | Why |
|---|---|---|
| Language | Rust 2021/2024 | Hot path, single binary, no JVM |
| UI | Slint 1.19 | Declarative Rust UI, Android backend, no WebView |
| Android packaging | `cargo-apk2` + NDK r30 | NativeActivity, one APK per ABI |
| Engine API | `yomu-core` + `Source` trait | CLI and app share one tested core |
| First source | nhentai.xxx | HTML + embedded page JSON, no API key |
| Related | site block + tag fill | Matches NClientV3's "Related" UX |
| Extensions (v1) | native Rust sources only | Loading Mihon APKs needs a JVM host |
| Extensions (later) | Rust/WASM plugin SDK; optional Kotlin bridge | Keep ecosystem without poisoning the core |
| Proof | `rust-anything` spec on the CLI | Deterministic, no emulator needed |

**Explicit non-goal for v1:** loading Mihon/Kotlin extension APKs. A pure Rust
app cannot execute them; a JVM bridge is a separate, later project.

## 2. Feature matrix

| Mihon feature | Yomu v1 | Phase |
|---|---|---|
| Browse / popular / latest | nhentai.xxx | P1 |
| Search + filters | text + tags | P1/P2 |
| Manga details | title, cover, tags, artist | P1 |
| Reader | long strip, paged, RTL, zoom | P2 |
| Related | detail row + reader-end strip + shuffle | P2 |
| Library | favourites, categories, sort | P3 |
| History | per-chapter progress | P3 |
| Downloads | chapter/page cache, offline | P3 |
| Updates | feed, new-chapter check | P4 |
| Tracking | MAL / AniList / Kitsu | P4 |
| Backup / restore | JSON archive | P4 |
| Extensions | native Rust sources; WASM later | P5 |
| Themes | dark/light, reader themes | P2/P4 |

## 3. Architecture

```
+-----------------------------+
|  crates/app  (Slint UI)     |
|  Browse  Detail  Reader     |
+--------------+--------------+
               |
+--------------v--------------+
|  crates/core                |
|  Source trait, models       |
|  nhentai.xxx parser         |
|  related merge              |
|  (later: db, cache, queue)  |
+--------------+--------------+
               |
+--------------v--------------+
|  HTTP / HTML / JSON         |
+-----------------------------+
```

The CLI is a second consumer of `yomu-core` and the surface `rust-anything`
gates:

```
crates/cli  ->  yomu-core  ->  nhentai.xxx
     ^
     |
rust-anything spec check
```

## 4. Reader design

- **Long strip:** virtualized vertical list; decode only pages in the viewport
  ±2, evict beyond ±6. Target memory: < 256 MB for a 65-page gallery at phone
  resolution.
- **Paged:** horizontal pager, RTL inversion, double-page split for wide scans.
- **Related strip:** appended after the last page of the last chapter, exactly
  the NClientV3 layout. A shuffle button re-rolls the tag fill.
- **Zoom/pan:** per-page transform, double-tap, edge navigation.
- **Progress:** save page + offset every 2 s, flush on pause.

## 5. Source SDK

```rust
#[async_trait]
pub trait Source {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    async fn popular(&self, page: u32) -> Result<Vec<Manga>>;
    async fn search(&self, query: &str, page: u32) -> Result<Vec<Manga>>;
    async fn details(&self, url: &str) -> Result<Manga>;
    async fn chapters(&self, manga: &Manga) -> Result<Vec<Chapter>>;
    async fn pages(&self, chapter: &Chapter) -> Result<Vec<Page>>;
    async fn related(&self, manga: &Manga) -> Result<Vec<Manga>>;
}
```

v1: compiled-in sources. v2: WASM plugins (`wasmtime`/`extism`) with a
capability manifest (network hosts, rate limit). Existing Mihon extensions are
Kotlin; they cannot run in-process without a JVM.

## 6. rust-anything usage

- `rust-anything setup` registered the MCP server with OpenCode and installed
  the skill.
- The CLI has `spec/SPEC.md`, `spec/RULES.md` and three approved-pending cases:
  `details`, `pages`, `related`, all against embedded fixtures.
- `rust-anything spec check crates/cli` runs fmt, clippy, tests, unsafe audit,
  placeholder check and the cases.
- The user approves cases with `rust-anything spec approve crates/cli`; after
  that the same command is the definition of done for the engine slice.
- Later engine units (library DB, cache, download queue) get their own cases.

## 7. Phases

### P0 — tooling and scaffold (done)

- rust-anything installed, MCP + skill registered.
- Workspace, core parser, CLI, fixtures, spec cases, Slint shell.
- Core tests green; spec cases pass; fmt/clippy clean.

### P1 — real data in the UI

- [x] Android debug APK builds with `cargo-apk2` + NDK r30 and runs on MuMu
      (x86_64, Android 12).
- [x] Release APKs for x86_64 emulators and arm64 phones from one script.
- [x] Slint browse, detail and related screens wired to `yomu-core` fixtures.
- [x] Detail meta from the real parser: artist, tag count, 65 pages.
- [x] Live popular listing and cover loading from nhentai.xxx.
- [x] Reader with real page images, aspect-correct seamless slots, windowed
      decode, compressed-byte prefetch, bounded concurrency and retry.
- [x] Related strip at the end of the reader, horizontally scrollable, with
      tap-through to the related gallery.
- [x] End-of-chapter screen with related strip, replay, detail and next title.
- Deliverable: signed debug APK + desktop demo.

### P2 — reader polish (done)

- [x] Seamless vertical strip, paged LTR and RTL, tap zones, edge nav.
- [x] Seek bar, page counter, prev/next page, prev/next related gallery.
- [x] Double-tap zoom with pan, wheel scroll on desktop.
- [x] Windowed decode, byte prefetch, bounded concurrency, retry, eviction.
- [x] Reader settings (default mode, fit) persisted in the store.

### P3 — library, history, updates (done, downloads next)

- [x] JSON store: library, history, settings, page progress.
- [x] Library add/remove, history list, progress pills, resume.
- [x] Updates check over saved titles with a "MỚI" badge.
- [x] Dock with Khám phá / Thư viện / Lịch sử / Cập nhật / Cài đặt.
- [x] Browse menu: random, popular, latest, tag/keyword filter sheet.
- [x] Inline search, grid/list shelves, persisted display mode.
- [x] Full Vietnamese UI, vector dock icons with a sliding active pill.
- [ ] SQLite migration, categories, advanced sort/filter.
- [ ] Download queue, chapter cache, offline reader.

### P4 — updates, tracking, backup

- Library update worker, new-chapter notifications.
- MAL/AniList/Kitsu OAuth + sync.
- JSON backup/restore.

### P5 — plugin SDK

- WASM source ABI, manifest, sandbox, signature.
- Port nhentai.xxx and MangaDex as plugins; keep one built-in fallback.
- Optional Kotlin bridge experiment for Mihon APKs, measured, behind a flag.

### P6 — release

- Signed APKs per ABI, F-Droid-style repo index, CI matrix.
- Crash reporting opt-in, privacy page.

## 8. Risks

| Risk | Mitigation |
|---|---|
| Slint Android maturity | Prove APK early (P1), keep `cargo-apk2` pinned |
| Image memory on long strip | Windowed decode + explicit budget + eviction |
| nhentai.xxx HTML drift | Fixture tests + selector constants in one module |
| No Mihon extensions | Native sources first; WASM SDK; bridge only if demanded |
| Cloudflare/login walls | WebView bridge later; document unsupported sources |
| rust-anything spec approvals | User approves; cases are small and readable |

## 9. Repo layout

```
yomu/
├─ crates/core/        engine, source trait, nhentai parser
├─ crates/cli/         headless CLI + spec/
├─ crates/app/         Slint UI + Android metadata
├─ .github/workflows/  fmt, clippy, tests, app check
├─ README.md
└─ PLAN.md
```
