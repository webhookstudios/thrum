# Thrum

**Record, clean up, and edit sound in one calm multi-track studio.**

Part of the Sedge family of apps by webhookstudios, built in Rust for Windows, Mac, and Linux. Everything runs locally on your computer.

## What Thrum does

- **Multi-track recording & editing**: Record from your microphone (with optional overdub playback of existing tracks), drop WAV, MP3, FLAC, OGG, M4A, or AAC files onto tracks, split, trim, cut, copy, paste, ripple-delete, fade in/out, and place named markers.
- **Waveform & spectrogram views**: Crisp multi-resolution waveforms alongside a toggleable frequency spectrogram view and live 64-band spectrum analyzer.
- **Live voice & sound cleanup**: Capture a noise profile from a quiet pause to remove room hiss, filter low rumble and 50/60 Hz power-line hum, level speech with presets, and shape tone with a 3-band EQ, stereo echo, and room reverb.
- **Quick clip edits & generators**: Normalize to peak dBFS or loudness, amplify, silence, apply a noise gate, reverse, adjust speed, remove DC offset, and generate tones, pink noise, silence, or click tracks.
- **Project & export**: Save self-contained `.thrum` project archives and export to WAV (16-bit, 24-bit, 32-bit float), FLAC, OGG Vorbis, or MP3 (with optional FFmpeg).

## Building

```sh
cargo test --workspace
cargo build --release -p thrum
./target/release/thrum --self-check
```

### Linux `.deb` package

```sh
./build-deb.sh
```

### macOS universal `.dmg`

```sh
./packaging/macos/build.sh
```

### Windows installer

Built via `.github/workflows/installers.yml` using `packaging/windows/thrum.iss`.
