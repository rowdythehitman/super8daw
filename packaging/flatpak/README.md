# Flatpak packaging

## One-time setup
```sh
flatpak install flathub org.flatpak.Builder \
    org.freedesktop.Sdk//26.08 org.freedesktop.Sdk.Extension.rust-stable//26.08
```

## Build, install, run
```sh
./packaging/flatpak/build.sh                              # -> dist/super8-<version>-<arch>.flatpak
flatpak install --user dist/super8-1.0.0-x86_64.flatpak
flatpak run io.github.super8daw.Super8                    # or launch "SUPER8" from your app menu
```
To update later, bump `version` in `Cargo.toml` (and add a `<release>` to the metainfo),
rebuild, and install the new bundle the same way.

To uninstall: `flatpak uninstall --user io.github.super8daw.Super8`.
Your settings, presets and autosave live in `~/.var/app/io.github.super8daw.Super8/data/super8`.

## Troubleshooting
`flatpak run io.github.super8daw.Super8 --check` prints the audio and MIDI status without
opening a window.

## Permissions
| Permission | Why |
|---|---|
| wayland / fallback-x11 / ipc | the window |
| pulseaudio | audio output (the runtime routes ALSA to PipeWire) |
| device=all | GPU acceleration, and MIDI keyboards: the ALSA sequencer `/dev/snd/seq` has no finer-grained permission |
| filesystem=home | opening and saving projects, importing WAV/MIDI, recent files |

## Files
* `io.github.super8daw.Super8.yml`: the manifest
* `.desktop`, `.metainfo.xml`: app menu entry and store listing
* `.mime.xml`: registers `*.s8` project files, so double-clicking one opens SUPER8
* icons come from `assets/icon_*.png` (made by `tools/make_icon.py`)

## Publishing on Flathub (later)
Flathub builds without network access, so the `--share=network` build arg has to go and
the crates must be listed as sources:
1. Generate `cargo-sources.json` with `flatpak-cargo-generator.py Cargo.lock -o cargo-sources.json`
   (from https://github.com/flatpak/flatpak-builder-tools).
2. Add `cargo-sources.json` to the module's `sources`, set `CARGO_HOME: /run/build/super8daw/cargo`
   and build with `cargo --offline build --release`.
3. Use a `git` source pointing at a tagged release instead of `type: dir`.
4. Pick a licence and set `project_license` in the metainfo (it is `LicenseRef-proprietary`
   for now), add screenshots, and change the app ID to a domain or code-hosting
   account you control (e.g. `io.github.<username>.Super8`).
