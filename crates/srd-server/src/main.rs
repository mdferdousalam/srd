use std::path::PathBuf;
use std::process::ExitCode;

use srd_server::{Config, Store, router, unix_now};
use tokio::net::TcpListener;

const USAGE: &str = "usage: srd-server            run the server
       srd-server enrol     print a token that lets one new device register (24 hours)
       srd-server devices   list registered devices and when they last connected
       srd-server remove ID forget a device, such as a stolen phone (ID may be shortened)

environment:
  SRD_SERVER_NAME   name devices connect to, such as srd.example.com (required to run)
  SRD_DB            database file (default: srd.sqlite)
  SRD_LISTEN        address to listen on (default: 127.0.0.1:8080)
  SRD_STUN_URLS     comma-separated, such as stun:srd.example.com:3478
  SRD_TURN_URLS     comma-separated, such as turn:srd.example.com:3478?transport=udp
  SRD_TURN_SECRET   same value as coturn's static-auth-secret";

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => run().await,
        ["enrol"] => enrol(),
        ["devices"] => devices(),
        ["remove", id] => remove(id),
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn list(name: &str) -> Vec<String> {
    var(name)
        .iter()
        .flat_map(|v| v.split(','))
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

fn store() -> Result<Store, String> {
    let path = PathBuf::from(var("SRD_DB").unwrap_or_else(|| "srd.sqlite".into()));
    Store::open(&path).map_err(|e| format!("cannot open {}: {e}", path.display()))
}

fn enrol() -> Result<(), String> {
    let token = store()?
        .create_token(unix_now(), 24 * 3600)
        .map_err(|e| e.to_string())?;
    println!("{token}");
    Ok(())
}

fn devices() -> Result<(), String> {
    for (id, last_seen, can_invite) in store()?.devices().map_err(|e| e.to_string())? {
        let kind = if can_invite { "computer" } else { "controller" };
        let days = unix_now().saturating_sub(last_seen) / 86_400;
        println!("{id}  {kind:<10}  last login {days} days ago");
    }
    Ok(())
}

fn remove(prefix: &str) -> Result<(), String> {
    let store = store()?;
    let all = store.devices().map_err(|e| e.to_string())?;
    let mut matching = all.iter().filter(|d| d.0.to_string().starts_with(prefix));
    let (Some((id, ..)), None) = (matching.next(), matching.next()) else {
        return Err("the ID must match exactly one device; see: srd-server devices".into());
    };
    store.remove(*id).map_err(|e| e.to_string())?;
    println!("Removed {id}. If it is connected, it is cut off within a minute.");
    Ok(())
}

async fn run() -> Result<(), String> {
    let config = Config {
        server_name: var("SRD_SERVER_NAME")
            .ok_or(format!("SRD_SERVER_NAME is not set\n\n{USAGE}"))?,
        stun_urls: list("SRD_STUN_URLS"),
        turn_urls: list("SRD_TURN_URLS"),
        turn_secret: var("SRD_TURN_SECRET"),
    };
    if !config.turn_urls.is_empty() && config.turn_secret.is_none() {
        return Err("SRD_TURN_URLS needs SRD_TURN_SECRET".into());
    }
    let address = var("SRD_LISTEN").unwrap_or_else(|| "127.0.0.1:8080".into());
    let listener = TcpListener::bind(&address)
        .await
        .map_err(|e| format!("cannot listen on {address}: {e}"))?;
    tracing::info!("listening on {address}");
    axum::serve(listener, router(config, store()?))
        .with_graceful_shutdown(stop_signal())
        .await
        .map_err(|e| e.to_string())
}

async fn stop_signal() {
    let interrupt = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate()).expect("signal handler");
        tokio::select! {
            _ = interrupt => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = interrupt.await;
}
