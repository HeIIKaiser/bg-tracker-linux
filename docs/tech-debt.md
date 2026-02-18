# Technical Debt & Architectural Audit

**Date:** February 15, 2026  
**Auditor:** Architecture Review  
**Codebase Version:** Post-Phase 3 (API Integration Complete)

---

## Executive Summary

**Overall Architecture Health: 7/10 - GOOD with room for improvement**

The codebase demonstrates solid Rust fundamentals with clean separation into `core`, `services`, `ui`, and `data` modules. The async channel-based communication between tokio (background processing) and GTK4 (main thread) is an excellent architectural choice. However, there are opportunities to improve scalability, reduce coupling, and strengthen error handling.

---

## Architecture Overview

```
┌─────────────────┐        async_channel        ┌─────────────────┐
│  Tokio Runtime  │  ─────────────────────────► │   GTK4 Main     │
│  (background    │       UiMessage enum        │   Loop          │
│   thread)       │                             │                 │
├─────────────────┤                             ├─────────────────┤
│ - LogWatcher    │                             │ - OverlayMgr    │
│ - LogParser     │                             │ - Panels        │
│ - GameState     │                             │ - ViewModels    │
│ - WindowDetect  │                             │                 │
└─────────────────┘                             └─────────────────┘
```

---

## Pillar 1: State Management & Concurrency

### Strengths

| Aspect | Implementation | Location |
|--------|----------------|----------|
| Thread communication | `async_channel` for tokio→GTK4 | `viewmodel.rs:207` |
| Simple state | Atomics (`AtomicU32`, `AtomicBool`) | `viewmodel.rs:111-113` |
| Complex state | `Arc<RwLock<>>` for read-heavy access | `main.rs:89` |
| State ownership | `GameState` owned by single thread | `main.rs:705` |

### Concerns

#### 1. Monolithic Event Handler (Medium Risk)

**Location:** `main.rs:784` - `handle_event()` function

**Problem:** The function has grown to ~400 lines with a massive match statement that:
- Directly mutates `GameState`
- Sends UI messages
- Contains game logic (phase detection, end-game detection)

**Impact:** Hard to test, hard to extend, violates single responsibility.

#### 2. Unbounded Channel (Low Risk)

**Location:** `viewmodel.rs:208`

```rust
pub fn create_ui_channel() -> (Sender<UiMessage>, Receiver<UiMessage>) {
    async_channel::unbounded()  // No backpressure
}
```

**Problem:** During rapid log parsing (catchup), thousands of messages could accumulate before GTK processes them.

**Impact:** Memory spikes during catchup, though not observed in practice.

### Deadlock Analysis

**Result: No deadlocks identified**

- `GameState` is owned entirely by the tokio thread (no shared mutable state)
- `HeroPickingViewModel` uses `RwLock` but all writes occur on GTK main thread
- Channel communication is unidirectional (tokio → GTK)

---

## Pillar 2: Coupling & Cohesion

### Strengths

| Module | Responsibility | Coupling Score |
|--------|----------------|----------------|
| `core/` | Domain logic (GameState, Entity, GameTag) | ✅ Low |
| `services/` | I/O (log parsing, window detection, API) | ✅ Low |
| `ui/` | GTK4 widgets and viewmodels | ⚠️ Medium |
| `data/` | Static data (card database) | ✅ Low |

### Critical Issue: UI Logic Leakage

**Location:** `main.rs:276-547` - GTK4 message handler

**Problem:** The `glib::spawn_future_local` closure contains:
1. All `UiMessage` variant handling
2. Hearthstone-specific game logic (game end detection)
3. Screenshot capture timing logic
4. Visibility state management (`hs_running`, `bg_active`)

**Example of leaked game logic (`main.rs:955-976`):**
```rust
// This game logic should NOT be in the UI layer
let game_in_progress = state.phase() == BgPhase::Recruit 
    || state.phase() == BgPhase::Combat;
let past_early_game = state.bg_turn() >= 5;
let is_eliminated = value >= 5 && past_early_game;
let is_winner = value == 1 && state.bg_turn() >= 5;
```

### UI Framework Portability Assessment

**Current portability score: 4/10 (moderate coupling)**

If switching from GTK4 to Egui/Ratatui:

| Component | Portable? | Notes |
|-----------|-----------|-------|
| `core/*` | ✅ Yes | No UI dependencies |
| `services/*` | ✅ Yes | No UI dependencies |
| `UiMessage` enum | ⚠️ Partial | Contains `WindowGeometry` |
| `viewmodel.rs` | ⚠️ Partial | Uses GTK-aware types |
| `panel.rs` | ❌ No | GTK4 widgets |
| `overlay.rs` | ❌ No | gtk4-layer-shell specific |
| `main.rs` | ❌ No | glib main loop integration |

---

## Pillar 3: Data Modeling

### Strengths

#### BgPhase Enum (Excellent)
```rust
// core/game_state.rs:9-24
pub enum BgPhase {
    None, Connecting, HeroSelection, Recruit, Combat, GameOver,
}

impl BgPhase {
    pub fn is_in_game(&self) -> bool {
        matches!(self, Self::HeroSelection | Self::Recruit | Self::Combat)
    }
}
```

#### GameTag with Unknown Variant (Good)
```rust
// core/game_tag.rs:14-75
pub enum GameTag {
    Zone, Health, Taunt, /* ... */
    Unknown(i32),  // Captures unrecognized tags
}
```

#### LoadingState Enum over Booleans (Good)
```rust
// ui/hero_picking_viewmodel.rs:130-141
pub enum LoadingState {
    Idle, Loading, Loaded, Error,
}
// Instead of: is_loading: bool, has_error: bool
```

### Concerns

#### 1. Flat LogEvent Enum (Scalability Risk)

**Location:** `services/log_parser.rs:38-106`

**Current:** 9 variants in one flat enum

**Problem:** As BG mechanics grow (trinkets, quests, anomalies), this will become unwieldy.

#### 2. Overloaded UiMessage Enum (Complexity Risk)

**Location:** `ui/viewmodel.rs:15-103`

**Current:** 23 variants mixing:
- Low-level events (`TurnChanged`)
- High-level commands (`CaptureOpponentBoard`)
- API responses (`HeroStatsLoaded`)
- Window lifecycle (`HearthstoneRunning`)

---

## Pillar 4: Error Handling & Resilience

### Strengths

| Feature | Implementation | Location |
|---------|----------------|----------|
| Log rotation | Detects truncation, resets position | `log_watcher.rs:358-362` |
| Mid-game recovery | Scans backward for CREATE_GAME | `log_watcher.rs:123-194` |
| Parse failures | Silent skip (correct behavior) | `log_parser.rs:202-208` |

### Concerns

#### 1. Panicking Code in Hot Paths (Medium Risk)

| File | Line | Code | Risk Level |
|------|------|------|------------|
| `main.rs` | 100-103 | `expect("Failed to create tokio runtime")` | Low (startup) |
| `main.rs` | 1021-1022 | `expect("bg_turn should never be negative")` | ⚠️ Medium |
| `log_parser.rs` | 245 | `expect("current_entity was Some")` | Low (guarded) |

#### 2. Fire-and-Forget API Errors (Low Risk)

**Location:** `main.rs:622-628`

```rust
if card_id_to_dbf_id.is_empty() {
    warn!("Could not resolve any hero card IDs...");
    let _ = tx.send(UiMessage::HeroStatsError { ... }).await;
    return;  // No retry
}
```

**Impact:** Hero stats silently fail if card DB isn't loaded.

---

## Prioritized Refactoring Recommendations

### Priority 1: Extract GameController (HIGH)

**Problem:** `main.rs` `handle_event()` is 400+ lines mixing game logic with UI.

**Solution:** Create UI-agnostic `GameController` that owns state and emits events.

**Proposed structure:**
```rust
// src/controller.rs
pub struct GameController {
    state: GameState,
}

impl GameController {
    /// Process log event, return UI-neutral state changes
    pub fn process_event(&mut self, event: LogEvent) -> Vec<StateChange> {
        // All game logic here
    }
}

pub enum StateChange {
    TurnAdvanced(u32),
    PhaseChanged(BgPhase),
    GameStarted,
    GameEnded { placement: Option<i32> },
    OpponentListUpdated(Vec<OpponentInfo>),
    HeroChoicesAvailable(Vec<HeroChoice>),
}
```

**Benefits:**
- Testable game logic without GTK
- Clear separation of concerns
- Easier to add new game mechanics
- Path to UI framework portability

**Effort:** ~4-6 hours

---

### ~~Priority 2: Add Bounded Channel~~ (COMPLETE - Feb 18 2026)

**Problem:** Unbounded channel has no backpressure.

**Solution Applied:**
```rust
// viewmodel.rs:210-220
pub fn create_ui_channel() -> (Sender<UiMessage>, Receiver<UiMessage>) {
    async_channel::bounded(1000)  // Backpressure when full
}
```

**Verification:** No deadlock risk - tokio thread uses `send_blocking()`, GTK main loop uses `recv().await`. When channel fills, tokio blocks until GTK processes messages.

---

### ~~Priority 3: Split UiMessage Enum~~ (COMPLETE - Feb 18 2026)

**Problem:** 23 variants in one enum, mixing concerns.

**Solution Applied:**
```rust
// ui/viewmodel.rs
pub enum UiCommand {
    Game(GameCommand),
    HeroPicking(HeroPickingCommand),
    Window(WindowCommand),
    Opponent(OpponentCommand),
    Session(SessionCommand),
}

pub enum GameCommand {
    TurnChanged(u32), Started { game_id: String }, Ended,
    HeroSelectionStarted, CombatStarted, RecruitStarted,
    CatchupComplete { turn: u32, is_game_active: bool, game_id: Option<String> },
}

pub enum HeroPickingCommand {
    ChoicesAvailable { choices: Vec<HeroChoice> },
    StatsLoaded { stats: Vec<(i32, HeroStatsDisplay)> },
    GuidesLoaded { guides: Vec<(i32, String)> },
    DbfIdsResolved { card_id_to_dbf_id: Vec<(String, i32)> },
    StatsError { message: String },
    Selected { entity_id: u32, card_id: String },
}

pub enum WindowCommand {
    HearthstoneRunning, HearthstoneStopped,
    GeometryChanged(WindowGeometry), GeometryLost,
}

pub enum OpponentCommand {
    ListUpdated { player_numbers: Vec<i32>, player_names: HashMap<i32, String> },
    HoverEnter { player_id: i32, cursor_x: i32, cursor_y: i32 }, HoverLeave,
    CaptureBoard { player_id: i32, turn: u32 },
}

pub enum SessionCommand {
    GameRecorded { placement: i32, hero_card_id: Option<String>, duration_secs: Option<u64> },
}

pub type UiMessage = UiCommand;  // Backward compatibility alias
```

**Verification:** All 283 tests passing, clippy clean. Nested enums are exported from `ui/mod.rs` and used in `main.rs` for message construction.

---

### Priority 4: Audit expect/unwrap Calls (MEDIUM)

**Problem:** Some panicking code in non-startup paths.

**Solution:** Replace with explicit error handling:
```rust
// Current (main.rs:1021)
let turn = u32::try_from(state.bg_turn())
    .expect("bg_turn should never be negative");

// Safer
let turn = state.bg_turn().max(0) as u32;
```

**Effort:** ~1 hour

---

### Priority 5: Add API Retry Logic (LOW)

**Problem:** API failures have no retry mechanism.

**Solution:** Add exponential backoff for HSReplay API calls.

**Effort:** ~2 hours

---

## Summary Table

| Issue | Severity | Effort | Phase to Address | Status |
|-------|----------|--------|------------------|--------|
| Extract GameController | High | 4-6h | Before Phase 4 | ✅ Done (Feb 15) |
| Bounded channel | Medium | 30m | Phase 4 | ✅ Done (Feb 18) |
| Split UiMessage | Medium | 2-3h | Phase 4 | ✅ Done (Feb 18) |
| Audit panics | Medium | 1h | Phase 4 | Pending |
| API retry logic | Low | 2h | Phase 5+ | Pending |
| Split LogEvent | Low | 2h | Phase 5+ | Pending |

---

## When to Address

### Before Phase 4 (Session Tracking)
- [x] Extract GameController - essential for database integration (Feb 15 2026)

### During Phase 4
- [x] Add bounded channel (Feb 18 2026)
- [x] Split UiMessage enum (Feb 18 2026)
- [ ] Audit expect/unwrap calls

### Before Phase 6 (Combat Simulator)
- [x] Split UiMessage enum - combat sim will add many new message types (Feb 18 2026)
- [ ] Split LogEvent enum - combat sim needs detailed entity tracking

---

## Conclusion

The architecture is **fundamentally sound** for MVP scope. The channel-based tokio↔GTK4 communication is the correct pattern. The main technical debt is the concentration of logic in `main.rs`, which should be extracted before adding more features.

**Recommended next step:** Extract `GameController` before starting Phase 4. This single refactor will:
1. Make game logic testable
2. Simplify main.rs by ~300 lines
3. Create a clean extension point for session tracking
4. Improve code organization for future maintainers
