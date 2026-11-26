# 开发与验证

## 本轮验证记录

日期：2026-11-27。环境：macOS / aarch64-apple-darwin，Rust 1.101.0-nightly（92ffebece）。验证对象为当前工作区与本地现存锁文件，本轮仅新增文档，未修改源码或构建文件。

| 检查 | 结果 |
| --- | --- |
| `cargo build --release --locked` | 通过；锁文件本地存在但被忽略 |
| `--help` | 通过；参数与使用文档一致 |
| 同时传入 `--tx-only --rx-only` | 按预期退出 1 并报告互斥错误 |
| 双向测试 | 本机独立服务进程，上传/下载各 1 个任务、目标时长 1 秒；有非零结果并成功回传 HTTP 200 |
| 仅上传测试 | 1 个上传任务、目标时长 1 秒；有非零结果并成功回传 HTTP 200 |
| 仅下载测试 | 1 个下载任务、目标时长 1 秒；有非零结果并成功回传 HTTP 200 |
| 文档检查 | 本地链接、三张截图引用、代码围栏和尾随空白检查通过 |

接口冒烟使用相邻服务端项目的 Release 程序，在独立进程中启动并读取实际绑定端口，完成后已终止。检查只证明基本流程与回传工作，不将 1 秒本机测试作为性能基准，也不证明上传完整接收或统计准确。

## 复核命令

```sh
cargo build --release
./target/release/openspeedtest-r-client --help
# 先启动配套服务端，并确认端口
./target/release/openspeedtest-r-client -s 127.0.0.1:3000 -u 1 -d 1 -t 1
./target/release/openspeedtest-r-client -s 127.0.0.1:3000 --tx-only -u 1 -t 1
./target/release/openspeedtest-r-client -s 127.0.0.1:3000 --rx-only -d 1 -t 1
```

## 未覆盖范围

未执行阿里云实例、100G 网络、RDMA 环境、物理网卡吞吐或 iperf3 对照复测。README 中的历史性能来自现有截图，与本轮验证分开记录。未验证跨平台构建、Docker、长时间压力、弱网络或异常服务端行为；源码审阅发现的测量限制见 [已知问题](known-issues.md)。

当前没有配置 Git remote，本轮历史依据本地三个提交整理，未与 GitHub 在线仓库核对。已有暂存区和工作区修改保留，未提交或推送。
