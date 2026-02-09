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

## Technical Debt

*(None yet)*

---

## Feature Requests / Future Tasks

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
