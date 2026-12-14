# Foto

A photo and video library for your computer, filled from your phone over Wi-Fi, laid out the way you
want, and never holding the same photo twice.

**[Website](https://arndrosemeier.github.io/Foto/)** ·
**[Download for Windows](https://github.com/ArndRosemeier/Foto/releases/latest/download/Foto-Setup.exe)**
(Windows 10 and 11, installs without administrator rights)

![Library](docs/screenshots/library.png)

- **Phone import without an app.** The computer shows a QR code; the phone opens a web page served
  by the computer over the local network, you pick photos and videos, and they arrive.
- **A USB cable.** Plug in an Android phone (unlocked, "File transfer"), an iPhone (unlocked,
  "Trust", Apple Devices app installed) or a camera card. Foto notices it, counts what is new, and
  imports with one click, or by itself each time that device is plugged in. Files it already had
  from that device are not read again.
- **Bluetooth (Android).** Foto opens Windows' receive window; the phone shares photos to the
  computer, Windows saves them in Foto's inbox, and Foto takes them in. Any other folder (a
  Downloads or sync folder) can be watched the same way.
- **Transfers that do not break.** Files go in checksummed chunks. Wi-Fi drops, a closed page, a
  computer that restarts mid-way: the transfer goes on from the last good byte. A damaged chunk is
  refused and sent again, and the whole file is checked against the phone's hash before it counts.
- **No duplicates, ever.** Every file is known by the BLAKE3 hash of its bytes, and the catalog
  refuses a second copy at the database level. Renamed copies, the same photo from two phones, a
  camera card imported twice: stored once. The phone asks first, so known photos are not even sent.
- **Your folder layout.** Templates such as `{year}/{year}-{month} {month_name}` / `{name}`, filled
  from EXIF dates (and MP4/MOV creation times). Change the layout later and Foto moves every file,
  with a journal so a power cut mid-way is finished on the next start.
- **Safe writes.** A file appears at its final path only complete and verified: written under a
  temporary name next to its destination, synced, re-read and checked, then renamed.

| Import | Organize | Phone |
| --- | --- | --- |
| ![Import](docs/screenshots/import.png) | ![Organize](docs/screenshots/organize.png) | ![Phone](docs/screenshots/phone-done.png) |

## Using it

1. Install Foto with `Foto-Setup.exe` from the [latest release](https://github.com/ArndRosemeier/Foto/releases/latest)
   (or run `Foto.exe` from there without installing). Windows may warn that it protected your PC:
   **More info → Run anyway** (the installer is not code-signed). The library
   starts in `Pictures\Foto`; change it under **Organize**.
2. **Import** shows a QR code. Scan it with the phone (same Wi-Fi), open the link, choose photos.
   Windows asks once whether Foto may use the network: allow it on private networks.
3. Watch them arrive. Keep the phone's page open and the screen on while it sends.

The phone link carries a pairing secret; without it nobody on the network can send files. The
library itself (browsing, moving files) only answers on the computer it runs on. **Import → Make a
new pairing code** cuts off old links.

Over Wi-Fi the phone and computer must be able to reach each other: company networks and VPNs
often block this; a phone hotspot, the USB cable or Bluetooth work there.

**To phone** puts library photos back onto phones, only ever adding: choose years or months
for each phone, and Foto adds what that phone has not got (it knows what each phone gave the
library and what it was given, by content).
- Android: copied over the cable into `Pictures/Foto` on the phone.
- iPhone: Windows may only read from iPhones, so Foto fills a folder beside the library (hard
  links, no extra disk space) and opens Apple Devices, with the one-time steps to sync that
  folder. Apple Devices does not skip photos already on the phone, which is why Foto picks them.

Phone pages on plain `http://` cannot read the camera roll by themselves or keep running in the
background: you choose the photos (select all is fine, already-imported ones are skipped).

## How it is built

| Part | What | Where |
| --- | --- | --- |
| `foto-core` | Catalog (SQLite), hashing, ingest, organizer, resumable uploads, thumbnails | `crates/foto-core` |
| `foto-devices` | Plugged-in sources: phones through Windows Portable Devices, drives with a `DCIM` folder | `crates/foto-devices` |
| `foto-server` | Local HTTP server: desktop API + event stream, phone API, embedded web UI; `foto` CLI | `crates/foto-server` |
| Web UI | Svelte 5: desktop app (`index.html`) and phone page (`phone.html`) | `web/` |
| Desktop app | Tauri 2 window around the server (WebView2 on Windows) | `app/` |

Phone upload protocol (`/m/*`, token in `X-Foto-Token`):

1. `POST /m/check` with each file's size and *quick fingerprint* (BLAKE3 of first + last 64 KiB):
   which ones the library probably has. Those are skipped.
2. `POST /m/uploads` opens an upload keyed by name, size and modified time; reopening the same file
   returns the bytes already held, so it resumes.
3. `PUT /m/uploads/{id}?offset=N` with a chunk and its BLAKE3 in `X-Chunk-Hash`. 409 says where to
   go on (a repeated chunk), 422 means damaged (send again).
4. `POST /m/uploads/{id}/finish` with the whole file's BLAKE3: stored, or a duplicate.

## Developing

```bash
cd web && npm ci && npm run build && cd ..   # the UI is embedded into the server
cargo test --workspace                        # core and server
cargo run -p foto-server --release            # the server, opens the UI in your browser
cd web && npm test                            # fingerprint parity with Rust
cargo build -p foto-server && (cd web && FOTO_BIN=../target/debug/foto npm run test:e2e)
cd app && npx @tauri-apps/cli@2 build         # the desktop app and installers
```

`npm run dev` in `web/` serves the UI with hot reload against a running `foto` on port 47321.

CI (`.github/workflows/ci.yml`) runs the tests on Linux, including the phone uploader against the
real server through a network that drops requests, loses answers, damages a chunk and restarts
the server mid-file, and builds the Windows installer (artifact **Foto-Windows-installer**).

## Releasing and the website

- Raise `version` in `app/tauri.conf.json` (and `app/Cargo.toml`), push to `main`, then push a tag
  `v<version>`. The `release` workflow builds the installers and publishes a GitHub release with
  `Foto-Setup.exe`, `Foto-Setup.msi` and `Foto.exe`. The website's buttons always point at the
  newest release.
- The website is `site/` (plain HTML, CSS and a little JS; the screenshots come from
  `docs/screenshots/`). The `site` workflow publishes it to GitHub Pages on every push to `main`
  that changes it.
