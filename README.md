# fish-native

一个**不依赖 MSYS / Cygwin / WSL** 的原生 Windows fish 风格 shell，使用 Rust 编写，单个 `fish-native.exe` 即可运行。

- 仓库分支：`native-win`（独立仓库 `fish-native/`，原来的 `fish-shell/` 和 MSYS fish 4.9 不受影响）
- 版本：0.1.0
- 平台：Windows x64（MSVC 工具链，静态 CRT，单文件约 1 MB）
- 依赖：仅 Windows 系统 DLL（KERNEL32、USER32、advapi32、ntdll、api-ms-win-core-synch-l1-2-0、bcryptprimitives）；**不需要 msys-2.0.dll，也没有 Cygwin 运行时**

## 下载

- GitHub 仓库：<https://github.com/sarjet/fish-native>
- [fish-native.exe](https://github.com/sarjet/fish-native/raw/native-win/fish-native.exe) — Windows x64 可直接运行
- [fish-native-windows-x86_64.zip](https://github.com/sarjet/fish-native/raw/native-win/fish-native-windows-x86_64.zip) — 含 exe、setting.yaml、README、LICENSE
- [Releases](https://github.com/sarjet/fish-native/releases) — exe 和 ZIP 也作为 Release 附件提供

## 快速开始

在 `cmd.exe`、PowerShell、Windows Terminal 或 Alacritty 里运行：

    .\fish-native.exe

输入停顿自动补全由 exe 旁的 `setting.yaml` 控制（默认 2 秒，不建文件也有默认 2 秒）：

    local:
      autocomplete: 2 #sec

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

### 3. 输入停顿自动补全 + Tab 补全

#### 自动弹出（setting.yaml）

exe 所在目录的 `setting.yaml`（如果 exe 旁没有这个文件，再找当前目录）：

    local:
      autocomplete: 2 #sec

- 停止按键 N 秒后，提示符下面自动弹出候选列表（pager）；默认 **2 秒**
- 没有 `setting.yaml`、没有 `autocomplete` 键或值无效：仍按 2 秒
- `autocomplete: 0`：关闭自动弹出；也可以写小数，如 `0.6`
- **弹出不影响当前输入的显示**：已经输入的文字、光标位置都不变，不会预填第 1 个候选，也不会把命令行换成灰色预览
- 弹出后：方向键只移动候选高亮；`Tab` 才把选中的候选填入命令行；继续输入、`Backspace`、`Delete` 直接编辑当前行并实时刷新候选；`Enter` 在 Tab 前按**原文**执行
- 编辑后没有候选：pager 自动关闭，回到普通输入；**把字符全部删光（空行）时也直接关闭，空行不再弹出补全**
- **正在匹配历史记录时不自动弹出**：如果当前输入有灰色历史 autosuggestion，或输入行与某条历史命令完全相同（包括 `↑`/`↓` 调出的历史），不使用 N 秒自动弹出补全；仍可以用 `→` / `Ctrl+F` 接受历史建议，或手动按 Tab
- Tab 接受候选或 Esc 关闭后，也需要有新的按键才会重新开始计时（不会立刻又弹出）

#### 补全 pager（多列、白底选中、输入行不变）

候选在提示符下面按 **多列网格**显示：**每行显示多个候选**（fish 的 pager 风格）。选中的候选是**白底黑字**，其余候选为**灰色**（ANSI 90）。

- `Tab`（普通输入状态）：手动打开 pager（多个候选时）；命令行保持不变，直到再按 Tab 接受
- `→` / `←`：下一个 / 上一个候选；`↑` / `↓`：按行上下移动；`PageUp` / `PageDown`：翻页
- **`Tab`（pager 打开时）：完成补全**——把当前高亮的候选填入命令行并关闭 pager，回到普通编辑（之后按 `Enter` 执行）。Tab 不再切换下一个候选
- `Shift+Tab`：上一个候选
- 继续输入字母/数字/空格等可打印字符：插入在**实际光标位置**，并按新内容刷新候选（不会接在候选后面）
- `Backspace`：删除光标前的字符；`Delete`：删除光标处的字符；删到没有候选时 pager 自动关闭
- `Enter`：执行当前输入行**原文**，不会接受高亮候选（必须先 Tab 接受）
- `Esc`：关闭 pager，保留当前输入行和光标
- `Ctrl+C`：取消当前行并回到新提示符（状态 130）
- 候选超过一屏时自动分页；底部显示 `候选 1/36` 以及按键提示
- 文件/命令/分支候选会自动带尾随空格；目录候选带 `\`，便于继续进入子目录
- 单个候选时：手动 Tab 走普通唯一补全；自动弹出仍可显示 1 个候选，按 Tab 接受
- 候选沿用各补全类型的排序：路径/分支按名称、命令名按字母序等

#### 候选筛选：按字符顺序匹配（模糊匹配）

候选按**输入字符的出现顺序**匹配（不要求连续，大小写不敏感），不仅仅是前缀：

- `git checkout orm` 可以匹配 `origin/main`（o → r → m）
- `git c` 的前缀匹配（checkout、cherry-pick、clean、clone、commit、config）排在最前，之后才是 archive、describe、fetch、switch 等包含 c 的顺序匹配
- 同样适用于 git 子命令/选项/标签、命令名、路径文件名、环境变量名等所有补全

例：

    git c                    # 停 2 秒 -> 自动弹出多个候选（checkout 等前缀匹配在最前）；命令行仍然是 git c
    <→>                      # 方向键选中 cherry-pick（或具体候选）；命令行仍然是 git c
    <Tab>                    # 完成补全：行变成 git cherry-pick（正常颜色），pager 关闭
    <Enter>                  # 执行

    git c<Tab>               # 不等待，直接手动打开 pager；行还是 git c
    h                        # 实际输入行变为 git ch，候选按新输入刷新
    <Backspace>              # 删除 h -> 回到 git c，候选刷新
    <Backspace>...           # 一直删到空行 -> pager 自动关闭，之后也不会再弹补全
    <Delete>                 # 光标处有字符时删除那个字符
    <Esc>                    # 关闭 pager，保持当前输入

    git c --help             # 把光标移到 c 后面再按 Tab
    <Tab>h                   # 行变为 git ch --help，保留 --help 后缀，候选刷新
    cat al<Tab>i             # 路径筛选：行变为 cat ali，只匹配 alpine.txt
    <Tab>                    # 接受 alpine.txt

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
- 补全候选 pager：**未选中项灰色**（ANSI 90）、选中项白底黑字；历史 autosuggestion 也是灰色。输入框里的原文始终保持正常语法高亮，直到 Tab 接受后才填入候选文字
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
`cargo test` 会运行 35 个单元测试 + 8 个 CLI 集成测试。

项目结构：

    src/main.rs        命令行参数、交互循环
    src/shell.rs       执行器、内置命令、管道/重定向、外部进程
    src/parser.rs      引号/操作符词法分析与延迟变量展开
    src/completion.rs  Tab 补全、语法高亮、历史提示
    src/config.rs      setting.yaml 的 local.autocomplete 读取（默认 2s）
    src/git.rs         直接读取 .git 分支/操作状态、分支/标签列表
    src/prompt.rs      Windows 风格彩色提示符
    src/picker.rs      fish 风格多列补全 pager（白底选中、输入行不变、方向键/Tab、Backspace/Delete）
    src/pathutil.rs    Windows 路径、cd 解析、补全辅助
    src/term.rs        Win32 控制台 VT/UTF-8/Ctrl 处理
    tests/cli.rs       端到端 CLI 测试

## 验证记录（本机）

- 无 MSYS 依赖：`dumpbin /dependents` 仅显示系统 DLL
- 交互式 ConPTY 测试：提示符着色、分支显示、`git status` 彩色输出、`git log` pager、Tab 子命令/分支/路径补全、`git checkout` 后提示符分支切换、历史 ↑、Ctrl+C、管道、同行动态变量
- 空闲自动弹出：实测 `autocomplete: 0.6` 约 0.63s 后弹出；无 setting.yaml 默认约 2.03s；`autocomplete: 0` 不弹出；exe 旁的 setting.yaml 优先于当前目录
- 字符顺序筛选：`git checkout orm` 自动弹出 1 个 `origin/main`；`git c` 前缀匹配 checkout 等在前，顺序匹配项随后（实测 17 个候选）；`git ch`、`orm`、大小写、反向不匹配均有单元测试
- 删空关闭：连按 Backspace 删光 `git c` 后 pager 关闭、提示符为空，空闲 0.8s 后也不弹出
- 历史匹配不自动弹出：`git checkout feature/alpha` 执行后，`↑` 调出历史 0.8s 无 pager；输入 `git ch` 有灰色历史建议时 0.8s 无 pager；`→` 接受建议后仍是历史行也不弹；改成非历史输入后恢复正常自动弹出
- 顺序匹配与历史抑制颜色/手动 Tab 等上一轮行为仍通过 PTY 验证
- 多列 pager 与“输入不受影响”：自动弹出后命令行仍为 `git c`、光标在输入行末尾；方向键只移动白底选中项；继续输入 `h` 变为 `git ch` 并刷新候选；`Backspace`/`Delete` 删除实际字符；`Enter`（Tab 前）执行原文 `echo al` 输出 `al`；`Esc` 关闭后保持输入且空闲不会立刻再弹
- pager 接受与手动 Tab：自动弹出 → `→` 选 zgeo01 → `Tab` 后行变为 `zgeo01` 并关闭，随后 `Enter` 执行得到 `RAN-ZGEO01`；手动 Tab 立即打开同样不改变输入行；单候选 Tab 直接补全；自动弹出 1 个候选时也能 Tab 接受；编辑到 0 个候选时自动关闭 pager
- 多列/颜色：20 个候选分两行（第一行 14 个），选中项白底，未选中候选和历史 autosuggestion 为 `\x1b[90m` 灰色；提示符分支为绿色
- 右键/右方向键补全：验证灰色历史建议按 → 和 Ctrl+F 接受并执行；无建议时右方向键仍用于移动光标
- 补全提示颜色：验证未选中的候选和历史 autosuggestion 为 ANSI 灰色（`\x1b[90m`），选中项白底黑字；用户原输入保持正常高亮且不被候选预览替换
- 右键/右方向键补全：验证灰色历史建议按 → 和 Ctrl+F 接受并执行；无建议时右方向键仍用于移动光标；分支提示符为绿色（不再用洋红/红色）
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
- Tab/自动补全 pager 用方向键（以及 Shift+Tab）选候选，Tab 完成补全；输入、Backspace、Delete 始终编辑当前行（Tab 前不改输入）；支持 PageUp/PageDown、Enter/Esc；单候选时手动 Tab 仍走普通补全
- 没有命令别名/自定义函数（内置命令固定为上面表格）