use std::process::ExitCode;

use reprise_decode::heapcap::Capped;
use reprise_decode_protocol::Limits;

#[global_allocator]
static HEAP: Capped = Capped;

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let hevc = args
        .pop_if(|a| a == reprise_decode_protocol::HEVC_ARG)
        .is_some();
    let serving = args == ["--serve"];
    let limits = Limits::from_args(&args);
    if limits.is_none() && !serving {
        eprintln!(
            "usage: reprise-decode --file BYTES --pixels BYTES --deadline SECONDS [--hevc] | reprise-decode --serve"
        );
        return ExitCode::from(2);
    }
    // The OOM killer's first pick, so it takes the decoder rather than the program that asked.
    // Raising one's own score needs no privilege.
    let _ = std::fs::write("/proc/self/oom_score_adj", "1000");
    if hevc && let Err(e) = reprise_decode::hevc::load() {
        eprintln!("reprise-decode: {e}");
    }
    let confined = match limits {
        Some(l) => reprise_decode::confine::confine(l),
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
    let served = match limits {
        Some(l) => reprise_decode::serve(input, output, l),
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
