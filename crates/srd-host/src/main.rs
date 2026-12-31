use std::io::Write;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use srd_host::host::{Host, HostEvent};
use srd_host::ipc::{self, Client, Request, Response};
use srd_host::state::{self, Settings, State};
use srd_host::video::Source;
use srd_proto::bytes::Bytes;
use srd_proto::pairing::Permissions;

const USAGE: &str = "usage:
  srd-host setup SERVER TOKEN [NAME]   register this computer
  srd-host run                         make it available
  srd-host pair [PERMISSIONS]          add a phone or computer
  srd-host status                      show connection and paired devices
  srd-host allow DEVICE PERMISSIONS    change what a device may do
  srd-host remove DEVICE               forget a device
  srd-host disconnect                  end the current session

PERMISSIONS is a comma-separated list: view, control, clipboard, files, power, terminal.
Pairing asks for them if you leave them out. DEVICE is the start of an ID from `status`.";

type AnyError = Box<dyn std::error::Error + Send + Sync>;

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "warn,srd_host=info".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    // Without this, Windows reports scaled positions and clicks land in the wrong place.
    #[cfg(windows)]
    let _ = enigo::set_dpi_awareness();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match command(&args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

async fn command(args: &[&str]) -> Result<(), AnyError> {
    let dir = state::default_dir()?;
    match args {
        ["setup", server, token] => setup(&dir, server, token, &computer_name()).await,
        ["setup", server, token, name] => setup(&dir, server, token, name).await,
        ["run"] => run(&dir, Source::Screen).await,
        ["run", "--test-pattern"] => run(&dir, Source::Test).await,
        // For the desktop app, which shows the session indicator itself.
        ["app"] => app(&dir, Source::Screen).await,
        ["app", "--test-pattern"] => app(&dir, Source::Test).await,
        ["pair"] => pair(&dir, None).await,
        ["pair", list] => pair(&dir, Some(permissions(list)?)).await,
        ["status"] => status(&dir).await,
        ["allow", device, list] => {
            let permissions = permissions(list)?;
            let device = find(&dir, device).await?;
            simple(
                &dir,
                &Request::SetPermissions {
                    device,
                    permissions,
                },
            )
            .await
        }
        ["remove", device] => {
            let device = find(&dir, device).await?;
            simple(&dir, &Request::Revoke { device }).await
        }
        ["disconnect"] => simple(&dir, &Request::Disconnect).await,
        _ => Err(USAGE.into()),
    }
}

fn computer_name() -> String {
    sysinfo::System::host_name().map_or_else(
        || "Computer".into(),
        |n| n.trim_end_matches(".local").to_owned(),
    )
}

fn permissions(list: &str) -> Result<Permissions, AnyError> {
    let mut p = Permissions::default();
    for name in list.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        match name {
            "view" => p.view = true,
            "control" => p.control = true,
            "clipboard" => p.clipboard = true,
            "files" => p.files = true,
            "power" => p.power = true,
            "terminal" => p.terminal = true,
            _ => return Err(format!("unknown permission: {name}\n\n{USAGE}").into()),
        }
    }
    Ok(p)
}

fn describe(p: Permissions) -> String {
    let all = [
        (p.view, "view"),
        (p.control, "control"),
        (p.clipboard, "clipboard"),
        (p.files, "files"),
        (p.power, "power"),
        (p.terminal, "terminal"),
    ];
    let on: Vec<_> = all.iter().filter(|(on, _)| *on).map(|(_, n)| *n).collect();
    if on.is_empty() {
        "nothing".into()
    } else {
        on.join(",")
    }
}

async fn setup(dir: &Path, server: &str, token: &str, name: &str) -> Result<(), AnyError> {
    let token = Bytes::parse(token).ok_or("the token is not valid")?;
    let settings = Settings {
        server: server.into(),
        name: srd_host::clean_name(name),
    };
    State::create(dir, &settings)?;
    if let Err(e) = srd_host::register(&State::load(dir)?, token).await {
        // Leave nothing behind, so that setup can be repeated.
        for file in ["key", "settings.json"] {
            let _ = std::fs::remove_file(dir.join(file));
        }
        return Err(e.into());
    }
    println!(
        "Registered \"{}\". Start it with: srd-host run",
        settings.name
    );
    Ok(())
}

async fn run(dir: &Path, source: Source) -> Result<(), AnyError> {
    let host = Host::new(State::load(dir)?, source);
    ipc::listen(host.clone(), dir).await?;
    let mut events = host.subscribe();
    tokio::spawn(async move {
        while let Ok(event) = events.recv().await {
            match event {
                HostEvent::SessionStarted { name } => {
                    println!("● {name} is connected. To end it: srd-host disconnect");
                    if source == Source::Screen {
                        notify(&format!("{name} is connected to this computer"));
                    }
                }
                HostEvent::SessionEnded { name } => println!("○ {name} disconnected"),
                HostEvent::PairRequested { .. } => {}
                HostEvent::PairCancelled { .. } => {
                    println!("Pairing stopped: two devices used the same link.");
                }
            }
        }
    });
    tokio::select! {
        error = host.run() => Err(error.to_string().into()),
        _ = tokio::signal::ctrl_c() => {
            host.disconnect();
            // Gives the session time to release keys and say goodbye.
            tokio::time::sleep(Duration::from_millis(200)).await;
            Ok(())
        }
    }
}

/// Controlled over standard input and output. Stops when the app does, so the host
/// never runs without its indicator.
async fn app(dir: &Path, source: Source) -> Result<(), AnyError> {
    let host = Host::new(State::load(dir)?, source);
    ipc::listen(host.clone(), dir).await?;
    let result = tokio::select! {
        error = host.run() => Err(error.to_string().into()),
        () = ipc::serve(host.clone(), tokio::io::stdin(), tokio::io::stdout()) => Ok(()),
    };
    host.disconnect();
    tokio::time::sleep(Duration::from_millis(200)).await;
    // The runtime would otherwise wait for a blocked read of standard input.
    if let Err(e) = &result {
        let e: &AnyError = e;
        eprintln!("{e}");
        std::process::exit(1);
    }
    std::process::exit(0);
}

/// Tells the person at this computer, even when no terminal is visible.
fn notify(text: &str) {
    use std::process::{Command, Stdio};
    let mut command = if cfg!(target_os = "macos") {
        let mut c = Command::new("/usr/bin/osascript");
        // The text is an argument, so a device name cannot become part of the script.
        c.args(["-e", "on run argv", "-e"])
            .arg("display notification (item 1 of argv) with title \"SRD\"")
            .args(["-e", "end run", text]);
        c
    } else if cfg!(windows) {
        let mut c = Command::new("msg");
        c.args(["*", "/TIME:10", text]);
        c
    } else {
        let mut c = Command::new("notify-send");
        c.args(["--", "SRD", text]);
        c
    };
    let command = command.stdin(Stdio::null()).stdout(Stdio::null());
    if let Err(e) = command.stderr(Stdio::null()).spawn() {
        tracing::warn!("cannot show a notification: {e}");
    }
}

async fn ask_line(question: &str) -> Result<String, AnyError> {
    print!("{question}");
    std::io::stdout().flush()?;
    tokio::task::spawn_blocking(|| {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        Ok(line.trim().to_owned())
    })
    .await?
}

async fn pair(dir: &Path, preset: Option<Permissions>) -> Result<(), AnyError> {
    let mut client = Client::connect(dir).await?;
    let link = match client.ask(&Request::Pair).await? {
        Response::Link { link } => link,
        Response::Error { message } => return Err(message.into()),
        other => return Err(format!("unexpected answer: {other:?}").into()),
    };
    let code = qrcode::QrCode::new(&link)?;
    println!(
        "{}",
        code.render::<qrcode::render::unicode::Dense1x2>().build()
    );
    println!("Scan this in the SRD app, or paste this link there:\n\n{link}\n");
    println!("It works once, for 2 minutes. Do not share it.");

    let wait = async {
        loop {
            match client.next().await? {
                Response::Event(HostEvent::PairRequested { name, code }) => {
                    return Ok::<_, AnyError>((name, code));
                }
                _ => continue,
            }
        }
    };
    let (name, code) = tokio::time::timeout(Duration::from_secs(120), wait)
        .await
        .map_err(|_| "the link expired")??;

    println!("\n\"{name}\" wants to connect.");
    println!("Continue only if that device shows this code: {code}");
    let permissions = match preset {
        Some(p) => p,
        None => {
            println!("Note: \"control\" is close to full access to this computer.");
            let list = ask_line("Allow what? [view,control,clipboard,power] ").await?;
            permissions(if list.is_empty() {
                "view,control,clipboard,power"
            } else {
                &list
            })?
        }
    };
    let question = format!("Let \"{name}\" use: {}? [y/N] ", describe(permissions));
    if !ask_line(&question).await?.eq_ignore_ascii_case("y") {
        client.ask(&Request::Reject).await?;
        return Err("not paired".into());
    }
    match client.ask(&Request::Confirm { permissions }).await? {
        Response::Paired { name } => {
            println!("Paired with \"{name}\".");
            Ok(())
        }
        Response::Error { message } => Err(message.into()),
        other => Err(format!("unexpected answer: {other:?}").into()),
    }
}

async fn get_status(dir: &Path) -> Result<ipc::Status, AnyError> {
    match Client::connect(dir).await?.ask(&Request::Status).await? {
        Response::Status(s) => Ok(s),
        other => Err(format!("unexpected answer: {other:?}").into()),
    }
}

async fn status(dir: &Path) -> Result<(), AnyError> {
    let s = get_status(dir).await?;
    let state = if s.connected {
        "connected"
    } else {
        "not connected"
    };
    println!("{} — {state} to {}", s.name, s.server);
    println!("Session: {}", s.viewer.as_deref().unwrap_or("none"));
    for d in s.devices {
        let id = d.id.to_string();
        println!("  {}  {}  ({})", &id[..8], d.name, describe(d.permissions));
    }
    Ok(())
}

async fn find(dir: &Path, prefix: &str) -> Result<srd_proto::identity::DeviceId, AnyError> {
    let devices = get_status(dir).await?.devices;
    let mut matching = devices
        .iter()
        .filter(|d| d.id.to_string().starts_with(prefix));
    match (matching.next(), matching.next()) {
        (Some(d), None) => Ok(d.id),
        (None, _) => Err("no such device".into()),
        _ => Err("more than one device matches; use more characters".into()),
    }
}

async fn simple(dir: &Path, request: &Request) -> Result<(), AnyError> {
    match Client::connect(dir).await?.ask(request).await? {
        Response::Error { message } => Err(message.into()),
        _ => {
            println!("Done.");
            Ok(())
        }
    }
}
