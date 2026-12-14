# Ranmiki-canvas · 星空画布

中文 | [English](README.en.md)

> 一张无限画布，把 AI 创作的全部过程摊开：参考图、锁定项、提示词、生成结果、废图、定稿，
> 全部变成节点，用连线记下谁参考了谁、谁生成了谁。
> 数据全在本机，零账号、零云同步。

Windows 桌面 App（Tauri 2 + React + SQLite）。为角色一致性创作而生：
先把角色设定集导入成模板板，之后每一张新图都从基准图出发、带着锁定清单生成，
血缘链一目了然，崩了就回原图重来，不在废图上修修补补。

![星空画布](assets/showcase.png)

## 功能

- **无限画布**：DOM 节点 + SVG 连线，滚轮缩放、空格平移、框选多选、小地图、搜索
- **节点血缘**：图片 / 文本 / 生成节点，参考关系连线；定稿与废图有明确标记
- **多画布**：新建 / 切换 / 重命名 / 删除，模板板一键导入（设定集压缩包 → 分组 + 锁定清单 + 连线）
- **资产库**：导入、标签、搜索，拖到画布复制成图片节点
- **TapNow 式操作**：卡片加号引用生成、拖线到空白建下游草稿节点、参考图槽位化（图1/图2 编号指代）、整组执行
- **一致性清单**：生成前对照锁定项，定稿前逐项核对

## AI 通道

- **对话**：DeepSeek 文本通道（画布内对话抽屉，文本节点可 `@` 引用上游）
- **生图**：本机 ComfyUI、豆包（火山方舟）API、豆包电脑版客户端（CDP 驱动，用会员权益/免费额度）
- **画布 MCP server**：让外部 Agent（Claude / 豆包 / Antigravity 等）直接读写画布节点

各通道的 API Key 只存在本机，用 Windows DPAPI 加密，不进仓库、不上云。

## 技术栈

- **壳**：Tauri 2（Rust + WebView2），NSIS 打包，单实例 + 系统托盘
- **前端**：React 19 + TypeScript + Vite + Tailwind CSS 4 + TanStack Query
- **画布**：自研（DOM 节点 + SVG 连线），不依赖第三方画布库
- **数据**：SQLite（rusqlite bundled）+ 文件目录存媒体，原图不进库；备份为 zip（库 + media + manifest）

## 从源码构建

前置：Node.js、Rust（MSVC 工具链）、WebView2 运行时（Windows 10/11 一般自带）。

```powershell
npm install
npm run desktop   # 开发模式（tauri dev）
npm run package   # 打包 NSIS 安装包（tauri build）
```

## 数据与隐私

- 所有画布数据、图片、设置都存在本机应用数据目录，不联网同步
- API Key 经 DPAPI 加密后存本地，只有当前 Windows 用户能解开
- 联网只发生在你主动调用 AI 通道时，请求直达对应服务商

## 开发记录

每张功能卡的技术方案与验收记录都在 [`docs/`](docs/)，从 P000 到 P022，
是这个项目真实的开发过程，留作参考。

## 相关项目

- [dsh-workflow-form](https://github.com/W3967/dsh-workflow-form)：把本机 ComfyUI 接进 DeepSeek Harness 的侧栏插件，导入任意 API 格式工作流自动生成参数表单；已收录于 awesome-dsh-plugin 插件市场。

## License

[MIT](LICENSE)
