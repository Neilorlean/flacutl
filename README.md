# flacutl

![Language](https://img.shields.io/badge/language-Rust-orange.svg)
![Platform](https://img.shields.io/badge/platform-Linux-green.svg)
![License](https://img.shields.io/badge/license-MIT-blue.svg)

A command-line tool to check, rename and resample a FLAC library before copying it to a DAP or phone.

> Personal-use project, published as an archive. Keep a backup of your music.

## Features

| Command | What it does |
|---|---|
| `check` | Tests decoding, reports format details, flags possible padding, upsampling or lossy sources, and saves spectrograms |
| `rename` | Renames to `NN - Title.flac`, or `D-NN - Title.flac` for multi-disc albums, with a preview by default |
| `genre` | Sets one genre per artist or album on every track, from a plain rules file, with a preview by default |
| `resample` | Converts to 44.1 kHz / 16-bit and/or strips extra tags into a new folder, leaving the source unchanged |

`check` and `resample` process files in parallel. No external Rust crates are needed.

## Requirements

`ffmpeg` (with `ffprobe`), `sox`, `flac` (with `metaflac`) and the Rust toolchain.

```sh
# Arch
sudo pacman -S ffmpeg sox flac rust

# Debian / Ubuntu
sudo apt install ffmpeg sox flac cargo
```

## Installation

```sh
git clone https://github.com/Neilorlean/flacutl.git
cd flacutl
cargo install --path .
```

The binary is installed to `~/.cargo/bin`, which must be in your `PATH`.

## Usage

The expected layout is `Library/Artist/Album/track.flac`.

```sh
# Check: report only, images of flagged files, or images of every file
flacutl check ~/Music/Library
flacutl check -f ~/Music/Library
flacutl check -s ~/Music/Library

# Rename: preview, then apply (renames in place)
flacutl rename ~/Music/Library
flacutl rename -a ~/Music/Library

# Genre: preview, then apply (edits tags in place)
flacutl genre ~/Music/Library genres.txt
flacutl genre -a ~/Music/Library genres.txt

# Resample: convert, strip tags, or both
flacutl resample -c  SOURCE DEST
flacutl resample -s  SOURCE DEST
flacutl resample -cs SOURCE DEST
```

### Options

| Option | Command | Meaning |
|---|---|---|
| `-s`, `--spek` | `check` | Save a spectrogram for every file |
| `-f`, `--flagged` | `check` | Save spectrograms for flagged files only |
| `-o DIR`, `--output DIR` | `check` | Spectrogram folder (default `~/Pictures/Spek`) |
| `-l FILE`, `--log FILE` | `check` | Log file (default `~/flac_audit.log`) |
| `-a`, `--apply` | `rename`, `genre` | Write the changes (without it, preview only) |
| `-c`, `--convert` | `resample` | Convert to 44.1 kHz / 16-bit |
| `-s`, `--strip` | `resample` | Strip extra tags |
| `-j N`, `--jobs N` | `check`, `resample` | Files processed at once (default: CPU cores) |
| `-h`, `--help` | all | Show help |
| `-V`, `--version` | none (`flacutl -V`) | Show version |

### Genre rules file

One rule per line, using the folder names. An `Artist/Album` rule overrides an `Artist` rule.

```text
# Artist = Genre
Oasis = Rock
Casiopea = Jazz Fusion
Samara Joy/Portrait = Jazz
```

### Tags kept by `-s`

Title, artist, album, album artist, track and disc numbers and totals, date, genre, composer, sort names, ReplayGain and embedded cover art.

## Limitations

- `SUSPECT` is a hint, not proof. Quiet or old recordings and demos can be flagged, and a high-bitrate lossy source can pass.
- `resample` skips files that already exist in `DEST`.
- `rename` requires `TRACKNUMBER` and `TITLE` tags.
