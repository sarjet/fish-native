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
- **多个候选**：进入交互式 **fish 风格多列补全 pager**（命令名、路径、git 分支、git 子命令、选项、环境变量等所有补全都一样），在提示符下面用多列网格列出候选。

#### Fish 风格多列 pager（方向键选、Tab 完成、白底选中）

候选在提示符下面按 **多列网格**显示：**每行显示多个候选**（fish 的 pager 风格），不是一行一个。选中的候选项为**白底黑字**，其余候选文字为**灰色**；命令行里正在预览的补全部分也为**灰色**，和你已经输入的白色文字区分开，只有按 Tab 接受后才变回正常颜色。

- 第 1 次 `Tab`：打开补全选择（pager），并暂时把第 1 个候选作为灰色预览显示在命令行；此时**还没有完成补全**
- 方向键 `→` / `←`：下一个 / 上一个候选；`↑` / `↓`：按行上下移动；`PageUp` / `PageDown`：翻页
- **`Tab`：完成补全**——把当前选中的候选正式填入命令行并关闭 pager，回到普通编辑（之后按 `Enter` 执行）。**Tab 不再选择下一个候选**
- `Shift+Tab`：回到上一个候选（仍保留）
- **继续输入字母（实时筛选）**：pager 打开后继续输入字母/数字/`-`/`\` 等可打印字符，会回到 **Tab 时记住的位置**，把它接在原本正在补全的前缀后面，重新计算并刷新候选网格（**不会**接在已预览的候选后面）。
  - 例如 `git c<Tab>` 后输入 `h`：查询变为 `git ch`，候选从 6 个刷新为 2 个（checkout、cherry-pick）
  - 再输入 `e` 仍是 2 个，再输入 `r` 只剩 cherry-pick
  - 筛选后仍可用方向键在当前候选里选择
- `Backspace`：删除刚输入的筛选字符并刷新列表；删到没有匹配时显示 `无匹配`，继续输入字母或 Backspace 即可恢复
- **空格**：接受当前选中的补全并离开 pager，回到普通编辑（方便继续输入参数）
- `Enter`：直接执行当前选中的候选
- `Esc`：关闭 pager 回到普通编辑，**保留已经输入的字母**；光标停在 Tab 时记住的位置（继续输入会插在那里）。未输入筛选字母时就是原来的输入
- `Ctrl+C`：取消菜单并回到新提示符（状态 130）
- 候选超过一屏时自动分页；底部显示 `候选 1/36` 以及按键提示
- 文件/命令/分支候选会自动带尾随空格；目录候选带 `\`，便于继续进入子目录
- 候选沿用各补全类型的排序：路径/分支按名称、命令名按字母序等

例：

    git c<Tab>                # 打开 pager：6 个候选排在一行；命令行灰色预览 checkout
    <→>                       # 方向键选择 cherry-pick（命令行灰色预览跟着变）
    <Tab>                     # 完成补全：行变成正常的 git cherry-pick，pager 关闭
    <Enter>                   # 执行

    git c<Tab>                # 打开 pager
    h                         # 在记住的位置继续输入 -> git ch，刷新为 2 个候选
    e                         # 仍 2 个
    r                         # 只剩 cherry-pick（灰色预览）
    <Tab>                     # 接受补全，回到普通编辑
    <Esc>                     # 也可以取消预览回到原始输入

    git c --help              # 把光标移到 c 后面再按 Tab
    <Tab>h                    # 按 git ch 刷新列表，保留 --help 后缀；Esc 后光标仍在原位置
    cat al<Tab>i              # 路径筛选：只预览 alpine.txt；Tab 接受后可继续输入参数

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

- 提示符：用户/分支（亮绿，分支不再用红色显示）、主机（亮青）、路径（亮蓝）、操作状态（黄）、错误状态（红）
- 命令行语法高亮：命令/内置命令、选项、引号字符串、`|` `&&` `||` `>` 等操作符
- 补全预览 / 历史建议：**灰色**（ANSI 90）；候选 pager 的非选中项也是灰色，选中项白底黑字。灰色只是提示，按 Tab（或空格）接受后才成为正常颜色的输入文字
- Git 输出颜色：通过启用控制台 VT 处理保留 Git 的 ANSI 颜色
- `ls` 目录颜色：目录蓝色、可执行文件绿色、符号链接青色
- 默认在交互终端开启颜色；用 `--no-color` 关闭
- 不依赖继承的 `NO_COLOR`（从某些 IDE/工具启动时 `NO_COLOR=1` 很常见，会导致误关颜色）；需要关闭颜色请显式传 `--no-color`

### 5. 历史、编辑与快捷键

- 历史记录保存在 `%LOCALAPPDATA%\fish-native\history`
- `↑` / `↓` 浏览历史；命令历史提示（右侧灰色建议）
- **右键/右方向键补全**：光标在行末且有灰色历史建议时，按 `→` 或 `Ctrl+F` 接受整条建议（fish 的 autosuggestion 行为）；没有建议时 `→` 照常向右移动光标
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
`cargo test` 会运行 30 个单元测试 + 8 个 CLI 集成测试。

项目结构：

    src/main.rs        命令行参数、交互循环
    src/shell.rs       执行器、内置命令、管道/重定向、外部进程
    src/parser.rs      引号/操作符词法分析与延迟变量展开
    src/completion.rs  Tab 补全、语法高亮、历史提示
    src/git.rs         直接读取 .git 分支/操作状态、分支/标签列表
    src/prompt.rs      Windows 风格彩色提示符
    src/picker.rs      fish 风格多列补全 pager（白底选中，方向键/Tab，字母筛选）
    src/pathutil.rs    Windows 路径、cd 解析、补全辅助
    src/term.rs        Win32 控制台 VT/UTF-8/Ctrl 处理
    tests/cli.rs       端到端 CLI 测试

## 验证记录（本机）

- 无 MSYS 依赖：`dumpbin /dependents` 仅显示系统 DLL
- 交互式 ConPTY 测试：提示符着色、分支显示、`git status` 彩色输出、`git log` pager、Tab 子命令/分支/路径补全、`git checkout` 后提示符分支切换、历史 ↑、Ctrl+C、管道、同行动态变量
- Fish 风格多列 pager：通过终端屏幕模拟验证每行显示多个候选（20 个命令分两行，每行 14 个）、白底选中、灰色候选/灰色预览、←/→/↑/↓ 按行列选择、PageUp/PageDown、Shift+Tab 上一个、**Tab 完成并关闭 pager（不再选下一个）**、Enter 执行、Esc 回退、Ctrl+C 取消
- 补全提示颜色：验证未选中的候选和命令行里的候选预览为 ANSI 灰色（`\x1b[90m`），历史 autosuggestion 也为灰色；用户原输入保持正常高亮
- 右键/右方向键补全：验证灰色历史建议按 → 和 Ctrl+F 接受并执行；无建议时右方向键仍用于移动光标；分支提示符为绿色（不再用洋红/红色）
- 边输入边筛选：验证 Tab 后继续输入字母会从记住的位置重新生成并刷新列表（不会追加到已补全候选）、方向键/Shift+Tab 在筛选结果中选候选、Backspace 删除到 0 匹配再恢复、空格接受后继续输入参数并执行、Esc 保留已输入字母并恢复原光标位置（含 `git c --help` 这种行中间补全）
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
- Tab 补全 pager 用方向键（以及 Shift+Tab）选候选，Tab 完成补全；支持 PageUp/PageDown、字母筛选、Backspace、空格、Enter/Esc；单候选时仍走普通补全
- 没有命令别名/自定义函数（内置命令固定为上面表格）