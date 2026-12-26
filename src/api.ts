// star-canvas 数据层 —— 接口形状与空间版 `@hatch/space-sdk` 完全对齐。
//
// 空间版这个文件是 `createActionClient<typeof Actions>()` 生成的 RPC 代理，
// 类型来自不在交接包内的 `server/src/actions`。Tauri 版在此手写等价的
// 类型与 `api` 对象，**方法名、入参、返回形状一字不变**，
// 因此 App.tsx / ChatDrawer.tsx 除 import 行与 FIELDS 常量外一行不用改。
//
// 形状依据：App.tsx 的 `snapshotOf()`（第 169-206 行）逐字段列出了快照的
// 30 个节点字段；各 mutation 的实参形状取自调用点。注释里标了出处行号。
//
// 数据层实现分阶段替换：
//   P000（当前）：createMockApi()  内存 + localStorage，只为把 UI 原样跑起来
//   P002        ：createTauriApi() invoke 到 Rust SQLite，本文件只换实现
// 数据层实现：
//   P000–P002：createMockApi()（内存 + localStorage，只为跑 UI）
//   P003 起  ：createTauriApi() —— 真实 invoke 到 Rust SQLite，杀进程重开数据都在
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { bytesToBase64 } from "./lib/compat";
import { setPresetAssetUrls } from "./presets";

export type NodeStatus = "baseline" | "candidate" | "final" | "discarded";
export type NodeKind = "image" | "text" | "video" | "task";
export type EdgeLabel =
  | "参考"
  | "变体"
  | "重绘"
  | "放大"
  | "差分"
  | "定稿自"
  | "锁定"
  /** P012c：卡片加号建出来的下游节点 = 上游的产物喂给它，不是软性「参考」 */
  | "生成自";
export type ChecklistMark = "pass" | "fail" | "na";
export type Checklist = Record<string, ChecklistMark>;
export type WakeState = "notified" | "queued";
export type TaskStatus =
  | "pending"
  | "generating"
  | "completed"
  | "failed"
  | "cancelled";
export type MediaType = "image" | "video";
export type DurationTier = "short" | "medium" | "long";
export type GenMode = "chat" | "image" | "video";

/**
 * 画布节点。30 个持久化字段（= Snapshot 形状）+ 3 个运行时派生的 URL。
 * URL 三兄弟不入快照、不入库，由数据层按媒体目录现算。
 */
export interface CanvasNode {
  id: string;
  kind: NodeKind;
  title: string;
  body: string;
  status: NodeStatus | null;
  x: number;
  y: number;
  w: number;
  h: number;
  z: number;
  presetKey: string | null;
  imageBlobKey: string | null;
  thumbBlobKey: string | null;
  origFilename: string | null;
  mime: string | null;
  naturalW: number | null;
  naturalH: number | null;
  groupId: string | null;
  stackId: string | null;
  stackOrder: number;
  locked: boolean;
  pinColor: string | null;
  taskId: string | null;
  prompt: string | null;
  ratio: string | null;
  refNodeIds: string[];
  checklist: Checklist | null;
  durationSec: number | null;
  posterBlobKey: string | null;
  generatedAt: number | null;
  // --- 运行时派生（不入库、不入快照）---
  thumbUrl: string | null;
  originalUrl: string | null;
  posterUrl: string | null;
}

export interface CanvasEdge {
  id: string;
  fromId: string;
  toId: string;
  label: EdgeLabel;
}

export interface CanvasGroup {
  id: string;
  title: string;
  color: string;
  x: number;
  y: number;
  w: number;
  h: number;
  items: string[];
}

export interface Board {
  nodes: CanvasNode[];
  edges: CanvasEdge[];
  groups: CanvasGroup[];
}

/** 快照节点：CanvasNode 去掉三个运行时 URL（见 App.tsx snapshotOf）。 */
export type SnapshotNode = Omit<
  CanvasNode,
  "thumbUrl" | "originalUrl" | "posterUrl"
>;

export interface Snapshot {
  nodes: SnapshotNode[];
  edges: CanvasEdge[];
  groups: CanvasGroup[];
}

export interface ChatMessage {
  id: string;
  role: "user" | "assistant";
  body: string;
  createdAt: number;
  refNodeIds: string[];
  resultNodeIds: string[];
  taskId: string | null;
}

export interface GenTask {
  id: string;
  taskNodeId: string | null;
  status: TaskStatus;
  wakeState: WakeState;
  mediaType: MediaType;
  ratio: string;
  durationTier: DurationTier | null;
  count: number;
  refNodeIds: string[];
  resultNodeIds: string[];
  error: string | null;
  /** 生图通道：comfy / doubao / doubao-app / kling */
  provider?: string | null;
  /** 创建/更新时间（毫秒）。整组执行按创建时间排队。 */
  createdAt: number;
  updatedAt: number;
}

export interface Conversation {
  messages: ChatMessage[];
  tasks: GenTask[];
}

// --- 各方法入参（形状取自 App.tsx / ChatDrawer.tsx 调用点）------------------

export interface BoardMeta {
  id: string;
  title: string;
  createdAt: number;
  updatedAt: number;
  archived: boolean;
}

/** P026：单板导出结果。 */
export interface BoardArchiveInfo {
  path: string;
  bytes: number;
  boardId: string;
  fileCount: number;
}

export interface UpdateNodeArgs {
  boardId: string;
  id: string;
  title?: string;
  body?: string;
  status?: NodeStatus;
  locked?: boolean;
  pinColor?: string | null;
  checklist?: Checklist | null;
}

export interface GeometryItem {
  id: string;
  x: number;
  y: number;
  w: number;
  h: number;
  z?: number;
}

export interface CreateTextNodeArgs {
  boardId: string;
  title: string;
  body: string;
  x: number;
  y: number;
  w: number;
  h: number;
  connectFromIds: string[];
}

/** App.tsx:2222 —— 上传图片节点，字节经 base64 交给数据层落媒体。 */
export interface CreateImageNodeArgs {
  boardId: string;
  title: string;
  filename: string;
  mime: string;
  naturalW: number;
  naturalH: number;
  x: number;
  y: number;
  w: number;
  h: number;
  originalBase64: string;
  thumbBase64?: string;
  thumbMime?: string;
  connectFromIds: string[];
}

/** App.tsx:2185 —— 上传视频节点，附带海报帧。 */
export interface CreateVideoNodeArgs {
  boardId: string;
  title: string;
  filename: string;
  mime: string;
  naturalW: number;
  naturalH: number;
  durationSec?: number;
  x: number;
  y: number;
  w: number;
  h: number;
  originalBase64: string;
  posterBase64?: string;
  posterMime?: string;
  connectFromIds: string[];
}

/** App.tsx:3389 */
export interface CreateGroupArgs {
  boardId: string;
  title: string;
  nodeIds: string[];
  x: number;
  y: number;
  w: number;
  h: number;
  color: string;
}

/** App.tsx:3400 */
export interface UpdateGroupArgs {
  boardId: string;
  id: string;
  title?: string;
  color?: string;
  x?: number;
  y?: number;
  w?: number;
  h?: number;
}

/** App.tsx:2102 / LayoutResult（第 879-881 行） */
export interface ApplyLayoutArgs {
  boardId: string;
  nodeUpdates: {
    id: string;
    x: number;
    y: number;
    w: number;
    h: number;
    groupId: string | null;
  }[];
  groupUpserts: {
    id: string;
    title: string;
    x: number;
    y: number;
    w: number;
    h: number;
    color: string;
  }[];
  groupDeletes: string[];
}

/** App.tsx:2050 / 2084 */
export interface UpdateStackArgs {
  boardId: string;
  assignments: {
    id: string;
    stackId: string | null;
    stackOrder: number;
    x: number;
    y: number;
  }[];
}

/** ChatDrawer.tsx:173 */
export interface SendMessageArgs {
  boardId: string;
  body: string;
  refNodeIds: string[];
  mode: GenMode;
  ratio: string;
  count: number;
  durationTier: DurationTier;
  wake: boolean;
  /** 生图通道：comfy（默认）/ doubao / doubao-app / kling。视频：doubao / kling。 */
  channel?: string;
  /**
   * P012c：从哪张卡片发起的。给了就把任务节点落在这张卡片右侧 +80px
   * （卡片加号生成走这条），不给就维持原来的行为（对话抽屉发起）。
   */
  anchorNodeId?: string;
  /**
   * P016B P0-3：任务节点直接落在画布的这个世界坐标（从节点手柄拖到空白处生成）。
   * 优先于 anchorNodeId 的「右侧 +80」，两者可以同时给：位置用这个，连线标签仍按锚点算。
   */
  anchorWorld?: { x: number; y: number };
}

export interface SendMessageResult {
  taskNodeId: string | null;
  wakeState: WakeState;
  /** 对话模式已经写入助手回复。图片/视频没有这个字段，仍是排队。 */
  replied?: boolean;
}

export interface StarCanvasApi {
  listBoards(args: Record<string, never>): Promise<BoardMeta[]>;
  ensureDefaultBoard(args: Record<string, never>): Promise<BoardMeta>;
  createBoard(args: { title: string }): Promise<BoardMeta>;
  renameBoard(args: { boardId: string; title: string }): Promise<{ ok: true }>;
  deleteBoard(args: { boardId: string }): Promise<{ ok: true }>;
  /** P026：复制一块画布，返回新板。默认标题是「原名 副本」。 */
  duplicateBoard(args: { boardId: string; title?: string }): Promise<BoardMeta>;
  /** P026：把单板导出到 dest（保存框由前端先弹）。 */
  exportBoard(args: { boardId: string; dest: string }): Promise<BoardArchiveInfo>;
  /** P026：从单板归档导入，永远新建画布。 */
  importBoard(args: { src: string }): Promise<BoardMeta>;
  /** 弹出设定集文件框。取消返回 null，Promise 总会结束。 */
  pickPresetZip(args: Record<string, never>): Promise<string | null>;
  getBoard(args: { boardId: string }): Promise<Board>;
  getConversation(args: { boardId: string }): Promise<Conversation>;
  updateNode(args: UpdateNodeArgs): Promise<{ ok: true }>;
  updateGeometry(args: { boardId: string; items: GeometryItem[] }): Promise<{ ok: true }>;
  deleteNodes(args: { boardId: string; ids: string[] }): Promise<{ ok: true }>;
  duplicateNodes(args: {
    boardId: string;
    ids: string[];
    dx: number;
    dy: number;
  }): Promise<{ ids: string[] }>;
  createEdge(args: {
    boardId: string;
    fromId: string;
    toId: string;
    label: EdgeLabel;
  }): Promise<{ id: string; created: boolean }>;
  updateEdge(args: { boardId: string; id: string; label: EdgeLabel }): Promise<{ ok: true }>;
  deleteEdge(args: { boardId: string; id: string }): Promise<{ ok: true }>;
  createTextNode(args: CreateTextNodeArgs): Promise<{ id: string }>;
  createImageNode(args: CreateImageNodeArgs): Promise<{ id: string }>;
  createVideoNode(args: CreateVideoNodeArgs): Promise<{ id: string }>;
  createGroup(args: CreateGroupArgs): Promise<{ id: string }>;
  updateGroup(args: UpdateGroupArgs): Promise<{ ok: true }>;
  deleteGroup(args: { boardId: string; id: string }): Promise<{ ok: true }>;
  applyLayout(args: ApplyLayoutArgs): Promise<{ ok: true }>;
  updateStack(args: UpdateStackArgs): Promise<{ ok: true }>;
  restoreBoard(args: { boardId: string; snapshot: Snapshot }): Promise<{ ok: true }>;
  /**
   * 没传 zipBase64 时弹出系统文件框，把设定集导入 boardId 这块板。
   * 传了 zipBase64 就不再弹框（新建预置板已经选过文件）。
   */
  seedPreset(args: { boardId: string; zipBase64?: string }): Promise<{ ok: true }>;
  sendMessage(args: SendMessageArgs): Promise<SendMessageResult>;
  cancelTask(args: { boardId: string; taskId: string }): Promise<{ ok: true }>;
  retryTask(args: { boardId: string; taskId: string; wake: boolean }): Promise<{
    wakeState: WakeState;
  }>;

  // --- P008：设置与用量 -----------------------------------------------------
  getSettings(): Promise<AppSettings>;
  saveSettings(settings: AppSettings): Promise<{ ok: true }>;
  usageStats(days?: number): Promise<UsageStats>;
  setDeepseekKey(key: string): Promise<{ ok: true }>;
  deepseekKeyConfigured(): Promise<boolean>;
  /** P015-③：把一句话扩写成完整的绘图提示词 */
  enhancePrompt(brief: string): Promise<string>;
  setArkKey(key: string): Promise<{ ok: true }>;
  arkKeyConfigured(): Promise<boolean>;
  /** P027：写入可灵 AK+SK（只写不读）。 */
  setKlingKeys(accessKey: string, secretKey: string): Promise<{ ok: true }>;
  klingKeysStatus(): Promise<KlingKeyStatus>;
  clearKlingKeys(): Promise<{ ok: true }>;
  /** P016B P2：生图通道现在能不能用（探测本机 ComfyUI / 方舟密钥 / 可灵密钥 / 豆包客户端） */
  channelStatus(args: Record<string, never>): Promise<ChannelStatus>;
  /** P009c：把节点原图复制到指定路径（保存框由前端先弹）。 */
  saveOriginalTo(args: { boardId: string; nodeId: string; dest: string }): Promise<{ ok: true }>;

  // --- P012b：资产库 -------------------------------------------------------
  /** 资产库列表：一张图一条，独立于任何画布。 */
  listAssets(args: Record<string, never>): Promise<Asset[]>;
  /** 导入一张图进资产库（字节由调用方编码成 base64）。 */
  importAsset(args: {
    title: string;
    filename: string;
    mime: string;
    originalBase64: string;
    naturalW?: number;
    naturalH?: number;
  }): Promise<Asset>;
  renameAsset(args: { id: string; title: string }): Promise<{ ok: true }>;
  setAssetTags(args: { id: string; tags: string[] }): Promise<{ ok: true }>;
  /** P016B P2：设固定分类，空串 = 未分类 */
  setAssetCategory(args: { id: string; category: string }): Promise<{ ok: true }>;
  deleteAsset(args: { id: string }): Promise<{ ok: true }>;
  /** 从资产库拖到画布：复制文件和缩略图，建一个图片节点。 */
  addAssetToBoard(args: {
    boardId: string;
    assetId: string;
    x: number;
    y: number;
    w: number;
    h: number;
    connectFromIds: string[];
  }): Promise<{ id: string }>;

  // --- P016B P1-8：组模板 ---------------------------------------------------
  /** 模板列表：跨画布复用的工作流骨架。 */
  listTemplates(args: Record<string, never>): Promise<Template[]>;
  /** 把一个分组存成模板（节点/连线/相对位置 + 自动取的预览图）。 */
  createTemplate(args: {
    boardId: string;
    groupId: string;
    title: string;
    tags: string[];
    note: string;
  }): Promise<Template>;
  deleteTemplate(args: { templateId: string }): Promise<{ ok: true }>;
  /** 把模板铺到画布：x/y 是模板左上角的世界坐标，返回新节点 id。 */
  applyTemplate(args: {
    boardId: string;
    templateId: string;
    x: number;
    y: number;
  }): Promise<{ ids: string[] }>;

  // --- P017：草稿生成节点 ---------------------------------------------------
  /** 建一个空的生成节点（不排队），上游连线作为参考。 */
  createTaskDraft(args: {
    boardId: string;
    x: number;
    y: number;
    connectFromIds: string[];
    /** P024：image（默认）或 video。视频草稿写词后走 Seedance。 */
    mediaType?: "image" | "video";
  }): Promise<{ id: string }>;
  /** 给草稿节点写词并开跑：入边就是这次参考图（连几根吃几张）。 */
  startTaskFromNode(args: {
    boardId: string;
    nodeId: string;
    prompt: string;
    ratio: string;
    count?: number;
    channel?: string;
    durationTier?: DurationTier;
  }): Promise<{ taskId: string }>;
}

/**
 * 空间版由 SDK 的 createActionClient 推导；这里给等价定义，
 * 组件里的 `ApiResponse<typeof api, "getBoard">` 用法原样可用。
 */
export type ApiResponse<T, K extends keyof T> = T[K] extends (
  ...args: never[]
) => infer R
  ? Awaited<R>
  : never;

// --- Tauri invoke 实现 ------------------------------------------------------
//
// 每次调用都带上发起时的 boardId，不在这里缓存「当前板」。
// 切板之后，已经发出去的请求仍写回原来那块板。

let cachedDataDir: string | null = null;

async function dataDir(): Promise<string> {
  if (cachedDataDir) return cachedDataDir;
  const stats = await invoke<{ dataDir: string }>("data_stats");
  cachedDataDir = stats.dataDir.replace(/\\/g, "/");
  return cachedDataDir;
}

/** blob_key → 可直接给 <img src> 的本地文件 URL（走 Tauri asset 协议）。 */
function blobUrl(dir: string, key: string | null | undefined): string | null {
  if (!key) return null;
  return convertFileSrc(`${dir}/media/${key}`);
}

/**
 * 空画布按钮不带文件参数。这里补一次系统文件框，不改 App.tsx 的 JSX。
 * 取消时返回 null，调用方必须当成失败，不能当成「已经摆好」。
 */
function pickCharacterSheetZip(): Promise<string | null> {
  return new Promise((resolve) => {
    const input = document.createElement("input");
    input.type = "file";
    input.accept = ".zip,application/zip";
    input.multiple = false;
    let settled = false;
    // click() 同一轮里的 focus 不算对话框关掉。下一拍之后的 focus 才是。
    let dialogArmed = false;
    const armTimer = window.setTimeout(() => {
      dialogArmed = true;
    }, 0);

    const finish = (file: File | null) => {
      if (settled) return;
      settled = true;
      window.clearTimeout(armTimer);
      window.removeEventListener("focus", onFocus);
      input.remove();
      if (!file) {
        resolve(null);
        return;
      }
      void file.arrayBuffer().then(
        (buffer) => resolve(bytesToBase64(new Uint8Array(buffer))),
        () => resolve(null),
      );
    };

    // WebView2 取消文件框时不一定派发 cancel。对话框关掉后窗口会重新得到焦点，
    // 稍等一会儿让 change 先到；到了点还没有文件，就当作取消。
    const onFocus = () => {
      if (!dialogArmed) return;
      window.setTimeout(() => {
        if (settled) return;
        finish(input.files?.[0] ?? null);
      }, 400);
    };

    input.addEventListener("change", () => finish(input.files?.[0] ?? null));
    input.addEventListener("cancel", () => finish(null));
    window.addEventListener("focus", onFocus);
    document.body.appendChild(input);
    input.click();
  });
}

/** 把已导入设定集的本地 URL 填回 PRESET_ASSETS，供 nodeThumbUrl / 看大图读取。 */
function hydratePresetAssets(nodes: CanvasNode[]): void {
  const urls: Record<string, { thumbUrl?: string; originalUrl?: string }> = {};
  for (const node of nodes) {
    if (!node.presetKey) continue;
    const thumbUrl = node.thumbUrl ?? undefined;
    const originalUrl = node.originalUrl ?? undefined;
    if (!thumbUrl && !originalUrl) continue;
    urls[node.presetKey] = { thumbUrl, originalUrl };
  }
  if (Object.keys(urls).length > 0) setPresetAssetUrls(urls);
}

/** Rust 返回的节点补上三个运行时 URL 字段（不入库、不入快照）。 */
function decorateNode(raw: Record<string, unknown>, dir: string): CanvasNode {
  const node = raw as unknown as CanvasNode;
  return {
    ...node,
    thumbUrl: blobUrl(dir, node.thumbBlobKey),
    originalUrl: blobUrl(dir, node.imageBlobKey),
    posterUrl: blobUrl(dir, node.posterBlobKey),
  };
}

/** P012b：资产同样是「库里存 blob_key、前端补 URL」。 */
function decorateAsset(raw: Asset, dir: string): Asset {
  return {
    ...raw,
    thumbUrl: blobUrl(dir, raw.thumbKey),
    originalUrl: blobUrl(dir, raw.blobKey),
  };
}

/** P016B P1-8：模板只存预览图的 blob_key，URL 同样在这里补。 */
function decorateTemplate(raw: Template, dir: string): Template {
  return { ...raw, previewUrl: blobUrl(dir, raw.previewKey) };
}

function createTauriApi(): StarCanvasApi {
  return {
    async listBoards() {
      return invoke<BoardMeta[]>("list_boards");
    },

    async ensureDefaultBoard() {
      return invoke<BoardMeta>("ensure_default_board");
    },

    async createBoard(args) {
      return invoke<BoardMeta>("create_board", { title: args.title });
    },

    async renameBoard(args) {
      await invoke("rename_board", { id: args.boardId, title: args.title });
      return { ok: true as const };
    },

    async deleteBoard(args) {
      await invoke("delete_board", { id: args.boardId });
      return { ok: true as const };
    },

    async duplicateBoard(args) {
      return invoke<BoardMeta>("duplicate_board", {
        boardId: args.boardId,
        title: args.title ?? null,
      });
    },

    async exportBoard(args) {
      return invoke<BoardArchiveInfo>("export_board", {
        boardId: args.boardId,
        dest: args.dest,
      });
    },

    async importBoard(args) {
      return invoke<BoardMeta>("import_board", { src: args.src });
    },

    async pickPresetZip() {
      return pickCharacterSheetZip();
    },

    async getBoard(args) {
      const id = args.boardId;
      const dir = await dataDir();
      const data = await invoke<Board & { board?: unknown }>("get_board_data", {
        boardId: id,
      });
      const nodes = (data.nodes ?? []).map((n) =>
        decorateNode(n as unknown as Record<string, unknown>, dir),
      );
      // 带 presetKey 的节点，画面读的是 PRESET_ASSETS 而不是节点自己的 URL
      // （App.tsx nodeThumbUrl）。导入落盘之后、以及下次打开，都从媒体目录回填。
      hydratePresetAssets(nodes);
      return {
        nodes,
        edges: data.edges ?? [],
        groups: data.groups ?? [],
      };
    },

    async getConversation(args) {
      return invoke<Conversation>("get_conversation", { boardId: args.boardId });
    },

    async updateNode(args: UpdateNodeArgs) {
      const { boardId, id, ...patch } = args;
      await invoke("update_node", { boardId, id, patch });
      return { ok: true as const };
    },

    async updateGeometry(args: { boardId: string; items: GeometryItem[] }) {
      await invoke("update_geometry", { boardId: args.boardId, items: args.items });
      return { ok: true as const };
    },

    async deleteNodes(args: { boardId: string; ids: string[] }) {
      await invoke("delete_nodes", { boardId: args.boardId, ids: args.ids });
      return { ok: true as const };
    },

    async duplicateNodes(args: { boardId: string; ids: string[]; dx: number; dy: number }) {
      const ids = await invoke<string[]>("duplicate_nodes", {
        boardId: args.boardId,
        ids: args.ids,
        dx: args.dx,
        dy: args.dy,
      });
      return { ids };
    },

    async createEdge(args: { boardId: string; fromId: string; toId: string; label: EdgeLabel }) {
      return invoke<{ id: string; created: boolean }>("create_edge", {
        boardId: args.boardId,
        fromId: args.fromId,
        toId: args.toId,
        label: args.label,
      });
    },

    async updateEdge(args: { boardId: string; id: string; label: EdgeLabel }) {
      await invoke("update_edge", { id: args.id, label: args.label });
      return { ok: true as const };
    },

    async deleteEdge(args: { boardId: string; id: string }) {
      await invoke("delete_edge", { id: args.id });
      return { ok: true as const };
    },

    async createTextNode(args: CreateTextNodeArgs) {
      const id = await invoke<string>("create_text_node", {
        boardId: args.boardId,
        title: args.title,
        body: args.body,
        x: args.x,
        y: args.y,
        w: args.w,
        h: args.h,
        connectFromIds: args.connectFromIds,
      });
      return { id };
    },

    async createImageNode(args: CreateImageNodeArgs) {
      const id = await invoke<string>("create_image_node", {
        boardId: args.boardId,
        title: args.title,
        filename: args.filename,
        mime: args.mime,
        naturalW: args.naturalW,
        naturalH: args.naturalH,
        x: args.x,
        y: args.y,
        w: args.w,
        h: args.h,
        originalBase64: args.originalBase64,
        thumbBase64: args.thumbBase64,
        connectFromIds: args.connectFromIds,
      });
      return { id };
    },

    async createVideoNode(args: CreateVideoNodeArgs) {
      const id = await invoke<string>("create_video_node", {
        boardId: args.boardId,
        title: args.title,
        filename: args.filename,
        mime: args.mime,
        naturalW: args.naturalW,
        naturalH: args.naturalH,
        durationSec: args.durationSec,
        x: args.x,
        y: args.y,
        w: args.w,
        h: args.h,
        originalBase64: args.originalBase64,
        posterBase64: args.posterBase64,
        posterMime: args.posterMime,
        connectFromIds: args.connectFromIds,
      });
      return { id };
    },

    async createGroup(args: CreateGroupArgs) {
      const id = await invoke<string>("create_group", {
        boardId: args.boardId,
        title: args.title,
        color: args.color,
        x: args.x,
        y: args.y,
        w: args.w,
        h: args.h,
        nodeIds: args.nodeIds,
      });
      return { id };
    },

    async updateGroup(args: UpdateGroupArgs) {
      const { boardId, id, ...patch } = args;
      await invoke("update_group", { boardId, id, patch });
      return { ok: true as const };
    },

    async deleteGroup(args: { boardId: string; id: string }) {
      await invoke("delete_group", { boardId: args.boardId, id: args.id });
      return { ok: true as const };
    },

    async applyLayout(args: ApplyLayoutArgs) {
      const { boardId, ...layout } = args;
      await invoke("apply_layout", { boardId, args: layout });
      return { ok: true as const };
    },

    async updateStack(args: UpdateStackArgs) {
      const { boardId, ...stack } = args;
      await invoke("update_stack", { boardId, args: stack });
      return { ok: true as const };
    },

    async restoreBoard(args: { boardId: string; snapshot: Snapshot }) {
      await invoke("restore_board", { boardId: args.boardId, snapshot: args.snapshot });
      return { ok: true as const };
    },

    async seedPreset(args: { boardId: string; zipBase64?: string }) {
      // 空画布按钮不传 zip：这里弹系统文件框。新建预置板已经选过文件，把字节直接传进来。
      // 取消或压缩包不合法都抛错，不假装已经摆好。
      const zipBase64 = args.zipBase64 ?? (await pickCharacterSheetZip());
      if (!zipBase64) {
        throw new Error("没有选择设定集压缩包");
      }
      try {
        await invoke("seed_preset", { boardId: args.boardId, zipBase64 });
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        throw new Error(message);
      }
      return { ok: true as const };
    },

    async sendMessage(args: SendMessageArgs) {
      return invoke<SendMessageResult>("send_message", {
        boardId: args.boardId,
        body: args.body,
        refNodeIds: args.refNodeIds,
        mode: args.mode,
        ratio: args.ratio,
        count: args.count,
        durationTier: args.durationTier,
        wake: args.wake,
        channel: args.channel ?? "comfy",
        anchorNodeId: args.anchorNodeId ?? null,
        anchorWorldX: args.anchorWorld?.x ?? null,
        anchorWorldY: args.anchorWorld?.y ?? null,
      });
    },

    async cancelTask(args: { boardId: string; taskId: string }) {
      await invoke("cancel_task", { taskId: args.taskId, boardId: args.boardId });
      return { ok: true as const };
    },

    async retryTask(args: { boardId: string; taskId: string; wake: boolean }) {
      return invoke<{ wakeState: WakeState }>("retry_task", {
        taskId: args.taskId,
        boardId: args.boardId,
      });
    },

    // --- P008：设置与用量 ---------------------------------------------------

    async getSettings() {
      return invoke<AppSettings>("get_settings", {});
    },

    async saveSettings(settings: AppSettings) {
      await invoke("save_settings", { settings });
      return { ok: true as const };
    },

    async usageStats(days?: number) {
      return invoke<UsageStats>("usage_stats", { days: days ?? 30 });
    },

    async setDeepseekKey(key: string) {
      await invoke("set_deepseek_key", { key });
      return { ok: true as const };
    },

    async deepseekKeyConfigured() {
      return invoke<boolean>("deepseek_key_configured", {});
    },

    async enhancePrompt(brief: string) {
      return invoke<string>("enhance_prompt", { brief });
    },

    async setArkKey(key: string) {
      await invoke("set_ark_key", { key });
      return { ok: true as const };
    },

    async arkKeyConfigured() {
      return invoke<boolean>("ark_key_configured", {});
    },

    async setKlingKeys(accessKey: string, secretKey: string) {
      await invoke("set_kling_keys", { accessKey, secretKey });
      return { ok: true as const };
    },

    async klingKeysStatus() {
      return invoke<KlingKeyStatus>("kling_keys_status", {});
    },

    async clearKlingKeys() {
      await invoke("clear_kling_keys", {});
      return { ok: true as const };
    },

    // P016B P2：通道可用性探测（会真去连 ComfyUI / 豆包客户端，别在渲染里反复调）
    async channelStatus() {
      return invoke<ChannelStatus>("channel_status");
    },

    /** P009c：把节点原图复制到指定路径（保存框由前端先弹）。 */
    async saveOriginalTo(args: { boardId: string; nodeId: string; dest: string }) {
      await invoke("save_original_to", args);
      return { ok: true as const };
    },

    // --- P012b：资产库 -------------------------------------------------------

    async listAssets() {
      const dir = await dataDir();
      const rows = await invoke<Asset[]>("list_assets");
      return rows.map((asset) => decorateAsset(asset, dir));
    },

    async importAsset(args) {
      const dir = await dataDir();
      const asset = await invoke<Asset>("import_asset", {
        title: args.title,
        filename: args.filename,
        mime: args.mime,
        originalBase64: args.originalBase64,
        naturalW: args.naturalW ?? null,
        naturalH: args.naturalH ?? null,
      });
      return decorateAsset(asset, dir);
    },

    async renameAsset(args) {
      await invoke("rename_asset", { id: args.id, title: args.title });
      return { ok: true as const };
    },

    async setAssetTags(args) {
      await invoke("set_asset_tags", { id: args.id, tags: args.tags });
      return { ok: true as const };
    },

    async setAssetCategory(args) {
      await invoke("set_asset_category", { id: args.id, category: args.category });
      return { ok: true as const };
    },

    async deleteAsset(args) {
      await invoke("delete_asset", { id: args.id });
      return { ok: true as const };
    },

    async addAssetToBoard(args) {
      const id = await invoke<string>("add_asset_to_board", {
        boardId: args.boardId,
        assetId: args.assetId,
        x: args.x,
        y: args.y,
        w: args.w,
        h: args.h,
        connectFromIds: args.connectFromIds,
      });
      return { id };
    },

    // --- P016B P1-8：组模板 -------------------------------------------------

    async listTemplates() {
      const dir = await dataDir();
      const rows = await invoke<Template[]>("list_templates");
      return rows.map((template) => decorateTemplate(template, dir));
    },

    async createTemplate(args) {
      const dir = await dataDir();
      const template = await invoke<Template>("create_template", {
        boardId: args.boardId,
        groupId: args.groupId,
        title: args.title,
        tags: args.tags,
        note: args.note,
      });
      return decorateTemplate(template, dir);
    },

    async deleteTemplate(args) {
      await invoke("delete_template", { templateId: args.templateId });
      return { ok: true as const };
    },

    async applyTemplate(args) {
      const ids = await invoke<string[]>("apply_template", {
        boardId: args.boardId,
        templateId: args.templateId,
        x: args.x,
        y: args.y,
      });
      return { ids };
    },

    // --- P017：草稿生成节点 -------------------------------------------------

    async createTaskDraft(args) {
      return invoke<{ id: string }>("create_task_draft", {
        boardId: args.boardId,
        x: args.x,
        y: args.y,
        connectFromIds: args.connectFromIds,
        mediaType: args.mediaType ?? "image",
      });
    },

    async startTaskFromNode(args) {
      return invoke<{ taskId: string }>("start_task_from_node", {
        boardId: args.boardId,
        nodeId: args.nodeId,
        prompt: args.prompt,
        ratio: args.ratio,
        count: args.count ?? 1,
        channel: args.channel ?? "comfy",
        durationTier: args.durationTier ?? null,
      });
    },
  };
}

/** P012b：资产库的一张图。独立于任何画布，拖到画布时是复制不是引用。 */
export interface Asset {
  id: string;
  title: string;
  /** 相对 media 目录：`_assets/<id>.<ext>` */
  blobKey: string;
  /** 缩略图相对路径；生成失败时为 null（前端退回原图） */
  thumbKey: string | null;
  mime: string;
  naturalW: number | null;
  naturalH: number | null;
  tags: string[];
  /** P016B P2：固定分类（角色/场景/道具/风格/音效）；空串 = 未分类 */
  category: string;
  createdAt: number;
  /** 运行时由 decorateAsset 补上，不入库 */
  thumbUrl?: string | null;
  originalUrl?: string | null;
}

/** P016B P1-8：组模板 —— 存的是工作流骨架（节点/连线/相对位置），不存图片字节。 */
export interface Template {
  id: string;
  title: string;
  tags: string[];
  note: string;
  /** 预览图相对路径（media/ 下）；存模板时组里没图就是 null */
  previewKey: string | null;
  /** 结构快照，前端只读不解释（由 Rust 侧 templates.rs 生成和使用） */
  payload: unknown;
  createdAt: number;
  /** 模板里有多少个节点 */
  nodeCount: number;
  /** 运行时由 decorateTemplate 补上，不入库 */
  previewUrl?: string | null;
}

/** P016B P2：三条生图通道的可用性快照。 */
export interface ChannelStatus {
  /** 本机 ComfyUI 是否在跑（/system_stats 探活） */
  comfy: boolean;
  /** 火山方舟密钥是否已配置 */
  ark: boolean;
  /** 可灵 AK+SK 是否已配置 */
  kling: boolean;
  /** 豆包电脑版客户端的状态 */
  doubaoApp: {
    port: number;
    running: boolean;
    chatPage: boolean;
    exe: string | null;
  };
}

/** P008：设置在 settings.json 里，密钥不在这里。 */
export interface AppSettings {
  defaultChannel: string;
  dailyBudget: number;
  /** P012a：左侧边栏是否收起。false = 展开（默认）。 */
  sidebarCollapsed: boolean;
  /** P024：Seedance 视频模型 ID。空则用环境变量或内置默认值。 */
  arkVideoModel?: string | null;
  /** P027：可灵 API 基址。空则用环境变量或北京默认。 */
  klingBaseUrl?: string | null;
  /** P027：可灵生图模型。 */
  klingImageModel?: string | null;
  /** P027：可灵视频模型。 */
  klingVideoModel?: string | null;
  /** P027：可灵视频模式 std / pro。 */
  klingVideoMode?: string | null;
}

/** P027：可灵密钥状态。只回配置与掩码，不回明文。 */
export interface KlingKeyStatus {
  configured: boolean;
  accessKeyHint: string | null;
}

export interface UsageDay {
  date: string;
  tasks: number;
  images: number;
  completed: number;
  failed: number;
  cost: number;
  providers: string[];
}

export interface UsageProvider {
  provider: string;
  tasks: number;
  images: number;
  cost: number;
}

export interface UsageStats {
  days: UsageDay[];
  byProvider: UsageProvider[];
  totalTasks: number;
  totalImages: number;
  totalCost: number;
  todayCost: number;
  todayImages: number;
  dailyBudget: number;
}

export const api: StarCanvasApi = createTauriApi();

/** 调试用：清掉缓存的数据目录。板 id 不缓存在这里。 */
export function resetApiCache(): void {
  cachedDataDir = null;
}
