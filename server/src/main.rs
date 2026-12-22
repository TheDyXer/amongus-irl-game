//! `aui-server` serves; `set-pin` and `health` help the one who runs it (docs/CONTRACT.md §10).

use std::io::{BufRead, stdin};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::process::ExitCode;
use std::time::Duration;

use aui_server::config::Config;
use aui_server::storage::Storage;
use aui_server::wire::Health;
use aui_server::{BoxErr, DATABASE, auth, run};

#[tokio::main]
async fn main() -> ExitCode {
    let result = match std::env::args().nth(1).as_deref() {
        None => serve().await,
        Some("set-pin") => set_stored_pin(),
        Some("health") => health().await,
        Some(_) => Err("usage: aui-server [set-pin | health]".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("aui-server: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn serve() -> Result<(), BoxErr> {
    tracing_subscriber::fmt().init();
    run(Config::from_env()?).await
}

fn set_stored_pin() -> Result<(), BoxErr> {
    let config = Config::from_env()?;
    let storage = Storage::open(&config.data_dir.join(DATABASE))?;
    set_pin(&storage, stdin().lock())?;
    eprintln!("The PIN is set and every GM is logged out.");
    Ok(())
}

/// Reads the PIN twice, a line each.
fn set_pin(storage: &Storage, mut input: impl BufRead) -> Result<(), BoxErr> {
    let mut ask = |prompt: &str| -> Result<String, BoxErr> {
        eprintln!("{prompt}");
        let mut line = String::new();
        input.read_line(&mut line)?;
        Ok(line.trim().to_owned())
    };
    let pin = ask("New GM PIN (6 to 8 digits):")?;
    if ask("The same PIN again:")? != pin {
        return Err("the two PINs are different".into());
    }
    auth::reset_pin(storage, &pin).map_err(|_| "the PIN must be 6 to 8 digits".into())
}

/// Asks the server on this machine, for the Docker health check.
async fn health() -> Result<(), BoxErr> {
    let bind = Config::from_env()?.lan_bind;
    let ip = match bind.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        IpAddr::V6(ip) if ip.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        ip => ip,
    };
    let url = format!("http://{}/api/health", SocketAddr::new(ip, bind.port()));
    let client = reqwest::Client::builder()
        .no_proxy()
        // Plain HTTP, every ten seconds: no need to read the certificates of the system.
        .tls_certs_only([])
        .timeout(Duration::from_secs(3))
        .build()?;
    let response = client.get(url).send().await?.error_for_status()?;
    let health: Health = serde_json::from_slice(&response.bytes().await?)?;
    if health.ok {
        Ok(())
    } else {
        Err("the server is not well".into())
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use aui_server::storage::GmSessionRow;

    use super::*;

    #[test]
    fn set_pin() {
        let storage = Storage::open(Path::new(":memory:")).unwrap();
        storage.set_pin_hash("old");
        storage.add_gm_session(&GmSessionRow {
            id: "id".into(),
            token_hash: "hash".into(),
            expires_at: 2.0,
            last_seen_at: 1.0,
            address: "127.0.0.1".into(),
            user_agent: "test".into(),
        });
        for input in ["", "123456\n", "123456\n123457\n", "12345\n12345\n"] {
            assert!(super::set_pin(&storage, input.as_bytes()).is_err());
            assert_eq!(storage.get_pin_hash().unwrap(), "old");
            assert_eq!(storage.list_gm_sessions(0.0).len(), 1);
        }
        super::set_pin(&storage, "123456\r\n123456\r\n".as_bytes()).unwrap();
        assert_ne!(storage.get_pin_hash().unwrap(), "old");
        assert!(storage.list_gm_sessions(0.0).is_empty());
    }
}
