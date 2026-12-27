//! Acknowledgement of asynchronous requests: actual observable state, not the API return.
use std::time::{Duration, Instant};
const BACKOFF: Duration = Duration::from_millis(125);
pub struct Ack<T> {
    pub wanted: Option<T>,
    attempts: u8,
    next: Option<Instant>,
}
impl<T> Default for Ack<T> {
    fn default() -> Self {
        Self {
            wanted: None,
            attempts: 0,
            next: None,
        }
    }
}
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub enum Step {
    Send,
    Wait,
    Done,
    GiveUp,
}
impl<T: Copy + PartialEq> Ack<T> {
    pub fn pending(&self) -> bool {
        self.next.is_some()
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn advance(&mut self, want: T, actual: bool, now: Instant) -> Step {
        if self.wanted != Some(want) {
            self.reset();
            self.wanted = Some(want);
        }
        if actual {
            self.attempts = 0;
            self.next = None;
            return Step::Done;
        }
        if self.next.is_some_and(|t| now < t) {
            return Step::Wait;
        }
        if self.attempts >= 3 {
            self.next = None;
            return Step::GiveUp;
        }
        self.attempts += 1;
        self.next = Some(now + BACKOFF);
        Step::Send
    }
}
/// A DISCOVER/geometry wake is not a request from the user to abandon the target.
/// A genuinely new, non-parked foreground window can preempt an in-flight command.
pub fn end_focus_intent(
    target: usize,
    old: usize,
    actual: usize,
    foreground_event: bool,
    parked: bool,
) -> bool {
    actual == target || (foreground_event && actual != 0 && actual != old && !parked)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn minimize_end_does_not_cancel_hotkey_focus() {
        assert!(!end_focus_intent(2, 1, 1, false, false));
        assert!(!end_focus_intent(2, 1, 1, true, false));
        assert!(!end_focus_intent(2, 1, 3, true, true));
        assert!(end_focus_intent(2, 1, 3, true, false));
        assert!(end_focus_intent(2, 1, 2, false, false));
    }
    #[test]
    fn clamped_is_not_success_and_retry_bound_is_finite() {
        let t = Instant::now();
        let mut a = Ack::default();
        for i in 0..3 {
            let now = t + BACKOFF * i;
            assert_eq!(a.advance(12, false, now), Step::Send);
            assert_eq!(a.advance(12, false, now), Step::Wait);
        }
        assert_eq!(a.advance(12, false, t + BACKOFF * 3), Step::GiveUp);
        assert!(!a.pending());
    }
    #[test]
    fn new_goal_cancels_stale_command_and_actual_ack_disarms_timer() {
        let t = Instant::now();
        let mut a = Ack::default();
        assert_eq!(a.advance(1, false, t), Step::Send);
        assert_eq!(a.advance(2, false, t), Step::Send);
        assert_eq!(a.advance(2, true, t), Step::Done);
        assert!(!a.pending());
        assert_eq!(a.advance(2, false, t), Step::Send);
    }
}
