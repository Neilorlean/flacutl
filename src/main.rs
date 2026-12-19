// flacutl: check, rename and resample a FLAC library. Std only, no crates.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::env;
use std::fs;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{exit, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Mutex;
use std::thread;
use std::time::Instant;

const VERSION: &str = "1.1";

const HELP: &str = "Usage: flacutl <FUNCTION> [OPTIONS] <PATHS>

Functions:
  check     [-s|-f] [-o DIR] [-l FILE] [-j N] LIBRARY
              -s  spectrogram for every file
              -f  spectrogram for flagged files only
              -o  image folder (default ~/Pictures/Spek)
              -l  log file     (default ~/flac_audit.log)
  rename    [-a] FOLDER
              rename to 'NN - Title.flac', or 'D-NN - Title.flac' when
              the album has more than one disc (preview unless -a)
  resample  [-c] [-s] [-j N] SOURCE DEST
              -c  convert to 44.1 kHz / 16-bit
              -s  strip extra tags (use -cs for both)

  genre     [-a] LIBRARY MAPFILE
              set GENRE on every track from a rules file (preview unless -a)
              rules: one per line, 'Artist = Genre' or 'Artist/Album = Genre'

  -j N      files processed at once (default: CPU cores)
  -h, --help / -V, --version

Examples:
  flacutl check -f ~/Music/Unsorted
  flacutl rename ~/Music/Unsorted
  flacutl rename -a ~/Music/Unsorted
  flacutl resample -cs ~/Music/Library_Original ~/Music/Library_Converted";

const KEEP: &[&str] = &[
    "TITLE", "ARTIST", "ALBUM", "ALBUMARTIST", "TRACKNUMBER", "DISCNUMBER", "TRACKTOTAL",
    "TOTALTRACKS", "DISCTOTAL", "TOTALDISCS", "DATE", "GENRE", "COMPOSER", "ARTISTSORT",
    "ALBUMARTISTSORT", "ALBUMSORT", "REPLAYGAIN_TRACK_GAIN", "REPLAYGAIN_TRACK_PEAK",
    "REPLAYGAIN_ALBUM_GAIN", "REPLAYGAIN_ALBUM_PEAK", "REPLAYGAIN_REFERENCE_LOUDNESS",
];

fn die(msg: &str) -> ! {
    eprintln!("Error: {msg}\nRun 'flacutl --help'.");
    exit(2)
}

struct Opts {
    flags: HashSet<char>,
    out: Option<String>,
    log: Option<String>,
    jobs: usize,
    paths: Vec<String>,
}

fn parse(args: &[String], allowed: &str) -> Opts {
    let jobs = thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let mut o = Opts { flags: HashSet::new(), out: None, log: None, jobs, paths: vec![] };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "-h" || a == "--help" {
            println!("{HELP}");
            exit(0);
        }
        let short = match a.as_str() {
            "--apply" => "-a", "--convert" => "-c", "--strip" => "-s", "--spek" => "-s",
            "--flagged" => "-f", "--output" => "-o", "--log" => "-l", "--jobs" => "-j",
            x => x,
        };
        if short.len() > 1 && short.starts_with('-') {
            for c in short.chars().skip(1) {
                if !allowed.contains(c) {
                    die(&format!("unknown option -{c}"));
                }
                if "olj".contains(c) {
                    let v = it.next().unwrap_or_else(|| die(&format!("-{c} needs a value")));
                    match c {
                        'o' => o.out = Some(v.clone()),
                        'l' => o.log = Some(v.clone()),
                        _ => o.jobs = v.parse().ok().filter(|n| *n > 0).unwrap_or_else(|| die("-j needs a number above 0")),
                    }
                } else {
                    o.flags.insert(c);
                }
            }
        } else {
            o.paths.push(a.clone());
        }
    }
    o
}

// Absolute path with symlinks resolved, even if the last parts do not exist yet.
fn resolve(p: &str) -> PathBuf {
    let abs = env::current_dir().unwrap_or_default().join(p);
    for a in abs.ancestors() {
        if let Ok(real) = fs::canonicalize(a) {
            return real.join(abs.strip_prefix(a).unwrap()).components().collect();
        }
    }
    abs
}

fn folder(p: &str) -> PathBuf {
    if !Path::new(p).is_dir() {
        die(&format!("folder not found: {p}"));
    }
    resolve(p)
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        eprintln!("Warning: cannot read {}", dir.display());
        return;
    };
    for e in rd.flatten() {
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(&e.path(), out),
            Ok(t) if t.is_file() => out.push(e.path()),
            _ => {}
        }
    }
}

fn files(root: &Path, flac_only: bool) -> Vec<PathBuf> {
    let mut v = vec![];
    walk(root, &mut v);
    if flac_only {
        v.retain(|p| is_flac(p));
    }
    v.sort();
    v
}

fn is_flac(p: &Path) -> bool {
    p.extension().map_or(false, |e| e.eq_ignore_ascii_case("flac"))
}

fn need(tools: &[&str]) {
    for t in tools {
        let arg = if *t == "ffmpeg" || *t == "ffprobe" { "-version" } else { "--version" };
        if Command::new(t).arg(arg).output().is_err() {
            die(&format!("{t} not found (install ffmpeg, sox, flac)"));
        }
    }
}

// Runs a command, returns (success, stdout, stderr).
fn run(c: &mut Command) -> (bool, String, String) {
    match c.stdin(Stdio::null()).output() {
        Ok(o) => (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ),
        Err(e) => (false, String::new(), e.to_string()),
    }
}

fn line(label: &str, text: impl std::fmt::Display) -> String {
    format!("  {label:<12}{text}\n")
}

fn show(text: &str) {
    if !std::io::stdout().is_terminal() {
        print!("{text}");
        return;
    }
    for l in text.lines() {
        let label = l.split_whitespace().next().unwrap_or("");
        let color = match label {
            "FAIL" => "31",
            "SUSPECT" | "SKIP" | "WARN" | "note" => "33",
            "OK" | "done" | "RENAME" => "32",
            _ => "0",
        };
        println!("\x1b[{color}m{l}\x1b[0m");
    }
}

// Process files on several threads; each file's report is printed as one block.
fn parallel<F>(list: &[PathBuf], root: &Path, jobs: usize, log: Option<Mutex<fs::File>>, work: F)
where
    F: Fn(&Path, &Path) -> String + Sync,
{
    let next = AtomicUsize::new(0);
    let done = Mutex::new(0usize);
    let start = Instant::now();
    let total = list.len();
    thread::scope(|s| {
        for _ in 0..jobs.min(total) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, SeqCst);
                let Some(f) = list.get(i) else { break };
                let rel = f.strip_prefix(root).unwrap_or(f);
                let body = work(f, rel);
                let mut n = done.lock().unwrap();
                *n += 1;
                let secs = start.elapsed().as_secs_f64();
                let left = secs / *n as f64 * (total - *n) as f64;
                let head = format!("\n[{}/{total} {}%] {}", *n, *n * 100 / total, rel.display());
                show(&format!("{head}   ({secs:.0}s, ~{left:.0}s left)\n{body}"));
                if let Some(l) = &log {
                    let _ = writeln!(l.lock().unwrap(), "{head}\n{}", body.trim_end());
                }
            });
        }
    });
}

fn tags(file: &Path) -> Vec<(String, String)> {
    let (_, out, _) = run(Command::new("metaflac").args(["--no-utf8-convert", "--export-tags-to=-"]).arg(file));
    out.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_uppercase(), v.to_string()))
        .collect()
}

// ---------- check ----------
fn level(file: &Path, freq: u32, dur: f64) -> Option<f64> {
    let mut c = Command::new("sox");
    c.arg(file).args(["-n", "sinc", &freq.to_string()]);
    if dur >= 2.0 {
        c.args(["trim", "0.5", "-0.5"]); // hard edges look like treble
    }
    let (_, _, err) = run(c.arg("stats"));
    stat(&err, "RMS Pk dB")?.parse().ok()
}

fn stat<'a>(stats: &'a str, label: &str) -> Option<&'a str> {
    stats.lines().find_map(|l| l.strip_prefix(label))?.split_whitespace().next()
}

// returns (report, warnings, failures)
fn check_file(file: &Path) -> (String, Vec<String>, Vec<String>) {
    let (mut r, mut warn, mut fail) = (String::new(), vec![], vec![]);
    let (_, probe, _) = run(Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries",
            "stream=codec_name,sample_rate,channels,bits_per_raw_sample:format=format_name,duration,bit_rate",
            "-of", "default=nw=1"])
        .arg(file));
    let get = |k: &str| {
        probe.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("?").to_string()
    };
    let (codec, sr) = (get("codec_name"), get("sample_rate").parse::<u32>().unwrap_or(0));
    if codec == "?" || sr == 0 {
        fail.push("no readable audio stream".to_string());
        return (r, warn, fail);
    }
    let (bits, ch) = (get("bits_per_raw_sample"), get("channels"));
    let dur: f64 = get("duration").parse().unwrap_or(0.0);
    let kbps = get("bit_rate").parse::<u64>().unwrap_or(0) / 1000;
    let mb = fs::metadata(file).map(|m| m.len()).unwrap_or(0) as f64 / 1_048_576.0;

    r += &line("container", format!("{}, codec {codec}", get("format_name")));
    r += &line("declared", format!("{sr} Hz, {bits} bit, {ch} ch"));
    r += &line("size", format!("{mb:.1}M, {kbps} kbps, {}m {}s", dur as u64 / 60, dur as u64 % 60));

    let mut magic = [0u8; 4];
    let _ = fs::File::open(file).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut magic));
    if &magic != b"fLaC" {
        warn.push("no FLAC header at start (ID3 tag or wrong container)".into());
    }
    if codec != "flac" {
        fail.push(format!("extension is .flac but audio is {codec}"));
    } else {
        let (ok, _, err) = run(Command::new("flac").args(["-t", "-s"]).arg(file));
        if ok {
            r += &line("integrity", "decodes correctly");
        } else {
            let why = err.lines().find(|l| l.contains("error")).unwrap_or("").trim();
            fail.push(format!("decode test failed: {why}"));
        }
        let (_, md5, _) = run(Command::new("metaflac").arg("--show-md5sum").arg(file));
        if !md5.trim().is_empty() && md5.trim().chars().all(|c| c == '0') {
            r += &line("note", "no MD5 checksum stored");
        }
    }

    let (_, _, s) = run(Command::new("sox").arg(file).args(["-n", "stats"]));
    let Some(peak) = stat(&s, "Pk lev dB") else {
        fail.push("SoX could not analyse the audio".into());
        return (r, warn, fail);
    };
    let flat = stat(&s, "Flat factor").unwrap_or("?");
    let depth = stat(&s, "Bit-depth").unwrap_or("?");
    r += &line("levels", format!("peak {peak} dB, RMS {} dB, quietest {} dB, flat factor {flat}",
        stat(&s, "RMS lev dB").unwrap_or("?"), stat(&s, "RMS Tr dB").unwrap_or("?")));
    r += &line("bit use", format!("{depth} (used / needed)"));
    let needed = depth.split('/').nth(1).and_then(|n| n.parse::<u32>().ok());
    if bits == "24" && needed.map_or(false, |n| n <= 16) {
        warn.push(format!("declared 24 bit but only {} bit used (padded)", needed.unwrap()));
    }
    if (peak == "0.00" || peak == "-0.00") && flat != "0.00" {
        r += &line("note", "possible clipping (loud master)");
    }

    if sr >= 44100 {
        if let (Some(a), Some(b)) = (level(file, 17500, dur), level(file, 19500, dur)) {
            r += &line("high freq", format!("above 17.5k: {a:.2} dB, above 19.5k: {b:.2} dB"));
            if a < -80.0 {
                warn.push("almost nothing above 17.5 kHz (possible lossy source)".into());
            } else if b < -80.0 {
                warn.push("almost nothing above 19.5 kHz (possible lossy source)".into());
            }
        }
    }
    if sr > 48000 {
        if let Some(u) = level(file, 24000, dur) {
            r += &line("ultrasonic", format!("above 24k: {u:.2} dB"));
            if u < -85.0 {
                warn.push(format!("{sr} Hz file has almost nothing above 24 kHz (possible upsample)"));
            }
        }
    }
    if ch == "2" {
        let (_, _, d) = run(Command::new("sox").arg(file).args(["-n", "remix", "1,2i", "stats"]));
        if stat(&d, "Pk lev dB") == Some("-inf") {
            r += &line("note", "both channels identical (mono stored as stereo)");
        }
    }
    (r, warn, fail)
}

fn check(o: Opts) {
    if o.paths.len() != 1 {
        die("check needs one LIBRARY folder");
    }
    need(&["ffmpeg", "ffprobe", "sox", "flac", "metaflac"]);
    let lib = folder(&o.paths[0]);
    let home = env::var("HOME").unwrap_or_default();
    let pics = resolve(&o.out.unwrap_or(format!("{home}/Pictures/Spek")));
    let logpath = resolve(&o.log.unwrap_or(format!("{home}/flac_audit.log")));
    if pics.starts_with(&lib) || logpath.starts_with(&lib) {
        die("images and log must be outside LIBRARY");
    }
    let (all, flagged) = (o.flags.contains(&'s'), o.flags.contains(&'f'));
    let list = files(&lib, true);
    let mut log = fs::File::create(&logpath).unwrap_or_else(|e| die(&format!("cannot write log: {e}")));
    let header = format!("flacutl {VERSION} check\nLibrary: {}\nFiles:   {}\nJobs:    {}", lib.display(), list.len(), o.jobs);
    println!("{header}");
    let _ = writeln!(log, "{header}");
    let log2 = log.try_clone().unwrap_or_else(|e| die(&e.to_string()));

    let suspects = Mutex::new(Vec::<String>::new());
    let fails = Mutex::new(Vec::<String>::new());
    let start = Instant::now();
    parallel(&list, &lib, o.jobs, Some(Mutex::new(log2)), |file, rel| {
        let (mut r, warn, fail) = check_file(file);
        for w in &warn {
            r += &line("SUSPECT", w);
        }
        for f in &fail {
            r += &line("FAIL", f);
        }
        if !fail.is_empty() {
            fails.lock().unwrap().push(format!("{}: {}", rel.display(), [fail, warn].concat().join("; ")));
        } else if !warn.is_empty() {
            suspects.lock().unwrap().push(format!("{}: {}", rel.display(), warn.join("; ")));
        } else {
            r += &line("OK", "no problem detected");
            if !all {
                return r;
            }
        }
        if all || flagged {
            let png = pics.join(rel).with_extension("png");
            let _ = fs::create_dir_all(png.parent().unwrap());
            let (ok, _, _) = run(Command::new("ffmpeg").args(["-nostdin", "-v", "error", "-y", "-i"]).arg(file)
                .args(["-filter_complex", "[0:a:0]showspectrumpic=s=1600x900:legend=1[v]", "-map", "[v]", "-frames:v", "1", "-update", "1"])
                .arg(&png));
            r += &if ok { line("image", png.display()) } else { line("image", "could not create spectrogram") };
        }
        r
    });

    let (mut s, mut f) = (suspects.into_inner().unwrap(), fails.into_inner().unwrap());
    s.sort();
    f.sort();
    let mut sum = format!("\n========== SUMMARY ==========\nChecked: {}\nOK:      {}\nSUSPECT: {}\nFAIL:    {}\nTime:    {}s\n",
        list.len(), list.len() - s.len() - f.len(), s.len(), f.len(), start.elapsed().as_secs());
    for (name, items) in [("SUSPECT", &s), ("FAIL", &f)] {
        if !items.is_empty() {
            sum += &format!("\n{name}:\n");
            for i in items {
                sum += &format!("  - {i}\n");
            }
        }
    }
    sum += &format!("\nLog saved to: {}", logpath.display());
    println!("{sum}");
    let _ = writeln!(log, "{sum}");
    exit(if f.is_empty() { 0 } else { 1 });
}

// ---------- rename ----------
type Tags = Vec<(String, String)>;

fn value<'a>(t: &'a Tags, k: &str) -> &'a str {
    t.iter().find(|x| x.0 == k).map(|x| x.1.trim()).unwrap_or("")
}

fn number(s: &str) -> Option<u32> {
    s.trim().chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse().ok()
}

// Same folder and ALBUM tag. "CD1" / "Disc 2" subfolders count as their parent.
fn album_key(file: &Path, t: &Tags) -> (PathBuf, String) {
    let mut dir = file.parent().unwrap_or(file);
    let name = dir.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let is_disc = ["cd", "disc", "disk"].iter().any(|p| {
        name.strip_prefix(p).map_or(false, |r| number(r.trim_start_matches([' ', '_', '-', '.'])).is_some())
    });
    if is_disc {
        dir = dir.parent().unwrap_or(dir);
    }
    (dir.to_path_buf(), value(t, "ALBUM").to_lowercase())
}

// True if this track's tags show the album has more than one disc.
fn multi_disc(t: &Tags) -> bool {
    let disc = value(t, "DISCNUMBER");
    number(disc).map_or(false, |d| d > 1)
        || disc.split_once('/').and_then(|x| number(x.1)).map_or(false, |n| n > 1)
        || ["DISCTOTAL", "TOTALDISCS"].iter().any(|k| number(value(t, k)).map_or(false, |n| n > 1))
}
fn rename(o: Opts) {
    if o.paths.len() != 1 {
        die("rename needs one FOLDER");
    }
    need(&["metaflac"]);
    let root = folder(&o.paths[0]);
    let apply = o.flags.contains(&'a');
    let list = files(&root, true);
    let mut planned = HashSet::new();
    let (mut done, mut same, mut failed) = (0, 0, 0);
    let mut skipped = vec![];
    println!("Reading tags from {} files...", list.len());
    let all: Vec<Tags> = list.iter().map(|f| tags(f)).collect();
    let multi: HashSet<_> = list.iter().zip(&all).filter(|(_, t)| multi_disc(t)).map(|(f, t)| album_key(f, t)).collect();
    for (i, file) in list.iter().enumerate() {
        let rel = file.strip_prefix(&root).unwrap_or(file).display().to_string();
        println!("[{}/{}] {rel}", i + 1, list.len());
        let t = &all[i];
        let get = |k: &str| value(t, k);
        let digits: String = get("TRACKNUMBER").chars().take_while(|c| c.is_ascii_digit()).collect();
        let title: String = get("TITLE").chars().filter(|c| !"/\\:*?\"<>|".contains(*c) && !c.is_control()).collect();
        let title = title.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
        let (Ok(num), false) = (digits.parse::<u32>(), title.is_empty()) else {
            show(&line("SKIP", "missing track number or title"));
            skipped.push(format!("{rel}: missing track number or title"));
            continue;
        };
        let name = if multi.contains(&album_key(file, t)) {
            format!("{}-{num:02} - {title}.flac", number(get("DISCNUMBER")).unwrap_or(1).max(1))
        } else {
            format!("{num:02} - {title}.flac")
        };
        let new = file.with_file_name(&name);
        if new == *file {
            same += 1;
            show(&line("OK", "name already correct"));
        } else if new.exists() || planned.contains(&new) {
            show(&line("SKIP", format!("{name} already exists")));
            skipped.push(format!("{rel}: {name} already exists"));
        } else {
            show(&line("RENAME", format!("-> {name}")));
            match if apply { fs::rename(file, &new) } else { Ok(()) } {
                Ok(()) => {
                    done += 1;
                    planned.insert(new);
                }
                Err(e) => {
                    failed += 1;
                    show(&line("FAIL", e));
                }
            }
        }
    }
    println!("\n========== SUMMARY ==========\nTotal:           {}", list.len());
    println!("{}{done}", if apply { "Renamed:         " } else { "Would rename:    " });
    println!("Already correct: {same}\nSkipped:         {}\nFailed:          {failed}", skipped.len());
    for s in &skipped {
        println!("  - {s}");
    }
    if !apply {
        println!("\nPREVIEW only. Run again with -a to apply.");
    }
    exit(if failed == 0 { 0 } else { 1 });
}

// ---------- genre ----------
fn genre(o: Opts) {
    if o.paths.len() != 2 {
        die("genre needs LIBRARY and MAPFILE");
    }
    need(&["metaflac"]);
    let root = folder(&o.paths[0]);
    let text = fs::read_to_string(&o.paths[1]).unwrap_or_else(|e| die(&format!("cannot read {}: {e}", o.paths[1])));
    let mut rules: HashMap<String, String> = HashMap::new();
    for (n, l) in text.lines().enumerate() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        match l.rsplit_once('=') {
            Some((k, v)) if !k.trim().is_empty() && !v.trim().is_empty() => {
                rules.insert(k.trim().to_string(), v.trim().to_string());
            }
            _ => die(&format!("rules line {}: expected 'Artist = Genre'", n + 1)),
        }
    }
    let apply = o.flags.contains(&'a');
    let list = files(&root, true);
    println!("Reading {} files...", list.len());
    // album -> (genre, files, files to change, old genres)
    let mut albums: BTreeMap<String, (Option<String>, usize, usize, Vec<String>)> = BTreeMap::new();
    let (mut used, mut failed) = (HashSet::new(), 0);
    for file in &list {
        let rel = file.strip_prefix(&root).unwrap_or(file);
        let parts: Vec<String> = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
        let artist = parts[0].clone();
        let key = if parts.len() >= 3 { format!("{artist}/{}", parts[1]) } else { artist.clone() };
        let rule = [&key, &artist].into_iter().find(|k| rules.contains_key(*k)).cloned();
        let e = albums.entry(key).or_default();
        e.1 += 1;
        let Some(rk) = rule else { continue };
        let want = rules[&rk].clone();
        used.insert(rk);
        e.0 = Some(want.clone());
        let old: Vec<String> = tags(file).into_iter().filter(|t| t.0 == "GENRE").map(|t| t.1).collect();
        if old.len() == 1 && old[0] == want {
            continue;
        }
        e.2 += 1;
        for g in if old.is_empty() { vec!["(none)".to_string()] } else { old } {
            if !e.3.contains(&g) {
                e.3.push(g);
            }
        }
        if apply {
            let ok = run(Command::new("metaflac").args(["--no-utf8-convert", "--remove-tag=GENRE"])
                .arg(format!("--set-tag=GENRE={want}")).arg(file)).0;
            if !ok {
                failed += 1;
                show(&line("FAIL", file.display()));
            }
        }
    }
    let mut norule = 0;
    for (key, (g, total, change, old)) in &albums {
        match g {
            Some(g) if *change == 0 => println!("OK       {key}  [{g}] ({total} files, already set)"),
            Some(g) => println!("{}  {key}  [{g}] ({change}/{total} files, was: {})",
                if apply { "SET     " } else { "WOULD   " }, old.join(", ")),
            None => {
                norule += 1;
                show(&line("SKIP", format!("{key}: no rule")));
            }
        }
    }
    let mut unused: Vec<_> = rules.keys().filter(|k| !used.contains(*k)).collect();
    unused.sort();
    for k in unused {
        show(&line("WARN", format!("rule '{k}' matched no folder")));
    }
    println!("\n========== SUMMARY ==========\nAlbums:  {}\nNo rule: {norule}\nFailed:  {failed}", albums.len());
    if !apply {
        println!("\nPREVIEW only. Run again with -a to apply.");
    }
    exit(if failed == 0 { 0 } else { 1 });
}

// ---------- resample ----------
fn strip_tags(from: &Path, to: &Path) -> Result<String, String> {
    let all = tags(from);
    let has = |k: &str| all.iter().any(|t| t.0 == k);
    let mut c = Command::new("metaflac");
    c.args(["--no-utf8-convert", "--remove-all-tags"]);
    let (mut kept, mut removed) = (HashSet::new(), vec![]);
    for (name, value) in &all {
        let new = match name.as_str() {
            "ALBUM ARTIST" | "ALBUM_ARTIST" if !has("ALBUMARTIST") => "ALBUMARTIST",
            "YEAR" if !has("DATE") => "DATE",
            "TRACK" if !has("TRACKNUMBER") => "TRACKNUMBER",
            n => n,
        };
        if KEEP.contains(&new) {
            c.arg(format!("--set-tag={new}={value}"));
            kept.insert(new.to_string());
        } else {
            removed.push(name.clone());
        }
    }
    let (ok, _, err) = run(c.arg(to));
    if !ok {
        return Err(err);
    }
    let mut names: Vec<_> = kept.iter().cloned().collect();
    names.sort();
    let mut r = line("keep", names.join(", "));
    r += &line("remove", if removed.is_empty() { "(nothing)".to_string() } else { removed.join(", ") });
    for n in ["TITLE", "ARTIST", "ALBUM", "ALBUMARTIST", "TRACKNUMBER"] {
        if !kept.contains(n) {
            r += &line("WARN", format!("missing {n}"));
        }
    }
    let (_, pic, _) = run(Command::new("metaflac").args(["--list", "--block-type=PICTURE"]).arg(to));
    r += &line("art", if pic.trim().is_empty() { "no embedded cover" } else { "embedded cover kept" });
    Ok(r)
}

fn process(file: &Path, out: &Path, convert: bool, strip: bool, filter: &str) -> Result<String, String> {
    let mut r = String::new();
    let mut tmp = out.as_os_str().to_owned();
    tmp.push(".part");
    let tmp = PathBuf::from(tmp);
    fs::create_dir_all(out.parent().unwrap()).map_err(|e| e.to_string())?;
    let result = (|| {
        let mut converted = false;
        if is_flac(file) {
            if !run(Command::new("flac").args(["-t", "-s"]).arg(file)).0 {
                r += &line("WARN", "source fails the decode test, output may be incomplete");
            }
            let (ok, info, err) = run(Command::new("metaflac").args(["--show-sample-rate", "--show-bps"]).arg(file));
            if !ok {
                return Err(format!("cannot read file: {}", err.trim()));
            }
            let v: Vec<&str> = info.lines().collect();
            r += &line("format", format!("{} Hz, {} bit", v[0], v[1]));
            converted = convert && v != ["44100", "16"];
        }
        if converted {
            r += &line("convert", "-> 44100 Hz, 16 bit");
            let (ok, _, err) = run(Command::new("ffmpeg").args(["-nostdin", "-v", "error", "-y", "-i"]).arg(file)
                .args(["-map", "0", "-c:v", "copy", "-c:a", "flac", "-af", filter, "-f", "flac"]).arg(&tmp));
            if !ok {
                return Err(format!("ffmpeg: {}", err.trim()));
            }
        } else {
            r += &line("copy", "audio not re-encoded");
            fs::copy(file, &tmp).map_err(|e| e.to_string())?;
        }
        if strip && is_flac(file) {
            r += &strip_tags(file, &tmp)?;
        }
        fs::rename(&tmp, out).map_err(|e| e.to_string())
    })();
    match result {
        Ok(()) => Ok(r + &line("done", out.display())),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(r + &line("FAIL", e))
        }
    }
}

fn resample(o: Opts) {
    let (convert, strip) = (o.flags.contains(&'c'), o.flags.contains(&'s'));
    if o.paths.len() != 2 || !(convert || strip) {
        die("resample needs -c, -s or -cs, then SOURCE and DEST");
    }
    need(&["ffmpeg", "flac", "metaflac"]);
    let (src, dst) = (folder(&o.paths[0]), resolve(&o.paths[1]));
    if dst.starts_with(&src) {
        die("DEST cannot be SOURCE or a folder inside it");
    }
    let (_, conf, _) = run(Command::new("ffmpeg").args(["-hide_banner", "-buildconf"]));
    let soxr = if conf.contains("--enable-libsoxr") { "resampler=soxr:precision=28:" } else { "" };
    let filter = format!("aresample=44100:{soxr}osf=s16:dither_method=triangular");
    let list = files(&src, false);
    println!("Source: {}\nDest:   {}\nFiles:  {}\nJobs:   {}", src.display(), dst.display(), list.len(), o.jobs);
    let (ok, skip, fail) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    parallel(&list, &src, o.jobs, None, |file, rel| {
        let out = dst.join(rel);
        if out.exists() {
            skip.fetch_add(1, SeqCst);
            return line("SKIP", "already in destination");
        }
        match process(file, &out, convert, strip, &filter) {
            Ok(r) => {
                ok.fetch_add(1, SeqCst);
                r
            }
            Err(r) => {
                fail.fetch_add(1, SeqCst);
                r
            }
        }
    });
    let failed = fail.load(SeqCst);
    println!("\n========== SUMMARY ==========\nDone:    {}\nSkipped: {}\nFailed:  {failed}", ok.load(SeqCst), skip.load(SeqCst));
    exit(if failed == 0 { 0 } else { 1 });
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or(&[]);
    match args.first().map(String::as_str) {
        None | Some("-h" | "--help" | "help") => println!("{HELP}"),
        Some("-V" | "--version") => println!("flacutl {VERSION}"),
        Some("check") => check(parse(rest, "sfolj")),
        Some("rename") => rename(parse(rest, "a")),
        Some("genre") => genre(parse(rest, "a")),
        Some("resample") => resample(parse(rest, "csj")),
        Some(x) => die(&format!("unknown function '{x}'")),
    }
}
