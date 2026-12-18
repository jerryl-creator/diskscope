# disksight-app

DiskSight with a web interface: Tauri 2 (Rust, this crate) and Svelte 5
(`ui/`). It is being ported page by page from the egui app
(`crates/gui`), which stays the shipping GUI until this one does
everything it does.

Build (needs Node.js; on Linux also WebKitGTK 4.1):

    cd crates/app/ui && npm install && npm run build
    cargo build --release -p disksight-app

Installable bundles (the Tauri CLI is a dev dependency of `ui/`):

    cd crates/app && ui/node_modules/.bin/tauri build --bundles deb,rpm
    # Windows: --bundles nsis,msi; AppImage: --bundles appimage

They land in `target/release/bundle/`. On Linux the package is
`disksight-app` (`tauri.linux.conf.json`), so it can sit next to the
egui app. CI builds them on every push that touches `crates/`
(`.github/workflows/app.yml`) and keeps them as workflow artifacts; the
release workflow still ships only the egui app and the TUI.

While working on the interface, `npm run dev` in `ui/` and
`cargo run -p disksight-app --no-default-features` load the Vite dev
server with live reload instead of the built files.

- Colours: `ui/src/lib/themes.css` is generated from the egui themes by
  `python3 ui/scripts/themes-from-rust.py`; don't edit it by hand.
- Text: `t('English')` / `tf('… {} …', x)` use the same translation files
  as the other apps (`crates/core/src/i18n/`).
