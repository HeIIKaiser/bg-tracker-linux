# Open Issues

Tracking issues and tasks for the Battlegrounds Tracker Linux port.

## Critical Issues

### ~~1. Turn Counter Off-By-One Bug~~ (RESOLVED)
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

---

### 2. Available Races Detection
**Status:** Needs Design Decision  
**Description:** `BattlegroundsUtils.GetAvailableRaces()` in HDT requires memory reading which is not portable to Linux.  
**Impact:** Affects combat simulation accuracy and race-specific features.  
**Proposed Solutions:**
1. Manual user selection at game start
2. Infer from shop offerings during first few turns
3. Default to all races (less accurate simulations)

**Decision:** TBD - discuss with user before implementation

---

## Technical Debt

*(None yet - project not started)*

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
