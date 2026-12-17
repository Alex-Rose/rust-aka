//! aka: a minimal in-memory URL shortener.

mod app;
mod assets;
mod config;
mod store;
mod text;

#[cfg(test)]
mod tests;

use hyper::{server::conn::http1, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{convert::Infallible, process::ExitCode, rc::Rc, sync::Arc, time::Duration};
use tokio::{net::TcpListener, sync::Semaphore, task::LocalSet};

/// Read buffer limit per connection (hyper's minimum is 8 KiB).
const MAX_BUF: usize = 16 * 1024;

fn main() -> ExitCode {
    let config = match config::Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("configuration error: {e}");
            return ExitCode::FAILURE;
        }
    };
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("cannot start runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    match LocalSet::new().block_on(&rt, serve(config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

async fn serve(config: config::Config) -> std::io::Result<()> {
    let listener = TcpListener::bind(config.listen).await?;
    println!("Listening on {}", listener.local_addr()?);

    let timeout = config.timeout;
    let permits = Arc::new(Semaphore::new(config.max_connections));
    let app = Rc::new(app::App::new(config));

    loop {
        // Wait for a free slot before accepting, so connections stay bounded.
        let permit = permits
            .clone()
            .acquire_owned()
            .await
            .expect("semaphore is never closed");
        let (stream, peer) = match listener.accept().await {
            Ok(c) => c,
            Err(e) => {
                // E.g. out of file descriptors: back off instead of spinning.
                eprintln!("accept failed: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let _ = stream.set_nodelay(true);
        let app = app.clone();
        tokio::task::spawn_local(async move {
            let service = service_fn(move |req| {
                let app = app.clone();
                async move { Ok::<_, Infallible>(app.handle(req, peer).await) }
            });
            let _ = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(timeout)
                // Bounds per-connection memory; also caps the request head size.
                .max_buf_size(MAX_BUF)
                .serve_connection(TokioIo::new(stream), service)
                .await;
            drop(permit);
        });
    }
}
