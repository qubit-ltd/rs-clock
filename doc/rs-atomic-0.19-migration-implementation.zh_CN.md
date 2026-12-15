# rs-clock 原子操作迁移实施计划

> **面向主控 agent**　使用 `subagent-driven-development` 按下方依赖图派发任务。每个子 agent 收到自己的文件清单、接口和验收命令。主控负责共享依赖、补丁合并和最终验证。

**目标**　按设计迁移全部 20 个直接使用原子的文件，保留原有内存序、返回值、时钟域分配逻辑及模型覆盖。
**技术基线**　Rust 1.100.1、Edition 2024、`qubit-atomic` 0.19.0、`qubit-atomic-loom` 0.0.0。已核对的上游提交为 `2cc8150f019ba8827ece1d88327a8aa46af84f12`。
**设计依据**　[rs-clock 原子操作迁移设计](rs-atomic-0.19-migration-design.zh_CN.md)。

## 主控调度规则

- [ ] 在 `rs-clock` 根目录读取适用的 `AGENTS.md`，保存起始 `git status --short`、`git diff --binary HEAD` 和任务相关的未跟踪文件清单。基线是当前工作树。尤其保留已修改的 `Cargo.toml`、`Cargo.lock`、`src/monotonic/clock_domain.rs` 和测试文件中的既有改动。
- [ ] 由主控完成 T0。为 T1–T5 各准备一份包含 T0 的独立源码副本，统一使用 `<任务目录>/rs-clock` 和相邻的 `<任务目录>/rs-atomic`。从实际工作树复制，保留任务相关的未跟踪文件和文件模式，跳过 `.git`、`target` 与构建输出。每份副本的原始快照单独保留以生成任务增量。相邻上游可由各副本链接到同一个经确认的只读 checkout。
- [ ] 每个子 agent 使用自己任务目录内的 `CARGO_TARGET_DIR`，避免读到其他任务的半成品或竞争编译锁。各任务的聚焦 Cargo 命令加 `--locked`。仅 T0 在接入依赖时更新锁文件。子 agent 如发现工具链或锁文件问题，报告主控处理。
- [ ] 按任务 ID 分别派发 T1–T5，每条派发消息包含设计与本文路径、绝对工作目录、该任务正文、写入范围、验证命令和交付格式。要求返回相对于任务初始快照的补丁、文件清单、执行过的命令及退出码、发现的偏差和未验证项。补丁须能表示新增与删除。
- [ ] 主控收到补丁后按写入集合检查。T1 和 T5 先审接口与构建条件，T2–T4 聚焦内存序、断言及改动范围。先在独立集成副本逐份检查和应用补丁，再比较原工作树快照并逐项写回。若将两个副本命名为同一父目录下的 `before` 和 `after`，可从该父目录运行 `git diff --no-index --no-renames --binary -- before after > task.patch`。有变更时退出码为 1。检查补丁路径前缀后，在集成副本根目录依次执行 `git apply --check -p2 <补丁绝对路径>` 和 `git apply -p2 <补丁绝对路径>`。若出现重叠或用户新增修改，由主控按当前内容合并并补跑受影响的测试。暂存、提交或推送遵循当时的用户授权。

## 调度图

所有路径相对于 `rs-clock`。T2–T4 的代码可独立编写，统一在 T0 解锁后派发，以便每个任务完成自己的聚焦验证。

| 任务 | 前置任务 | 最小解锁产物 | 写入集合 | 聚焦验证 | 集成归属 | 审查时机 |
| --- | --- | --- | --- | --- | --- | --- |
| T0 路径依赖与快照 | 无 | 清单、锁文件及两个本地包解析成功 | `Cargo.toml`、`Cargo.lock` | `cargo check --locked --lib`、`cargo metadata --locked` | T6 | 立即 |
| T1 通知锁存器 | T0 | 共享源码可分别以两个原子类型编译，原有两项模型通过 | `src/sleep/internal/{mod,notification_latch}.rs`、`src/test_util/loom/{mod,loom_notification_latch}.rs`、`tests/sleep/internal/notification_latch_tests.rs` | `sleep_tests` 普通和 Loom 构建 | T6 | 立即 |
| T2 时钟域与单调时钟测试 | T0 | 继续分配原子旧值，耗尽与并发唯一性测试通过 | `src/monotonic/clock_domain.rs`、`tests/monotonic/{clock_domain,manual_deadline_future,manual_waiter_future}_tests.rs`、`tests/monotonic/internal/{advance_effects,waiter_registration_guard}_tests.rs` | `--lib allocate_clock_domain_identifier`、`--test monotonic_tests` | T6 | 批量 |
| T3 计时器与基准 | T0 | Tokio 关闭、调度器注入及计数、计时器测试与基准均能使用新接口 | `src/timer/internal/{std_timer_scheduler,tokio_runtime_shutdown_state}.rs`、`tests/timer/internal/std_timer_scheduler_tests.rs`、`tests/timer_tests/timer/internal/{manual_timer_future,std_timer_waiter_state,tokio_runtime_liveness}_tests.rs`、`tests/timer_tests/timer/support/timer_future_driver.rs`、`benches/std_timer_scheduler.rs` | Tokio、coverage 与标准调度器基准目标 | T6 | 批量 |
| T4 测试支持与其余用例 | T0 | 测试支持、计数器和标志按原顺序迁移 | `src/test_util/fault_injecting_timer.rs`、`tests/{test_util/fault_injecting_timer,internal/panic_fanout,scenario/retry_backoff,wall/manual_wall_clock,waker_clone_reentrancy}_tests.rs` | 带 `test-util` 的相关五个测试目标 | T6 | 批量 |
| T5 CI 与指南 | T0 | 固定上游提交的验证 job，源码开发说明 | `.github/workflows/ci.yml`、`doc/user_guide.en.md`、`doc/user_guide.zh_CN.md` | YAML / actionlint 与 CI 准备路径检查 | T6 | 立即 |
| T6 集成与发布核对 | T1、T2、T3、T4、T5 | 集成验证记录和发布状态 | 合并任务补丁，修正须回到所属任务文件 | 单一负责人运行全量矩阵 | T6 | 立即 |

```mermaid
flowchart TD
    T0["T0 路径依赖与快照"] --> T1["T1 通知锁存器"]
    T0 --> T2["T2 时钟域与单调时钟测试"]
    T0 --> T3["T3 计时器与基准"]
    T0 --> T4["T4 测试支持与其余用例"]
    T0 --> T5["T5 CI 与指南"]
    T1 --> T6["T6 集成与发布核对"]
    T2 --> T6
    T3 --> T6
    T4 --> T6
    T5 --> T6
```

## 任务通用的操作映射

| 原语义 | 0.19 调用 |
| --- | --- |
| Acquire 读、Release 写 | `load()`、`store(v)` |
| Relaxed 读、Relaxed 加一 | `load_relaxed()`、`relaxed().fetch_inc()` |
| AcqRel 加一 | `fetch_inc()` |
| SeqCst 读、写、加一 | `load_seq_cst()`、`store_seq_cst(v)`、`seq_cst().fetch_inc()` |
| 布尔 AcqRel 交换为 false | `fetch_clear()` |
| 布尔 Release OR | `rmw(RmwOrder::Release).fetch_or(true)` |
| Relaxed 条件更新取旧值 | `relaxed().try_fetch_update(f)` |

生产及普通测试的别名来自 `qubit_atomic::atomic::primitive`。静态值使用 `const_new`，运行期使用 `new`。保留现有 `Arc` 所有权、锁保护的联合状态和标准排序比较中的 `std::cmp::Ordering`。0.19 的裸 `fetch_inc()` 是 AcqRel，Relaxed 和 SeqCst 调用都应显式选择视图。保留所有现有条件编译、故障路径、返回值和测试断言，除 T1 明确移除的隐藏模型适配器。

### T0 路径依赖与快照

- [ ] 验证本地相邻仓库的两份清单和 API，记录实际 Git 提交和状态。以同一 checkout 同时解析生产包与模型包。
- [ ] 在已有表内加入下列依赖。保留已有的 `loom-model = ["dep:loom", "test-util"]`、`loom` 和 Tokio 配置。

```toml
[dependencies]
qubit-atomic = { version = "0.19", path = "../rs-atomic" }

[dev-dependencies]
qubit-atomic-loom = { path = "../rs-atomic/loom" }
```

- [ ] 运行下列命令。首条用于按已有解析结果增量更新 `Cargo.lock`，审查锁文件里仅有新增路径依赖及必要的传递变化。后两条退出码应为 0。

```sh
cargo +1.100.1 check --lib
cargo +1.100.1 check --locked --lib
cargo +1.100.1 metadata --locked --format-version 1
```

- [ ] 在 metadata 中核对 `qubit-atomic` 为 0.19.0、`source` 为 `null`、清单为相邻根目录，`qubit-atomic-loom` 为 0.0.0、`source` 为 `null`、清单为相邻 `loom/Cargo.toml`，在 `qubit-clock` 中依赖类型分别为普通和 dev。确认模型包解析到同一个生产包 ID。通过后生成并行批次快照。

### T1 通知锁存器

- [ ] 把 `notification_latch.rs` 的 std/Loom 条件导入替换成父模块导入，生产父模块导入以下类型。保留 `NotificationLatch::new()` 中的 `AtomicBool::new(false)` 和原有方法签名。

```rust
// src/sleep/internal/mod.rs
use qubit_atomic::RmwOrder;
use qubit_atomic::atomic::primitive::AtomicBool;

// src/sleep/internal/notification_latch.rs
use super::AtomicBool;
use super::RmwOrder;
```

- [ ] 将三个方法的原子操作依次换成以下代码，通知发布保持一次 Release OR，领取返回清除前的状态。

```rust
pub(crate) fn notify(&self) {
    self.notified.rmw(RmwOrder::Release).fetch_or(true);
}

pub(crate) fn take_notification(&self) -> bool {
    self.notified.fetch_clear()
}

pub(crate) fn clear_notification(&self) {
    self.notified.store(false);
}
```

保留三个方法已有的文档和属性。

- [ ] 在现有锁存器模型测试文件中采用下面的导入与模块。保持模型函数的 cfg 和断言，两个模型都在 `model(|| { ... })` 内用 `NotificationLatch::new()` 构造实例。

```rust
#[cfg(all(loom, feature = "loom-model"))]
use qubit_atomic_loom::LoomAtomicBool as AtomicBool;
#[cfg(all(loom, feature = "loom-model"))]
use qubit_atomic_loom::RmwOrder;

#[cfg(all(loom, feature = "loom-model"))]
#[path = "../../../src/sleep/internal/notification_latch.rs"]
mod notification_latch;

#[cfg(all(loom, feature = "loom-model"))]
use notification_latch::NotificationLatch;
```

- [ ] 从 `src/test_util/loom/mod.rs` 移除旧的同名模块声明和 `LoomNotificationLatch` 重导出，并删除仅含该转发器的源码文件。另两项模型适配器保留。交付记录注明这个隐藏入口的移除。
- [ ] 运行 `cargo +1.100.1 test --locked --test sleep_tests`，普通睡眠测试预期 6 项通过。运行下列命令，两个模型分别验证发布与领取竞争时通知仅被观察一次，以及通知合并并能被清理。

```sh
RUSTFLAGS="--cfg loom" cargo +1.100.1 test --locked --features loom-model --lib test_loom_notification_latch
```

### T2 时钟域与单调时钟测试

- [ ] 在 `src/monotonic/clock_domain.rs` 中用下列类型和实现替换原子分配。保留 `next_identifier_state` 供 `manual_waiter_registry` 使用。

```rust
use qubit_atomic::atomic::primitive::AtomicU64;

static NEXT_CLOCK_DOMAIN: AtomicU64 = AtomicU64::const_new(1);

fn allocate_clock_domain_identifier(next: &AtomicU64) -> u64 {
    next.relaxed()
        .try_fetch_update(next_identifier_state)
        .expect("monotonic clock domain identifiers exhausted")
}
```

- [ ] 在该文件增加耗尽用例，可直接调用私有分配函数。用局部原子，断言最大值发放一次，随后两次调用都 panic，游标仍为 0。

```rust
#[cfg(test)]
mod tests {
    use std::panic::catch_unwind;

    use super::AtomicU64;
    use super::allocate_clock_domain_identifier;

    #[test]
    fn test_allocate_clock_domain_identifier_exhaustion_is_terminal() {
        let next = AtomicU64::new(u64::MAX);
        assert_eq!(u64::MAX, allocate_clock_domain_identifier(&next));
        for _ in 0..2 {
            assert!(catch_unwind(|| allocate_clock_domain_identifier(&next)).is_err());
            assert_eq!(0, next.load_relaxed());
        }
    }
}
```

- [ ] 在 `tests/monotonic/clock_domain_tests.rs` 添加公开接口的并发唯一性测试，沿用现有 `HashSet` 导入。

```rust
#[test]
fn test_clock_domain_new_creates_distinct_domains_concurrently() {
    let workers: Vec<_> = (0..4)
        .map(|_| std::thread::spawn(|| (0..64).map(|_| ClockDomain::new()).collect::<Vec<_>>()))
        .collect();

    let domains: HashSet<_> = workers
        .into_iter()
        .flat_map(|worker| worker.join().expect("clock domain allocator should finish"))
        .collect();
    assert_eq!(256, domains.len());
}
```

- [ ] 在 `advance_effects_tests.rs` 和 `waiter_registration_guard_tests.rs` 使用 `AtomicUsize`、`relaxed().fetch_inc()`、`load_relaxed()`。在 `manual_deadline_future_tests.rs` 和 `manual_waiter_future_tests.rs` 使用 `AtomicUsize`、`seq_cst().fetch_inc()`、`load_seq_cst()`。保持现有构造和唤醒断言。
- [ ] 运行 `cargo +1.100.1 test --locked --lib allocate_clock_domain_identifier` 和 `cargo +1.100.1 test --locked --test monotonic_tests`。耗尽用例及并发、手动等待器用例均应通过。

### T3 计时器与基准

- [ ] 在 `std_timer_scheduler.rs` 中保留 `cfg(coverage)` 导入和静态项。两个注入标志分别用 `AtomicBool::const_new(false)`，通知计数用 `AtomicUsize::const_new(0)`。应用下列操作，保留原调用位置以及通知工作线程的顺序。

| 调度器中的原调用 | 新调用 |
| --- | --- |
| 通知计数归零、读取、递增 | `WORKER_NOTIFICATION_COUNT.store(0)`、`WORKER_NOTIFICATION_COUNT.load()`、`WORKER_NOTIFICATION_COUNT.fetch_inc()` |
| 设置下次启动失败或工作线程 panic | `FAIL_NEXT_WORKER_SPAWN.store(true)`、`PANIC_NEXT_WORKER_RUN.store(true)` |
| 消费两个注入标志的条件 | `if FAIL_NEXT_WORKER_SPAWN.fetch_clear()`、`if PANIC_NEXT_WORKER_RUN.fetch_clear()` |

- [ ] 在 `tokio_runtime_shutdown_state.rs` 改用 `AtomicBool::new(false)`、`self.shutdown.load()` 和 `self.shutdown.store(true)`，写入之后继续调用 `self.notification.notify_waiters()`。
- [ ] 在 `std_timer_scheduler_tests.rs`、`timer_future_driver.rs` 与 `benches/std_timer_scheduler.rs` 的唤醒器使用 `self.notified.store(false)`、`while !self.notified.fetch_clear()` 和 `self.notified.store(true)`。基准的停止、注册成功和完成成功标志使用 `load()`、`store(v)`，保持线程退出和结果断言。
- [ ] 在 `manual_timer_future_tests.rs`、`std_timer_waiter_state_tests.rs`、`tokio_runtime_liveness_tests.rs` 使用 `AtomicUsize` 与 `relaxed().fetch_inc()`、`load_relaxed()`。保留 `tokio_unstable` 的门控。
- [ ] 运行下列聚焦命令。Tokio 测试须实际命中关闭状态用例及不稳定钩子重入用例，coverage 目标须执行相应注入和通知计数测试，基准须完成编译链接。

```sh
RUSTFLAGS="--cfg tokio_unstable" cargo +1.100.1 test --locked --features tokio --test timer_tests tokio_runtime_
RUSTFLAGS="--cfg coverage" cargo +1.100.1 test --locked --test std_timer_notification_tests --test std_timer_spawn_failure_tests --test std_timer_worker_failure_tests
cargo +1.100.1 test --locked --test std_timer_scheduler_tests
cargo +1.100.1 bench --locked --no-run --bench std_timer_scheduler
```

### T4 测试支持与其余用例

- [ ] 在 `fault_injecting_timer.rs`、`fault_injecting_timer_tests.rs` 和 `panic_fanout_tests.rs` 用 `AtomicUsize::new(0)`、`relaxed().fetch_inc()`、`load_relaxed()` 保留计数和原有断言。
- [ ] 在 `retry_backoff_tests.rs` 和 `waker_clone_reentrancy_tests.rs` 用 `AtomicUsize`、`seq_cst().fetch_inc()`、`load_seq_cst()`。在 `manual_wall_clock_tests.rs` 用 `AtomicBool`、`store_seq_cst(true)` 和 `load_seq_cst()`。保留 wake 的克隆、释放和线程安排。
- [ ] 运行下列命令，被迁移的目标应全部通过。

```sh
cargo +1.100.1 test --locked --features test-util --test test_util_tests --test internal_tests --test scenario_tests --test wall_tests --test waker_clone_reentrancy_tests
```

### T5 CI 与指南

- [ ] 保留共享 `rust-ci` job。其各构建 job 会调用现有路径准备脚本。当前脚本按 Cargo 清单识别 `../rs-atomic` 与其 `loom/` 成员，普通共享检查使用它准备源码。验证时在没有相邻目录的临时 checkout 下运行准备命令，确认两份清单均出现。核对远端默认分支仍含两项 API。若实际远端脚本与此行为不符，向主控提交缺少的 job、日志和对应配置，统一修正后再进入 T6。[共享工作流](https://github.com/qubit-ltd/rs-infra-ci/blob/main/.github/workflows/github-ci.yml) · [路径准备脚本](https://github.com/qubit-ltd/rs-infra-tools/blob/main/.infra/lib/prepare-cargo-path-dependencies.py)
- [ ] 在同一 `jobs:` 下新增固定提交的 `atomic-loom` job。在独立 runner 上准备相邻目录，验证提交 SHA，再执行模型矩阵。以下内容可直接插入 `jobs:`，与现有 job 同级。

```yaml
  atomic-loom:
    runs-on: ubuntu-latest
    permissions:
      contents: read
    env:
      RS_ATOMIC_REVISION: 2cc8150f019ba8827ece1d88327a8aa46af84f12
    steps:
      - uses: actions/checkout@fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09
      - uses: dtolnay/rust-toolchain@6bed0761d98439e5a578e2877258200ad565ba87
        with:
          toolchain: 1.100.1
      - name: Check out atomic source
        shell: bash
        run: |
          test ! -e ../rs-atomic
          git init ../rs-atomic
          git -C ../rs-atomic remote add origin https://github.com/qubit-ltd/rs-atomic.git
          git -C ../rs-atomic fetch --depth 1 origin "$RS_ATOMIC_REVISION"
          git -C ../rs-atomic checkout --detach FETCH_HEAD
          test "$(git -C ../rs-atomic rev-parse HEAD)" = "$RS_ATOMIC_REVISION"
          test -f ../rs-atomic/Cargo.toml
          test -f ../rs-atomic/loom/Cargo.toml
      - name: Run Loom models
        env:
          RUSTFLAGS: --cfg loom
        run: cargo +1.100.1 test --locked --features loom-model loom
```

- [ ] 在两个用户指南现有 Loom 命令前说明相邻 `rs-atomic` 源码 checkout 是运行模型的依赖，并给出固定 SHA 与命令 `RUSTFLAGS="--cfg loom" cargo +1.100.1 test --locked --features loom-model loom`。记录模型包仅用于本地源代码测试。移除指南中已经失效的调用方式时，保留其余已有文案。
- [ ] 用 `actionlint .github/workflows/ci.yml` 检查工作流。如果本机缺少 actionlint，用可用的 YAML 解析器确认工作流结构，并在交付中将 actionlint 与托管运行标为待验证。远端准备可在独立源码副本中运行 `./.infra/bin/prepare-local-path-dependencies.sh`，检查其实际 checkout、两个 Cargo 清单和 `cargo +1.100.1 metadata --locked --format-version 1`。汇报固定提交 job 和共享 job 各自的验证证据。

### T6 集成与发布核对

- [ ] 主控逐份应用补丁，检查 `git diff --check`，核对写入集合、原有未提交修改和明确删除的隐藏模型适配器。使用以下搜索进行审计。首条预期无匹配，第二条逐项审查与原调用的等价性。

```sh
rg -n 'sync::atomic|as_std_atomic|as_loom_atomic' src tests benches
rg -n 'qubit_atomic|fetch_clear|try_fetch_update|fetch_inc|load_(relaxed|seq_cst)|store_seq_cst|RmwOrder' src tests benches
```

- [ ] 核对 T0 的依赖解析结果，由主控顺序执行以下完整矩阵。每项应以 0 退出，条件测试须实际运行。预期匹配 6 项现有 Loom 模型，其中两项为锁存器。

```sh
cargo +1.100.1 metadata --locked --format-version 1
cargo +1.100.1 test --locked
cargo +1.100.1 test --locked --all-features
cargo +1.100.1 bench --locked --no-run --all-features
RUSTFLAGS="--cfg tokio_unstable" cargo +1.100.1 test --locked --features tokio --test timer_tests
RUSTFLAGS="--cfg coverage" cargo +1.100.1 test --locked --test std_timer_notification_tests --test std_timer_spawn_failure_tests --test std_timer_worker_failure_tests
RUSTFLAGS="--cfg loom" cargo +1.100.1 test --locked --features loom-model --lib test_loom_notification_latch
RUSTFLAGS="--cfg loom" cargo +1.100.1 test --locked --features loom-model loom
```

- [ ] 在注册表可解析兼容版本时，于集成副本运行 `cargo +1.100.1 package`。检查生成的 `qubit-clock` 归档内规范化的 `Cargo.toml`。生产依赖应保留 0.19 的版本要求且移除本地路径，开发模型包应从该清单移除。若实际注册表版本缺失或其 API 与本地源码不同，分别记录命令、解析版本与错误，将发布状态标为受阻。本地迁移的验收结果单独报告。
- [ ] 核对设计覆盖项。T0 + T5 负责依赖和 CI，T1 负责生产及 Loom 锁存器与隐藏入口，T2 负责发号和耗尽，T3 负责 Tokio、覆盖率分支和基准，T4 负责其他原子调用，T6 负责组合验证与打包。每项通过后回填实际执行命令和结果。最终交付列出改动、可能受影响的外部模型用户、测试结果、托管 CI 状态及发布状态。

编制计划时已核对固定提交在 GitHub 上包含模型包清单，验证了补丁交接命令，并将工作流片段与现有 CI 合并后通过 `actionlint`。实际源码迁移、托管 CI 和发布验证由本计划执行阶段完成。
