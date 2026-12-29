//! Requests over connections of the network, as other computers make them.

use std::net::{SocketAddr, UdpSocket};

use notesmith_config::{CLIENT_HEADER, GlobalConfig};
use notesmith_http::{StorageDirs, build_app_state, serve_with_listener};
use tokio::net::TcpListener;

/// The address of this computer in the network, if there is one. Nothing is sent for that.
fn network_address() -> Option<std::net::IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let address = socket.local_addr().ok()?.ip();
    (!address.is_loopback() && !address.is_unspecified()).then_some(address)
}

/// All that comes back, but the time of day.
async fn raw_answer(address: std::net::IpAddr, port: u16, method: &str, path: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect((address, port))
        .await
        .unwrap();
    let request =
        format!("{method} {path} HTTP/1.1\r\nHost: {address}:{port}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await.unwrap();
    let is_date = |line: &&str| line.to_ascii_lowercase().starts_with("date:");
    let lines = answer.split("\r\n").filter(|line| !is_date(line));
    lines.collect::<Vec<_>>().join("\n")
}

#[tokio::test]
async fn only_connections_from_elsewhere_need_the_client_header() {
    let temp_dir = tempfile::tempdir().unwrap();
    let dirs = StorageDirs::under(temp_dir.path());
    let state = build_app_state(&GlobalConfig::default(), &dirs).unwrap();
    // Also takes IPv4 where the system allows it, and then shows it as `::ffff:127.0.0.1`.
    let listener = match TcpListener::bind("[::]:0").await {
        Ok(listener) => listener,
        Err(_) => TcpListener::bind("0.0.0.0:0").await.unwrap(),
    };
    let port = listener.local_addr().unwrap().port();
    let daemon = tokio::spawn(serve_with_listener(listener, state));

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let get = async |url: String| client.get(url).send().await.unwrap().status();
    let here = format!("http://127.0.0.1:{port}/api/status");
    assert_eq!(get(here).await, 200);

    let Some(address) = network_address() else {
        eprintln!("this computer is in no network, so that part is left out");
        return;
    };
    let there = format!("http://{}", SocketAddr::new(address, port));
    assert_eq!(get(format!("{there}/ping")).await, 200);
    for path in ["/api/status", "/api/v/none/notes", "/none"] {
        assert_eq!(get(format!("{there}{path}")).await, 403, "{path}");
    }
    let paths = [
        "/api/status",
        "/api/status?q=a",
        "/none",
        "/api/v/none/notes",
        "/",
    ];
    for method in ["GET", "POST", "DELETE"] {
        let first = raw_answer(address, port, method, paths[0]).await;
        assert!(first.starts_with("HTTP/1.1 403 "), "{first}");
        for path in paths {
            let answer = raw_answer(address, port, method, path).await;
            assert_eq!(answer, first, "{method} {path}");
        }
    }
    let with_header = client
        .get(format!("{there}/api/status"))
        .header(CLIENT_HEADER, "1");
    assert_eq!(with_header.send().await.unwrap().status(), 200);
    daemon.abort();
}
