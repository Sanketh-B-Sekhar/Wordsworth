/// Test helper: acquires an exclusive flock on a path and holds it until
/// the process exits. Used by multi-process lock tests to verify
/// cross-process lock exclusion without depending on Python or the
/// `flock` command-line utility (which may not be available on all
/// platforms).
///
/// Usage: lock_holder <lock_path>
use libc::{LOCK_EX, flock};
use std::fs::OpenOptions;
use std::os::unix::io::AsRawFd;
use std::process;
use std::thread;
use std::time::Duration;

fn main() {
    let lock_path = std::env::args()
        .nth(1)
        .expect("Usage: lock_holder <lock_path>");

    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .unwrap_or_else(|e| {
            eprintln!("Failed to open lock file '{lock_path}': {e}");
            process::exit(1);
        });

    let result = unsafe { flock(file.as_raw_fd(), LOCK_EX) };
    if result != 0 {
        eprintln!("Failed to acquire lock on '{lock_path}'");
        process::exit(1);
    }

    // Hold the lock for a few seconds, then exit.
    // The OS releases the flock when the file descriptor is closed
    // (including on process exit or crash).
    thread::sleep(Duration::from_secs(5));
}
