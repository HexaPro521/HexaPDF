# HexaPDF

HexaPDF changes PDF files, for Windows, Android and the browser, written in Rust with egui/eframe.
It is one of the Hexa apps, which look and work alike. `README.md` says what it can do.

## Code
- `pdf.rs`: opens files (`Source`) and builds a new one out of pages (`build`), with lopdf. `draw.rs`: how pages look, with hayro.
  `forms.rs`: fields of forms, what was filled in and how that looks.
- `mark.rs`: what is put on pages, and the turning of places. Places are in points from the top left of the page as the
  file shows it.
- `app.rs`: the open document and all commands. `ui.rs`: the window. `desktop.rs` starts it on a computer, `web.rs` with
  `web/bridge.js` in the browser.

## Checks
- Run `cargo test` before every commit and, after touching `#[cfg]` lines or web code, build the website.
- `tests/pdf.rs` looks at saved files with another reader, `tests/ui.rs` uses the real window off-screen.
- After changing `pdf.rs`, also run `tests/real.rs` with a list of real files; its first lines say how.
- Website: `web/build.sh` writes `dist/web`.

## Rules
- Blacking out must remove what is below, never only cover it. The page is made into a picture; keep it that way.
- Pages that were deleted must not be left in the saved file.
- The opened file is never replaced without asking.
- What is on the screen must look the same in the file: text on pages always uses the font in `mark.rs`.
- Nothing is sent anywhere.
- It has no file type of its own.
- The look comes from `vendor/hexa-ui`, a copy of the shared `Software\Shared\hexa-ui`. Never edit the copy: change the
  shared one and run `Software\Shared\sync.ps1`. Without that folder, leave the shared look as it is and say so.
- For colours use `hexa_ui::Palette`. Dark is the default and greys stay neutral.
- It must work on phones: below 620 points (`hexa_ui::narrow`) nothing may stick out, everything works by touch, and the
  `phone` test stays green.
- The Android app is its website in a small shell (`Software\Shared\android`); `release.ps1 -For android` makes it.
- Releases and the website are made only with `Software\release.ps1`. Raise the version in `Cargo.toml` first.
- Commit every finished change once its tests pass. Push and publish only when asked.
- The `target` folder holds only build output.
- The code is public, under 0BSD (`LICENSE`): commit no private data, addresses or keys. After changing a library or font, run
  `python -X utf8 Shared/licence/make.py <App>` in the `Software` folder, which renews `THIRD-PARTY.txt`.
- On the web, eframe draws with `glow` (see `Cargo.toml`), not wgpu, whose WebGL drawing stays empty in Safari on the iPhone simulator.
