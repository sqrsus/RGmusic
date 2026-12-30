# GPUI 列表「当前项自动定位」范式

本文件沉淀 RGmusic 中「让当前播放歌曲在列表内自动定位并滚动到视口」的通用实现范式，供在线搜索结果、下载列表、队列等其它 `uniform_list` 复用。参考实现见提交 `b979a26`，代码位于 `crates/rgmusic-app/src/main_window.rs`。

## 1. 问题与目标

长列表在下列场景下需要把当前播放歌曲带入选区，同时又不能干扰用户：

- 切换歌曲（含上一首 / 下一首 / 播放队列跳转）；
- 从其他页面导航回资料库、收藏、最近播放或歌单；
- 切换 Tab、专辑 / 歌手详情、搜索词或排序方式；
- 资料库刷新导致行集合变化。

约束条件：

1. 目标行已在视口内时，不产生任何滚动；
2. 目标行不可见时，只做最小幅度滚动，不强制居中或置顶；
3. 当前歌曲不在当前筛选 / 分组结果中时，保持列表滚动位置稳定，不跳变、不越界、不报错；
4. 进度刷新、悬停、用户手动滚动等无关帧不得触发定位。

## 2. 范式四要素

| 要素 | 作用 | 关键实现 |
| --- | --- | --- |
| 共享滚动句柄 | 让模型层能在 `Render` 之外请求列表滚动 | `track_list_scroll: UniformListScrollHandle`，通过 `.track_scroll(&self.track_list_scroll)` 绑定到 `uniform_list("track-list", ...)` |
| 状态签名 | 只在「可见列表身份」或「当前项」变化时触发定位 | `TrackRevealKey`（`PartialEq, Eq`）在 `Render` 入口经 `sync_track_reveal()` 比对，相同即返回 |
| 行号纯函数 | 把模型索引映射到当前可见行号，未命中返回 `None` | `position_of_track(indices: &[usize], current: Option<usize>) -> Option<usize>` |
| 非严格定位 + 未命中清理 | 可见不动、不可见最小滚动、未命中撤销挂起请求 | `scroll_to_item(pos, ScrollStrategy::Nearest)`；未命中时清空 `deferred_scroll_to_item` |

### 2.1 状态签名

`TrackRevealKey` 必须完整覆盖「决定目标行是谁」的全部状态，同时排除纯显示状态：

```rust
#[derive(Clone, PartialEq, Eq)]
struct TrackRevealKey {
    current: Option<usize>,
    nav: Nav,
    library_tab: LibraryTab,
    library_detail: Option<(LibraryGroupKind, String)>,
    query: String,
    sort: SortMode,
    data_rev: u64,
}
```

- `current` 为当前播放曲目在完整曲目表中的索引；`nav` / `library_tab` / `library_detail` / `query` / `sort` / `data_rev` 共同决定当前可见行集合。
- `nav` 必须包含在签名中：离开列表页再返回时，即使 `current` 和列表内容都未变，签名也会因 `nav` 变化而重新请求定位。
- `data_rev` 在资料库加载、导入、增删、收藏变更等数据操作后递增；`filtered_indices()` 的结果缓存同样以 `nav` / `query` / `sort` / `data_rev` 为键，两者保持一致。

### 2.2 行号映射

`filtered_indices()` 返回的是「可见行号 → 曲目表索引」的映射，而非曲目 ID。定位前必须先反转求出行号：

```rust
fn position_of_track(indices: &[usize], current: Option<usize>) -> Option<usize> {
    let current = current?;
    indices.iter().position(|&index| index == current)
}
```

**关键区别**：把 `current` 直接传给 `scroll_to_item` 是错误的——那是完整曲目表索引，不是筛选 / 排序后的行号。

### 2.3 触发与清理

```rust
fn reveal_current_track(&self) {
    let indices = self.filtered_indices();
    if let Some(pos) = position_of_track(&indices, self.current) {
        self.track_list_scroll
            .scroll_to_item(pos, ScrollStrategy::Nearest);
    } else {
        self.track_list_scroll
            .0
            .borrow_mut()
            .deferred_scroll_to_item = None;
    }
}

fn sync_track_reveal(&mut self) {
    let key = self.track_reveal_key();
    if self.track_reveal_key.as_ref() == Some(&key) {
        return;
    }
    self.track_reveal_key = Some(key);
    self.reveal_current_track();
}
```

`sync_track_reveal()` 在 `impl Render for MainWindow::render` 的 mini 模式早退分支之后、正常主界面分支之前调用，因此每次进入正常界面（含导航返回列表页）都会执行一次签名比对；初始 `track_reveal_key = None`，首帧必然请求定位。

未命中分支之所以要显式清空 `deferred_scroll_to_item`，是因为 GPUI 的滚动请求是延迟到下一次 `prepaint` 才消费的；若此前已有挂起请求（例如刚切歌后立刻切换筛选），不清理会在新列表上执行旧的目标行号，造成异常滚动。

## 3. GPUI 0.3 API 依据

查阅 `gpui-0.3.0/src/elements/uniform_list.rs`：

- `scroll_to_item(ix, strategy)` 设置 `scroll_strict: false` 的 `DeferredScrollToItem`，在 `prepaint` 阶段消费一次后 `take()` 清除；`scroll_to_item_strict` 则无论目标是否可见都会强制滚动，不适用于本场景。
- `ScrollStrategy::Nearest` 在 `is_above` / `is_below` 时分别退化为 `Top` / `Bottom`，目标完整可见时不修改 `scroll_offset`；最终偏移经 `.clamp(Pixels::ZERO, max_scroll_offset)` 钳制，不会越界。
- `UniformListScrollHandle(pub Rc<RefCell<UniformListScrollState>>)` 的公开字段允许在未命中时直接清空 `deferred_scroll_to_item`；这是 GPUI 0.3 下撤销挂起滚动的唯一入口。
- `uniform_list` 假设所有行等高（`item_height * item_count`），因此行号定位对等高曲目行精确成立；若目标列表为不等高行，需改用其他滚动容器或自行计算累计高度。

## 4. 复用到其它列表的步骤

1. **声明句柄**：在视图结构中新增 `UniformListScrollHandle` 字段并初始化为 `UniformListScrollHandle::new()`。
2. **绑定列表**：在目标 `uniform_list` 上链式调用 `.track_scroll(&self.<name>_scroll)`；多个列表共用同一个句柄时，务必保证同一帧只绑定到一个可见列表。
3. **定义签名**：按第 2.1 节列出决定「当前项 + 可见行集合」的最小字段集，派生 `Clone, PartialEq, Eq`，在视图上保存 `Option<Key>`。
4. **实现映射与定位**：抽出纯函数完成「当前项 → 可见行号」映射；命中调用 `scroll_to_item(pos, ScrollStrategy::Nearest)`，未命中清空 `deferred_scroll_to_item`。
5. **在 `Render` 入口调用 `sync_*_reveal()`**，并至少补齐 3 个单测：命中行号、未命中/空列表、接线守护（检查 `.track_scroll(...)`、`ScrollStrategy::Nearest` 与同步调用同时存在）。

## 5. 验证清单

参考实现（`main_window.rs` 测试模块）包含 3 个单测：

- `position_of_track_resolves_filtered_list_rows`：验证筛选后行号反转正确；
- `position_of_track_stays_stable_when_track_outside_filter`：验证未命中、空列表、`current = None` 均返回 `None`；
- `track_list_reveal_is_wired_to_shared_scroll_handle`：防止后续重构意外断开句柄或改回严格滚动。

提交前执行：

```bash
export PATH="/home/rsus/.cargo/bin:$PATH"
export CARGO_TARGET_DIR=/home/rsus/rgmusic-target
cargo test -p rgmusic-core -p rgmusic-app --offline
cargo check --target x86_64-pc-windows-gnu --offline
```

运行时行为建议在 Windows 实机以「千首以上曲库 + 筛选 / 切歌 / 返回」验证一次；WSL Debian 环境无 Xvfb，单测无法覆盖真实滚动视觉。

## 6. 边界与注意事项

- **不要每帧调用 `scroll_to_item`**：即使策略是 `Nearest`，每帧设置挂起请求也会与用户手动滚动竞争；必须由签名门控。
- **筛选态高亮与定位分离**：高亮由既有 `is_current` 与 `data_rev` 机制维护，即使当前歌曲不在筛选结果内，也不应改变高亮或清空播放状态；定位未命中只影响滚动。
- **非等比行与翻转列表**：`y_flipped` 列表会由 GPUI 自动翻转 `item_index`，本范式仍适用；不等高列表不适用。
- **异步刷新竞态**：`data_rev` 递增后，签名与 `filtered_indices()` 缓存在同一帧读取，避免请求基于旧行集合计算的行号。
- **App 重入纪律**：整个流程只操作 `Rc<RefCell<...>>` 与视图字段，不调用 Win32 / 同步对话框，不会在 GPUI 回调中阻塞或重借 `App`。
