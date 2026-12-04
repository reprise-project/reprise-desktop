//! The renderer alone, for tests/spawned.rs: `--render` and its arguments, else exit 2.
fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let code = match args.split_first() {
        Some((first, rest)) if first == "--render" => reprise_docview::render::main(rest),
        _ => {
            eprintln!("usage: reprise-docview-render --render ...");
            2
        }
    };
    std::process::exit(code);
}
