# flacutl

![Language](https://img.shields.io/badge/language-Rust-orange.svg)
![Platform](https://img.shields.io/badge/platform-Linux-green.svg)
![License](https://img.shields.io/badge/license-MIT-blue.svg)

> A small command-line tool to check, rename and resample a FLAC library before copying it to a DAP or phone.

This is a personal-use project, published as an archive. Use it at your own risk and keep a backup of your music.

## ✨ Features
- **check:** decode test, format details, signs of padding, upsampling or lossy sources, and spectrogram images.
- **rename:** `NN - Title.flac`, or `D-NN - Title.flac` for multi-disc albums. Preview by default.
- **resample:** convert to 44.1 kHz / 16-bit and/or strip extra tags into a new folder. The source is never changed.
- Parallel processing for `check` and `resample`. No Rust crates needed.

## 📦 Requirements
`ffmpeg` (with `ffprobe`), `sox`, `flac` (with `metaflac`) and the Rust toolchain.

```sh
# Arch
sudo pacman -S ffmpeg sox flac rust
# Debian / Ubuntu
sudo apt install ffmpeg sox flac cargo
```

## 🛠️ Install
```sh
git clone https://github.com/Neilorlean/flacutl.git
cd flacutl
cargo install --path .
```
The binary goes to `~/.cargo/bin`, so make sure that folder is in your `PATH`.

## 🚀 Usage
The expected layout is `Library/Artist/Album/track.flac`.

```sh
flacutl --help

flacutl check ~/Music/Library            # report only
flacutl check -f ~/Music/Library         # + images of flagged files
flacutl check -s ~/Music/Library         # + images of every file

flacutl rename ~/Music/Library           # preview
flacutl rename -a ~/Music/Library        # apply (renames in place)

flacutl resample -c  SOURCE DEST         # convert
flacutl resample -s  SOURCE DEST         # strip tags
flacutl resample -cs SOURCE DEST         # both
```

| Option | Meaning |
|---|---|
| `-o DIR` | spectrogram folder (default `~/Pictures/Spek`) |
| `-l FILE` | log file (default `~/flac_audit.log`) |
| `-j N` | files processed at once (default: CPU cores) |

Tags kept by `-s`: title, artist, album, album artist, track and disc numbers and totals, date, genre, composer, sort names, ReplayGain and embedded cover art.

## ⚠️ Limitations
- `SUSPECT` is a hint, not proof. Quiet or old recordings and demos can be flagged, and a high-bitrate lossy source can pass.
- Existing files in `DEST` are skipped.
- `rename` needs `TRACKNUMBER` and `TITLE` tags.

## 📁 Repository Structure
```text
├── src/main.rs    # the whole program
├── Cargo.toml
├── LICENSE        # MIT License
└── README.md
```

## 📄 License
MIT
