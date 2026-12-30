use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use chess_kit_primitives::{Move, SearchDepth};

use crate::{GameReferee, Player, PlayerReply, Referee, UciProcess};

/// `UciPlayer` connects isolated UCI search to the arena player contract.
///
/// @type
pub struct UciPlayer {
    process: UciProcess,
    id: String,
    log: Option<PathBuf>,
    depth_deadline: Duration,
}

impl UciPlayer {
    /// `new` launches a process with bounded handshake and fixed-depth searches.
    ///
    /// @param: binary - verified executable
    /// @param: hash_mb - required table budget
    /// @param: id - identity in game records
    /// @param: cancellation - cooperative abort signal
    /// @param: log - bounded stderr destination
    /// @param: deadline - handshake and fixed-depth request deadline
    /// @return: ready player or negotiation failure
    /// @side-effects: starts a child process and records its diagnostics
    pub fn new(
        binary: &Path,
        hash_mb: usize,
        id: &str,
        cancellation: Arc<AtomicBool>,
        log: &Path,
        deadline: Duration,
    ) -> Result<Self, String> {
        if id.trim().is_empty() {
            return Err("player id must be nonempty".into());
        }
        let process =
            UciProcess::launch_cancelled(binary, hash_mb, deadline, cancellation, Some(log))?;
        Ok(Self {
            process,
            id: id.into(),
            log: Some(log.into()),
            depth_deadline: deadline,
        })
    }

    fn request(
        &mut self,
        fen: &str,
        history: &[Move],
        go: &str,
        deadline: Duration,
    ) -> Result<PlayerReply, String> {
        let referee = Referee::from_fen(fen, history)?;
        let coordinate = self.process.best_move(fen, history, go, deadline)?;
        let mv = referee
            .legal_moves()
            .as_slice()
            .iter()
            .copied()
            .find(|mv| mv.to_string().eq_ignore_ascii_case(&coordinate))
            .ok_or("engine returned an illegal coordinate move")?;
        Ok(PlayerReply {
            mv: Some(mv),
            telemetry: None,
        })
    }
}

impl Player for UciPlayer {
    /// @impl: Player::finish
    fn finish(&mut self) -> Result<(), String> {
        if let Some(path) = self.log.take() {
            self.process.finish(&path)?;
        }
        Ok(())
    }

    /// @impl: Player::name
    fn name(&self) -> &str {
        &self.id
    }

    /// @impl: Player::reset
    fn reset(&mut self) -> Result<(), String> {
        self.process.new_game()
    }

    /// @impl: Player::choose
    fn choose(
        &mut self,
        fen: &str,
        history: &[Move],
        depth: SearchDepth,
    ) -> Result<PlayerReply, String> {
        self.request(
            fen,
            history,
            &format!("depth {}", depth.get()),
            self.depth_deadline,
        )
    }

    /// @impl: Player::choose_timed
    fn choose_timed(
        &mut self,
        fen: &str,
        history: &[Move],
        depth: SearchDepth,
        remaining: [Duration; 2],
        increment: Duration,
    ) -> Result<PlayerReply, String> {
        let referee = Referee::from_fen(fen, history)?;
        let timeout = remaining[referee.turn().idx()];
        if timeout.is_zero() {
            return Err("no time remaining".into());
        }
        let go = format!(
            "depth {} wtime {} btime {} winc {} binc {}",
            depth.get(),
            remaining[0].as_millis(),
            remaining[1].as_millis(),
            increment.as_millis(),
            increment.as_millis()
        );
        self.request(
            fen,
            history,
            &go,
            timeout.saturating_add(Duration::from_millis(250)),
        )
    }
}

impl Drop for UciPlayer {
    /// @impl: Drop::drop
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chess_kit_primitives::{Pieces, Square};

    #[test]
    fn canonical_promotion_matching_is_case_insensitive() {
        let promoted = Move::new(Square::A7, Square::A8).with_promotion(Pieces::Queen);
        assert!(promoted.to_string().eq_ignore_ascii_case("a7a8q"));
        let referee = Referee::from_fen("4k3/P7/8/8/8/8/8/4K3 w - - 0 1", &[]).unwrap();
        assert!(referee.legal_moves().as_slice().contains(&promoted));
    }
}

#[cfg(all(test, unix))]
mod process_tests {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::Ordering;

    use super::*;

    #[test]
    fn launches_timed_and_depth_players_with_promotion_and_diagnostics() {
        let root = std::env::temp_dir().join(format!("kit-process-player-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let binary = root.join("engine");
        std::fs::write(&binary, "#!/bin/sh\nwhile IFS= read -r line; do\ncase \"$line\" in\nuci) echo 'option name Hash type spin default 1 min 1 max 64'; echo uciok;;\nisready) echo readyok;;\ngo*) echo diagnostic >&2; echo 'bestmove a7a8q';;\nquit) exit;;\nesac\ndone\n").unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        let signal = Arc::new(AtomicBool::new(false));
        let log = root.join("stderr.log");
        let mut player = UciPlayer::new(
            &binary,
            1,
            "fake",
            signal.clone(),
            &log,
            Duration::from_secs(1),
        )
        .unwrap();
        player.reset().unwrap();
        let fen = "4k3/P7/8/8/8/8/8/4K3 w - - 0 1";
        assert!(
            player
                .choose(fen, &[], SearchDepth::new(1).unwrap())
                .unwrap()
                .mv
                .is_some()
        );
        assert!(
            player
                .choose_timed(
                    fen,
                    &[],
                    SearchDepth::new(1).unwrap(),
                    [Duration::from_secs(1); 2],
                    Duration::ZERO
                )
                .unwrap()
                .mv
                .is_some()
        );
        player.finish().unwrap();
        drop(player);
        assert!(
            std::fs::read_to_string(&log)
                .unwrap()
                .contains("diagnostic")
        );
        let failed = root.join("startup.log");
        std::fs::write(&binary, "#!/bin/sh\necho startup-failure >&2\nexit 1\n").unwrap();
        assert!(
            UciPlayer::new(
                &binary,
                1,
                "fake",
                signal.clone(),
                &failed,
                Duration::from_secs(1)
            )
            .is_err()
        );
        assert!(
            std::fs::read_to_string(failed)
                .unwrap()
                .contains("startup-failure")
        );
        signal.store(true, Ordering::Release);
        assert!(UciPlayer::new(&binary, 1, "fake", signal, &log, Duration::from_secs(1)).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
