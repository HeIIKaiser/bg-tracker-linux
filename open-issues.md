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

### 5. Show Overlay Only in Battlegrounds Mode
**Status:** Parked for Later  
**Priority:** MEDIUM  
**Description:** Currently the overlay shows whenever the Hearthstone.exe process is running. This includes main menu, collection manager, and all game modes (Standard, Wild, Arena, etc.). Since this is a Battlegrounds-specific tracker, the overlay should only appear when playing Battlegrounds.

**Current Behavior:**
- Overlay shows when Hearthstone process detected
- Overlay hides when Hearthstone process stops

**Desired Behavior:**
- Overlay hidden until BG game/mode is detected
- Show during hero selection, recruit, and combat phases
- Hide when returning to main menu or playing other modes

**Implementation Options:**
1. **BG Game Only:** Show when `is_battlegrounds = true` in GameState (misses hero selection)
2. **BG Mode Entry:** Detect when player enters BG mode from menu (requires additional log parsing)
3. **Hybrid:** Show on BG game start, keep showing until explicitly leaving BG mode

**Technical Notes:**
- `GameState::is_battlegrounds` flag exists and is set during game parsing
- May need to parse additional log events to detect BG mode entry before game starts
- Consider: what happens when player quits mid-game vs finishing?

**Decision:** TBD - implement after core overlay functionality is complete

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

## Blocked Items

*(None currently)*

---

## Notes

- User explicitly requested: **NO implementation until all documentation is complete**
- Must get user approval before starting any Rust code
- Follow rules from AGENTS.md: implement step by step, one feature at a time
