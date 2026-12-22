//! Telnet 本地 mock TCP 服务器补充测试：登录提示流、send_line CRLF、
//! IAC 字面 255、子协商/未知选项应答、大数据、服务端关闭、参数校验。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use lm_remote::telnet_proto::{DO, DONT, IAC, OPT_ECHO, OPT_TERMINAL_TYPE, SB, SE, WILL};
use lm_remote::{RemoteError, TelnetConnection, TelnetParams};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn params(port: u16) -> TelnetParams {
    TelnetParams {
        host: "127.0.0.1".into(),
        port,
        connect_timeout_secs: 3,
        ..Default::default()
    }
}

/// 累积 recv 直到凑够 n 字节或超时。
async fn recv_n(conn: &mut TelnetConnection, n: usize) -> Vec<u8> {
    let mut got = Vec::new();
    while got.len() < n {
        match tokio::time::timeout(Duration::from_secs(3), conn.recv()).await {
            Ok(Ok(Some(chunk))) => got.extend(chunk),
            _ => break,
        }
    }
    got
}

#[tokio::test]
async fn telnet_login_prompt_flow_and_crlf() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let received: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let received2 = received.clone();
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        // 协商 + 登录提示
        sock.write_all(&[IAC, WILL, OPT_ECHO]).await.unwrap();
        sock.write_all(b"login: ").await.unwrap();
        let mut buf = [0u8; 256];
        // 读协商应答 + 用户名行
        let mut acc = Vec::new();
        while !acc.windows(2).any(|w| w == b"\r\n") {
            let n = sock.read(&mut buf).await.unwrap();
            if n == 0 {
                break;
            }
            acc.extend_from_slice(&buf[..n]);
        }
        *received2.lock().unwrap() = acc;
        sock.write_all(b"welcome admin\r\n$ ").await.unwrap();
        // 保持连接直到客户端断开
        let _ = sock.read(&mut buf).await;
    });

    let mut conn = TelnetConnection::connect(&params(addr.port())).await.unwrap();
    let prompt = recv_n(&mut conn, 7).await;
    assert_eq!(prompt, b"login: ");
    conn.send_line("admin").await.unwrap();
    let welcome = recv_n(&mut conn, 17).await;
    assert_eq!(welcome, b"welcome admin\r\n$ ");
    drop(conn);
    let _ = tokio::time::timeout(Duration::from_secs(3), server).await;

    let got = received.lock().unwrap().clone();
    // 协商应答 IAC DO ECHO 在前，用户名带 CRLF
    assert!(got.starts_with(&[IAC, DO, OPT_ECHO]), "{got:?}");
    assert!(got.ends_with(b"admin\r\n"), "{got:?}");
}

#[tokio::test]
async fn telnet_iac_literal_255_and_unknown_option() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let received: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
    let received2 = received.clone();
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        // 未知选项 99 协商 + 子协商 + 含字面 255 的数据（双写）
        sock.write_all(&[IAC, WILL, 99]).await.unwrap();
        sock.write_all(&[IAC, SB, OPT_TERMINAL_TYPE, 0, b'x', IAC, SE])
            .await
            .unwrap();
        sock.write_all(&[b'a', IAC, IAC, b'b']).await.unwrap();
        let mut buf = [0u8; 256];
        let n = sock.read(&mut buf).await.unwrap();
        *received2.lock().unwrap() = buf[..n].to_vec();
        // 回显客户端发来的原始字节
        sock.write_all(&buf[..n]).await.unwrap();
        let _ = sock.read(&mut buf).await;
    });

    let mut conn = TelnetConnection::connect(&params(addr.port())).await.unwrap();
    let data = recv_n(&mut conn, 3).await;
    assert_eq!(data, vec![b'a', 255, b'b'], "子协商应被过滤、字面 255 还原");
    // 发送含 255 的数据，服务端应收到双写转义
    conn.send(&[1, 255, 2]).await.unwrap();
    let echo = recv_n(&mut conn, 3).await;
    assert_eq!(echo, vec![1, 255, 2]);
    drop(conn);
    let _ = tokio::time::timeout(Duration::from_secs(3), server).await;

    let got = received.lock().unwrap().clone();
    // 先是未知选项应答 IAC DONT 99，然后是转义后的数据 01 FF FF 02
    assert!(got.starts_with(&[IAC, DONT, 99]), "{got:?}");
    assert!(got.ends_with(&[1, IAC, IAC, 2]), "{got:?}");
}

#[tokio::test]
async fn telnet_large_data_and_server_close() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let payload: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
    let payload2 = payload.clone();
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        sock.write_all(&payload2).await.unwrap();
        sock.shutdown().await.unwrap();
    });

    let mut conn = TelnetConnection::connect(&params(addr.port())).await.unwrap();
    let got = recv_n(&mut conn, payload.len()).await;
    assert_eq!(got, payload);
    // 服务端关闭后 recv 返回 None
    let after = tokio::time::timeout(Duration::from_secs(3), conn.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(after.is_none());
    server.await.unwrap();
}

#[tokio::test]
async fn telnet_invalid_params() {
    let mut p = params(23);
    p.host = "  ".into();
    assert!(matches!(
        TelnetConnection::connect(&p).await,
        Err(RemoteError::InvalidParams(_))
    ));
    let mut p = params(0);
    p.host = "127.0.0.1".into();
    assert!(matches!(
        TelnetConnection::connect(&p).await,
        Err(RemoteError::InvalidParams(_))
    ));
    let mut p = params(23);
    p.host = "bad host".into();
    assert!(matches!(
        TelnetConnection::connect(&p).await,
        Err(RemoteError::InvalidParams(_))
    ));
}
