# Open Issues

Tracking issues and tasks for the Battlegrounds Tracker Linux port.

## Critical Issues

### ~~1. Overlay Show/Hide Bug with gtk4-layer-shell~~ (RESOLVED)
**Status:** FIXED ✓ (Verified Feb 09 2026)  
**Priority:** HIGH  
**Description:** The overlay window failed to reliably show/hide when Hearthstone starts/stops.

**Original Symptom:**
- Overlay shows on first Hearthstone start ✓
- Overlay hides when Hearthstone stops ✓
- Overlay shows on second Hearthstone start ✓
- Overlay hides when Hearthstone stops again ✓
- Overlay **failed to show** on third+ Hearthstone start ✗

**Root Cause:**
GTK4 with gtk4-layer-shell has known issues when using `set_visible(true/false)` to toggle layer-shell window visibility. After hiding and showing multiple times, the Wayland surface fails to properly reappear. This is documented in:
- https://github.com/wmww/gtk4-layer-shell/issues/23 (segfault with set_visible)
- https://github.com/wmww/gtk4-layer-shell/issues/104 (remap issues)

**Fix Applied (Feb 09 2026):**
Implemented **destroy and recreate** strategy instead of toggling visibility:
- Created new `OverlayManager` struct that manages window lifecycle
- When hiding: `window.close()` destroys the window completely
- When showing: A fresh window is created with all layer-shell properties
- Uses a "child builder" pattern so panels can be recreated on each show

**Additional Fix:** GTK4 apps quit when all windows close. Added `Application::hold()` to keep the app alive when overlay is hidden.

**Files Modified:**
- `src/ui/overlay.rs` - Added `OverlayManager` with destroy/recreate strategy
- `src/ui/mod.rs` - Re-exported `OverlayManager`
- `src/main.rs` - Migrated from `OverlayWindow` to `OverlayManager`, added hold guard

**Technical Details:**
The `OverlayManager` uses `Rc<RefCell<>>` for interior mutability in GTK4's single-threaded context. A `child_builder` closure is stored and called each time `show()` creates a new window, ensuring panels are properly initialized.

**Verification:** Tested by starting/stopping Hearthstone 3+ times. Overlay reliably appears each time.

---

### ~~2. Turn Counter Off-By-One Bug~~ (RESOLVED)
**Status:** FIXED ✓  
**Description:** Turn counter was showing incorrect turn number (Turn 0 in first shop instead of Turn 1).

**Root Causes Found:**
1. `parse_value()` didn't handle STEP string values like `BEGIN_MULLIGAN` and `MAIN_READY` - they returned `0` instead of their proper numeric values
2. Turn increment logic was triggering in multiple places causing double-increments

**Fix Applied:**
1. Added all STEP enum values to `parse_value()` (`BEGIN_MULLIGAN` → 1, `MAIN_READY` → 5, etc.)
2. Simplified turn logic: Turn is set to 1 at game start (BEGIN_MULLIGAN), then increments only when entering recruit phase after combat (`BoardVisualState=1` from Combat phase)

**Files Modified:**
- `src/services/log_parser.rs` - Added Step enum parsing + unit test
- `src/main.rs` - Simplified phase/turn detection logic
- `tests/catchup_integration_test.rs` - Updated to match new logic

---

### 3. Available Races Detection
**Status:** Needs Design Decision  
**Description:** `BattlegroundsUtils.GetAvailableRaces()` in HDT requires memory reading which is not portable to Linux.  
**Impact:** Affects combat simulation accuracy and race-specific features.  
**Proposed Solutions:**
1. Manual user selection at game start
2. Infer from shop offerings during first few turns
3. Default to all races (less accurate simulations)

**Decision:** TBD - discuss with user before implementation

---

### 4. Overlay Appears on Wrong Monitor (Multi-Monitor)
**Status:** Observed, Low Priority  
**Priority:** LOW  
**Description:** On multi-monitor setups, the overlay sometimes appears on the secondary monitor instead of the primary/game monitor.

**Observation (Feb 09 2026):**
- During testing, overlay occasionally appeared on the 2nd screen
- Root cause not yet identified
- gtk4-layer-shell anchors to all edges but doesn't specify which monitor

**Potential Solutions:**
1. Use `set_monitor()` from gtk4-layer-shell to target specific monitor
2. Detect which monitor Hearthstone is running on and target that
3. Add user configuration for preferred monitor

**Decision:** Defer until core functionality is complete. May need user testing to understand the pattern.

---

### ~~7. Turn Counter One Turn Ahead~~ (NOT A BUG)
**Status:** Closed - Not reproducible  
**Priority:** N/A  
**Discovered:** Feb 10 2026  
**Closed:** Feb 10 2026  
**Description:** Initially reported as turn counter showing one turn ahead of actual game.

**Resolution:** Investigated logs and determined this was caused by a server/client sync issue during a reconnect scenario, not a bug in the tracker logic. The turn counting logic is correct.

---

### ~~8. Tracker Fails to Recover After Server Reconnect~~ (NOT A BUG)
**Status:** Closed - Expected behavior during server issues  
**Priority:** N/A  
**Discovered:** Feb 10 2026  
**Closed:** Feb 10 2026  
**Description:** Tracker showed "Turn: 0" after server crash and reconnect.

**Resolution:** This occurred during a server/client desync scenario. The log file state was corrupted/inconsistent due to the server issues, not a tracker bug. Normal gameplay without server issues works correctly.

---

## Technical Debt

### ~~6. Turn Counter Stays at 0 After Overlay Recreation~~ (RESOLVED)
**Status:** FIXED  
**Priority:** HIGH  
**Discovered:** Feb 10 2026  
**Fixed:** Feb 10 2026  
**Description:** Since the "pin overlay to window" feature was implemented, the turn counter always shows "Turn: 0" even during active games.

**Root Cause:**
The `OverlayManager` uses a **destroy and recreate** strategy for reliability with gtk4-layer-shell. When geometry changes, it calls `recreate_with_current_geometry()` which creates fresh panel widgets. The problem was that `TurnCounterPanel::new()` initialized the label with "Turn: 0" and the `update()` method was never called after panel creation.

**Fix Applied:**
Implemented a self-updating timer pattern in `TurnCounterPanel`:
1. Panel now initializes with the current turn from viewmodel (not hardcoded 0)
2. A `glib::timeout_add_local()` timer runs every 250ms to sync with viewmodel
3. Uses weak reference (`container.downgrade()`) to detect when widget is destroyed
4. Timer automatically stops when the panel is removed from widget tree

**Files Modified:**
- `src/ui/panels/turn_counter.rs` - Added periodic timer for viewmodel sync
- `src/main.rs` - Updated comment about panel update mechanism

**Technical Details:**
The timer pattern is robust because:
- Uses weak references to avoid preventing widget destruction
- Checks `parent().is_none()` as secondary destruction detection
- Only updates label when turn actually changes (avoids unnecessary redraws)
- Self-contained - no changes needed to OverlayManager or message handling

---

---

## Feature Requests / Future Tasks

### 9. Card Hover Preview in Guide Text
**Status:** Parked for Later  
**Priority:** LOW  
**Discovered:** Feb 13 2026  
**Description:** Hero guide text contains card references in format `[[Card Name||DBF_ID]]` (e.g., `[[Leeroy the Reckless||90425]]`). These should be visually distinguished and show a card image preview on hover.

**Current Behavior:**
- Card references shown as raw text including the markup syntax
- No visual indication that text refers to a card

**Desired Behavior:**
- Parse `[[Card Name||DBF_ID]]` syntax in guide text
- Display card name with visual highlight (underline, different color)
- On hover: show card image tooltip/popup
- Card images could be fetched from HearthstoneJSON or HSReplay CDN

**Implementation Notes:**
- Will need GTK4 markup or custom widget for inline card references
- Card image caching to avoid repeated fetches
- May need to use `GtkPopover` or similar for hover preview
- Consider touch/click alternative for accessibility

**Decision:** TBD - implement after core hero picker functionality is stable

---

### ~~5. Show Overlay Only in Battlegrounds Mode~~ (RESOLVED)
**Status:** FIXED ✓ (Verified Feb 14 2026)  
**Priority:** MEDIUM  
**Description:** Previously the overlay showed whenever the Hearthstone.exe process was running, including main menu and non-BG game modes.

**Fix Applied:**
Implemented two-flag visibility control in main.rs message handler:
- `hs_running`: Set when HearthstoneRunning received, cleared on HearthstoneStopped
- `bg_active`: Set on GameStarted or CatchupComplete (if game active), cleared on GameEnded

Overlay only shows when BOTH flags are true.

**Additional Fix (Feb 14 2026):**
Window geometry wasn't being applied when overlay was shown because:
1. GeometryChanged events were ignored when overlay was hidden
2. show() called show_with_geometry(None), resetting stored geometry

Fixed by:
1. Always storing geometry in update_geometry(), even when overlay is hidden
2. Changed show() to use stored geometry: `show_with_geometry(self.inner.borrow().geometry)`

**Bug Fix for Stale Game Detection:**
When Hearthstone restarts, the log watcher would find the old game and report it as active. Fixed by setting `BgPhase::GameOver` when `PlayerLeaderboardPlace` is set, so finished games don't appear active during catchup.

**Files Modified:**
- `src/main.rs` - Added hs_running/bg_active state tracking, GameStarted/GameEnded/CatchupComplete handlers, set GameOver phase on placement
- `src/ui/overlay.rs` - show() now uses stored geometry instead of resetting to None

**Verification:** Tested: overlay hidden in menu, shows during BG game, hides on game end, positions correctly over Hearthstone window

---

### Documentation (Pre-Implementation)
- [ ] `docs/architecture/components.md` - Detailed component breakdown
- [ ] `docs/architecture/data-flow.md` - Data flow diagrams
- [ ] `docs/implementation/roadmap.md` - Development phases
- [ ] `docs/specifications/log-format.md` - Power.log spec
- [ ] `docs/specifications/entity-system.md` - Entity/tag system
- [ ] `docs/reference/hdt-file-map.md` - Key HDT files reference

### Implementation Phases (Future)
- [ ] Phase 1: Log parsing + basic game state
- [ ] Phase 2: GTK4 overlays with gtk4-layer-shell
- [ ] Phase 3: HSReplay API integration
- [ ] Phase 4: Session tracking
- [ ] Phase 5-6: Bob's Buddy combat simulator
- [ ] Phase 7: Polish and advanced features

---

## Active Issues (Opponent Board Screenshot Feature)

### ~~10. Hero Picker and Opponent List Panel Overlap~~ (RESOLVED)
**Status:** FIXED ✓  
**Priority:** MEDIUM  
**Discovered:** Feb 15 2026  
**Fixed:** Feb 15 2026  
**Description:** At game start, the Hero Picker panel and Opponent List panel both appeared in the same area (top-left of the overlay).

**Root Cause:**
Both panels were positioned on the left side of the screen with overlapping anchors.

**Fixes Applied:**
1. **Moved opponent list to right side:** Changed layer-shell anchors from `Left` to `Right` in `OpponentListWindow`
2. **Screenshot popup positioning:** Popup now centers horizontally over the game window (using stored game geometry) and positions 10px from the top
3. **Popup window resized:** Increased from 400x250 to 1616x500 to properly fit 1600x450 screenshots

**Files Modified:**
- `src/ui/panels/opponent_list.rs` - Changed anchoring to right side, added game geometry storage, updated popup positioning
- `src/ui/panels/opponent_board_popup.rs` - Increased window and picture size

**Verification:** User confirmed panels no longer overlap - opponent list appears on right, hero picker on left

---

### ~~11. Screenshots Captured but Popup Shows "No Screenshot Available"~~ (RESOLVED)
**Status:** FIXED ✓  
**Priority:** HIGH  
**Discovered:** Feb 15 2026  
**Fixed:** Feb 15 2026  
**Description:** Screenshots are being saved to `/tmp/bg_screenshots_*` folders during combat, but when hovering over opponents in the list, the popup displays "No screenshot available" instead of the captured image.

**Root Cause:**
Player ID mismatch between screenshot capture and opponent list lookup:
- Screenshots were captured using `NextOpponentPlayerId` which returns values 1-8 (actual player numbers)
- Opponent list was using hero entity IDs (like 218, 125, 110) as `player_number`
- The code incorrectly set `player_number = entity_id` for opponents created from `PlayerLeaderboardPlace` tag
- Hero entities have a `PLAYER_ID` tag that contains the actual player number (1-8)

**Fixes Applied:**
1. Added `opponent_list.update_screenshot()` call after screenshot save (main.rs:467)
2. Modified `update_opponents()` to preserve screenshot paths when updating (opponent_list.rs:170-200)
3. Added handler for `GameTag::PlayerId` in TagChange to fix player_number mapping (main.rs:1098-1116)
4. Extract and use PLAYER_ID tag in FullEntity when creating placeholder players (main.rs:1165-1170, 1187-1192)

**Files Modified:**
- `src/main.rs` - Screenshot update call, PLAYER_ID handling
- `src/ui/panels/opponent_list.rs` - Preserve screenshot paths during updates

**Verification:** User confirmed screenshots now display correctly when hovering over opponents.

---

### ~~15. Opponent List Shows Duplicate Entries~~ (RESOLVED)
**Status:** FIXED ✓  
**Priority:** HIGH  
**Discovered:** Feb 15 2026  
**Fixed:** Feb 15 2026  
**Description:** The opponent list showed duplicate entries - the same player appearing multiple times (e.g., "Reno Jackson" at positions #1, #8, #11). Up to 16 entries were displayed when there should be max 7.

**Root Cause:**
Player data comes from two different sources that weren't being properly merged:
1. `LogEvent::Player` - creates entries with `player_number` 1-10 but NO `hero_entity_id`
2. `PlayerLeaderboardPlace` tag - creates entries WITH `hero_entity_id` but initially wrong `player_number` (set to entity_id like 152, 182)

When `PLAYER_ID` tag arrives later, it fixes the second entry's `player_number` to the correct 1-8 value, but now there are TWO separate `BgPlayer` entries with the same `player_number`.

The initial fix attempted to merge by `player_number` in `add_player()`, but this didn't work because the entries were created with different player numbers initially.

**Fixes Applied:**
1. Rewrote `add_player()` to merge by `hero_entity_id` first (most reliable identifier), then by valid `player_number` (1-8)
2. Added `merge_player()` helper that prefers valid player_number (1-8) over entity_id-based numbers
3. Modified `opponent_player_numbers_by_leaderboard()` to deduplicate at query time using HashMap, keeping entries with `hero_entity_id` set
4. Added `opponent_names()` method for deduplicated player name lookup
5. Updated main.rs to use `opponent_names()` instead of iterating all players

**Files Modified:**
- `src/core/game_state.rs` - Rewrote `add_player()`, added `merge_player()`, `opponent_names()`, updated `opponent_player_numbers_by_leaderboard()`
- `src/main.rs` - Use `opponent_names()` for deduplicated names

**Verification:** User confirmed opponent list now shows max 7 unique entries with no duplicates.

---

### 12. New Temp Folder Created on Each Restart
**Status:** Open  
**Priority:** LOW  
**Discovered:** Feb 15 2026  
**Description:** `ScreenshotStorage` creates a new temporary folder each time the tracker starts, meaning screenshots cannot be recovered after a crash or restart.

**Current Behavior:**
- Each tracker start creates `/tmp/bg_screenshots_<timestamp>/`
- Previous screenshots are not accessible
- If tracker crashes mid-game, board history is lost

**Proposed Solutions:**
1. Use a consistent folder per game (based on game ID from log)
2. Check for existing screenshots on startup
3. Implement persistent storage outside /tmp
4. Add cleanup on normal game end, preserve on crash

**Files Affected:**
- `src/services/screen_capture.rs` - ScreenshotStorage::new()

---

### ~~13. Overlay Vanished After Some Time~~ (RESOLVED)
**Status:** FIXED ✓  
**Priority:** MEDIUM  
**Discovered:** Feb 15 2026  
**Fixed:** Feb 15 2026  
**Description:** During testing, the overlay (including turn counter and opponent list) vanished after some time of gameplay.

**Root Cause:**
False positive game-end detection. The `PlayerLeaderboardPlace` tag was being set to 5+ during early-game position shuffling (turn 4), which incorrectly triggered elimination detection and set the phase to `GameOver`.

The previous threshold (`past_early_game >= 2`) was too low - leaderboard positions shuffle frequently in early turns before any real eliminations occur.

**Fixes Applied:**
1. **Increased early-game threshold:** Changed elimination detection from `bg_turn >= 2` to `bg_turn >= 5`. Real eliminations rarely happen before turn 5-6.

2. **Added GameOver recovery mechanism:** If `BoardVisualState=1` (shop phase) is received while phase is `GameOver`, the tracker now recognizes the game is still active and recovers:
   - Logs a warning for debugging
   - Resets phase to `Recruit`
   - Re-sends `GameStarted` to show the overlay again

**Files Modified:**
- `src/main.rs` - Elimination detection threshold and GameOver recovery logic

---

### 14. Screenshot Popup Should Scale Based on Game Window Size
**Status:** Open - Future Enhancement  
**Priority:** LOW  
**Discovered:** Feb 15 2026  
**Description:** The screenshot popup currently uses fixed dimensions (1616x500 window, 1600x450 picture) which works for 1080p but won't adapt to different game window sizes.

**Current Behavior:**
- Popup window: 1616x500 fixed
- Picture widget: 1600x450 fixed
- Works well at 1920x1080 game resolution
- May not fit smaller resolutions or ultra-wide monitors

**Desired Behavior:**
- Popup should scale proportionally based on game window dimensions
- Screenshot should maintain aspect ratio while fitting available space
- Should work correctly at common resolutions: 720p, 1080p, 1440p, 4K

**Proposed Solution:**
1. Pass game geometry to `OpponentBoardPopup::show()` or store it in the popup struct
2. Calculate popup size as percentage of game window (e.g., 80% width)
3. Scale picture widget dynamically based on calculated size
4. Ensure screenshot maintains 1600:450 (32:9) aspect ratio

**Files Affected:**
- `src/ui/panels/opponent_board_popup.rs` - Dynamic sizing in new() and show()
- `src/ui/panels/opponent_list.rs` - Pass game geometry to popup

---

## Blocked Items

*(None currently)*

---

## Notes

- User explicitly requested: **NO implementation until all documentation is complete**
- Must get user approval before starting any Rust code
- Follow rules from AGENTS.md: implement step by step, one feature at a time
