// hangar-cli <command>: every Hangar control from a command line, done by the running app (see core/src/cli.rs;
// `hangar-cli help` lists the commands). A program of its own because the app's is a GUI one on Windows, which a shell
// there neither waits for nor gets the output of.
fn main() {
    std::process::exit(hangar_core::cli::run());
}
