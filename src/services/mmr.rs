//! MMR lookup on portrait hover.
//!
//! Hearthstone's Power.log does not contain the lobby's BattleTags (only
//! the local player and a placeholder opponent), but the game shows each
//! player's name in the tooltip when you hover their portrait. This
//! service:
//!
//! 1. polls the cursor over the Hearthstone window (X11, the game runs
//!    under XWayland) and detects a hover on one of the 8 portraits;
//! 2. after a short dwell, copies the tooltip area straight out of the
//!    game window with `GetImage` (no desktop screenshot, so no GNOME
//!    screenshot flash);
//! 3. finds the "Playing as..." line, OCRs the name just above it with
//!    `tesseract`;
//! 4. looks the name up on Blizzard's 8000+ leaderboard.
//!
//! Layout constants are measured on a 3840x2160 client and expressed at
//! 1080p (scaled by window height, board centered horizontally at 16:9).

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};

use crate::services::leaderboard::{Leaderboard, LookupResult, ALL_REGIONS};
use crate::services::x11_geometry::{WindowGeometry, X11GeometryDetector};

// --- Layout at 1080p reference (measured at 4K and halved) -------------

/// Portrait column, left edge / width (covers the shifted "next opponent").
const PORTRAIT_X: f64 = 262.0;
const PORTRAIT_W: f64 = 100.0;
/// First portrait top, height, vertical pitch.
const PORTRAIT_Y0: f64 = 170.0;
const PORTRAIT_H: f64 = 84.0;
const PORTRAIT_PITCH: f64 = 92.5;
const PORTRAIT_COUNT: usize = 8;

/// Tooltip panel horizontal span (searched for "Playing as...").
const TOOLTIP_X0: f64 = 395.0;
const TOOLTIP_X1: f64 = 716.0;
/// Name line relative to the top of the "Playing" word.
const NAME_ABOVE_PLAYING_TOP: f64 = 80.0;
const NAME_ABOVE_PLAYING_BOTTOM: f64 = 34.0;
/// Name line horizontal span.
const NAME_X0: f64 = 425.0;
const NAME_X1: f64 = 650.0;

/// How long the cursor must rest on a portrait before we read it.
const DWELL: Duration = Duration::from_millis(400);
const POLL: Duration = Duration::from_millis(60);

/// What the UI should show.
#[derive(Debug, Clone)]
pub enum MmrEvent {
    /// Show a badge next to a portrait (absolute screen coordinates of
    /// the portrait's left edge and vertical center).
    Show {
        anchor_x: i32,
        anchor_y: i32,
        text: String,
        kind: BadgeKind,
    },
    /// Cursor left the portraits.
    Hide,
}

/// Badge styling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeKind {
    /// On the leaderboard (8000+).
    Rated,
    /// Name read, not on the leaderboard.
    Unrated,
    /// Work in progress / problem.
    Info,
}

/// Board-space mapping for one window size.
#[derive(Debug, Clone, Copy)]
struct Layout {
    s: f64,
    ox: f64,
}

impl Layout {
    fn new(g: &WindowGeometry) -> Self {
        let h = g.height as f64;
        let w = g.width as f64;
        let board_w = h * 16.0 / 9.0;
        Self {
            s: h / 1080.0,
            ox: ((w - board_w) / 2.0).max(0.0),
        }
    }
    fn x(&self, v: f64) -> i32 {
        (self.ox + v * self.s).round() as i32
    }
    fn y(&self, v: f64) -> i32 {
        (v * self.s).round() as i32
    }
    /// Slot index under a point in window coordinates.
    fn slot_at(&self, px: i32, py: i32) -> Option<usize> {
        if px < self.x(PORTRAIT_X) || px >= self.x(PORTRAIT_X + PORTRAIT_W) {
            return None;
        }
        (0..PORTRAIT_COUNT).find(|&k| {
            let top = self.y(PORTRAIT_Y0 + k as f64 * PORTRAIT_PITCH);
            py >= top && py < top + self.y(PORTRAIT_H)
        })
    }
    fn slot_center_y(&self, k: usize) -> i32 {
        self.y(PORTRAIT_Y0 + k as f64 * PORTRAIT_PITCH + PORTRAIT_H / 2.0)
    }
}

/// Grayscale image.
struct Gray {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Gray {
    fn crop(&self, x0: usize, y0: usize, x1: usize, y1: usize) -> Gray {
        let (x1, y1) = (x1.min(self.w), y1.min(self.h));
        let (w, h) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
        let mut px = Vec::with_capacity(w * h);
        for y in y0..y1 {
            px.extend_from_slice(&self.px[y * self.w + x0..y * self.w + x1]);
        }
        Gray { w, h, px }
    }

    /// White text on art: keep only very bright pixels, black on white.
    fn binarize_bright(&self, thr: u8) -> Gray {
        Gray {
            w: self.w,
            h: self.h,
            px: self.px.iter().map(|&p| if p > thr { 0 } else { 255 }).collect(),
        }
    }

    fn write_pgm(&self, path: &Path) -> std::io::Result<()> {
        let mut f = std::fs::File::create(path)?;
        write!(f, "P5\n{} {}\n255\n", self.w, self.h)?;
        f.write_all(&self.px)
    }
}

/// Copies a rectangle of the game window as grayscale.
fn capture(conn: &impl Connection, xid: u32, x: i32, y: i32, w: u32, h: u32) -> anyhow::Result<Gray> {
    let reply = conn
        .get_image(ImageFormat::Z_PIXMAP, xid, x as i16, y as i16, w as u16, h as u16, !0)?
        .reply()?;
    let bpp = if reply.depth >= 24 { 4 } else { anyhow::bail!("unsupported depth {}", reply.depth) };
    let data = &reply.data;
    let n = (w * h) as usize;
    if data.len() < n * bpp {
        anyhow::bail!("short image: {} bytes for {}x{}", data.len(), w, h);
    }
    let mut px = Vec::with_capacity(n);
    for i in 0..n {
        let b = data[i * bpp] as u32;
        let g = data[i * bpp + 1] as u32;
        let r = data[i * bpp + 2] as u32;
        px.push(((r * 299 + g * 587 + b * 114) / 1000) as u8);
    }
    // An all-black capture means the window contents aren't readable
    // this way (e.g. presented directly by the GPU).
    if px.iter().all(|&p| p < 8) {
        anyhow::bail!("captured image is completely black");
    }
    Ok(Gray { w: w as usize, h: h as usize, px })
}

fn tesseract_bin() -> Option<PathBuf> {
    static BIN: OnceLock<Option<PathBuf>> = OnceLock::new();
    BIN.get_or_init(|| {
        if let Ok(p) = std::env::var("BGT_TESSERACT") {
            return Some(PathBuf::from(p));
        }
        let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        // AppImage-bundled copy, then Homebrew on Bazzite/Fedora Atomic.
        if let Some(appdir) = std::env::var_os("APPDIR") {
            dirs.insert(0, PathBuf::from(appdir).join("usr/bin"));
        }
        dirs.push(PathBuf::from("/home/linuxbrew/.linuxbrew/bin"));
        dirs.into_iter().map(|d| d.join("tesseract")).find(|p| p.is_file())
    })
    .clone()
}

/// Command for the chosen tesseract; points a bundled copy at its own
/// language data.
fn tess_cmd(bin: &Path) -> Command {
    let mut cmd = Command::new(bin);
    if let Some(appdir) = std::env::var_os("APPDIR") {
        let data = PathBuf::from(appdir).join("usr/share/tessdata");
        if bin.starts_with(PathBuf::from(std::env::var_os("APPDIR").unwrap_or_default())) && data.is_dir() {
            cmd.env("TESSDATA_PREFIX", data);
        }
    }
    cmd
}

fn tesseract_langs(bin: &Path) -> String {
    static LANGS: OnceLock<String> = OnceLock::new();
    LANGS
        .get_or_init(|| {
            let out = tess_cmd(bin).arg("--list-langs").output();
            let list = out
                .map(|o| String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr))
                .unwrap_or_default();
            let have: Vec<&str> = list.lines().map(str::trim).collect();
            let wanted = ["eng", "rus", "pol", "deu"];
            let langs: Vec<&str> = wanted.iter().copied().filter(|l| have.contains(l)).collect();
            let s = if langs.is_empty() { "eng".to_string() } else { langs.join("+") };
            info!("MMR: tesseract languages: {}", s);
            s
        })
        .clone()
}

/// Runs tesseract on a PGM and returns stdout.
fn ocr(bin: &Path, img: &Path, psm: &str, tsv: bool) -> anyhow::Result<String> {
    // Finding the tooltip ("Playing as...") only needs English and is the
    // big image; the name itself may be in any script.
    let langs = if tsv { "eng".to_string() } else { tesseract_langs(bin) };
    let mut cmd = tess_cmd(bin);
    cmd.arg(img).arg("-").arg("--psm").arg(psm).arg("-l").arg(langs);
    if tsv {
        // Direct setting rather than the "tsv" config file, which a
        // bundled tessdata may not include.
        cmd.arg("-c").arg("tessedit_create_tsv=1");
    }
    let out = cmd.output()?;
    if !out.status.success() {
        anyhow::bail!("tesseract failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

/// Top/bottom y of the word "Playing" in a TSV OCR result.
fn find_playing(tsv: &str) -> Option<(i32, i32)> {
    tsv.lines().skip(1).find_map(|line| {
        let f: Vec<&str> = line.split('\t').collect();
        if f.len() < 12 {
            return None;
        }
        let word = f[11].trim().to_lowercase();
        if word.starts_with("playing") || word == "playing" {
            let top: i32 = f[7].parse().ok()?;
            let h: i32 = f[9].parse().ok()?;
            Some((top, top + h))
        } else {
            None
        }
    })
}

/// Keeps the plausible name from an OCR line: drops stray digits (the
/// health/armor badges overlap the name line) and punctuation.
fn tidy_name(raw: &str) -> String {
    let mut best = String::new();
    for token in raw.split_whitespace() {
        let t: String = token.chars().filter(|c| c.is_alphanumeric()).collect();
        let t = t.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
        if t.chars().filter(|c| c.is_alphabetic()).count() >= 2 && t.chars().count() > best.chars().count() {
            best = t;
        }
    }
    best
}

fn debug_dir() -> Option<PathBuf> {
    if std::env::var("BGT_MMR_DEBUG").map(|v| v == "0").unwrap_or(false) {
        return None;
    }
    let home = std::env::var_os("HOME")?;
    let dir = PathBuf::from(home).join("bglnx-tracker").join("mmr-debug");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// Reads the hovered player's name from the game window.
fn read_name(conn: &impl Connection, xid: u32, g: &WindowGeometry, seq: u64) -> anyhow::Result<String> {
    let bin = tesseract_bin().ok_or_else(|| anyhow::anyhow!("tesseract not installed"))?;
    let lay = Layout::new(g);
    let x0 = lay.x(TOOLTIP_X0).max(0);
    let x1 = lay.x(TOOLTIP_X1).min(g.width as i32);
    let strip = capture(conn, xid, x0, 0, (x1 - x0) as u32, g.height)?;

    let tmp = std::env::temp_dir().join(format!("bgt-mmr-{}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;
    let strip_path = tmp.join("strip.pgm");
    strip.write_pgm(&strip_path)?;
    let dbg = debug_dir();
    if let Some(d) = &dbg {
        let _ = strip.write_pgm(&d.join(format!("{:03}-strip.pgm", seq % 1000)));
    }

    let tsv = ocr(&bin, &strip_path, "11", true)?;
    let (ptop, _) = find_playing(&tsv).ok_or_else(|| anyhow::anyhow!("tooltip not found (no \"Playing as\" line)"))?;

    let ny0 = (ptop - lay.y(NAME_ABOVE_PLAYING_TOP)).max(0) as usize;
    let ny1 = (ptop - lay.y(NAME_ABOVE_PLAYING_BOTTOM)).max(0) as usize;
    let nx0 = (lay.x(NAME_X0) - x0).max(0) as usize;
    let nx1 = (lay.x(NAME_X1) - x0).max(0) as usize;
    let band = strip.crop(nx0, ny0, nx1, ny1);

    let mut best = String::new();
    for thr in [215u8, 190, 235] {
        let bin_img = band.binarize_bright(thr);
        let p = tmp.join("name.pgm");
        bin_img.write_pgm(&p)?;
        if let Some(d) = &dbg {
            let _ = bin_img.write_pgm(&d.join(format!("{:03}-name-{}.pgm", seq % 1000, thr)));
        }
        let name = tidy_name(&ocr(&bin, &p, "7", false)?);
        debug!("MMR: OCR thr={} -> {:?}", thr, name);
        if name.chars().count() >= 3 {
            best = name;
            break;
        }
    }
    if best.is_empty() {
        anyhow::bail!("could not read a name");
    }
    Ok(best)
}

fn format_rating(r: u32) -> String {
    let s = r.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn badge_for(name: &str, hit: Option<&LookupResult>, lb_loaded: bool) -> (String, BadgeKind) {
    match hit {
        Some(r) => (
            format!(
                "{}  {} MMR · {} #{}{}",
                r.entry.name,
                format_rating(r.entry.rating),
                r.entry.region,
                r.entry.rank,
                if r.fuzzy { " ~" } else { "" }
            ),
            BadgeKind::Rated,
        ),
        None if lb_loaded => (format!("{}  under 8,000", name), BadgeKind::Unrated),
        None => (format!("{}  (leaderboard not loaded)", name), BadgeKind::Info),
    }
}

fn regions_from_env() -> Vec<String> {
    match std::env::var("BGT_REGIONS") {
        Ok(v) if !v.trim().is_empty() => v.split(',').map(|s| s.trim().to_uppercase()).collect(),
        _ => ALL_REGIONS.iter().map(|s| s.to_string()).collect(),
    }
}

/// Starts the MMR service on its own thread.
pub fn start(tx: async_channel::Sender<MmrEvent>) {
    std::thread::Builder::new()
        .name("mmr".into())
        .spawn(move || {
            if let Err(e) = run(tx) {
                warn!("MMR service stopped: {:#}", e);
            }
        })
        .ok();
}

fn run(tx: async_channel::Sender<MmrEvent>) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let http = reqwest::Client::builder().user_agent("bglnx-tracker-mmr").build()?;
    let regions = regions_from_env();
    let mut lb = Leaderboard::default();
    let mut last_fetch_try: Option<Instant> = None;

    match tesseract_bin() {
        Some(p) => info!("MMR: using tesseract at {}", p.display()),
        None => warn!("MMR: tesseract not found; install it (e.g. `brew install tesseract`) to read names"),
    }

    let (conn, screen) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let detector = X11GeometryDetector::new().map_err(|e| anyhow::anyhow!("{e:?}"))?;

    let mut game: Option<(u32, WindowGeometry)> = None;
    let mut last_lookup = Instant::now() - Duration::from_secs(10);
    let mut hover: Option<(usize, Instant, bool)> = None; // slot, since, done
    let mut names: HashMap<String, Option<LookupResult>> = HashMap::new();
    let mut seq: u64 = 0;

    loop {
        // Refresh the leaderboard when stale (retry failures every 2 min).
        if lb.is_stale() && last_fetch_try.is_none_or(|t| t.elapsed() > Duration::from_secs(120)) {
            last_fetch_try = Some(Instant::now());
            match rt.block_on(Leaderboard::fetch(&http, &regions)) {
                Ok(new) => {
                    info!("MMR: leaderboard loaded, {} players at 8000+", new.len());
                    lb = new;
                    names.clear();
                }
                Err(e) => warn!("MMR: leaderboard download failed: {:#}", e),
            }
        }

        // Re-find the game window every 2 s.
        if last_lookup.elapsed() > Duration::from_secs(2) {
            last_lookup = Instant::now();
            game = detector
                .find_hearthstone_window()
                .ok()
                .flatten()
                .and_then(|w| detector.get_window_geometry(w).ok().map(|g| (w, g)));
        }

        let Some((xid, g)) = game else {
            if hover.take().is_some() {
                let _ = tx.send_blocking(MmrEvent::Hide);
            }
            std::thread::sleep(Duration::from_millis(500));
            continue;
        };

        let lay = Layout::new(&g);
        let slot = conn
            .query_pointer(root)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|p| lay.slot_at(p.root_x as i32 - g.x, p.root_y as i32 - g.y));

        match (hover, slot) {
            (Some((k, _, _)), Some(s)) if k == s => {}
            (_, Some(s)) => hover = Some((s, Instant::now(), false)),
            (Some(_), None) => {
                hover = None;
                let _ = tx.send_blocking(MmrEvent::Hide);
            }
            (None, None) => {}
        }

        if let Some((k, since, false)) = hover
            && since.elapsed() >= DWELL
        {
            hover = Some((k, since, true));
            seq += 1;
            let anchor_x = g.x + lay.x(PORTRAIT_X);
            let anchor_y = g.y + lay.slot_center_y(k);
            let t0 = Instant::now();
            let (text, kind) = match read_name(&conn, xid, &g, seq) {
                Ok(name) => {
                    let hit = names
                        .entry(name.clone())
                        .or_insert_with(|| lb.lookup(&name))
                        .clone();
                    info!(
                        "MMR: slot {} read {:?} -> {:?} ({} ms)",
                        k + 1,
                        name,
                        hit.as_ref().map(|h| (&h.entry.name, h.entry.rating, h.fuzzy)),
                        t0.elapsed().as_millis()
                    );
                    badge_for(&name, hit.as_ref(), !lb.is_empty())
                }
                Err(e) => {
                    warn!("MMR: slot {} read failed: {:#}", k + 1, e);
                    (format!("MMR: {}", e), BadgeKind::Info)
                }
            };
            // Still hovering the same slot?
            if matches!(hover, Some((s, _, _)) if s == k) {
                let _ = tx.send_blocking(MmrEvent::Show { anchor_x, anchor_y, text, kind });
            }
        }

        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geo(w: u32, h: u32) -> WindowGeometry {
        WindowGeometry { x: 1080, y: 0, width: w, height: h }
    }

    #[test]
    fn slots_at_4k() {
        let lay = Layout::new(&geo(3840, 2160));
        // Centers of portraits measured on Roman's 4K screenshot.
        assert_eq!(lay.slot_at(600, 425), Some(0));
        assert_eq!(lay.slot_at(600, 610), Some(1));
        assert_eq!(lay.slot_at(640, 1340), Some(5)); // shifted "next opponent"
        assert_eq!(lay.slot_at(600, 1720), Some(7));
        assert_eq!(lay.slot_at(300, 425), None);
        assert_eq!(lay.slot_at(1200, 425), None);
    }

    #[test]
    fn ultrawide_board_centered() {
        let lay = Layout::new(&geo(2560 * 2, 1080 * 2 / 2 * 2));
        assert!(lay.ox > 0.0);
    }

    #[test]
    fn tidy_drops_badges() {
        assert_eq!(tidy_name("HellKaiser 30"), "HellKaiser");
        assert_eq!(tidy_name("‘HellKaiser"), "HellKaiser");
        assert_eq!(tidy_name("12 Леший 30"), "Леший");
    }

    #[test]
    fn thousands() {
        assert_eq!(format_rating(17526), "17,526");
        assert_eq!(format_rating(8001), "8,001");
        assert_eq!(format_rating(950), "950");
    }

    fn read_pgm(path: &str) -> Gray {
        let d = std::fs::read(path).unwrap();
        let mut fields = Vec::new();
        let mut i = 0;
        while fields.len() < 4 {
            while d[i].is_ascii_whitespace() { i += 1; }
            let st = i;
            while !d[i].is_ascii_whitespace() { i += 1; }
            fields.push(String::from_utf8_lossy(&d[st..i]).to_string());
        }
        i += 1;
        let w: usize = fields[1].parse().unwrap();
        let h: usize = fields[2].parse().unwrap();
        Gray { w, h, px: d[i..i + w * h].to_vec() }
    }

    /// Name reading on strips captured on Roman's machine (4K client).
    /// BGT_TEST_STRIPS="path:Expected,path:Expected"
    #[test]
    #[ignore]
    fn names_from_captured_strips() {
        let spec = std::env::var("BGT_TEST_STRIPS").unwrap();
        let g = WindowGeometry { x: 0, y: 0, width: 3840, height: 2160 };
        let lay = Layout::new(&g);
        let x0 = lay.x(TOOLTIP_X0);
        let bin = tesseract_bin().unwrap();
        for item in spec.split(',') {
            let (path, expected) = item.split_once(':').unwrap();
            let strip = read_pgm(path);
            let p = std::env::temp_dir().join("bgt-test-strip2.pgm");
            strip.write_pgm(&p).unwrap();
            let (ptop, _) = find_playing(&ocr(&bin, &p, "11", true).unwrap()).expect("Playing");
            let band = strip.crop(
                (lay.x(NAME_X0) - x0) as usize,
                (ptop - lay.y(NAME_ABOVE_PLAYING_TOP)) as usize,
                (lay.x(NAME_X1) - x0) as usize,
                (ptop - lay.y(NAME_ABOVE_PLAYING_BOTTOM)) as usize,
            );
            let q = std::env::temp_dir().join("bgt-test-name2.pgm");
            let mut got = String::new();
            for thr in [215u8, 190, 235] {
                band.binarize_bright(thr).write_pgm(&q).unwrap();
                got = tidy_name(&ocr(&bin, &q, "7", false).unwrap());
                if got.chars().count() >= 3 { break; }
            }
            assert_eq!(got, expected, "{path}");
        }
    }

    /// Runs the whole OCR path on Roman's tooltip screenshot if present.
    #[test]
    #[ignore]
    fn ocr_on_screenshot() {
        let path = std::env::var("BGT_TEST_SHOT").unwrap();
        let out = Command::new("python3")
            .args(["-c", &format!(
                "from PIL import Image;im=Image.open('{}').convert('L');import sys;sys.stdout.buffer.write(bytes(f'{{im.width}} {{im.height}}\\n','ascii')+im.tobytes())",
                path
            )])
            .output()
            .unwrap();
        let nl = out.stdout.iter().position(|&b| b == b'\n').unwrap();
        let hdr = String::from_utf8_lossy(&out.stdout[..nl]).to_string();
        let mut it = hdr.split(' ');
        let w: usize = it.next().unwrap().parse().unwrap();
        let h: usize = it.next().unwrap().trim().parse().unwrap();
        let full = Gray { w, h, px: out.stdout[nl + 1..].to_vec() };
        let g = WindowGeometry { x: 0, y: 0, width: w as u32, height: h as u32 };
        let lay = Layout::new(&g);
        let x0 = lay.x(TOOLTIP_X0) as usize;
        let x1 = lay.x(TOOLTIP_X1) as usize;
        let strip = full.crop(x0, 0, x1, h);
        let bin = tesseract_bin().unwrap();
        let p = std::env::temp_dir().join("bgt-test-strip.pgm");
        strip.write_pgm(&p).unwrap();
        let (ptop, _) = find_playing(&ocr(&bin, &p, "11", true).unwrap()).unwrap();
        let band = strip.crop(
            (lay.x(NAME_X0) as usize) - x0,
            (ptop - lay.y(NAME_ABOVE_PLAYING_TOP)) as usize,
            (lay.x(NAME_X1) as usize) - x0,
            (ptop - lay.y(NAME_ABOVE_PLAYING_BOTTOM)) as usize,
        );
        let q = std::env::temp_dir().join("bgt-test-name.pgm");
        band.binarize_bright(215).write_pgm(&q).unwrap();
        let name = tidy_name(&ocr(&bin, &q, "7", false).unwrap());
        assert_eq!(name, "HellKaiser");
    }
}
