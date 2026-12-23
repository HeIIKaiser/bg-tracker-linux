//! Battlegrounds Tracker - Main Entry Point
//!
//! A native Linux application for tracking Hearthstone Battlegrounds games.
//!
//! Architecture:
//! - GTK4 runs on the main thread (owns the glib main loop)
//! - Tokio runtime runs on a background thread for async log processing
//! - UI updates are sent via async-channel from tokio to GTK4

use std::fs::File;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;
use gtk4::glib;
use gtk4::prelude::*;
use tracing::{debug, info, warn};

use std::sync::atomic::{AtomicU64, Ordering};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use battlegrounds_tracker::LogEvent;
use battlegrounds_tracker::controller::{GameController, StateChange};
use battlegrounds_tracker::core::game_state::GameState;
use battlegrounds_tracker::data::cards::CardDatabase;
use battlegrounds_tracker::data::config::Config;
use battlegrounds_tracker::services::api::hsreplay::HSReplayClient;
use battlegrounds_tracker::services::card_art::CardArtService;
use battlegrounds_tracker::services::log_parser::{HeroChoice, LogParser};
use battlegrounds_tracker::services::log_watcher::LogWatcher;

use battlegrounds_tracker::services::game_id::{
    generate_game_id, get_current_date, parse_game_id_from_log_timestamp,
};
use battlegrounds_tracker::services::opponent_board::{
    OpponentBoards, record_opponent_board, resolve_hero_display,
};
use battlegrounds_tracker::services::sim_mapper::{
    DEFAULT_SIMS, build_battle_input, is_dispatch_ready, sim_input_summary,
};
use battlegrounds_tracker::services::simulator::SimulatorService;
use battlegrounds_tracker::services::window_detector::{
    WindowDetector, WindowDetectorEvent, is_hearthstone_running,
};
use battlegrounds_tracker::ui::hero_picking_viewmodel::HeroStatsDisplay;
use battlegrounds_tracker::ui::panels::hero_picking_window::HeroPickingWindow;
use battlegrounds_tracker::ui::panels::opponent_board_popup::OpponentBoardPopup;
use battlegrounds_tracker::ui::panels::opponent_list::OpponentListWindow;
// Note: TurnCounterPanel is no longer used - turn counter moved to ControlBarWindow
use battlegrounds_tracker::ui::panels::control_bar::{ActiveGuide, ControlBarWindow};
use battlegrounds_tracker::ui::panels::odds_panel::OddsPanelWindow;
use battlegrounds_tracker::ui::theme;
use battlegrounds_tracker::ui::{
    BgTrackerApp, CompositionCommand, CompositionGuidesViewModel, GameCommand, GameViewModel,
    HeroPickingCommand, HeroPickingViewModel, OddsCommand, OddsViewModel, OpponentCommand,
    OverlayManager, PanelContainer, UiCommand, UiMessageHandler, WindowCommand,
};
// Type alias for backward compatibility
use battlegrounds_tracker::ui::UiMessage;
use std::sync::RwLock;

/// Handle to the persistent simulator sidecar, shared by all combat-phase
/// simulation tasks. Locks are only held while issuing work to the sidecar;
/// nothing else holds the guard across an await.
async fn run_simulation_task(
    simulator: Arc<tokio::sync::Mutex<SimulatorService>>,
    input: serde_json::Value,
    opponent_name: String,
    ui_tx: async_channel::Sender<UiMessage>,
    generation: u64,
    latest_odds_generation: Arc<AtomicU64>,
) {
    // Switched off in settings: don't run the simulations at all.
    if !battlegrounds_tracker::ui::user_layout::on(battlegrounds_tracker::ui::user_layout::opt::ODDS, true) {
        return;
    }
    // The simulator input doesn't carry teammates' boards yet.
    if battlegrounds_tracker::services::minion_pool::live().duos {
        let _ = ui_tx.send_blocking(UiCommand::Odds(OddsCommand::SetupFailed {
            message: DUOS_NO_ODDS.to_string(),
        }));
        return;
    }
    let input_hidden_secrets = input["opponentBoard"]["hiddenSecrets"].as_u64().unwrap_or(0);
    let input_turn = input["gameState"]["currentTurn"].as_i64().unwrap_or(0) as i32;
    let outcome = {
        let mut sidecar = simulator.lock().await;
        sidecar.simulate(input, DEFAULT_SIMS).await
    };
    match outcome {
        Ok(o) => {
            if !odds_result_is_current(generation, &latest_odds_generation) {
                // Superseded id: a newer snapshot was dispatched after this
                // one; only the latest result may update the viewmodel.
                debug!("Odds result generation {generation} superseded — not showing");
                return;
            }
            info!(
                "Combat odds vs {}: W {:.1}% / T {:.1}% / L {:.1}% ({} sims)",
                opponent_name, o.won_percent, o.tied_percent, o.lost_percent, DEFAULT_SIMS
            );
            // Things the simulation can't know: say so next to the numbers.
            let caveat = if o.won + o.tied + o.lost < 500 {
                Some("Few simulations finished: rough odds")
            } else if input_hidden_secrets > 0 {
                Some("Opponent has a secret: odds may be off")
            } else {
                None
            };
            if let Ok(mut d) = battlegrounds_tracker::ui::odds_viewmodel::ODDS_DETAILS.lock() {
                *d = battlegrounds_tracker::ui::odds_viewmodel::OddsDetails {
                    damage_won: o.average_damage_won,
                    damage_lost: o.average_damage_lost,
                    lethal_won: o.won_lethal_percent,
                    lethal_lost: o.lost_lethal_percent,
                    caveat,
                };
            }
            battlegrounds_tracker::services::odds_track::set_prediction(
                input_turn,
                o.won_percent,
                o.tied_percent,
                o.lost_percent,
            );
            let _ = ui_tx.send_blocking(UiCommand::Odds(OddsCommand::Computed {
                opponent_name,
                win_pct: o.won_percent,
                tie_pct: o.tied_percent,
                loss_pct: o.lost_percent,
                sims: DEFAULT_SIMS,
            }));
        }
        Err(e) => {
            // Setup failures (no node / unusable sidecar) surface a visible
            // message; transient failures hide the panel silently for this
            // combat (tickets 03/05 error policy).
            if e.is_setup_failure() {
                warn!("Odds setup failure: {e}");
                let _ = ui_tx.send_blocking(UiCommand::Odds(OddsCommand::SetupFailed {
                    message: "Install Node.js for combat odds".to_string(),
                }));
            } else {
                warn!("Skipping combat simulation vs {opponent_name}: {e}");
                let _ = ui_tx.send_blocking(UiCommand::Odds(OddsCommand::TransientFailed {
                    opponent_name,
                }));
            }
        }
    }
}

/// Should this completed simulation still deliver its result to the
/// viewmodel? Only the NEWEST dispatch (highest generation) may: a later
/// dispatch always carries a fresher snapshot, so a superseded result is
/// dropped instead of overwriting newer odds (ACC2 stale-id guard).
#[must_use]
fn odds_result_is_current(generation: u64, latest: &AtomicU64) -> bool {
    latest.load(Ordering::SeqCst) == generation
}

/// How long after a failed combat-simulation snapshot attempt to wait
/// before retrying. The opponent's `PLAYER_ID` tag change typically arrives
/// ~200 ms after the `BOARD_VISUAL_STATE` combat transition (observed in
/// real logs), so retries at 300 ms / 900 ms / 2000 ms cover it with margin
/// while fresh log lines keep flowing in between.
const COMBAT_SIM_RETRY_DELAYS: [Duration; 3] = [
    Duration::from_millis(300),
    Duration::from_millis(900),
    Duration::from_millis(2000),
];

/// The fight revealed one of the opponent's secrets (it triggered): re-run
/// the odds from the starting snapshot with the secret in it, like HDT.
/// The board itself is never re-read mid-fight: the log holds the whole
/// fight already, so "the board now" is a mix of finished and replaying.
fn rerun_with_revealed_secrets(wiring: &mut CombatSimWiring, state: &GameState, ui_tx: &async_channel::Sender<UiMessage>) {
    const MAX_SECRET_RERUNS: u32 = 3;
    let Some((input, name, reruns)) = wiring.fight_input.as_mut() else { return };
    if *reruns >= MAX_SECRET_RERUNS {
        return;
    }
    let revealed = battlegrounds_tracker::services::sim_mapper::opponent_revealed_secrets(state, input);
    if revealed.is_empty() {
        return;
    }
    let known = input["opponentBoard"]["secrets"].as_array().map(Vec::len).unwrap_or(0);
    if revealed.len() <= known {
        return;
    }
    input["opponentBoard"]["secrets"] = serde_json::Value::Array(revealed.clone());
    let hidden = input["opponentBoard"]["hiddenSecrets"].as_u64().unwrap_or(0);
    let left = hidden.saturating_sub(revealed.len() as u64);
    if left == 0 {
        if let Some(o) = input["opponentBoard"].as_object_mut() {
            o.remove("hiddenSecrets");
        }
    } else {
        input["opponentBoard"]["hiddenSecrets"] = serde_json::json!(left);
    }
    *reruns += 1;
    info!("Opponent secret revealed ({} known), re-running the odds vs {name}", revealed.len());
    let (input, name) = (input.clone(), name.clone());
    tokio::spawn(run_simulation_task(
        Arc::clone(&wiring.simulator),
        input,
        name,
        ui_tx.clone(),
        wiring.next_odds_generation(),
        Arc::clone(&wiring.latest_odds_generation),
    ));
}

/// How long to wait for the fight to be set up before falling back to the
/// retry schedule.
const FIGHT_SETUP_WAIT: Duration = Duration::from_millis(2000);

/// The log line where a fight is set up and nothing has happened yet: both
/// boards are built, start-of-combat effects and attacks come after. The
/// game raises tag 2022 on the game entity while it builds the fight and
/// drops it when done (what HDT waits for). That is usually right after the
/// MAIN_START step, but in some fights the boards are built after it, so
/// the step itself isn't reliable. The first attack is the late fallback
/// (start of combat already applied).
fn is_fight_setup_line(line: &str) -> bool {
    let t = line.trim_end();
    t.contains("GameState.DebugPrintPower()")
        && ((t.contains("Entity=GameEntity") && t.ends_with("tag=2022 value=0"))
            || t.contains("BLOCK_START BlockType=ATTACK"))
}

/// A combat simulation whose snapshot failed at combat start because the
/// opponent's state was incomplete (see [`COMBAT_SIM_RETRY_DELAYS`]).
///
/// Retried on a short timer by the log-processing loop, which exclusively
/// owns the `GameState` — so each retry re-reads the *current* state with
/// no locks or stale snapshots involved.
struct PendingCombatSim {
    /// Opponent player number the simulation is waiting to resolve.
    opponent_id: i32,
    /// Battlegrounds turn the combat started in (for log context).
    turn: u32,
    /// Number of retry attempts that already failed (the initial snapshot
    /// attempt at combat start is not counted).
    failed_retries: u32,
    /// When the next retry should fire.
    next_retry_at: Instant,
}

/// Outcome of one pending-combat-simulation retry attempt.
#[derive(Debug)]
enum CombatSimAttempt {
    /// Input resolved — dispatch the simulation task and clear the pending
    /// entry.
    Dispatch(serde_json::Value, String),
    /// Still unresolved — try again after this delay.
    RetryIn(Duration),
    /// Retry schedule exhausted — hide the odds panel and clear the
    /// pending entry.
    GiveUp,
}

impl CombatSimWiring {
    /// Define and return the next odds dispatch generation.
    fn next_odds_generation(&self) -> u64 {
        let next = self.latest_odds_generation.load(Ordering::SeqCst) + 1;
        self.latest_odds_generation.store(next, Ordering::SeqCst);
        next
    }
}

/// Resolve the tracker's data directory (XDG data dir, falling back to
/// `~/.local/share/battlegrounds-tracker`), where the opponent-board
/// SQLite store lives.
fn tracker_data_dir() -> PathBuf {
    directories::ProjectDirs::from("net", "hsreplay", "battlegrounds-tracker")
        .map(|dirs| dirs.data_dir().to_path_buf())
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/home".into());
            PathBuf::from(home).join(".local/share/battlegrounds-tracker")
        })
}

/// Wiring for combat-odds dispatch: the persistent simulator sidecar plus
/// any simulation currently awaiting a snapshot retry (see
/// [`PendingCombatSim`]). Passed through `process_and_dispatch` and serviced
/// by the log-processing loop between log lines.
struct CombatSimWiring {
    /// Persistent simulator sidecar, shared by all combat simulations.
    simulator: Arc<tokio::sync::Mutex<SimulatorService>>,
    /// Simulation pending a retry, if any.
    pending: Option<PendingCombatSim>,
    /// Current tracker game id (set on `GameStarted`, cleared on
    /// `GameEnded`) — used to key opponent-board captures.
    game_id: Option<String>,
    /// Log-derived opponent board memory with SQLite write-through.
    boards: Arc<OpponentBoards>,
    /// Mid-combat odds reruns enabled (config switch, ACC2). The controller
    /// still emits `OddsRerun` triggers with its own copy of the switch;
    /// this is the dispatcher-side double gate.
    reruns_enabled: bool,
    /// Monotonic generation of odds dispatches; each dispatch increments it,
    /// and only the newest generation's result reaches the viewmodel
    /// (stale-id guard — two overlapping ids never mix in the panel).
    latest_odds_generation: Arc<AtomicU64>,
    /// This fight's starting snapshot as last simulated, kept so it can be
    /// re-run with information the fight reveals (an opponent's secret):
    /// (input, opponent name, re-runs so far).
    fight_input: Option<(serde_json::Value, String, u32)>,
}

/// Outcome of a catch-up snapshot capture attempt.
enum CatchupSnapshotOutcome {
    /// Snapshot extractable and recorded (or no game id was set — nothing
    /// further can be done for this attempt either way).
    Captured,
    /// Board not buildable from the historical state yet; the caller may
    /// retry on later catch-up events.
    Incomplete(String),
}

/// Capture the opponent's board snapshot for one replayed catch-up combat
/// into `OpponentBoards`. No simulation, no UI combat flip — this is the
/// catch-up variant of the live combat-start routing.
fn try_catchup_snapshot(
    state: &GameState,
    wiring: &CombatSimWiring,
    opponent_id: i32,
    turn: u32,
) -> CatchupSnapshotOutcome {
    match build_battle_input(state, Some(opponent_id)) {
        Ok(battle_input) => {
            if let Some(game_id) = wiring.game_id.as_deref() {
                record_opponent_board(&wiring.boards, &battle_input, game_id, opponent_id, turn);
                info!("Catchup opponent board captured vs {opponent_id} (turn {turn})");
                CatchupSnapshotOutcome::Captured
            } else {
                // Unrecordable (no game id yet) — keep the capture pending so
                // later attempts can still record it (Bug 1: this used to
                // return Captured, silently dropping the snapshot).
                debug!(
                    "No game_id during catchup — opponent board for player {opponent_id} deferred"
                );
                CatchupSnapshotOutcome::Incomplete("no game_id".to_string())
            }
        }
        Err(e) => CatchupSnapshotOutcome::Incomplete(e.to_string()),
    }
}

/// Retry every pending deferred catch-up snapshot capture against the given
/// (refreshed) game state. Successful captures are removed from the pending
/// list; incomplete ones stay deferred until a later attempt succeeds.
pub(crate) fn retry_deferred_catchup_captures(
    state: &GameState,
    wiring: &CombatSimWiring,
    deferred: &mut Vec<(i32, u32)>,
) {
    deferred.retain(|(opponent_id, turn)| {
        !matches!(
            try_catchup_snapshot(state, wiring, *opponent_id, *turn),
            CatchupSnapshotOutcome::Captured
        )
    });
}

/// Final capture pass at catch-up completion: attempt every still-pending
/// deferred snapshot once against the fully reconstructed post-catchup state.
/// By then every opponent's player number and hero are resolved, so each
/// pending capture should be fulfillable; unresolved ones are logged loudly.
pub(crate) fn fulfill_pending_catchup_captures(
    state: &GameState,
    wiring: &CombatSimWiring,
    deferred: &[(i32, u32)],
) -> usize {
    let mut captured = 0;
    for &(opponent_id, turn) in deferred {
        match try_catchup_snapshot(state, wiring, opponent_id, turn) {
            CatchupSnapshotOutcome::Captured => {
                captured += 1;
                info!(
                    "CatchupComplete: fulfilled pending opponent board snapshot vs {opponent_id} (turn {turn})"
                );
            }
            CatchupSnapshotOutcome::Incomplete(e) => {
                warn!(
                    "CatchupComplete: opponent board snapshot vs {opponent_id} (turn {turn}) still incomplete: {e}"
                );
            }
        }
    }
    captured
}

/// Run one retry attempt for a pending combat simulation.
///
/// Rebuilds the battle input from the *current* game state (fresh per
/// attempt — the log loop keeps processing lines between attempts). Pure
/// w.r.t. the pending entry: the caller performs the dispatch/hide side
/// effects so tests can drive [`attempt_pending_combat_sim`] with mocked
/// services.
fn attempt_pending_combat_sim(pending: &PendingCombatSim, state: &GameState) -> CombatSimAttempt {
    let opponent_name = |state: &GameState| {
        // Ghost-aware: a dead opponent's row carries the Kel'Thuzad
        // ghost hero; prefer the original player row's real name so the
        // combat-odds panel reads "vs <real hero>".
        state
            .display_name_for(pending.opponent_id)
            .unwrap_or_else(|| format!("player {}", pending.opponent_id))
    };
    let tomorrow = || {
        COMBAT_SIM_RETRY_DELAYS
            .get(pending.failed_retries as usize + 1)
            .copied()
    };
    match build_battle_input(state, Some(pending.opponent_id)) {
        Ok(battle_input) if is_dispatch_ready(&battle_input) => {
            CombatSimAttempt::Dispatch(battle_input, opponent_name(state))
        }
        // Snapshot resolves but is structurally incomplete: half of the
        // boards mid-scrub, one side empty. Keep retrying while the budget
        // lasts; then hide the odds — simulating a half-built board gives
        // confidently wrong numbers (an empty side always "loses").
        Ok(incomplete_input) => {
            if let Some(delay) = tomorrow() {
                debug!(
                    "Combat simulation retry {} incomplete (turn {}): {} — retrying in {delay:?}",
                    pending.failed_retries + 1,
                    pending.turn,
                    sim_input_summary(&incomplete_input),
                );
                CombatSimAttempt::RetryIn(delay)
            } else {
                info!(
                    "Combat simulation: boards still incomplete after all retries (turn {}) — no odds this fight: {}",
                    pending.turn,
                    sim_input_summary(&incomplete_input),
                );
                CombatSimAttempt::GiveUp
            }
        }
        Err(e) => match tomorrow() {
            Some(delay) => {
                debug!(
                    "Combat simulation retry {} failed (turn {}): {e} — retrying in {delay:?}",
                    pending.failed_retries + 1,
                    pending.turn
                );
                CombatSimAttempt::RetryIn(delay)
            }
            None => {
                debug!(
                    "Combat simulation unresolved after {} attempts (turn {}): {e} — hiding odds panel for this combat",
                    pending.failed_retries + 2,
                    pending.turn
                );
                CombatSimAttempt::GiveUp
            }
        },
    }
}

/// Perform the side effects one pending-combat-simulation attempt decides:
/// dispatch the simulation task, reschedule the next retry, or fall through
/// to the transient-hide path once the schedule is exhausted.
fn service_pending_combat_sim(
    wiring: &mut CombatSimWiring,
    state: &GameState,
    ui_tx: &async_channel::Sender<UiMessage>,
) {
    // Take the pending entry out so the mutation-heavy arms are free of the
    // `&mut wiring.pending` borrow; it is put back (or replaced with None)
    // in every arm. The generation is only bumped on Dispatch — a RetryIn
    // must NOT invalidate a possibly-still-latest prior dispatch.
    let Some(p) = wiring.pending.take() else {
        return;
    };
    let attempt = attempt_pending_combat_sim(&p, state);
    if !matches!(attempt, CombatSimAttempt::Dispatch(..)) {
        remember_opponent_board(wiring, state, &p);
    }
    match attempt {
        CombatSimAttempt::Dispatch(battle_input, opponent_name) => {
            info!(
                "Dispatching combat simulation vs {} (turn {}, retry {})",
                opponent_name,
                p.turn,
                p.failed_retries + 1
            );
            debug!(
                "Combat sim input vs {}: {}",
                opponent_name,
                sim_input_summary(&battle_input)
            );
            tokio::spawn(run_simulation_task(
                Arc::clone(&wiring.simulator),
                battle_input.clone(),
                opponent_name.clone(),
                ui_tx.clone(),
                wiring.next_odds_generation(),
                Arc::clone(&wiring.latest_odds_generation),
            ));
            wiring.fight_input = Some((battle_input.clone(), opponent_name.clone(), 0));
            // Same reuse point as the combat-start path: whatever the
            // simulator finally dispatched also feeds the opponent memory.
            let game_id = wiring.game_id.as_deref().unwrap_or("unknown");
            record_opponent_board(&wiring.boards, &battle_input, game_id, p.opponent_id, p.turn);
        }
        CombatSimAttempt::RetryIn(delay) => {
            wiring.pending = Some(PendingCombatSim {
                failed_retries: p.failed_retries + 1,
                next_retry_at: Instant::now() + delay,
                ..p
            });
        }
        CombatSimAttempt::GiveUp => {
            // Duos boards (a teammate fighting first) never make a full
            // input yet: say why there are no odds instead of hiding them.
            let msg = if battlegrounds_tracker::services::minion_pool::live().duos {
                OddsCommand::SetupFailed { message: DUOS_NO_ODDS.to_string() }
            } else {
                OddsCommand::TransientFailed { opponent_name: String::new() }
            };
            let _ = ui_tx.send_blocking(UiCommand::Odds(msg));
        }
    }
}

const DUOS_NO_ODDS: &str = "Combat odds aren't available in Duos yet";

/// Keep the opponent's board for the "last seen" popup even when this fight
/// gets no odds (your own side empty, Duos, half a board on your side): the
/// popup only needs their side. Taken on the first attempt (the fight is
/// set up then); a later attempt only fills in when the first had nothing,
/// since by then the fight may already be logged (survivors only).
fn remember_opponent_board(wiring: &CombatSimWiring, state: &GameState, p: &PendingCombatSim) {
    if p.failed_retries > 0
        && wiring.boards.current_snapshot(p.opponent_id).is_some_and(|s| s.turn == p.turn)
    {
        return;
    }
    let Ok(input) = build_battle_input(state, Some(p.opponent_id)) else {
        return;
    };
    // More than 7 can't be one board (two mixed up): keep the last good one.
    if input["opponentBoard"]["board"].as_array().is_none_or(|b| b.len() > 7) {
        return;
    }
    let game_id = wiring.game_id.as_deref().unwrap_or("unknown");
    record_opponent_board(&wiring.boards, &input, game_id, p.opponent_id, p.turn);
}

fn main() -> glib::ExitCode {
    // `--memory-probe`: check that the game's memory can be read, then exit.
    if std::env::args().any(|a| a == "--memory-probe" || a == "--memory-find" || a == "--memory-find-field") {
        let code = battlegrounds_tracker::services::hs_memory::probe();
        return if code == 0 { glib::ExitCode::SUCCESS } else { glib::ExitCode::FAILURE };
    }

    // GNOME has no layer-shell: run the UI under XWayland so the overlay
    // can be placed above the game. Must happen before any thread starts.
    // SAFETY: first statement of main, single-threaded.
    unsafe { battlegrounds_tracker::ui::layer::select_gdk_backend() };

    // One tracker at a time. A restart waits for the old copy to let go;
    // starting it again while it runs just exits.
    let _instance_lock = match single_instance_lock() {
        Some(l) => l,
        None => {
            eprintln!("BG Tracker is already running.");
            let _ = std::process::Command::new("notify-send")
                .args(["BG Tracker", "Already running."])
                .spawn();
            return glib::ExitCode::SUCCESS;
        }
    };

    // Initialize logging to both stdout and file
    // Use ~/bglnx-tracker/logs/ so the log path is predictable regardless of CWD (e.g. AppImage)
    let home = std::env::var("HOME").unwrap_or_else(|_| "/home".into());
    let logs_dir = PathBuf::from(home).join("bglnx-tracker").join("logs");
    if !logs_dir.exists() {
        let _ = std::fs::create_dir_all(&logs_dir);
    }

    // Keep the previous run's log, so a problem isn't wiped by the next start.
    let _ = std::fs::rename(logs_dir.join("tracker.log"), logs_dir.join("tracker.log.1"));
    let log_file = File::create(logs_dir.join("tracker.log")).expect("Failed to create log file");

    // Create a layer for stdout
    let stdout_layer = tracing_subscriber::fmt::layer()
        .with_target(false)
        .with_thread_ids(false)
        .with_file(false)
        .with_line_number(false)
        .with_writer(std::io::stdout);

    // Create a layer for the log file
    let file_layer = tracing_subscriber::fmt::layer()
        .with_target(false)
        .with_thread_ids(false)
        .with_file(false)
        .with_line_number(false)
        .with_ansi(false) // No ANSI colors in file
        .with_writer(log_file);

    tracing_subscriber::registry()
        .with(tracing_subscriber::filter::LevelFilter::DEBUG)
        .with(stdout_layer)
        .with(file_layer)
        .init();

    use std::cell::RefCell;
    use std::rc::Rc;

    info!("Battlegrounds Tracker starting...");

    // Opponent board memory (SQLite write-through, in-memory fallback) plus
    // the card-art fetch/cache service — created once, shared between the
    // log loop (writer) and the UI popup (reader).
    let opponent_boards = OpponentBoards::open_shared(&tracker_data_dir().join("tracker.db"));
    let card_art = Arc::new(CardArtService::new());

    // Determine log path from args or use default
    let log_path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(LogWatcher::default_log_path);

    info!("Will watch log file: {:?}", log_path);
    info!(
        "Panel size: {} (GDK_SCALE={:?}, GDK_BACKEND={:?})",
        battlegrounds_tracker::ui::layer::scale_source().unwrap_or("not set (not GNOME/X11)"),
        std::env::var("GDK_SCALE").ok(),
        std::env::var("GDK_BACKEND").ok()
    );

    // Load configuration
    let _config = Config::load();
    info!("Config loaded");

    // Create shared viewmodels
    let viewmodel = Arc::new(GameViewModel::new());
    let hero_picking_viewmodel = Arc::new(RwLock::new(HeroPickingViewModel::new()));
    let composition_viewmodel = Arc::new(RwLock::new(CompositionGuidesViewModel::new()));

    // Create async channel for UI updates
    let (tx, rx) = battlegrounds_tracker::ui::viewmodel::create_ui_channel();

    // Clone tx for window detector and composition fetch
    let window_tx = tx.clone();
    let composition_tx = tx.clone();

    // Shared "Hearthstone running" flag: set by the window detector thread
    // (HearthstoneRunning/Stopped), checked by the combat-sim retry loop so
    // pending retries can never dispatch without the game running (Fix 5).
    let hs_running_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));

    // Clone the shared board memory for the log loop (the UI keeps its own
    // Arc for the popup's hover reads).
    let boards_for_log = Arc::clone(&opponent_boards);

    // Spawn tokio runtime on a background thread
    let _bg_thread = thread::spawn(move || {
        // Create a new tokio runtime for this thread
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("Failed to create tokio runtime");

        rt.block_on(async move {
            // Spawn window detector as independent task
            let window_detector = WindowDetector::new();
            let window_rx = window_detector.watch();

            // Forward window detector events to UI channel (runs independently)
            let window_tx_clone = window_tx.clone();
            let hs_running_flag = Arc::clone(&hs_running_flag);
            let hs_running_for_log = Arc::clone(&hs_running_flag);
            let window_forwarder = tokio::spawn(async move {
                while let Ok(event) = window_rx.recv().await {
                    let ui_message = match event {
                        WindowDetectorEvent::HearthstoneRunning => {
                            hs_running_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                            UiCommand::Window(WindowCommand::HearthstoneRunning)
                        }
                        WindowDetectorEvent::HearthstoneStopped => {
                            hs_running_flag.store(false, std::sync::atomic::Ordering::SeqCst);
                            UiCommand::Window(WindowCommand::HearthstoneStopped)
                        }
                        WindowDetectorEvent::GeometryChanged(geometry) => {
                            UiCommand::Window(WindowCommand::GeometryChanged(geometry))
                        }
                        WindowDetectorEvent::GeometryLost => {
                            UiCommand::Window(WindowCommand::GeometryLost)
                        }
                    };
                    if window_tx_clone.send(ui_message).await.is_err() {
                        break; // UI channel closed
                    }
                }
                debug!("Window detector forwarding loop ended");
            });

            // Fetch composition guides at startup (one-shot, no retry)
            let composition_fetcher = tokio::spawn(async move {
                info!("Fetching composition guides from HSReplay...");
                let client = HSReplayClient::new();
                match client.get_composition_guides("en").await {
                    Ok(guides) => {
                        info!("Fetched {} composition guides", guides.len());
                        let _ = composition_tx
                            .send(UiCommand::Composition(CompositionCommand::GuidesLoaded {
                                guides,
                            }))
                            .await;
                    }
                    Err(e) => {
                        warn!("Failed to fetch composition guides: {}", e);
                        let _ = composition_tx
                            .send(UiCommand::Composition(CompositionCommand::LoadError {
                                message: e.to_string(),
                            }))
                            .await;
                    }
                }
            });

            // Run log watcher as independent task
            let log_watcher = tokio::spawn(async move {
                if let Err(e) =
                    run_log_watcher(log_path, tx, hs_running_for_log, boards_for_log).await
                {
                    warn!("Log watcher error: {}", e);
                }
            });

            // Wait for all tasks to complete (composition fetch finishes quickly, others run indefinitely)
            let (window_result, composition_result, log_result) =
                tokio::join!(window_forwarder, composition_fetcher, log_watcher);
            if let Err(e) = window_result {
                warn!("Window forwarder task panicked: {}", e);
            }
            if let Err(e) = composition_result {
                warn!("Composition fetcher task panicked: {}", e);
            }
            if let Err(e) = log_result {
                warn!("Log watcher task panicked: {}", e);
            }
            debug!("Background tasks ended");
        });
    });

    // Create and run the GTK4 application
    let app = BgTrackerApp::new();

    // Clone viewmodel for startup handler
    let startup_viewmodel = Arc::clone(&viewmodel);

    // Store the hold guard to keep the application alive
    // Using a thread-local because the guard needs to live for the app's lifetime
    thread_local! {
        static HOLD_GUARD: std::cell::RefCell<Option<gtk4::gio::ApplicationHoldGuard>> =
            const { std::cell::RefCell::new(None) };
    }

    app.connect_startup(move |gtk_app| {
        info!("GTK4 application startup");
        // Load global theme CSS first (provides consistent base styling)
        if let Some(display) = gtk4::gdk::Display::default() {
            theme::load_global_theme(&display);
        }
        // Load additional CSS for panels
        load_panel_css();
        // Viewmodel is ready
        debug!("Viewmodel initialized: turn={}", startup_viewmodel.turn());

        // Keep the application running even when no windows are open.
        // This is essential for our use case where the overlay is hidden
        // when Hearthstone is not running, but we still want to monitor
        // for when it starts.
        let guard = gtk_app.hold();
        HOLD_GUARD.with(|g| {
            *g.borrow_mut() = Some(guard);
        });
    });

    // Clone viewmodels for activate handler
    let activate_viewmodel = Arc::clone(&viewmodel);
    let activate_hero_vm = Arc::clone(&hero_picking_viewmodel);
    let activate_composition_vm = Arc::clone(&composition_viewmodel);

    app.connect_activate(move |gtk_app| {
        info!("GTK4 application activate");

        // Create overlay manager (uses destroy/recreate strategy for reliability)
        let overlay_manager = match OverlayManager::new(gtk_app) {
            Some(m) => std::rc::Rc::new(m),
            None => {
                warn!("Could not create overlay (requires Wayland). Running in headless mode.");
                return;
            }
        };

        battlegrounds_tracker::services::updater::start();


        // Once an update is downloaded, restart into it at a safe moment:
        // on the Battlegrounds menu or with Hearthstone closed, never mid-game.
        {
            let app_for_update = gtk_app.clone();
            glib::timeout_add_local(std::time::Duration::from_secs(5), move || {
                use std::sync::atomic::Ordering;
                if !battlegrounds_tracker::services::updater::UPDATE_READY.load(Ordering::Relaxed) {
                    return glib::ControlFlow::Continue;
                }
                let in_menu = battlegrounds_tracker::services::mmr::MENU_VISIBLE.load(Ordering::Relaxed);
                let game_open = battlegrounds_tracker::services::mmr::GAME_GEOMETRY
                    .lock()
                    .map(|g| g.is_some())
                    .unwrap_or(true);
                if !(in_menu || !game_open) {
                    return glib::ControlFlow::Continue;
                }
                if battlegrounds_tracker::services::updater::spawn_restart() {
                    info!("Restarting into the downloaded update");
                    app_for_update.quit();
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
        }

        // Counters strip and session stats (they poll shared state).
        let counters_panel = battlegrounds_tracker::ui::panels::counters_panel::CountersPanel::new();
        let session_panel = battlegrounds_tracker::ui::panels::session_panel::SessionPanel::new();
        info!("GTK scale factor: {}", battlegrounds_tracker::ui::layer::ui_scale());
        let minion_panel = battlegrounds_tracker::ui::panels::minion_tiers::MinionTiersPanel::new(
            Arc::clone(&activate_composition_vm),
        );
        std::mem::forget((counters_panel, session_panel, minion_panel));

        // Which in-game portrait the cursor is on (from the MMR service);
        // drives the previous-board popup further down.
        let (portrait_hover_tx, portrait_hover_rx) = async_channel::unbounded::<Option<usize>>();

        // MMR on hover: OCR the tooltip name, look it up on the 8000+ leaderboard.
        if std::env::var("BGT_MMR").map(|v| v != "0").unwrap_or(true) {
            let badge = battlegrounds_tracker::ui::panels::mmr_badge::MmrBadge::new();
            let lobby = battlegrounds_tracker::ui::panels::mmr_lobby::MmrLobbyPanel::new();
            let (mmr_tx, mmr_rx) = async_channel::unbounded();
            battlegrounds_tracker::services::mmr::start(mmr_tx, portrait_hover_tx.clone());
            glib::spawn_future_local(async move {
                while let Ok(ev) = mmr_rx.recv().await {
                    badge.handle(&ev);
                    lobby.handle(&ev);
                }
            });
        }

        // Clone viewmodels for the child builder closure
        let builder_viewmodel = Arc::clone(&activate_viewmodel);

        // Set up the child builder that creates panel container on demand
        // Note: The turn counter is now part of the control bar window (separate interactive layer)
        // The overlay is click-through and should only contain non-interactive elements
        overlay_manager.set_child_builder(move || {
            // Create panel container (currently empty - panels are separate windows)
            let panel_container = PanelContainer::new();

            // Note: Turn counter is now in ControlBarWindow (top-right, interactive)
            // Note: Hero picking panel is a separate interactive window
            // Note: Composition guides panel is a separate interactive window

            // Keep builder_viewmodel reference alive (may be used for future overlay panels)
            let _ = &builder_viewmodel;

            // Return the container widget
            panel_container.widget().clone().upcast()
        });

        // Create hero picking window (separate interactive window, not part of overlay)
        let hero_picking_window =
            std::rc::Rc::new(HeroPickingWindow::new(Arc::clone(&activate_hero_vm)));

        // Create composition guides window (separate interactive window, not part of overlay)
        use battlegrounds_tracker::ui::panels::CompositionGuidesWindow;
        let composition_window = std::rc::Rc::new(CompositionGuidesWindow::new(Arc::clone(
            &activate_composition_vm,
        )));

        // Create control bar window (turn counter + guide toggle buttons at top-right)
        let control_bar = std::rc::Rc::new(ControlBarWindow::new(Arc::clone(&activate_viewmodel)));

        // Create combat odds panel + viewmodel (bottom-right, ticket-03 spec)
        let odds_viewmodel = Arc::new(RwLock::new(OddsViewModel::new()));
        let odds_window = Rc::new(OddsPanelWindow::new(Arc::clone(&odds_viewmodel)));
        // The new-look odds box (top centre, like other trackers).
        std::mem::forget(battlegrounds_tracker::ui::panels::odds_box::OddsBox::new(Arc::clone(&odds_viewmodel)));
        // Last game's warband while a Timewarped (Master) Thief is offered or in hand.
        std::mem::forget(battlegrounds_tracker::ui::panels::last_warband::LastWarband::new());
        // Session recap with your last games, left of the leaderboard.
        std::mem::forget(battlegrounds_tracker::ui::panels::session_recap::SessionRecap::new());
        // Rings around pinned cards in Bob's shop (test feature, off by default).
        std::mem::forget(battlegrounds_tracker::ui::panels::shop_halos::ShopHalos::new());

        // BG-only overlay visibility state tracking
        // Overlay is only shown when BOTH conditions are true:
        // 1. Hearthstone is running (hs_running)
        // 2. A Battlegrounds game is active (bg_active)
        // This prevents the overlay from appearing in menus and non-BG game modes.
        let hs_running_initial = is_hearthstone_running();
        info!(
            "Initial state: Hearthstone {}",
            if hs_running_initial {
                "running"
            } else {
                "not running"
            }
        );
        // Overlay starts hidden - will be shown when BG game starts (via CatchupComplete or GameStarted)

        let current_geometry: Rc<
            RefCell<Option<battlegrounds_tracker::services::x11_geometry::WindowGeometry>>,
        > = Rc::new(RefCell::new(None));

        // Opponent board popup and list window for hover-to-view boards
        let opponent_popup = Rc::new(OpponentBoardPopup::new(Arc::clone(&card_art)));
        let opponent_list = Rc::new(OpponentListWindow::new());
        // Layout mode shows the board popup with a sample board so it can
        // be moved and resized (issue #13).
        {
            let popup = Rc::downgrade(&opponent_popup);
            glib::timeout_add_local(Duration::from_millis(300), move || match popup.upgrade() {
                Some(p) => {
                    p.sync_layout_sample();
                    glib::ControlFlow::Continue
                }
                None => glib::ControlFlow::Break,
            });
        }

        // Wire up hover callback: when hovering over an opponent in the
        // list, show the popup with the last-seen board snapshot from the
        // log-derived board memory (stale fallback included — the popup
        // itself labels the staleness).
        {
            let popup_clone = Rc::clone(&opponent_popup);
            let boards_clone = Arc::clone(&opponent_boards);
            opponent_list.set_hover_callback(move |hover_info, x, y| match hover_info {
                Some(opp) => {
                    debug!(
                        "Opponent list hover: {} at ({}, {})",
                        opp.display_name, x, y
                    );
                    let snapshot = boards_clone.current_snapshot(opp.player_number);
                    // Ghost correction: when the opponent is dead the latest
                    // snapshot carries the Kel'Thuzad ghost hero; resolve the
                    // last non-ghost hero from the per-game history instead.
                    let hero = snapshot.as_ref().map(|s| {
                        let history = boards_clone.history(&s.game_id, opp.player_number);
                        resolve_hero_display(s, &history)
                    });
                    popup_clone.show(&opp.display_name, Some(opp.player_number), snapshot.as_ref(), hero.as_ref(), x, y);
                }
                None => {
                    popup_clone.hide();
                }
            });
        }

        // Hovering an opponent's portrait in the game shows their last board
        // (like HDT/Firestone), not only hovering them in the opponents panel.
        {
            let popup = Rc::clone(&opponent_popup);
            let boards = Arc::clone(&opponent_boards);
            let list = Rc::clone(&opponent_list);
            glib::spawn_future_local(async move {
                while let Ok(slot) = portrait_hover_rx.recv().await {
                    // Memory says exactly which portrait is hovered: leave it
                    // to that (below). Two sources fighting showed the wrong
                    // player's board (issues #7, #8).
                    if battlegrounds_tracker::services::hs_memory::hover_works() {
                        continue;
                    }
                    // Place -> player: the game's own order from memory when
                    // there is one (the log's order lags behind the screen).
                    let places = battlegrounds_tracker::services::hs_memory::view().places;
                    let opp = slot.and_then(|k| {
                        let place = k as i32 + 1;
                        match places.iter().find(|(_, p)| *p == place) {
                            Some((id, _)) => list.opponent_by_player(*id),
                            None => list.opponent_at_place(place),
                        }
                    });
                    match opp {
                        Some(opp) => {
                            let snapshot = boards.current_snapshot(opp.player_number);
                            let hero = snapshot.as_ref().map(|s| {
                                let history = boards.history(&s.game_id, opp.player_number);
                                resolve_hero_display(s, &history)
                            });
                            popup.show(&opp.display_name, Some(opp.player_number), snapshot.as_ref(), hero.as_ref(), 0, 0);
                        }
                        None => popup.hide(),
                    }
                }
            });
        }

        // The game's memory says which portrait is hovered: show that
        // player's last board (more exact than the mouse-position guess).
        // Clicking a portrait pins its board open until clicked again or
        // closed.
        {
            let popup = Rc::clone(&opponent_popup);
            let boards = Arc::clone(&opponent_boards);
            let list = Rc::clone(&opponent_list);
            let show_for: Rc<dyn Fn(i32) -> bool> = Rc::new(move |id: i32| {
                // The game knows every player; the log only learns about
                // an opponent once you've fought them, so an opponent not
                // fought yet still gets the popup (tiers and triples from
                // the game, "Not fought yet" for the board).
                let view = battlegrounds_tracker::services::hs_memory::view();
                let mem_name = view
                    .names
                    .iter()
                    .find(|(pid, _)| *pid == id)
                    .map(|(_, n)| n.split('#').next().unwrap_or(n).to_string());
                let opp = list.opponent_by_player(id);
                let Some(name) = mem_name.or_else(|| opp.as_ref().map(|o| o.display_name.clone())) else {
                    return false;
                };
                // Your own portrait: nothing to show.
                if opp.is_none() && battlegrounds_tracker::services::session::own_name().as_deref() == Some(name.as_str()) {
                    return false;
                }
                let snapshot = boards.current_snapshot(id);
                let hero = snapshot.as_ref().map(|s| {
                    let history = boards.history(&s.game_id, id);
                    resolve_hero_display(s, &history)
                });
                popup.show(&name, Some(id), snapshot.as_ref(), hero.as_ref(), 0, 0);
                true
            });
            let popup = Rc::clone(&opponent_popup);
            let show = Rc::clone(&show_for);
            let rx = battlegrounds_tracker::services::hs_memory::hover_receiver();
            glib::spawn_future_local(async move {
                while let Ok(player) = rx.recv().await {
                    popup.set_hovered(player);
                    let shown = player.is_some_and(|id| show(id));
                    if !shown {
                        match popup.pinned() {
                            Some(p) => {
                                show(p);
                            }
                            None => popup.hide(),
                        }
                    }
                }
            });
            // Click on a hovered portrait: pin / unpin its board.
            let popup = Rc::clone(&opponent_popup);
            let show = Rc::clone(&show_for);
            let was_down = std::cell::Cell::new(false);
            glib::timeout_add_local(Duration::from_millis(60), move || {
                use battlegrounds_tracker::ui::user_layout as ul;
                if !battlegrounds_tracker::services::minion_pool::live().in_game {
                    popup.unpin();
                    was_down.set(false);
                    return glib::ControlFlow::Continue;
                }
                let down = popup.hovered().is_some() && battlegrounds_tracker::ui::layer::left_button_down();
                if down && !was_down.get()
                    && ul::on(battlegrounds_tracker::ui::look::key::BOARD_PIN, true)
                    && let Some(h) = popup.hovered()
                {
                    popup.toggle_pin(h);
                    show(h);
                }
                was_down.set(down);
                glib::ControlFlow::Continue
            });
        }

        // Ratings next to the portraits (names from the game's memory).
        std::mem::forget(battlegrounds_tracker::ui::panels::portrait_mmr::PortraitMmr::new());
        // Tavern tier and main tribe next to the portraits, lobby tribes row.
        std::mem::forget(battlegrounds_tracker::ui::panels::portrait_tribes::PortraitTribes::new());

        // The new look's column (turn, ☰ menu, tribes, deity, anomaly,
        // session) and what its menu does.
        std::mem::forget(battlegrounds_tracker::ui::panels::column::Column::new());
        {
            use battlegrounds_tracker::ui::look;
            use battlegrounds_tracker::ui::panels::ActiveGuide;
            let bar = Rc::clone(&control_bar);
            look::register("hero_guide", move || {
                let next = if bar.active_guide() == ActiveGuide::HeroGuide { ActiveGuide::None } else { ActiveGuide::HeroGuide };
                bar.set_active_guide(next);
            });
            let bar = Rc::clone(&control_bar);
            look::register("opponents", move || bar.set_opponents_panel_expanded(!bar.opponents_panel_expanded()));
            look::register("history", battlegrounds_tracker::ui::panels::history_window::open);
            look::register("reset_session", battlegrounds_tracker::services::session::reset_now);
            let app_quit = gtk_app.clone();
            look::register("quit", move || app_quit.quit());
            // Switching between the column and loose panels shows the bar
            // again (or hides it).
            let bar = Rc::clone(&control_bar);
            look::register("look_changed", move || {
                if look::column() {
                    bar.hide();
                } else if battlegrounds_tracker::services::minion_pool::live().in_game {
                    bar.show();
                }
            });
            look::apply();
        }
        battlegrounds_tracker::services::history_import::start();
    // Optional search hotkey (off by default): watch the key's state and
    // open the minion search when it goes down.
    {
        let was_down = std::cell::Cell::new(false);
        glib::timeout_add_local(std::time::Duration::from_millis(70), move || {
            use battlegrounds_tracker::ui::{look, user_layout as ul};
            if !ul::on(look::key::SEARCH_HOTKEY, false) {
                was_down.set(false);
                return glib::ControlFlow::Continue;
            }
            let sym = match ul::choice(look::key::SEARCH_KEY, "F3").as_str() {
                "F2" => 0xffbf,
                "F4" => 0xffc1,
                "F6" => 0xffc3,
                "F7" => 0xffc4,
                "F8" => 0xffc5,
                "F9" => 0xffc6,
                _ => 0xffc0,
            };
            let down = battlegrounds_tracker::ui::layer::key_down(sym);
            if down && !was_down.get() {
                look::run("search");
            }
            was_down.set(down);
            glib::ControlFlow::Continue
        });
    }

        // Create the message handler with all dependencies
        let message_handler = Rc::new(UiMessageHandler::new(
            Rc::clone(&overlay_manager),
            Rc::clone(&hero_picking_window),
            Rc::clone(&composition_window),
            Rc::clone(&control_bar),
            Rc::clone(&opponent_list),
            Rc::clone(&opponent_popup),
            Rc::clone(&odds_window),
            Arc::clone(&activate_viewmodel),
            Arc::clone(&activate_hero_vm),
            Arc::clone(&activate_composition_vm),
            Arc::clone(&odds_viewmodel),
            Arc::clone(&opponent_boards),
            Rc::clone(&current_geometry),
            hs_running_initial,
        ));

        // Set up periodic polling for guide toggle state
        // This polls the control bar's active_guide() to switch between hero guide and composition guide
        {
            let control_bar_poll = Rc::clone(&control_bar);
            let hero_window_poll = Rc::clone(&hero_picking_window);
            let comp_window_poll = Rc::clone(&composition_window);
            let last_guide = Rc::new(std::cell::Cell::new(ActiveGuide::None));

            glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
                let current_guide = control_bar_poll.active_guide();

                // Only act on changes to avoid unnecessary show/hide calls
                if current_guide != last_guide.get() {
                    last_guide.set(current_guide);

                    match current_guide {
                        ActiveGuide::None => {
                            debug!("Hiding all guide panels");
                            hero_window_poll.hide();
                            comp_window_poll.hide();
                        }
                        ActiveGuide::HeroGuide => {
                            debug!("Switching to Hero Guide panel");
                            comp_window_poll.hide();
                            hero_window_poll.show();
                        }
                        ActiveGuide::CompositionGuide => {
                            debug!("Switching to Composition Guide panel");
                            hero_window_poll.hide();
                            comp_window_poll.show();
                        }
                    }
                }

                glib::ControlFlow::Continue
            });
        }

        // Set up periodic polling for opponents panel toggle state
        // This polls the control bar's opponents_panel_expanded() to control opponent list visibility
        {
            let control_bar_poll = Rc::clone(&control_bar);
            let opponent_list_poll = Rc::clone(&opponent_list);
            let last_expanded = Rc::new(std::cell::Cell::new(false));

            glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
                let current_expanded = control_bar_poll.opponents_panel_expanded();

                // Only act on changes to avoid unnecessary calls
                if current_expanded != last_expanded.get() {
                    last_expanded.set(current_expanded);
                    opponent_list_poll.set_expanded(current_expanded);
                }

                glib::ControlFlow::Continue
            });
        }

        // The Battlegrounds menu on screen means no game is running: close
        // out a game whose end the log didn't show.
        {
            let handler = Rc::clone(&message_handler);
            let seen = std::cell::Cell::new(
                battlegrounds_tracker::services::mmr::MENU_SEEN_GENERATION
                    .load(std::sync::atomic::Ordering::Relaxed),
            );
            glib::timeout_add_local(std::time::Duration::from_secs(1), move || {
                let now = battlegrounds_tracker::services::mmr::MENU_SEEN_GENERATION
                    .load(std::sync::atomic::Ordering::Relaxed);
                if now != seen.get() {
                    seen.set(now);
                    handler.on_menu_seen();
                }
                glib::ControlFlow::Continue
            });
        }

        // Set up message receiver in the glib main context
        let rx_clone = rx.clone();
        glib::spawn_future_local(async move {
            while let Ok(message) = rx_clone.recv().await {
                message_handler.handle(message);
            }
            debug!("UI message channel closed");
        });
    });

    app.connect_shutdown(|_app| {
        info!("GTK4 application shutdown");
    });

    // Run the GTK4 main loop
    let code = app.run();
    // Exit right away: waiting for background threads to wind down could
    // leave a copy running without a window.
    std::process::exit(if code == glib::ExitCode::SUCCESS { 0 } else { 1 });
}

/// Load CSS stylesheet for panel styling.
/// Holds `~/bglnx-tracker/tracker.lock` while this copy runs; None when
/// another copy still holds it after a few seconds.
fn single_instance_lock() -> Option<File> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    let dir = PathBuf::from(home).join("bglnx-tracker");
    let _ = std::fs::create_dir_all(&dir);
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("tracker.lock"))
        .ok()?;
    for _ in 0..40 {
        match file.try_lock() {
            Ok(()) => return Some(file),
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(std::time::Duration::from_millis(250)),
            // Locking unsupported here: don't block the tracker over it.
            Err(_) => return Some(file),
        }
    }
    None
}

fn load_panel_css() {
    use battlegrounds_tracker::ui::panels::opponent_board_popup::OpponentBoardPopup;
    use battlegrounds_tracker::ui::panels::opponent_list::opponent_list_css;

    let css = gtk4::CssProvider::new();

    // Combine panel CSS with popup CSS and opponent list CSS
    let panel_css = r"
        .panel {
            background-color: rgba(0, 0, 0, 0.7);
            border-radius: 8px;
            padding: 8px 12px;
        }

        .turn-counter-panel {
            background-color: rgba(30, 30, 30, 0.85);
            border: 1px solid rgba(255, 255, 255, 0.2);
        }

        .turn-counter-label {
            color: #ffffff;
            font-size: 18px;
            font-weight: bold;
            font-family: monospace;
        }
        ";

    let popup_css = OpponentBoardPopup::apply_css();
    let opponent_css = opponent_list_css();
    let combined_css = format!("{}\n{}\n{}", panel_css, popup_css, opponent_css);

    css.load_from_string(&combined_css);

    gtk4::style_context_add_provider_for_display(
        &gtk4::gdk::Display::default().expect("Could not get default display"),
        &css,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

/// Fetch hero info from HSReplay API and send to UI.
///
/// Uses the public hero guides endpoint (no authentication required).
/// Note: Premium tier stats would require OAuth authentication which is
/// not currently implemented, so we use guides as a fallback.
async fn fetch_hero_stats(
    choices: Vec<HeroChoice>,
    tx: async_channel::Sender<UiCommand>,
    card_db: Arc<CardDatabase>,
    client: Arc<HSReplayClient>,
) {
    // Resolve CardIDs to base hero DBF IDs using the card database.
    // This handles skin variants by mapping them to their base hero.
    let card_id_to_dbf_id: Vec<(String, i32)> = choices
        .iter()
        .filter_map(|c| {
            card_db
                .get_base_hero_dbf_id(&c.card_id)
                .map(|dbf_id| (c.card_id.clone(), dbf_id))
        })
        .collect();

    if card_id_to_dbf_id.is_empty() {
        warn!("Could not resolve any hero card IDs to DBF IDs - card database may not be loaded");
        let _ = tx
            .send(UiCommand::HeroPicking(HeroPickingCommand::StatsError {
                message: "Card database not available".to_string(),
            }))
            .await;
        return;
    }

    // Send DBF ID mapping to UI so it can match stats/guides to choices
    let _ = tx
        .send(UiCommand::HeroPicking(HeroPickingCommand::DbfIdsResolved {
            card_id_to_dbf_id: card_id_to_dbf_id.clone(),
        }))
        .await;

    let dbf_ids: Vec<i32> = card_id_to_dbf_id
        .iter()
        .map(|(_, dbf_id)| *dbf_id)
        .collect();

    info!(
        "Fetching hero info for {} DBF IDs: {:?}",
        dbf_ids.len(),
        dbf_ids
    );

    // Call HSReplay public API (no auth required)
    match client.get_hero_info(&dbf_ids, "enUS").await {
        Ok(hero_infos) => {
            info!("Received info for {} heroes from API", hero_infos.len());

            // Check if we have any stats (premium) or just guides (public)
            let has_stats = hero_infos.iter().any(|info| info.tier.is_some());

            if has_stats {
                // Convert HeroInfo to (dbf_id, HeroStatsDisplay) pairs for stats
                let stats: Vec<(i32, HeroStatsDisplay)> = hero_infos
                    .iter()
                    .filter(|info| info.tier.is_some())
                    .map(|info| {
                        let tier = info.tier.unwrap_or(5);
                        let avg_placement = info.avg_placement.unwrap_or(5.0);
                        let pick_rate = info.pick_rate.unwrap_or(0.0) * 100.0;

                        (
                            info.dbf_id,
                            HeroStatsDisplay::new(tier, avg_placement, pick_rate),
                        )
                    })
                    .collect();

                let _ = tx
                    .send(UiCommand::HeroPicking(HeroPickingCommand::StatsLoaded {
                        stats,
                    }))
                    .await;
            } else {
                // No stats available, send guides instead
                let guides: Vec<(i32, String)> = hero_infos
                    .iter()
                    .filter_map(|info| info.guide.as_ref().map(|g| (info.dbf_id, g.clone())))
                    .collect();

                if guides.is_empty() {
                    info!("No guides available for selected heroes");
                } else {
                    info!("Sending {} hero guides to UI", guides.len());
                }

                let _ = tx
                    .send(UiCommand::HeroPicking(HeroPickingCommand::GuidesLoaded {
                        guides,
                    }))
                    .await;
            }
        }
        Err(e) => {
            warn!("Failed to fetch hero info: {}", e);
            let _ = tx
                .send(UiCommand::HeroPicking(HeroPickingCommand::StatsError {
                    message: format!("API error: {}", e),
                }))
                .await;
        }
    }
}

/// Run the log watcher on the tokio runtime.
async fn run_log_watcher(
    log_path: PathBuf,
    tx: async_channel::Sender<UiMessage>,
    hs_running: Arc<std::sync::atomic::AtomicBool>,
    opponent_boards: Arc<OpponentBoards>,
) -> Result<()> {
    info!("Starting log watcher for: {:?}", log_path);

    // Create components
    let watcher = LogWatcher::new(&log_path);
    let parser = LogParser::new();

    // Use GameController instead of raw GameState
    // Start in catchup mode - switched to real-time when CATCHUP_COMPLETE_MARKER received
    let controller = GameController::new(true);

    // Keep the simulator's card list current (in the background).
    tokio::spawn(battlegrounds_tracker::services::simulator::refresh_sim_cards());

    // Initialize card database for CardID -> DBF ID lookups
    let mut card_db = CardDatabase::new();
    // The overlays wait for this: don't let the daily refresh hold them up.
    match card_db.load_quickly(Duration::from_secs(3)).await {
        Ok(()) => info!(
            "Card database loaded: {} cards ({} BG heroes)",
            card_db.len(),
            card_db.bg_heroes().count()
        ),
        Err(e) => warn!(
            "Failed to load card database: {} - hero stats will not work",
            e
        ),
    }
    battlegrounds_tracker::services::minion_pool::init(&card_db);
    battlegrounds_tracker::services::hs_memory::start();
    let card_db = Arc::new(card_db);

    // Initialize HSReplay API client
    let hsreplay_client = Arc::new(HSReplayClient::new());

    // Start watching
    let rx = watcher.watch().await?;
    run_log_loop(rx, tx, hs_running, opponent_boards, controller, parser, card_db, hsreplay_client).await
}

/// The log loop proper: every line the watcher hands over (a catch-up of the
/// running game first, then the live tail). Split from [`run_log_watcher`]
/// so tests can drive it with a recorded Power.log.
#[allow(clippy::too_many_arguments)]
async fn run_log_loop(
    mut rx: tokio::sync::mpsc::Receiver<String>,
    tx: async_channel::Sender<UiMessage>,
    hs_running: Arc<std::sync::atomic::AtomicBool>,
    opponent_boards: Arc<OpponentBoards>,
    mut controller: GameController,
    mut parser: LogParser,
    card_db: Arc<CardDatabase>,
    hsreplay_client: Arc<HSReplayClient>,
) -> Result<()> {
    // Persistent simulator sidecar (lazy-spawned on first combat).
    use std::sync::Arc;
    let simulator: Arc<tokio::sync::Mutex<SimulatorService>> =
        Arc::new(tokio::sync::Mutex::new(SimulatorService::default()));

    // Combat-odds dispatch wiring (sidecar + snapshot-retry state). The
    // board memory was created on the main thread and cloned in here (the
    // log loop writes snapshots; the UI popup reads them).
    let config = Config::load();
    let mut outcome_watcher = battlegrounds_tracker::services::odds_track::OutcomeWatcher::default();
    let mut sim_wiring = CombatSimWiring {
        simulator,
        pending: None,
        game_id: None,
        boards: opponent_boards,
        reruns_enabled: config.mid_combat_reruns,
        latest_odds_generation: Arc::new(AtomicU64::new(0)),
        fight_input: None,
    };
    controller.set_mid_combat_reruns(config.mid_combat_reruns);

    info!("Watching for log changes... Press Ctrl+C to exit.");

    let mut lines_received = 0u64;
    let mut events_parsed = 0u64;
    let mut last_report = std::time::Instant::now();

    // Track game_id from CREATE_GAME log line (keys the opaque SQLite history)
    let mut pending_game_id: Option<String> = None;

    // Deferred catch-up snapshot captures: opponent-side state (PLAYER_ID,
    // hero, minions) often arrives a few log lines after the replayed phase
    // flip. Pending captures must survive ACROSS log events, so this list
    // lives in the log-processing loop scope — a per-event local would be
    // dropped after every event and the capture would never be fulfilled
    // (Fix 2).
    let mut deferred_catchup_captures: Vec<(i32, u32)> = Vec::new();

    loop {
        // While a combat simulation is pending, interleave log reading with
        // the retry schedule: wait until the next retry deadline OR the next
        // log line, whichever comes first. Log processing continues between
        // retries, so each attempt sees the freshest game state without any
        // shared lock.
        let line = if let Some(pending) = sim_wiring.pending.as_ref() {
            let timeout = pending
                .next_retry_at
                .saturating_duration_since(Instant::now());
            if timeout.is_zero() {
                // Gate (Fix 5): never dispatch a simulation without
                // Hearthstone running (e.g. the game closed mid-retry
                // schedule, or a stale Power.log replay). Drop the pending
                // entry — combat is over from the tracker's perspective.
                if !hs_running.load(std::sync::atomic::Ordering::SeqCst) {
                    info!(
                        "Dropping pending combat simulation (turn {}) — Hearthstone not running",
                        pending.turn
                    );
                    sim_wiring.pending = None;
                    continue;
                }
                service_pending_combat_sim(&mut sim_wiring, controller.state(), &tx);
                continue;
            }
            match tokio::time::timeout(timeout, rx.recv()).await {
                Ok(line) => line,
                Err(_elapsed) => continue, // retry deadline reached
            }
        } else if let Some(since) = PENDING_END.lock().ok().and_then(|p| p.as_ref().map(|e| e.since)) {
            // Waiting for the final fight to play out; show the end anyway
            // if the animations never report back.
            let left = END_FALLBACK.saturating_sub(since.elapsed());
            if left.is_zero() {
                finish_pending_end(&tx, "no animation end in the log");
                continue;
            }
            match tokio::time::timeout(left, rx.recv()).await {
                Ok(line) => line,
                Err(_elapsed) => continue,
            }
        } else if battlegrounds_tracker::services::minion_pool::needs_rescan() {
            // Catch up the minion list (shop, tribes) once the log goes quiet.
            match tokio::time::timeout(Duration::from_millis(450), rx.recv()).await {
                Ok(line) => line,
                Err(_elapsed) => {
                    battlegrounds_tracker::services::minion_pool::observe_state_now(controller.state());
                    continue;
                }
            }
        } else {
            rx.recv().await
        };
        let Some(line) = line else { break };
        // Check for catchup complete marker
        if line == LogWatcher::CATCHUP_COMPLETE_MARKER {
            info!(
                "Catchup complete - current state: turn={}, is_bg={}, phase={:?}",
                controller.state().bg_turn(),
                controller.state().is_battlegrounds(),
                controller.state().phase()
            );
            controller.set_catchup(false); // Switch to real-time mode
            // Fix (Bug 1): catch-up skips the real-time `GameStarted` path
            // that normally attaches the parsed game_id to the sim wiring —
            // on a mid-game restart nothing else consumes pending_game_id,
            // so attach it to the wiring here, before any live combat can
            // dispatch and warn "No game_id at combat start".
            // Take pending_game_id - it was captured during catchup when CREATE_GAME was parsed
            let game_id = pending_game_id.take();
            if let Some(ref game_id) = game_id
                && sim_wiring.game_id.as_deref() != Some(game_id.as_str())
            {
                sim_wiring.game_id = Some(game_id.clone());
                // New game (mid-game restart into a fresh game): invalidate
                // the boards from any previous session, like GameStarted does.
                sim_wiring.boards.new_game();
            }
            info!("CatchupComplete with game_id: {:?}", sim_wiring.game_id);

            // Final capture pass before the deferred list goes away: the
            // post-catchup state has every player's number and hero
            // resolved, so every still-pending snapshot must be fulfillable
            // HERE — dropping the list would silently lose the "last seen"
            // boards the opponent popup needs (Fix 2).
            let captured = fulfill_pending_catchup_captures(
                controller.state(),
                &sim_wiring,
                &deferred_catchup_captures,
            );
            deferred_catchup_captures.clear();
            if captured > 0 {
                info!("CatchupComplete: fulfilled {captured} deferred opponent snapshots");
            }

            let turn = u32::try_from(controller.state().bg_turn()).unwrap_or(0);
            let is_active = controller.state().phase().is_in_game();
            let _ = tx.send_blocking(UiCommand::Game(GameCommand::CatchupComplete {
                turn,
                is_game_active: is_active,
                game_id,
            }));

            // If game is active, also send opponent list so it displays immediately after catchup
            if is_active {
                let player_numbers = controller.state().opponent_player_numbers_by_leaderboard();
                let player_names = controller.state().opponent_names();
                if !player_numbers.is_empty() {
                    info!(
                        "Sending OpponentListUpdated after catchup: {} opponents",
                        player_numbers.len()
                    );
                    let _ = tx.send_blocking(UiCommand::Opponent(OpponentCommand::ListUpdated {
                        player_numbers,
                        player_names,
                    }));
                }
            }
            continue;
        }

        lines_received += 1;

        if is_shown_game_end(&line) {
            finish_pending_end(&tx, "final fight played out");
        }

        // Debug: Log every 100th line to see what we're receiving
        if lines_received <= 5 || lines_received.is_multiple_of(100) {
            debug!("Line {}: {}", lines_received, &line[..line.len().min(120)]);
        }

        // Check for CREATE_GAME in raw log line to extract stable game_id
        // This happens before parsing so we have access to the raw timestamp
        if line.contains("CREATE_GAME") {
            let date = get_current_date();
            if let Some(game_id) = parse_game_id_from_log_timestamp(&line, &date) {
                info!("Parsed game_id from CREATE_GAME line: {}", game_id);
                // Fix (Bug 1): attach the game_id to the sim wiring as soon
                // as it is parsed, not only on the real-time GameStarted path
                // — a mid-game catch-up has no real-time GameStarted, and
                // catch-up combat snapshots need a game_id to be recordable.
                if sim_wiring.game_id.as_deref() != Some(game_id.as_str()) {
                    sim_wiring.game_id = Some(game_id.clone());
                    sim_wiring.boards.new_game();
                }
                pending_game_id = Some(game_id);
            } else {
                warn!("Failed to parse game_id from CREATE_GAME line, will use fallback");
            }
        }

        if let Some(event) = parser.parse_line(&line) {
            events_parsed += 1;

            // Process event through controller and dispatch state changes
            process_and_dispatch(
                &mut controller,
                event,
                &tx,
                Arc::clone(&card_db),
                Arc::clone(&hsreplay_client),
                &mut pending_game_id,
                &mut sim_wiring,
                &mut deferred_catchup_captures,
            );
        }

        // How the fight ended, to check the odds against (see odds_track).
        if !controller.is_catchup() {
            let st = controller.state();
            let mine = st
                .local_player()
                .and_then(|p| p.hero_entity_id)
                .and_then(|h| st.entities().get(h))
                .and_then(|e| e.controller());
            if let Some(outcome) = outcome_watcher.line(&line, mine) {
                let turn = sim_wiring
                    .fight_input
                    .as_ref()
                    .and_then(|(i, _, _)| i["gameState"]["currentTurn"].as_i64())
                    .map_or(st.bg_turn(), |t| t as i32);
                battlegrounds_tracker::services::odds_track::set_outcome(turn, outcome);
            }
        }

        // A secret revealed in the fight: re-run from the starting snapshot.
        if sim_wiring.fight_input.is_some()
            && !controller.is_catchup()
            && controller.state().phase() == battlegrounds_tracker::core::game_state::BgPhase::Combat
            && line.contains("SHOW_ENTITY")
        {
            rerun_with_revealed_secrets(&mut sim_wiring, controller.state(), &tx);
        }

        // The fight is set up: take the boards now (see PendingCombatSim).
        if sim_wiring.pending.is_some()
            && !controller.is_catchup()
            && controller.state().phase() == battlegrounds_tracker::core::game_state::BgPhase::Combat
            && is_fight_setup_line(&line)
        {
            service_pending_combat_sim(&mut sim_wiring, controller.state(), &tx);
        }

        // Periodic stats report
        if last_report.elapsed().as_secs() >= 10 {
            debug!(
                "Stats: {} lines received, {} events parsed",
                lines_received, events_parsed
            );
            last_report = std::time::Instant::now();
        }
    }

    Ok(())
}

/// A game end the tracker has seen but not shown yet. The game decides the
/// result (`GameState` lines) up to a minute before the final fight has
/// played out on screen, so the overlay waits for the animations to catch
/// up (the `PowerTaskList` copy of the game end) before it reacts:
/// hiding early would give the result away.
struct PendingEnd {
    placement: Option<i32>,
    hero_card_id: Option<String>,
    duos: bool,
    since: Instant,
}

static PENDING_END: std::sync::Mutex<Option<PendingEnd>> = std::sync::Mutex::new(None);

/// How long to wait for the animations before showing the end anyway.
const END_FALLBACK: Duration = Duration::from_secs(240);

/// The end of the game as shown on screen (all animations done).
fn is_shown_game_end(line: &str) -> bool {
    line.contains("PowerTaskList.DebugPrintPower") && line.contains("Entity=GameEntity tag=STATE value=COMPLETE")
}

/// Shows a pending game end now: records it and hides the game panels.
fn finish_pending_end(ui_tx: &async_channel::Sender<UiMessage>, why: &str) {
    let Some(end) = PENDING_END.lock().ok().and_then(|mut p| p.take()) else { return };
    info!(
        "Game end shown ({why}, {:.0} s after the result)",
        end.since.elapsed().as_secs_f64()
    );
    battlegrounds_tracker::services::mmr::END_PENDING.store(false, Ordering::Relaxed);
    battlegrounds_tracker::services::session::record_game_end(end.placement);
    battlegrounds_tracker::services::game_history::finish(end.placement, end.hero_card_id.as_deref(), end.duos);
    battlegrounds_tracker::services::session::clear_counters();
    battlegrounds_tracker::services::minion_pool::game_ended();
    let _ = ui_tx.send_blocking(UiCommand::Game(GameCommand::Ended));
}

/// Process a log event through the GameController and dispatch resulting state changes to UI.
///
/// This function acts as an adapter between the GameController (which emits UI-neutral
/// StateChange events) and the UI layer (which expects UiMessage sends).
///
/// Special handling:
/// - `HeroChoicesAvailable`: Spawns async API fetch for hero stats
/// - `LocalPlayerIdentified`: Sets up HSReplay client with account IDs
/// - `CombatStarted`: Records the opponent board snapshot + dispatches combat odds
/// - `GameStarted`: Uses pending_game_id if available (from CREATE_GAME timestamp)
#[allow(clippy::too_many_arguments)]
fn process_and_dispatch(
    controller: &mut GameController,
    event: LogEvent,
    ui_tx: &async_channel::Sender<UiMessage>,
    card_db: Arc<CardDatabase>,
    hsreplay_client: Arc<HSReplayClient>,
    pending_game_id: &mut Option<String>,
    sim_wiring: &mut CombatSimWiring,
    deferred_catchup_captures: &mut Vec<(i32, u32)>,
) {
    use battlegrounds_tracker::services::log_parser::PlayerEvent;

    // Capture original event data we need before controller consumes it
    let hero_choices = match &event {
        LogEvent::Player(PlayerEvent::HeroChoicesAvailable { choices }) => Some(choices.clone()),
        _ => None,
    };

    // Create hero name resolver closure from CardDatabase
    let card_db_ref = Arc::clone(&card_db);
    let hero_name_resolver =
        move |card_id: &str| -> Option<String> { card_db_ref.hero_name(card_id).map(String::from) };

    // Deferred catch-up snapshot captures live in the log-processing loop
    // scope so they survive across events (see run_log_loop). The retry on
    // every subsequent catch-up event happens in the tail block below.

    // Process event through controller
    let state_changes = controller.process_event(event, Some(&hero_name_resolver));
    // Counters panel + own name for the session panel.
    battlegrounds_tracker::services::session::observe_state(controller.state());
    battlegrounds_tracker::services::session::observe_battle_tag(controller.local_battle_tag());
    battlegrounds_tracker::services::minion_pool::observe_state(controller.state());
    battlegrounds_tracker::services::game_recap::observe_live(controller.state());

    // Dispatch each state change to the UI
    for change in state_changes {
        match change {
            StateChange::GameStarted => {
                finish_pending_end(ui_tx, "a new game started");
                battlegrounds_tracker::services::odds_track::new_game();
                // Use the pending game_id from CREATE_GAME log line, or a
                // fallback — but never clobber a game_id the catch-up path
                // already attached to the wiring (mid-game restart with no
                // fresh CREATE_GAME in the real-time stream).
                let (game_id, fresh) = match pending_game_id.take() {
                    Some(gid) => (gid, true),
                    None => match sim_wiring.game_id.clone() {
                        Some(gid) => (gid, false),
                        None => {
                            warn!("No pending game_id from log timestamp, using fallback");
                            (generate_game_id(), true)
                        }
                    },
                };
                if fresh {
                    battlegrounds_tracker::services::minion_pool::new_game();
                    battlegrounds_tracker::services::game_history::new_game();
                    battlegrounds_tracker::services::game_recap::new_game();
                    // A new game invalidates any simulation pending from the previous one.
                    sim_wiring.pending = None;
                    sim_wiring.game_id = Some(game_id.clone());
                    sim_wiring.boards.new_game();
                }
                let _ = ui_tx.send_blocking(UiCommand::Game(GameCommand::Started { game_id }));
            }

            StateChange::GameEnded {
                placement,
                hero_card_id,
                duration_secs,
            } => {
                info!(
                    "Game ended - placement: {:?}, hero: {:?}, duration: {:?}s",
                    placement, hero_card_id, duration_secs
                );

                // Drop any simulation pending from the final combat.
                sim_wiring.pending = None;
                sim_wiring.fight_input = None;
                sim_wiring.game_id = None;

                // Shown once the final fight has played out (see PendingEnd).
                if let Ok(mut p) = PENDING_END.lock() {
                    *p = Some(PendingEnd {
                        placement,
                        hero_card_id,
                        duos: battlegrounds_tracker::services::minion_pool::live().duos,
                        since: Instant::now(),
                    });
                }
                battlegrounds_tracker::services::mmr::END_PENDING.store(true, Ordering::Relaxed);
            }

            StateChange::TurnAdvanced(turn) => {
                let _ = ui_tx.send_blocking(UiCommand::Game(GameCommand::TurnChanged(turn)));
            }

            StateChange::HeroSelectionStarted => {
                let _ = ui_tx.send_blocking(UiCommand::Game(GameCommand::HeroSelectionStarted));
            }

            StateChange::RecruitStarted => {
                // Combat (and with it any pending simulation) is over once
                // we are back in the shop.
                sim_wiring.pending = None;
                let _ = ui_tx.send_blocking(UiCommand::Game(GameCommand::RecruitStarted));
            }

            StateChange::WatchedCombatEnded => {
                let _ = ui_tx.send_blocking(UiCommand::Game(GameCommand::WatchedCombatEnded));
            }

            StateChange::OddsRerun { opponent_id, turn } => {
                // Dispatcher-side double gate (controller emits its own):
                // disabled or an unresolved opponent → nothing to rebuild.
                if !sim_wiring.reruns_enabled || opponent_id <= 0 {
                    debug!(
                        "Rerun trigger ignored (enabled {}, opponent {opponent_id})",
                        sim_wiring.reruns_enabled
                    );
                    continue;
                }
                let opponent_name = controller
                    .state()
                    .display_name_for(opponent_id)
                    .unwrap_or_else(|| format!("player {opponent_id}"));
                match build_battle_input(controller.state(), Some(opponent_id)) {
                    Ok(rerun_input) if is_dispatch_ready(&rerun_input) => {
                        info!(
                            "Dispatching mid-combat odds rerun vs {} (turn {}): {}",
                            opponent_name,
                            turn,
                            sim_input_summary(&rerun_input)
                        );
                        tokio::spawn(run_simulation_task(
                            Arc::clone(&sim_wiring.simulator),
                            rerun_input,
                            opponent_name.clone(),
                            ui_tx.clone(),
                            sim_wiring.next_odds_generation(),
                            Arc::clone(&sim_wiring.latest_odds_generation),
                        ));
                        // Deliberately NOT a board-memory capture: reruns
                        // are odds-display-only, the OpponentBoards "last
                        // seen board" stays the combat-start snapshot.
                    }
                    Ok(incomplete) => {
                        debug!(
                            "Mid-combat rerun skipped vs {} (not dispatch-ready): {}",
                            opponent_name,
                            sim_input_summary(&incomplete)
                        );
                    }
                    Err(e) => {
                        debug!(
                            "Mid-combat rerun skipped vs {} (turn {}): {e}",
                            opponent_name, turn
                        );
                    }
                }
            }

            StateChange::CombatStarted {
                next_opponent_id,
                is_catchup,
            } => {
                // Catch-up combat: capture the opponent's board snapshot into
                // memory (data layer) so hovering shows the board from the
                // last replayed combat — no simulation, no UI combat flip.
                if is_catchup {
                    if let Some(opponent_id) = next_opponent_id {
                        let turn = controller.state().bg_turn().max(0) as u32;
                        match try_catchup_snapshot(
                            controller.state(),
                            sim_wiring,
                            opponent_id,
                            turn,
                        ) {
                            CatchupSnapshotOutcome::Captured => {
                                // Supersede any earlier deferred attempt for
                                // this player (later combat = fresher board).
                                deferred_catchup_captures.retain(|(p, _)| *p != opponent_id);
                            }
                            CatchupSnapshotOutcome::Incomplete(e) => {
                                debug!(
                                    "Catchup opponent board incomplete vs {opponent_id} (turn {turn}): {e} — deferred"
                                );
                                deferred_catchup_captures.retain(|(p, _)| *p != opponent_id);
                                deferred_catchup_captures.push((opponent_id, turn));
                            }
                        }
                    }
                    continue;
                }

                let _ = ui_tx.send_blocking(UiCommand::Game(GameCommand::CombatStarted));

                // Only if we have the opponent ID
                if let Some(opponent_id) = next_opponent_id {
                    let turn = controller.state().bg_turn().max(0) as u32;

                    // Wait for the fight to be set up: right after the flip
                    // the opponent's board doesn't exist yet, and by the
                    // time a timer fires the whole fight has usually been
                    // logged already (only the survivors are left). The log
                    // loop takes the boards once the game has built the fight
                    // (see `is_fight_setup_line`); the timer is a fallback.
                    sim_wiring.fight_input = None;
                    sim_wiring.pending = Some(PendingCombatSim {
                        opponent_id,
                        turn,
                        failed_retries: 0,
                        next_retry_at: Instant::now() + FIGHT_SETUP_WAIT,
                    });
                }
            }

            StateChange::HeroChoicesAvailable { choices } => {
                let _ = ui_tx.send_blocking(UiCommand::HeroPicking(
                    HeroPickingCommand::ChoicesAvailable {
                        choices: choices.clone(),
                    },
                ));

                // Spawn async task to fetch hero stats from API
                let tx_clone = ui_tx.clone();
                let card_db_clone = Arc::clone(&card_db);
                let client_clone = Arc::clone(&hsreplay_client);
                tokio::spawn(async move {
                    fetch_hero_stats(choices, tx_clone, card_db_clone, client_clone).await;
                });
            }

            StateChange::HeroSelected { entity_id, card_id } => {
                let _ = ui_tx.send_blocking(UiCommand::HeroPicking(HeroPickingCommand::Selected {
                    entity_id,
                    card_id,
                }));
            }

            StateChange::OpponentListUpdated {
                player_numbers,
                player_names,
            } => {
                let _ = ui_tx.send_blocking(UiCommand::Opponent(OpponentCommand::ListUpdated {
                    player_numbers,
                    player_names,
                }));
            }

            StateChange::LocalPlayerIdentified {
                entity_id: _,
                account_hi,
                account_lo,
            } => {
                // Set up HSReplay client with account IDs for trial token activation
                let client_clone = Arc::clone(&hsreplay_client);
                tokio::spawn(async move {
                    client_clone.set_account_ids(account_hi, account_lo).await;
                });
            }

            StateChange::PlayerHealthChanged {
                player_number: _,
                health: _,
            } => {
                // Health changes are tracked in GameState but not currently sent to UI
                // This could be added to UiMessage if we want to display health overlays
            }
        }
    }

    // Special handling for HeroChoicesAvailable that needs the original choices
    // (This is handled above in the StateChange match, but kept here as comment for clarity)
    // The hero_choices capture above is now unused since we get choices from StateChange
    let _ = hero_choices; // Suppress unused warning

    if controller.is_catchup() {
        // Retry deferred catch-up snapshot captures with the fresher
        // (historical) state — opponent-side tags arrive a few lines late.
        // Incomplete boards stay deferred until they resolve; silent.
        retry_deferred_catchup_captures(controller.state(), sim_wiring, deferred_catchup_captures);
    } else {
        // Post-catch-up: stale deferred attempts would snapshot the CURRENT
        // (wrong-turn) boards; drop them.
        deferred_catchup_captures.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use battlegrounds_tracker::core::game_state::{BgPhase, BgPlayer};
    use battlegrounds_tracker::core::game_tag::GameTag;
    use battlegrounds_tracker::services::sim_mapper::SimMapperError;

    /// Fixture mirroring the real-game log: local player plus an opponent
    /// whose `player_number` is still the placeholder hero entity id (607).
    /// The `PLAYER_ID` tag for player number 5 has not arrived yet, so
    /// `player_by_number(5)` fails — exactly the diagnosed bug.
    fn state_before_player_id() -> GameState {
        let mut state = GameState::new();
        state.set_battlegrounds(true);
        state.set_phase(BgPhase::Combat);
        state.set_bg_turn(1);

        state.add_player(BgPlayer {
            entity_id: 2,
            player_number: 1,
            is_local: true,
            hero_entity_id: Some(10),
            hero_card_id: Some("TB_BaconShop_HERO_11".into()),
            name: "LocalTester".into(),
            ..Default::default()
        });
        state.add_player(BgPlayer {
            entity_id: 3,
            player_number: 607, // placeholder until PLAYER_ID arrives
            is_local: false,
            hero_entity_id: Some(607),
            hero_card_id: Some("TB_BaconShop_HERO_22".into()),
            name: "OpponentTest".into(),
            ..Default::default()
        });

        let entities = state.entities_mut();
        for (id, controller) in [(10, 2), (607, 3)] {
            let hero = entities.get_or_create(id);
            hero.set_card_id("HERO_CARD");
            hero.set_tag(GameTag::Zone, 1); // ZONE_PLAY
            hero.set_tag(GameTag::Controller, controller);
        }

        // One viable minion per side so the built input passes
        // `is_dispatch_ready` (the dispatch-retry contract).
        for (id, controller, pos, atk) in [(30, 2, 1, 2), (31, 3, 1, 3)] {
            let minion = entities.get_or_create(id);
            minion.set_card_id("BG_TEST_MINION");
            minion.set_tag(GameTag::CardId, 4); // CARDTYPE MINION
            minion.set_tag(GameTag::Zone, 1); // ZONE_PLAY
            minion.set_tag(GameTag::ZonePosition, pos);
            minion.set_tag(GameTag::Controller, controller);
            minion.set_tag(GameTag::Atk, atk);
            minion.set_tag(GameTag::Health, 4);
        }

        state.set_local_player_id(2);
        state
    }

    /// Void the boards entirely (no viable minion on either side) — mirrors
    /// the mid-scrub combat-transition state that produced guaranteed-loss
    /// inputs.
    fn strip_minions(mut state: GameState) -> GameState {
        for id in [30, 31] {
            if let Some(m) = state.entities_mut().get_mut(id) {
                m.set_tag(GameTag::Atk, 0);
                m.set_tag(GameTag::Health, 0);
            }
        }
        state
    }

    fn player_id_arrives(mut state: GameState) -> GameState {
        state
            .player_by_number_mut(607)
            .expect("placeholder opponent exists")
            .player_number = 5;
        state
    }

    fn pending_sim() -> PendingCombatSim {
        PendingCombatSim {
            opponent_id: 5,
            turn: 1,
            failed_retries: 0,
            next_retry_at: Instant::now(),
        }
    }

    #[test]
    fn retry_succeeds_on_attempt_two_after_player_number_arrives() {
        let pending = pending_sim();

        // Attempt 1: player number 5 not set yet -> snapshot must fail and
        // stay pending (no dispatch).
        let state = state_before_player_id();
        let outcome = attempt_pending_combat_sim(&pending, &state);
        let CombatSimAttempt::RetryIn(delay) = outcome else {
            panic!("expected first retry, got {outcome:?}")
        };
        assert_eq!(delay, COMBAT_SIM_RETRY_DELAYS[1]);

        // Between attempts the PLAYER_ID tag change arrives.
        let state = player_id_arrives(state);

        // Attempt 2: simulation input resolves -> dispatched.
        let pending = PendingCombatSim {
            failed_retries: 1,
            ..pending_sim()
        };
        let outcome = attempt_pending_combat_sim(&pending, &state);
        let CombatSimAttempt::Dispatch(battle_input, opponent_name) = outcome else {
            panic!("expected dispatch on attempt 2, got {outcome:?}")
        };
        assert_eq!(opponent_name, "OpponentTest");
        assert!(battle_input.get("playerBoard").is_some());
        assert!(battle_input.get("opponentBoard").is_some());
    }

    #[test]
    fn retry_schedule_gives_up_after_three_extra_attempts() {
        let state = state_before_player_id(); // player number never arrives

        let mut pending = pending_sim();

        // Attempts 1..=2: each failure schedules the next retry. The initial
        // attempt at combat start already consumed COMBAT_SIM_RETRY_DELAYS[0]
        // when the entry was armed in `process_and_dispatch`.
        for expected_delay in &COMBAT_SIM_RETRY_DELAYS[1..] {
            let outcome = attempt_pending_combat_sim(&pending, &state);
            let CombatSimAttempt::RetryIn(delay) = outcome else {
                panic!("expected retry, got {outcome:?}")
            };
            assert_eq!(delay, *expected_delay);
            pending.failed_retries += 1;
        }

        // Attempt 3: schedule exhausted -> give up.
        let outcome = attempt_pending_combat_sim(&pending, &state);
        assert!(
            matches!(outcome, CombatSimAttempt::GiveUp),
            "expected give-up, got {outcome:?}"
        );
    }

    #[test]
    fn incomplete_input_waits_within_the_retry_budget() {
        // Player number has arrived but the boards are mid-scrubbed (no
        // viable minion) -> must NOT dispatch; stays pending.
        let state = player_id_arrives(state_before_player_id());
        let state = strip_minions(state);
        let pending = PendingCombatSim {
            failed_retries: 1,
            ..pending_sim()
        };
        let outcome = attempt_pending_combat_sim(&pending, &state);
        let CombatSimAttempt::RetryIn(delay) = outcome else {
            panic!("expected retry on incomplete input, got {outcome:?}")
        };
        assert_eq!(delay, COMBAT_SIM_RETRY_DELAYS[2]);
    }

    #[test]
    fn incomplete_input_gives_up_on_the_last_attempt() {
        let state = player_id_arrives(state_before_player_id());
        let state = strip_minions(state);
        let pending = PendingCombatSim {
            failed_retries: 2, // no next delay -> final attempt
            ..pending_sim()
        };
        // A half-built board is not simulated: an empty side always "loses",
        // which showed as near-certain wrong odds. No odds this fight instead.
        let outcome = attempt_pending_combat_sim(&pending, &state);
        assert!(matches!(outcome, CombatSimAttempt::GiveUp), "got {outcome:?}");
    }

    /// No odds for a fight (here: your own side has nothing that can
    /// attack) must not cost the opponent's last-seen board (issue #8).
    #[test]
    fn opponent_board_is_kept_when_the_fight_gets_no_odds() {
        let mut state = player_id_arrives(state_before_player_id());
        if let Some(m) = state.entities_mut().get_mut(30) {
            m.set_tag(GameTag::Atk, 0);
            m.set_tag(GameTag::Health, 0);
        }
        let (mut wiring, boards) = in_memory_wiring();
        let (tx, _rx) = async_channel::unbounded();

        wiring.pending = Some(pending_sim());
        service_pending_combat_sim(&mut wiring, &state, &tx);
        assert!(wiring.pending.is_some(), "still waiting for odds");
        let first = boards.current_snapshot(5).expect("board kept on the first attempt");
        assert_eq!(first.minions.len(), 1);
        assert_eq!(first.minions[0].attack, 3);

        // Later attempts (the fight may be logged by then) don't replace it.
        if let Some(m) = state.entities_mut().get_mut(31) {
            m.set_tag(GameTag::Atk, 9);
        }
        wiring.pending = Some(PendingCombatSim { failed_retries: 2, ..pending_sim() });
        service_pending_combat_sim(&mut wiring, &state, &tx);
        assert!(wiring.pending.is_none(), "gave up on the odds");
        assert_eq!(boards.current_snapshot(5).unwrap().minions[0].attack, 3);
    }

    /// Without a game id the board is still kept (the id only groups the
    /// saved history).
    #[test]
    fn opponent_board_is_kept_without_a_game_id() {
        let state = player_id_arrives(state_before_player_id());
        let (mut wiring, boards) = in_memory_wiring();
        wiring.game_id = None;
        let (tx, _rx) = async_channel::unbounded();
        wiring.pending = Some(pending_sim());
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async { service_pending_combat_sim(&mut wiring, &state, &tx) });
        assert!(boards.current_snapshot(5).is_some());
    }

    #[test]
    fn dispatch_ready_input_produces_a_useful_summary_line() {
        let state = player_id_arrives(state_before_player_id());
        let input = build_battle_input(&state, Some(5)).expect("input resolves");
        assert!(super::is_dispatch_ready(&input));
        let summary = super::sim_input_summary(&input);
        assert!(
            summary.contains("local 1 minions [BG_TEST_MINION 2/4]"),
            "{summary}"
        );
        assert!(
            summary.contains("opp 1 minions [BG_TEST_MINION 3/4]"),
            "{summary}"
        );
        assert!(summary.contains("hpLeft local = 40"), "{summary}");
        assert!(summary.contains("turn 1"), "{summary}");
    }

    #[test]
    fn combat_start_failure_is_the_opponent_not_found_error() {
        // The initial failure at combat start is an OpponentNotFound error.
        // This is what the pending retry loop exists to recover from.
        let state = state_before_player_id();
        let err = build_battle_input(&state, Some(5)).unwrap_err();
        assert_eq!(err, SimMapperError::OpponentNotFound(5));
    }

    // =====================================================================
    // ACC2: stale-id guard — with overlapping dispatch generations only the
    // NEWEST result may update the odds viewmodel; the old test's double-
    // apply path led to a mixed panel.
    // =====================================================================

    #[test]
    fn superseded_generation_results_are_dropped_latest_wins() {
        use std::sync::atomic::AtomicU64;
        let latest = AtomicU64::new(0);
        latest.store(1, Ordering::SeqCst);
        assert!(odds_result_is_current(1, &latest));
        latest.store(2, Ordering::SeqCst);
        assert!(odds_result_is_current(2, &latest));
        // Generation 1 finished after generation 2 was dispatched: stale.
        assert!(!odds_result_is_current(1, &latest));
    }

    #[test]
    fn generation_monotonicity_over_overlapping_dispatches() {
        let (wiring, _boards) = in_memory_wiring();
        assert_eq!(wiring.next_odds_generation(), 1);
        assert_eq!(wiring.next_odds_generation(), 2);
        // Two overlapping "ids": re-sending the old one must fail the guard;
        // only the newest can reach the viewmodel.
        assert!(!odds_result_is_current(1, &wiring.latest_odds_generation));
        assert!(odds_result_is_current(2, &wiring.latest_odds_generation));
    }

    #[test]
    fn viewmodel_overlapping_results_last_written_wins_in_place() {
        use battlegrounds_tracker::ui::odds_viewmodel::OddsViewModel;
        let mut vm = OddsViewModel::new();
        vm.set_overlay_visible(true);
        vm.on_combat_started();
        // Two rerun results arriving in dispatch order (older first):
        vm.set_result("Rhokk", 95.0, 0.0, 5.0, 8_000);
        vm.set_result("Rhokk", 60.0, 5.0, 35.0, 8_000);
        assert_eq!(vm.win_pct(), Some(60.0));
        assert_eq!(vm.tie_pct(), Some(5.0));
        assert_eq!(vm.loss_pct(), Some(35.0));
        // In-place update, no hide/flicker: still a live Result in Combat.
        assert!(vm.has_result());
        assert!(!vm.is_stale());
        assert!(vm.should_show_panel());
        // Hash changed so the panel's render loop picks up the new numbers.
        let before = vm.state_hash();
        vm.set_result("Rhokk", 60.0, 5.0, 35.0, 8_000);
        assert_eq!(before, vm.state_hash());
        vm.set_result("Rhokk", 61.0, 5.0, 34.0, 8_000);
        assert_ne!(before, vm.state_hash());
    }

    // =====================================================================
    // Fix 2: catchup deferred captures must survive across events and be
    // fulfilled at CatchupComplete (previously the pending list was a
    // function-local Vec dropped after every log event).
    // =====================================================================

    fn in_memory_wiring() -> (
        CombatSimWiring,
        Arc<battlegrounds_tracker::services::opponent_board::OpponentBoards>,
    ) {
        let boards =
            Arc::new(battlegrounds_tracker::services::opponent_board::OpponentBoards::new(None));
        let wiring = CombatSimWiring {
            simulator: Arc::new(tokio::sync::Mutex::new(SimulatorService::default())),
            pending: None,
            game_id: Some("game_test".into()),
            boards: Arc::clone(&boards),
            reruns_enabled: true,
            latest_odds_generation: Arc::new(AtomicU64::new(0)),
            fight_input: None,
        };
        (wiring, boards)
    }

    #[test]
    fn catchup_deferred_capture_survives_and_fulfills_when_player_id_arrives() {
        let (wiring, boards) = in_memory_wiring();
        let state = state_before_player_id();
        let mut deferred: Vec<(i32, u32)> = Vec::new();

        // Catchup combat vs player number 5 — unmapped yet (placeholder 607).
        match try_catchup_snapshot(&state, &wiring, 5, 1) {
            CatchupSnapshotOutcome::Incomplete(_) => deferred.push((5, 1)),
            CatchupSnapshotOutcome::Captured => panic!("must not capture yet"),
        }

        // A later catchup event replays the PLAYER_ID tag: the per-event
        // retry (with a shared pending list) must fulfil the capture.
        let state = player_id_arrives(state);
        retry_deferred_catchup_captures(&state, &wiring, &mut deferred);

        assert!(
            deferred.is_empty(),
            "capture must be fulfilled, got {deferred:?}"
        );
        assert!(
            boards.current_snapshot(5).is_some(),
            "player 5 has a snapshot"
        );
        assert_eq!(boards.current_snapshot(5).unwrap().turn, 1);
    }

    #[test]
    fn catchup_complete_final_pass_fulfills_every_pending_snapshot() {
        let (wiring, boards) = in_memory_wiring();
        let state = state_before_player_id();
        let mut deferred: Vec<(i32, u32)> = Vec::new();

        // Both combat snapshots deferred early (player number unmapped).
        assert!(matches!(
            try_catchup_snapshot(&state, &wiring, 5, 2),
            CatchupSnapshotOutcome::Incomplete(_)
        ));
        deferred.push((5, 2));

        // At catchup completion every player number is resolved — the
        // final capture pass must fulfil every pending snapshot.
        let state = player_id_arrives(state);
        let captured = fulfill_pending_catchup_captures(&state, &wiring, &deferred);
        assert_eq!(captured, 1);
        assert!(boards.current_snapshot(5).is_some());
        assert_eq!(boards.current_snapshot(5).unwrap().turn, 2);
    }

    // =====================================================================
    // Replay-style regression test: replay the mid-game fixture exactly the
    // way run_log_loop does (CREATE_GAME pickup + per-event dispatch with a
    // SHARED deferred list), then emulate CatchupComplete's final capture
    // pass. After catchup, every opponent must have a board snapshot.
    // =====================================================================
    #[test]
    fn replay_mid_game_fixture_every_opponent_has_snapshot_after_catchup() {
        use tokio::runtime::Runtime;
        Runtime::new().unwrap().block_on(async {
            use battlegrounds_tracker::services::log_parser::LogParser;
            use std::fs::File;
            use std::io::BufRead;

            let path = "tests/fixtures/mid_game_catchup_turn7.log";
            let (tx, _rx) = async_channel::unbounded();
            let mut controller = GameController::new(true);
            let card_db = Arc::new(CardDatabase::new());
            let client = Arc::new(HSReplayClient::new());
            let (mut wiring, boards) = in_memory_wiring();
            wiring.game_id = None; // only attached at CatchupComplete, like mid-game restart
            let mut pending_game_id = None;
            let mut deferred_catchup_captures: Vec<(i32, u32)> = Vec::new();

            let file = File::open(path).expect("fixture exists");
            let mut parser = LogParser::new();
            for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
                if line.contains("CREATE_GAME") {
                    let date = get_current_date();
                    if let Some(game_id) = parse_game_id_from_log_timestamp(&line, &date) {
                        // Mirror the fixed log loop: attach the game_id to the
                        // wiring the moment CREATE_GAME is parsed.
                        wiring.game_id = Some(game_id.clone());
                        wiring.boards.new_game();
                        pending_game_id = Some(game_id);
                    }
                }
                if let Some(event) = parser.parse_line(&line) {
                    process_and_dispatch(
                        &mut controller,
                        event,
                        &tx,
                        Arc::clone(&card_db),
                        Arc::clone(&client),
                        &mut pending_game_id,
                        &mut wiring,
                        &mut deferred_catchup_captures,
                    );
                }
            }

            // Emulate the CatchupComplete marker tail: attach pending game_id,
            // final capture pass, clear.
            // NOTE: depending on the fixture's PLAYER_ID ordering, snapshots may
            // be captured immediately or deferred-then-fulfilled (the deferred
            // path has dedicated unit tests above). Either way, after the final
            // capture pass every opponent must have a snapshot.
            if let Some(game_id) = pending_game_id.take()
                && wiring.game_id.as_deref() != Some(game_id.as_str())
            {
                wiring.game_id = Some(game_id);
                wiring.boards.new_game();
            }
            fulfill_pending_catchup_captures(
                controller.state(),
                &wiring,
                &deferred_catchup_captures,
            );
            deferred_catchup_captures.clear();

            let opponents = controller.state().opponent_player_numbers_by_leaderboard();
            assert!(
                opponents.len() >= 2,
                "fixture must have multiple opponents, got {opponents:?}"
            );
            for &n in &opponents {
                assert!(
                    boards.current_snapshot(n).is_some(),
                    "opponent {n} must have a snapshot after catchup"
                );
            }
        });
    }

    #[test]
    #[ignore]
    fn debug_print_board_snapshots_per_combat() {
        use tokio::runtime::Runtime;
        Runtime::new().unwrap().block_on(async {
            use battlegrounds_tracker::services::log_parser::LogParser;
            use std::io::BufRead;
            let path = std::env::var("DEBUG_LOG").unwrap_or("tests/fixtures/mid_game_catchup_turn7.log".into());
            let (tx, _rx) = async_channel::unbounded();
            let mut controller = GameController::new(std::env::var("DEBUG_LIVE").is_err());
            let card_db = Arc::new(CardDatabase::new());
            let client = Arc::new(HSReplayClient::new());
            let (mut wiring, boards) = in_memory_wiring();
            let mut pending_game_id = None;
            let mut deferred: Vec<(i32, u32)> = Vec::new();
            let mut parser = LogParser::new();
            let mut last: std::collections::HashMap<i32, String> = Default::default();
            for line in std::io::BufReader::new(std::fs::File::open(path).unwrap()).lines().map_while(Result::ok) {
                if line.contains("CREATE_GAME") {
                    let date = get_current_date();
                    if let Some(g) = parse_game_id_from_log_timestamp(&line, &date) {
                        wiring.game_id = Some(g.clone());
                        wiring.boards.new_game();
                        pending_game_id = Some(g);
                    }
                }
                if let Some(event) = parser.parse_line(&line) {
                    process_and_dispatch(&mut controller, event, &tx, Arc::clone(&card_db), Arc::clone(&client), &mut pending_game_id, &mut wiring, &mut deferred);
                }
                for n in 1..=8 {
                    if let Some(s) = boards.current_snapshot(n) {
                        let d = format!("turn {} hero {} minions {:?}", s.turn, s.hero_card_id, s.minions.iter().map(|m| format!("{}({}/{})", m.card_id, m.attack, m.health)).collect::<Vec<_>>());
                        if last.get(&n) != Some(&d) {
                            println!("[{}] player {n}: {d}", &line[2..15]);
                            last.insert(n, d);
                        }
                    }
                }
            }
        });
    }

    /// Replays a Power.log as if live and prints, per fight, the opponent
    /// board the tracker would capture (first dispatch-ready input).
    #[test]
    #[ignore]
    fn debug_time_catchup_full() {
        use tokio::runtime::Runtime;
        Runtime::new().unwrap().block_on(async {
            use battlegrounds_tracker::services::log_parser::LogParser;
            use std::io::{BufRead, Seek};
            let path = std::env::var("DEBUG_LOG").expect("DEBUG_LOG");
            let from: u64 = std::env::var("DEBUG_FROM").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
            let to: u64 = std::env::var("DEBUG_TO").ok().and_then(|v| v.parse().ok()).unwrap_or(u64::MAX);
            let mut f = std::fs::File::open(path).unwrap();
            f.seek(std::io::SeekFrom::Start(from)).unwrap();
            let (tx, rx) = async_channel::unbounded();
            let mut controller = GameController::new(true);
            let card_db = Arc::new(CardDatabase::new());
            let client = Arc::new(HSReplayClient::new());
            let (mut wiring, _boards) = in_memory_wiring();
            let mut pending_game_id = None;
            let mut deferred: Vec<(i32, u32)> = Vec::new();
            let mut parser = LogParser::new();
            let (mut pos, mut events, mut max_deferred, mut deferred_events) = (from, 0u64, 0usize, 0u64);
            let start = Instant::now();
            let mut last = Instant::now();
            for line in std::io::BufReader::new(f).lines().map_while(Result::ok) {
                pos += line.len() as u64 + 1;
                if pos > to { break; }
                if let Some(event) = parser.parse_line(&line) {
                    events += 1;
                    if !deferred.is_empty() { deferred_events += 1; }
                    process_and_dispatch(&mut controller, event, &tx, Arc::clone(&card_db), Arc::clone(&client),
                        &mut pending_game_id, &mut wiring, &mut deferred);
                    max_deferred = max_deferred.max(deferred.len());
                }
                if last.elapsed() > Duration::from_secs(10) {
                    last = Instant::now();
                    println!("  .. {} MB after {:?}, turn {}, deferred {:?}", (pos - from) / 1_000_000, start.elapsed(), controller.state().bg_turn(), deferred);
                }
            }
            println!("{} MB, {events} events in {:?}; ui msgs {}; max deferred {max_deferred}, events with deferred pending {deferred_events}; turn {} phase {:?} in_game {} is_bg {}",
                (pos - from) / 1_000_000, start.elapsed(), rx.len(), controller.state().bg_turn(),
                controller.state().phase(), controller.state().phase().is_in_game(), controller.state().is_battlegrounds());
        });
    }

    /// Saves the odds input of every fight in DEBUG_LOG with how the fight
    /// really ended, to DEBUG_OUT (one JSON file per fight), to score the
    /// simulator against real results.
    /// The live path end to end on DEBUG_LOG: every line goes through
    /// `process_and_dispatch` and the fight-setup check, like the log loop;
    /// prints the opponent board size recorded for each fight.
    #[test]
    #[ignore]
    fn debug_live_fight_boards() {
        use tokio::runtime::Runtime;
        unsafe { std::env::set_var("BG_SIM_NODE_PATH", "/nonexistent") };
        Runtime::new().unwrap().block_on(async {
            use battlegrounds_tracker::core::game_state::BgPhase;
            use battlegrounds_tracker::services::log_parser::LogParser;
            use std::io::BufRead;
            let path = std::env::var("DEBUG_LOG").expect("DEBUG_LOG");
            let (tx, _rx) = async_channel::unbounded();
            let mut controller = GameController::new(false);
            let card_db = Arc::new(CardDatabase::new());
            let client = Arc::new(HSReplayClient::new());
            let (mut wiring, boards) = in_memory_wiring();
            let mut pending_game_id = None;
            let mut deferred: Vec<(i32, u32)> = Vec::new();
            let mut parser = LogParser::new();
            let mut sizes = Vec::new();
            let mut watcher = battlegrounds_tracker::services::odds_track::OutcomeWatcher::default();
            let mut games = 0;
            for line in std::io::BufReader::new(std::fs::File::open(path).unwrap()).lines().map_while(Result::ok) {
                if line.contains("GameState.DebugPrintPower() - CREATE_GAME") {
                    games += 1;
                }
                {
                    let st = controller.state();
                    let mine = st.local_player().and_then(|p| p.hero_entity_id).and_then(|h| st.entities().get(h)).and_then(|e| e.controller());
                    if let Some(o) = watcher.line(&line, mine) {
                        println!("outcome g{games}_t{:02} {o:?}", st.bg_turn());
                    }
                }
                if let Some(event) = parser.parse_line(&line) {
                    process_and_dispatch(&mut controller, event, &tx, Arc::clone(&card_db), Arc::clone(&client),
                        &mut pending_game_id, &mut wiring, &mut deferred);
                }
                if let Some(p) = wiring.pending.as_ref()
                    && controller.state().phase() == BgPhase::Combat
                    && is_fight_setup_line(&line)
                {
                    let (opp, turn) = (p.opponent_id, p.turn);
                    wiring.game_id.get_or_insert_with(|| "g".into());
                    service_pending_combat_sim(&mut wiring, controller.state(), &tx);
                    if wiring.pending.is_none() {
                        let n = boards.current_snapshot(opp).map_or(0, |b| b.minions.len());
                        sizes.push(format!("t{turn}:{n}"));
                    }
                }
            }
            println!("opponent board sizes at dispatch: {}", sizes.join(" "));
        });
    }

    /// Prints Bob's shop row (as the rings see it) at each line number in
    /// DEBUG_AT (comma-separated) of DEBUG_LOG.
    #[test]
    #[ignore]
    fn debug_shop_row() {
        use std::io::BufRead;
        let path = std::env::var("DEBUG_LOG").expect("DEBUG_LOG");
        let mut at: Vec<usize> = std::env::var("DEBUG_AT").expect("DEBUG_AT").split(',').filter_map(|v| v.parse().ok()).collect();
        at.sort();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut db = CardDatabase::new();
        rt.block_on(db.load_quickly(Duration::from_secs(30))).unwrap();
        battlegrounds_tracker::services::minion_pool::init(&db);
        let mut controller = GameController::new(false);
        let mut parser = LogParser::new();
        let mut next = 0;
        for (i, line) in std::io::BufReader::new(std::fs::File::open(path).unwrap()).lines().map_while(Result::ok).enumerate() {
            if let Some(ev) = parser.parse_line(&line) {
                controller.process_event::<fn(&str) -> Option<String>>(ev, None);
            }
            if next < at.len() && i + 1 == at[next] {
                next += 1;
                battlegrounds_tracker::services::minion_pool::observe_state_now(controller.state());
                let live = battlegrounds_tracker::services::minion_pool::live();
                let row: Vec<String> = live.shop_slots.iter().map(|s| format!("{}:{}{}", s.pos, s.card_id, if s.spell { "(spell)" } else { "" })).collect();
                println!("line {} phase {:?} bg={} in_game={}: {}", i + 1, controller.state().phase(), controller.state().is_battlegrounds(), live.in_game, row.join("  "));
                let st = controller.state();
                let bob: Vec<_> = st.entities().iter().filter(|e| e.card_id().is_some_and(|c| c.starts_with("TB_BaconShopBob"))).map(|e| (e.id(), e.controller())).collect();
                let c9: Vec<_> = st.entities().iter().filter(|e| e.controller() == Some(9) && e.zone() == Some(1)).map(|e| (e.id(), e.card_id().map(str::to_string), e.get_tag(GameTag::CardId), e.get_tag(GameTag::ZonePosition))).collect();
                println!("  bob {bob:?} local {:?}\n  ctrl9 play {c9:?}", st.local_player().map(|p| p.entity_id));
                if let Some(e) = st.entities().get(42) {
                    println!("  e42 card {:?} ctrl {:?} zone {:?}", e.card_id(), e.controller(), e.zone());
                }
                let me = st.local_player().and_then(|p| st.entities().get(p.entity_id)).and_then(|e| e.get_tag(GameTag::PlayerId));
                println!("  my_pid {me:?}");
                if next == at.len() {
                    break;
                }
            }
        }
    }

    /// Runs DEBUG_LOG through the real log loop the way the app sees it:
    /// lines before DEBUG_LIVE_FROM (1-based line number, default: start)
    /// are the startup catch-up of the last game in them, the rest arrive
    /// live; stops at DEBUG_STOP (line number) and prints the last-seen
    /// board kept for every player.
    #[test]
    #[ignore]
    fn debug_real_loop_boards() {
        use std::io::BufRead;
        unsafe { std::env::set_var("BG_SIM_NODE_PATH", "/nonexistent") };
        let _ = tracing_subscriber::fmt()
            .with_env_filter(std::env::var("DEBUG_FILTER").unwrap_or("warn".into()))
            .with_test_writer()
            .try_init();
        let path = std::env::var("DEBUG_LOG").expect("DEBUG_LOG");
        let live_from: usize = std::env::var("DEBUG_LIVE_FROM").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
        let stop: usize = std::env::var("DEBUG_STOP").ok().and_then(|v| v.parse().ok()).unwrap_or(usize::MAX);
        let lines: Vec<String> = std::io::BufReader::new(std::fs::File::open(path).unwrap())
            .lines()
            .map_while(Result::ok)
            .take(stop)
            .collect();
        let live_from = live_from.saturating_sub(1).min(lines.len());
        // The watcher's catch-up: from the last CREATE_GAME before the live part.
        let catchup_start = lines[..live_from]
            .iter()
            .rposition(|l| l.contains("CREATE_GAME"))
            .map(|i| lines[..=i].iter().rposition(|l| l.contains("GameState") && l.contains("CREATE_GAME")).unwrap_or(i))
            .unwrap_or(live_from);
        let boards = Arc::new(battlegrounds_tracker::services::opponent_board::OpponentBoards::new(None));
        let (ui_tx, ui_rx) = async_channel::unbounded();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let mut db = CardDatabase::new();
        if std::env::var("DEBUG_CARDS").is_ok() {
            rt.block_on(db.load_quickly(Duration::from_secs(30))).unwrap();
            battlegrounds_tracker::services::minion_pool::init(&db);
        }
        let db = Arc::new(db);
        rt.block_on(async {
            let (line_tx, line_rx) = tokio::sync::mpsc::channel(1000);
            let feeder = tokio::spawn(async move {
                for l in &lines[catchup_start..live_from] {
                    line_tx.send(l.clone()).await.unwrap();
                }
                line_tx.send(LogWatcher::CATCHUP_COMPLETE_MARKER.to_string()).await.unwrap();
                for l in &lines[live_from..] {
                    line_tx.send(l.clone()).await.unwrap();
                }
                // Let the log go quiet so the minion list catches up.
                tokio::time::sleep(Duration::from_millis(1200)).await;
            });
            let drain = tokio::spawn(async move { while ui_rx.recv().await.is_ok() {} });
            run_log_loop(
                line_rx,
                ui_tx,
                Arc::new(std::sync::atomic::AtomicBool::new(true)),
                Arc::clone(&boards),
                GameController::new(true),
                LogParser::new(),
                Arc::clone(&db),
                Arc::new(HSReplayClient::new()),
            )
            .await
            .unwrap();
            feeder.await.unwrap();
            drain.abort();
        });
        for slot in battlegrounds_tracker::services::minion_pool::live().shop_slots {
            println!("shop slot {} {} spell={}", slot.pos, slot.card_id, slot.spell);
        }
        for n in 1..=8 {
            match boards.current_snapshot(n) {
                Some(s) => println!("player {n}: turn {} {} minions (game {})", s.turn, s.minions.len(), s.game_id),
                None => println!("player {n}: none"),
            }
        }
    }

    /// When the UI hears about each game end in DEBUG_LOG (log line number
    /// and timestamp), with the game-end deferral of the log loop.
    #[test]
    #[ignore]
    fn debug_game_end_timing() {
        use tokio::runtime::Runtime;
        unsafe { std::env::set_var("BG_SIM_NODE_PATH", "/nonexistent") };
        Runtime::new().unwrap().block_on(async {
            use battlegrounds_tracker::services::log_parser::LogParser;
            use std::io::BufRead;
            let path = std::env::var("DEBUG_LOG").expect("DEBUG_LOG");
            let (tx, rx) = async_channel::unbounded();
            let mut controller = GameController::new(false);
            let card_db = Arc::new(CardDatabase::new());
            let client = Arc::new(HSReplayClient::new());
            let (mut wiring, _boards) = in_memory_wiring();
            let mut pending_game_id = None;
            let mut deferred: Vec<(i32, u32)> = Vec::new();
            let mut parser = LogParser::new();
            for (i, line) in std::io::BufReader::new(std::fs::File::open(path).unwrap()).lines().map_while(Result::ok).enumerate() {
                if is_shown_game_end(&line) {
                    finish_pending_end(&tx, "final fight played out");
                }
                let had = PENDING_END.lock().unwrap().is_some();
                if let Some(event) = parser.parse_line(&line) {
                    process_and_dispatch(&mut controller, event, &tx, Arc::clone(&card_db), Arc::clone(&client),
                        &mut pending_game_id, &mut wiring, &mut deferred);
                }
                if !had && PENDING_END.lock().unwrap().is_some() {
                    println!("result in the log at line {} ({})", i + 1, &line[2..18]);
                }
                while let Ok(m) = rx.try_recv() {
                    if matches!(m, UiCommand::Game(GameCommand::Ended)) {
                        println!("  UI told the game ended at line {} ({})", i + 1, &line[2..18]);
                    }
                }
            }
        });
    }

    #[test]
    #[ignore]
    fn debug_dump_fights() {
        use battlegrounds_tracker::services::log_parser::LogParser;
        use battlegrounds_tracker::services::sim_mapper::{build_battle_input, is_dispatch_ready};
        use std::io::BufRead;
        let path = std::env::var("DEBUG_LOG").expect("DEBUG_LOG");
        let out = std::path::PathBuf::from(std::env::var("DEBUG_OUT").expect("DEBUG_OUT"));
        std::fs::create_dir_all(&out).unwrap();
        let mut controller = GameController::new(false);
        let mut parser = LogParser::new();
        let mut games = 0;
        let mut n: u64 = 0;
        // The fight in progress: (game, turn, my controller, input) and the
        // last hero hit seen in it: (owner, damage).
        let mut open: Option<(i32, i32, i32, serde_json::Value)> = None;
        let mut hit: Option<(i32, i32)> = None;
        let mut in_fight = false;
        let mut done: Option<(i32, i32)> = None;
        let mut saved = 0;
        let field = |line: &str, key: &str| -> Option<i32> {
            let i = line.rfind(key)? + key.len();
            line[i..].split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
        };
        for line in std::io::BufReader::new(std::fs::File::open(path).unwrap()).lines().map_while(Result::ok) {
            if line.contains("GameState.DebugPrintPower() - CREATE_GAME") {
                games += 1;
                open = None;
            }
            if line.contains("GameState.DebugPrintPower()") {
                if line.contains("Entity=GameEntity tag=BOARD_VISUAL_STATE value=2") {
                    in_fight = true;
                    hit = None;
                } else if line.contains("Entity=GameEntity tag=BOARD_VISUAL_STATE value=1") && in_fight {
                    in_fight = false;
                    if let Some((g, t, mine, input)) = open.take() {
                        let (actual, dmg) = match hit {
                            None => ("tied", 0),
                            Some((owner, d)) if owner == mine => ("lost", d),
                            Some((_, d)) => ("won", d),
                        };
                        let rec = serde_json::json!({ "game": g, "turn": t, "actual": actual, "damage": dmg, "input": input });
                        std::fs::write(out.join(format!("g{g}_t{t:02}.json")), rec.to_string()).unwrap();
                        saved += 1;
                    }
                } else if in_fight
                    && line.contains("tag=PREDAMAGE value=")
                    && line.contains("zonePos=0")
                    && line.contains("HERO")
                    && let (Some(d), Some(owner)) = (field(&line, "tag=PREDAMAGE value="), field(&line, " player="))
                    && d > 0
                {
                    hit = Some((owner, d));
                }
            }
            // DEBUG_AT=main_start: take the boards when the game reaches the
            // end of the fight setup (both boards built, nothing has happened yet);
            // otherwise every 25 events like the old live retries.
            let at_main_start = std::env::var("DEBUG_AT").is_ok_and(|v| v == "main_start");
            let main_start_now = in_fight && is_fight_setup_line(&line);
            if let Some(event) = parser.parse_line(&line) {
                let _ = controller.process_event(event, None::<&fn(&str) -> Option<String>>);
            }
            let st = controller.state();
            if std::env::var("DEBUG_HERO_LINK").is_ok() {
                let h = st.local_player().and_then(|p| p.hero_entity_id);
                thread_local!(static LAST: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) });
                if LAST.with(|l| l.replace(h)) != h {
                    println!("g{games} local hero -> {h:?} at: {}", line.trim_end().chars().skip(2).take(200).collect::<String>());
                }
            }
            if !in_fight {
                continue;
            }
            let key = (games, st.bg_turn());
            if done == Some(key) {
                continue;
            }
            n += 1;
            if at_main_start {
                if !main_start_now {
                    continue;
                }
            } else if !n.is_multiple_of(25) {
                continue;
            }
            let Some(opp) = st.next_opponent_id() else { continue };
            let mine = st
                .local_player()
                .and_then(|p| p.hero_entity_id)
                .and_then(|h| st.entities().get(h))
                .and_then(|e| e.controller());
            if let (Ok(input), Some(mine)) = (build_battle_input(st, Some(opp)), mine)
                && is_dispatch_ready(&input)
            {
                done = Some(key);
                if let Some(id) = std::env::var("DEBUG_ENTITY").ok().and_then(|v| v.parse::<i32>().ok()) {
                    println!("g{games} t{} entity {id}: {:?}", st.bg_turn(), st.entities().get(id));
                }
                if std::env::var("DEBUG_PLAYER_ENCH").is_ok() {
                    use battlegrounds_tracker::core::game_tag::GameTag as T;
                    let opp_ctrl = input["opponentBoard"]["board"][0]["entityId"].as_i64()
                        .and_then(|id| st.entities().get(id as i32)).and_then(|e| e.controller());
                    for (label, ctrl) in [("me", Some(mine)), ("opp", opp_ctrl)] {
                        let Some(ctrl) = ctrl else { continue };
                        let pent = if label == "me" {
                            st.local_player().map(|p| p.entity_id).unwrap_or(0)
                        } else {
                            st.entities().find(|e| e.card_id() == Some("Bacon_TagTransferPlayerE") && e.controller() == Some(ctrl) && e.zone() == Some(1))
                                .filter_map(|e| e.get_tag(T::Attached)).max().unwrap_or(0)
                        };
                        let tt: Vec<String> = st.entities().find(|e| e.card_id() == Some("Bacon_TagTransferPlayerE") && e.controller() == Some(ctrl) && e.zone() == Some(1)).map(|e| format!("{}:{:?}", e.id(), e.get_tag(T::Attached))).collect();
                        println!("g{games} t{} {label} ctrl {ctrl} player entity {pent} transfers {:?}", st.bg_turn(), tt);
                        let att: Vec<String> = st
                            .entities()
                            .find(|e| e.get_tag(T::Attached) == Some(pent) && e.zone() == Some(1))
                            .map(|e| format!("{}[{},{}]", e.card_id().unwrap_or("?"), e.get_tag(T::ScriptDataNum1).unwrap_or(0), e.get_tag(T::ScriptDataNum2).unwrap_or(0)))
                            .collect();
                        println!("g{games} t{} {label} player {ctrl}: {}", st.bg_turn(), att.join(" "));
                    }
                }
                if std::env::var("DEBUG_TIER").is_ok() {
                    let t = |e: Option<&battlegrounds_tracker::core::entity::Entity>| e.and_then(|e| e.get_tag(battlegrounds_tracker::core::game_tag::GameTag::PlayerTechLevel));
                    let me = st.local_player().unwrap();
                    let opp = st.player_by_number(opp).unwrap();
                    let opp_ctrl = input["opponentBoard"]["board"][0]["entityId"].as_i64().and_then(|id| st.entities().get(id as i32)).and_then(|e| e.controller());
                    let transfer = st.entities().find(|e| e.card_id() == Some("Bacon_TagTransferPlayerE") && e.controller() == opp_ctrl && e.zone() == Some(1)).max_by_key(|e| e.id());
                    let combat_heroes: Vec<String> = st.entities().find(|e| e.get_tag(battlegrounds_tracker::core::game_tag::GameTag::CardId) == Some(3) && e.zone() == Some(1)).map(|e| format!("{}:{}:{:?}:{:?}", e.id(), e.card_id().unwrap_or("?"), e.controller(), t(Some(e)))).collect();
                    println!("g{games} t{} me hero {:?} tier {:?} tracked {} player-ent {:?} | opp hero {:?} tier {:?} tracked {} transfer {:?} | heroes in play {:?}", st.bg_turn(),
                        me.hero_entity_id, t(me.hero_entity_id.and_then(|h| st.entities().get(h))), me.tavern_tier, t(st.entities().get(me.entity_id)),
                        opp.hero_entity_id, t(opp.hero_entity_id.and_then(|h| st.entities().get(h))), opp.tavern_tier, t(transfer), combat_heroes);
                }
                if std::env::var("DEBUG_HP").is_ok() {
                    use battlegrounds_tracker::core::game_tag::GameTag as T;
                    let hps: Vec<String> = st.entities().find(|e| e.get_tag(T::CardId) == Some(10)).filter(|e| e.zone() == Some(1))
                        .map(|e| format!("{}:{}:{:?}", e.id(), e.card_id().unwrap_or("?"), e.controller())).collect();
                    println!("g{games} t{} hero powers in play {:?}", st.bg_turn(), hps);
                }
                if std::env::var("DEBUG_ATTACHED").is_ok() {
                    // What hangs off each opponent minion: (card type, card id, zone).
                    for m in input["opponentBoard"]["board"].as_array().into_iter().flatten() {
                        let id = m["entityId"].as_i64().unwrap_or(0) as i32;
                        let att: Vec<String> = st
                            .entities()
                            .find(|e| e.get_tag(battlegrounds_tracker::core::game_tag::GameTag::Attached) == Some(id))
                            .map(|e| format!("{:?}:{}:{:?}", e.get_tag(battlegrounds_tracker::core::game_tag::GameTag::CardId), e.card_id().unwrap_or("?"), e.zone()))
                            .collect();
                        println!("g{games} t{} opp {} {} attached {:?}", st.bg_turn(), id, m["cardId"], att);
                    }
                }
                if std::env::var("DEBUG_SHOW_TRIGGER").is_ok() {
                    println!("g{games} t{} trigger: {}", st.bg_turn(), line.trim_end().chars().skip(2).take(150).collect::<String>());
                }
                open = Some((games, st.bg_turn(), mine, input));
            }
        }
        println!("saved {saved} fights from {games} games");
    }

    #[test]
    #[ignore]
    fn debug_replay_live_captures() {
        use battlegrounds_tracker::services::log_parser::LogParser;
        use battlegrounds_tracker::services::sim_mapper::{build_battle_input, is_dispatch_ready};
        use std::io::BufRead;
        let path = std::env::var("DEBUG_LOG").expect("DEBUG_LOG");
        let mut controller = GameController::new(false);
        let mut parser = LogParser::new();
        let mut captured_turn: Option<(i32, i32)> = None;
        let mut games = 0;
        let mut n: u64 = 0;
        for line in std::io::BufReader::new(std::fs::File::open(path).unwrap()).lines().map_while(Result::ok) {
            if line.contains("GameState.DebugPrintPower() - CREATE_GAME") {
                games += 1;
            }
            let Some(event) = parser.parse_line(&line) else { continue };
            let _ = controller.process_event(event, None::<&fn(&str) -> Option<String>>);
            let st = controller.state();
            if st.phase() != battlegrounds_tracker::core::game_state::BgPhase::Combat {
                continue;
            }
            let key = (games, st.bg_turn());
            if captured_turn == Some(key) {
                continue;
            }
            // Like the live retries (300 ms apart): not after every line.
            n += 1;
            if n % 25 != 0 {
                continue;
            }
            let Some(opp) = st.next_opponent_id() else { continue };
            if let Ok(input) = build_battle_input(st, Some(opp)) {
                if is_dispatch_ready(&input) {
                    captured_turn = Some(key);
                    let b: Vec<String> = input["opponentBoard"]["board"].as_array().unwrap().iter()
                        .map(|m| format!("{} {}/{}", m["cardId"].as_str().unwrap_or("?"), m["attack"], m["health"])).collect();
                    println!("game {} turn {} vs player {} ({}): {:?}", games, st.bg_turn(), opp,
                        input["opponentBoard"]["player"]["cardId"].as_str().unwrap_or("?"), b);
                }
            }
        }
    }

    // =====================================================================
    // Fix 3 regression: odds panel must be visible throughout a mid-game
    // catchup → combat → recruit → combat sequence once the overlay gate is
    // properly synced on CatchupComplete. Drives the OddsViewModel state
    // machine in the same order the UI message handler does.
    // =====================================================================
    #[test]
    fn odds_panel_visible_throughout_mid_game_catchup_combat_sequence() {
        use battlegrounds_tracker::ui::odds_viewmodel::{
            OddsDisplayState, OddsPhase, OddsViewModel,
        };

        let mut vm = OddsViewModel::new();

        // Mid-game restart: Hearthstone is running (gate inputs are
        // hs_running=true, bg_active=false) — panel hidden, that's correct.
        vm.set_overlay_visible(false);
        assert!(!vm.should_show_panel());

        // CatchupComplete with is_game_active=true → message handler sets
        // bg_active=true and (Bug 3 fix) calls update_odds_gate() + on_game_started().
        vm.set_overlay_visible(true);
        vm.on_game_started();
        assert!(vm.should_show_panel(), "visible after CatchupComplete");

        // Live CombatStarted → on_combat_started(): Pending in Combat phase.
        vm.on_combat_started();
        assert_eq!(vm.display_state(), &OddsDisplayState::Pending);
        assert!(vm.should_show_panel(), "visible during live combat");

        // Simulation result arrives via Computed.
        vm.set_result("Mister Clocksworth", 86.5, 11.8, 1.7, 1000);
        assert!(vm.should_show_panel(), "visible with computed odds");
        assert!(!vm.is_stale());

        // WatchedCombatEnded (PowerTaskList flip) — result goes stale-dim,
        // the panel stays shown (dimmed), never hidden.
        vm.on_watched_combat_ended();
        assert_eq!(*vm.phase(), OddsPhase::Recruit);
        assert!(vm.should_show_panel(), "stale-dim does not hide the panel");
        assert!(vm.is_stale());

        // Next combat starts: fresh Pending again, visible.
        vm.on_combat_started();
        assert!(vm.should_show_panel(), "visible for the next combat");
        assert_eq!(vm.display_state(), &OddsDisplayState::Pending);
    }
}
