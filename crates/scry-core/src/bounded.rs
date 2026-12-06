//! Running a program for a limited time: `gh`, `git fetch`, `ssh -G`.
//! A network that hangs must not keep the app waiting for ever. Past
//! its time the program is stopped with everything it started (the
//! `ssh` of a `git fetch`, the helper of a `gh`), and its caller says
//! so.

use std::io::{self, Read, Write};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// What a program gave before it ended.
#[derive(Debug)]
pub struct Ended {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs `command` with `input` on its standard input, for at most
/// `limit`. `None` when it was stopped for taking longer.
pub fn run(command: &mut Command, input: &[u8], limit: Duration) -> io::Result<Option<Ended>> {
    // Its own process group: stopping it stops what it started. Windows
    // has no group to stop; the program alone is stopped there.
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take();
    let input = input.to_vec();
    // Written apart, so a program that answers before it reads all of
    // its input does not wait on a full pipe. One that leaves early
    // only closes it.
    thread::spawn(move || {
        if let Some(stdin) = stdin.as_mut() {
            let _ = stdin.write_all(&input);
        }
    });
    let read = |pipe: Option<Box<dyn Read + Send>>| {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            let _ = sender.send(bytes);
        });
        receiver
    };
    let stdout = read(
        child
            .stdout
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
    );
    let stderr = read(
        child
            .stderr
            .take()
            .map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
    );
    let deadline = Instant::now() + limit;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            stop_group(child.id());
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(10));
    };
    // A program it started may still hold the pipes: what came is kept.
    let take = |receiver: mpsc::Receiver<Vec<u8>>| {
        receiver
            .recv_timeout(Duration::from_secs(2))
            .unwrap_or_default()
    };
    Ok(Some(Ended {
        status,
        stdout: take(stdout),
        stderr: take(stderr),
    }))
}

/// Stops every process of the group `group`, through `kill`: Scry has
/// no unsafe code to send the signal itself.
#[cfg(unix)]
fn stop_group(group: u32) {
    let _ = Command::new("/bin/kill")
        .args(["-KILL", "--", &format!("-{group}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(not(unix))]
fn stop_group(_: u32) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_program_gives_its_output_and_reads_its_input() {
        let ended = run(
            Command::new("/bin/sh").args(["-c", "cat; echo said >&2; exit 3"]),
            b"hello",
            Duration::from_secs(10),
        )
        .unwrap()
        .unwrap();
        assert_eq!(ended.stdout, b"hello");
        assert_eq!(ended.stderr, b"said\n");
        assert_eq!(ended.status.code(), Some(3));
    }

    #[cfg(unix)]
    #[test]
    fn a_program_past_its_time_is_stopped_with_what_it_started() {
        let started = Instant::now();
        // The shell starts a `sleep` that holds the pipes: both go.
        let ended = run(
            Command::new("/bin/sh").args(["-c", "sleep 30 & sleep 30; wait"]),
            b"",
            Duration::from_millis(300),
        )
        .unwrap();
        assert!(ended.is_none());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn what_a_program_started_is_stopped_with_it() {
        let folder = tempfile::tempdir().unwrap();
        let pid = folder.path().join("pid");
        let script = format!("sleep 30 & echo $! > '{}'; wait", pid.display());
        let ended = run(
            Command::new("/bin/sh").args(["-c", &script]),
            b"",
            Duration::from_millis(500),
        )
        .unwrap();
        assert!(ended.is_none());
        let pid = std::fs::read_to_string(&pid).unwrap();
        let alive = || {
            Command::new("/bin/kill")
                .args(["-0", pid.trim()])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while alive() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(!alive(), "the sleep it started still runs");
    }

    #[test]
    fn a_program_that_is_not_there_is_an_error() {
        assert!(
            run(
                &mut Command::new("/nowhere/gh"),
                b"",
                Duration::from_secs(1)
            )
            .is_err()
        );
    }
}
