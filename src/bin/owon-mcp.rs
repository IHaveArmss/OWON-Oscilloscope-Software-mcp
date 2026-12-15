#![forbid(unsafe_code)]

use owon_oscilloscope_mcp::mcp::run_stdio_server;

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    run_stdio_server().await
}
