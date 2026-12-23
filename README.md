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
