# yomu

Headless CLI for the Yomu engine. It is the checked surface: the Android app
uses the same `yomu-core` crate, but the CLI is what `rust-anything` can gate
without an emulator.

## Inputs

- `yomu popular [--page N]`
- `yomu search <query> [--page N]`
- `yomu details <url>`
- `yomu chapters <url>`
- `yomu pages <url>`
- `yomu related <url> [--site-only]`
- `yomu sources`
- Global: `--fixture home|gallery|<path>` reads an embedded or local HTML file
  instead of the network; `--json` prints JSON.

## Outputs

- JSON on stdout with `--json`, tab-separated lines otherwise.
- Exit code 0 on success.
- Errors go to stderr as `yomu: <chain>` and exit 1.

## Errors

- Unknown source: `unknown source ...`.
- Missing fixture file: the file path is named.
- A page or detail block that the parser cannot find is an error, never an
  empty list pretending to be data.

## Out of scope

- UI, library, downloads, tracking. Those live in the app crate.
- Login, Cloudflare, or any request that needs a WebView.

## Open questions

- [x] Which source ships first: nhentai.xxx.
- [x] Related strategy: site "More Like This" plus tag fill, capped at 20.
- [x] Image URL source: the `g_th` JSON embedded in the gallery page.
