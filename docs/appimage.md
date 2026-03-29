# AppImage Distribution

## Overview

The battlegrounds-tracker can be packaged as an AppImage -- a single portable file that runs on most Linux distributions without installation.

The AppImage bundles:
- The release binary (compiled with LTO)
- All shared libraries (GTK4, gtk4-layer-shell, Cairo, GLib, Pango, etc.)
- ~94 shared libraries in total, ~44MB compressed

## Building the AppImage

### Prerequisites (build host only)

You need the full development environment:

**Arch Linux:**
```bash
sudo pacman -S gtk4 gtk4-layer-shell cairo glib2 libxcb xcb-util rust
```

**Ubuntu/Debian:**
```bash
sudo apt install libgtk-4-dev libgtk4-layer-shell-dev libcairo2-dev \
                 libglib2.0-dev libxcb1-dev curl file
```

### Build

```bash
./scripts/build-appimage.sh
```

This will:
1. Download `linuxdeploy` (if not cached) 
2. Compile `cargo build --release`
3. Create an AppDir with the binary, desktop file, and icon
4. Bundle all shared library dependencies via linuxdeploy
5. Set correct rpaths for all bundled libraries
6. Package everything into a squashfs-compressed AppImage

Output: `Battlegrounds_Tracker-x86_64.AppImage` (~44MB)

## Running the AppImage

### End User Instructions

```bash
# Download the AppImage
chmod +x Battlegrounds_Tracker-x86_64.AppImage
./Battlegrounds_Tracker-x86_64.AppImage
```

### Requirements (end user)

- **x86_64 Linux** with glibc (Ubuntu 22.04+, Fedora 38+, Arch, etc.)
- **Wayland compositor** with layer-shell support (KDE Plasma, GNOME, Sway, Hyprland)
- **XWayland** for Hearthstone window detection
- **FUSE** for mounting the AppImage (most distros include this by default)

If FUSE is not available:
```bash
# Extract and run directly
./Battlegrounds_Tracker-x86_64.AppImage --appimage-extract
./squashfs-root/AppRun
```

## Technical Notes

- The build script sets `NO_STRIP=1` because linuxdeploy's bundled `strip` is too old for modern `.relr.dyn` ELF sections. System libraries are already stripped by the distro package manager.
- The linuxdeploy GTK plugin is NOT used because it has GTK4 compatibility issues on some distros (expects a `gtk-4.0/modules/` directory that doesn't exist on Arch Linux). Libraries are bundled via linuxdeploy's standard dependency resolution instead.
- GTK4 runtime assets (GSettings schemas, pixbuf loaders, icon themes) are loaded from the host system. This means the target system needs basic GNOME/GTK runtime packages (not development packages).

## File Locations

When running (either as AppImage or native binary), the tracker uses these paths:

| What | Location |
|------|----------|
| Tracker logs | `~/bglnx-tracker/logs/tracker.log` |
| Config | `$XDG_CONFIG_HOME/battlegrounds-tracker/config.json` (default: `~/.config/battlegrounds-tracker/config.json`) |
| Screenshots | `$TMPDIR/battlegrounds-tracker/` (system temp directory) |
| Hearthstone Power.log | Auto-discovered from Bottles or Steam/Proton install paths |

All paths resolve via `$HOME` or XDG variables, so the AppImage works correctly regardless of launch directory.

## Known Limitations

- The AppImage relies on a few host-provided libraries that linuxdeploy blacklists (glibc, libX11, libxcb, libwayland-client, EGL/GL). These are too ABI-sensitive to bundle safely.
- Not tested on musl-based distributions (Alpine, Void musl).
- ARM architectures are not supported (x86_64 only).
