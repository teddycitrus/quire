//! Alone in its file because it is about what happens first in a process.

use quire::speech::windows::voices;
use std::time::Duration;

/// The bindings keep pointers into Windows' speech, PDF and picture libraries. Those used
/// to be unloaded when the last worker thread ended, and the next call from a thread that
/// had not started COM itself, as when choosing a voice, crashed the process.
#[test]
fn system_libraries_survive_their_worker_threads() {
    for _ in 0..5 {
        let first = std::thread::spawn(|| {
            quire::shell::com();
            voices()
        })
        .join()
        .unwrap();
        assert_eq!(voices(), first);
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(std::thread::spawn(voices).join().unwrap(), first);
    }
}
