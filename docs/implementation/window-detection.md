# Window Detection Module

This document describes the window detection feature implemented in Phase 2.5.

## Overview

The window detection module monitors for the Hearthstone process and automatically shows/hides the overlay based on whether the game is running. This prevents the overlay from being displayed when Hearthstone is not active.

## Implementation

### Location

`src/services/window_detector.rs`

### Key Types

- **`HearthstoneState`** - Enum with `Running` and `Stopped` variants representing the current process state
- **`WindowDetectorEvent`** - Events emitted on state changes: `HearthstoneRunning` and `HearthstoneStopped`
- **`WindowDetector`** - The main service that polls for the Hearthstone process

### Detection Strategy

Hearthstone runs via Wine/Proton on Linux. The detector scans `/proc/*/cmdline` for processes containing `Hearthstone.exe` (case-insensitive).

Example cmdline for Hearthstone running via Bottles:
```
C:\Program Files (x86)\Hearthstone\Hearthstone.exe -launch -uid hs_beta
```

### Polling Behavior

- **Interval**: 2 seconds (configurable via `WindowDetector::with_interval()`)
- **Initial state**: Checked immediately on startup
- **Events**: Only emitted when state changes (Running → Stopped or Stopped → Running)

### Integration

The window detector runs on the tokio runtime and forwards events to the GTK4 main loop via `async-channel`:

```
tokio runtime                     GTK4 main loop
─────────────────                 ──────────────────
WindowDetector                    glib::spawn_future_local
  │                                   │
  └─→ WindowDetectorEvent ──────→ UiMessage::HearthstoneRunning
                                  UiMessage::HearthstoneStopped
                                      │
                                      └─→ overlay.show() / overlay.hide()
```

### UI Behavior

- Overlay **starts hidden** until Hearthstone is detected
- When Hearthstone starts: overlay is shown
- When Hearthstone stops: overlay is hidden
- The overlay is shown/hidden (not destroyed) to preserve state

## API

```rust
// Create detector with default 2-second interval
let detector = WindowDetector::new();

// Or with custom interval
let detector = WindowDetector::with_interval(Duration::from_secs(5));

// Start watching (spawns background task)
let rx: Receiver<WindowDetectorEvent> = detector.watch();

// Receive events
while let Ok(event) = rx.recv().await {
    match event {
        WindowDetectorEvent::HearthstoneRunning => { /* show overlay */ }
        WindowDetectorEvent::HearthstoneStopped => { /* hide overlay */ }
    }
}
```

## Testing

Unit tests use a mock `/proc` filesystem created with `tempfile::TempDir`:

- `test_is_hearthstone_running_returns_true_when_process_found` - Detects Hearthstone.exe in cmdline
- `test_is_hearthstone_running_returns_false_when_no_process` - Returns false for other processes
- `test_is_hearthstone_running_case_insensitive` - Handles different cases (HEARTHSTONE.EXE)
- `test_is_hearthstone_running_skips_non_numeric_dirs` - Ignores non-PID directories like `/proc/self`

## Limitations

- Only detects process presence, not window focus
- Polling introduces up to 2 seconds of latency for state changes
- Cannot distinguish between multiple Hearthstone instances (rare edge case)

## Future Improvements

- **Focus detection**: Only show overlay when Hearthstone window is focused (requires Wayland compositor integration or X11 window tracking)
- **Config option**: Allow users to disable auto-hide behavior
- **Faster detection**: Use inotify on `/proc` for immediate process detection (more complex)
