use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
};

const LIMIT: usize = 64 * 1024;
const WAIT: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub struct CapturedRequest {
    pub raw: String,
    pub body: String,
}
impl CapturedRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.raw
            .split("\r\n\r\n")
            .next()?
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.trim())
    }
}

pub async fn read_request(stream: &mut TcpStream) -> CapturedRequest {
    let mut bytes = Vec::new();
    let mut chunk = [0; 4096];
    let (end, length) = loop {
        let count = tokio::time::timeout(WAIT, stream.read(&mut chunk))
            .await
            .expect("request read timed out")
            .expect("read request");
        assert_ne!(count, 0, "incomplete request");
        bytes.extend_from_slice(&chunk[..count]);
        assert!(bytes.len() <= LIMIT, "request exceeds fixture limit");
        if let Some(end) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            let headers = std::str::from_utf8(&bytes[..end]).expect("UTF-8 headers");
            let length = headers
                .lines()
                .filter_map(|l| l.split_once(':'))
                .find(|(n, _)| n.eq_ignore_ascii_case("content-length"))
                .map(|(_, v)| v.trim().parse::<usize>().expect("valid content length"))
                .unwrap_or(0);
            assert!(
                length <= LIMIT - end - 4,
                "request body exceeds fixture limit"
            );
            if bytes.len() >= end + 4 + length {
                break (end, length);
            }
        }
    };
    CapturedRequest {
        raw: String::from_utf8_lossy(&bytes[..end + 4 + length]).into_owned(),
        body: String::from_utf8_lossy(&bytes[end + 4..end + 4 + length]).into_owned(),
    }
}

pub struct Server {
    url: String,
    task: Option<JoinHandle<CapturedRequest>>,
}
impl Server {
    pub async fn start(
        status: &str,
        headers: Vec<(&str, &str)>,
        body: String,
        delay: Duration,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let status = status.to_owned();
        let headers: Vec<(String, String)> = headers
            .into_iter()
            .map(|(a, b)| (a.into(), b.into()))
            .collect();
        let task = tokio::spawn(async move {
            let (mut stream, _) = tokio::time::timeout(WAIT, listener.accept())
                .await
                .expect("accept timed out")
                .unwrap();
            let request = read_request(&mut stream).await;
            tokio::time::sleep(delay).await;
            let mut response = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            for (name, value) in headers {
                response.push_str(&format!("{name}: {value}\r\n"));
            }
            response.push_str("\r\n");
            response.push_str(&body);
            let _ = stream.write_all(response.as_bytes()).await;
            request
        });
        Self {
            url,
            task: Some(task),
        }
    }
    pub fn url(&self) -> String {
        self.url.clone()
    }
    pub async fn join(mut self) -> CapturedRequest {
        tokio::time::timeout(WAIT, self.task.take().unwrap())
            .await
            .expect("server timed out")
            .expect("server task")
    }
    pub async fn abort(mut self) {
        let task = self.task.take().unwrap();
        task.abort();
        let _ = task.await;
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        if let Some(task) = &self.task {
            task.abort();
        }
    }
}
