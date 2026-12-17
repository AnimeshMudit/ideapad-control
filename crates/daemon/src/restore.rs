//! Re-applying saved settings after boot, without holding up the service.
//!
//! The power profile goes through power-profiles-daemon, and systemd starts that only after
//! `multi-user.target`, which in turn waits for this service to come up. Restoring before the
//! service announces itself on the bus would therefore wait for something that waits for us. So the
//! restore runs in the background once we are up, and retries what failed until the profile service
//! answers.

use ideapad_control_core::control::Applied;
use std::fmt::Display;
use std::time::Duration;

pub const ATTEMPTS: u32 = 20;
pub const RETRY_EVERY: Duration = Duration::from_secs(5);

/// Run `round` (one pass over the saved settings) until nothing fails or `attempts` is used up.
/// `None` from `round` means the worker is gone: stop. Returns how many rounds ran.
pub fn restore_with_retry<E: Display>(attempts: u32, delay: Duration, mut round: impl FnMut() -> Option<Vec<(String, Result<Applied, E>)>>, mut log: impl FnMut(String)) -> u32 {
    for attempt in 1..=attempts {
        let Some(results) = round() else { return attempt };
        let mut failed = false;
        for (id, r) in results {
            match r {
                Ok(a) if a.changed => log(format!("restored {id}: {} -> {}", a.previous, a.current)),
                Ok(_) if attempt == 1 => log(format!("{id} already as saved")),
                Ok(_) => {}
                Err(e) if attempt == attempts => log(format!("could not restore {id}: {e}")),
                Err(e) => {
                    failed = true;
                    if attempt == 1 {
                        log(format!("could not restore {id} yet ({e}); will retry"));
                    }
                }
            }
            // The last attempt's failure was logged above; nothing more to retry after it.
        }
        if !failed {
            return attempt;
        }
        std::thread::sleep(delay);
    }
    attempts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(changed: bool) -> Applied {
        Applied { previous: "a".into(), current: "b".into(), changed }
    }

    type Round = Option<Vec<(String, Result<Applied, String>)>>;

    fn run(script: Vec<Round>, attempts: u32) -> (u32, Vec<String>) {
        let mut rounds = script.into_iter();
        let mut lines = Vec::new();
        let n = restore_with_retry(attempts, Duration::ZERO, || rounds.next().unwrap_or(Some(vec![("profile".into(), Err("still down".into()))])), |l| lines.push(l));
        (n, lines)
    }

    #[test]
    fn nothing_failing_means_one_round() {
        let (n, log) = run(vec![Some(vec![("profile".into(), Ok(applied(true))), ("cpu-boost".into(), Ok(applied(false)))])], 5);
        assert_eq!(n, 1);
        assert_eq!(log, vec!["restored profile: a -> b", "cpu-boost already as saved"]);
    }

    #[test]
    fn a_failure_is_retried_until_it_works_and_logged_once() {
        let fail = || Some(vec![("profile".to_string(), Err("not up".to_string()))]);
        let (n, log) = run(vec![fail(), fail(), Some(vec![("profile".into(), Ok(applied(true)))])], 10);
        assert_eq!(n, 3);
        assert_eq!(log, vec!["could not restore profile yet (not up); will retry", "restored profile: a -> b"]);
    }

    #[test]
    fn a_failure_that_never_clears_gives_up_after_the_last_attempt_and_says_so() {
        let (n, log) = run(vec![], 4);
        assert_eq!(n, 4);
        assert_eq!(log, vec!["could not restore profile yet (still down); will retry", "could not restore profile: still down"]);
    }

    #[test]
    fn a_vanished_worker_stops_the_loop() {
        let (n, log) = run(vec![None], 10);
        assert_eq!(n, 1);
        assert!(log.is_empty());
    }

    #[test]
    fn only_the_failing_setting_keeps_the_loop_going() {
        let mixed = || Some(vec![("cpu-boost".to_string(), Ok(applied(true))), ("profile".to_string(), Err("down".to_string()))]);
        let (n, log) = run(vec![mixed(), Some(vec![("profile".into(), Ok(applied(true)))])], 6);
        assert_eq!(n, 2);
        assert_eq!(log.iter().filter(|l| l.starts_with("restored cpu-boost")).count(), 1);
    }
}
