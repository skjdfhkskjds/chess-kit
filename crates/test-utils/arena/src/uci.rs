use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chess_kit_comm::uci::UciMove;
use chess_kit_primitives::Move;

/// `UciProcess` owns an isolated engine with bounded output buffering.
///
/// @type
pub struct UciProcess {
    child: Child,
    drained: Receiver<()>,
    writes: SyncSender<(String, SyncSender<Result<(), String>>)>,
    cancelled: Arc<AtomicBool>,
    stderr: Arc<Mutex<Vec<u8>>>,
    lines: Receiver<Result<String, String>>,
    timeout: Duration,
}

impl UciProcess {
    /// `launch` negotiates UCI and requires a Hash spin option in range.
    ///
    /// @param: binary - executable file
    /// @param: hash_mb - positive table size
    /// @param: timeout - positive handshake and readiness deadline
    /// @return: ready process or protocol, I/O or timeout error
    /// @side-effects: starts a child, kills and reaps it on failed negotiation
    pub fn launch(binary: &Path, hash_mb: usize, timeout: Duration) -> Result<Self, String> {
        Self::launch_cancelled(
            binary,
            hash_mb,
            timeout,
            Arc::new(AtomicBool::new(false)),
            None,
        )
    }

    pub(crate) fn launch_cancelled(
        binary: &Path,
        hash_mb: usize,
        timeout: Duration,
        cancellation: Arc<AtomicBool>,
        log: Option<&Path>,
    ) -> Result<Self, String> {
        if cancellation.load(Ordering::Acquire) {
            return Err("engine launch cancelled".into());
        }
        if hash_mb == 0 || timeout.is_zero() {
            return Err("Hash and timeout must be positive".into());
        }
        let mut child = Command::new(binary)
            .env("CHESS_KIT_HASH_MB", hash_mb.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let input = child.stdin.take().ok_or("missing child stdin")?;
        let stdout = child.stdout.take().ok_or("missing child stdout")?;
        let stderr = child.stderr.take().ok_or("missing child stderr")?;
        let (sender, lines) = mpsc::sync_channel(128);
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut bytes = Vec::new();
                let result = reader.by_ref().take(8193).read_until(b'\n', &mut bytes);
                let line = match result {
                    Ok(0) => Err("engine stdout closed".into()),
                    Ok(_) if bytes.len() > 8192 => Err("engine output line exceeds limit".into()),
                    Ok(_) => {
                        String::from_utf8(bytes).map_err(|_| "invalid UTF-8 engine output".into())
                    }
                    Err(e) => Err(e.to_string()),
                };
                let failed = line.is_err();
                if sender.send(line).is_err() || failed {
                    break;
                }
            }
        });
        let retained = Arc::new(Mutex::new(Vec::new()));
        let capture = retained.clone();
        let (done, drained) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let mut reader = stderr;
            let mut buffer = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buffer) {
                if n == 0 {
                    let _ = done.send(());
                    break;
                }
                let mut log = capture.lock().unwrap_or_else(|p| p.into_inner());
                let remaining = 16384usize.saturating_sub(log.len());
                log.extend_from_slice(&buffer[..n.min(remaining)]);
            }
        });
        let (writes, requests) = mpsc::sync_channel::<(String, SyncSender<Result<(), String>>)>(2);
        thread::spawn(move || {
            let mut input = input;
            for (command, ack) in requests {
                let result = writeln!(input, "{command}")
                    .and_then(|_| input.flush())
                    .map_err(|e| e.to_string());
                let failed = result.is_err();
                let _ = ack.send(result);
                if failed {
                    break;
                }
            }
        });
        let mut process = Self {
            child,
            writes,
            lines,
            timeout,
            cancelled: cancellation,
            stderr: retained,
            drained,
        };
        if let Err(error) = process.negotiate(hash_mb) {
            if let Some(path) = log {
                process
                    .finish(path)
                    .map_err(|e| format!("{error}, diagnostics failed: {e}"))?;
            }
            return Err(error);
        }
        Ok(process)
    }

    fn negotiate(&mut self, hash_mb: usize) -> Result<(), String> {
        self.send("uci")?;
        let deadline = Instant::now() + self.timeout;
        let mut hash_supported = false;
        loop {
            let line = self.receive(deadline)?;
            let tokens: Vec<_> = line.split_whitespace().collect();
            if tokens == ["uciok"] {
                break;
            }
            if tokens.starts_with(&["option", "name", "Hash", "type", "spin"]) {
                let min = tokens
                    .windows(2)
                    .find(|w| w[0] == "min")
                    .and_then(|w| w[1].parse::<usize>().ok());
                let max = tokens
                    .windows(2)
                    .find(|w| w[0] == "max")
                    .and_then(|w| w[1].parse::<usize>().ok());
                hash_supported =
                    matches!((min, max), (Some(a), Some(b)) if a <= hash_mb && hash_mb <= b);
            }
        }
        if !hash_supported {
            return Err("engine does not advertise requested Hash size".into());
        }
        self.send(&format!("setoption name Hash value {hash_mb}"))?;
        self.ready()?;
        Ok(())
    }

    fn send(&mut self, command: &str) -> Result<(), String> {
        self.send_until(command, Instant::now() + self.timeout)
    }

    fn send_until(&mut self, command: &str, end: Instant) -> Result<(), String> {
        if command.len() > 1024 * 1024 {
            return Err("engine command exceeds limit".into());
        }
        let (ack, done) = mpsc::sync_channel(1);
        self.writes
            .try_send((command.into(), ack))
            .map_err(|_| "engine write queue unavailable")?;
        loop {
            if self.cancelled.load(Ordering::Relaxed) {
                self.shutdown();
                return Err("engine request cancelled".into());
            }
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.shutdown();
                return Err("engine write deadline".into());
            }
            match done.recv_timeout(remaining.min(Duration::from_millis(5))) {
                Ok(result) => return result,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("engine writer disconnected".into()),
            }
        }
    }

    fn receive(&self, deadline: Instant) -> Result<String, String> {
        loop {
            if self.cancelled.load(Ordering::Relaxed) {
                return Err("engine request cancelled".into());
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("engine response deadline".into());
            }
            match self
                .lines
                .recv_timeout(remaining.min(Duration::from_millis(5)))
            {
                Ok(Ok(line)) if line.trim_start().starts_with("info string error:") => {
                    return Err(line.trim().to_string());
                }
                Ok(line) => return line,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("engine response disconnected".into()),
            }
        }
    }

    /// `cancellation` returns a token that aborts pending requests when set.
    ///
    /// @return: shared atomic cancellation token
    pub fn cancellation(&self) -> Arc<AtomicBool> {
        self.cancelled.clone()
    }

    /// `stderr_log` returns at most the first 16 KiB of engine diagnostics.
    ///
    /// @return: captured stderr bytes
    pub fn stderr_log(&self) -> Vec<u8> {
        self.stderr
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn ready(&mut self) -> Result<(), String> {
        self.send("isready")?;
        let deadline = Instant::now() + self.timeout;
        while self.receive(deadline)?.trim() != "readyok" {}
        Ok(())
    }

    /// `new_game` clears game state and waits for readiness.
    ///
    /// @return: protocol or deadline error
    /// @side-effects: sends ucinewgame and isready
    pub fn new_game(&mut self) -> Result<(), String> {
        self.send("ucinewgame")?;
        self.ready()
    }

    /// `best_move` replays the complete position and returns a coordinate reply.
    ///
    /// @param: fen - base FEN
    /// @param: history - canonical legal move history
    /// @param: go - validated UCI go arguments
    /// @param: deadline - maximum response duration
    /// @return: coordinate reply or protocol or deadline error
    /// @side-effects: sends position and go; terminates engine after timeout
    pub fn best_move(
        &mut self,
        fen: &str,
        history: &[Move],
        go: &str,
        deadline: Duration,
    ) -> Result<String, String> {
        if fen.contains(['\n', '\r']) || go.contains(['\n', '\r']) || deadline.is_zero() {
            return Err("invalid search request".into());
        }
        let args: Vec<_> = go.split_whitespace().collect();
        if !args.len().is_multiple_of(2)
            || args.is_empty()
            || !args.chunks_exact(2).all(|p| {
                matches!(
                    p[0],
                    "depth" | "movetime" | "wtime" | "btime" | "winc" | "binc" | "movestogo"
                ) && p[1].parse::<u64>().is_ok()
            })
        {
            return Err("unsupported go limits; node capability cannot be verified".into());
        }
        let end = Instant::now() + deadline;
        self.send_until(
            &format!(
                "position fen {fen} moves {}",
                history
                    .iter()
                    .map(|mv| UciMove::Move(*mv).to_string())
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            end,
        )?;
        self.send_until(&format!("go {go}"), end)?;
        loop {
            let line = match self.receive(end) {
                Ok(line) => line,
                Err(e) => {
                    self.shutdown();
                    return Err(e);
                }
            };
            let tokens: Vec<_> = line.split_whitespace().collect();
            if tokens.first() == Some(&"bestmove") {
                let coordinate = |text: &str| match text.parse::<UciMove>() {
                    Ok(UciMove::Move(mv)) => Ok(UciMove::Move(mv).to_string()),
                    _ => Err("malformed bestmove".to_string()),
                };
                return match tokens.as_slice() {
                    [_, mv] => coordinate(mv),
                    [_, mv, "ponder", reply] => {
                        coordinate(reply)?;
                        coordinate(mv)
                    }
                    _ => Err("malformed bestmove".into()),
                };
            }
        }
    }

    pub(crate) fn finish(&mut self, path: &Path) -> Result<(), String> {
        self.shutdown();
        self.drained
            .recv_timeout(Duration::from_millis(500))
            .map_err(|_| "engine stderr did not close")?;
        File::create_new(path)
            .and_then(|mut file| file.write_all(&self.stderr_log()))
            .map_err(|e| e.to_string())
    }

    fn shutdown(&mut self) {
        let (ack, _) = mpsc::sync_channel(1);
        let _ = self.writes.try_send(("stop\nquit".into(), ack));
        let until = Instant::now() + Duration::from_millis(50);
        while Instant::now() < until {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            thread::sleep(Duration::from_millis(1));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for UciProcess {
    /// @impl: Drop::drop
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::env;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::process;

    use super::*;

    #[test]
    fn fake_engine_negotiates_replies_and_is_reaped() {
        let path = env::temp_dir().join(format!("kit-uci-{}", process::id()));
        fs::write(&path, "#!/bin/sh\nwhile IFS= read -r line; do\ncase \"$line\" in\nuci) echo 'option name Hash type spin default 1 min 1 max 64'; echo uciok;;\nisready) echo readyok;;\ngo*) echo 'bestmove e2e4';;\nquit) exit;;\nesac\ndone\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        let mut engine = UciProcess::launch(&path, 4, Duration::from_secs(1)).unwrap();
        engine.new_game().unwrap();
        assert_eq!(
            engine
                .best_move("ignored", &[], "depth 1", Duration::from_secs(1))
                .unwrap(),
            "e2e4"
        );
        assert!(UciProcess::launch(&path, 128, Duration::from_secs(1)).is_err());
        drop(engine);
        fs::remove_file(path).unwrap();
    }

    fn fake(name: &str, reply: &str) -> PathBuf {
        let path = env::temp_dir().join(format!("kit-uci-{}-{name}", process::id()));
        let script = format!(
            "#!/bin/sh\nwhile IFS= read -r line; do\ncase \"$line\" in\nuci) echo 'option name Hash type spin min 1 max 64'; echo uciok;;\nisready) echo readyok;;\ngo*) {reply};;\nquit) exit;;\nesac\ndone\n"
        );
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        path
    }

    #[test]
    fn deadlines_cancellation_and_malformed_replies_stop_requests() {
        for (name, reply) in [
            ("silent", ":"),
            ("bad", "echo 'bestmove rubbish'"),
            ("trailing", "echo 'bestmove e2e4 invalid'"),
            (
                "error",
                "echo 'info string error: rejected'; echo 'bestmove e2e4'",
            ),
            ("crash", "exit 1"),
        ] {
            let path = fake(name, reply);
            let mut engine = UciProcess::launch(&path, 1, Duration::from_secs(1)).unwrap();
            assert!(
                engine
                    .best_move("ignored", &[], "depth 1", Duration::from_millis(20))
                    .is_err()
            );
            drop(engine);
            fs::remove_file(path).unwrap();
        }
        let path = fake("cancel", ":");
        let mut engine = UciProcess::launch(&path, 1, Duration::from_secs(1)).unwrap();
        assert!(
            engine
                .best_move("ignored", &[], "nodes 100", Duration::from_secs(1))
                .is_err()
        );
        let cancel = engine.cancellation();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(10));
            cancel.store(true, Ordering::Relaxed);
        });
        assert!(
            engine
                .best_move("ignored", &[], "depth 1", Duration::from_secs(1))
                .unwrap_err()
                .contains("cancelled")
        );
        drop(engine);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn diagnostics_are_bounded_and_handshake_has_a_deadline() {
        let path = fake(
            "stderr",
            "i=0; while [ $i -lt 2000 ]; do echo 'diagnostic message' >&2; i=$((i+1)); done; echo 'bestmove e2e4'",
        );
        let mut engine = UciProcess::launch(&path, 1, Duration::from_secs(1)).unwrap();
        engine
            .best_move("ignored", &[], "depth 1", Duration::from_secs(2))
            .unwrap();
        assert!(engine.stderr_log().len() <= 16384);
        drop(engine);
        fs::write(&path, "#!/bin/sh\nwhile :; do :; done\n").unwrap();
        let start = Instant::now();
        assert!(UciProcess::launch(&path, 1, Duration::from_millis(20)).is_err());
        assert!(start.elapsed() < Duration::from_secs(1));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn unresponsive_stdin_cannot_block_caller_past_deadline() {
        let path = fake("write-block", "while :; do :; done");
        let mut engine = UciProcess::launch(&path, 1, Duration::from_secs(2)).unwrap();
        engine.send("go depth 1").unwrap();
        let start = Instant::now();
        assert!(
            engine
                .send_until(
                    &"x".repeat(512 * 1024),
                    Instant::now() + Duration::from_millis(20)
                )
                .is_err()
        );
        assert!(start.elapsed() < Duration::from_secs(1));
        drop(engine);
        fs::remove_file(path).unwrap();
    }
}
