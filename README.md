# Yomu

A manga reader written in Rust, inspired by Mihon's UX but built as a native
Rust app: Slint for the interface, one Rust engine for sources, library and
reader. No JVM, no WebView, no extension APK runtime.

> Status: `v0.2`. Live nhentai.xxx browse with infinite scroll, details, related
> titles and a full reader: seamless vertical strip, paged LTR/RTL, tap zones,
> seek bar, double-tap zoom and next/prev gallery. The dock ships Library,
> History, Updates and Settings backed by a small JSON store, and reading
> resumes where it stopped. The release APK runs on MuMu (Android 12, x86_64).
> Search and downloads are next.

## Why

Mihon is excellent, but its Android UI, extension host and image pipeline are
JVM-heavy. Yomu keeps the parts that matter and moves the hot path to Rust:

- one binary per ABI, no JVM startup, no Kotlin extension host;
- sources are Rust modules behind a `Source` trait;
- the reader owns decode, cache and windowing instead of a WebView;
- the engine is testable from a CLI, so behaviour is checked before touching UI.

The trade-off is deliberate: **Mihon extension APKs do not load in v0.1**.
Native sources ship first; a Rust/WASM plugin SDK and an optional Kotlin
extension bridge are on the roadmap.

## Crates

| Crate | Role |
|---|---|
| `crates/core` | Models, `Source` trait, nhentai.xxx parser, related merge |
| `crates/cli` | Headless CLI + `rust-anything` spec cases |
| `crates/app` | Slint UI, desktop and Android (`NativeActivity`) |

## Quick start

```sh
cargo run -p yomu -- popular --json
cargo run -p yomu -- search "big breasts" --json
cargo run -p yomu -- details https://nhentai.xxx/g/718181/ --json
cargo run -p yomu -- pages https://nhentai.xxx/g/718181/ --json
cargo run -p yomu -- related https://nhentai.xxx/g/718181/ --json
```

Offline, using the embedded fixtures:

```sh
cargo run -p yomu -- details --fixture gallery --json
cargo run -p yomu -- pages   --fixture gallery --json
cargo run -p yomu -- related --fixture gallery --json
```

Desktop UI:

```sh
cargo run -p yomu-app
```

Tests:

```sh
cargo test --workspace
```

## rust-anything

The repo is wired to [rust-anything](https://github.com/erkamyaman/rust-anything):
the MCP server is registered with OpenCode, the skill is installed, and the
engine has a spec the tool can gate.

```sh
rust-anything spec check crates/cli
rust-anything spec approve crates/cli   # the user's step
```

The CLI cases live in `crates/cli/spec/cases` and run against embedded HTML
fixtures, so they are deterministic and network-free.

## Android

Slint targets Android through `cargo-apk2` and NDK r30+:

```sh
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-apk2
./scripts/build-android.ps1
./scripts/build-android.ps1 -Release
./scripts/build-android.ps1 -Release -Abi arm64   # real phones
./scripts/build-android.ps1 -Release -Abi both    # emulator + phones
```

The script finds the SDK/NDK, clears a dead local proxy for Skia's binary
fetch, and writes one APK per ABI under `target/<profile>/apk/`
(`yomu-x86_64-linux-android.apk`, `yomu-aarch64-linux-android.apk`, plus the
last built `yomu.apk`). Debug is fine for layout work; **use `-Release` for the
reader** — WebP decode and layout are several times faster. For local release
tests the script signs with the Android debug key; set
`CARGO_APK_RELEASE_KEYSTORE` and `CARGO_APK_RELEASE_KEYSTORE_PASSWORD` to sign
with your own key.

Install it on a running MuMu instance with `adb install -r`, or use the MuMu
MCP tools.

The reader keeps a window of decoded pages around the viewport, fetches at most
eight at a time, retries transient failures, and evicts pages that fall behind.
Slot height follows each page's real aspect ratio, so spreads and cover pages
join with no gaps. A low-priority background task warms the compressed bytes
for the rest of the chapter, which makes a fast scroll land on a decoded page
instead of a blank one.

Reading controls follow Mihon: tap the centre for the overlay, tap the edges to
page (vertical mode scrolls a viewport), drag the seek bar to jump, and switch
between **Dọc** (seamless strip), **Ngang** (paged LTR) and **Ngược** (paged
RTL) from the bottom bar. Paged mode has drag/snap, double-tap zoom with pan,
and wheel support on desktop. The overlay also steps to the previous/next
related gallery. Past the last page the reader opens a **Hết chương** screen
with the related strip, **Đọc lại**, **Chi tiết** and **Truyện tiếp theo**.
Progress is written to the store every few seconds and on exit, so **Đọc tiếp**
opens on the last page read.

The dock holds **Khám phá**, **Thư viện**, **Lịch sử**, **Cập nhật** and
**Cài đặt**. Khám phá carries its own menu: **Ngẫu nhiên** opens a random
gallery, **Phổ biến** and **Mới nhất** switch between the homepage feed and the
site's "New Uploads" box, and **Bộ lọc** opens a tag/keyword sheet. The
magnifier opens inline search; the grid icon toggles every shelf between covers
and compact rows. Library and history cards show a page-progress pill; updates
re-fetches each saved gallery and flags titles whose page count changed.
Settings persist the default reading mode, page fit, history recording and the
grid/list choice. State lives in `yomu.json` under the app's internal data
directory.

The manifest metadata lives in `crates/app/Cargo.toml`.

## Layout sandbox

Set `YOMU_TEST_PAGE` to a local image to run the reader on the desktop with
that page and no network:

```powershell
$env:YOMU_TEST_PAGE="$PWD\page.png"; cargo run -p yomu-app
```

`YOMU_TEST_DETAIL`, `YOMU_TEST_COVER`, `YOMU_TEST_LIST`, `YOMU_TEST_SEARCH` and
`YOMU_TEST_FILTER` open the detail screen, set a cover, or open the list,
search and filter layouts without touching the network.

## Sources

`nhentai.xxx` is the first source. Popular reads the homepage box list, latest
reads only the "New Uploads" box, random follows `/random/` to a gallery, and
search maps to `/search/?key=`. Related is the site's "More Like This" block
plus a tag-search fill (two random content tags, capped at 20), deduped and
never including the current gallery.

## Legal

Yomu is a reader. It hosts no content and ships no credentials. Sources are
user-selected; follow the law where you are. Adult content is 18+ only.

## License

MIT OR Apache-2.0.
