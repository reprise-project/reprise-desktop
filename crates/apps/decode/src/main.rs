use std::process::ExitCode;

use reprise_decode_protocol::{Format, Request};
use repriseconfine::child;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let request = Request::from_args(&args);
    if request.is_none() && args != ["--serve"] {
        eprintln!(
            "usage: reprise-decode jxl|avif|heic|photo LEN PIXELS SECONDS | reprise-decode --serve"
        );
        return ExitCode::from(2);
    }
    child::first_oom_pick();
    if request.is_some_and(|r| r.format == Format::Heic)
        && let Err(e) = reprise_decode::hevc::load()
    {
        eprintln!("reprise-decode: {e}");
    }
    let confined = match request {
        Some(r) => reprise_decode::confine::confine(r),
        None => reprise_decode::confine::confine_serve(),
    };
    if !child::entered("reprise-decode", confined) {
        return ExitCode::FAILURE;
    }
    let (input, output) = (&mut std::io::stdin().lock(), &mut std::io::stdout().lock());
    let served = match request {
        Some(r) => reprise_decode::serve(input, output, r),
        None => reprise_decode::svg::serve(input, output),
    };
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("reprise-decode: {e}");
            ExitCode::FAILURE
        }
    }
}
