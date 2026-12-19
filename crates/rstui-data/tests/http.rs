//! Real HTTP traffic to an ephemeral loopback listener. No external service.
#![cfg(feature = "http")]
use rstui_data::{DataError, HttpClient, http::Revalidated};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

fn request<T>(response: &'static str, load: impl FnOnce(&HttpClient, &str) -> T) -> (T, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/items", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut reader = BufReader::new(&socket);
        let mut request = String::new();
        let mut body_len = 0;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                break;
            }
            if let Some(length) = line.to_lowercase().strip_prefix("content-length: ") {
                body_len = length.trim().parse::<usize>().unwrap()
            }
            request.push_str(&line);
        }
        let mut body = vec![0; body_len];
        reader.read_exact(&mut body).unwrap();
        request.push_str(&String::from_utf8(body).unwrap());
        socket.write_all(response.as_bytes()).unwrap();
        request
    });
    let client = HttpClient::from_client(
        reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap(),
    );
    let result = load(&client, &url);
    (result, server.join().unwrap())
}

#[test]
fn conditional_requests_decode_and_reuse_etags() {
    let (response, _) = request(
        "HTTP/1.1 200 OK\r\nETag: \"abc\"\r\nContent-Length: 3\r\n\r\n[1]",
        |c, url| c.get_if_changed::<Vec<i32>>(url, None),
    );
    assert_eq!(
        response.unwrap(),
        Revalidated::Modified {
            value: vec![1],
            tag: Some("\"abc\"".into())
        }
    );
    let (cached, headers) = request("HTTP/1.1 304 Not Modified\r\n\r\n", |c, url| {
        c.get_if_changed::<Vec<i32>>(url, Some("\"abc\""))
    });
    assert_eq!(cached.unwrap(), Revalidated::Unchanged);
    assert!(headers.to_lowercase().contains("if-none-match: \"abc\""));
}

#[test]
fn bounded_bodies_status_and_json_uploads() {
    let (result, _) = request(
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nabcd\r\n0\r\n\r\n",
        |c, url| c.clone().with_limit(3).get(url),
    );
    assert!(matches!(result, Err(DataError::TooLarge { limit: 3 })));
    let (status, _) = request(
        "HTTP/1.1 503 Unavailable\r\nContent-Length: 1\r\n\r\n!",
        |c, url| c.get_json::<usize>(url),
    );
    assert!(status.unwrap_err().transient_http());
    assert!(!DataError::Status(401).transient_http());
    let (ok, sent) = request(
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n12",
        |c, url| c.put_json::<_, i32>(url, &[3, 4]),
    );
    assert_eq!(ok.unwrap(), 12);
    assert!(sent.starts_with("PUT /items "));
    assert!(sent.ends_with("[3,4]"));
}

#[test]
fn invalid_tag_and_excess_upload_fail_before_dispatch() {
    let client = HttpClient::new(Duration::from_secs(1))
        .unwrap()
        .with_limit(1);
    assert!(matches!(
        client.get_if_changed::<i32>("http://localhost", Some("bad\nheader")),
        Err(DataError::InvalidTag)
    ));
    assert!(matches!(
        client.put_json::<_, i32>("http://localhost", &999),
        Err(DataError::TooLarge { .. })
    ));
}

#[test]
fn stream_checks_chunked_body_and_record_limits() {
    let response =
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n1\n\r\n3\r\n23\n\r\n0\r\n\r\n";
    request(response, |c, url| {
        let mut lines = c.clone().with_limit(5).get_json_lines(url, 2).unwrap();
        assert_eq!(lines.read::<u32>().unwrap(), Some(1));
        assert_eq!(lines.read::<u32>().unwrap(), Some(23));
        assert_eq!(lines.read::<u32>().unwrap(), None);
    });
    for (total, record, expected) in [(4, 10, 4), (20, 1, 1)] {
        request(response, |c, url| {
            let mut lines = c
                .clone()
                .with_limit(total)
                .get_json_lines(url, record)
                .unwrap();
            assert_eq!(lines.read::<u32>().unwrap(), Some(1));
            assert!(
                matches!(lines.read::<u32>(),Err(DataError::TooLarge{limit}) if limit==expected)
            );
        });
    }
}

#[test]
fn monitor_distinguishes_a_connection_timeout_from_http_errors() {
    use rstui_data::{ConnectionState, Reachability};
    use std::time::Instant;
    let t = Instant::now();
    let mut health = Reachability::new(1, Duration::from_secs(1), Duration::from_secs(5));
    let attempt = health.start(t).unwrap();
    // The port is held by our test but no response is sent.
    let slow = TcpListener::bind("127.0.0.1:0").unwrap();
    let client = HttpClient::from_client(
        reqwest::blocking::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(40))
            .build()
            .unwrap(),
    );
    let response = client.get(&format!("http://{}/slow", slow.local_addr().unwrap()));
    assert!(matches!(&response,Err(DataError::Http(e)) if e.is_timeout()));
    assert!(health.finish_http(attempt, &response, t));
    assert_eq!(health.state(), ConnectionState::Offline);
    let t = t + Duration::from_secs(1);
    let next = health.start(t).unwrap();
    let (reply, _) = request(
        "HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\n\r\n",
        |c, url| c.get(url),
    );
    assert!(matches!(&reply, Err(DataError::Status(503))));
    assert!(health.finish_http(next, &reply, t));
    assert!(health.online());
}
