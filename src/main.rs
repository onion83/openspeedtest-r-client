// Linux 下用 jemalloc 替代系统分配器，与服务端一致。
#[cfg(target_os = "linux")]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request};
use hyper_util::rt::TokioIo;
use std::env;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tokio::time::{interval, sleep};

// 默认配置
const DEFAULT_SERVER_ADDR: &str = "127.0.0.1:3000";
const DEFAULT_UPLOAD_CONCURRENCY: usize = 8;
const DEFAULT_DOWNLOAD_CONCURRENCY: usize = 8;
const DEFAULT_TEST_DURATION: u64 = 30;
const CHUNK_SIZE: usize = 32 * 1024 * 1024; // 32MB：与下载 30MB 请求粒度对齐
const CONNECTION_POOL_SIZE: usize = 4;

// 从 Cargo.toml 获取版本号
const VERSION: &str = env!("CARGO_PKG_VERSION");
const PKG_NAME: &str = env!("CARGO_PKG_NAME");

// 配置结构
#[derive(Clone)]
struct Config {
    server_addr: String,
    upload_concurrency: usize,
    download_concurrency: usize,
    test_duration: u64,
    report_result: bool,
    tx_only: bool,  // 只发送
    rx_only: bool,  // 只接收
}

impl Config {
    fn from_args() -> Result<Self, String> {
        let args: Vec<String> = env::args().collect();

        if args.len() > 1 && (args[1] == "-h" || args[1] == "--help") {
            Self::print_help();
            std::process::exit(0);
        }

        let mut config = Config {
            server_addr: DEFAULT_SERVER_ADDR.to_string(),
            upload_concurrency: DEFAULT_UPLOAD_CONCURRENCY,
            download_concurrency: DEFAULT_DOWNLOAD_CONCURRENCY,
            test_duration: DEFAULT_TEST_DURATION,
            report_result: true,
            tx_only: false,
            rx_only: false,
        };

        let mut i = 1;
        while i < args.len() {
            match args[i].as_str() {
                "-s" | "--server" => {
                    i += 1;
                    if i < args.len() {
                        config.server_addr = args[i].clone();
                    } else {
                        return Err("缺少服务器地址参数".to_string());
                    }
                }
                "-u" | "--upload-threads" => {
                    i += 1;
                    if i < args.len() {
                        config.upload_concurrency = args[i]
                            .parse()
                            .map_err(|_| "无效的上传线程数")?;
                    } else {
                        return Err("缺少上传线程数参数".to_string());
                    }
                }
                "-d" | "--download-threads" => {
                    i += 1;
                    if i < args.len() {
                        config.download_concurrency = args[i]
                            .parse()
                            .map_err(|_| "无效的下载线程数")?;
                    } else {
                        return Err("缺少下载线程数参数".to_string());
                    }
                }
                "-t" | "--duration" => {
                    i += 1;
                    if i < args.len() {
                        config.test_duration = args[i]
                            .parse()
                            .map_err(|_| "无效的测试时长")?;
                    } else {
                        return Err("缺少测试时长参数".to_string());
                    }
                }
                "-tx" | "--tx-only" => {
                    config.tx_only = true;
                }
                "-rx" | "--rx-only" => {
                    config.rx_only = true;
                }
                "--no-report" => {
                    config.report_result = false;
                }
                _ => {
                    return Err(format!("未知参数: {}", args[i]));
                }
            }
            i += 1;
        }

        // 验证 tx_only 和 rx_only 不能同时设置
        if config.tx_only && config.rx_only {
            return Err("不能同时使用 -tx 和 -rx 参数".to_string());
        }

        Ok(config)
    }

    fn print_help() {
        println!("{} v{}", PKG_NAME, VERSION);
        println!();
        println!("用法: {} [选项]", PKG_NAME);
        println!();
        println!("选项:");
        println!("  -s, --server <地址>           服务器地址 (默认: {})", DEFAULT_SERVER_ADDR);
        println!("  -u, --upload-threads <数量>   上传线程数 (默认: {})", DEFAULT_UPLOAD_CONCURRENCY);
        println!("  -d, --download-threads <数量> 下载线程数 (默认: {})", DEFAULT_DOWNLOAD_CONCURRENCY);
        println!("  -t, --duration <秒数>         测试时长 (默认: {}秒)", DEFAULT_TEST_DURATION);
        println!("  -tx, --tx-only                仅测试上传速度");
        println!("  -rx, --rx-only                仅测试下载速度");
        println!("  --no-report                   不回传测试结果");
        println!("  -h, --help                    显示此帮助信息");
        println!();
        println!("示例:");
        println!("  {} -s 127.0.0.1:3000 -u 16 -d 16 -t 60", PKG_NAME);
        println!("  {} --server example.com:8080 --tx-only", PKG_NAME);
        println!("  {} -s 127.0.0.1:3000 -rx -d 32", PKG_NAME);
    }
}

// 使用原子操作的统计结构
#[derive(Clone)]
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

    fn get_snapshot(&self) -> (u64, u64, f64) {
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

// 连接池
struct ConnectionPool {
    host: String,
    port: u16,
}

impl ConnectionPool {
    fn new(url: &str) -> Result<Self, Box<dyn std::error::Error>> {
        let uri: hyper::Uri = url.parse()?;
        let host = uri.host().ok_or("无法解析主机名")?.to_string();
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
        let stream = TcpStream::connect(&addr).await?;
        stream.set_nodelay(true)?;

        let io = TokioIo::new(stream);
        let (sender, conn) = hyper::client::conn::http1::handshake(io).await?;

        tokio::spawn(async move {
            let _ = conn.await;
        });

        Ok(sender)
    }
}

async fn download_test(stats: Stats, config: Config, duration: Duration) {
    let url = format!("http://{}/downloading", config.server_addr);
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
            Ok(mut res) => {
                // 流式逐帧计数，读完即弃：原 collect() 把整包
                // （现 256MB）拼进内存再计数，分配+拷贝吃满 CPU，
                // 单工下行被客户端自己限速。
                let mut got: u64 = 0;
                let mut ok = true;
                while let Some(frame) = res.frame().await {
                    match frame {
                        Ok(f) => {
                            if let Some(data) = f.data_ref() {
                                got += data.len() as u64;
                            }
                        }
                        Err(_) => { ok = false; break; }
                    }
                }
                if ok {
                    let latency = ping_start.elapsed().as_millis() as u64;
                    stats.add_latency(latency);
                    stats.add_download_bytes(got);
                    errors = 0;
                } else {
                        errors += 1;
                        if errors > 3 {
                            if let Ok(new_sender) = pool.get_connection().await {
                                let prev_sender = if current_sender == 0 {
                                    senders_len - 1
                                } else {
                                    current_sender - 1
                                };
                                senders[prev_sender] = new_sender;
                                errors = 0;
                            }
                        }
                }
            }
            Err(_) => {
                errors += 1;
                if errors > 3 {
                    if let Ok(new_sender) = pool.get_connection().await {
                        let prev_sender = if current_sender == 0 {
                            senders_len - 1
                        } else {
                            current_sender - 1
                        };
                        senders[prev_sender] = new_sender;
                        errors = 0;
                    } else {
                        sleep(Duration::from_millis(10)).await;
                    }
                }
            }
        }
    }
}

async fn upload_test(stats: Stats, config: Config, duration: Duration) {
    let url = format!("http://{}/upload", config.server_addr);
    let pool = match ConnectionPool::new(&url) {
        Ok(p) => p,
        Err(_) => return,
    };

    // 预分配数据,避免重复分配
    let data_bytes = Bytes::from(vec![0u8; CHUNK_SIZE]);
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
                        let prev_sender = if current_sender == 0 {
                            senders_len - 1
                        } else {
                            current_sender - 1
                        };
                        senders[prev_sender] = new_sender;
                        errors = 0;
                    } else {
                        sleep(Duration::from_millis(10)).await;
                    }
                }
            }
        }
    }
}

// 动态表格打印工具
struct TablePrinter {
    width: usize,
}

impl TablePrinter {
    fn new(min_width: usize) -> Self {
        Self { width: min_width.max(60) }
    }

    fn print_top(&self) {
        println!("╔{}╗", "═".repeat(self.width - 2));
    }

    fn print_bottom(&self) {
        println!("╚{}╝", "═".repeat(self.width - 2));
    }

    fn print_separator(&self) {
        println!("╠{}╣", "═".repeat(self.width - 2));
    }

    fn print_row(&self, content: &str) {
        let content_len = Self::display_width(content);
        let padding = if content_len < self.width - 4 {
            self.width - 4 - content_len
        } else {
            0
        };
        println!("║  {}{}  ║", content, " ".repeat(padding));
    }

    fn print_empty(&self) {
        println!("║{}║", " ".repeat(self.width - 2));
    }

    // 计算显示宽度(考虑中文字符占2个宽度)
    fn display_width(s: &str) -> usize {
        s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
    }

    // 动态计算所需的表格宽度，考虑最大可能值
    fn calculate_width_with_max(lines: &[String], max_width: usize) -> usize {
        let content_max = lines.iter()
            .map(|line| Self::display_width(line))
            .max()
            .unwrap_or(60);

        content_max.max(max_width) + 4 // 加上左右边框和空格
    }
}

// 实时进度显示(独立任务,不影响测速)
async fn progress_monitor(stats: Stats, duration: Duration, stop_flag: Arc<AtomicBool>, config: Config) {
    let start = Instant::now();
    let mut ticker = interval(Duration::from_millis(500));

    let mut last_upload = 0u64;
    let mut last_download = 0u64;
    let mut last_time = Instant::now();

    // 预计算最大可能的文本宽度
    // 基于: "📤 上传平均速度: 100000.00 Mbps"
    let max_speed_text = "📥 下载平均速度: 100000.00 Mbps";
    let max_width = TablePrinter::display_width(max_speed_text);

    // 清屏准备
    print!("\x1B[2J\x1B[1;1H");

    while !stop_flag.load(Ordering::Relaxed) && start.elapsed() < duration {
        ticker.tick().await;

        let elapsed = start.elapsed().as_secs_f64();
        let (upload_bytes, download_bytes, avg_latency) = stats.get_snapshot();

        // 计算实时速度
        let now = Instant::now();
        let time_delta = now.duration_since(last_time).as_secs_f64();

        let upload_speed = if time_delta > 0.0 {
            ((upload_bytes - last_upload) as f64 * 8.0) / (time_delta * 1_000_000.0)
        } else {
            0.0
        };

        let download_speed = if time_delta > 0.0 {
            ((download_bytes - last_download) as f64 * 8.0) / (time_delta * 1_000_000.0)
        } else {
            0.0
        };

        last_upload = upload_bytes;
        last_download = download_bytes;
        last_time = now;

        // 计算总体平均速度
        let avg_upload_mbps = if elapsed > 0.0 {
            (upload_bytes as f64 * 8.0) / (elapsed * 1_000_000.0)
        } else {
            0.0
        };

        let avg_download_mbps = if elapsed > 0.0 {
            (download_bytes as f64 * 8.0) / (elapsed * 1_000_000.0)
        } else {
            0.0
        };

        let progress = (elapsed / duration.as_secs_f64() * 100.0).min(100.0);

        // 准备显示内容
        let mut lines = vec![
            "📊 测速进行中...".to_string(),
            format!("进度: [{:3.0}%] {:.1}s / {:.0}s", progress, elapsed, duration.as_secs_f64()),
            format!("服务器: {}", config.server_addr),
            String::new(),
        ];

        // 根据模式显示相应的速度信息
        if !config.rx_only {
            lines.push("📤 上传速度:".to_string());
            lines.push(format!("  实时: {:8.2} Mbps  |  平均: {:8.2} Mbps", upload_speed, avg_upload_mbps));
            lines.push(String::new());
        }

        if !config.tx_only {
            lines.push("📥 下载速度:".to_string());
            lines.push(format!("  实时: {:8.2} Mbps  |  平均: {:8.2} Mbps", download_speed, avg_download_mbps));
            lines.push(String::new());
        }

        lines.push(format!("⏱️  平均延时: {:6.0} ms", avg_latency));

        let table = TablePrinter::new(TablePrinter::calculate_width_with_max(&lines, max_width));

        // 移动光标到开始位置并更新显示
        print!("\x1B[1;1H");
        table.print_top();
        for (i, line) in lines.iter().enumerate() {
            if line.is_empty() {
                table.print_empty();
            } else {
                table.print_row(line);
                // 在标题后添加分隔线
                if i == 0 {
                    table.print_separator();
                }
            }
        }
        table.print_bottom();
        println!();
    }
}

// 回传测试结果
async fn report_result(
    config: Config,
    upload_mbps: f64,
    download_mbps: f64,
    ping_ms: f64,
    upload_bytes: u64,
    download_bytes: u64,
) {
    let result_url = format!(
        "http://{}/result?download={:.0}&upload={:.0}&ping={:.0}&uploadBytes={}&downloadBytes={}",
        config.server_addr, download_mbps, upload_mbps, ping_ms, upload_bytes, download_bytes
    );

    let pool = match ConnectionPool::new(&result_url) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("回传结果失败: 无法创建连接池 - {}", e);
            return;
        }
    };

    let user_agent = format!("{}/{}", PKG_NAME, VERSION);

    match pool.get_connection().await {
        Ok(mut sender) => {
            let req = match Request::builder()
                .method(Method::GET)
                .uri(&result_url)
                .header("Host", &pool.host)
                .header("User-Agent", user_agent.as_str())
                .header("Accept", "*/*")
                .body(Full::new(Bytes::new()))
            {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("回传结果失败: 构建请求失败 - {}", e);
                    return;
                }
            };

            match sender.send_request(req).await {
                Ok(response) => {
                    let status = response.status();
                    println!("✓ 测试结果已成功回传到服务器 (状态码: {})", status);

                    // 读取响应体(可选)
                    match response.collect().await {
                        Ok(body) => {
                            let bytes = body.to_bytes();
                            if !bytes.is_empty() {
                                if let Ok(text) = String::from_utf8(bytes.to_vec()) {
                                    println!("服务器响应: {}", text);
                                }
                            }
                        }
                        Err(e) => {
                            eprintln!("读取响应失败: {}", e);
                        }
                    }
                }
                Err(e) => eprintln!("回传结果失败: {}", e),
            }
        }
        Err(e) => {
            eprintln!("回传结果失败: 无法建立连接 - {}", e);
        }
    }
}

#[tokio::main]
async fn main() {
    let config = match Config::from_args() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("错误: {}", e);
            eprintln!("使用 -h 或 --help 查看帮助信息");
            std::process::exit(1);
        }
    };

    // 准备启动信息
    let mut startup_lines = vec![
        format!("🚀 {} v{}", PKG_NAME, VERSION),
        format!("测试服务器: {}", config.server_addr),
    ];

    // 根据模式显示不同的信息
    if config.tx_only {
        startup_lines.push("测试模式: 仅上传 (TX-Only)".to_string());
        startup_lines.push(format!("上传线程数: {}", config.upload_concurrency));
    } else if config.rx_only {
        startup_lines.push("测试模式: 仅下载 (RX-Only)".to_string());
        startup_lines.push(format!("下载线程数: {}", config.download_concurrency));
    } else {
        startup_lines.push("测试模式: 双向测试".to_string());
        startup_lines.push(format!("上传线程数: {}", config.upload_concurrency));
        startup_lines.push(format!("下载线程数: {}", config.download_concurrency));
    }

    startup_lines.push(format!("测试时长: {}秒", config.test_duration));
    startup_lines.push(format!("结果回传: {}", if config.report_result { "开启" } else { "关闭" }));

    // 计算启动信息的表格宽度
    let startup_max = startup_lines.iter()
        .map(|line| TablePrinter::display_width(line))
        .max()
        .unwrap_or(60);

    let table = TablePrinter::new(startup_max + 4);

    println!();
    table.print_top();
    for line in &startup_lines {
        table.print_row(line);
    }
    table.print_bottom();
    println!();

    sleep(Duration::from_secs(1)).await;

    let stats = Stats::new();
    let duration = Duration::from_secs(config.test_duration);
    let stop_flag = Arc::new(AtomicBool::new(false));

    let mut handles = vec![];

    // 启动进度监控任务
    let progress_stats = stats.clone();
    let progress_stop = stop_flag.clone();
    let progress_config = config.clone();
    let progress_handle = tokio::spawn(async move {
        progress_monitor(progress_stats, duration, progress_stop, progress_config).await;
    });

    // 根据模式启动相应的测试任务
    // 启动下载任务 (仅在非 tx-only 模式下)
    if !config.tx_only {
        for _ in 0..config.download_concurrency {
            let stats_clone = stats.clone();
            let config_clone = config.clone();
            let handle = tokio::spawn(async move {
                download_test(stats_clone, config_clone, duration).await;
            });
            handles.push(handle);
        }
    }

    // 启动上传任务 (仅在非 rx-only 模式下)
    if !config.rx_only {
        for _ in 0..config.upload_concurrency {
            let stats_clone = stats.clone();
            let config_clone = config.clone();
            let handle = tokio::spawn(async move {
                upload_test(stats_clone, config_clone, duration).await;
            });
            handles.push(handle);
        }
    }

    // 等待所有测试任务完成
    for handle in handles {
        let _ = handle.await;
    }

    // 停止进度监控
    stop_flag.store(true, Ordering::Relaxed);
    let _ = progress_handle.await;

    // 计算最终结果
    let (upload_bytes, download_bytes, avg_latency) = stats.get_snapshot();

    let upload_mbps = (upload_bytes as f64 * 8.0) / (config.test_duration as f64 * 1_000_000.0);
    let download_mbps = (download_bytes as f64 * 8.0) / (config.test_duration as f64 * 1_000_000.0);

    // 准备最终结果显示，预计算最大宽度
    let max_result_text = "📥 下载平均速度: 100000.00 Mbps";
    let max_result_width = TablePrinter::display_width(max_result_text);

    let mut result_lines = vec![
        "🎉 测试完成!".to_string(),
        format!("测试服务器: {}", config.server_addr),
        String::new(),
    ];

    // 根据模式显示相应的结果
    if !config.rx_only {
        result_lines.push(format!("📤 上传平均速度: {:.2} Mbps", upload_mbps));
    }
    if !config.tx_only {
        result_lines.push(format!("📥 下载平均速度: {:.2} Mbps", download_mbps));
    }

    result_lines.push(format!("⏱️  平均延时: {:.0} ms", avg_latency));
    result_lines.push(String::new());
    result_lines.push("📊 数据统计:".to_string());

    if !config.rx_only {
        result_lines.push(format!("  上传数据量: {:.2} GB", upload_bytes as f64 / 1_000_000_000.0));
    }
    if !config.tx_only {
        result_lines.push(format!("  下载数据量: {:.2} GB", download_bytes as f64 / 1_000_000_000.0));
    }

    let result_table = TablePrinter::new(TablePrinter::calculate_width_with_max(&result_lines, max_result_width));

    // 清屏并显示最终结果
    print!("\x1B[2J\x1B[1;1H");
    println!();
    result_table.print_top();
    for (i, line) in result_lines.iter().enumerate() {
        if line.is_empty() {
            result_table.print_empty();
        } else {
            result_table.print_row(line);
            // 在标题后添加分隔线
            if i == 0 {
                result_table.print_separator();
            }
        }
    }
    result_table.print_bottom();
    println!();

    // 回传结果
    if config.report_result {
        report_result(config, upload_mbps, download_mbps, avg_latency, upload_bytes, download_bytes).await;
    }

    println!();
}