// Test double installed beside a throwaway copy of DevReaper, never on the
// runner's system PATH. Hold the launch while the client checks responsiveness.
use std::{env, fs, process, thread, time::Duration};

fn main() {
    let exe = env::current_exe().unwrap();
    let args: Vec<_> = env::args().skip(1).collect();
    fs::write(exe.with_extension("args"), args.join("\n")).unwrap();
    let release = exe.with_extension("release");
    for _ in 0..500 {
        if release.exists() {
            process::exit(7);
        }
        thread::sleep(Duration::from_millis(20));
    }
    process::exit(9);
}
