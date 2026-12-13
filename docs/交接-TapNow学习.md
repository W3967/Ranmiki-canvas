# 交接 · 学习 TapNow 的使用方法

> 写给下一个会话的你。2026-12-13 交接。
> 帝君（用户）要你**先学会 TapNow 怎么用**，再回来改我们自己的画布。

---

## 一、你的任务

学习 **TapNow**（产品名 Monta，`D:\TapNow\TapNow.exe`）的使用方法，重点是：

1. **参考图怎么加**（入口、能加几张、怎么预览/删除）
2. **生成流程**（提示词怎么写、参数怎么调、生成中/完成后的表现）
3. **画布交互**（空格快捷输入、双击/右键新建、拖拽、连线）

学完对照 **Ranmiki-canvas**（我们自己的项目，`D:\star-canvas`）找可改进点。

---

## 二、现在的情况

- TapNow **在跑，但没开调试端口**（之前为了保证正常使用恢复的）
- 帝君会准备好一个画布，说「可以了」之后你才重启它（重启会关掉他当前的窗口）
- **不要自作主张提前重启** —— 他可能正在摆素材

---

## 三、怎么观察（重启带调试端口）

```powershell
# 1. 关掉现有 TapNow，带调试端口重开
Get-Process TapNow -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Seconds 3
Start-Process -FilePath "D:\TapNow\TapNow.exe" -ArgumentList "--remote-debugging-port=9444", "--remote-allow-origins=*"
Start-Sleep -Seconds 10
Invoke-RestMethod http://127.0.0.1:9444/json | ForEach-Object { "[$($_.type)] $($_.url)" }
```

**target 结构**（2026-12-12 实测）：

| target | 是什么 |
|---|---|
| `tapnow://app/home` | **应用壳**：左侧项目列表、顶部 Canvas/Cinemap/Monta 切换、首页大输入框 |
| `https://edict.tapnow.ai/...` | 内容区（首页的「添加素材」「精选案例」在这里） |
| `https://cinemap.tapnow.media/...` | 时间轴模式 |

**入口位置**：
- 侧边栏项目 → 展开后是画布列表（如「测试」→「未命名画布」）
- 点画布进入后 URL 变成 `tapnow://app/p/<uuid>?c=<uuid>`

**已知关键元素**（2026-12-12 抓到的，可能变）：

| 元素 | 选择器/aria |
|---|---|
| 输入框 | `div.tiptap.ProseMirror`（和豆包一样是 tiptap） |
| 附件按钮 | `aria-label="附件"`（点了弹 **Electron 原生文件框**，CDP 拦不住） |
| 添加节点 | `aria-label="添加节点"` |
| 发送 | `aria-label="发送"` |
| 分类标签 | 「动画 / 广告 / 游戏」 |
| 卡片里的 | 「添加参考图」「从主体库选择」「Tab 帮我描述」「应用」 |

**观察方法**：
- `Runtime.evaluate` 读 DOM / 文本 / 元素位置
- `Input.dispatchMouseEvent` / `dispatchKeyEvent` 模拟操作（也能看帝君操作后的状态变化）
- `Page.captureScreenshot` 截图
- 想看他点了什么：可以在 `document` 上注入一个点击/输入监听，把事件记到 `window.__log`，事后一次性读出来

---

## 四、学完产出

写 `docs/P016-TapNow学习记录.md`，包含：

1. **它的完整创作流程**（从进画布到出图，一步一步）
2. **参考图机制**（怎么喂、喂几张、效果如何）
3. **它做的好的地方**（值得学的）
4. **它做的不好的地方**（我们不用学）
5. **对照我们的差距** + 按优先级列改进项

**列完改进项先给帝君看，等点头再动手改代码。**

---

## 五、项目现状（2026-12-13）

| 项 | 值 |
|---|---|
| 仓库 | `D:\star-canvas`，分支 `main`，最新提交 `8b34dee` |
| 工作区 | 干净，与远端同步 |
| 技术栈 | Tauri 2 + React 19 + SQLite + Vite |
| 数据目录 | `%APPDATA%\com.w3967.star-canvas` |

### 待验收（代码已完成）

- **P014 豆包客户端通道**：CDP 驱动本机豆包电脑版出图，用会员权益/免费额度，支持参考图多张、多图返回
  - 记录：`docs/P014-豆包客户端通道记录.md`
  - 注意：豆包客户端现在带 `--remote-debugging-port=9333` 运行（帝君说保持现状）
- **P015 对照 TapNow 四项**：资产库选参考图、风格快捷标签、AI 帮写提示词、空状态引导
  - 记录：`docs/P015-对照TapNow改交互记录.md`

### 没做的（按价值排序）

| 项 | 说明 |
|---|---|
| **豆包客户端的视频** | 客户端有「创意视频」入口，流程完全没探。会员权益里大概率有视频额度，最值钱 |
| 豆包 API 组图 | `seedream-5-0-flash` 不支持组图参数，要换 4.0/4.5/lite |
| 豆包 API 图层拆分 | 5.0 pro/flash 支持，参数名没查到确证 |
| 参考图上限实测 | P007B 只测 2 张（官方说 2–10） |
| ComfyUI 的 `count` | 老问题，选几张都只出 1 张 |
| MCP 欠账 | 只能导入图片、不生成缩略图、不能改分组 |

### 环境注意

- GitHub 推送经常被重置，要循环重试到 `$LASTEXITCODE -eq 0`（实测最多到第 8 次）
- **改文件一律用 write/edit 工具，不要用 PowerShell `Get-Content -replace | Set-Content`** —— 会把 UTF-8 写坏（README 就这么毁过一次，已修复）
- 提交前跑：`npm run typecheck` + `npm run build` + `cargo test --test data_layer`（27 passed）
- 构建/验证前先关掉运行中的应用（单实例互斥）
- 提交信息格式：`[deepseek] 主题：描述`
