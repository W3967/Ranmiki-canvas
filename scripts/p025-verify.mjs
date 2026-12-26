// P025 验收：MCP 缩略图自动生成 + 分组读写
//
// 走真 stdio 握手。用临时目录里的独立 SQLite，不碰用户真实画布。
// 跑法：node scripts/p025-verify.mjs
import { spawn } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { DatabaseSync } from "node:sqlite";
import { encodePngRgba, readWebpSize } from "../mcp/thumb.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const SERVER = join(ROOT, "mcp", "star-canvas-mcp.mjs");
const WORK = mkdtempSync(join(tmpdir(), "p025-"));
const DATA_DIR = join(WORK, "data");
const DB_PATH = join(DATA_DIR, "star-canvas.sqlite3");
const BOARD_A = "board-a";
const BOARD_B = "board-b";

mkdirSync(DATA_DIR, { recursive: true });

const results = [];
function check(name, ok, detail) {
  results.push({ name, ok: Boolean(ok), detail });
  console.log(`${ok ? "PASS" : "FAIL"}  ${name}${detail === undefined ? "" : `  → ${detail}`}`);
}

function solidRgba(w, h, r, g, b, a = 255) {
  const rgba = Buffer.alloc(w * h * 4);
  for (let i = 0; i < w * h; i += 1) {
    rgba[i * 4] = r;
    rgba[i * 4 + 1] = g;
    rgba[i * 4 + 2] = b;
    rgba[i * 4 + 3] = a;
  }
  return rgba;
}

function writePng(path, w, h, color) {
  writeFileSync(path, encodePngRgba(w, h, solidRgba(w, h, ...color)));
}

// 32×24 基线 JPEG（Lavc），不依赖本机 ffmpeg。
const TINY_JPEG = Buffer.from(
  "/9j/4AAQSkZJRgABAgAAAQABAAD//gAQTGF2YzYwLjMxLjEwMgD/2wBDAAgGBgcGBwgICAgICAkJCQoKCgkJCQkKCgoKCgoMDAwKCgoKCgoKDAwMDA0ODQ0NDA0ODg8PDxISEREVFRUZGR//xABNAAEBAAAAAAAAAAAAAAAAAAAABwEBAQEAAAAAAAAAAAAAAAAAAAUHEAEAAAAAAAAAAAAAAAAAAAAAEQEAAAAAAAAAAAAAAAAAAAAA/8AAEQgAGAAgAwEiAAIRAAMRAP/aAAwDAQACEQMRAD8AjgDf0sAAAAAB/9k=",
  "base64",
);

// 1×1 GIF89a：MCP 白名单放行，但缩略图解码器不解 GIF，应按 P021 退回 NULL。
const TINY_GIF = Buffer.from(
  "R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==",
  "base64",
);

function initDb() {
  const db = new DatabaseSync(DB_PATH);
  db.exec("PRAGMA journal_mode = WAL");
  db.exec("PRAGMA foreign_keys = ON");
  db.exec(`
    CREATE TABLE boards (
      id TEXT PRIMARY KEY, title TEXT NOT NULL, created_at INTEGER NOT NULL,
      updated_at INTEGER NOT NULL, archived INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE nodes (
      id TEXT PRIMARY KEY,
      board_id TEXT NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
      kind TEXT NOT NULL, title TEXT NOT NULL, body TEXT NOT NULL DEFAULT '',
      status TEXT, x REAL NOT NULL, y REAL NOT NULL, w REAL NOT NULL, h REAL NOT NULL,
      z INTEGER NOT NULL, preset_key TEXT, image_blob_key TEXT, thumb_blob_key TEXT,
      orig_filename TEXT, mime TEXT, natural_w INTEGER, natural_h INTEGER, group_id TEXT,
      stack_id TEXT, stack_order INTEGER NOT NULL DEFAULT 0, locked INTEGER NOT NULL DEFAULT 0,
      pin_color TEXT, task_id TEXT, prompt TEXT, ratio TEXT,
      ref_node_ids TEXT NOT NULL DEFAULT '[]', checklist TEXT, duration_sec REAL,
      poster_blob_key TEXT, generated_at INTEGER
    );
    CREATE TABLE edges (
      id TEXT PRIMARY KEY, board_id TEXT NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
      from_id TEXT NOT NULL, to_id TEXT NOT NULL, label TEXT NOT NULL
    );
    CREATE TABLE groups (
      id TEXT PRIMARY KEY, board_id TEXT NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
      title TEXT NOT NULL, color TEXT NOT NULL, x REAL NOT NULL, y REAL NOT NULL,
      w REAL NOT NULL, h REAL NOT NULL, items TEXT NOT NULL DEFAULT '[]'
    );
    CREATE TABLE tasks (
      id TEXT PRIMARY KEY, board_id TEXT NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
      task_node_id TEXT, status TEXT NOT NULL, wake_state TEXT NOT NULL, media_type TEXT NOT NULL,
      ratio TEXT, duration_tier TEXT, count INTEGER NOT NULL DEFAULT 1,
      ref_node_ids TEXT NOT NULL DEFAULT '[]', result_node_ids TEXT NOT NULL DEFAULT '[]',
      error TEXT, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
      provider TEXT, estimated_cost REAL, actual_cost REAL, confirmed INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE messages (
      id TEXT PRIMARY KEY, board_id TEXT NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
      role TEXT NOT NULL, body TEXT NOT NULL, created_at INTEGER NOT NULL,
      ref_node_ids TEXT NOT NULL DEFAULT '[]', result_node_ids TEXT NOT NULL DEFAULT '[]',
      task_id TEXT
    );
  `);
  const now = Date.now();
  db.prepare(
    "INSERT INTO boards (id, title, created_at, updated_at, archived) VALUES (?,?,?,?,0)",
  ).run(BOARD_A, "板 A", now, now);
  db.prepare(
    "INSERT INTO boards (id, title, created_at, updated_at, archived) VALUES (?,?,?,?,0)",
  ).run(BOARD_B, "板 B", now, now - 1000);
  const insertNode = db.prepare(
    `INSERT INTO nodes (id, board_id, kind, title, body, status, x, y, w, h, z, ref_node_ids)
     VALUES (?, ?, 'text', ?, '', 'candidate', ?, ?, ?, ?, ?, '[]')`,
  );
  insertNode.run("n-a1", BOARD_A, "A1", 100, 80, 200, 120, 1);
  insertNode.run("n-a2", BOARD_A, "A2", 360, 90, 180, 140, 2);
  insertNode.run("n-a3", BOARD_A, "A3", 40, 400, 160, 100, 3);
  insertNode.run("n-b1", BOARD_B, "B1", 10, 10, 100, 80, 1);
  db.close();
}

function withReadDb(fn) {
  const db = new DatabaseSync(DB_PATH, { readOnly: true });
  try {
    return fn(db);
  } finally {
    db.close();
  }
}

function listMediaFiles() {
  const root = join(DATA_DIR, "media");
  if (!existsSync(root)) return [];
  const out = [];
  const walk = (dir) => {
    for (const name of readdirSync(dir)) {
      const p = join(dir, name);
      if (statSync(p).isDirectory()) walk(p);
      else out.push(p);
    }
  };
  walk(root);
  return out;
}

initDb();

const proc = spawn(process.execPath, [SERVER], {
  stdio: ["pipe", "pipe", "pipe"],
  env: { ...process.env, STAR_CANVAS_DB: DB_PATH },
});

let buffer = "";
const pending = new Map();
proc.stdout.on("data", (chunk) => {
  buffer += chunk.toString("utf8");
  let idx;
  while ((idx = buffer.indexOf("\n")) >= 0) {
    const line = buffer.slice(0, idx).trim();
    buffer = buffer.slice(idx + 1);
    if (!line) continue;
    let msg;
    try {
      msg = JSON.parse(line);
    } catch {
      continue;
    }
    if (msg.id !== undefined && pending.has(msg.id)) {
      const p = pending.get(msg.id);
      pending.delete(msg.id);
      p.resolve(msg);
    }
  }
});
proc.stderr.on("data", (d) => process.stderr.write(`[server] ${d}`));

let nextId = 1;
function request(method, params) {
  const id = nextId++;
  return new Promise((resolve, reject) => {
    pending.set(id, { resolve, reject });
    proc.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`);
    setTimeout(() => {
      if (pending.has(id)) {
        pending.delete(id);
        reject(new Error(`timeout: ${method}`));
      }
    }, 30000);
  });
}
function notify(method, params) {
  proc.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", method, params })}\n`);
}
async function call(name, args) {
  const r = await request("tools/call", { name, arguments: args });
  const text = r.result?.content?.[0]?.text ?? "";
  let value = null;
  try {
    value = JSON.parse(text);
  } catch {
    // 错误分支是「错误：...」
  }
  return { isError: Boolean(r.result?.isError), raw: text, value };
}

const pngSmall = join(WORK, "small.png");
const pngBig = join(WORK, "big.png");
const jpgSmall = join(WORK, "small.jpg");
const gifPath = join(WORK, "tiny.gif");
const badPng = join(WORK, "broken.png");
writePng(pngSmall, 64, 48, [200, 40, 80]);
writePng(pngBig, 1600, 1200, [10, 180, 90]);
writeFileSync(jpgSmall, TINY_JPEG);
writeFileSync(gifPath, TINY_GIF);
writeFileSync(badPng, Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), Buffer.from("not-a-png")]));

try {
  await request("initialize", {
    protocolVersion: "2024-11-05",
    capabilities: {},
    clientInfo: { name: "p025-verify", version: "0" },
  });
  notify("notifications/initialized", {});

  const tools = (await request("tools/list", {})).result.tools;
  const names = tools.map((t) => t.name);
  const legacy = [
    "list_boards",
    "get_board",
    "create_text_node",
    "add_image_node",
    "update_node",
    "create_edge",
    "delete_node",
    "get_usage",
  ];
  check("旧工具一个不少", legacy.every((n) => names.includes(n)), names.join(","));
  check("新增 create_group / update_group / delete_group", ["create_group", "update_group", "delete_group"].every((n) => names.includes(n)));
  const addSchema = tools.find((t) => t.name === "add_image_node")?.inputSchema;
  check(
    "add_image_node 必填项仍是 boardId / filePath",
    JSON.stringify(addSchema?.required) === JSON.stringify(["boardId", "filePath"]),
    JSON.stringify(addSchema?.required),
  );

  const boards = (await call("list_boards", {})).value ?? [];
  check("list_boards 看到两块板", boards.length === 2, String(boards.length));

  const board = (await call("get_board", { boardId: BOARD_A })).value;
  check("get_board 仍返回 nodes/edges/groups/tasks", Boolean(board?.nodes && board?.edges && board?.groups && board?.tasks));
  check("get_board 初始 3 个节点", board?.nodes?.length === 3, String(board?.nodes?.length));

  // --- 1) PNG / JPEG 缩略图 ---
  const addedPng = await call("add_image_node", {
    boardId: BOARD_A,
    filePath: pngSmall,
    title: "小 PNG",
  });
  check("PNG add_image_node 成功", !addedPng.isError, addedPng.raw.slice(0, 80));
  const pngNode = addedPng.value?.nodeId;
  const pngThumbKey = `${BOARD_A}/thumb/${pngNode}.webp`;
  const pngThumbPath = join(DATA_DIR, "media", BOARD_A, "thumb", `${pngNode}.webp`);
  const pngOrigPath = join(DATA_DIR, "media", BOARD_A, `${pngNode}.png`);
  check("PNG 原图落盘", existsSync(pngOrigPath), pngOrigPath);
  check("PNG 缩略图落盘", existsSync(pngThumbPath), pngThumbPath);
  const pngRow = withReadDb((db) => db.prepare("SELECT * FROM nodes WHERE id=?").get(pngNode));
  check("PNG thumb_blob_key 对齐 media.rs", pngRow?.thumb_blob_key === pngThumbKey, pngRow?.thumb_blob_key);
  const pngThumbBytes = existsSync(pngThumbPath) ? readFileSync(pngThumbPath) : Buffer.alloc(0);
  const pngThumbSize = readWebpSize(pngThumbBytes);
  check("PNG 缩略图是 WebP", pngThumbBytes.toString("ascii", 0, 4) === "RIFF" && pngThumbBytes.toString("ascii", 8, 12) === "WEBP");
  check(
    "小 PNG 缩略图不超过原尺寸且 ≤720",
    pngThumbSize && pngThumbSize.w <= 64 && pngThumbSize.h <= 48 && pngThumbSize.w <= 720 && pngThumbSize.h <= 720,
    pngThumbSize ? `${pngThumbSize.w}×${pngThumbSize.h}` : "无尺寸",
  );
  check("add_image_node 返回 thumbBlobKey", addedPng.value?.thumbBlobKey === pngThumbKey, addedPng.value?.thumbBlobKey);
  check("旧返回字段 nodeId/w/h/blobKey 仍在", Boolean(addedPng.value?.nodeId && addedPng.value?.blobKey && addedPng.value?.w && addedPng.value?.h));

  const addedBig = await call("add_image_node", {
    boardId: BOARD_A,
    filePath: pngBig,
    title: "大 PNG",
  });
  check(">720 PNG add_image_node 成功", !addedBig.isError, addedBig.raw.slice(0, 80));
  const bigNode = addedBig.value?.nodeId;
  const bigThumbPath = join(DATA_DIR, "media", BOARD_A, "thumb", `${bigNode}.webp`);
  const bigSize = existsSync(bigThumbPath) ? readWebpSize(readFileSync(bigThumbPath)) : null;
  check(
    ">720 PNG 缩略图最长边 = 720",
    bigSize && Math.max(bigSize.w, bigSize.h) === 720 && bigSize.w === 720 && bigSize.h === 540,
    bigSize ? `${bigSize.w}×${bigSize.h}` : "无尺寸",
  );

  const addedJpg = await call("add_image_node", {
    boardId: BOARD_A,
    filePath: jpgSmall,
    title: "小 JPEG",
  });
  check("JPEG add_image_node 成功", !addedJpg.isError, addedJpg.raw.slice(0, 80));
  const jpgNode = addedJpg.value?.nodeId;
  const jpgThumbPath = join(DATA_DIR, "media", BOARD_A, "thumb", `${jpgNode}.webp`);
  const jpgRow = withReadDb((db) => db.prepare("SELECT thumb_blob_key, mime FROM nodes WHERE id=?").get(jpgNode));
  check("JPEG 生成了缩略图", existsSync(jpgThumbPath) && jpgRow?.thumb_blob_key === `${BOARD_A}/thumb/${jpgNode}.webp`, jpgRow?.thumb_blob_key);
  check("JPEG mime 仍是 image/jpeg", jpgRow?.mime === "image/jpeg", jpgRow?.mime);

  const boardAfterImages = (await call("get_board", { boardId: BOARD_A })).value;
  const listed = boardAfterImages?.nodes?.find((n) => n.id === pngNode);
  check("get_board 节点带 thumbBlobKey", listed?.thumbBlobKey === pngThumbKey, listed?.thumbBlobKey);

  const delPng = await call("delete_node", { boardId: BOARD_A, nodeId: pngNode });
  check("delete_node 成功", !delPng.isError, delPng.raw.slice(0, 80));
  check("删除后原图离开 media", !existsSync(pngOrigPath));
  check("删除后缩略图离开 media", !existsSync(pngThumbPath));
  check("原图进回收站", existsSync(join(DATA_DIR, "trash", BOARD_A, `${pngNode}.png`)));
  check("缩略图进回收站", existsSync(join(DATA_DIR, "trash", BOARD_A, "thumb", `${pngNode}.webp`)));
  check(
    "trashedBlobs 含原图和缩略图",
    Array.isArray(delPng.value?.trashedBlobs) &&
      delPng.value.trashedBlobs.includes(`${BOARD_A}/${pngNode}.png`) &&
      delPng.value.trashedBlobs.includes(pngThumbKey),
    JSON.stringify(delPng.value?.trashedBlobs),
  );

  // --- 2) 解不开的图：成功但 thumb NULL，不留孤儿缩略图 ---
  const addedGif = await call("add_image_node", { boardId: BOARD_A, filePath: gifPath, title: "GIF 兜底" });
  check("GIF add_image_node 仍成功", !addedGif.isError, addedGif.raw.slice(0, 80));
  const gifNode = addedGif.value?.nodeId;
  const gifRow = withReadDb((db) => db.prepare("SELECT thumb_blob_key, image_blob_key FROM nodes WHERE id=?").get(gifNode));
  check("GIF thumb_blob_key 为 NULL", gifRow?.thumb_blob_key == null, String(gifRow?.thumb_blob_key));
  check("GIF 没有孤儿缩略图", !existsSync(join(DATA_DIR, "media", BOARD_A, "thumb", `${gifNode}.webp`)));
  check("GIF 原图仍落盘", existsSync(join(DATA_DIR, "media", BOARD_A, `${gifNode}.gif`)));
  check("返回 thumbBlobKey 为 null", addedGif.value?.thumbBlobKey == null, String(addedGif.value?.thumbBlobKey));

  const addedBad = await call("add_image_node", { boardId: BOARD_A, filePath: badPng, title: "坏 PNG" });
  check("损坏 PNG 仍能建节点", !addedBad.isError, addedBad.raw.slice(0, 80));
  const badNode = addedBad.value?.nodeId;
  const badRow = withReadDb((db) => db.prepare("SELECT thumb_blob_key FROM nodes WHERE id=?").get(badNode));
  check("损坏 PNG thumb_blob_key 为 NULL", badRow?.thumb_blob_key == null, String(badRow?.thumb_blob_key));
  check("损坏 PNG 没有孤儿缩略图", !existsSync(join(DATA_DIR, "media", BOARD_A, "thumb", `${badNode}.webp`)));

  // --- 3) 写库失败：不留孤儿文件 ---
  const beforeFail = new Set(listMediaFiles());
  {
    const db = new DatabaseSync(DB_PATH);
    db.exec(`
      CREATE TRIGGER p025_fail_insert BEFORE INSERT ON nodes
      BEGIN
        SELECT RAISE(ABORT, 'p025 forced insert failure');
      END;
    `);
    db.close();
  }
  const failedAdd = await call("add_image_node", {
    boardId: BOARD_A,
    filePath: pngSmall,
    title: "应失败",
  });
  check("强制 INSERT 失败时 add_image_node 报错", failedAdd.isError, failedAdd.raw.slice(0, 80));
  {
    const db = new DatabaseSync(DB_PATH);
    db.exec("DROP TRIGGER IF EXISTS p025_fail_insert");
    db.close();
  }
  const afterFail = listMediaFiles();
  const leaked = afterFail.filter((p) => !beforeFail.has(p));
  check("写库失败后没有新增孤儿文件", leaked.length === 0, leaked.join(",") || "无泄漏");

  // --- 4) 分组生命周期 ---
  const emptyTitle = await call("create_group", { boardId: BOARD_A, title: "   " });
  check("空标题 create_group 被拒绝", emptyTitle.isError, emptyTitle.raw.slice(0, 60));

  const cross = await call("create_group", {
    boardId: BOARD_A,
    title: "跨板",
    memberIds: ["n-a1", "n-b1"],
  });
  check("跨板 memberIds 被拒绝", cross.isError && /属于画布/.test(cross.raw), cross.raw.slice(0, 80));

  const missing = await call("create_group", {
    boardId: BOARD_A,
    title: "幽灵成员",
    memberIds: ["no-such-node"],
  });
  check("不存在的 memberIds 被拒绝", missing.isError, missing.raw.slice(0, 60));

  const beforeGroupAt = withReadDb((db) => db.prepare("SELECT updated_at FROM boards WHERE id=?").get(BOARD_A).updated_at);
  const created = await call("create_group", {
    boardId: BOARD_A,
    title: "  角色组  ",
    memberIds: ["n-a1", "n-a2"],
  });
  check("create_group 成功", !created.isError, created.raw.slice(0, 80));
  const groupId = created.value?.groupId;
  const groupRow = withReadDb((db) => db.prepare("SELECT * FROM groups WHERE id=?").get(groupId));
  check("分组行已写入", Boolean(groupRow), groupId);
  check("标题已 trim", groupRow?.title === "角色组", groupRow?.title);
  check("items 含两名成员", groupRow?.items === JSON.stringify(["n-a1", "n-a2"]), groupRow?.items);
  // 成员包围盒：A1(100,80,200,120) A2(360,90,180,140) → x=70,y=32,w=500,h=228
  check(
    "省略坐标时按 GROUP_PAD/TITLE_H 自动包围",
    groupRow?.x === 70 && groupRow?.y === 32 && groupRow?.w === 500 && groupRow?.h === 228,
    `${groupRow?.x},${groupRow?.y},${groupRow?.w},${groupRow?.h}`,
  );
  const memberA1 = withReadDb((db) => db.prepare("SELECT group_id FROM nodes WHERE id='n-a1'").get());
  check("成员节点 group_id 已挂上", memberA1?.group_id === groupId, memberA1?.group_id);
  const afterGroupAt = withReadDb((db) => db.prepare("SELECT updated_at FROM boards WHERE id=?").get(BOARD_A).updated_at);
  check("create_group 刷新了 board.updated_at", afterGroupAt > beforeGroupAt, `${beforeGroupAt} → ${afterGroupAt}`);

  const boardWithGroup = (await call("get_board", { boardId: BOARD_A })).value;
  const g = boardWithGroup?.groups?.find((x) => x.id === groupId);
  check("get_board 返回完整分组", Boolean(g && g.title === "角色组" && Array.isArray(g.items) && g.items.length === 2 && g.color && g.w === 500), JSON.stringify(g));

  const badUpdate = await call("update_group", { boardId: BOARD_A, groupId, title: "\t" });
  check("update_group 拒绝空标题", badUpdate.isError, badUpdate.raw.slice(0, 60));

  const crossUpdate = await call("update_group", {
    boardId: BOARD_A,
    groupId,
    memberIds: ["n-a1", "n-b1"],
  });
  check("update_group 拒绝跨板成员", crossUpdate.isError, crossUpdate.raw.slice(0, 80));

  const updated = await call("update_group", {
    boardId: BOARD_A,
    groupId,
    title: "角色组改名",
    color: "#112233",
    memberIds: ["n-a1", "n-a3"],
    x: 12,
    y: 34,
    w: 400,
    h: 280,
  });
  check("update_group 成功", !updated.isError && updated.value?.changed === true, updated.raw.slice(0, 80));
  const afterUpdate = withReadDb((db) => db.prepare("SELECT * FROM groups WHERE id=?").get(groupId));
  check("更新后的标题/颜色/几何", afterUpdate?.title === "角色组改名" && afterUpdate?.color === "#112233" && afterUpdate?.x === 12 && afterUpdate?.h === 280);
  check("更新后的 items", afterUpdate?.items === JSON.stringify(["n-a1", "n-a3"]), afterUpdate?.items);
  const a2 = withReadDb((db) => db.prepare("SELECT group_id FROM nodes WHERE id='n-a2'").get());
  const a3 = withReadDb((db) => db.prepare("SELECT group_id FROM nodes WHERE id='n-a3'").get());
  check("移出的成员 group_id 清空", a2?.group_id == null, String(a2?.group_id));
  check("新成员挂上 group_id", a3?.group_id === groupId, a3?.group_id);

  const dissolved = await call("delete_group", { boardId: BOARD_A, groupId });
  check("delete_group 成功", !dissolved.isError && dissolved.value?.dissolved === true, dissolved.raw.slice(0, 80));
  const gone = withReadDb((db) => db.prepare("SELECT id FROM groups WHERE id=?").get(groupId));
  check("groups 行已删除", gone == null);
  const stillA1 = withReadDb((db) => db.prepare("SELECT id, group_id FROM nodes WHERE id='n-a1'").get());
  const stillA3 = withReadDb((db) => db.prepare("SELECT id, group_id FROM nodes WHERE id='n-a3'").get());
  check("解散后成员节点还在", Boolean(stillA1 && stillA3));
  check("解散后成员 group_id 为空", stillA1?.group_id == null && stillA3?.group_id == null);
  const boardAfterDissolve = (await call("get_board", { boardId: BOARD_A })).value;
  check("get_board 不再列出该分组", !(boardAfterDissolve?.groups ?? []).some((x) => x.id === groupId));
  check("解散后节点数未减少", (boardAfterDissolve?.nodes ?? []).some((n) => n.id === "n-a1"));

  // --- 5) 旧工具回归 ---
  const text = await call("create_text_node", { boardId: BOARD_A, body: "回归文本", title: "回归" });
  check("create_text_node 仍可用", !text.isError && Boolean(text.value?.nodeId), text.raw.slice(0, 60));
  const upd = await call("update_node", { boardId: BOARD_A, nodeId: text.value.nodeId, status: "final" });
  check("update_node 仍可用", !upd.isError && upd.value?.node?.status === "final");
  const edge = await call("create_edge", { boardId: BOARD_A, fromId: "n-a1", toId: text.value.nodeId });
  check("create_edge 仍可用", !edge.isError && Boolean(edge.value?.edgeId));
  const usage = await call("get_usage", { days: 30 });
  check("get_usage 仍可用", !usage.isError && typeof usage.value?.totalTasks === "number");
  const delText = await call("delete_node", { boardId: BOARD_A, nodeId: text.value.nodeId });
  check("delete_node 文本节点仍可用", !delText.isError);

  // 收尾：清掉本轮图片节点
  for (const id of [bigNode, jpgNode, gifNode, badNode]) {
    if (id) await call("delete_node", { boardId: BOARD_A, nodeId: id });
  }
} catch (err) {
  check("验收流程跑完", false, String(err?.message ?? err));
} finally {
  proc.kill();
  try {
    rmSync(WORK, { recursive: true, force: true });
  } catch {
    // 临时目录清不掉不影响结论
  }
}

const failed = results.filter((r) => !r.ok);
console.log(`\n${results.length - failed.length}/${results.length} 通过`);
process.exit(failed.length === 0 ? 0 : 1);
