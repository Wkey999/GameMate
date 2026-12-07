// Standalone synthetic child, compiled into the OS temp directory by offline tests.
use std::{io::Write, time::Duration};
fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some(mode @ ("run" | "agent")) => {
            for arg in std::iter::once(mode.to_owned()).chain(args) {
                println!("{}", arg.as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>());
            }
        }
        Some("echo") => {
            for arg in args {
                println!(
                    "{}",
                    arg.as_bytes()
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>()
                );
            }
        }
        Some("flood") => {
            let a = std::thread::spawn(|| {
                for _ in 0..128 {
                    let _ = std::io::stdout().write_all(&[255; 4096]);
                }
            });
            for _ in 0..128 {
                let _ = std::io::stderr().write_all(&[b'x'; 4096]);
            }
            a.join().unwrap();
        }
        Some("hang") => std::thread::sleep(Duration::from_secs(30)),
        Some("tree") => {
            let pid_file = args.next().unwrap();
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("hang")
                .spawn()
                .unwrap();
            std::fs::write(pid_file, child.id().to_string()).unwrap();
            std::thread::sleep(Duration::from_secs(30));
        }
        _ => std::process::exit(2),
    }
}
