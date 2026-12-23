use clap::Parser;

use eucli_dev_preview::cli::Cli;

fn main() {
    let cli = Cli::parse();
    if let Err(err) = eucli_dev_preview::run(cli) {
        eprintln!("[eucli-dev-preview] error: {err}");
        std::process::exit(1);
    }
}
