# 使用指南

运行前先部署配套服务端：[openspeedtest-r](https://github.com/onion83/openspeedtest-r)。

## 构建与连接

当前工作区使用 Rust 2024 edition，版本为 0.2.0：

```sh
cargo build --release
./target/release/openspeedtest-r-client --help
./target/release/openspeedtest-r-client -s 192.168.1.20:3000
```

默认服务地址为 `127.0.0.1:3000`。地址应写为 `主机:端口`，程序自行添加 `http://`；不要传入 URL 路径或 HTTPS URL。客户端不会发现服务端自动回退后的端口，需要按服务端日志填写。运行不要求管理员权限。

## 完整参数

| 参数 | 默认值 | 含义 |
| --- | --- | --- |
| `-s, --server <地址>` | `127.0.0.1:3000` | 服务端主机与端口 |
| `-u, --upload-threads <数量>` | `8` | 上传并发任务数 |
| `-d, --download-threads <数量>` | `8` | 下载并发任务数 |
| `-t, --duration <秒数>` | `30` | 每个任务的目标测试时长 |
| `-tx, --tx-only` | 关闭 | 只运行上传 |
| `-rx, --rx-only` | 关闭 | 只运行下载 |
| `--no-report` | 未启用 | 禁止结束时访问 `/result` 上报 |
| `-h, --help` | — | 显示帮助；当前需作为第一个参数使用 |

`--tx-only` 与 `--rx-only` 互斥。名称中的 threads 实际表示 Tokio 异步任务数，不是操作系统线程数。每个任务尝试预建 4 条连接并轮流使用，但每个任务同时只等待一个请求；默认双向共 16 个任务，最多预建 64 条测速连接，不能将其理解为 64 路同时传输。

使用正整数并发和时长。当前解析器没有拒绝 0 或设置并发上限；过大的并发可能耗尽内存或文件描述符。

## 常用场景

```sh
# 同时上传和下载，适合观察双向负载
./target/release/openspeedtest-r-client -s 192.168.1.20:3000 -u 8 -d 8 -t 30

# 分别评估单方向，避免双向竞争影响判断
./target/release/openspeedtest-r-client -s 192.168.1.20:3000 --tx-only -u 16 -t 30
./target/release/openspeedtest-r-client -s 192.168.1.20:3000 --rx-only -d 16 -t 30

# 不向服务端追加结果记录
./target/release/openspeedtest-r-client -s 192.168.1.20:3000 -t 10 --no-report
```

程序先显示配置并等待约 1 秒，然后开始测试。终端使用 ANSI 清屏与光标定位，每 500 ms 刷新；重定向到文件会保留控制字符，当前没有 JSON 或纯日志输出模式。测试会持续产生上传和下载流量，Ctrl+C 可中断进程。

结束后默认请求 `/result`，包含 `download`、`upload`、`ping`、`uploadBytes` 和 `downloadBytes`。上报速度与延迟四舍五入为整数，终端速度保留两位小数。User-Agent 使用程序名和版本，便于服务端区分客户端来源。失败信息不一定影响退出码，自动化使用时需检查实际数据与 HTTP 状态。

## 跨平台构建与 Docker

工作区 `build-all.sh` 列出 Linux x86_64/ARM64 musl、Windows x86_64 GNU、macOS x86_64/ARM64。macOS 目标使用 Cargo，其他目标使用 cargo-zigbuild，需要相应 SDK、链接器或 Zig。该列表不等于所有目标已经验证通过。

脚本执行前会删除 `_release/`；单目标失败不一定导致整体退出失败，发布前需逐项检查 `_release/_logs/`、二进制和校验和。本轮未执行该脚本。

现有 Dockerfile 使用 scratch，并复制预先构建的 Linux x86_64 musl 可执行文件：

```sh
# 前提：安装目标 Rust 标准库及 musl 链接工具
cargo build --release --target x86_64-unknown-linux-musl
docker build -t openspeedtest-r-client:local .
docker run --rm -it openspeedtest-r-client:local -s 192.168.1.20:3000 -t 30
```

容器中的 `127.0.0.1` 指向容器本身，连接其他主机时使用其可达地址。Docker 构建不负责编译程序。现有 `Cargo.lock` 被忽略，本轮 `--locked` 构建使用本地锁文件，不保证全新检出具备同一依赖解析。
