# P023 · 修复 ComfyUI 多张生成（`count`）

> 日期：2026-12-26
> 状态：**代码与 mock 测试已完成**；Windows + 本机真实 ComfyUI 尚未联调。
> 基线：`main` @ `f357a37`
> 分支：`p023-comfy-count`

## 一、根因

界面上选 2 / 4 张时，任务表里的 `tasks.count` 其实已经写进去了，任务卡也会显示「图片 · 3:4 · 2 张」。真正丢掉张数的是 ComfyUI 通道：

1. `ComfyRequest` 没有 `count` 字段。
2. `queue.rs` 组装请求时只传了 `prompt` / `ratio` / `ref_images` / `seed`，**没有把 `task.count` 交给 ComfyUI**。
3. 两套 Krea 2 工作流把 `EmptyLatentImage.batch_size` 写死成 `1`，所以无论 UI 选几张，ComfyUI 都只跑一张、只落一个结果节点。

对照：豆包 API 把 `count` 传进 `DoubaoRequest`；豆包客户端把 `count` 传进 `DoubaoAppRequest` 并 `clamp(1, 8)`。ComfyUI 是三条通道里唯一没接 `count` 的。

另外两处会让「选了多张」看起来像没生效：

- `enqueue_media_message` / `start_task_draft` 原先原样入库，不夹取。
- 草稿节点 `start_task_from_node` 写死 `count: 1`（内嵌写词条本身没有数量选择，这条保持默认 1，但命令现在能收 `count`）。

抽屉里的数量按钮（1–4）对 `comfy` 通道本来就是开着的，`sendMessage` 也会带上 `count`。缺的是后端真正按这个数出图。

## 二、设计选择：顺序换种子，不改 `batch_size`

看过 `comfy.rs` 里两套工作流之后，**没有**把 `EmptyLatentImage.batch_size` 改成 `count`，而是：

> 参考图只上传一次 → 按 `count` **顺序提交** `count` 次 → 第 `i` 张用 `seed + i` → 工作流继续 `batch_size = 1`。

原因：

| 考虑 | 说明 |
|---|---|
| 显存 | P007 探针：RTX 5060 Laptop 可用约 6.9 GB。Krea 2 Q2_K 在 1024² / 8 步已经要跑 70–130 秒。`batch_size = 4` 会把 latent 和解码一起放大，本机卡很容易 OOM。顺序跑每次只占一张图的显存。 |
| 两套图结构不同 | 文生图走 `KSampler.seed`；风格参考走 `RandomNoise.noise_seed` + `SamplerCustomAdvanced`。只改 `EmptyLatentImage.batch_size`，风格参考这条不一定按同样规则涨 batch，也不保证每张种子不同。 |
| 种子 | 顺序提交时显式 `seed + i`，三张图一定是三个种子、三份不同输出。batch 内部怎么派生种子取决于节点实现，不好在画布侧保证。 |
| 取消 / 失败 | 每轮提交前、轮询 `/history` 期间都能看任务是不是已经 `cancelled`。中途失败直接返回错误，此时还没落节点、没写媒体。 |
| 超时 | 仍按**单次**生成计（默认 300 秒）。`count = 4` 最坏大约是 4 倍墙钟时间，但不会把 4 张塞进同一次 300 秒窗口里误杀。 |

`collect_images` 本来就会把一次 history 里的多张图都收下来。顺序跑时每次期望 1 张；若某次意外多吐了，收到够 `count` 就停，多的截掉。

夹取：`count <= 0` → 1，大于 8 → 8。上限和豆包客户端 `1..=8` 对齐；抽屉目前只提供 1–4。

## 三、多图落位、取消、失败

**落位**沿用 `queue.rs` 已有逻辑（豆包 `count > 1` 走的就是这条）：

- 锚点：任务卡右侧 +40（没有任务卡则落到板内最右侧）。
- 第 `index` 张：`y = base_y + index * (h + 40)`，纵向排开，互不重叠。
- 标题：第一张「生成结果」，其后「生成结果 2」「生成结果 3」…
- 血缘：每个画布参考节点 → 每一张结果，标签「参考」。

**取消**：

- `cancel_task` 把状态写成 `cancelled`。
- 生成循环在每轮之间、以及 `wait_history` 里检查状态；发现取消就 `POST /interrupt`，不再提交下一张。
- `set_task_status` 不会用 generating / completed / failed 覆盖已经 cancelled 的任务。
- 若取消发生在落节点过程中，已落下的结果节点和媒体会撤掉。

**失败**：

- 生成阶段失败（ComfyUI 拒绝、history `status_str = error`、中途某张没出图）：此时还没写结果节点，任务标 `failed`，错误原文留给任务卡。
- 落节点失败：回滚已经建好的结果节点、连线、原图和缩略图，再标 `failed`。
- 单张缩略图编码失败仍按 P021 退回「用原图显示」；缩略图**写盘**失败则整张回滚，避免库里有节点、盘上缺文件。

## 四、改了哪些文件

| 文件 | 改动 |
|---|---|
| `src-tauri/src/comfy.rs` | `ComfyRequest.count`；`clamp_count`；顺序提交 + 换种子；取消检查与 `/interrupt`；history 错误态；轮询间隔可读 `STAR_CANVAS_COMFY_POLL_MS`（测试用） |
| `src-tauri/src/queue.rs` | 把夹取后的 `task.count` 传给 ComfyUI；取消不覆盖；落节点失败回滚 |
| `src-tauri/src/lib.rs` | 入队和草稿任务写入夹取后的 `count`；`start_task_from_node` 接收可选 `count` |
| `src/api.ts` | `startTaskFromNode` 传 `count`（默认 1） |
| `src/App.tsx` | 草稿开跑时带上 `count: 1`（内嵌写词条没有数量控件） |
| `src/ChatDrawer.tsx` | ComfyUI 且 `count > 1` 时提示「按张依次生成、每张换种子」 |
| `src-tauri/tests/data_layer.rs` | mock ComfyUI：count=1、count=3、中途失败、夹取、取消、草稿 count |
| `docs/P023-ComfyUI多张生成记录.md` | 本记录 |

前端调用链核对结果：

- 抽屉数量选择对 `comfy` **没有禁用**，`send_message` 带 `count` 和 `channel`。
- 任务卡继续显示 `task.count` 张。
- `retry_task` 重跑同一条任务记录，库里的 `count` 会再次交给 ComfyUI。
- 空格快捷输入、内嵌写词条仍然发 1 张：这两处 UI 本来就没有数量选择，本卡不扩。

## 五、测试

本环境没有真实 ComfyUI。测试用本机假 HTTP 服务模拟 `/system_stats`、`/upload/image`、`/prompt`、`/history/{id}`、`/view`、`/interrupt`。

```
npm run typecheck
npm run build
cargo test --test data_layer
```

本机结果（Linux，mock，不是 Windows 实机）：

| 命令 | 结果 |
|---|---|
| `npm run typecheck` | 通过（`tsc --noEmit` 退出码 0） |
| `npm run build` | 通过（`tsc --noEmit && vite build`） |
| `cargo test --test data_layer` | **40 passed; 0 failed** |

新增用例：

1. `comfy_count_one_matches_single_image_pipeline` — 1 个结果节点、血缘边、原图 + 缩略图落盘、只提交 1 次、`batch_size = 1`。
2. `comfy_count_three_lands_distinct_non_overlapping_results` — 3 个结果节点、纵向不重叠、3 条血缘、种子 `s, s+1, s+2`、三份输出字节互不相同。
3. `comfy_midway_failure_marks_failed_without_orphans` — 第 2 次 prompt 在 history 里报错，任务 `failed`，板上只剩任务卡，没有 `gen-*` 媒体。
4. `comfy_count_clamps_non_positive_and_too_large` — `0` / 负数收成 1，`99` 收成 8，并真正跑出对应张数。
5. `comfy_cancel_between_iterations_leaves_no_result_nodes` — 生成中取消，状态保持 `cancelled`，没有结果节点。
6. `draft_task_stores_clamped_count` — 草稿开跑能把 `count = 3` 写进任务。

## 六、还要在 Windows + 真实 ComfyUI 上核对

本卡在 Linux 上只用 mock 验证了协议和落库。下面这些必须在帝君的 Windows 机器、本机 ComfyUI 开着时再跑：

1. 抽屉选 ComfyUI、数量 2 和 4，确认画布上真的出现 2 / 4 个结果节点，纵向排开、不重叠。
2. 纯文生图（`krea2-txt2img`）和带参考图（`krea2-style`）各跑一次 `count > 1`，确认两套工作流都能顺序出图。
3. 看任务卡张数、失败原文、取消后是否还继续出图。
4. 观察 8 GB 卡上连续 4 张会不会 OOM、会不会把别的任务堵住；单张仍应按原来的约 70–130 秒量级。
5. `count = 4` 的总时长大约是单张的 4 倍，确认 300 秒**单次**超时不会误杀后几张。
6. 取消发生在第 2 张生成中时，ComfyUI 是否真的被 `/interrupt` 停住，画布上不留半截结果。
7. 参考图只应上传一次，后续几张复用 ComfyUI `input/` 里的文件名。

未做、也不在本卡范围：MCP、视频通道、ROADMAP 里的其它项。空格输入条和内嵌写词条仍然一次一张。
