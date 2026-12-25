use std::process::ExitCode;

use reprise_decode::heapcap::Capped;
use reprise_decode_protocol::{Format, Request};

#[global_allocator]
static HEAP: Capped = Capped;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let request = Request::from_args(&args);
    if request.is_none() && args != ["--serve"] {
        eprintln!(
            "usage: reprise-decode jxl|avif|heic|photo LEN PIXELS SECONDS | reprise-decode --serve"
        );
        return ExitCode::from(2);
    }
    // The OOM killer's first pick, so it takes the decoder rather than the program that asked.
    // Raising one's own score needs no privilege.
    let _ = std::fs::write("/proc/self/oom_score_adj", "1000");
    if request.is_some_and(|r| r.format == Format::Heic)
        && let Err(e) = reprise_decode::hevc::load()
    {
        eprintln!("reprise-decode: {e}");
    }
    let confined = match request {
        Some(r) => reprise_decode::confine::confine(r),
        None => reprise_decode::confine::confine_serve(),
    };
    match confined {
        Ok(c) => {
            if !c.seccomp {
                eprintln!("reprise-decode: no seccomp filter for this architecture");
            }
            if c.landlock == 0 {
                eprintln!("reprise-decode: the kernel has no Landlock");
            }
        }
        Err(e) => {
            eprintln!("reprise-decode: confinement: {e}");
            return ExitCode::FAILURE;
        }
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
