# Demo projects

Open these with **FILE → OPEN** (or drag them onto the SUPER8 window).
Each one shows off different parts of the app: poke around, solo channels,
and look in the pattern folders.

| File | Style | Things to look at |
|---|---|---|
| `01_overworld.s8` | Pure NES, C major, 150 BPM | The classic **fake echo** trick (the melody copied to a second pulse channel, 3 steps late), an arpeggio built from held chords, triangle bass, drum fills. A loop region is set on the verse: switch **LOOP** on to practise over it. |
| `02_forest_ruins.s8` | Pure SNES, D minor, 84 BPM | Harp arpeggios, strings and choir, a vibrato flute and the **SNES echo** turned up. Try different FIR filters in the mixer. |
| `03_boss_rush.s8` | NES + SNES mixed, E harmonic minor, 168 BPM | **DPCM** drums, triangle bass, SNES brass stabs, a gliding NES lead and laser effects. The LOOP is set on the bridge. |
| `04_lofi_arcade.s8` | Lo-fi, F major 7ths, 80 BPM | **Swing**, crushed and bit-reduced drums, E.piano chords, and **OOH VOX**, a custom sample stored inside the project (see SOUND → MY SAMPLES). |

Every project has its key set in the piano roll's **SCALE** menu. Turn on **LOCK**
and the chord brush to write parts that fit.

## `import_me/`
* `boss_rush.mid`: *Boss Rush* as a General MIDI file. Try **FILE → IMPORT MIDI FILE**
  (or drop it on the window) and compare the NES / SNES / MIXED styles.
* `ooh_vocal.wav`: a little synthesised "ooh". Pick an SNES channel, then
  **SOUND → + IMPORT WAV** (or drop it on the window) and play it on your keyboard.
  Try the 8 kHz setting for extra crunch.

These files are generated from `src/demos.rs` (`cargo test generate_demo_projects -- --ignored`).
