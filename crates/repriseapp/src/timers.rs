use std::time::Duration;

use smithay_client_toolkit::reexports::calloop::{
    LoopHandle, RegistrationToken,
    timer::{TimeoutAction, Timer},
};

pub(crate) fn once<D: 'static>(
    handle: &LoopHandle<'static, D>,
    wait: Duration,
    f: impl FnOnce(&mut D) + 'static,
) -> RegistrationToken {
    let mut f = Some(f);
    every(handle, wait, move |data| {
        if let Some(f) = f.take() {
            f(data);
        }
        TimeoutAction::Drop
    })
}

/// The first call comes after `wait`, each next one as `f` answers.
pub(crate) fn every<D: 'static>(
    handle: &LoopHandle<'static, D>,
    wait: Duration,
    mut f: impl FnMut(&mut D) -> TimeoutAction + 'static,
) -> RegistrationToken {
    // Timer::register of calloop 0.14 ends in Ok on every path.
    let armed = handle.insert_source(Timer::from_duration(wait), move |_, _, data| f(data));
    armed.expect("calloop registers every timer")
}
