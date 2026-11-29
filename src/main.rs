//! Entry point: dispatch to either the CLI or the stdio MCP server.
//!
//! `miraima mcp` must be selected before any other parsing so the process never
//! writes a banner to stdout: stdout is the protocol channel.

mod cli;
mod client;
mod config;
mod doctor;
mod http;
mod mcp;
mod table;
mod tools;
mod wire;

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();

    // Resolve the configuration and state paths for the MCP entry point too.
    let mut pre_args = cli::parse(&argv).unwrap_or_else(|e| {
        eprintln!("error: {e}");
        std::process::exit(2);
    });

    if pre_args.command == "mcp" {
        if !pre_args.flags.is_empty() {
            eprintln!(
                "error: `mcp` takes no options (got --{})",
                pre_args.flags[0].0
            );
            std::process::exit(2);
        }
        let (config_path, config_source) =
            config::config_path(pre_args.config.as_deref().map(std::path::Path::new));
        let (state_path, state_source) =
            config::state_path(pre_args.state.as_deref().map(std::path::Path::new));
        let (mut cfg, exists) = match config::Config::load(&config_path) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(2);
            }
        };
        if let Some(url) = &pre_args.base_url {
            cfg.base_url = url.clone();
        }
        let session = match config::Session::load(&state_path) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(2);
            }
        };
        let mut client = client::Client::new(cfg, state_path, session);
        client.config_path = config_path;
        client.config_source = config_source;
        client.config_exists = exists;
        client.session_source = state_source;
        mcp::serve(client);
        return;
    }

    // `help` is answered locally, before any file or network access.
    if pre_args.command == "help" {
        println!("{}", cli::HELP);
        return;
    }

    // The parser already normalized this; reuse it rather than re-parsing.
    pre_args.flags.shrink_to_fit();
    std::process::exit(cli::run(pre_args));
}
