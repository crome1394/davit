//! The connection loop on a real socket: requests are answered, silent and
//! surplus connections are dropped, and stopping is clean.

use std::time::Duration;

use davit::config::Config;
use davit::serve::{Limits, run};
use davit::{App, db};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

/// Everything the server sends until it closes the connection (a reset
/// counts as closing).
async fn read_all(mut stream: TcpStream) -> String {
    let mut out = Vec::new();
    let _ = timeout(Duration::from_secs(5), stream.read_to_end(&mut out)).await.expect("the server closes the connection");
    String::from_utf8_lossy(&out).into_owned()
}

#[tokio::test]
async fn serves_and_enforces_its_limits() {
    let dir = std::env::temp_dir().join(format!("davit-serve-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let state = App::new(Config::for_tests(dir.clone()), db::open(&dir.join("davit.db")).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let limits = Limits { headers: Duration::from_millis(400), connections: 2, drain: Duration::from_secs(2) };
    let server = tokio::spawn(run(listener, davit::router(state), limits, async {
        let _ = stopped.await;
    }));

    // An ordinary request is answered.
    let mut ok = TcpStream::connect(addr).await.unwrap();
    ok.write_all(b"GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n").await.unwrap();
    let answer = read_all(ok).await;
    assert!(answer.starts_with("HTTP/1.1 200") && answer.contains("\"ok\":true"), "{answer}");

    // A connection that never finishes its headers is closed, not kept.
    let mut slow = TcpStream::connect(addr).await.unwrap();
    slow.write_all(b"GET /api/health HTTP/1.1\r\nHost: loc").await.unwrap();
    assert!(!read_all(slow).await.contains("200"));

    // With every slot taken, one more connection is closed at once.
    let held: Vec<TcpStream> = vec![TcpStream::connect(addr).await.unwrap(), TcpStream::connect(addr).await.unwrap()];
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut extra = TcpStream::connect(addr).await.unwrap();
    let _ = extra.write_all(b"GET /api/health HTTP/1.1\r\nHost: localhost\r\n\r\n").await;
    assert!(!read_all(extra).await.contains("200"));
    drop(held);

    // Stopping returns promptly.
    stop.send(()).unwrap();
    timeout(Duration::from_secs(5), server).await.expect("the server stops").unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
}
