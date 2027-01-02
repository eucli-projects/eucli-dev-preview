# eucli-dev-preview

对业务仓库**零侵入**的多应用开发联调编排 CLI：所有联合启动预设直接注册并保存在本工具自己的便携数据文件（可执行文件同目录 `presets.json`，支持 `--store` 覆盖）中。

## 核心特点

- **对业务仓库零侵入**：各应用仓库完全不需要感知本工具存在，无需写说明卡片或接入跨仓协议；只需像平常一样提供自己的标准命令行启动能力即可。
- **内置便携预设库**：支持 `preset register / list / show / remove`，像 `eucli-run` 管登记表一样在本工具内管理任意数量的联调组合。
- **步骤间动态传值**：前一步在 `stdout` 输出单行 JSON 就绪信息，后续步骤参数或环境变量中用 `{{stepId.field}}` 直接引用；同时支持 `--var k=v`（`{{var.k}}`）、`--step-dir stepId=<分支目录>` 切任意分支工作树与 `--step-arg stepId=<附加参数>`。
- **统一生死与回滚**：中途任意步骤失败自动逆序回滚已启动上游；主窗口退出或收到 `Ctrl+C` / `stdin EOF` 时按逆序优雅停机。

## 快速用法

```powershell
# 注册一条联调预设（例如 box + studio）
eucli-dev-preview preset register --file preset.json --force

# 查看已注册预设与解析后的执行计划
eucli-dev-preview preset list
eucli-dev-preview plan box-studio

# 一键启动联调
eucli-dev-preview run box-studio

# 把某个步骤切到特定分支目录或追加临时参数
eucli-dev-preview run box-studio --step-dir studio=E:\path\to\branch --step-arg studio=--headless
```

## 常用验证命令

- **快速本地自检**：`go -C .dev-tools run ./cmd/run-actions --root .. verify-fast`（执行 Rust 格式/Clippy/单测、Go 静态门禁、文档体检、密钥扫描、多栈基线与测试体系元自检）
- **离线全量验收**：`go -C .dev-tools run ./cmd/run-actions --root .. verify-all-local`（或运行 `verify-all` 经 `ci-route` 复用/触发双平台云端 CI）

## 完整总目录

### 一、开发与治理支撑底座（[开发工具总索引](.dev-tools/README.md)）

| 模块 / 工具 | 干嘛的 | 什么时候翻阅 |
| --- | --- | --- |
| [共享支撑底座 (`common/`)](.dev-tools/common/README.md) | 零依赖公共支撑：自隔离会话、进程树回收、哨兵目录、零污染守卫、造数引擎、CI 路由与云端日志归档 | 维护或扩展仓库级验证原子时 |
| [跨平台动作执行器 (`run-actions`)](.dev-tools/cmd/run-actions/README.md) | 读取 `eucli-run.json` 顺序或有界并行编排薄封装动作并带循环调用栈保护 | 维护分层验证入口时 |
| [云端 CI 路由器 (`ci-route`)](.dev-tools/cmd/ci-route/README.md) | 将 `verify-all` / `verify-instances` 默认路由云端 CI（跑完自动归档日志）并保留 `*-local` 兜底 | 排查云端验证路由或离线兜底时 |
| [云端日志滚动档案 (`ci-logs`)](.dev-tools/cmd/ci-logs/README.md) | 增量拉取最近 100 次云端测试与发版完整日志、作业耗时与汇总索引，自适应单仓/多分支空间落点并自带局部忽略 | 定期复盘云端耗时瓶颈、偶发抖动与历史失败根因时 |
| [测试数据生成器 (`eucli-testdata`)](.dev-tools/cmd/eucli-testdata/README.md) | **推荐日常开发与排障首选**：确定性外部目录测试数据生成器（`list` / `generate` / `clean`） | 日常开发、联调、压测、复现缺陷生成隔离数据时 |

### 二、独立验证原子（均可独立直调且自带负向反证）

| 验证原子 | 干嘛的 | 覆盖边界 |
| --- | --- | --- |
| [静态文档体检 (`verify-doc-check`)](.dev-tools/cmd/verify-doc-check/README.md) | `edm` 严格一跳文档门禁与双项负向反证 | 死链、野文档、一跳深度与依赖锚点 |
| [静态密钥扫描 (`verify-secret-scan`)](.dev-tools/cmd/verify-secret-scan/README.md) | `gitleaks` 三模式脱敏扫描与陷阱负向反证 | 工作区、暂存区、全历史与官方规则继承 |
| [静态代码检查 (`verify-static-lint`)](.dev-tools/cmd/verify-static-lint/README.md) | `gofmt`、`go build`、`go vet` 与 `golangci-lint` | `.dev-tools` 模块编译、类型与 14 项基线规则门禁 |
| [单一事实源基线 (`verify-ssot`)](.dev-tools/cmd/verify-ssot/README.md) | 通用基线 + 模板提示：自动核对现存根清单版本一致性并输出按仓定制核查方向 | 跨清单版本漂移/畸形清单拦截与 `template_baseline` 定制引导 |
| [多栈 Lint 配置基线 (`verify-lint-baseline`)](.dev-tools/cmd/verify-lint-baseline/README.md) | 通用基线 + 模板提示：递归核对 `Cargo.toml` 等多栈严格 Lint 配置基线（`LINT-09/10/11`） | Rust `[lints.clippy]` 严格基线守卫与 `template_baseline` 定制引导 |
| [硬编码超时反模式基线 (`verify-timeout-baseline`)](.dev-tools/cmd/verify-timeout-baseline/README.md) | 通用基线 + 模板提示：全仓扫描非测试 Go 与 JS/TS 裸写硬编码超时（`AP-01`）并输出定制清单 | Go/JS/TS 硬编码超时拦截与 `template_baseline` 定制引导 |
| [测试体系元自检 (`verify-test-system`)](.dev-tools/cmd/verify-test-system/README.md) | 校验仓库测试与治理体系自身全部技术栈无关硬规范 | 隔离、原子、`.golangci.yml`/密钥/Git/CI（`CI-01`/`CI-02`）、文件行数（`SIZE-01`）、一跳文档与洁净度 |
| [隔离与进程树自检 (`verify-isolation`)](.dev-tools/cmd/verify-isolation/README.md) | 真实探针黑盒验证五项隔离与进程树不变量 | 并发、锁/端口冲突、优先级、孙进程清零与零污染 |
| [测试数据基线与端到端验收 (`verify-testdata`)](.dev-tools/cmd/verify-testdata/README.md) | 通用基线 + 模板提示：校验 `eucli-testdata` 目录与全生命周期确定性契约，并提醒日常推荐用法及按仓接入业务主题 | `--static` 快速目录核验与模板提示接入 `verify-static`，全套确定性/防重追加/路径守卫/安全回收与零污染黑盒验收接入 `verify-instances-local` |
| [可复现构建验收 (`verify-repro-build`)](.dev-tools/cmd/verify-repro-build/README.md) | 双目录独立缓存验证产物逐字节 SHA-256 一致 | Go 可复现编译、通用命令文件与归档逐项差异定位 |
| [性能基准验收 (`verify-benchmark`)](.dev-tools/cmd/verify-benchmark/README.md) | 预热加多轮采样的中位数/P95 性能门禁原子 | 绝对阈值与基线 JSON 回归退化双重门禁 |

### 三、按仓定制占位入口（运行即提示补全或删除）

| 占位入口 | 对应场景 | 处理方式 |
| --- | --- | --- |
| [功能正确性 (`verify-functional`)](.dev-tools/cmd/verify-functional/README.md) | 预设管理、模板插值、计划解析、失败回滚与属性/回归测试 | 运行查看指引；适用时就地替换，不适用直接删除 |
| [数据迁移与恢复 (`verify-data-migration`)](.dev-tools/cmd/verify-data-migration/README.md) | 便携 `presets.json` 跨 `schemaVersion` 升级、旧版兼容与损坏恢复 | 运行查看指引；适用时就地替换，不适用直接删除 |
| [子进程安全与进程树 (`verify-subprocess-safety`)](.dev-tools/cmd/verify-subprocess-safety/README.md) | 编排子进程输出限流、就绪超时与跨平台整棵进程树清理 | 运行查看指引；适用时就地替换，不适用直接删除 |
| [云端构建缓存互通 (`verify-build-cache`)](.dev-tools/cmd/verify-build-cache/README.md) | Rust Cargo 与 Go 工具链在日常 CI 与发版工作流间的缓存互通 | 运行查看指引；适用时就地落实，不适用直接删除 |
| [路径与文件名函数化归口 (`verify-path-centralization`)](.dev-tools/cmd/verify-path-centralization/README.md) | `presets.json`、`eucli-run.json` 与临时文件路径收敛到统一入口派生 | 运行查看指引；适用时就地替换，不适用直接删除 |
