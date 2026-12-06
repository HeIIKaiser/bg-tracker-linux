//! Reads a few values straight out of Hearthstone's memory, the way
//! HDT and Firestone do on Windows. Under Proton/Wine the game is an
//! ordinary Linux process, so its memory can be read through
//! `/proc/<pid>/mem` (read-only; nothing is ever written).
//!
//! Hearthstone is a Unity game running on Mono. The walk follows
//! Firestone's open-source reader (Zero-to-Heroes/unity-spy-.net4.5, MIT,
//! itself based on hackf5/unityspy): find `mono-2.0-bdwgc.dll`, take the
//! root domain from its exported `mono_get_root_domain`, find the
//! `Assembly-CSharp` image, look classes up in its class cache, and read
//! static and instance fields. Struct offsets are Firestone's x64 set for
//! Unity 2022.3 / 6000.3 (they're the same).
//!
//! What we read: `GameState.s_instance.m_availableRacesInBattlegroundsExcludingAmalgam`,
//! the lobby's tribes.

use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tracing::{debug, info, warn};

/// Mono struct offsets (x64, Unity 2022.3 / 6000.3).
mod off {
    pub const DOMAIN_ASSEMBLIES: u64 = 160;
    pub const ASSEMBLY_NAME: u64 = 16;
    pub const ASSEMBLY_IMAGE: u64 = 96;
    pub const IMAGE_CLASS_CACHE: u64 = 1232;
    pub const HASH_SIZE: u64 = 24;
    pub const HASH_TABLE: u64 = 32;
    pub const CLASS_KIND: u64 = 27;
    pub const CLASS_PARENT: u64 = 48;
    pub const CLASS_NESTED_IN: u64 = 56;
    pub const CLASS_NAME: u64 = 72;
    pub const CLASS_NAMESPACE: u64 = 80;
    pub const CLASS_VTABLE_SIZE: u64 = 92;
    pub const CLASS_FIELDS: u64 = 152;
    pub const CLASS_RUNTIME_INFO: u64 = 208;
    pub const CLASS_GENERIC_CLASS: u64 = 240;
    pub const CLASS_FIELD_COUNT: u64 = 256;
    pub const CLASS_NEXT_CACHE: u64 = 264;
    pub const FIELD_SIZE: u64 = 32;
    pub const RUNTIME_INFO_VTABLES: u64 = 8;
    pub const VTABLE_STATIC_DATA: u64 = 72;
    pub const ARRAY_LENGTH: u64 = 24;
    pub const ARRAY_DATA: u64 = 32;
}

const KIND_GINST: u8 = 3;
const TYPE_ATTR_STATIC: u32 = 0x10;

#[derive(Debug, thiserror::Error)]
pub enum MemError {
    #[error("Hearthstone isn't running")]
    NotRunning,
    #[error(
        "not allowed to read Hearthstone's memory ({0}). Linux only lets a program read another \
         program's memory when kernel.yama.ptrace_scope is 0: run \
         `sudo sysctl kernel.yama.ptrace_scope=0` (until reboot) or put \
         `kernel.yama.ptrace_scope = 0` in /etc/sysctl.d/60-bg-tracker.conf"
    )]
    NoAccess(io::Error),
    #[error("{0}")]
    NotFound(String),
    #[error("read failed at {0:#x}: {1}")]
    Read(u64, io::Error),
}

/// Where bytes come from (the game, or a fake in tests).
pub trait Memory {
    fn read(&self, addr: u64, buf: &mut [u8]) -> io::Result<()>;
}

/// Another process's memory through `/proc/<pid>/mem`.
pub struct ProcMemory {
    file: File,
}

impl ProcMemory {
    pub fn open(pid: i32) -> Result<Self, MemError> {
        let file = File::open(format!("/proc/{pid}/mem")).map_err(|e| match e.kind() {
            io::ErrorKind::PermissionDenied => MemError::NoAccess(e),
            io::ErrorKind::NotFound => MemError::NotRunning,
            _ => MemError::NoAccess(e),
        })?;
        Ok(Self { file })
    }
}

impl Memory for ProcMemory {
    fn read(&self, addr: u64, buf: &mut [u8]) -> io::Result<()> {
        self.file.read_exact_at(buf, addr)
    }
}

/// Typed reads on top of [`Memory`].
struct Reader<M: Memory> {
    mem: M,
}

impl<M: Memory> Reader<M> {
    fn bytes<const N: usize>(&self, addr: u64) -> Result<[u8; N], MemError> {
        let mut b = [0u8; N];
        self.mem.read(addr, &mut b).map_err(|e| {
            if e.raw_os_error() == Some(libc_eperm()) {
                MemError::NoAccess(e)
            } else {
                MemError::Read(addr, e)
            }
        })?;
        Ok(b)
    }
    fn u8(&self, addr: u64) -> Result<u8, MemError> {
        Ok(self.bytes::<1>(addr)?[0])
    }
    fn i32(&self, addr: u64) -> Result<i32, MemError> {
        Ok(i32::from_le_bytes(self.bytes::<4>(addr)?))
    }
    fn u32(&self, addr: u64) -> Result<u32, MemError> {
        Ok(u32::from_le_bytes(self.bytes::<4>(addr)?))
    }
    fn u16(&self, addr: u64) -> Result<u16, MemError> {
        Ok(u16::from_le_bytes(self.bytes::<2>(addr)?))
    }
    fn ptr(&self, addr: u64) -> Result<u64, MemError> {
        Ok(u64::from_le_bytes(self.bytes::<8>(addr)?))
    }
    /// A NUL-terminated ASCII/UTF-8 string (at most `max` bytes).
    fn cstr(&self, addr: u64, max: usize) -> Result<String, MemError> {
        if addr == 0 {
            return Ok(String::new());
        }
        let mut out = Vec::new();
        let mut chunk = [0u8; 64];
        let mut a = addr;
        while out.len() < max {
            // Don't read across a page boundary in one go (the next page may
            // not be mapped).
            let room = (4096 - (a % 4096)) as usize;
            let n = room.min(chunk.len());
            self.mem.read(a, &mut chunk[..n]).map_err(|e| MemError::Read(a, e))?;
            if let Some(z) = chunk[..n].iter().position(|&c| c == 0) {
                out.extend_from_slice(&chunk[..z]);
                return Ok(String::from_utf8_lossy(&out).into_owned());
            }
            out.extend_from_slice(&chunk[..n]);
            a += n as u64;
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }
}

fn libc_eperm() -> i32 {
    1
}

#[derive(Debug, Clone)]
struct Field {
    name: String,
    offset: i32,
    is_static: bool,
}

/// An attached Mono runtime.
pub struct Mono<M: Memory> {
    r: Reader<M>,
    image: u64,
    classes: HashMap<String, u64>,
}

impl<M: Memory> Mono<M> {
    /// Attaches given the address of `mono_get_root_domain`.
    pub fn attach(mem: M, root_domain_fn: u64) -> Result<Self, MemError> {
        let r = Reader { mem };
        // mov rax, [rip + disp32] ; ret   (48 8B 05 <disp32> C3)
        let op = r.bytes::<3>(root_domain_fn)?;
        if op != [0x48, 0x8b, 0x05] {
            return Err(MemError::NotFound(format!(
                "mono_get_root_domain doesn't start with mov rax,[rip+x] (found {op:02x?})"
            )));
        }
        let disp = r.i32(root_domain_fn + 3)? as i64;
        let domain_slot = (root_domain_fn as i64 + 7 + disp) as u64;
        let domain = r.ptr(domain_slot)?;
        if domain == 0 {
            return Err(MemError::NotFound("Mono root domain is null (game still starting?)".into()));
        }
        debug!("Mono root domain at {domain:#x}");

        let mut node = r.ptr(domain + off::DOMAIN_ASSEMBLIES)?;
        let mut seen = 0;
        while node != 0 && seen < 1000 {
            let assembly = r.ptr(node)?;
            if assembly != 0 {
                let name = r.cstr(r.ptr(assembly + off::ASSEMBLY_NAME)?, 128)?;
                if name == "Assembly-CSharp" {
                    let image = r.ptr(assembly + off::ASSEMBLY_IMAGE)?;
                    debug!("Assembly-CSharp image at {image:#x}");
                    return Ok(Self { r, image, classes: HashMap::new() });
                }
            }
            node = r.ptr(node + 8)?;
            seen += 1;
        }
        Err(MemError::NotFound(format!("Assembly-CSharp not loaded ({seen} assemblies seen)")))
    }

    /// Finds a class by (non-nested) name in Assembly-CSharp.
    fn class(&mut self, name: &str) -> Result<u64, MemError> {
        if let Some(&c) = self.classes.get(name) {
            return Ok(c);
        }
        let cache = self.image + off::IMAGE_CLASS_CACHE;
        let size = self.r.u32(cache + off::HASH_SIZE)? as u64;
        let table = self.r.ptr(cache + off::HASH_TABLE)?;
        if size == 0 || size > 1_000_000 || table == 0 {
            return Err(MemError::NotFound(format!("class cache looks wrong (size {size})")));
        }
        // Prefer a top-level class in the global namespace (Hearthstone's
        // own GameState etc.), else take any class with the name.
        let mut fallback = None;
        for i in 0..size {
            let mut class = self.r.ptr(table + i * 8)?;
            let mut chain = 0;
            while class != 0 && chain < 10_000 {
                let n = self.r.cstr(self.r.ptr(class + off::CLASS_NAME)?, 256)?;
                if n == name {
                    let ns = self.r.cstr(self.r.ptr(class + off::CLASS_NAMESPACE)?, 256)?;
                    let nested = self.r.ptr(class + off::CLASS_NESTED_IN)?;
                    if ns.is_empty() && nested == 0 {
                        self.classes.insert(name.to_string(), class);
                        return Ok(class);
                    }
                    fallback.get_or_insert(class);
                }
                class = self.r.ptr(class + off::CLASS_NEXT_CACHE)?;
                chain += 1;
            }
        }
        match fallback {
            Some(c) => {
                self.classes.insert(name.to_string(), c);
                Ok(c)
            }
            None => Err(MemError::NotFound(format!("class {name} not found"))),
        }
    }

    /// Fields of a class and its parents.
    fn fields(&self, class: u64) -> Result<Vec<Field>, MemError> {
        let mut out = Vec::new();
        let mut c = class;
        let mut depth = 0;
        while c != 0 && depth < 32 {
            let mut def = c;
            if self.r.u8(c + off::CLASS_KIND)? & 7 == KIND_GINST {
                // A generic instance (List<T>): fields live on the definition.
                let generic = self.r.ptr(c + off::CLASS_GENERIC_CLASS)?;
                def = self.r.ptr(generic)?;
            }
            let first = self.r.ptr(def + off::CLASS_FIELDS)?;
            let count = self.r.i32(def + off::CLASS_FIELD_COUNT)?.clamp(0, 4096) as u64;
            if first != 0 {
                for i in 0..count {
                    let f = first + i * off::FIELD_SIZE;
                    let ty = self.r.ptr(f)?;
                    if ty == 0 {
                        break;
                    }
                    let attrs = self.r.u32(ty + 8)?;
                    out.push(Field {
                        name: self.r.cstr(self.r.ptr(f + 8)?, 256)?,
                        offset: self.r.i32(f + 24)?,
                        is_static: attrs & TYPE_ATTR_STATIC != 0,
                    });
                }
            }
            c = self.r.ptr(c + off::CLASS_PARENT)?;
            depth += 1;
        }
        Ok(out)
    }

    fn field(&self, class: u64, name: &str) -> Result<Field, MemError> {
        self.fields(class)?
            .into_iter()
            .find(|f| f.name == name)
            .ok_or_else(|| MemError::NotFound(format!("field {name} not found")))
    }

    /// Address of a class's static field storage.
    fn static_data(&self, class: u64) -> Result<u64, MemError> {
        let info = self.r.ptr(class + off::CLASS_RUNTIME_INFO)?;
        if info == 0 {
            return Err(MemError::NotFound("class not initialised yet".into()));
        }
        let vtable = self.r.ptr(info + off::RUNTIME_INFO_VTABLES)?;
        let vtable_size = self.r.i32(class + off::CLASS_VTABLE_SIZE)?.max(0) as u64;
        self.r.ptr(vtable + off::VTABLE_STATIC_DATA + vtable_size * 8)
    }

    /// A static reference field's value (an object address, 0 for null).
    fn static_object(&mut self, class_name: &str, field: &str) -> Result<u64, MemError> {
        let class = self.class(class_name)?;
        let f = self.field(class, field)?;
        if !f.is_static {
            return Err(MemError::NotFound(format!("{class_name}.{field} isn't static")));
        }
        let data = self.static_data(class)?;
        if data == 0 {
            return Ok(0);
        }
        self.r.ptr(data + f.offset as u64)
    }

    fn object_class(&self, obj: u64) -> Result<u64, MemError> {
        self.r.ptr(self.r.ptr(obj)?)
    }

    /// An instance field's address inside `obj`.
    fn field_addr(&self, obj: u64, field: &str) -> Result<u64, MemError> {
        let class = self.object_class(obj)?;
        let f = self.field(class, field)?;
        Ok(obj + f.offset as u64)
    }

    /// `List<int>` (or a list of an int enum) as a Vec.
    fn int_list(&self, list: u64) -> Result<Vec<i32>, MemError> {
        if list == 0 {
            return Ok(Vec::new());
        }
        let size = self.r.i32(self.field_addr(list, "_size")?)?.clamp(0, 1024) as u64;
        let items = self.r.ptr(self.field_addr(list, "_items")?)?;
        if items == 0 || size == 0 {
            return Ok(Vec::new());
        }
        let len = self.r.ptr(items + off::ARRAY_LENGTH)?;
        let n = size.min(len);
        (0..n).map(|i| self.r.i32(items + off::ARRAY_DATA + i * 4)).collect()
    }

    /// The lobby's tribes (Hearthstone race ids), empty outside a game.
    pub fn available_races(&mut self) -> Result<Vec<i32>, MemError> {
        let gs = self.static_object("GameState", "s_instance")?;
        if gs == 0 {
            return Ok(Vec::new());
        }
        let list = self.r.ptr(self.field_addr(gs, "m_availableRacesInBattlegroundsExcludingAmalgam")?)?;
        self.int_list(list)
    }
}

/// Finds the Hearthstone process.
pub fn find_hearthstone() -> Option<i32> {
    let dir = std::fs::read_dir("/proc").ok()?;
    for e in dir.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
        if comm.trim().eq_ignore_ascii_case("Hearthstone.exe") {
            return Some(pid);
        }
        let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let first = cmd.split(|&b| b == 0).next().unwrap_or_default();
        let first = String::from_utf8_lossy(first).to_ascii_lowercase();
        if first.ends_with("hearthstone.exe") && !first.contains("launcher") {
            return Some(pid);
        }
    }
    None
}

const MONO_DLL: &str = "mono-2.0-bdwgc.dll";

/// Where `mono-2.0-bdwgc.dll` is loaded in the process.
fn mono_module_base(pid: i32) -> Result<u64, MemError> {
    let maps = std::fs::read_to_string(format!("/proc/{pid}/maps")).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => MemError::NotRunning,
        _ => MemError::NoAccess(e),
    })?;
    // Wine usually maps DLLs straight from the file, so the path shows.
    if let Some(b) = maps
        .lines()
        .filter(|l| l.to_ascii_lowercase().ends_with(MONO_DLL))
        .filter_map(|l| l.split('-').next().and_then(|a| u64::from_str_radix(a, 16).ok()))
        .min()
    {
        return Ok(b);
    }
    // Otherwise look for a PE image whose export table names it.
    let r = Reader { mem: ProcMemory::open(pid)? };
    for l in maps.lines() {
        let mut parts = l.split_whitespace();
        let (Some(range), Some(perms)) = (parts.next(), parts.next()) else { continue };
        if !perms.starts_with('r') {
            continue;
        }
        let Some(start) = range.split('-').next().and_then(|a| u64::from_str_radix(a, 16).ok()) else {
            continue;
        };
        if start % 0x10000 != 0 || r.u16(start).ok() != Some(0x5a4d) {
            continue;
        }
        if pe_name(&r, start).is_ok_and(|n| n.eq_ignore_ascii_case(MONO_DLL)) {
            return Ok(start);
        }
    }
    Err(MemError::NotFound(format!("{MONO_DLL} isn't loaded (game still starting?)")))
}

/// The DLL name in a PE image's export directory.
fn pe_name<M: Memory>(r: &Reader<M>, base: u64) -> Result<String, MemError> {
    let pe = base + r.u32(base + 0x3c)? as u64;
    if r.u32(pe)? != 0x4550 {
        return Err(MemError::NotFound("no PE header".into()));
    }
    let export_rva = r.u32(pe + 24 + 112)? as u64;
    if export_rva == 0 {
        return Err(MemError::NotFound("no exports".into()));
    }
    r.cstr(base + r.u32(base + export_rva + 12)? as u64, 128)
}

/// Address of an exported function of the PE module at `base`.
fn pe_export<M: Memory>(r: &Reader<M>, base: u64, wanted: &str) -> Result<u64, MemError> {
    if r.u16(base)? != 0x5a4d {
        return Err(MemError::NotFound(format!("no MZ header at {base:#x}")));
    }
    let pe = base + r.u32(base + 0x3c)? as u64;
    if r.u32(pe)? != 0x4550 {
        return Err(MemError::NotFound("no PE header".into()));
    }
    // PE32+: optional header at +24, data directories at +112; export is #0.
    let export_rva = r.u32(pe + 24 + 112)? as u64;
    if export_rva == 0 {
        return Err(MemError::NotFound("module has no exports".into()));
    }
    let ed = base + export_rva;
    let n_names = r.u32(ed + 24)? as u64;
    let functions = base + r.u32(ed + 28)? as u64;
    let names = base + r.u32(ed + 32)? as u64;
    let ordinals = base + r.u32(ed + 36)? as u64;
    for i in 0..n_names.min(100_000) {
        let name = r.cstr(base + r.u32(names + i * 4)? as u64, 128)?;
        if name == wanted {
            let ord = r.u16(ordinals + i * 2)? as u64;
            return Ok(base + r.u32(functions + ord * 4)? as u64);
        }
    }
    Err(MemError::NotFound(format!("{wanted} not exported")))
}

/// Attaches to the running game.
pub fn attach() -> Result<(i32, Mono<ProcMemory>), MemError> {
    let pid = find_hearthstone().ok_or(MemError::NotRunning)?;
    let base = mono_module_base(pid)?;
    let mem = ProcMemory::open(pid)?;
    let r = Reader { mem };
    let f = pe_export(&r, base, "mono_get_root_domain")?;
    debug!("mono module at {base:#x}, mono_get_root_domain at {f:#x}");
    Ok((pid, Mono::attach(r.mem, f)?))
}

/// Prints each step of attaching and reading (`--memory-probe`).
pub fn probe() -> i32 {
    println!("Looking for Hearthstone…");
    let Some(pid) = find_hearthstone() else {
        println!("Hearthstone isn't running. Start it, open Battlegrounds and run this again.");
        return 1;
    };
    println!("  pid {pid}");
    println!("  kernel.yama.ptrace_scope = {}", std::fs::read_to_string("/proc/sys/kernel/yama/ptrace_scope")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "?".into()));
    let base = match mono_module_base(pid) {
        Ok(b) => b,
        Err(e) => {
            println!("  mono module: {e}");
            return 1;
        }
    };
    println!("  mono-2.0-bdwgc.dll at {base:#x}");
    let mem = match ProcMemory::open(pid) {
        Ok(m) => m,
        Err(e) => {
            println!("  {e}");
            return 1;
        }
    };
    let r = Reader { mem };
    let f = match pe_export(&r, base, "mono_get_root_domain") {
        Ok(f) => f,
        Err(e) => {
            println!("  export lookup: {e}");
            return 1;
        }
    };
    println!("  mono_get_root_domain at {f:#x}");
    let mut mono = match Mono::attach(r.mem, f) {
        Ok(m) => m,
        Err(e) => {
            println!("  attach: {e}");
            return 1;
        }
    };
    println!("  Assembly-CSharp image at {:#x}", mono.image);
    match mono.class("GameState") {
        Ok(c) => println!("  GameState class at {c:#x}"),
        Err(e) => {
            println!("  {e}");
            return 1;
        }
    }
    match mono.available_races() {
        Ok(r) if r.is_empty() => {
            println!("  No tribes right now (not in a Battlegrounds game?). The reader works otherwise.");
            0
        }
        Ok(r) => {
            let names: Vec<String> = r
                .iter()
                .map(|id| match crate::services::minion_pool::Tribe::from_race_id(*id) {
                    Some(t) => t.name().to_string(),
                    None => format!("race {id}"),
                })
                .collect();
            println!("  Lobby tribes: {}", names.join(", "));
            0
        }
        Err(e) => {
            println!("  reading tribes: {e}");
            1
        }
    }
}

static STARTED: AtomicBool = AtomicBool::new(false);

/// Background thread: during a game, reads the lobby's tribes every few
/// seconds and hands them to the minion pool. `BGT_MEMORY=0` turns it off.
pub fn start() {
    if std::env::var("BGT_MEMORY").is_ok_and(|v| v == "0") || STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::Builder::new()
        .name("hs-memory".into())
        .spawn(|| {
            let mut mono: Option<(i32, Mono<ProcMemory>)> = None;
            let mut last_error = String::new();
            let mut last_races: Vec<i32> = Vec::new();
            loop {
                std::thread::sleep(Duration::from_secs(3));
                if !crate::services::minion_pool::live().in_game {
                    continue;
                }
                if mono.as_ref().is_some_and(|(pid, _)| std::fs::metadata(format!("/proc/{pid}")).is_err()) {
                    mono = None;
                }
                if mono.is_none() {
                    match attach() {
                        Ok(m) => {
                            info!("Memory: attached to Hearthstone (pid {})", m.0);
                            last_error.clear();
                            mono = Some(m);
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            if msg != last_error {
                                warn!("Memory: can't attach: {msg}");
                                last_error = msg;
                            }
                            // Permission problems don't fix themselves quickly.
                            if matches!(e, MemError::NoAccess(_)) {
                                std::thread::sleep(Duration::from_secs(60));
                            }
                            continue;
                        }
                    }
                }
                let Some((_, m)) = mono.as_mut() else { continue };
                match m.available_races() {
                    Ok(races) => {
                        if races != last_races {
                            info!("Memory: lobby races {:?}", races);
                            last_races = races.clone();
                        }
                        let tribes: Vec<_> = races
                            .iter()
                            .filter_map(|id| crate::services::minion_pool::Tribe::from_race_id(*id))
                            .filter(|t| *t != crate::services::minion_pool::Tribe::All)
                            .collect();
                        if !tribes.is_empty() {
                            crate::services::minion_pool::set_memory_tribes(tribes);
                        }
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        if msg != last_error {
                            warn!("Memory: reading tribes failed: {msg}");
                            last_error = msg;
                        }
                        // Re-attach next time (the game may have reloaded).
                        mono = None;
                    }
                }
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Sparse fake memory.
    #[derive(Default)]
    struct Fake {
        bytes: RefCell<HashMap<u64, u8>>,
    }
    impl Fake {
        fn put(&self, addr: u64, data: &[u8]) {
            let mut b = self.bytes.borrow_mut();
            for (i, v) in data.iter().enumerate() {
                b.insert(addr + i as u64, *v);
            }
        }
        fn p(&self, addr: u64, v: u64) {
            self.put(addr, &v.to_le_bytes());
        }
        fn i(&self, addr: u64, v: i32) {
            self.put(addr, &v.to_le_bytes());
        }
        fn s(&self, addr: u64, s: &str) {
            self.put(addr, s.as_bytes());
            self.put(addr + s.len() as u64, &[0]);
        }
    }
    impl Memory for Fake {
        fn read(&self, addr: u64, buf: &mut [u8]) -> io::Result<()> {
            let b = self.bytes.borrow();
            for (i, out) in buf.iter_mut().enumerate() {
                *out = *b.get(&(addr + i as u64)).unwrap_or(&0);
            }
            Ok(())
        }
    }
    impl Memory for std::rc::Rc<Fake> {
        fn read(&self, addr: u64, buf: &mut [u8]) -> io::Result<()> {
            (**self).read(addr, buf)
        }
    }

    #[test]
    fn reads_own_memory_through_proc() {
        static MARK: u64 = 0x1122_3344_5566_7788;
        let pid = std::process::id() as i32;
        let r = Reader { mem: ProcMemory::open(pid).unwrap() };
        assert_eq!(r.ptr(&MARK as *const u64 as u64).unwrap(), MARK);
    }

    /// Builds the Mono structures the reader walks and checks it finds the
    /// races list.
    #[test]
    fn walks_mono_to_available_races() {
        let m = std::rc::Rc::new(Fake::default());
        // PE module with one export.
        let base = 0x1000_0000;
        m.put(base, &[0x4d, 0x5a]);
        m.i(base + 0x3c, 0x80);
        m.i(base + 0x80, 0x4550);
        m.i(base + 0x80 + 24 + 112, 0x2000); // export dir RVA
        let ed = base + 0x2000;
        m.i(ed + 24, 1);
        m.i(ed + 28, 0x2100);
        m.i(ed + 32, 0x2200);
        m.i(ed + 36, 0x2300);
        m.i(base + 0x2100, 0x3000); // function RVA
        m.i(base + 0x2200, 0x2400); // name RVA
        m.s(base + 0x2400, "mono_get_root_domain");
        m.put(base + 0x2300, &0u16.to_le_bytes());
        // mov rax,[rip+disp]; disp points at 0x1000_5000
        let f = base + 0x3000;
        m.put(f, &[0x48, 0x8b, 0x05]);
        m.i(f + 3, (0x1000_5000u64 - (f + 7)) as i32);
        let domain = 0x2000_0000;
        m.p(0x1000_5000, domain);
        // Assembly list: mscorlib, then Assembly-CSharp.
        let (n1, n2, a1, a2, image) = (0x2100_0000, 0x2100_0100, 0x2200_0000, 0x2200_1000, 0x2300_0000);
        m.p(domain + off::DOMAIN_ASSEMBLIES, n1);
        m.p(n1, a1);
        m.p(n1 + 8, n2);
        m.p(n2, a2);
        m.p(a1 + off::ASSEMBLY_NAME, 0x2400_0000);
        m.s(0x2400_0000, "mscorlib");
        m.p(a2 + off::ASSEMBLY_NAME, 0x2400_0100);
        m.s(0x2400_0100, "Assembly-CSharp");
        m.p(a2 + off::ASSEMBLY_IMAGE, image);
        // Class cache with GameState and List`1 (chained in one bucket).
        let (table, gs_class, list_def, list_inst) = (0x2500_0000, 0x2600_0000, 0x2600_1000, 0x2600_2000);
        m.i(image + off::IMAGE_CLASS_CACHE + off::HASH_SIZE, 2);
        m.p(image + off::IMAGE_CLASS_CACHE + off::HASH_TABLE, table);
        m.p(table + 8, list_def);
        m.p(list_def + off::CLASS_NEXT_CACHE, gs_class);
        let name = |addr: u64, class: u64, n: &str| {
            m.p(class + off::CLASS_NAME, addr);
            m.s(addr, n);
        };
        name(0x2700_0000, gs_class, "GameState");
        name(0x2700_0100, list_def, "List`1");
        // GameState fields: static s_instance @0, instance races @0x40.
        let (gs_fields, ty_static, ty_inst) = (0x2800_0000, 0x2900_0000, 0x2900_0100);
        m.p(gs_class + off::CLASS_FIELDS, gs_fields);
        m.i(gs_class + off::CLASS_FIELD_COUNT, 2);
        m.i(ty_static + 8, TYPE_ATTR_STATIC as i32);
        m.i(ty_inst + 8, 0);
        let field = |at: u64, ty: u64, name_at: u64, n: &str, offset: i32| {
            m.p(at, ty);
            m.p(at + 8, name_at);
            m.s(name_at, n);
            m.i(at + 24, offset);
        };
        field(gs_fields, ty_static, 0x2a00_0000, "s_instance", 0);
        field(gs_fields + 32, ty_inst, 0x2a00_0100, "m_availableRacesInBattlegroundsExcludingAmalgam", 0x40);
        // Static data via runtime info -> vtable.
        let (info, vtable, statics) = (0x2b00_0000, 0x2b00_1000, 0x2b00_2000);
        m.p(gs_class + off::CLASS_RUNTIME_INFO, info);
        m.p(info + off::RUNTIME_INFO_VTABLES, vtable);
        m.i(gs_class + off::CLASS_VTABLE_SIZE, 3);
        m.p(vtable + off::VTABLE_STATIC_DATA + 3 * 8, statics);
        // GameState object, its class via vtable.
        let (gs_obj, gs_vt) = (0x3000_0000, 0x3000_1000);
        m.p(statics, gs_obj);
        m.p(gs_obj, gs_vt);
        m.p(gs_vt, gs_class);
        // List<TAG_RACE> object: generic instance -> definition with fields.
        let (list_obj, list_vt, gclass, list_fields, items) =
            (0x3100_0000, 0x3100_1000, 0x3100_2000, 0x3100_3000, 0x3100_4000);
        m.p(gs_obj + 0x40, list_obj);
        m.p(list_obj, list_vt);
        m.p(list_vt, list_inst);
        m.put(list_inst + off::CLASS_KIND, &[KIND_GINST]);
        m.p(list_inst + off::CLASS_GENERIC_CLASS, gclass);
        m.p(gclass, list_def);
        m.p(list_def + off::CLASS_FIELDS, list_fields);
        m.i(list_def + off::CLASS_FIELD_COUNT, 2);
        field(list_fields, ty_inst, 0x2a00_0200, "_items", 16);
        field(list_fields + 32, ty_inst, 0x2a00_0300, "_size", 24);
        m.p(list_obj + 16, items);
        m.i(list_obj + 24, 5);
        m.p(items + off::ARRAY_LENGTH, 8);
        for (i, race) in [14, 17, 20, 23, 126].iter().enumerate() {
            m.i(items + off::ARRAY_DATA + i as u64 * 4, *race);
        }

        m.i(ed + 12, 0x2500);
        m.s(base + 0x2500, "mono-2.0-bdwgc.dll");
        let r = Reader { mem: m.clone() };
        assert_eq!(pe_name(&r, base).unwrap(), "mono-2.0-bdwgc.dll");
        let fun = pe_export(&r, base, "mono_get_root_domain").unwrap();
        assert_eq!(fun, f);
        let mut mono = Mono::attach(m.clone(), fun).unwrap();
        assert_eq!(mono.image, image);
        assert_eq!(mono.available_races().unwrap(), vec![14, 17, 20, 23, 126]);
    }
}
