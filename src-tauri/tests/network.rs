use hino_chat_core::{
    api::stream_completion,
    models::{Endpoint, WireMessage},
    proxy::{route_for_settings, Settings},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
use tokio_util::sync::CancellationToken;

async fn fixture(body: Vec<u8>, delay: bool) -> (Endpoint, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = vec![];
        let mut buf = [0; 1024];
        loop {
            let n = socket.read(&mut buf).await.unwrap();
            request.extend_from_slice(&buf[..n]);
            if let Some(pos) = request.windows(4).position(|x| x == b"\r\n\r\n") {
                let header = String::from_utf8_lossy(&request[..pos]);
                let len = header
                    .lines()
                    .find_map(|s| {
                        s.to_lowercase()
                            .strip_prefix("content-length:")
                            .map(|v| v.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if request.len() >= pos + 4 + len {
                    break;
                }
            }
        }
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
        for b in body {
            if socket.write_all(&[b]).await.is_err() {
                break;
            }
        }
        if delay {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
        String::from_utf8(request).unwrap()
    });
    (
        Endpoint {
            url: format!("http://127.0.0.1:{port}/v1/chat/completions"),
            model: "fixture-model".into(),
            key: String::new(),
            label: "合成测试".into(),
        },
        task,
    )
}
fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .retry(reqwest::retry::never())
        .build()
        .unwrap()
}

#[tokio::test]
async fn http_errors_are_readable_do_not_expose_body_and_are_not_retried() {
    for (code, message) in [(401, "鉴权失败"), (429, "请求受到限制")] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            let _ = socket.read(&mut request).await.unwrap();
            socket.write_all(format!("HTTP/1.1 {code} Error\r\nContent-Length: 24\r\nConnection: close\r\n\r\nprivate-body-not-for-user").as_bytes()).await.unwrap();
            drop(socket);
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(150), listener.accept())
                    .await
                    .is_err()
            );
        });
        let ep = Endpoint {
            url: format!("http://127.0.0.1:{port}/chat/completions"),
            model: "fixture".into(),
            key: String::new(),
            label: "测试".into(),
        };
        let error = stream_completion(
            &ep,
            &messages(),
            &CancellationToken::new(),
            client(),
            &mut |_| panic!("error response must not produce content"),
        )
        .await
        .unwrap_err();
        assert!(error.contains(message));
        assert!(!error.contains("private-body"));
        task.await.unwrap();
    }
}
fn messages() -> Vec<WireMessage> {
    vec![WireMessage {
        role: "user".into(),
        content: "你好".into(),
    }]
}

#[tokio::test]
async fn real_http_stream_keeps_split_chinese_and_posts_standard_body() {
    let body="data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"，世界\"},\"finish_reason\":\"stop\"}]}\r\n\r\ndata: [DONE]\r\n\r\n".as_bytes().to_vec();
    let (ep, task) = fixture(body, false).await;
    let mut out = String::new();
    let status = stream_completion(
        &ep,
        &messages(),
        &CancellationToken::new(),
        client(),
        &mut |s| {
            out.push_str(s);
            Ok(())
        },
    )
    .await
    .unwrap();
    assert_eq!(out, "你好，世界");
    assert_eq!(status, "complete");
    let request = task.await.unwrap();
    assert!(request.starts_with("POST /v1/chat/completions HTTP/1.1"));
    let wire: serde_json::Value =
        serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(wire["model"], "fixture-model");
    assert_eq!(wire["messages"][0]["content"], "你好");
    assert_eq!(wire["stream"], true);
    assert!(wire.get("temperature").is_none());
}
#[tokio::test]
async fn cancellation_releases_a_stalled_stream_and_preserves_received_text() {
    let (ep, task) = fixture(
        b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n".to_vec(),
        true,
    )
    .await;
    let cancel = CancellationToken::new();
    let signal = cancel.clone();
    let mut out = String::new();
    let status = tokio::time::timeout(
        std::time::Duration::from_millis(1000),
        stream_completion(&ep, &messages(), &cancel, client(), &mut |s| {
            out.push_str(s);
            signal.cancel();
            Ok(())
        }),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(status, "stopped");
    assert_eq!(out, "partial");
    task.abort();
}
#[tokio::test]
async fn incomplete_response_is_not_reported_as_success() {
    let (ep, task) = fixture(
        b"data: {\"choices\":[{\"delta\":{\"content\":\"half\"}}]}\n\n".to_vec(),
        false,
    )
    .await;
    let mut out = String::new();
    assert!(stream_completion(
        &ep,
        &messages(),
        &CancellationToken::new(),
        client(),
        &mut |s| {
            out.push_str(s);
            Ok(())
        }
    )
    .await
    .is_err());
    assert_eq!(out, "half");
    task.await.unwrap();
}
#[tokio::test]
async fn windows_proxy_routes_local_addresses_direct_and_respects_target_scheme_and_bypass() {
    let s = Settings {
        manual: Some("http=127.0.0.1:8888;https=127.0.0.1:9999".into()),
        bypass: "*.internal.test;<local>;10.*".into(),
        ..Default::default()
    };
    let cancel = CancellationToken::new();
    for url in [
        "http://127.0.0.1:11434/v1",
        "http://localhost:8080",
        "http://[::1]:11434",
        "https://a.internal.test/v1",
        "http://intranet/v1",
        "http://10.1.2.3",
    ] {
        assert_eq!(
            route_for_settings(&url.parse().unwrap(), &s, &cancel)
                .await
                .unwrap(),
            None
        );
    }
    assert_eq!(
        route_for_settings(&"https://api.example.test".parse().unwrap(), &s, &cancel)
            .await
            .unwrap(),
        Some("http://127.0.0.1:9999".into())
    );
    assert_eq!(
        route_for_settings(&"http://api.example.test".parse().unwrap(), &s, &cancel)
            .await
            .unwrap(),
        Some("http://127.0.0.1:8888".into())
    );
}

#[tokio::test]
async fn windows_native_pac_returns_a_proxy_and_direct_without_changing_system_settings() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let mut buf = [0; 4096];
                let _ = s.read(&mut buf).await;
                let pac="function FindProxyForURL(url,host){if(host==='api.example.test') return 'PROXY 127.0.0.1:19876'; return 'DIRECT';}";
                let reply=format!("HTTP/1.1 200 OK\r\nContent-Type: application/x-ns-proxy-autoconfig\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",pac.len(),pac);
                let _ = s.write_all(reply.as_bytes()).await;
            });
        }
    });
    let settings = Settings {
        pac: Some(format!("http://127.0.0.1:{port}/proxy.pac")),
        ..Default::default()
    };
    let cancel = CancellationToken::new();
    let proxy = route_for_settings(
        &"https://api.example.test/v1".parse().unwrap(),
        &settings,
        &cancel,
    )
    .await;
    let direct = route_for_settings(
        &"https://direct.example.test/v1".parse().unwrap(),
        &settings,
        &cancel,
    )
    .await;
    server.abort();
    assert_eq!(proxy.unwrap(), Some("http://127.0.0.1:19876".into()));
    assert_eq!(direct.unwrap(), None);
}
