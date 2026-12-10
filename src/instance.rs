//! Instance de l'application déjà ouverte sur ce poste (pour cet utilisateur) : fichier instance.json, test de
//! présence et demande de fermeture par le serveur local.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::config::{self, APP_NAME, VERSION};

pub fn instance_file() -> PathBuf {
    config::local_dir().join("instance.json")
}

/// Enregistre l'instance qui démarre (port et numéro de processus).
pub fn write_instance(port: u16, url: &str) {
    let _ = std::fs::create_dir_all(config::local_dir());
    let _ = std::fs::write(
        instance_file(),
        serde_json::json!({"port": port, "pid": std::process::id(), "url": url, "version": VERSION}).to_string(),
    );
}

/// Efface instance.json s'il désigne bien ce processus.
pub fn remove_instance_if_ours(port: u16) {
    if read_instance() == Some((port, std::process::id())) {
        let _ = std::fs::remove_file(instance_file());
    }
}

/// Port et processus enregistrés dans instance.json.
pub fn read_instance() -> Option<(u16, u32)> {
    let txt = std::fs::read_to_string(instance_file()).ok()?;
    let v: serde_json::Value = serde_json::from_str(&txt).ok()?;
    let port = u16::try_from(v.get("port")?.as_u64()?).ok()?;
    let pid = v.get("pid").and_then(|p| p.as_u64()).and_then(|p| u32::try_from(p).ok()).unwrap_or(0);
    Some((port, pid))
}

/// Requête HTTP minimale vers le serveur local ; renvoie le corps de la réponse.
fn local_http(port: u16, method: &str, path: &str, timeout: Duration) -> Option<String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_millis(800)).ok()?;
    let _ = s.set_read_timeout(Some(timeout));
    let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
    let extra = if method == "GET" { "" } else { "X-AFS: 1\r\nContent-Length: 0\r\n" };
    write!(s, "{method} {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\n{extra}Connection: close\r\n\r\n").ok()?;
    let mut buf = String::new();
    let _ = s.take(256 * 1024).read_to_string(&mut buf);
    let (head, body) = buf.split_once("\r\n\r\n")?;
    head.starts_with("HTTP/").then(|| body.to_string())
}

/// Une instance de l'application répond-elle sur ce port ?
pub fn ping_instance(port: u16) -> bool {
    local_http(port, "GET", "/api/ping", Duration::from_secs(3))
        .is_some_and(|b| b.contains(&format!("\"app\":\"{APP_NAME}\"")))
}

/// Port de l'instance ouverte qui répond, s'il y en a une.
pub fn running_instance_port() -> Option<u16> {
    let (port, _) = read_instance()?;
    ping_instance(port).then_some(port)
}

/// Une mise à jour (MAJ) est-elle en cours dans l'instance ouverte ?
pub fn update_running(port: u16) -> bool {
    local_http(port, "GET", "/api/update/status", Duration::from_secs(5))
        .and_then(|b| serde_json::from_str::<serde_json::Value>(&b).ok())
        .is_some_and(|v| v.get("running").and_then(|r| r.as_bool()).unwrap_or(false))
}

/// Ferme l'instance ouverte et attend la fin de son processus. Faux si elle est toujours là après `timeout`.
pub fn quit_running_instance(timeout: Duration) -> bool {
    let Some((port, pid)) = read_instance() else { return true };
    if !ping_instance(port) {
        return true;
    }
    let _ = local_http(port, "POST", "/api/quit", Duration::from_secs(5));
    let t0 = Instant::now();
    #[cfg(windows)]
    {
        if pid != 0 && pid != std::process::id() {
            let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
            return crate::winapi::wait_process_exit(pid, ms);
        }
    }
    #[cfg(not(windows))]
    let _ = pid;
    while t0.elapsed() < timeout {
        if !ping_instance(port) {
            // le serveur ne répond plus : on laisse au processus le temps de se terminer
            std::thread::sleep(Duration::from_millis(500));
            return true;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    false
}
