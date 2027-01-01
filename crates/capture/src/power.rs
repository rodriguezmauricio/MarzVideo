//! Keep the computer awake while it records. The Windows call sits behind `PowerApi` so the rule
//! (hold while recording, let go after, never let go twice) is tested with a fake.
//!
//! `SetThreadExecutionState` belongs to the thread that calls it: the holder must live on one
//! long-lived thread (the "All day" runner) and be dropped there.

use std::sync::{Arc, Mutex};

/// `ES_CONTINUOUS`: the state stays until changed.
pub const ES_CONTINUOUS: u32 = 0x8000_0000;
/// `ES_SYSTEM_REQUIRED`: the system must not go to sleep by itself (the screen may still turn off).
pub const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;

/// What Windows offers: set the state flags of this thread.
pub trait PowerApi {
    /// Returns false when Windows refused.
    fn set_state(&self, flags: u32) -> bool;
}

/// Holds "system required" while alive. Dropping it gives the computer back its own sleep rules.
pub struct KeepAwake<A: PowerApi> {
    api: A,
    held: bool,
}

impl<A: PowerApi> KeepAwake<A> {
    /// Ask Windows to stay awake. `held()` says whether it agreed.
    pub fn hold(api: A) -> Self {
        let held = api.set_state(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
        KeepAwake { api, held }
    }

    pub fn held(&self) -> bool {
        self.held
    }

    /// Ask again (cheap, safe): some Windows builds drop the request after a resume.
    pub fn renew(&mut self) {
        self.held = self.api.set_state(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
    }

    fn release(&mut self) {
        if self.held {
            self.api.set_state(ES_CONTINUOUS);
            self.held = false;
        }
    }
}

impl<A: PowerApi> Drop for KeepAwake<A> {
    fn drop(&mut self) {
        self.release();
    }
}

/// The real thing on Windows.
#[cfg(windows)]
pub struct SystemPower;

#[cfg(windows)]
impl PowerApi for SystemPower {
    fn set_state(&self, flags: u32) -> bool {
        use windows::Win32::System::Power::{EXECUTION_STATE, SetThreadExecutionState};
        unsafe { SetThreadExecutionState(EXECUTION_STATE(flags)).0 != 0 }
    }
}

/// A fake that remembers every call.
#[derive(Clone, Default)]
pub struct FakePower {
    pub calls: Arc<Mutex<Vec<u32>>>,
    pub refuse: bool,
}

impl PowerApi for FakePower {
    fn set_state(&self, flags: u32) -> bool {
        self.calls.lock().unwrap().push(flags);
        !self.refuse
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_while_alive_and_lets_go_on_drop() {
        let api = FakePower::default();
        let calls = api.calls.clone();
        {
            let k = KeepAwake::hold(api);
            assert!(k.held());
            assert_eq!(*calls.lock().unwrap(), vec![ES_CONTINUOUS | ES_SYSTEM_REQUIRED]);
        }
        assert_eq!(*calls.lock().unwrap(), vec![ES_CONTINUOUS | ES_SYSTEM_REQUIRED, ES_CONTINUOUS]);
    }

    #[test]
    fn a_refused_request_is_not_released_later() {
        let api = FakePower { refuse: true, ..FakePower::default() };
        let calls = api.calls.clone();
        drop(KeepAwake::hold(api));
        assert_eq!(calls.lock().unwrap().len(), 1, "nothing was held, so nothing is given back");
    }

    #[test]
    fn renew_asks_again() {
        let api = FakePower::default();
        let calls = api.calls.clone();
        let mut k = KeepAwake::hold(api);
        k.renew();
        assert_eq!(calls.lock().unwrap().len(), 2);
        assert!(k.held());
    }
}
