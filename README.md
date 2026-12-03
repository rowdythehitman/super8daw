# SUPER8 — a tiny retro DAW

Make NES and SNES style music with an FL Studio-style workflow and a PICO-8 look.
Output is WAV / MP3 / OGG. It's meant for making music that *sounds* like the
consoles, not for producing hardware ROMs.

```
cargo run --release
```

### Install as a Flatpak
```
./packaging/flatpak/build.sh                               # builds dist/super8-<version>-x86_64.flatpak
flatpak install --user dist/super8-1.0.0-x86_64.flatpak
```
Then launch **SUPER8** from your app menu (or `flatpak run io.github.super8daw.Super8`).
`.s8` projects open in SUPER8 when double-clicked. See `packaging/flatpak/README.md` for details.

## Android
This fork also builds an Android app (landscape, arm64, Android 8+). Every push to
`main` runs the **Android APK** GitHub workflow and publishes `super8-android.apk` on the
[android-latest release](../../releases/tag/android-latest): open that page on your phone,
download the APK and install it.

Made for touch screens:
* **Round menu button** (bottom right): tap it then tap an item, or press it and slide
  round the ring and let go on an item. PLAY/STOP, REC, UNDO/REDO, PAT/SONG, KEYS,
  DRAW/ERASE/SELECT tool, LIBRARY, and big pop-up FILE / EDIT / VIEW / SETUP menus.
* **DRAW / ERASE / SELECT** tools replace right-click and shift. Two fingers scroll and pinch-zoom.
* **Hold a note** in the piano roll for *move mode* (yellow outline): drag anywhere on the
  screen to move it and hear it while your finger stays out of the way; tap to finish.
* **KEYS**: an on-screen multi-touch keyboard (drum pads on drum channels) that plays and records.
* The **EDIT** menu has the piano roll's keyboard-only commands (select all, copy, paste,
  duplicate, transpose, delete).
* Files go through Android's file picker (open/save `.s8`, import WAV/MIDI, export
  WAV/MP3/OGG anywhere), and **FILE > DEMO SONGS** has the example songs built in.
* The visualizer is full screen; the back button closes menus; autosave runs every 15 s,
  and audio pauses when the app goes to the background. **SETUP > SCREEN SIZE** scales the UI.

Build it locally with `./build-android.sh` (needs the NDK, SDK, JDK 17, gradle and
`cargo-ndk`). Try the touch UI on desktop with `SUPER8_MOBILE=1 cargo run`.
USB MIDI keyboards aren't supported on Android yet.

## Sound engine (chip emulation)
* **NES 2A03 APU**: two pulse duties (12.5/25/50/75%), triangle, 15-bit LFSR noise
  (hiss + metallic mode) and 1-bit delta DPCM. They're clocked in real CPU cycles,
  so pitches land on the real period registers. Also emulates the non-linear DAC
  and the console's output filters.
* **SNES S-DSP**: BRR-compressed samples (real encoder and decoder, including the
  4 prediction filters), 14-bit pitch at 32 kHz, 4-point Gaussian interpolation,
  hardware ADSR with the real rate table, and the echo unit with its 8-tap FIR filter.
* Instruments are driven by a 60 Hz "sound driver", like a real game: 4-bit
  volume envelopes, vibrato, pitch sweeps, duty switching, glide and an arpeggiator.

## Workflow
| View | Key | What |
|---|---|---|
| PATTERN | F1 | Piano roll, or the step sequencer for drum channels |
| PLAYLIST | F2 | Arrange pattern clips on lanes |
| SOUND | F3 | Instrument / drum kit editor + presets |
| MIXER | F4 | Volume, pan, echo send, lo-fi crush, NES filter, SNES echo |

The pattern library (bottom left) supports folders: **+ FOLDER**, drag patterns onto
a folder (or right-click → MOVE TO FOLDER), click a folder to collapse it, and use
**FIND** to filter by name. Patterns can also be dragged straight onto the playlist.

**VIS** (F5) opens a pop-out visualizer at NES resolution (256×240), scaled with crisp
whole-pixel steps as you drag the window bigger (or FIT to stretch). Double-click the screen
for fullscreen. Modes: SCOPE, STEREO (L/R + goniometer + correlation), SPECTRUM,
WATERFALL, CHANNELS (per-channel notes, levels, pitch trails, drum pad lights) and
**BIT RUNNER**, a self-playing platformer: kicks jump, melody notes become coins at their
pitch, snares shake the screen, hats twinkle stars, toms/crashes spawn slimes, bass pulses the ground.

### More tools
* **Loop region**: drag across the playlist ruler; LOOP toggles it (exports ignore it).
* **Recording**: REC (Ctrl+R) loops the current pattern with a click and records what you play, quantised. One undo removes a take.
* **Scale + chord brush**: highlight a key in the piano roll, LOCK notes to it, and place whole in-key chords per click.
* **My Sounds**: SAVE AS PRESET in SOUND keeps instruments/kits for every project.
* **MIDI import** (FILE menu or drag a .mid onto the window): tracks become channels, cut into shared 4-bar patterns.
* **WAV import** (SNES source → + IMPORT WAV, or drop a .wav): converted to a real BRR sample at 32/16/8 kHz with loop point and root note, stored inside the project.
* **Autosave** every minute with crash recovery, **recent files**, and a **metronome**.

Settings, presets and the autosave live in `~/.local/share/super8`.

New here? **FILE → START TUTORIAL** gives a guided tour that highlights each part of the app.

Press `?` in the app to see every shortcut. The main ones: Space play/stop, Tab
pattern/song mode, Z–M / Q–P play notes on your computer keyboard, Ctrl+Z/Y
undo/redo, Ctrl+S save (`.s8`, JSON), Ctrl+E export.

## MIDI keyboards
Plug in any USB MIDI keyboard: it's connected automatically (hot-plug, via `midir`:
ALSA / CoreMIDI / WinMM) and the **MIDI** button lights up. Notes play the selected
channel (drum channels: C1 = pad 1) and record with REC; velocity, sustain pedal,
pitch bend (±2 semitones) and mod wheel (vibrato) are supported. The MIDI menu lets
you switch devices off or listen to a single MIDI channel. All live input flows
through `src/input.rs`, so the computer keyboard and MIDI behave identically.

## Building on Linux without ALSA headers
`cpal` needs to link `libasound`. If your distro is missing the dev package
(e.g. Bazzite or Silverblue), `build.rs` and `build-support/pkgconfig/alsa.pc`
link against the runtime `libasound.so.2`, so you don't need anything extra.

## Tests
```
cargo test                      # chip, engine, export tests
cargo test -- --ignored         # UI interaction tests + screenshots to /tmp/s8shots (needs a GPU)
```

The pixel font (`assets/pixel8.ttf`) is generated by `tools/make_font.py` (needs fontTools).
