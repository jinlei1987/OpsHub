# OpsHub 开发计划

[返回首页](../README.md) · [当前版本使用指南](guide.md)

## v0.10.0 · 驱动、服务器接入与手动更新

[安装与变更说明](0.10.0.md)

| 范围 | 验收场景 | 验证边界 |
| --- | --- | --- |
| 数据库 | 检查 Oracle 驱动选择、金仓同名表隔离和旧驱动兼容、PostgreSQL 驱动导入 | 浏览器模拟、JDBC 元数据夹具和独立驱动目录，未连接业务数据库 |
| 服务器 | 混合 ZIP 跳过加密会话、核对天玥绑定、批量关闭活动终端 | Rust 样例和界面模拟，不代替客户现场的天玥登录 |
| 更新 | 启动时不检查，手动检查、二次确认、取消、网络错误及版本检查 | 界面模拟与本机单元测试，实际跨版本升级需下一正式版验证 |

## v0.9.0 · 项目监控与故障时间线

[操作路径与限制](guide.md#项目监控与故障时间线)

| 范围 | 验收场景 | 验证边界 |
| --- | --- | --- |
| 数据库 1–5 | 实测 MySQL 复制正常与执行线程暂停、PostgreSQL 流复制与暂停回放。核对性能计数、健康检查、字段和索引快照、隔离空库恢复与行数 | 临时 MySQL 8 和 PostgreSQL 16。恢复演练会写入专用库，不自动清理对象 |
| SSH 与站点 6–10 | 回放历史趋势、根盘预测、文件历史与差异、证书和 HTTP 状态变化 | 使用模拟历史、界面 IPC 替身和回环 HTTP 测试。没有连续运行 7 天或连接日常主机 |
| Docker 11–14 | 检查日志选项白名单、采样建议、发布前后均值与主机、容器、数据库关联 | 使用适配器用例和模拟样本。已发布端口只说明可能的关联，网站指标来自手动选择的检查 |
| 故障时间线 15 | 异常与恢复按项目、环境和时间筛选，核对过期记录清理 | 浏览器测试使用模拟存储。未启用或已停止采集的时间段没有记录 |

复测时先执行 `pnpm jdbc`，准备本地镜像 `mysql:8.0` 与 `postgres:16-alpine`。两个脚本使用临时 Compose 项目和回环随机端口。为限制测试资源占用，依次运行以下命令。

```sh
python3 tests/replication-fixture.py
TEST_POSTGRES_ONLY=1 TEST_MONITOR_ONLY=1 python3 tests/backup-fixture.py
TEST_MYSQL_ONLY=1 TEST_MONITOR_ONLY=1 python3 tests/backup-fixture.py
pnpm test:ui tests/monitoring.spec.ts
```

关闭巡检和网站检查即可停止采样。回退应用前先退出并备份工作区，保留独立的加密监控文件和驱动。回退应用不会撤销已执行的恢复演练。

## v0.9.0 · 数据库、SSH、容器联动

[操作路径和回退方法](guide.md#从容器排查到数据库)

| 范围 | 隔离验证 | 验证边界 |
| --- | --- | --- |
| 上轮补测 | 回环 SSH 下构建镜像、两端转移临时卷、tmux 分离后接续同一进程。Chromium 授权通知 | 两个 SSH 端点共用同一 Docker 引擎。独立实体主机、系统通知送达与原生文件拖放另验 |
| 数据库 1–5 | 查询刷新与高亮、复合主键和外键、生成 SQL、字段比较、容量统计。临时 MySQL 8、PostgreSQL 16 核对目录接口 | 复杂表定义只提示手工核对，容量增长为本次面板采样 |
| SSH 6–10 | 主机采样、命令辅助、输出过滤与项目加密隔离、文件校验、改名防覆盖、Linux 环境读取 | 临时文件与回环会话，未操作日常主机 |
| Docker 11–15 | 跳转文件、终端参数、过滤日志、告警、临时 Compose 服务 1 → 2 → 1 以及过期预览拦截 | 仅普通无状态服务。桌面交互用 IPC 替身，变更逻辑在隔离引擎资源上另验 |
| 联动 | 同主机文件路径、关联数据库端口复核、异常日志、按 ID 查看本机发布记录，取消不回滚 | 未执行真实业务发布或回滚 |

在已安装依赖的开发环境执行以下命令。回环测试会在随机命名的临时容器中安装 tmux。Compose 测试需要已缓存的 python:3.12-alpine 和本机 Docker。勿指定日常服务作为测试目标。

```sh
pnpm jdbc
pnpm test
OPSHUB_TEST_ADMIN=1 python3 tests/backup-fixture.py
uv run --offline tests/loopback-ops.py
python3 tests/host-admin.py
docker run --rm --network none --pull=never -v "$PWD/tests/host-admin.py:/work/tests/host-admin.py:ro" -v "$PWD/src-tauri/src/ops/linux-admin.py:/work/src-tauri/src/ops/linux-admin.py:ro" python:3.12-alpine python /work/tests/host-admin.py
RUST_TEST_THREADS=1 uv run --offline tests/ssh-fixture.py
OPSHUB_DOCKER_TEST=isolated cargo test --offline --locked --manifest-path src-tauri/Cargo.toml docker_fixture_scale -- --ignored
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --offline --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
pnpm run build
pnpm exec playwright test --workers=3 --timeout=75000
```

## v0.9.0 · 凭据迁移、十五项运维功能与统一入口

[功能入口及回退说明](guide.md#凭据运维工具和任务中心)

| 验收范围 | 已验证 | 仍需实机场景 |
| --- | --- | --- |
| 凭据 | 替身验证逐项导入、授权失败、单条重试、部分成功保持及复用解锁 | macOS 和 Windows 系统授权窗口 |
| 数据库 1–5 | 隔离 MySQL 8、PostgreSQL 16 创建及修改视图、拒绝过期基线、建用户和角色、改密和授权。隔离 Redis 7 读取计数及切库。只读保护单测，界面取消不发送变更 | 不同权限账号、生产规模慢查询趋势和计划建议 |
| SSH 6–10 | 回环 SSH、临时文件权限、公钥备份与撤销、隔离 Linux 的 BusyBox 巡检、账号命令替身及界面验证，tmux 新标签及只读巡检入口 | 真实 tmux 恢复、系统账号和公钥变更、原生文件拖放 |
| Docker 11–15 | 本机用空构建上下文验证 Dockerfile 参数和标签，隔离容器验证配置读取、文件操作和启停。临时卷使用缓存 Alpine 镜像的 BusyBox 在同一引擎完成 TAR 中转和新卷恢复。界面替身验证告警、模板及取消下载 | 跨两台真实引擎、远端构建和系统通知 |
| 统一入口 | 搜索跳转、任务筛选、凭据导入部分失败与重试状态 | 原生窗口快捷键及长时间使用 |

隔离验收命令

- `OPSHUB_TEST_ADMIN=1 python3 tests/backup-fixture.py` 使用随机命名的临时 Compose 项目，依赖已缓存的测试镜像。
- `OPSHUB_TEST_CATALOG_ONLY=1 bash tests/member-fixture.sh` 在本机临时 Redis 7 实例核对两个 DB 的计数与键，退出时清理容器。
- `cargo test --offline --locked --manifest-path src-tauri/Cargo.toml isolated_volume_roundtrip -- --ignored` 和同样参数的 `isolated_dockerfile_build` 在本机 Docker 上创建并清理临时卷、测试镜像。
- `python3 tests/host-admin.py` 和 `RUST_TEST_THREADS=1 uv run --offline tests/ssh-fixture.py` 使用临时目录和回环 SSH。
- `pnpm run build` 后运行 `pnpm exec playwright test tests/activity-center.spec.ts tests/project-access.spec.ts tests/database-tools.spec.ts tests/redis-scan.spec.ts tests/database-scope.spec.ts tests/ssh.spec.ts tests/ops.spec.ts`。
- `cargo test --locked --offline --manifest-path src-tauri/Cargo.toml` 运行默认测试。标记 ignored 的真实资源用例需单独准备隔离环境，不要针对日常使用的资源直接运行。

## v0.9.0 · 项目运维概览与十五项常用操作

[操作路径、限制和回退方法](guide.md#项目运维概览与常用操作)

| 范围 | 验收重点 |
| --- | --- |
| 数据库 1–5 | 按批次追加和分表，核对末行及脱敏。选择外键回填草稿，检查撤销、重做和内容搜索。分别在 MySQL 和 PostgreSQL 验证保存点回退及语句失败后保留先前修改。 |
| SSH 6–10 | 只解析静态主机。重新打开文件恢复草稿，不自动写回。回环 SFTP 对比及双向同步，检查备份和旧版本拒绝。分段定位、跨跳连接及环境隔离。 |
| Docker 11–15 | 隔离容器读取变更、健康历史和分层。界面验证历史翻页。双 SSH 回环通道传输超过缓冲区的测试流，核对镜像 ID 不匹配时停止。命令由测试替身应答，未向两台真实服务器传输镜像。 |
| 项目概览 | 未勾选时不轮询。选中目标才显示采样，停止后清空。异常和恢复按项目及环境展示。 |

本轮验收结果

- 隔离 MySQL 8 和 PostgreSQL 16 的目录、恢复、权限、跨库及事务用例通过，临时库已清理。前一轮中断的例子也已跑完。
- 界面套件 133 项，整轮通过 130 项。修正历史记录等待时机、非分页 Excel 入口和文件窗口关闭方式的测试后，单独重跑其余 3 项全部通过。另行复核了保存点确认、分层和 SSH 静态主机导入。
- Rust 默认用例通过 71 项，另跑驱动生命周期 1 项、SSH 回环 13 项、Docker 隔离发布 2 项。其余需要专门环境的忽略用例未全部运行。
- 前端构建、Rust 格式和 Clippy 检查通过。JDBC 驱动检查通过 6 项，未配置 GBase 8a、8c，跳过对应 2 项。

依次运行以下检查。需要本机独立的 Docker 测试环境和对应测试镜像，不能指向业务引擎。Playwright 使用模拟 IPC，原生弹窗和真实服务器仍需单独验收。

```sh
pnpm jdbc
OPSHUB_TEST_DIRECTORY=1 python3 tests/backup-fixture.py
TEST_SCOPE_ONLY=1 python3 tests/backup-fixture.py
pnpm test
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml
cargo test --locked --offline --manifest-path src-tauri/Cargo.toml driver_cycle -- --ignored
cargo clippy --locked --offline --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
RUST_TEST_THREADS=1 uv run --offline tests/ssh-fixture.py
OPSHUB_TEST_PYTHON_ALPINE=1 OPSHUB_DOCKER_TEST=isolated cargo test --locked --offline --manifest-path src-tauri/Cargo.toml docker_fixture_release -- --ignored --test-threads=1
pnpm build
pnpm exec playwright test --workers=3 --timeout=100000
```

## v0.9.0 · 数据导入、远端文件与容器排查

[操作指南](guide.md#表数据跳板机和容器管理)。验证只使用隔离数据，界面自动化使用模拟 IPC，原生系统确认框需人工验收。

本轮隔离库已验证 MySQL 和 PostgreSQL 的主键匹配与命中行版本、函数定义读回、外键及父行定位。之前超时的更新、旧版本拒绝、恢复、存储过程与触发器用例已在两种隔离库补测通过。SSH 回环用例和 Docker 隔离容器用例已通过，文件覆盖的确认选择由测试替身提供。

| 范围 | 验收方法 |
| --- | --- |
| ① XLSX | 将两个结果集写入工作簿，读回第二张表，核对下划线、长数字、日期和以等号开头的原文。 |
| ② 导入 | MySQL 和 PostgreSQL 以主键匹配，核对冲突、原行版本、提交与恢复。界面按停止、跳过、更新三个策略核对行数和未改列。 |
| ③ 反向外键、④ 对象目录 | 先定位父行，再从父行返回引用的子表。用隔离库检查函数、存储过程和触发器的目录与定义。 |
| ⑤ SSH 单跳 | 临时项目保存跳板凭据，无打开的上游终端时建立连接。更换环境后必须停止。 |
| ⑥ 传输、⑦ 编辑 | 回环 SFTP 验证跳过、改名、修改时间判定、覆盖及取消、断点恢复。多文件切换后保留草稿，断线禁用保存，冲突时核对远端最新版。 |
| ⑧ 进程、⑨ 日志、⑩ 容器管理 | 本机随机测试容器验证进程、时间窗口、暂停与恢复、重命名后改回。检查启动模板不带环境值。时间线与取消操作用界面替身验证。 |

沿用下方隔离验证命令，另可用以下命令检查容器管理与发布回退。要求 Docker 已指向本机隔离引擎且有测试镜像。

~~~sh
OPSHUB_TEST_PYTHON_ALPINE=1 OPSHUB_DOCKER_TEST=isolated cargo test --offline --locked --manifest-path src-tauri/Cargo.toml docker_fixture_release -- --ignored --test-threads=1
~~~

## v0.9.0 · 表数据、跳板机和容器管理

[十项操作的入口、限制和回退方法](guide.md#表数据跳板机和容器管理)。

| 范围 | 验收方法及实测边界 |
| --- | --- |
| ① 筛选方案、② 外键定位 | Chromium 模拟保存、重新加载工作区、按值跳转和返回。临时 PostgreSQL 16 与 MySQL 8 用真实外键元数据筛选父表，检验只返回匹配行。 |
| ③ Redis 键、④ MongoDB 索引 | 隔离 Redis 7 及 MongoDB 7 验证五种键的创建、复制、改名、过期设置和索引读回。TTL 测试核对索引定义，不等待后台清理。 |
| ⑤ SSH 跳板、⑥ 打包下载、⑦ 中断续传 | 回环 SSH 和 SFTP 验证跳板转发、打包、拒绝覆盖和部分文件校验。使用临时项目验证清单加密和断点校验。独立进程在锁定时无法恢复，重新解锁后读回原断点。凭据变化或断点损坏时拒绝恢复。恢复入口用模拟会话验证，不执行真实业务主机操作。 |
| ⑧ 克隆、⑨ CPU 与内存、⑩ Docker 网络 | 本机临时容器核对克隆后停止、原容器仍运行、资源限制读回及回滚。临时 bridge 验证创建、加入、退出和重复提交拦截。界面通过模拟引擎验证预览和取消。 |

以下命令使用隔离资源。运行前确认 Docker 指向本机测试引擎，已准备 JDBC 运行时、驱动及测试镜像。原生确认框未做自动点击。

~~~sh
pnpm test
pnpm build
pnpm test:ui
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
OPSHUB_TEST_DIRECTORY=1 python3 tests/backup-fixture.py
bash tests/member-fixture.sh
RUST_TEST_THREADS=1 uv run --offline tests/ssh-fixture.py
cargo test --locked --manifest-path src-tauri/Cargo.toml isolated_transfer_checkpoint -- --ignored
OPSHUB_TEST_PYTHON_ALPINE=1 OPSHUB_DOCKER_TEST=isolated cargo test --locked --manifest-path src-tauri/Cargo.toml docker_fixture_release -- --ignored --test-threads=1
OPSHUB_DOCKER_TEST=isolated cargo test --locked --manifest-path src-tauri/Cargo.toml docker_fixture_network_membership -- --ignored
~~~

## v0.9.0 · 对比、分发与配置管理

[十项功能的使用入口与回退方法](guide.md#数据库工具与多机运维)。

| 范围 | 验收方法及实测边界 |
| --- | --- |
| ① 对象搜索、② 结果对比 | Chromium 模拟多个库、不同查询和按键对比。临时 MySQL 8 与 PostgreSQL 16 验证按注释检索。 |
| ③ 跨机配置对比、④ 文件分发、⑤ 转发方案 | 模拟多会话、取消分发和保存方案。回环 SFTP 验证新增、拒绝过期版本、二进制覆盖和备份。未连接实际业务主机。 |
| ⑥ 独立容器配置、⑦ 实时事件、⑧ 镜像更新检查 | 临时无网络容器验证重建、变量和重启策略、事件读取、手动回滚及健康检查失败恢复。端口和挂载变更由单元测试覆盖。镜像检查使用模拟摘要与本机模拟清单，不访问真实仓库。 |
| ⑨ 用户与权限、⑩ 数据字典与 ER 图 | 临时双库测试直接授权、拒绝重复授权、撤销、非法名称和外键元数据。界面测试覆盖取消及外键跳转。 |

可在已有对应测试镜像的本机运行以下命令。数据库测试创建随机 Compose 项目。Docker 测试仅操作随机标签下的临时容器，默认使用本机 Alpine，以下示例复用本机 Python Alpine。

~~~sh
pnpm jdbc
pnpm build
pnpm test
pnpm test:ui
OPSHUB_TEST_DIRECTORY=1 python3 tests/backup-fixture.py
RUST_TEST_THREADS=1 uv run --offline tests/ssh-fixture.py
OPSHUB_TEST_PYTHON_ALPINE=1 OPSHUB_DOCKER_TEST=isolated cargo test --locked --manifest-path src-tauri/Cargo.toml docker_fixture_release -- --ignored --test-threads=1
~~~

## v0.9.0 · 数据库、SSH 与 Docker 日常操作

[使用入口和限制](guide.md#日常运维增强)。

| 范围 | 验证方法及边界 |
| --- | --- |
| ① 历史与收藏 | Chromium 模拟 IPC 验证按日期、连接、关键词过滤，收藏原语句，选择加密保存后重启不重放。 |
| ② 阻塞链 | 隔离 MySQL、PostgreSQL 使用持锁和等待两个连接。核对过期事务、过期语句拒绝执行，再验证取消语句、断开阻塞会话。 |
| ③ Redis 和 ④ MongoDB | 回环 Redis 7、MongoDB 7 验证诊断、聚合、计划、索引变更和拒绝过期定义。 |
| ⑤ 备份记录 | 临时工作区、模拟 JDBC、文件校验与保留规则。没有清理现有备份。 |
| ⑥ 目录同步与 ⑦ 跨主机日志 | 回环 SSH 验证上传、过期源文件与目标冲突、备份原文。双主机合并、筛选、脱敏用界面替身验证。 |
| ⑧ 端口访问与 ⑨ 卷备份 | 模拟引擎验证区分 TCP 和 UDP 及预填连接。临时本地卷用已缓存的 Alpine 镜像内 BusyBox 验证复制和恢复，未验证远程引擎或正式辅助镜像。 |
| ⑩ 巡检 | 模拟目标验证手动启用、按范围检查、停止并清空状态。没有在真实项目连续巡检。 |

安装依赖并完成 README 的 JDBC 和前端构建后，按需分别运行下列测试。容器测试仅在专用本机测试引擎、已有相应镜像时执行。卷往返测试仅清理自身创建的临时卷。

```sh
pnpm test:ui --workers=1
OPSHUB_TEST_LOCKS=1 python3 tests/backup-fixture.py
bash tests/member-fixture.sh
RUST_TEST_THREADS=1 uv run tests/ssh-fixture.py
cargo test --locked --manifest-path src-tauri/Cargo.toml isolated_schedule_cycle -- --ignored
cargo test --locked --manifest-path src-tauri/Cargo.toml isolated_volume_roundtrip -- --ignored
```

本机工作区新增数据库备份记录表，路径和校验值随项目加密保存。回退前先停止巡检和备份任务、退出应用，另存当前工作区，再恢复升级前的应用和工作区。回退应用不会撤销已提交的远程操作、自动恢复清理的文件或删除新建的卷。

## v0.9.0 · 项目日常运维

操作入口见[项目概览与日常运维](guide.md#项目概览与日常运维)。

| 功能 | 隔离验证 |
| --- | --- |
| ④ 连接健康 | 模拟 JDBC 子进程、回环 SSH 和固定响应的 Docker 通道。按环境筛选，核对目标归属，检查原终端仍可用。 |
| ⑤ 资源分组与排序 | 数据库拖入分组、折叠和重开保持，SSH 与 Docker 右键分组和搜索。 |
| ⑥ SSH 批量命令 | 模拟双主机执行前确认，其他环境不出现，选择失败主机不自动重试。 |
| ⑦ Compose 可视化部署 | 离线核对配置快照往返，模拟选择服务及确认流程，检查摘要不含变量值。未在真实引擎执行部署。 |
| ⑧ 定时备份 | 临时 SQLite 和模拟 JDBC 验证加密保存计划、锁定与忙时跳过、到期补一次、目标变动拒绝执行。恢复流程使用模拟数据。 |
| ⑨ 主机大盘 | 模拟两台已连接主机采样、关闭停止及原监控页回归。 |
| ⑩ 操作审计 | 临时 SQLite 验证重开、分页、筛选和资源移动后的项目隔离。 |

## v0.8.0 · 项目运维工作台

[OpsHub v0.8.0 正式版](https://github.com/jinlei1987/OpsHub/releases/tag/v0.8.0) 提供 macOS ARM64 和 Windows x64 安装包。[升级说明](0.8.0.md) 包含项目密码、数据库、SSH 和 Docker 的主要变化。

### 本次正式版

| 顺序 | 模块 | 已提供的功能 | 验收要点 |
| --- | --- | --- | --- |
| 1 | 项目与环境 | 按项目、环境、资源浏览。内置「演示项目」保留示例库和原有未归属资源。新增数据库连接、SSH 主机和 Docker 服务时默认选中当前项目，可直接使用「演示项目」、切换或新建项目 | 重启后归属不变，原连接、凭据和回收记录仍可用 |
| 2 | SSH 终端 | 密码和私钥登录、独立标签和同项目跨主机四分屏、SFTP、Linux 监控、快捷命令，见[本机验证说明](guide.md#ssh-工作区) | 首次连接能核对主机指纹，切换标签后会话仍可继续，关闭后释放会话 |
| 3 | Docker 管理 | 连接本机或通过 SSH 访问远端 Docker，按 Compose 项目分组，查看端口、挂载、网络、日志和资源用量 | 启动、停止或重启前显示实际目标，取消后容器状态不变。Compose 更新需核对目标与回退条件 |
| 4 | 大模型 API | 在 AI 中心配置 OpenAI 兼容服务或 Ollama，测试接口、选择模型并对话 | 切换模型服务时密钥和对话相互独立，接口失败时有明确提示 |

### 验证范围

- macOS ARM64 已检查 DMG 挂载、应用签名、独立工作区启动和随包 JDBC 资源。Windows x64 已在 GitHub Actions 中检查安装、随包驱动、窗口响应和工作区初始化。
- 界面回归使用模拟外部连接。另用本机临时 SSH 服务验证认证、终端、SFTP 和命令通道，使用隔离的 PostgreSQL 和 MySQL 验证多库、事务和分页。项目密码覆盖首次设置、错误密码、重启锁定、跨项目隔离与旧凭据导入回退。
- 本次发布未连接业务环境。真实多主机协作、不同厂商堡垒机会话映射、各平台真实 Docker 引擎及模型服务仍需分别联调。

### 一次排查怎么走

1. 打开项目，选中要排查的环境，找到服务所属的 Compose 分组。
2. 查看容器的资源用量和最近日志，必要时打开同一环境的 SSH 终端核对主机状态。
3. 切到数据库标签验证数据，再回到日志页。原查询草稿和终端会话都应保留。
4. 需要模型帮忙时，自行挑选并脱敏一段内容，确认目标模型后手动发送。模型不会自动获取终端、日志或查询结果，也不能执行命令。

### 操作边界

- 保留现有数据库功能。项目和资源归属只写入本机应用数据，不修改外部数据库结构。凭据使用本机项目密码加密，项目配置不保存明文密钥。
- 环境标签方便分类，实际权限由目标服务控制。SSH 命令直接以登录账号执行，无法保证逐条拦截或撤销。容器重启可能中断业务。
- 延续桌面端直接连接的方式，无需另行部署 OpsHub 服务端。使用对应功能时需具备可访问的主机、容器引擎或模型服务。
- 所有写入和服务操作先在隔离环境验证。模拟测试、真实连接测试和安装验证会分别记录。发布前检查源码、文档、构建路径与安装包中的本地信息。

## 数据库客户端计划

以下是既有数据库模块的验收目标，实际可用范围见[使用指南](guide.md)。

### 验收范围

|阶段|用户操作与验收|
|---|---|
|M1 工作区|安装、启动、窗口拖动、明暗主题、对象搜索、标签页、面板缩放、快捷键、全局异常反馈。重启后可找回保存的配置。|
|M2 连接|MySQL、PostgreSQL、DM8、KingbaseES、GBase 8a/8s/8c、Redis、MongoDB 分别验证认证成功及失败、超时、断开重连、版本、元数据和查询。支持 SSH、证书、连接复制、导入导出、分组和池化。|
|M3 查询|方言、选区和多语句执行、多结果集、元数据补全、格式化、停止、历史、收藏、参数、执行计划、事务和可视化构建。回滚须使用原会话。|
|M4 编辑|表格和表单、复制粘贴、筛选排序、JSON/BLOB、NULL、差异、表设计器、DDL 预览、视图、约束、触发器、函数和过程。无唯一标识禁止直接更新。|
|M5 专项|Redis 单机、哨兵、集群、SCAN、类型编辑、TTL、命令、监控。MongoDB 副本集、分片、BSON、文档编辑、聚合管道和索引。|
|M6 迁移|CSV、Excel、JSON、SQL、XML、TXT、Markdown，字段映射、跨库传输、结构和数据差异、增量同步、备份与恢复。用恢复演练验收。|
|M7 工具|ER 正逆向建模、字典、模拟数据、用户角色、锁与会话、性能、定时任务、任务日志、仪表盘。按数据库说明不适用能力。|
|M8 发布|数据脱敏、并发取消、退化测试、大结果集、驱动许可、升级回滚、签名公证、DMG 和兼容矩阵。|

### 边界与取舍

先完成贯穿界面、IPC、适配器和真库的可执行切片。任何仅有入口、驱动类或模拟数据的数据库均不计作真库验收。测试导入和写操作仅使用明确授权的隔离数据，确认差异后再执行。桌面应用不开放 HTTP 服务。数据库操作按驱动能力与账号权限约束，客户端过滤不能取代服务端权限。

### 模块

- src/components 放编辑器、结果表等公共组件，src/modules 放业务窗口。src/stores 是会话状态的唯一入口。
- src-tauri/src 管理 IPC、凭证、元数据与客户端生命周期。src-tauri/resources 是本机构建产物。
- jdbc-service 实现关系型适配。每个请求仅加载一个厂商驱动，标准输入输出传输结构化消息，避免口令出现在进程参数。初版请求隔离，不跨执行保留事务。
- 本机应用元数据使用独立 SQLite。Docker Compose 仅用于联调。不要将驱动包或开发机密钥纳入 Git。
