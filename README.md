# fish-native

一个**不依赖 MSYS / Cygwin / WSL** 的原生 Windows fish 风格 shell，使用 Rust 编写，单个 `fish-native.exe` 即可运行。

- 仓库分支：`native-win`（独立仓库 `fish-native/`，原来的 `fish-shell/` 和 MSYS fish 4.9 不受影响）
- 版本：0.1.0
- 平台：Windows x64（MSVC 工具链，静态 CRT，单文件约 1 MB）
- 依赖：仅 Windows 系统 DLL（KERNEL32、USER32、advapi32、ntdll、api-ms-win-core-synch-l1-2-0、bcryptprimitives）；**不需要 msys-2.0.dll，也没有 Cygwin 运行时**

## 快速开始

在 `cmd.exe`、PowerShell、Windows Terminal 或 Alacritty 里运行：

    .\fish-native.exe

首次进入会看到：

    sarjet@F2 C:\Users\Administrator\Desktop\proj\fish\fish-native (native-win)>

- 完整路径使用 **Windows 风格**：`C:\Users\...`、`D:\...`
- 提示符中的 `(native-win)` 是 Git 当前分支（直接读 .git，不启动 git 进程）
- 用户名/主机/路径/分支/错误状态分别着色
- 输入的命令有语法颜色（命令、参数、选项、字符串、管道/重定向操作符）
- `git status` / `git diff` 等 Git 自身输出在启用 VT 的控制台中保留颜色

常用启动方式：

    fish-native.exe
    fish-native.exe -c "git status"
    fish-native.exe --version
    fish-native.exe --help
    fish-native.exe --no-color

在 Alacritty 中直接打开：

    alacritty.exe -e "C:\Users\Administrator\Desktop\proj\fish\fish-native.exe"

或把 Alacritty 配置的 `program` 指向 `fish-native.exe`（参见 [examples/alacritty-native.toml](examples/alacritty-native.toml)）。

## 已实现的功能

### 1. Windows 路径（win 风格）

- 提示符显示完整 Windows 路径，例如 `C:\Users\Administrator\Desktop\proj\fish\fish-native`
- `pwd` 输出 Windows 路径
- `cd` 支持：
  - `cd C:\Users\Administrator\Desktop`
  - `cd C:/Users/Administrator/Desktop`
  - `cd C:\Program Files`（即使没加引号，cd 也会把参数拼回完整路径）
  - `cd "C:\Program Files (x86)"`
  - `cd D:`、`cd D:\`、`cd D:/` 切换到 D 盘根
  - 单独输入 `d:`、`D:`、`d:\`、`D:/` 也可切换盘根（不需要 cd）
  - `cd ..`、`cd ~`、`cd ~\Documents`、`cd -`（上一个目录）
  - 相对路径（`cd fish-native\src`）
- 反斜杠按字面量处理，不需要写成 `\\`；空格用单引号或双引号括起来即可

### 2. Git 操作（保留常用工作流）

所有正常的 `git` 命令都是普通的 Windows 子进程，继承当前控制台和标准输入输出，所以：

- `git status`、`git add .`、`git commit -m "message"`、`git log`、`git diff`、`git branch`、`git checkout`、`git switch`、`git pull`、`git push` 等照常工作
- `git log` 的分页器（less）可以正常进入和退出
- `git commit` 时配置的编辑器会照常启动
- Git 的颜色输出保留（启用 VT 的 Windows Terminal、Alacritty、新版 cmd 等）
- 当前目录、`PATH`、Git 配置都使用 Windows 用户的正常环境

**提示符分支显示**（直接读取 `.git`，不运行 git）：

- 显示 `(main)`、`(feature/alpha)` 等当前分支
- 支持 submodule 风格的 `.git` 文件、git worktree、bare repo
- detached HEAD 显示 7 位短 hash
- 进行中的 Git 操作显示为：`(main|REBASE)`、`(main|REBASE-i)`、`(main|MERGING)`、`(main|CHERRY-PICKING)`、`(main|REVERTING)`、`(main|BISECTING)`
- 提示符不执行 `git status`，所以不需要等待 git 进程；执行 `git checkout` / `git switch` 后会立即更新分支名

### 3. Tab 补全（Windows 下用 Tab）

按 `Tab` 补全：

- **只有一个候选**：自动补全并追加空格（目录追加 `\`，文件/命令/分支等追加空格）。
- **多个候选**：进入交互式 **Tab 补全菜单**（命令名、路径、git 分支、git 子命令、选项、环境变量等所有补全都一样），不再一次滚动列出全部候选。

#### Tab 补全菜单（白底）

- 第 1 次 `Tab`：自动补全第 1 个候选，**白底黑字**条目为当前选中
- 之后每按一次 `Tab`：**补全下一个候选并填充到命令行**，同时白底高亮移到下一个（到末尾后循环回第 1 个）
- `Shift+Tab`：回到上一个候选，同时更新输入与白底
- `Enter`：确认当前补全并执行该行
- `Esc`：关闭菜单，回到普通输入行并保留打开菜单前的原输入，可继续编辑
- `Ctrl+C`：取消菜单并回到新提示符（状态 130）
- 列表超过终端高度时自动滚动；底部显示范围，例如 `候选 10-36 of 36`
- 上下左右方向键目前不用于选择（按用户要求暂不做）；只使用 Tab / Shift+Tab / Enter / Esc
- 文件/命令/分支候选会自动带尾随空格；目录候选带 `\`，便于继续进入子目录
- 候选沿用各补全类型的排序：路径/分支按名称、命令名按字母序等

例：

    git c<Tab>                # 白底 checkout；Tab -> cherry-pick（并填充）；Tab -> clean ...
    git checkout fea<Tab>     # 多分支时逐项选，选中后命令行自动补全
    gi<Tab>                   # 命令名补全菜单
    cat src\ma<Tab>           # 文件补全菜单；文件自动带空格
    cd <Tab>                  # 目录补全菜单；Tab 下一个；Enter 进入
    cd <Tab><Esc>             # 回到普通输入行，输入仍为 cd

#### 支持的补全类型

- **命令补全**：内置命令 + `PATH` 下所有可执行文件（自动识别 `PATHEXT`，如 `.exe/.cmd/.bat`）
- **路径/文件补全**：普通文件、目录（Windows 反斜杠）；含空格路径自动加双引号
  - `cd` 后只补全目录
  - 以 `.\`、`.\foo` 等形式也会按可执行文件补全
- **Git 补全**（不需要调用 git 进程）：
  - 子命令：`git chec<Tab>` → `git checkout `（唯一候选直接补全）；`git c<Tab>` 多候选时进入白底菜单
  - 分支：`git checkout fea<Tab>`、`git switch fea<Tab>`、`git merge fea<Tab>`、`git rebase ...` 等
  - 也补全远程分支（如 `origin/main`）和标签（无分支匹配时回退到 tags）
  - git 子命令选项：`git commit --am<Tab>`、`git status --sh<Tab>` 等常用选项
  - `git add READ<Tab>` → `git add README.md `
  - `git -C <TAB>` 补全目录
- **环境变量**补全：`set` / `export` / `unset` 的参数，或 `$PA<Tab>`
- **重定向目标**路径补全：`echo hi > ou<Tab>`

### 4. 颜色

- 提示符：用户（亮绿）、主机（亮青）、路径（亮蓝）、分支（亮紫）、操作状态（黄）、错误状态（红）
- 命令行语法高亮：命令/内置命令、选项、引号字符串、`|` `&&` `||` `>` 等操作符
- Git 输出颜色：通过启用控制台 VT 处理保留 Git 的 ANSI 颜色
- `ls` 目录颜色：目录蓝色、可执行文件绿色、符号链接青色
- 默认在交互终端开启颜色；用 `--no-color` 关闭
- 不依赖继承的 `NO_COLOR`（从某些 IDE/工具启动时 `NO_COLOR=1` 很常见，会导致误关颜色）；需要关闭颜色请显式传 `--no-color`

### 5. 历史、编辑与快捷键

- 历史记录保存在 `%LOCALAPPDATA%\fish-native\history`
- `↑` / `↓` 浏览历史；命令历史提示（右侧灰色建议）
- `←` / `→`、`Home` / `End`、`Delete`、`Backspace`
- `Ctrl+C`：取消当前输入行，或中断正在运行的子命令（shell 本身不会退出）
- `Ctrl+D`：空行时退出
- `Ctrl+L`：清屏
- `Ctrl+R`：反向搜索历史（rustyline 自带）
- `Ctrl+A` / `Ctrl+E` / `Ctrl+U` / `Ctrl+K` / `Ctrl+W` 等 Emacs 风格编辑键
- `Tab` 补全（见上）

### 6. Shell 语法与内置命令

支持的语法（轻量级 POSIX 风格）：

- 管道：`git log --oneline | findstr foo`
- 重定向：`>`、`>>`、`<`、`2>`、`2>>`、`2>&1`、`1>&2`
- 连接：`&&`、`||`、`;`、换行
- 引号：单引号（完全字面量）、双引号（允许变量展开）；反斜杠始终是字面量（Windows 路径友好）
- 注释：`#`（位于词首时到行尾）
- 变量展开：`$NAME`、`${NAME}`、`$env:NAME`、`%NAME%`（在命令真正执行前展开，所以同一行的 `set` 也对后续命令生效）
- `~` 主目录展开

内置命令：

| 命令 | 说明 |
|---|---|
| `cd [路径]` | 切换目录（支持 Windows 路径、盘符、~、-、含空格路径） |
| `pwd` | 打印当前目录（Windows 风格） |
| `echo [-n] [-s] [-e] ...` | 输出 |
| `set [-gx] [-e] [-q] [-a] [NAME VALUE...]` | 设置/删除/查询环境变量；无参数显示全部变量 |
| `export NAME=VALUE...` / `unset NAME...` | 环境变量 |
| `exit [code]` | 退出并返回状态码 |
| `clear` / `cls` | 清屏 |
| `help` | 帮助 |
| `ls` / `dir` / `ll` | 原生目录列表；支持 `-a`（隐藏文件）、`-l`（长格式）、`-h`（人类可读大小）、`-1`（单列）；`ll` 默认长格式 |
| `cat [文件...]` | 拼接文件到 stdout；没有文件时读取 stdin |
| `type` / `which` | 查询内置命令或可执行文件路径 |
| `mkdir [-p] DIR...` | 创建目录 |
| `true` / `false` | 返回成功/失败状态 |

外部命令直接按 Windows 方式启动；`cmd`/`.bat` 等由 Windows/Rust 处理。当前目录与 `PATH` 查找遵循 Windows 习惯。

## 构建

环境要求：Windows 10/11 x64、Rust stable（支持 edition 2024，使用 MSVC 工具链；本机验证 rustc 1.96.0）、Visual Studio Build Tools（链接器）。无其他系统依赖。

    cd fish-native
    cargo build --release

输出：`target\release\fish-native.exe`（静态 CRT，单文件即可复制运行）
`cargo test` 会运行 25 个单元测试 + 8 个 CLI 集成测试。

项目结构：

    src/main.rs        命令行参数、交互循环
    src/shell.rs       执行器、内置命令、管道/重定向、外部进程
    src/parser.rs      引号/操作符词法分析与延迟变量展开
    src/completion.rs  Tab 补全、语法高亮、历史提示
    src/git.rs         直接读取 .git 分支/操作状态、分支/标签列表
    src/prompt.rs      Windows 风格彩色提示符
    src/picker.rs      多候选 Tab 补全菜单（白底选中，Tab/Shift+Tab 切换）
    src/pathutil.rs    Windows 路径、cd 解析、补全辅助
    src/term.rs        Win32 控制台 VT/UTF-8/Ctrl 处理
    tests/cli.rs       端到端 CLI 测试

## 验证记录（本机）

- 无 MSYS 依赖：`dumpbin /dependents` 仅显示系统 DLL
- 交互式 ConPTY 测试：提示符着色、分支显示、`git status` 彩色输出、`git log` pager、Tab 子命令/分支/路径补全、`git checkout` 后提示符分支切换、历史 ↑、Ctrl+C、管道、同行动态变量
- Tab 补全菜单：通过终端屏幕模拟验证命令/路径/git 分支等所有多候选补全都进入白底菜单，Tab 自动补全下一个并填充、Shift+Tab 上一个、36 个候选自动滚动与循环、Enter 执行、Esc 回退、Ctrl+C 取消；80 列终端提示符折行时也正常
- Git 工作流：在临时仓库中通过 fish-native 完成 `git add`、`git commit`、`git log`、`git branch`，并验证 `git switch` 后的提示符
- 路径：`C:\...`、`C:/...`、带引号含空格路径、未加引号的 cd 含空格路径、`d:` / `D:` / `d:\` 盘符切换
- 外部命令按 PATH + PATHEXT 查找：`npm` 这类只有 `.cmd`/`.bat` 的命令可直接运行（CLI 测试覆盖）；命令补全列表中的 .cmd 候选可直接回车执行
- 启动：交互式到第一个提示符约 0.05–0.1 秒（ConPTY 测量，包含加载历史）

## 已知边界（轻量实现，不是 fish 4.9 完整移植）

- 不解析 fish 函数、`abbr`、`function ... end`、数组/`for` 循环、command substitution `(...)`、括号块、`set` 的 fish path 语义等完整 fish 脚本语法；需要完整 fish 4.9 脚本生态仍可用原 `fish.exe`（MSYS 版）
- 管道中非最后一条外部命令的输出会被缓冲后再交给下一条（不是完全流式）；`git log | less` 可用，`git log` 直接启动 pager 也正常
- `git` 分支提示只显示分支/操作状态，不显示未提交 `*` 标记（不调用 `git status`，保持提示符极快）
- 没有后台作业控制（`&` 当作命令分隔符，不启动后台任务）
- `ls` 是简化版；`-l` 时间显示为 UTC，无符号链接目标显示
- 不支持通配符展开（交由具体 Windows 外部命令处理）和 `~user` 形式
- Tab 补全菜单目前只用 Tab / Shift+Tab 切换，暂未启用上下左右方向键选择；单候选时仍走普通补全
- 没有命令别名/自定义函数（内置命令固定为上面表格）