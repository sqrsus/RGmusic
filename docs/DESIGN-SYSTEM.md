# RGmusic 设计系统

本文件记录主界面统一后的视觉与交互规范。实现位于 `crates/rgmusic-app/src/theme.rs`（token）与 `crates/rgmusic-app/src/ui/mod.rs`（通用组件），页面直接消费 token，不再各自硬编码颜色与字号。

## 1. 品牌配色

品牌主色与辅助色在所有风格（Standard / Skeuo / Liquid）中保持一致；风格只改变材质、圆角、表面亮度与阴影。

| 语义 | Light | Dark | 用途 |
| --- | --- | --- | --- |
| 主色 Primary | `#4f46e5` 星云靛蓝 | `#818cf8` | 主按钮、进度、激活态、焦点 |
| 辅助色 Secondary | `#0891b2` 声波青 | `#22d3ee` | 双色渐变、环境光晕、装饰 |
| 成功 Success | `#059669` | `#34d399` | 完成 / 已连接状态 |
| 警告 Warning | `#d97706` | `#fbbf24` | 需要注意但非致命的状态 |
| 危险 Danger | `#dc2626` | `#fb7185` | 删除、错误、关闭悬停 |

- 渐变：`primary_gradient()`（主色 → 主色加深，用于主按钮），`brand_gradient()`（主色 → 辅助色，用于进度条、激活指示条、品牌装饰）。
- 阴影：`card_shadow()`（卡片抬升 + 微弱品牌染色）、`floating_shadow()`（播放器、弹窗、Toast）、`accent_glow()`（主按钮与焦点光晕）。
- 自定义强调色：`Theme::with_accent()` 以用户色相为主色，辅助色取色相 `+0.13` 自动推导，并从深/浅前景中择高对比度者作为按钮文字；`reset_accent()` 恢复当前风格默认品牌色。
- 设置页提供主色/辅助色色板与“品牌配色”预览，可直观看到当前双色关系。

## 2. 字体与字号层级

- 字体族：`FONT_FAMILY`，Windows 使用 `Microsoft YaHei UI`，Linux 使用 `Noto Sans CJK SC`，由 GPUI 负责缺字回退。根节点统一 `.font_family(...)`、正文行高 `1.45`。
- 字重：页面标题 `BOLD`，区块标题 / 主按钮 / 激活项 `SEMIBOLD`，普通交互文字 `MEDIUM`，正文常规。

| Token | 字号 | 典型用途 |
| --- | --- | --- |
| `FS_DISPLAY` | 30px | 页面主标题（资料库、设置、在线曲库、下载、音源、WebDAV） |
| `FS_TITLE` | 22px | 正在播放曲目标题 |
| `FS_HEADING` | 16px | 区块标题、品牌名、弹窗标题 |
| `FS_SUBTITLE` | 14px | 列表主标题、空状态提示、表格强调行 |
| `FS_BODY` | 13px | 正文、按钮、导航、菜单、Toast |
| `FS_SECONDARY` | 12px | 次要信息、表格辅助列、Chip |
| `FS_CAPTION` | 11px | 眉题、时间、数量、列头、说明 |
| `FS_MICRO` | 10px | 徽标、角标、快捷键提示 |

## 3. 组件规范

- **按钮** `ui::button`：Primary 使用主色渐变 + 强调光晕 + 对比文字；Secondary 使用表面层级（Skeuo 有轻微渐变与内阴影，Liquid 有高光玻璃层）；Ghost 仅悬停时显示表面。统一高度 34px、圆角 `r_sm()`、`FS_BODY` 字号；悬停/按下有透明度或表面变化，禁用指针事件穿透由调用方控制。
- **图标按钮** `ui::icon_button`：激活态使用 `accent_weak` + `accent_soft` 描边；悬停/按下切换表面色。
- **Chip / 标签** `ui::chip`：Standard/Liquid 胶囊圆角，Skeuo 小圆角；激活态品牌弱底 + 弱描边。
- **卡片** `ui::card`：统一 `card_shadow()`、描边与 `r_lg()` 大圆角；Skeuo 顶部高光，Liquid 玻璃渐变。
- **输入框** `ui::text_input`：光标与选区使用品牌主色并按明暗主题选择色调，占位文字透明度 0.5。
- **菜单 / 弹窗 / Toast**：`menu_panel` 与 `toast` 使用 `floating_shadow()`；`modal_card` 继承卡片样式并阻断底层交互。
- **导航项**：激活态统一 `accent_weak` 底 + `accent_soft` 描边 + 左侧 `brand_gradient()` 指示条，图标着色为品牌主色。

## 4. 动效

- 使用 GPUI `Animation::new(Duration).with_easing(ease_out_quint())` + `AnimationExt::with_animation`，仅做一次性入场/过渡，无常驻循环动画。
- `ui::animate_enter(el, id, rise)`：淡入并轻微上移，用于页面切换与 Toast；`App::reduce_motion` 开启时 GPUI 自动跳到终态。
- 时长 token：`MOTION_FAST_MS = 140`、`MOTION_BASE_MS = 220`（入场默认）、`MOTION_SLOW_MS = 360`。
- 列表行、按钮、导航的悬停/按下反馈使用即时表面色与阴影变化，保证低延迟并避免大量并行动画。
- 背景使用两团静态品牌渐变光晕（`glow_primary()` / `glow_secondary()`）营造层次，不参与重绘动画。

## 5. 响应式

- 断点：窗口宽度 `< 1040px` 进入紧凑模式（`COMPACT_BREAKPOINT`），由 `MainWindow::render` 把 `window.viewport_size().width` 写入状态，`theme::layout_metrics()` 统一产出布局尺寸。
- 侧栏：展开 236px / 紧凑 204px；收起 68px / 紧凑 60px。内容区与播放器左边距始终跟随实际侧栏宽度。
- 间距：内容内边距 24px → 16px，卡片内边距 20px → 16px，页头内边距 32px → 20px，播放器内边距 24px → 14px，卡片圆角 24px → 20px。
- 播放器：信息区宽度 236px → 168px，紧凑模式隐藏喜欢按钮、倍速、睡眠定时与迷你模式等次要控件，仅保留核心播放/进度/歌词/音量/队列。
- 表格：紧凑模式隐藏“专辑”“音质”列，行内边距同步收窄；窗口最小尺寸保持 900×600 不变。

## 6. 维护约定

- 新增页面标题使用 `ui::page_title`，区块标题使用 `ui::section_title`，卡片使用 `ui::card`。
- 新增字号 / 颜色 / 动效参数先落到 `theme.rs` token，再在页面中引用。
- 新增页面需同时验证 Standard / Skeuo / Liquid × Light / Dark 六种组合，以及 1180×760 与 900×600 两个窗口尺寸。
