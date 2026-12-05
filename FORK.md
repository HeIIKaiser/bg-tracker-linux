# bg-tracker-linux (MMR fork)

Fork of [steffektif/battlegrounds-tracker-linux](https://codeberg.org/steffektif/battlegrounds-tracker-linux)
(MIT). Everything upstream does still works; this fork adds:

- **MMR on hover.** Rest the cursor on an opponent's portrait for a moment and a badge
  appears next to it with their name and Battlegrounds rating, like HDT's MMR addon.
  The name is read from the in-game tooltip with OCR (tesseract, bundled in the
  AppImage) and looked up on Blizzard's public leaderboard, which only lists players
  at 8,000+. Everyone else shows as "under 8,000".
  The tooltip is copied straight out of the game window over X11, not with a
  desktop screenshot, so GNOME doesn't flash the screen.
- **Lobby MMR box.** Everyone you've hovered this game, sorted by rating, with
  their leaderboard rank, on the right side of the game. Clears when a new
  game starts.
- **Overlay on GNOME.** GNOME has no wlr-layer-shell, so the panels used to land as
  ordinary windows on whatever monitor GNOME chose. On GNOME the UI now runs under
  XWayland (like the game) and places its own override-redirect windows above the
  game. KDE, Sway and Hyprland keep using layer-shell.
- **Generic x86-64 builds.** `scripts/build-appimage.sh` builds with
  `-C target-cpu=x86-64`, so the AppImage runs on any 64-bit CPU.
- **Lutris prefixes.** Logs under `~/Games/<prefix>/drive_c/Program Files (x86)/Hearthstone/Logs`
  are found automatically.

## Settings (environment variables)

| Variable | Default | Meaning |
|---|---|---|
| `BGT_OVERLAY` | auto | `x11` or `layer-shell` to override the GNOME detection |
| `BGT_MMR` | on | `0` turns the MMR badge off |
| `BGT_REGIONS` | `EU,US,AP` | Leaderboard regions to load, first wins when names collide |
| `BGT_MMR_DEBUG` | on | `0` stops saving OCR crops to `~/bglnx-tracker/mmr-debug/` |
| `BGT_TESSERACT` | bundled | Path to a different `tesseract` binary |

## Layout calibration

Portrait and tooltip positions are in `src/services/mmr.rs`, measured on a
3840×2160 client and expressed at 1080p. They scale with window height, with the
board centered at 16:9 on wider windows.
