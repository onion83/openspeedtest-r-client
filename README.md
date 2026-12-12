# openspeedtest-r-client

### 突破浏览器性能限制，配合 openspeedtest-r 服务端，快速且优雅地评估 100G 网络性能。

`openspeedtest-r-client` 是 `openspeedtest-r` 的 Rust 终端客户端，基于 Tokio 和 Hyper，适合云主机、NAS 和无桌面的服务器。

## 主要亮点

- **100G 网络评估**：配合 `openspeedtest-r` 服务端，具备评估 100G 网络性能的能力。
- **可调并发**：上传、下载分别配置，摆脱浏览器连接数限制。
- **双向与单向测试**：支持同时收发，也可用 `--tx-only`、`--rx-only` 分别测试。
- **高吞吐传输**：复用 HTTP 连接与上传数据块，启用 TCP_NODELAY。
- **实时显示**：每 500 ms 刷新速度、平均值和进度，完成后回传服务端。
- **跨平台单文件**：面向 Linux、macOS、Windows，无需浏览器或额外运行时。

## 快速体验

先启动配套服务端 [openspeedtest-r](https://github.com/onion83/openspeedtest-r)，再运行客户端。

### 方式一：Docker（开箱即用，仅体验）

使用 GHCR 上预构建的镜像，支持 `amd64` 与 `arm64`：

```sh
docker run --rm ghcr.io/onion83/openspeedtest-r-client:latest -s 192.168.1.20:3000

# 仅上传，16 路并发，测试 30 秒
docker run --rm ghcr.io/onion83/openspeedtest-r-client:latest \
  -s 192.168.1.20:3000 --tx-only -u 16 -t 30
```

镜像基于 `scratch`，只含一个静态链接的可执行文件，无 shell、无额外依赖。Docker 默认 bridge 网络经 NAT 转发会有额外开销，测出的吞吐会低于链路真实上限，仅适合快速体验；追求极限性能时可用 `--network host`（仅 Linux）绕过 NAT，或改用二进制方式。

### 方式二：二进制（最大性能，推荐）

从 [Releases](https://github.com/onion83/openspeedtest-r-client/releases) 下载对应平台的压缩包，解压后运行：

```sh
# Linux / macOS（amd64 示例，按实际平台选择包名）
tar xzf openspeedtest-r-client-v*-linux-amd64.tar.gz
./openspeedtest-r-client -s 192.168.1.20:3000

# 仅上传，16 路并发，测试 30 秒
./openspeedtest-r-client -s 192.168.1.20:3000 --tx-only -u 16 -t 30

# 仅下载，不回传结果
./openspeedtest-r-client -s 192.168.1.20:3000 --rx-only --no-report

# Windows（PowerShell，通配符需先解析出具体文件名）
$zip = Get-ChildItem openspeedtest-r-client-v*-windows-amd64.zip | Select-Object -First 1
Expand-Archive $zip.FullName -DestinationPath ./ost-r-client -Force
.\ost-r-client\openspeedtest-r-client.exe -s 192.168.1.20:3000
```

也可从源码构建（需 Rust 2024 edition 工具链）：

```sh
cargo build --release
./target/release/openspeedtest-r-client -s 192.168.1.20:3000
```

默认连接 `127.0.0.1:3000`，上下行各 8 路并发，双向测试 30 秒。`-s` 填写 `主机:端口`；完整参数见 `--help` 或 [使用指南](docs/usage.md)。

## 性能与运行截图

### 阿里云测试环境

两台 `ecs.c8i.48xlarge` 实例，每台 **192 vCPU、512 GiB 内存**，位于华南 3（广州）同一可用区，绑定弹性 RDMA 网卡。测试使用私网连接，客户端传输协议为 HTTP/TCP。

<a href="docs/openspeedtest-r-client-aliyun-instance.png"><img src="docs/openspeedtest-r-client-aliyun-instance.png" alt="阿里云服务器配置：两台 192 vCPU、512 GiB 实例" width="960"></a>

<a href="docs/openspeedtest-r-client-aliyun-rdma.png"><img src="docs/openspeedtest-r-client-aliyun-rdma.png" alt="两台阿里云实例绑定弹性 RDMA 网卡" width="960"></a>

### 100G 网络：上传实时速度约 95.51 Gbps

单上传测试进行到 4.5 秒时，实时速度 **95.51 Gbps**，阶段平均 **94.44 Gbps**。同图 iperf3 整场平均约 **95.5 Gbps**。

<a href="docs/openspeedtest-r-client-on-aliyun-rdma-network.png"><img src="docs/openspeedtest-r-client-on-aliyun-rdma-network.png" alt="100G 网络测速与 iperf3 结果" width="960"></a>

### 本机回环：上传实时速度超过 200 Gbps

测试进行到 18.5 秒时，上传实时速度 **227.31 Gbps**、阶段平均 **208.41 Gbps**；下载实时速度 **40.27 Gbps**。

<a href="docs/openspeedtest-r-client-on-aliyun-loopback-test.png"><img src="docs/openspeedtest-r-client-on-aliyun-loopback-test.png" alt="阿里云本机回环测速" width="960"></a>

以上为历史测试读数；实时速度与整场平均口径不同，本机回环不代表物理链路带宽。完整数据与计量说明见 [性能说明](docs/performance.md)。

### 命令行参数

<a href="docs/openspeedtest-cli.png"><img src="docs/openspeedtest-cli.png" alt="客户端命令行帮助" width="760"></a>

## 文档

[使用指南](docs/usage.md) · [设计说明](docs/design.md) · [性能说明](docs/performance.md) · [更新历史](docs/history.md) · [验证记录](docs/verification.md) · [已知问题](docs/known-issues.md)

## 相关项目

[服务端 openspeedtest-r](https://github.com/onion83/openspeedtest-r)

## 许可

采用 [MIT License](LICENSE)，允许使用、修改、分发和商业使用，须保留版权与许可声明。
