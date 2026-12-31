//! The SRD host: lets paired controllers view and manage this computer.

pub mod host;
pub mod input;
pub mod ipc;
mod keymap;
mod manage;
mod net;
mod session;
pub mod state;
mod stun;
pub mod video;

pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Makes a name from another device safe to show.
pub fn clean_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(64).collect();
    let name = name.trim();
    if name.is_empty() {
        "Unnamed device".into()
    } else {
        name.into()
    }
}

/// Uses an enrolment token to register this computer with its server.
pub async fn register(
    state: &state::State,
    token: srd_proto::pairing::Secret,
) -> Result<(), String> {
    let mut server = net::Connection::open(&state.settings.server, &state.key, Some(token))
        .await
        .map_err(|e| e.to_string())?;
    match server.next().await {
        Ok(srd_proto::server::FromServer::Ready { .. }) => Ok(()),
        Ok(_) => Err("unexpected answer from the server".into()),
        Err(e) => Err(e.to_string()),
    }
}
