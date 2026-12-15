# rs-clock 原子操作迁移设计

## 核对结果

已核对本地 `rs-atomic` 的 `2cc8150` 版本。生产包为 `qubit-atomic` 0.19.0，`Rmw<'_, bool>` 已提供八个有序布尔操作。模型包为 `qubit-atomic-loom` 0.0.0，位于 `rs-atomic/loom`，可通过 `LoomAtomicBool` 执行相同的 Release OR、AcqRel 清除和 Release 写入。两项接口已覆盖通知锁存器的实际需求，原有的 Release swap 替代方案可以撤销。参见 [有序布尔操作实现](../../rs-atomic/src/atomic/atomic/bool_ops.rs) 和 [Loom 模型包指南](../../rs-atomic/loom/README.zh_CN.md)。

## 范围与依赖

以当前工作树为基线。原子操作分布在 `src` 的 5 个文件、`tests` 的 14 个文件及 `benches` 的 1 个文件，普通构建均直接使用 `std::sync::atomic`。当前 `Cargo.toml` 和 `Cargo.lock` 均没有 `qubit-atomic`。实施时保留工作树中已有的修改，并将生产、测试和基准里的这些调用一并迁移。

生产依赖和模型开发依赖分别写入清单。

```toml
[dependencies]
qubit-atomic = { version = "0.19", path = "../rs-atomic" }

[dev-dependencies]
qubit-atomic-loom = { path = "../rs-atomic/loom" }
```

`qubit-atomic-loom` 声明了 `publish = false`，因此使用仅带路径的开发依赖，供本地和 CI 的模型测试使用。已用独立打包样例确认，Cargo 会从归档中的规范化清单移除这项开发依赖。现有 `loom-model` feature 和直接的 `loom` 依赖仍供 `loom::model`、线程、`Arc` 和其他模型适配器使用。两个本地包来自同一 checkout，模型包重导出生产包的 `RmwOrder`。

本地和源码 CI 构建都需要相邻的 `rs-atomic` checkout。CI 应检出包含两项接口的固定版本，并保持上述相对路径。实施时更新 `Cargo.lock`，用 `cargo metadata --format-version 1` 核对两个本地包的版本、清单路径和依赖类别。生产依赖同时声明版本，打包后由注册表解析 `qubit-atomic`。隔离副本的离线打包在本地注册表索引中未找到 0.19，发布前需用实际注册表完成打包验证，并确认解析到的版本包含有序布尔接口。

从 `qubit_atomic::atomic::primitive` 导入 `AtomicBool`、`AtomicU64`、`AtomicUsize`。0.19 中它们是 `Atomic<T>` 的别名。静态值使用 `const_new`，运行期使用 `new`。原子类型留在现有实现内部，沿用原有字段的共享方式及调用者可观察的行为。

## 内存序映射

0.19 的默认读为 Acquire，默认写为 Release，默认读改写（RMW）为 AcqRel。默认 CAS 和更新循环的初读与失败序为 Acquire。相较于 0.18.1，`fetch_inc`、`fetch_dec`、`fetch_add`、`fetch_sub` 的默认序由 Relaxed 改为 AcqRel。下表按 `rs-clock` 各调用原有的顺序给出迁移写法。

| 现有操作 | 0.19 写法 |
| --- | --- |
| `load(Acquire)`、`store(v, Release)` | `load()`、`store(v)` |
| `load(Relaxed)`、`fetch_add(1, Relaxed)` | `load_relaxed()`、`relaxed().fetch_inc()` |
| `fetch_add(1, AcqRel)` | `fetch_inc()` |
| `load(SeqCst)`、`store(v, SeqCst)`、`fetch_add(1, SeqCst)` | `load_seq_cst()`、`store_seq_cst(v)`、`seq_cst().fetch_inc()` |
| 布尔 `swap(false, AcqRel)` | `fetch_clear()`，返回清除前的值 |
| 布尔 `fetch_or(true, Release)` | `flag.rmw(RmwOrder::Release).fetch_or(true)`，执行一次 Release RMW |
| `try_update(Relaxed, Relaxed, f)` | `relaxed().try_fetch_update(f)`，成功返回提交前的值，拒绝返回观察值 |

依据相邻仓库的 [0.19 设计文档 §5、§11.1](../../rs-atomic/doc/atomic_design.v0.19.zh_CN.md)、[用户指南](../../rs-atomic/doc/user_guide.zh_CN.md) 和 [RMW 源码](../../rs-atomic/src/atomic/rmw.rs)。

## 生产代码与测试支持

| 文件 | 迁移方案 |
| --- | --- |
| `src/monotonic/clock_domain.rs` | 用 `AtomicU64::const_new(1)` 和 `relaxed().try_fetch_update(next_identifier_state)`。沿用现有回调及耗尽 panic，继续使用同一回调计算锁内的手动等待器编号。 |
| `src/sleep/internal/notification_latch.rs` | 发布用 Release `fetch_or(true)`，领取用 AcqRel `fetch_clear()`，清理用 Release `store(false)`。生产与模型测试复用同一份方法实现。 |
| `src/timer/internal/tokio_runtime_shutdown_state.rs` | 用默认 Acquire `load()` 读取关闭状态，用默认 Release `store(true)` 发布关闭，随后调用原有的 `notify_waiters()`。 |
| `src/timer/internal/std_timer_scheduler.rs` | 用 `const_new` 初始化两个故障注入标志和通知计数。注入用 Release `store(true)`，领取用 AcqRel `fetch_clear()`。计数重置、读取和递增分别用 Release `store(0)`、Acquire `load()` 和 AcqRel `fetch_inc()`。保留各项的 `cfg(coverage)` 门控。 |
| `src/test_util/fault_injecting_timer.rs` | 注册计数使用 `AtomicUsize`，调用 `load_relaxed()` 和 `relaxed().fetch_inc()`，保留环绕累加语义。 |

时钟域分配取本次提交前的值。例如，游标为 `u64::MAX` 时，成功调用返回 `u64::MAX`，同时将游标置为 0。并发调用重试后观察到 0 时拒绝更新，并沿用耗尽 panic。普通环绕自增会继续推进 0，导致旧编号复用。

## 通知锁存器的生产与模型接入

`NotificationLatch` 从父模块导入 `AtomicBool` 和 `RmwOrder`。生产父模块 `src/sleep/internal/mod.rs` 导入 `qubit_atomic::atomic::primitive::AtomicBool` 和 `qubit_atomic::RmwOrder`。模型测试模块 `tests/sleep/internal/notification_latch_tests.rs` 导入 `qubit_atomic_loom::{LoomAtomicBool as AtomicBool, RmwOrder}`，并通过 `#[path = "../../../src/sleep/internal/notification_latch.rs"]` 将同一文件编译进该测试目标。只在 `all(loom, feature = "loom-model")` 下启用模型模块及这些导入。在 `loom::model` 闭包内构造测试锁存器。

两种构建执行相同的锁存器源码。发布执行 `self.notified.rmw(RmwOrder::Release).fetch_or(true)`，即使标志已经置位也执行一次 Release RMW。领取执行 `self.notified.fetch_clear()` 并返回清除前的值。清理执行 `self.notified.store(false)`，在下一次轮询前丢弃旧通知。线程唤醒、停放和 future 轮询流程沿用现有实现。

原有两个锁存器模型转为直接调用测试目标内的 `NotificationLatch`。删除仅在模型构建下导出且标为 `doc(hidden)` 的 `test_util::loom::LoomNotificationLatch` 转发器。使用过该入口的外部模型需改用其自身测试目标中的模型容器。其他 Loom 适配器仍通过原有测试入口运行。模型测试只从有相邻 checkout 的源码环境运行，由 crates.io 打包产物验证普通构建。

## 测试与基准调用

| 内存序 | 文件（各路径相对于对应目录） | 迁移方案 |
| --- | --- | --- |
| Relaxed | `tests/` 下的 `internal/panic_fanout_tests.rs`、`monotonic/internal/advance_effects_tests.rs`、`monotonic/internal/waiter_registration_guard_tests.rs`、`test_util/fault_injecting_timer_tests.rs`、`timer_tests/timer/internal/manual_timer_future_tests.rs`、`timer_tests/timer/internal/std_timer_waiter_state_tests.rs`、`timer_tests/timer/internal/tokio_runtime_liveness_tests.rs` | 计数使用 `relaxed().fetch_inc()` 和 `load_relaxed()`。 |
| SeqCst | `tests/` 下的 `monotonic/manual_deadline_future_tests.rs`、`monotonic/manual_waiter_future_tests.rs`、`scenario/retry_backoff_tests.rs`、`waker_clone_reentrancy_tests.rs`、`wall/manual_wall_clock_tests.rs` | 计数使用 `seq_cst().fetch_inc()` 和 `load_seq_cst()`，混合快照观察标志使用 `store_seq_cst(true)` 和 `load_seq_cst()`。 |
| Release / Acquire / AcqRel | `tests/timer/internal/std_timer_scheduler_tests.rs`、`tests/timer_tests/timer/support/timer_future_driver.rs`、`benches/std_timer_scheduler.rs` | 唤醒标志用默认 `store()` 与 `fetch_clear()`。基准的停止和成功标志用默认 `store()` 与 `load()`。 |

## 迁移覆盖

本次清点到的 20 个直接使用原子操作的文件都有对应的 `rs-atomic` 接口。生产、普通测试和基准使用 `qubit-atomic`，通知锁存器的模型测试使用 `qubit-atomic-loom`。Loom 的线程、`Arc`、互斥锁等继续由 Loom 提供。当前时钟状态、等待器注册表和调度状态的锁覆盖多个字段的联合转换，继续使用既有同步协议。

## 实施验收

1. 核验 Cargo 解析的路径及版本，并重新审计 `src`、`tests`、`benches` 的原子导入和操作。预期项目源码中不再直接导入 std 或 Loom 的原子类型。逐处对照原内存序和返回值。
2. 运行 `cargo test`、`cargo test --all-features` 和 `cargo bench --no-run --all-features`，覆盖默认构建、Tokio 关闭通知、故障注入测试支持和基准。额外用 `RUSTFLAGS="--cfg tokio_unstable" cargo test --features tokio --test timer_tests` 覆盖 Tokio 运行时存活检查的条件分支。
3. 用 `RUSTFLAGS="--cfg coverage" cargo test --test std_timer_notification_tests --test std_timer_spawn_failure_tests --test std_timer_worker_failure_tests` 验证调度器注入、消费和通知计数路径。
4. 用 `RUSTFLAGS="--cfg loom" cargo test --features loom-model --lib test_loom_notification_latch` 验证领取与发布竞争时只观察一次，以及通知合并。另用 `RUSTFLAGS="--cfg loom" cargo test --features loom-model loom` 检查其他模型。用普通构建的阻塞睡眠测试覆盖实际的 `qubit-atomic` 后端。
5. 覆盖时钟域普通分配、并发唯一性和耗尽边界。耗尽测试用独立的局部游标从 `u64::MAX` 开始，校验最大值仅发一次、之后持续耗尽，避免修改进程全局游标。
6. 发布前运行 `cargo package` 并核对归档清单，确认生产依赖可从注册表解析且本地模型包没有出现在归档清单的依赖中。

设计阶段在临时副本中接入了两个路径包并替换了通知锁存器，以 Rust 1.100.1 运行了 6 项普通睡眠测试和 6 项 Loom 模型（锁存器、手动等待器注册表和标准计时器等待器各 2 项），全部通过。设计阶段也已用独立样例核对静态构造、取最大编号旧值和耗尽拒绝，以及各内存序的计数入口。其余项目集成、基准和发布验证在实施后执行。
