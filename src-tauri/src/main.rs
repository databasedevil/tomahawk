// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Elevated helper mode: `tomahawk.exe --apply-hosts <file>` updates the
    // hosts file and exits. Tomahawk launches itself this way (Windows shows its
    // usual administrator prompt) only when the hosts file needs changing.
    let args: Vec<String> = std::env::args().collect();
    if args.len() == 3 && args[1] == "--apply-hosts" {
        let code = match tomahawk_core::hosts::apply_staged(std::path::Path::new(&args[2])) {
            Ok(()) => 0,
            Err(_) => 1,
        };
        std::process::exit(code);
    }
    // Elevated helper mode: `tomahawk.exe --dns-rule enable|disable <tld>` changes the rule
    // that sends .test lookups to Tomahawk's name server, then exits.
    if args.len() == 4 && args[1] == "--dns-rule" && (args[2] == "enable" || args[2] == "disable") {
        let code = match tomahawk_core::dns::apply_rule(&args[3], args[2] == "enable") {
            Ok(()) => 0,
            Err(_) => 1,
        };
        std::process::exit(code);
    }
    tomahawk_app::run();
}
