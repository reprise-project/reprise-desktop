use std::process::ExitCode;

use reprise_encode::confine::{self, Plan};
use reprise_encode::serve;
use reprise_encode_protocol::Request;
use repriseconfine::child;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(request) = Request::from_args(&args) else {
        eprintln!(
            "usage: reprise-encode WIDTH HEIGHT CHANNELS LOSSLESS QUALITY EFFORT PROFILE_LEN BUDGET SECONDS"
        );
        return ExitCode::from(2);
    };
    child::first_oom_pick();
    let plan = Plan::new(request);
    if !child::entered("reprise-encode", confine::confine(&plan)) {
        return ExitCode::FAILURE;
    }
    let served =
        serve(&mut std::io::stdin().lock(), &mut std::io::stdout().lock(), request, plan.threads);
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("reprise-encode: {e}");
            ExitCode::FAILURE
        }
    }
}
