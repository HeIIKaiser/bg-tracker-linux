# Data Flow

This document details the data flow through the Battlegrounds Tracker application, from log file events to UI updates.

## Overview

The application follows a unidirectional data flow pattern:

```
Power.log → Parser → State Manager → ViewModels → UI
                ↓
           API Clients → ViewModels
```

## Primary Data Flows

### 1. Log Parsing Flow

This is the core data flow that drives all game state updates.

```
┌─────────────────────────────────────────────────────────────────────┐
│                      LOG PARSING FLOW                                │
├─────────────────────────────────────────────────────────────────────┤
│                                                                      │
│  ~/.steam/.../Hearthstone/Logs/Power.log                            │
│                     │                                                │
│                     │ (file changes)                                 │
│                     ▼                                                │
│  ┌────────────────────────────────────┐                             │
│  │         LogWatcherService          │                             │
│  │  ┌──────────────────────────────┐  │                             │
│  │  │  notify::RecommendedWatcher  │  │ Uses inotify on Linux       │
│  │  │  (file system events)        │  │                             │
│  │  └──────────────────────────────┘  │                             │
│  │                 │                   │                             │
│  │                 │ Read new bytes    │                             │
│  │                 ▼                   │                             │
│  │  ┌──────────────────────────────┐  │                             │
│  │  │  Line Buffer                 │  │ Handle partial lines        │
│  │  │  (accumulate until newline)  │  │                             │
│  │  └──────────────────────────────┘  │                             │
│  └─────────────────┬──────────────────┘                             │
│                    │                                                 │
│                    │ mpsc::channel<String>                          │
│                    │ (complete log lines)                            │
│                    ▼                                                 │
│  ┌────────────────────────────────────┐                             │
│  │           LogParser                │                             │
│  │  ┌──────────────────────────────┐  │                             │
│  │  │  Pattern Matching            │  │                             │
│  │  │  - TIMESTAMP regex           │  │                             │
│  │  │  - CREATE_GAME regex         │  │                             │
│  │  │  - TAG_CHANGE regex          │  │                             │
│  │  │  - FULL_ENTITY regex         │  │                             │
│  │  │  - ...                       │  │                             │
│  │  └──────────────────────────────┘  │                             │
│  │                 │                   │                             │
│  │                 │ Match + Extract   │                             │
│  │                 ▼                   │                             │
│  │  ┌──────────────────────────────┐  │                             │
│  │  │  Multi-line State Machine    │  │ Handle BLOCK_START/END      │
│  │  │  - Block tracking            │  │ Aggregate entity tags       │
│  │  │  - Entity accumulation       │  │                             │
│  │  └──────────────────────────────┘  │                             │
│  └─────────────────┬──────────────────┘                             │
│                    │                                                 │
│                    │ LogEvent enum                                   │
│                    │ (CreateGame, TagChange, etc.)                   │
│                    ▼                                                 │
│  ┌────────────────────────────────────┐                             │
│  │       GameStateManager             │                             │
│  │  ┌──────────────────────────────┐  │                             │
│  │  │  Event Handler               │  │                             │
│  │  │  match event {               │  │                             │
│  │  │    CreateGame => ...         │  │                             │
│  │  │    TagChange => ...          │  │                             │
│  │  │    ...                       │  │                             │
│  │  │  }                           │  │                             │
│  │  └──────────────────────────────┘  │                             │
│  │                 │                   │                             │
│  │                 ▼                   │                             │
│  │  ┌──────────────────────────────┐  │                             │
│  │  │  State Updates               │  │                             │
│  │  │  - EntityManager.set_tag()   │  │                             │
│  │  │  - GameState.phase = ...     │  │                             │
│  │  │  - Player.health = ...       │  │                             │
│  │  └──────────────────────────────┘  │                             │
│  └─────────────────┬──────────────────┘                             │
│                    │                                                 │
│                    │ broadcast::channel<GameEvent>                   │
│                    │ (higher-level events)                           │
│                    ▼                                                 │
│  ┌────────────────────────────────────┐                             │
│  │         Event Subscribers          │                             │
│  │  - ViewModels                      │                             │
│  │  - Session Tracker                 │                             │
│  │  - Replay Recorder                 │                             │
│  └────────────────────────────────────┘                             │
│                                                                      │
└─────────────────────────────────────────────────────────────────────┘
```

### 2. Game Event Types

```rust
/// High-level events published by GameStateManager
pub enum GameEvent {
    // Game lifecycle
    GameStarted {
        game_type: GameType,
        player_name: String,
    },
    GameEnded {
        placement: Option<i32>,
        mmr_change: Option<i32>,
    },
    
    // Phase transitions (BG-specific)
    HeroSelectionStarted {
        hero_choices: Vec<CardId>,
    },
    HeroSelected {
        hero_card_id: CardId,
    },
    RecruitPhaseStarted {
        turn: u32,
    },
    CombatPhaseStarted {
        turn: u32,
        opponent_name: String,
    },
    
    // Board state
    BoardUpdated {
        player_board: Vec<EntityId>,
        hand: Vec<EntityId>,
    },
    OpponentBoardRevealed {
        opponent_board: Vec<EntityId>,
    },
    
    // Quest/Trinket selection
    QuestChoicesOffered {
        quests: Vec<QuestChoice>,
    },
    TrinketChoicesOffered {
        trinkets: Vec<CardId>,
        slot: TrinketSlot,
    },
    
    // Combat
    CombatSetup {
        combat_info: CombatInfo,
    },
    CombatResult {
        damage_dealt: i32,
        damage_taken: i32,
    },
    
    // Player state
    PlayerHealthChanged {
        player_id: EntityId,
        new_health: i32,
    },
    TavernTierChanged {
        new_tier: i32,
    },
}
```

### 3. API Integration Flow

Hero picking stats flow when entering hero selection:

```
┌─────────────────────────────────────────────────────────────────────┐
│                    HERO PICKING API FLOW                             │
├─────────────────────────────────────────────────────────────────────┤
│                                                                      │
│  GameEvent::HeroSelectionStarted                                    │
│           │                                                          │
│           │ broadcast channel                                        │
│           ▼                                                          │
│  ┌────────────────────────────────────┐                             │
│  │    HeroPickingViewModel            │                             │
│  │    (receives event)                │                             │
│  │           │                        │                             │
│  │           │ Extract hero choices   │                             │
│  │           ▼                        │                             │
│  │    ┌─────────────────────────┐    │                             │
│  │    │ Set is_loading = true   │    │                             │
│  │    │ Set is_visible = true   │    │                             │
│  │    │ Notify UI               │    │                             │
│  │    └─────────────────────────┘    │                             │
│  └─────────────────┬──────────────────┘                             │
│                    │                                                 │
│                    │ async request                                   │
│                    ▼                                                 │
│  ┌────────────────────────────────────┐                             │
│  │         Tier7Client                │                             │
│  │  ┌──────────────────────────────┐  │                             │
│  │  │  Build request               │  │                             │
│  │  │  - MMR range from config     │  │                             │
│  │  │  - Available races*          │  │                             │
│  │  │  - Language                  │  │                             │
│  │  └──────────────────────────────┘  │                             │
│  │                 │                   │                             │
│  │                 │ HTTP GET          │                             │
│  │                 ▼                   │                             │
│  │  ┌──────────────────────────────┐  │                             │
│  │  │  api.hsreplay.net/tier7/     │  │                             │
│  │  │  battlegrounds/hero_stats/   │  │                             │
│  │  └──────────────────────────────┘  │                             │
│  │                 │                   │                             │
│  │                 │ JSON Response     │                             │
│  │                 ▼                   │                             │
│  │  ┌──────────────────────────────┐  │                             │
│  │  │  Parse & Transform           │  │                             │
│  │  │  Vec<HeroApiResponse>        │  │                             │
│  │  │       ↓                      │  │                             │
│  │  │  Vec<HeroStats>              │  │                             │
│  │  └──────────────────────────────┘  │                             │
│  └─────────────────┬──────────────────┘                             │
│                    │                                                 │
│                    │ Result<Vec<HeroStats>>                         │
│                    ▼                                                 │
│  ┌────────────────────────────────────┐                             │
│  │    HeroPickingViewModel            │                             │
│  │    (receives response)             │                             │
│  │           │                        │                             │
│  │           │ Filter to offered      │                             │
│  │           │ heroes only            │                             │
│  │           ▼                        │                             │
│  │    ┌─────────────────────────┐    │                             │
│  │    │ Transform to display:   │    │                             │
│  │    │ - Calculate tier (S-D)  │    │                             │
│  │    │ - Format percentages    │    │                             │
│  │    │ - Sort by avg placement │    │                             │
│  │    └─────────────────────────┘    │                             │
│  │           │                        │                             │
│  │           │ Update observable      │                             │
│  │           ▼                        │                             │
│  │    ┌─────────────────────────┐    │                             │
│  │    │ Set heroes = [...]      │    │                             │
│  │    │ Set is_loading = false  │    │                             │
│  │    │ Notify("heroes")        │    │                             │
│  │    └─────────────────────────┘    │                             │
│  └─────────────────┬──────────────────┘                             │
│                    │                                                 │
│                    │ property change notification                    │
│                    ▼                                                 │
│  ┌────────────────────────────────────┐                             │
│  │      HeroPickingPanel (GTK)        │                             │
│  │  ┌──────────────────────────────┐  │                             │
│  │  │  on_notify("heroes"):        │  │                             │
│  │  │  - Clear existing rows       │  │                             │
│  │  │  - Create new HeroRow        │  │                             │
│  │  │    widgets for each hero     │  │                             │
│  │  │  - Update layout             │  │                             │
│  │  └──────────────────────────────┘  │                             │
│  └────────────────────────────────────┘                             │
│                                                                      │
│  * Note: Available races requires workaround (see open-issues.md)   │
│                                                                      │
└─────────────────────────────────────────────────────────────────────┘
```

### 4. Combat Simulation Flow

Bob's Buddy simulation triggered at combat start:

```
┌─────────────────────────────────────────────────────────────────────┐
│                    COMBAT SIMULATION FLOW                            │
├─────────────────────────────────────────────────────────────────────┤
│                                                                      │
│  GameEvent::CombatSetup { combat_info }                             │
│           │                                                          │
│           ▼                                                          │
│  ┌────────────────────────────────────┐                             │
│  │     BobsBuddyViewModel             │                             │
│  │           │                        │                             │
│  │           │ Clone combat_info      │                             │
│  │           ▼                        │                             │
│  │    ┌─────────────────────────┐    │                             │
│  │    │ Set is_simulating=true  │    │                             │
│  │    │ Set status="Starting"   │    │                             │
│  │    │ Notify UI               │    │                             │
│  │    └─────────────────────────┘    │                             │
│  └─────────────────┬──────────────────┘                             │
│                    │                                                 │
│                    │ spawn_blocking (move to thread pool)            │
│                    ▼                                                 │
│  ┌────────────────────────────────────┐                             │
│  │       CombatSimulator              │                             │
│  │  ┌──────────────────────────────┐  │                             │
│  │  │  Prepare simulation:         │  │                             │
│  │  │  - Convert CombatInfo to     │  │                             │
│  │  │    SimulationState           │  │                             │
│  │  │  - Load minion abilities     │  │                             │
│  │  │    from CardDatabase         │  │                             │
│  │  │  - Resolve enchantments      │  │                             │
│  │  └──────────────────────────────┘  │                             │
│  │                 │                   │                             │
│  │                 │ For each iteration (e.g., 10000)               │
│  │                 ▼                   │                             │
│  │  ┌──────────────────────────────┐  │                             │
│  │  │  Run single combat:          │  │                             │
│  │  │                              │  │                             │
│  │  │  while !combat_over {        │  │                             │
│  │  │    1. Start of combat        │  │                             │
│  │  │       triggers               │  │                             │
│  │  │    2. Pick attacker          │  │                             │
│  │  │    3. Pick defender          │  │                             │
│  │  │    4. Resolve attack         │  │                             │
│  │  │       - Deal damage          │  │                             │
│  │  │       - Check deaths         │  │                             │
│  │  │       - Process deathrattles │  │                             │
│  │  │       - Process reborn       │  │                             │
│  │  │    5. Switch attacker side   │  │                             │
│  │  │  }                           │  │                             │
│  │  │  return winner + damage      │  │                             │
│  │  └──────────────────────────────┘  │                             │
│  │                 │                   │                             │
│  │                 │ Accumulate results                             │
│  │                 ▼                   │                             │
│  │  ┌──────────────────────────────┐  │                             │
│  │  │  Aggregate statistics:       │  │                             │
│  │  │  - wins / total              │  │                             │
│  │  │  - ties / total              │  │                             │
│  │  │  - losses / total            │  │                             │
│  │  │  - avg damage dealt/taken    │  │                             │
│  │  │  - lethal scenarios          │  │                             │
│  │  └──────────────────────────────┘  │                             │
│  └─────────────────┬──────────────────┘                             │
│                    │                                                 │
│                    │ SimulationResult                                │
│                    ▼                                                 │
│  ┌────────────────────────────────────┐                             │
│  │     BobsBuddyViewModel             │                             │
│  │    ┌─────────────────────────┐    │                             │
│  │    │ Transform to display:   │    │                             │
│  │    │ - Format percentages    │    │                             │
│  │    │ - Calculate bar widths  │    │                             │
│  │    │ - Format damage range   │    │                             │
│  │    └─────────────────────────┘    │                             │
│  │           │                        │                             │
│  │           ▼                        │                             │
│  │    ┌─────────────────────────┐    │                             │
│  │    │ Set result = Some(...)  │    │                             │
│  │    │ Set is_simulating=false │    │                             │
│  │    │ Notify("result")        │    │                             │
│  │    └─────────────────────────┘    │                             │
│  └─────────────────┬──────────────────┘                             │
│                    │                                                 │
│                    ▼                                                 │
│  ┌────────────────────────────────────┐                             │
│  │       BobsBuddyPanel (GTK)         │                             │
│  │  - Update progress bars            │                             │
│  │  - Update percentage labels        │                             │
│  │  - Show/hide lethal warning        │                             │
│  └────────────────────────────────────┘                             │
│                                                                      │
└─────────────────────────────────────────────────────────────────────┘
```

### 5. Session Tracking Flow

Recording game results and updating session stats:

```
┌─────────────────────────────────────────────────────────────────────┐
│                    SESSION TRACKING FLOW                             │
├─────────────────────────────────────────────────────────────────────┤
│                                                                      │
│  GameEvent::GameEnded { placement, mmr_change }                     │
│           │                                                          │
│           ▼                                                          │
│  ┌─────────────────────┬────────────────────────────────────────┐   │
│  │                     │                                         │   │
│  │  SessionViewModel   │   Database                              │   │
│  │         │           │       │                                 │   │
│  │         ▼           │       ▼                                 │   │
│  │  ┌─────────────┐   │  ┌──────────────┐                       │   │
│  │  │ Create      │   │  │ INSERT INTO  │                       │   │
│  │  │ GameSummary │   │  │ games (...)  │                       │   │
│  │  └──────┬──────┘   │  └──────────────┘                       │   │
│  │         │           │                                         │   │
│  │         ▼           │                                         │   │
│  │  ┌─────────────┐   │                                         │   │
│  │  │ Add to      │   │                                         │   │
│  │  │ games list  │   │                                         │   │
│  │  └──────┬──────┘   │                                         │   │
│  │         │           │                                         │   │
│  │         ▼           │                                         │   │
│  │  ┌─────────────────────────────────┐                         │   │
│  │  │ Recalculate session stats:      │                         │   │
│  │  │ - total_games += 1              │                         │   │
│  │  │ - avg_placement = recalc        │                         │   │
│  │  │ - top4_count += (place <= 4)    │                         │   │
│  │  │ - win_count += (place == 1)     │                         │   │
│  │  │ - mmr_change += delta           │                         │   │
│  │  └─────────────────────────────────┘                         │   │
│  │         │                                                     │   │
│  │         ▼                                                     │   │
│  │  Notify("games", "total_games", "avg_placement", ...)        │   │
│  │         │                                                     │   │
│  └─────────┼─────────────────────────────────────────────────────┘   │
│            │                                                          │
│            ▼                                                          │
│  ┌────────────────────────────────────┐                             │
│  │        SessionPanel (GTK)          │                             │
│  │  - Update stat labels              │                             │
│  │  - Add row to game history list    │                             │
│  │  - Update MMR delta display        │                             │
│  └────────────────────────────────────┘                             │
│                                                                      │
└─────────────────────────────────────────────────────────────────────┘
```

## Threading Model

```
┌─────────────────────────────────────────────────────────────────────┐
│                        THREADING MODEL                               │
├─────────────────────────────────────────────────────────────────────┤
│                                                                      │
│  ┌─────────────────────────────────────────────────────────────┐    │
│  │                    MAIN THREAD (GTK)                          │    │
│  │                                                               │    │
│  │  - GTK Event Loop                                             │    │
│  │  - Widget updates (MUST be on main thread)                    │    │
│  │  - User interaction handlers                                  │    │
│  │  - Property change notifications via glib::idle_add()         │    │
│  │                                                               │    │
│  │  Receives updates from async tasks via:                       │    │
│  │  - glib::MainContext::spawn_local()                          │    │
│  │  - glib::idle_add_local()                                    │    │
│  │                                                               │    │
│  └─────────────────────────────────────────────────────────────┘    │
│                               ▲                                      │
│                               │ glib channels                        │
│                               │                                      │
│  ┌─────────────────────────────────────────────────────────────┐    │
│  │                  TOKIO RUNTIME (async)                        │    │
│  │                                                               │    │
│  │  Task 1: Log Watcher                                          │    │
│  │  ┌─────────────────────────────────────────────────────────┐ │    │
│  │  │ loop {                                                   │ │    │
│  │  │   watcher.await_changes().await;                        │ │    │
│  │  │   let lines = read_new_lines();                         │ │    │
│  │  │   for line in lines {                                   │ │    │
│  │  │     line_tx.send(line).await;                           │ │    │
│  │  │   }                                                      │ │    │
│  │  │ }                                                        │ │    │
│  │  └─────────────────────────────────────────────────────────┘ │    │
│  │                                                               │    │
│  │  Task 2: Log Parser Pipeline                                  │    │
│  │  ┌─────────────────────────────────────────────────────────┐ │    │
│  │  │ while let Some(line) = line_rx.recv().await {           │ │    │
│  │  │   let events = parser.parse_line(&line);                │ │    │
│  │  │   for event in events {                                 │ │    │
│  │  │     state_manager.process(event).await;                 │ │    │
│  │  │   }                                                      │ │    │
│  │  │ }                                                        │ │    │
│  │  └─────────────────────────────────────────────────────────┘ │    │
│  │                                                               │    │
│  │  Task 3: API Requests                                         │    │
│  │  ┌─────────────────────────────────────────────────────────┐ │    │
│  │  │ // Spawned on-demand for API calls                      │ │    │
│  │  │ let stats = tier7_client.get_hero_stats(...).await?;    │ │    │
│  │  │ viewmodel.update_heroes(stats);                         │ │    │
│  │  └─────────────────────────────────────────────────────────┘ │    │
│  │                                                               │    │
│  └─────────────────────────────────────────────────────────────┘    │
│                               │                                      │
│                               │ spawn_blocking                       │
│                               ▼                                      │
│  ┌─────────────────────────────────────────────────────────────┐    │
│  │                 THREAD POOL (CPU-bound)                       │    │
│  │                                                               │    │
│  │  Combat Simulation (parallel iterations)                      │    │
│  │  ┌─────────────────────────────────────────────────────────┐ │    │
│  │  │ rayon::par_iter()                                       │ │    │
│  │  │   .map(|_| simulate_single_combat(&state))              │ │    │
│  │  │   .collect::<Vec<CombatOutcome>>()                      │ │    │
│  │  └─────────────────────────────────────────────────────────┘ │    │
│  │                                                               │    │
│  │  Database Operations (if complex queries)                     │    │
│  │  ┌─────────────────────────────────────────────────────────┐ │    │
│  │  │ spawn_blocking(|| database.get_stats(...))              │ │    │
│  │  └─────────────────────────────────────────────────────────┘ │    │
│  │                                                               │    │
│  └─────────────────────────────────────────────────────────────┘    │
│                                                                      │
└─────────────────────────────────────────────────────────────────────┘
```

## Channel Types

```
┌─────────────────────────────────────────────────────────────────────┐
│                      CHANNEL ARCHITECTURE                            │
├─────────────────────────────────────────────────────────────────────┤
│                                                                      │
│  1. Log Lines (mpsc - multiple producer, single consumer)           │
│     LogWatcher ──[String]──► LogParser                              │
│     Bounded channel, backpressure if parser falls behind            │
│                                                                      │
│  2. Game Events (broadcast - single producer, multiple consumers)   │
│     GameStateManager ──[GameEvent]──┬──► HeroPickingViewModel       │
│                                     ├──► SessionViewModel           │
│                                     ├──► BobsBuddyViewModel         │
│                                     └──► ReplayRecorder             │
│     Each subscriber gets all events                                 │
│                                                                      │
│  3. UI Updates (glib::Sender - async to sync)                       │
│     ViewModel ──[UIUpdate]──► GTK Main Loop                         │
│     Crosses thread boundary to main thread                          │
│                                                                      │
│  4. Simulation Results (oneshot - single response)                  │
│     SimulatorTask ──[SimulationResult]──► BobsBuddyViewModel        │
│     Single use, completes with result or cancellation               │
│                                                                      │
└─────────────────────────────────────────────────────────────────────┘
```

## State Synchronization

```rust
// Shared state pattern
pub struct AppState {
    // Read-heavy state: RwLock for concurrent reads
    pub game_state: RwLock<GameState>,
    pub config: RwLock<Config>,
    
    // Write-heavy state: Mutex for exclusive access
    pub entity_cache: Mutex<EntityCache>,
    
    // Thread-safe event distribution
    pub event_tx: broadcast::Sender<GameEvent>,
    
    // UI update channel (clone-friendly)
    pub ui_tx: glib::Sender<UIUpdate>,
}

// Clone-friendly handle for passing between tasks
#[derive(Clone)]
pub struct AppStateHandle(Arc<AppState>);

impl AppStateHandle {
    pub fn game_state(&self) -> RwLockReadGuard<GameState> {
        self.0.game_state.read().unwrap()
    }
    
    pub fn game_state_mut(&self) -> RwLockWriteGuard<GameState> {
        self.0.game_state.write().unwrap()
    }
    
    pub fn subscribe(&self) -> broadcast::Receiver<GameEvent> {
        self.0.event_tx.subscribe()
    }
    
    pub fn publish(&self, event: GameEvent) {
        let _ = self.0.event_tx.send(event);
    }
}
```

## Error Propagation

```
┌─────────────────────────────────────────────────────────────────────┐
│                      ERROR HANDLING FLOW                             │
├─────────────────────────────────────────────────────────────────────┤
│                                                                      │
│  Log Parsing Errors                                                  │
│  ┌─────────────────────────────────────────────────────────────┐    │
│  │  Malformed line                                              │    │
│  │       │                                                      │    │
│  │       ▼                                                      │    │
│  │  Log warning + skip line (don't crash)                       │    │
│  │  Continue processing next line                               │    │
│  └─────────────────────────────────────────────────────────────┘    │
│                                                                      │
│  API Errors                                                          │
│  ┌─────────────────────────────────────────────────────────────┐    │
│  │  Network failure / API error                                 │    │
│  │       │                                                      │    │
│  │       ├──► Retry with exponential backoff (3 attempts)       │    │
│  │       │                                                      │    │
│  │       ├──► If still failing:                                 │    │
│  │       │    - Show cached data if available                   │    │
│  │       │    - Show "Stats unavailable" message                │    │
│  │       │    - Log error for diagnostics                       │    │
│  │       │                                                      │    │
│  │       └──► Never crash, degrade gracefully                   │    │
│  └─────────────────────────────────────────────────────────────┘    │
│                                                                      │
│  Database Errors                                                     │
│  ┌─────────────────────────────────────────────────────────────┐    │
│  │  SQLite error (corruption, disk full, etc.)                  │    │
│  │       │                                                      │    │
│  │       ├──► Log error                                         │    │
│  │       ├──► Show warning to user                              │    │
│  │       ├──► Continue without persistence                      │    │
│  │       └──► In-memory tracking still works                    │    │
│  └─────────────────────────────────────────────────────────────┘    │
│                                                                      │
│  Simulation Errors                                                   │
│  ┌─────────────────────────────────────────────────────────────┐    │
│  │  Unknown card / ability                                      │    │
│  │       │                                                      │    │
│  │       ├──► Log warning with card_id                          │    │
│  │       ├──► Treat as vanilla minion (no abilities)            │    │
│  │       └──► Continue simulation with reduced accuracy         │    │
│  └─────────────────────────────────────────────────────────────┘    │
│                                                                      │
└─────────────────────────────────────────────────────────────────────┘
```

## See Also

- [Architecture Overview](overview.md) - High-level design
- [Components](components.md) - Detailed component specs
- [Implementation Roadmap](../implementation/roadmap.md) - Development phases
