# Publishing Foto (instructions for the publishing agent)

Foto's website and its Windows installer are published together, as one folder of static files,
on Arnd's own web server. Nothing in this repository uploads anything: CI builds the folder,
you put it on the server.

## What to publish

Every CI run on `main` (workflow **ci**, job **Windows app**) uploads an artifact named
**`Foto-website`**. It is the complete site, ready to serve as it is:

```
index.html  style.css  site.js  icon.svg  icon-192.png
screenshots/   library.png import.png organize.png lightbox.png phone-done.png
download/      Foto-Setup.exe   the installer (per user, no admin rights; the main download)
               Foto-Setup.msi   MSI for company deployment (all users, needs admin)
               Foto.exe         runs without installing
               version.json     {"version","date","commit","setup_bytes"}: the page shows it
```

All links inside the site are relative, so it works at a domain root or in a sub-folder.

## Steps

1. Pick the newest **successful** `ci` run on `main`:
   `gh api "repos/ArndRosemeier/Foto/actions/runs?branch=main&status=success&per_page=1"`
   (use the `workflow_runs[0].id`; check `name` is `ci`).
2. Download its `Foto-website` artifact, for example
   `gh run download <run-id> -R ArndRosemeier/Foto -n Foto-website -D foto-site`,
   or `GET repos/ArndRosemeier/Foto/actions/runs/<run-id>/artifacts` and the artifact's
   `archive_download_url` (a zip). Artifacts are kept for 90 days.
3. Check before uploading: `download/version.json` names the commit you expect, and
   `download/Foto-Setup.exe` is there and larger than a few MB.
4. Upload the folder's contents to the site's directory on the server, replacing the old files.
   Upload `download/` first and `index.html` last, so nobody gets a page whose files are missing.
5. Serve `.exe` and `.msi` as `application/octet-stream`, and `download/version.json` without
   long caching (the page asks for it with `no-cache`).
6. Open the site and check: the download button gets `Foto-Setup.exe`, and the line under the
   button reads "Version x.y.z · <date> · N MB".

## When to publish

When Arnd asks for a new version. A new version number comes from raising `version` in
`app/tauri.conf.json` and `app/Cargo.toml` on `main`; the installer and `version.json` take it
from there. Publishing an unchanged version again (a fix to the website text, new screenshots)
is fine.

## Notes

- The installer is not code-signed, so Windows SmartScreen warns on first download; the site's
  install steps and FAQ explain "More info → Run anyway". Signing would remove the warning
  (a certificate is needed; not set up).
- Website sources: `site/` (HTML, CSS, a little JS, no build step). Screenshots: `docs/screenshots/`.
