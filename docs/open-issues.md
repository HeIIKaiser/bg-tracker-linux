# Open Issues (Bugs)

Tracking bugs and issues requiring investigation for the Battlegrounds Tracker Linux port.

---

## Active Bugs

### 16. Hero Names Not Resolving Correctly - "Player X" Issue
**Status:** Open  
**Priority:** MEDIUM  
**Discovered:** Feb 16 2026  
**Description:** Sometimes hero names in the opponent list are not resolved correctly and display as "Player X" (where X is a number between 1 and 15). In one particularly bad game, only "Player 9" was shown in the entire opponent list, making it impossible to identify who was played against.

**Observed Behavior:**
- Almost every game has at least one hero showing as "Player X" instead of actual hero name
- Numbers observed range from 1 to 15 (higher than the 8 players in a BG match)
- In worst case, ALL opponents showed as "Player X" variants
- User cannot identify their opponents, degrading the usefulness of the opponent list

**Potential Root Causes to Investigate:**
1. Hero entity creation timing vs name resolution
2. Race condition between Player event and hero entity data
3. Fallback to player_number when hero name lookup fails
4. Player numbers > 8 suggest entity IDs might be leaking into display

**Files to Investigate:**
- `src/core/game_state.rs` - Player/opponent name resolution
- `src/main.rs` - Player event handling
- `src/ui/panels/opponent_list.rs` - Display logic

---

### 3. Available Races Detection
**Status:** Needs Design Decision  
**Priority:** MEDIUM  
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

## Resolved Bugs

### ~~1. Overlay Show/Hide Bug with gtk4-layer-shell~~ (RESOLVED)
**Status:** FIXED  
**Priority:** HIGH  
**Description:** The overlay window failed to reliably show/hide when Hearthstone starts/stops.

**Original Symptom:**
- Overlay shows on first Hearthstone start
- Overlay hides when Hearthstone stops
- Overlay shows on second Hearthstone start
- Overlay hides when Hearthstone stops again
- Overlay **failed to show** on third+ Hearthstone start

**Root Cause:**
GTK4 with gtk4-layer-shell has known issues when using `set_visible(true/false)` to toggle layer-shell window visibility. After hiding and showing multiple times, the Wayland surface fails to properly reappear.

**Fix Applied (Feb 09 2026):**
Implemented **destroy and recreate** strategy instead of toggling visibility.

---

### ~~2. Turn Counter Off-By-One Bug~~ (RESOLVED)
**Status:** FIXED  
**Description:** Turn counter was showing incorrect turn number (Turn 0 in first shop instead of Turn 1).

**Root Causes Found:**
1. `parse_value()` didn't handle STEP string values like `BEGIN_MULLIGAN` and `MAIN_READY`
2. Turn increment logic was triggering in multiple places causing double-increments

**Fix Applied:**
Added all STEP enum values to `parse_value()`, simplified turn logic.

---

### ~~7. Turn Counter One Turn Ahead~~ (NOT A BUG)
**Status:** Closed - Not reproducible  
**Description:** Initially reported as turn counter showing one turn ahead of actual game.
**Resolution:** Caused by server/client sync issue during a reconnect scenario, not a tracker bug.

---

### ~~8. Tracker Fails to Recover After Server Reconnect~~ (NOT A BUG)
**Status:** Closed - Expected behavior during server issues  
**Description:** Tracker showed "Turn: 0" after server crash and reconnect.
**Resolution:** Log file state was corrupted due to server issues, not a tracker bug.

---

### ~~10. Hero Picker and Opponent List Panel Overlap~~ (RESOLVED)
**Status:** FIXED  
**Priority:** MEDIUM  
**Discovered:** Feb 15 2026  
**Description:** At game start, the Hero Picker panel and Opponent List panel both appeared in the same area.
**Fix:** Moved opponent list to right side, changed layer-shell anchors.

---

### ~~11. Screenshots Captured but Popup Shows "No Screenshot Available"~~ (RESOLVED)
**Status:** FIXED  
**Priority:** HIGH  
**Discovered:** Feb 15 2026  
**Description:** Screenshots being saved but popup displayed "No screenshot available".
**Root Cause:** Player ID mismatch between screenshot capture and opponent list lookup.

---

### ~~13. Overlay Vanished After Some Time~~ (RESOLVED)
**Status:** FIXED  
**Priority:** MEDIUM  
**Discovered:** Feb 15 2026  
**Description:** Overlay (turn counter, opponent list) vanished during gameplay.
**Root Cause:** False positive game-end detection from early leaderboard shuffling.

---

### ~~15. Opponent List Shows Duplicate Entries~~ (RESOLVED)
**Status:** FIXED  
**Priority:** HIGH  
**Discovered:** Feb 15 2026  
**Description:** Same player appearing multiple times in opponent list (up to 16 entries).
**Root Cause:** Player data from two sources not being properly merged.

---

## Notes

- Bug numbers are preserved from original tracking for cross-reference
- See `features.md` for feature requests
- See `improvements.md` for enhancement ideas
