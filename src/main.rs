use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::time::sleep;

const SERVER_ADDR: &str = "127.0.0.1:3000";
const UPLOAD_CONCURRENCY: usize = 8;  // 增加并发
const DOWNLOAD_CONCURRENCY: usize = 8;
const TEST_DURATION: u64 = 30;
const CHUNK_SIZE: usize = 2 * 1024 * 1024;  // 2MB,减少请求次数
const CONNECTION_POOL_SIZE: usize = 4;  // 每个任务的连接池大小

// 使用原子操作替代 Mutex,性能提升显著
#[derive(Default, Clone)]
struct Stats {
    upload_bytes: Arc<AtomicU64>,
    download_bytes: Arc<AtomicU64>,
    request_count: Arc<AtomicU64>,
    total_latency: Arc<AtomicU64>,
}

impl Stats {
    fn new() -> Self {
        Self {
            upload_bytes: Arc::new(AtomicU64::new(0)),
            download_bytes: Arc::new(AtomicU64::new(0)),
            request_count: Arc::new(AtomicU64::new(0)),
            total_latency: Arc::new(AtomicU64::new(0)),
        }
    }

    #[inline]
    fn add_upload_bytes(&self, bytes: u64) {
        self.upload_bytes.fetch_add(bytes, Ordering::Relaxed);
    }

    #[inline]
    fn add_download_bytes(&self, bytes: u64) {
        self.download_bytes.fetch_add(bytes, Ordering::Relaxed);
    }

    #[inline]
    fn add_latency(&self, latency_ms: u64) {
        self.total_latency.fetch_add(latency_ms, Ordering::Relaxed);
        self.request_count.fetch_add(1, Ordering::Relaxed);
    }

    fn get_results(&self) -> (u64, u64, f64) {
        let upload = self.upload_bytes.load(Ordering::Relaxed);
        let download = self.download_bytes.load(Ordering::Relaxed);
        let count = self.request_count.load(Ordering::Relaxed);
        let total_lat = self.total_latency.load(Ordering::Relaxed);

        let avg_latency = if count == 0 {
            0.0
        } else {
            total_lat as f64 / count as f64
        };

        (upload, download, avg_latency)
    }
}

// 连接池,复用 TCP 连接
struct ConnectionPool {
    host: String,
    port: u16,
}

impl ConnectionPool {
    fn new(url: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let uri: hyper::Uri = url.parse()?;
        let host = uri.host().ok_or("no host")?.to_string();
        let port = uri.port_u16().unwrap_or(80);
        Ok(Self { host, port })
    }

    async fn get_connection(
        &self,
    ) -> Result<
        hyper::client::conn::http1::SendRequest<Full<Bytes>>,
        Box<dyn std::error::Error + Send + Sync>,
    > {
        let addr = format!("{}:{}", self.host, self.port);
        let stream = TcpStream::connect(addr).await?;

        // 优化 TCP 参数
        stream.set_nodelay(true)?;

        let io = TokioIo::new(stream);
        let (sender, conn) = hyper::client::conn::http1::handshake(io).await?;

        tokio::spawn(async move {
            let _ = conn.await;
        });

        Ok(sender)
    }
}

async fn download_test(stats: Stats, duration: Duration) {
    let url = format!("http://{}/downloading", SERVER_ADDR);
    let pool = match ConnectionPool::new(&url) {
        Ok(p) => p,
        Err(_) => return,
    };

    let start = Instant::now();
    let mut errors = 0u32;

    // 预先建立连接池
    let mut senders = Vec::with_capacity(CONNECTION_POOL_SIZE);
    for _ in 0..CONNECTION_POOL_SIZE {
        if let Ok(sender) = pool.get_connection().await {
            senders.push(sender);
        }
    }

    if senders.is_empty() {
        return;
    }

    let mut current_sender = 0;

    while start.elapsed() < duration {
        let senders_len = senders.len();
        // 先计算下一个索引,避免借用冲突
        let next_sender = (current_sender + 1) % senders_len;
        let sender = &mut senders[current_sender];
        current_sender = next_sender;

        let req = match Request::builder()
            .method(Method::GET)
            .uri(&url)
            .header("Host", &pool.host)
            .body(Full::new(Bytes::new()))
        {
            Ok(r) => r,
            Err(_) => continue,
        };

        let ping_start = Instant::now();

        match sender.send_request(req).await {
            Ok(res) => {
                match res.collect().await {
                    Ok(body) => {
                        let latency = ping_start.elapsed().as_millis() as u64;
                        let bytes = body.to_bytes();
                        stats.add_latency(latency);
                        stats.add_download_bytes(bytes.len() as u64);
                        errors = 0;  // 重置错误计数
                    }
                    Err(_) => {
                        errors += 1;
                        if errors > 3 {
                            // 连接失效,重新建立
                            if let Ok(new_sender) = pool.get_connection().await {
                                senders[current_sender] = new_sender;
                                errors = 0;
                            }
                        }
                    }
                }
            }
            Err(_) => {
                errors += 1;
                if errors > 3 {
                    if let Ok(new_sender) = pool.get_connection().await {
                        senders[current_sender] = new_sender;
                        errors = 0;
                    } else {
                        sleep(Duration::from_millis(10)).await;
                    }
                }
            }
        }
    }
}

async fn upload_test(stats: Stats, duration: Duration) {
    let url = format!("http://{}/upload", SERVER_ADDR);
    let pool = match ConnectionPool::new(&url) {
        Ok(p) => p,
        Err(_) => return,
    };

    // 预分配数据,避免重复分配
    let data = Arc::new(vec![0u8; CHUNK_SIZE]);
    let data_bytes = Bytes::from((*data).clone());
    let data_len = data_bytes.len() as u64;

    let start = Instant::now();
    let mut errors = 0u32;

    // 预先建立连接池
    let mut senders = Vec::with_capacity(CONNECTION_POOL_SIZE);
    for _ in 0..CONNECTION_POOL_SIZE {
        if let Ok(sender) = pool.get_connection().await {
            senders.push(sender);
        }
    }

    if senders.is_empty() {
        return;
    }

    let mut current_sender = 0;

    while start.elapsed() < duration {
        let senders_len = senders.len();
        // 先计算下一个索引,避免借用冲突
        let next_sender = (current_sender + 1) % senders_len;
        let sender = &mut senders[current_sender];
        current_sender = next_sender;

        let req = match Request::builder()
            .method(Method::POST)
            .uri(&url)
            .header("Host", &pool.host)
            .header("Content-Length", data_len)
            .body(Full::new(data_bytes.clone()))
        {
            Ok(r) => r,
            Err(_) => continue,
        };

        let ping_start = Instant::now();

        match sender.send_request(req).await {
            Ok(_res) => {
                let latency = ping_start.elapsed().as_millis() as u64;
                stats.add_latency(latency);
                stats.add_upload_bytes(data_len);
                errors = 0;
            }
            Err(_) => {
                errors += 1;
                if errors > 3 {
                    if let Ok(new_sender) = pool.get_connection().await {
                        senders[current_sender] = new_sender;
                        errors = 0;
                    } else {
                        sleep(Duration::from_millis(10)).await;
                    }
                }
            }
        }
    }
}

#[tokio::main]
async fn main() {
    println!("开始测速...");
    println!("测试服务器: {}", SERVER_ADDR);
    println!("测试时长: {}秒", TEST_DURATION);
    println!();

    let stats = Stats::new();
    let duration = Duration::from_secs(TEST_DURATION);

    let mut handles = vec![];

    // 启动下载任务
    for _ in 0..DOWNLOAD_CONCURRENCY {
        let stats_clone = stats.clone();
        let handle = tokio::spawn(async move {
            download_test(stats_clone, duration).await;
        });
        handles.push(handle);
    }

    // 启动上传任务
    for _ in 0..UPLOAD_CONCURRENCY {
        let stats_clone = stats.clone();
        let handle = tokio::spawn(async move {
            upload_test(stats_clone, duration).await;
        });
        handles.push(handle);
    }

    // 等待所有任务完成
    for handle in handles {
        let _ = handle.await;
    }

    // 计算结果
    let (upload_bytes, download_bytes, avg_latency) = stats.get_results();

    let upload_mbps = (upload_bytes as f64 * 8.0) / (TEST_DURATION as f64 * 1_000_000.0);
    let download_mbps = (download_bytes as f64 * 8.0) / (TEST_DURATION as f64 * 1_000_000.0);

    println!();
    println!("======= 测试结果 =======");
    println!("测试服务器:{}", SERVER_ADDR);
    println!("上传平均速度:{:.0} Mbps", upload_mbps);
    println!("下载平均速度:{:.0} Mbps", download_mbps);
    println!("平均延时:{:.0} ms", avg_latency);
    println!("========================");
}