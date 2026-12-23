//! A sandbox is given a native Discord's socket only as it was at start. A new
//! sandbox sees the current one, so Desktop runs a copy of itself in one.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::{Endpoints, WRITE_TIMEOUT, connect};

/// Sent by the helper once it has reached Discord.
const READY: u8 = 1;
const WAIT: Duration = Duration::from_secs(5);
/// Every Activity change retries the connection at once, and a sandbox costs far
/// more to start than looking for a socket does.
const BETWEEN_STARTS: Duration = Duration::from_secs(10);

#[derive(Debug, Clone)]
pub struct Helper {
    command: Vec<String>,
    started: Arc<Mutex<Option<Instant>>>,
}

impl Helper {
    pub fn new(command: Vec<String>) -> Self {
        Self {
            command,
            started: Arc::default(),
        }
    }
}

pub fn command() -> Vec<String> {
    // `--watch-bus` ends the helper if Desktop dies.
    [
        "flatpak-spawn",
        "--watch-bus",
        "Parousia-Desktop",
        "--discord-relay",
    ]
    .map(String::from)
    .to_vec()
}

pub fn open(helper: &Helper) -> io::Result<UnixStream> {
    let [program, args @ ..] = helper.command.as_slice() else {
        return Err(io::ErrorKind::NotFound.into());
    };
    {
        let mut started = helper
            .started
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if started.is_some_and(|at| at.elapsed() < BETWEEN_STARTS) {
            return Err(io::ErrorKind::NotFound.into());
        }
        *started = Some(Instant::now());
    }
    let (mut ours, theirs) = UnixStream::pair()?;
    // Dropping the `Command` closes our copies of `theirs`, so the helper's exit
    // ends the stream.
    let child = Command::new(program)
        .args(args)
        .stdin(Stdio::from(OwnedFd::from(theirs.try_clone()?)))
        .stdout(Stdio::from(OwnedFd::from(theirs)))
        .spawn()?;
    let mut ready = [0];
    ours.set_read_timeout(Some(WAIT))?;
    let reached = ours.read_exact(&mut ready).is_ok() && ready == [READY];
    reap(child, !reached)?;
    if !reached {
        return Err(io::ErrorKind::NotFound.into());
    }
    ours.set_read_timeout(None)?;
    ours.set_write_timeout(Some(WRITE_TIMEOUT))?;
    Ok(ours)
}

fn reap(mut child: Child, kill: bool) -> io::Result<()> {
    if kill {
        let _ = child.kill();
    }
    thread::Builder::new()
        .name("discord-helper".into())
        .spawn(move || child.wait())?;
    Ok(())
}

/// Plain files, since `io::stdout` holds bytes back until a newline.
pub fn relay_stdio() -> io::Result<()> {
    let input = File::from(io::stdin().as_fd().try_clone_to_owned()?);
    let output = File::from(io::stdout().as_fd().try_clone_to_owned()?);
    relay(&Endpoints::discover(), input, output)
}

fn relay(
    endpoints: &Endpoints,
    mut input: impl Read + Send + 'static,
    mut output: impl Write,
) -> io::Result<()> {
    let discord = connect(endpoints)?;
    output.write_all(&[READY])?;
    let mut to_discord = discord.try_clone()?;
    thread::Builder::new()
        .name("discord-relay".into())
        .spawn(move || {
            let _ = io::copy(&mut input, &mut to_discord);
            let _ = to_discord.shutdown(std::net::Shutdown::Both);
        })?;
    io::copy(&mut &discord, &mut output)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;
    use std::sync::mpsc;

    use super::*;
    use crate::adapters::discord::ipc::{Deliver, Incoming, OP_FRAME};

    fn shell(script: &str) -> Endpoints {
        let mut endpoints = Endpoints::at(PathBuf::from("/nonexistent"));
        endpoints.helper = Some(Helper::new(["sh", "-c", script].map(String::from).to_vec()));
        endpoints
    }

    #[test]
    fn a_helper_carries_the_connection_when_no_socket_here_answers() {
        let (sender, frames) = mpsc::channel();
        let deliver: Deliver = Box::new(move |incoming| {
            let _ = sender.send(incoming);
        });
        let mut link = super::super::open(&shell(r"printf '\001'; exec cat"), deliver).unwrap();
        link.send(OP_FRAME, b"{}").unwrap();
        let next = || frames.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!(next(), Incoming::Frame(OP_FRAME, body) if body == b"{}"));
        drop(link);
        assert!(matches!(next(), Incoming::Closed));
    }

    #[test]
    fn a_helper_that_finds_no_discord_or_says_nothing_is_no_connection() {
        for script in ["exit 1", "exec sleep 60"] {
            assert_eq!(
                super::super::open(&shell(script), Box::new(|_| {}))
                    .err()
                    .map(|e| e.kind()),
                Some(io::ErrorKind::NotFound),
                "{script}"
            );
        }
    }

    #[test]
    fn a_new_sandbox_is_not_started_for_every_retry() {
        let dir = crate::app::config::tests::temp_dir("discord-helper-pace");
        let log = dir.join("starts");
        let endpoints = shell(&format!("echo x >> '{}'; exit 1", log.display()));
        for _ in 0..3 {
            assert!(super::super::open(&endpoints, Box::new(|_| {})).is_err());
        }
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "x\n");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn the_relay_says_when_it_is_connected_and_passes_bytes_both_ways() {
        let dir = crate::app::config::tests::temp_dir("discord-relay");
        let endpoints = Endpoints::at(dir.clone());
        let (mut desktop, helper) = UnixStream::pair().unwrap();
        desktop
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();

        let nothing = relay(&endpoints, io::empty(), io::sink());
        assert_eq!(
            nothing.err().map(|e| e.kind()),
            Some(io::ErrorKind::NotFound)
        );

        let listener = UnixListener::bind(dir.join("discord-ipc-0")).unwrap();
        let input = helper.try_clone().unwrap();
        let running = thread::spawn(move || relay(&endpoints, input, helper));
        let (mut discord, _) = listener.accept().unwrap();
        let mut ready = [0];
        desktop.read_exact(&mut ready).unwrap();
        assert_eq!(ready, [READY]);

        let mut heard = [0; 4];
        desktop.write_all(b"ping").unwrap();
        discord.read_exact(&mut heard).unwrap();
        assert_eq!(&heard, b"ping");
        discord.write_all(b"pong").unwrap();
        desktop.read_exact(&mut heard).unwrap();
        assert_eq!(&heard, b"pong");

        drop(discord);
        running.join().unwrap().unwrap();
        std::fs::remove_dir_all(dir).ok();
    }
}
