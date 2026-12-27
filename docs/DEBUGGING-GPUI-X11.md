# GPUI 交互与 Linux/X11 排障手册

本文沉淀 RGmusic 在鼠标、输入框、弹窗、队列与桌面歌词专项排查中验证过的根因模型与诊断方法，供后续定位 GPUI 交互问题及在 Linux（Xvfb）环境下做无头实机回归时复用。

相关代码入口：

1. `crates/rgmusic-app/src/ui/text_input.rs`：自绘输入框（焦点、按键、选区、横向滚动与光标、`on_submit` 分发）。
2. `crates/rgmusic-app/src/actions.rs`：全局与上下文键位绑定。
3. `crates/rgmusic-app/src/main_window.rs`：弹窗遮罩、队列、滑条守护、窗口拖动区与桌面歌词开关。
4. `crates/rgmusic-app/src/desktop_lyrics.rs`：桌面歌词共享状态、轮询同步与 X11 显隐/穿透同步。
5. `crates/rgmusic-platform/src/win.rs`：XFixes 点击穿透与 XCB 窗口显隐底层封装。

---

## 一、日志与 panic 定位：先看哪里

1. 应用日志文件位置：
   - `main.rs` 的 `setup_logging()` 通过 `env_logger` 写文件日志，并用 `std::panic::set_hook` 把 `PANIC: ...` 追加到同一个文件。
   - Linux 路径：`$HOME/.local/state/rgmusic/logs/rgmusic-gpui.log`（或 `$XDG_STATE_HOME/rgmusic/logs/` 下）。
   - Windows 路径：`%LOCALAPPDATA%\RGmusic\logs`。
2. 常见误判：启动脚本重定向的 stdout/stderr 文件（如 `app.log`）大小为 0 字节是**正常现象**，不代表没运行或没 panic；查 panic 必须读 `rgmusic-gpui.log`。
3. 多轮测试共用一个日志文件时，用最后一次启动标记（如 `starting rgmusic`）切出最新区段再统计 `PANIC` 次数，避免历史 panic 干扰结论。
4. 子进程/窗口异常退出特征：
   - Python/X11 测试端报 `BadWindow`（如对旧 XID 调 `XGetWindowAttributes`），往往意味着应用主线程 panic 导致窗口被 drop 销毁，应立刻去 `rgmusic-gpui.log` 找 `PANIC:` 行。

---

## 二、GPUI 实体重入借用 panic（回调内二次 `update` 自身）

### 2.1 典型症状

1. 在输入框按 Enter 提交后窗口直接消失（Linux）或进程闪退（Windows release profile 配了 `panic = "abort"`）。
2. 日志中出现：
   `cannot update rgmusic::ui::text_input::TextInput while it is already being updated`（源自 `entity_map.rs`）。

### 2.2 根因机制

1. `cx.listener(Self::submit)` 经 `invoke_listener` 调用 `view.update(cx, ...)`，在**整个监听器回调执行期间**持有该实体的可变借用租约。
2. 若 `submit` 内部同步调用 `self.on_submit(...)`，而外部回调又去 `input.update(...)` 清空文本或修改同一个输入框，就会对同一实体二次可变借用，直接 panic。

### 2.3 标准修法（先释放租约，再调外部回调）

1. 在 `render` 中用裸闭包替代 `cx.listener(Self::submit)`，捕获 `let submit_weak = cx.entity().downgrade();`。
2. 闭包内先用 `entity.read_with(cx, ...)` 拷出 `(callback_clone, content_clone)`；`read_with` 返回即释放读租约。
3. 在**不持有任何目标实体借用**的状态下执行 `cb(text, window, cx)`。
4. 推广原则：任何自定义组件的 `on_submit` / `on_change` / `on_click` 回调，都不要在外层 `cx.listener` / `entity.update` 的可变借用作用域内同步调用；需要触发外部回调时一律「先取数据、释放借用、再调回调」。
5. 回调字段类型建议用可廉价克隆的 `Rc<dyn Fn(...)>`（存于 `Option` 中），便于先 `clone()` 出 `Rc` 再释放实体租约。

---

## 三、Linux 下输入框按 Space 不插空格、反触发全局播放/暂停

### 3.1 根因机制（GPUI 0.3 Linux 键分发链）

1. `gpui_platform_linux` 的 X11（`x11/client.rs`）与 Wayland（`wayland/client.rs`）后端构造 `KeyDownEvent` 时**硬编码 `prefer_character_input: false`**；只有 Windows 后端 `process_key` 对可打印字符设 `true`。
2. 因此 Linux 上 `window.input_preference()` 恒返回 `InputPreference::KeyBindings`：即使 `TextInput` 已聚焦，按键也先走键位绑定匹配。
3. 根视图上下文（如 `"RGmusic"`）绑定了 `"space" -> PlayPause`。匹配成功后 `propagate` 被置为 `false`。
4. X11 字符入库逻辑（`x11/window.rs`）在 `dispatch_event` 后检查 `result.propagate`：为 `false` 时直接 `return`，不会执行 `input_handler.replace_text_in_range(None, key_char)`。结果是空格没插入，播放状态被切换。

### 3.2 标准修法

1. 在 `TextInput` 的 `actions!` 中定义 `InsertSpace`，处理方法调用 `self.replace_text_in_range(None, " ", window, cx)`。
2. 在 `actions.rs` 中为 `"TextInput"` 上下文单独绑定：
   `KeyBinding::new("space", text_input::InsertSpace, Some("TextInput"))`。
3. 依据：GPUI `keymap.rs` 的绑定解析按 `(depth, binding_index)` 排序，**深层上下文的绑定优先于外层上下文**，因此 `"TextInput"` 内的 `"space"` 稳定压过根 `"RGmusic"` 的 `PlayPause`。
4. 跨平台安全性：Windows 上 Space 的 `prefer_character_input` 为 `true`，会跳过键绑定直接走系统字符插入，**不会打出两个空格**，该绑定在 Windows 上无副作用。

### 3.3 连带问题：提交后界面不重绘

1. 现象：按 Enter 后内部状态（如 `online_query`、搜索结果或分区）已经更新，但画面像素 0 变化。
2. 根因：GPUI 重绘由 `cx.notify()` 驱动。常规打字会触发 `replace_text_in_range` 内部的 `cx.notify()`；而 `on_submit` 若只改业务状态且不清空输入框文本，或者 demo/错误分支提前 `return` 没发通知，GPUI 就不会重绘。
3. 修法：所有 `on_submit` 闭包末尾（包括各提前返回分支或公共收尾处）显式调用 `cx.notify()`，不要依赖后续网络回调补发重绘。

---

## 四、自绘输入框长文本滚动与光标裁剪

1. 症状：输入内容超过可视宽度后文本裁剪正常，但光标柱（宽 2px，贴右边界绘制）完全消失。
2. 根因：`max_scroll = (line.width - visible_width).max(px(0.0))` 把光标横坐标恰好推到 `bounds.right()`，而光标绘制在 `window.with_content_mask(Some(ContentMask { bounds }), ...)` 内，右边缘 2px 被内容遮罩裁掉。
3. 修法：右边界预留余量，例如 `max_visible_x = (visible_width - px(8.0)).max(px(1.0))`，并把最大滚动量放宽为 `(line.width - visible_width + px(6.0)).max(px(0.0))`；鼠标点击反算字符索引时必须加上 `scroll_offset`（`line.closest_index_for_x(x - text_left + scroll_offset)`）。

---

## 五、无头实机鼠标回归环境（Xvfb + mini-WM）

### 5.1 为什么必须配一个 mini-WM

1. 无边框窗口的标题栏拖动依赖向根窗口发送 `_NET_WM_MOVERESIZE` 客户消息；双击最大化/还原依赖 `_NET_WM_STATE`。
2. 裸 Xvfb 没有窗口管理器，这些请求无人处理，拖动与最大化测试会假失败。
3. mini-WM 必需实现的事件处理：
   - `ConfigureRequest`：必须处理并执行配置请求（无 WM 时窗口配置了 `SubstructureRedirect` 会拦截 `XMoveWindow`）。
   - `MapRequest`：正常映射子窗口。
   - `_NET_WM_MOVERESIZE`：按 `root_x/root_y` 起始坐标跟踪 `MotionNotify` 调用 `XMoveWindow`。
   - `_NET_WM_STATE`：支持最大化添加/移除/切换。注意 GPUI `zoom_window` 发送的是 **action = 2（Toggle）**；且 mini-WM 在改窗口尺寸的同时**必须同步更新 `_NET_WM_STATE` 属性**，否则应用内 `is_maximized()` 读到的状态不会翻转，第二次点击无法还原。
   - mini-WM 主循环退出超时时间要大于整套测试耗时（建议 ≥ 600 秒，避免长用例跑到一半 WM 退出）。

### 5.2 测试环境隔离与可靠读数

1. 在 `unshare -rm` 私有命名空间内启动独立 dbus、Xvfb（如 `:99`）与 mini-WM，避免污染宿主桌面；桌面歌词等次级窗口也能在同一 X server 内被枚举到。
2. 读取窗口 `map_state` 优先用 **libxcb 的 `xcb_get_window_attributes`** 直接读原始协议回复：
   - 回复结构体中 `map_state` 位于字节偏移 **26**。
   - `xcb_get_window_attributes_reply` 返回的内存用 libc `free()` 释放（不要用 `xcb_free` 或 `XFree`，混用会导致段错误）。
   - 不要用自封装不严谨的 Xlib 结构体字段读 `map_state`（曾出现主窗口明明可见却读出 0 的错位）。
3. 截图：抓窗口自身像素用 `XGetImage(disp, win, 0, 0, w, h, ...)`，不要假设根窗口固定宽度（迷你模式宽 460、歌词窗宽 1000 时，写死宽 1180 的 diff 函数会越界算错区域）。
4. 模拟输入细节：
   - `XKeysymToKeycode` 对 `'V'` 等大写字符返回的键码不带 Shift，直接 `XTestFakeKeyEvent` 会打出小写。`type()` 遇到大写字母或需 Shift 的符号必须先按下 `Shift_L`。
   - 滚轮用 `XTestFakeButtonEvent`：button 4 向上、button 5 向下。
   - 测试「拖出 OS 窗口外松手」要把指针移到根窗口坐标系中主窗口矩形之外再 `button_up`，随后移回窗口内悬停，验证状态不继续跟随鼠标变化。

### 5.3 像素级断言的常见陷阱与对策

1. 弹窗/卡片边界测量：
   - 不要在穿过文字的中心列找「最长连续亮段」当卡片底边，多行文本间隙会把亮段切碎。
   - 正确做法：在 `.p(20)` 内边距对应的无字形列（如卡片左/右边界内缩约 8~10px 处）或内边距行扫描背景亮度跳变，求完整卡片矩形。
2. 控件定位与防误点：
   - 浅灰色图标按钮的暗像素阈值不能太严（如 `<165` 会漏掉浅灰 `↑/↓/✕`），应结合已知卡片几何边界和簇间距定位。
   - 队列收缩后卡片顶边下移，扫描行内按钮必须**先框定当前卡片上下边界**再扫；否则队列清空、卡片缩到窗口底部时，卡片上方露出的资料库行 `♡` 收藏图标会被误识别成队列删除按钮，导致后续连点误改收藏数并关掉弹层。
3. 颜色高亮干扰比对：
   - 删除当前播放项后，原本第 2 行递补到第 1 行并变成橙色高亮字，直接比 RGB 像素会差异很大。
   - 比较「是不是同一条文本」时用**二值字形掩码**（像素与卡片底色差超过阈值记 1，否则记 0）做 IoU 或重合率比对，消除字色变化影响。
4. 点击后状态未变时的排查顺序：
   - 先看应用 gpui 日志里对应按钮回调是否打印了日志（确认是「没点中」还是「点中了但状态没生效」）。
   - 若回调日志有、X 状态没变，再用协议层 checked 接口查错误码（见第六节）。

---

## 六、X11 桌面歌词：XFixes 穿透与窗口显隐的两个底层坑

### 6.1 坑一：把 XFixes Region Cookie 当 Region XID 用（导致 BadRegion）

1. 错误写法（原缺陷代码）：
   - `let empty_region = xcb_xfixes_create_region(conn, region_id, 0, null());` 返回的是请求 cookie（仅含 sequence 序号）。
   - 随后把 `empty_region.0`（请求序号，例如 370）传给 `set_window_shape_region` 和 `destroy_region`。
   - 服务器按 Region XID 找不到 370，返回错误码 `140`（即 XFixes `first_error` 138 + 0 = `XFixes BadRegion`）。
2. 正确写法：
   - 自己先用 `xcb_generate_id(conn)` 生成非 0 的 `region_id`。
   - 调 `create_region(conn, region_id, ...)` 后，`set_window_shape_region` 和 `destroy_region` 一律传 **`region_id`**（不要用 cookie 的 `.0`）。
   - 解锁恢复默认可点击时，向 `set_window_shape_region` 传 region `0`。
3. 异步错误捕获方法（强烈推荐作为通用诊断定式）：
   - 改用 `checked` 接口：`xcb_xfixes_create_region_checked`、`xcb_xfixes_set_window_shape_region_checked`（销毁可用非 checked，因空区域紧随其后就销毁且后续同步 flush）。
   - 调 `xcb_flush(conn)` 后用 `xcb_request_check(conn, cookie.sequence)` 取 `xcb_generic_error_t`；非空则打印 `error_code`、`major_code`、`minor_code`、`resource_id` 并 `free`。
   - 调 `create_region` 前确认扩展已握手（`xcb_xfixes_query_version`），且动态加载的库是 `libxcb-xfixes.so.0`。
   - 协议常量：`ShapeInput = 2`（`SHAPE_INPUT`），用于控制鼠标输入穿透区域，不影响视觉渲染。

### 6.2 坑二：在 `render()` 里做 `xcb_unmap_window` / `xcb_map_window` 导致隐藏后无法恢复

1. GPUI X11 后端有 `is_mapped` 门控：窗口一旦 `unmap`，GPUI 停止为该窗口调度绘制与 `render`。
2. 因此把「如果 `shared.visible == true` 就 `map`」的逻辑放在歌词视图 `render()` 里：隐藏（`unmap`）后视图再也不渲染，恢复显示逻辑永远执行不到。
3. 正确架构：
   - 显隐与穿透状态统一由共享状态（如 `DesktopLyricsShared`）持有，并提供幂等的 `sync_x11_overlay()`。
   - 在共享状态里缓存上次已下发的 `(xid, visible, locked)`，只在值变化或 XID 变化时下发 XCB 调用，避免重复请求。
   - 触发点挂在**不依赖窗口重绘**的位置：后台定时轮询任务（如 100ms tick，检测到 `locked`/`visible` 字段变化时先同步共享状态再 `cx.notify()`）、创建视图设置句柄时、以及主窗口/歌词窗口上的用户动作回调中。
4. 验证穿透与显隐是否真正生效的硬指标：
   - `libXext.so.6` 的 `XShapeGetRectangles(disp, xid, ShapeInput=2, &n, &ordering)`（注意函数名是 `XShapeGetRectangles`，不是 `XShapeGetShapeRectangles`；返回的矩形数组用 `XFree` 释放）：未锁定时 `n > 0`，锁定后 `n == 0`。
   - `XQueryPointer` 测指针命中：调用前**必须先用 `XTestFakeMotionEvent` 或 `XWarpPointer` 把指针移到目标屏幕坐标并 `XSync`**，否则测到的是上一次鼠标停留的位置。锁定时在歌词文字位置查询返回的 child 应不是歌词窗口 XID（已穿透到下层窗口）。
   - 隐藏后 `map_state == 0`（IsUnmapped），恢复后 `map_state == 2`（IsViewable），且反复切换后标题为「桌面歌词」的窗口数量始终为 1（不重复创建）。

---

## 七、本仓库改动与提交纪律（与自动化脚本配合）

1. 所有命令、编译与测试在 WSL Debian 内执行；从外层 Git Bash 调 `wsl` 时前置 `MSYS_NO_PATHCONV=1`。
2. 外层 Git Bash 不要把重定向目标写成 `/mnt/d/...`（会被 MSYS 路径转换或跨会话元数据缓存坑到）；写 `/d/deveco/...` 或放进 WSL 脚本内部重定向。跨会话刚生成的 `/mnt/d` 文件偶发 `ls` 不可见时，稍等或用绝对路径 `cat` 重试。
3. 禁止在命令行内联 `bash -c "...$VAR..."` 传含 `$` 的脚本（外层会提前展开变量）；统一先写 `.sh` / `.py` 脚本文件再执行。
4. Python 修改项目源码必须显式 `io.open(path, "r"/"w", encoding="utf-8", newline="")`，并对每处替换断言命中次数；改完用 Grep 或编译复核。严禁用 PowerShell 5.1 的 `Get-Content -Raw` + `Set-Content` 改 UTF-8 中文源码（GBK 解码会不可逆毁损中文）。
5. 修改文件前先备份原件到独立备份目录；交叉编译 Windows 便携包输出到新目录（带 commit 短哈希命名），不覆盖可能正被用户运行锁定的旧 exe。
6. 提交前检查 `git status --short` 与 `git diff --stat`，只暂存预期源码/文档文件；推送通过 `ssh.github.com:443`（见 `~/.ssh/config` 中 `github.com` 的 Host 映射），推送后用 `git ls-remote` 核对远端 SHA 与本地 `HEAD` 一致，并执行 `git update-ref refs/remotes/origin/main` 同步远端跟踪引用。


---

---

## 八、全局热键录制吞键、弹窗错位与无头持久化测试

### 8.1 录制快捷键时按下已有全局组合键被 OS 吞掉（且误触发原动作）

- 现象：录制弹窗已打开，按 `Ctrl+Alt+P` 时弹窗完全收不到 `KeyDownEvent`，反而触发播放/暂停。
- 原因：全局热键服务已通过 X11 `XGrabKey`（Windows 为 `RegisterHotKey`）注册该组合；按键由 X 服务器按被动捕获派发给热键客户端连接，不进入应用窗口队列。仅靠元素 `on_key_down` 无论捕获阶段多早都收不到。
- 正确做法：
  - 热键线程增加非阻塞 `Suspend(bool)` 指令（`set_suspended` 不带 reply 同步等待，UI 线程可安全调用）：挂起时注销全部已注册热键但保留内存映射表；挂起期间的 `Apply` 只更新内存映射，恢复时统一注册最新映射。这样「恢复挂起」与异步 `global_hotkeys_set` 的先后顺序都收敛到最新配置。
  - 录制状态由 `tick()` 监视并与 `hotkeys_suspended` 差量同步，保证取消、Esc、应用成功、关闭弹窗等任意退出路径都能恢复全局热键。
  - 按键事件挂在主根节点 `capture_key_down`（只要 `hotkey_capture.is_some()` 就处理并 `stop_propagation()`），不依赖录制卡片是否恰好持有 focus；过滤 `event.is_held`、纯修饰键和 `Esc`，普通字母/数字强制要求修饰键（F1~F12 除外）。

### 8.2 弹窗卡在顶部/点外部不关闭：零尺寸父容器包 `absolute().size_full()`

- 现象：`render_extra_modals` 用一个裸 `div()` 包住多个弹窗再塞进 `render_overlays`，结果模态卡片居中在 `(0,0)`（上半截裁切到窗口外），`size_full()` 遮罩尺寸为 0，点击穿透到底层页面切换导航。
- 根因：裸 `div()` 子节点在非定位流中尺寸塌缩为 0，子级 `absolute + size_full` 与居中布局相对错误包含块计算。
- 正确做法：各模态根节点保持 `div().absolute().top_0().left_0().size_full()`，逐个以 `deferred(modal).priority(...)` 直接挂到 `render_overlays` 根下（参照 `lib-import` 弹窗），并在 `on_close_overlay`（Esc）里统一清理弹窗状态与根焦点恢复。
- 同类问题：自定义右键菜单禁止写死 `.top(px(48)).left(px(40))`；右键回调用 `ev.position` 取窗口坐标并做边缘 clamp。

### 8.3 `TextInput` 在 `items_center` 容器里点击不中

- `TextInput` 根 `div` 若只有 `.flex()` 没有 `.w_full()`，父级横向 flex + `items_center`（或子项无 `flex_1`）时宽度塌缩为内容宽度（空内容仅几像素），点击输入框中部落在命中区外。
- 修复：`TextInput` 根加 `.w_full()`；外层容器同时用 `.flex_1().min_w(px(0.0))` 包裹。

### 8.4 无头环境测试脚本与持久化验证要点

- `reg_runner.sh` 直接运行 `/home/rsus/rgmusic-target/debug/rgmusic`，不会自动 `cargo build`：只跑 `cargo check` 就复跑回归会测到旧二进制。
- `--demo` 模式下 `core` 为 `None`，不涉及数据库写入；持久化断言必须用非 demo 模式 + `RGMUSIC_APPDATA=/tmp/独立目录`（SQLite 为 `<dir>/library.db`，表 `settings(key,value)` 与 `sources`）。
- 无头容器没有 ALSA 声卡导致非 demo 启动报 `打开输出设备失败` 退出：写 `/tmp/asoundrc_null`（内容 `pcm.!default { type null }`）并传 `ALSA_CONFIG_PATH=/tmp/asoundrc_null` 即可启动真实核心与音频引擎（不需要 PulseAudio/声卡）。
- Python 手工发滚轮 XTest 事件若不在 press/release 之间 `XSync` 会被合并丢弃；优先用封装好的 `app.wheel`。
- XTest 模拟字符串时 `:` 需要 `Shift+semicolon` 键码，直接用 `XKeysymToKeycode(":")` 不按下 Shift 会输入成 `;`。
