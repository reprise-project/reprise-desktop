/// False when the kernel gave no thread, which is logged.
pub fn start<T: Send + 'static>(name: &str, run: impl FnOnce() -> T + Send + 'static) -> bool {
    let started = std::thread::Builder::new().name(name.into()).spawn(run);
    if let Err(e) = &started {
        log::warn!("no {name} thread: {e}");
    }
    started.is_ok()
}
