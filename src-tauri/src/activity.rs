//! An activity may move to another thread. The last check and the start of
//! replacement share a gate so a new operation cannot slip in between them.
use std::sync::atomic::{AtomicUsize, Ordering::AcqRel, Ordering::Acquire};

const REPLACING: usize = usize::MAX;
pub(crate) static GATE: Gate = Gate(AtomicUsize::new(0));

pub(crate) struct Gate(AtomicUsize);
pub(crate) struct Activity<'a>(&'a AtomicUsize);
pub(crate) struct Replacement<'a>(&'a AtomicUsize);

impl Gate {
    pub(crate) fn idle(&self) -> bool {
        self.0.load(Acquire) == 0
    }

    pub(crate) fn start(&self) -> Option<Activity<'_>> {
        self.0
            .try_update(AcqRel, Acquire, |n| n.checked_add(1))
            .ok()?;
        Some(Activity(&self.0))
    }

    pub(crate) fn reserve(&self) -> Option<Replacement<'_>> {
        self.0
            .compare_exchange(0, REPLACING, AcqRel, Acquire)
            .ok()?;
        Some(Replacement(&self.0))
    }
}

impl Drop for Activity<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, AcqRel);
    }
}

impl Drop for Replacement<'_> {
    fn drop(&mut self) {
        self.0.store(0, std::sync::atomic::Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_handoff_protects_recording_until_save() {
        let gate = Gate(AtomicUsize::new(0));
        let overlay = gate.start().unwrap();
        let recording = gate.start().unwrap();
        drop(overlay);
        assert!(gate.reserve().is_none());
        std::thread::scope(|s| {
            s.spawn(|| {
                assert!(gate.reserve().is_none());
                drop(recording);
            });
        });
        let swap = gate.reserve().unwrap();
        assert!(gate.start().is_none());
        assert!(gate.reserve().is_none());
        drop(swap); // replace failed, normal work can resume
        assert!(gate.start().is_some());
        assert!(gate.idle());
    }
}
