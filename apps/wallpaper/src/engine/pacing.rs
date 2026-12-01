use std::time::{Duration, Instant};

/// Un único repintado pendiente puede representar varios cuadros del decodificador.
#[derive(Default)]
pub(crate) struct FrameSchedule {
    last: Option<Instant>,
    pending: Option<Instant>,
    queued: bool,
}

impl FrameSchedule {
    pub(crate) fn request(&mut self, when: Instant) {
        self.pending.get_or_insert(when);
    }

    pub(crate) fn deadline(&self, interval: Duration) -> Option<Instant> {
        if self.queued {
            return None;
        }
        let requested = self.pending?;
        Some(
            self.last
                .map_or(requested, |last| requested.max(last + interval)),
        )
    }

    pub(crate) fn queue(&mut self, now: Instant, interval: Duration) -> bool {
        if self.deadline(interval).is_some_and(|due| now >= due) {
            self.queued = true;
            return true;
        }
        false
    }

    pub(crate) fn begin(&mut self, now: Instant, interval: Duration) -> bool {
        self.queued = false;
        self.request(now);
        if self.deadline(interval).is_some_and(|due| now >= due) {
            self.last = Some(now);
            self.pending = None;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_requests_and_does_not_wake_for_unchanged_content() {
        let mut output = FrameSchedule::default();
        let start = Instant::now();
        let interval = Duration::from_millis(50);
        assert!(output.begin(start, interval));
        assert_eq!(output.deadline(interval), None);
        output.request(start + Duration::from_millis(5));
        output.request(start + Duration::from_millis(10));
        assert_eq!(output.deadline(interval), Some(start + interval));
        assert!(!output.queue(start + Duration::from_millis(20), interval));
        assert!(output.queue(start + interval, interval));
        assert!(!output.queue(start + interval, interval));
        assert!(output.begin(start + interval, interval));
        assert_eq!(output.deadline(interval), None);
    }

    #[test]
    fn operating_system_redraws_and_changed_fps_obey_the_new_limit() {
        let mut output = FrameSchedule::default();
        let start = Instant::now();
        let fast = Duration::from_millis(16);
        let slow = Duration::from_millis(200);
        assert!(output.begin(start, fast));
        output.request(start + fast);
        assert!(output.queue(start + fast, fast));
        assert!(!output.begin(start + fast, slow));
        assert_eq!(output.deadline(slow), Some(start + slow));
        assert!(output.begin(start + slow, slow));
        assert_eq!(output.deadline(slow), None);
    }

    #[test]
    fn ten_fps_presents_the_latest_source_frame_at_each_deadline() {
        let start = Instant::now();
        let interval = Duration::from_millis(100);
        let mut output = FrameSchedule::default();
        let mut presented = Vec::new();
        for source_frame in 0..=100 {
            let now = start + Duration::from_millis(10 * source_frame);
            output.request(now);
            if output.queue(now, interval) && output.begin(now, interval) {
                presented.push(source_frame);
            }
        }
        assert_eq!(presented, (0..=100).step_by(10).collect::<Vec<_>>());
    }
}
