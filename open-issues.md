# Open Issues

Tracking issues and tasks for the Battlegrounds Tracker Linux port.

## Critical Issues

### 1. Turn Counter Off-By-One Bug
**Status:** Awaiting Testing  
**Description:** Turn counter shows incorrect turn number. User reports:
- First shopping phase shows Turn 0 (should be Turn 1)
- First combat phase switches to Turn 1 (should still show Turn 1)
- Second shopping phase shows Turn 1 (should be Turn 2)

**Root Cause:** Under investigation. Enhanced debug logging has been added to track:
- `Step` tag changes and phase transitions
- `CurrentPlayer` changes and when they trigger turn increments
- `BoardVisualState` changes and phase detection

**Next Steps:** User needs to test with enhanced logging and share console output to identify where the turn increment logic is failing.

**Files Modified:** `src/main.rs` (added diagnostic logging around phase transitions)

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
