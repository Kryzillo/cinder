//! What the PC is busy with, for labelling a throttling event: one of Cinder's own stress tests or drive benchmarks,
//! or a game. The first two also keep each other out: only one heavy job runs at a time.

use std::sync::Mutex;

static STRESS: Mutex<Option<&'static str>> = Mutex::new(None);
static BENCH: Mutex<Option<&'static str>> = Mutex::new(None);
static GAME: Mutex<Option<String>> = Mutex::new(None);

/// Set while one of Cinder's stress tests runs ("CPU stress test"), and cleared when it ends.
pub fn set_stress(what: Option<&'static str>) {
    *STRESS.lock().unwrap() = what;
}

/// Set while a drive benchmark runs ("Drive benchmark"), and cleared when it ends.
pub fn set_bench(what: Option<&'static str>) {
    *BENCH.lock().unwrap() = what;
}

/// The stress test or drive benchmark that's running. Starting either checks this first: their loads would spoil
/// each other's figures.
pub fn heavy() -> Option<&'static str> {
    let stress = *STRESS.lock().unwrap();
    stress.or(*BENCH.lock().unwrap())
}

/// The game the session detector sees running (its library name; on Linux also a Steam game outside the library, and
/// with Game sessions off), set from its pass on the sampler's thread.
pub fn set_game(name: Option<String>) {
    *GAME.lock().unwrap() = name;
}

/// The stress test or benchmark that's running, else the game the session detector sees, when either can be told.
/// On Windows the detector names library games only, and only with Game sessions on: failing that, the program
/// whose window is in front and fills its screen. Read under the lock the window draws under (a throttling event
/// starting): it only looks, it never scans.
pub fn current() -> Option<String> {
    let busy = heavy().map(String::from).or_else(|| GAME.lock().unwrap().clone());
    #[cfg(windows)]
    let busy = busy.or_else(crate::sys::gameprocs::game_now);
    busy
}
