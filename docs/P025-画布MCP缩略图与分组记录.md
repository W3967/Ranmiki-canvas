# P025 · 画布 MCP 补齐缩略图自动生成 + 分组读取/更新支持

> 日期：2026-12-26
> 状态：**代码与 stdio 验收已完成**；Windows 真机 + 桌面画布联调尚未做。
> 基线：`main` @ `7745de2`
> 分支：`p025-mcp-thumbs-groups`

## 一、范围

本卡只补 MCP 两处旧账（P009 已知限制 2 和 4）：

1. `add_image_node` 按桌面端约定自动生成缩略图；解不开的图按 P021 退回原图，不让整次导入失败。
2. 分组的读 / 建 / 改 / 解散。`get_board` 本来就会返回完整 `groups`（`id/boardId/title/color/x/y/w/h/items`），本卡不改它的字段形状。

没做：ROADMAP 里的多板搜索 / 复制 / 导入导出，也没动 `App.tsx`。

## 二、缩略图方案

### 2.1 为什么不用 sharp / 系统 ffmpeg

`mcp/star-canvas-mcp.mjs` 是 Node ESM，由 MCP 客户端直接 `node <绝对路径>` 拉起，Windows 和 Linux 都要能跑。仓库 `package.json` 里没有图像库；`sharp` 依赖 native addon，Windows 上容易变成「装了 Node 但缩略图 silently 挂掉」。系统 ffmpeg / ImageMagick 也不能假设存在。

所以选了 **零 npm 依赖、纯 JS + Node 内置 `zlib`**：

| 步骤 | 做法 |
|---|---|
| 解码 | PNG（含调色板 / tRNS / Adam7）和基线 JPEG。GIF / AVIF / WebP / 渐进 JPEG / 损坏字节 → 失败 |
| 缩放 | 最长边 > 720 时双线性缩小，不放大。对齐 `media::THUMB_MAX_DIM = 720` |
| 编码 | 无损 VP8L WebP，文件名仍是 `.webp` |
| 落盘 | `<dataDir>/media/<boardId>/thumb/<nodeId>.webp`，`thumb_blob_key = <boardId>/thumb/<nodeId>.webp` |

前端怎么读：`src/api.ts` 的 `decorateNode` 把 `thumbBlobKey` 交给 `blobUrl()` → `convertFileSrc(\`${dir}/media/${key}\`)`，`App.tsx` 的 `nodeThumbUrl()` 用 `<img src=…>`。WebP 是浏览器 / WebView 原生格式，不必改前端。`thumbUrl` 为空时仍退回 `originalUrl`。

实现放在 `mcp/thumb.mjs`，MCP 主文件只负责调用和失败兜底。

### 2.2 取舍

| 点 | 现状 |
|---|---|
| 依赖 | 继续零 npm 依赖，Windows 不需要编译 native 模块 |
| 格式覆盖 | 桌面 `image` crate 能解的 WebP 原图，MCP 侧目前不解；这类图 `thumb_blob_key = NULL`，画布用原图显示 |
| 渐进 JPEG | 不解码，同样 NULL 兜底 |
| 体积 | 无损 WebP，且当前编码器不做 LZ77，缩略图可能比 Rust `image` crate 的无损 WebP 更大；最长边已经收到 720，够画布用 |
| 速度 | 纯 JS 解码 1600×1200 PNG 在本机验收里可忽略；超大图会比 Rust 慢，但不堵 SQLite 写锁（缩略图在进事务前做好） |

### 2.3 P021 失败兜底

解码或编码失败 **不抛给客户端**：

- `add_image_node` 仍然成功
- `thumb_blob_key` 写 NULL
- 不写缩略图文件
- 前端按原图显示

缩略图 **写盘** 失败则整单失败，并删掉本次写出的原图 / 缩略图，避免库里有 key、盘上没文件。

### 2.4 原子性

`add_image_node` 失败路径（板不存在、连线校验失败、写盘失败、INSERT 失败）会 `ROLLBACK`，并 `unlink` 本次写入的原图和缩略图。`scripts/p025-verify.mjs` 用 SQLite trigger 强制 INSERT 失败，确认 media 目录没有新增文件。

### 2.5 `delete_node`

原来就会收集 `thumb_blob_key`。P025 开始真正写入该字段后，删除节点会把原图和缩略图一起 `trashBlob` 到 `<dataDir>/trash/<blobKey>`，与 `gc::delete_nodes_with_gc` / `media::trash_blob` 一致。验收里确认 media 中两份文件都离开，trash 里两份都在。

## 三、分组工具

`groups` 表结构未改：`id, board_id, title, color, x, y, w, h, items`。所有读写都带 `board_id`。成员同时写 `groups.items` 和 `nodes.group_id`，与桌面 `create_group` 一致。

`get_board` 原本就返回完整分组，本卡未改响应形状。

### `create_group`

- 必填：`boardId`、去空白后非空的 `title`
- 可选：`color`（省略则按 `GROUP_COLORS` 轮转）、`memberIds`、`x/y/w/h`
- `memberIds` 必须全部属于该 `boardId`；跨板或不存在的 id 直接报错
- 省略坐标时按成员包围盒加画布内边距：`GROUP_PAD = 30`、`GROUP_TITLE_H = 48`（与 `App.tsx` 建组一致）。没有成员时落在 `(0,0,360,240)`
- 写完后 `UPDATE boards SET updated_at`，P013 的 sqlite/wal 监视会刷新界面

### `update_group`

- 必填：`boardId`、`groupId`
- 可改 `title`（trim 后不能空）、`color`、`memberIds`、`x/y/w/h`
- 改成员时：新成员必须属于该组的 `board_id`；移出的节点 `group_id` 清空
- `groups` 表本身没有 `updated_at` 列，更新的是所属 board 的 `updated_at`

### `delete_group`

解散分组：只删 `groups` 行，并把该组 `nodes.group_id` 置空。节点全部保留。对齐 `db::delete_group` 和界面「解散分组（节点保留）」。

旧工具名、参数、原有返回字段都没改。`add_image_node` 仍返回 `nodeId/w/h/blobKey`，只是多了一个 `thumbBlobKey`。

## 四、改了哪些文件

| 文件 | 说明 |
|---|---|
| `mcp/thumb.mjs` | 新增：PNG/JPEG 解码、缩放、无损 WebP 编码 |
| `mcp/star-canvas-mcp.mjs` | `add_image_node` 写缩略图；失败清理；新增三个分组工具 |
| `scripts/p025-verify.mjs` | 新增：独立临时库上的 stdio 验收 |
| `scripts/p009b-verify.mjs` | 旧断言「thumb NULL」改为期望 P025 的 webp key |
| `docs/P025-画布MCP缩略图与分组记录.md` | 本记录 |

没改 Rust / 前端 / schema。

## 五、测试结果

本机 Linux（Node 22.24.0）：

```
npm run typecheck                 通过
npm run build                     通过
cargo test --test data_layer      47 passed; 0 failed
node scripts/p025-verify.mjs      65/65 通过
```

`p025-verify.mjs` 覆盖：

1. PNG / JPEG 建节点后 media 有 `.webp`，SQLite `thumb_blob_key` 正确；1600×1200 PNG 的缩略图是 720×540；`delete_node` 把原图和缩略图一起送进 trash
2. GIF 与损坏 PNG：节点建成，`thumb_blob_key = NULL`，没有孤儿缩略图
3. INSERT 被 trigger 打断：报错，media 无新增文件
4. 分组全生命周期、`get_board` 输出、解散后节点还在、空标题拒绝、跨板 `memberIds` 拒绝
5. `tools/list` 仍含 8 个旧工具；`create_text_node` / `update_node` / `create_edge` / `get_usage` / `delete_node` 回归通过

`scripts/p009-verify.mjs` 与 `scripts/p009b-verify.mjs` 仍写死 Windows 路径（`D:\star-canvas\...`），本 Linux 环境跑不了。P025 脚本不依赖那些路径。

## 六、Windows 上还要验的

1. 用真实 `%APPDATA%\com.w3967.star-canvas` 跑一遍 `node scripts\p025-verify.mjs`（脚本已按 `STAR_CANVAS_DB` 自建临时库，不依赖 `D:\` 路径）。
2. MCP 导入一张 >720 的 PNG/JPEG 后，打开桌面画布，确认节点显示的是缩略图而不是原图（低缩放不卡）。
3. GIF / AVIF 导入后节点仍能显示原图。
4. MCP `create_group` / `update_group` / `delete_group` 之后，不必切板，P013 自刷新能看到分组框变化。
5. 界面「解散分组」与 MCP `delete_group` 对照：节点都在。
6. 如需，再跑一遍改过断言的 `scripts\p009b-verify.mjs`（仍指向本机样例图路径）。
