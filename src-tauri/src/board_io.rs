// 星空画布 · 单板复制 / 导出 / 导入（P026）
//
// 复制与导入都分配全新 board_id，并把节点 / 连线 / 分组的内部 ID 全部重映射。
// 媒体文件独立拷到 media/<newBoardId>/，删原板不会动到副本。
// 任一步失败：回滚 SQLite 事务，并删掉 media/<newBoardId>/ 下新建的文件。
//
// 单板归档是标准 zip：
//   manifest.json     formatVersion=1 + 板 / 节点 / 连线 / 分组 / 媒体清单
//   media/<blob_key>  该板节点引用的原图、缩略图、海报
// 绝不打包 settings.json、密钥、DPAPI 密文或其他画布的文件。
use crate::db::{self, Board, BoardData, CanvasEdge, CanvasGroup, CanvasNode, Db};
use crate::media;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use zip::write::SimpleFileOptions;

pub const FORMAT_VERSION: i64 = 1;

const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 80 * 1024 * 1024;
const MAX_ENTRIES: usize = 20_000;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardArchiveInfo {
    pub path: String,
    pub bytes: u64,
    pub board_id: String,
    pub file_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MediaEntry {
    blob_key: String,
    archive_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BoardArchiveManifest {
    format_version: i64,
    exported_at: i64,
    board: Board,
    nodes: Vec<CanvasNode>,
    edges: Vec<CanvasEdge>,
    groups: Vec<CanvasGroup>,
    media: Vec<MediaEntry>,
}

fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{now:x}-{seq:x}")
}

fn require_title(title: &str) -> Result<String, String> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err("画布名称不能为空".into());
    }
    Ok(trimmed.to_string())
}

fn collect_node_blob_keys(node: &CanvasNode) -> Vec<String> {
    [
        node.image_blob_key.clone(),
        node.thumb_blob_key.clone(),
        node.poster_blob_key.clone(),
    ]
    .into_iter()
    .flatten()
    .filter(|k| !k.is_empty())
    .collect()
}

fn blob_ext(blob_key: &str) -> String {
    Path::new(blob_key)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty() && e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("bin")
        .to_ascii_lowercase()
}

fn dest_blob_key(new_board_id: &str, new_node_id: &str, old_key: &str, kind: BlobKind) -> String {
    match kind {
        BlobKind::Thumb => format!("{new_board_id}/thumb/{new_node_id}.webp"),
        BlobKind::Poster => format!("{new_board_id}/{new_node_id}.poster.{}", blob_ext(old_key)),
        BlobKind::Image => format!("{new_board_id}/{new_node_id}.{}", blob_ext(old_key)),
    }
}

#[derive(Clone, Copy)]
enum BlobKind {
    Image,
    Thumb,
    Poster,
}

fn remap_optional_id(map: &HashMap<String, String>, value: &Option<String>) -> Option<String> {
    value.as_ref().and_then(|id| map.get(id).cloned())
}

fn remap_id_list(map: &HashMap<String, String>, ids: &[String]) -> Vec<String> {
    ids.iter().filter_map(|id| map.get(id).cloned()).collect()
}

fn cleanup_board_media(data_dir: &Path, board_id: &str) {
    let _ = media::delete_board_media(data_dir, board_id);
}

fn copy_file(src: &Path, dest: &Path) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("建媒体目录失败: {e}"))?;
    }
    fs::copy(src, dest).map_err(|e| format!("复制媒体失败: {e}"))?;
    Ok(())
}

/// 把一块板上节点引用的媒体拷到新板目录，返回旧 blob_key → 新 blob_key。
fn copy_board_media(
    data_dir: &Path,
    nodes: &[CanvasNode],
    new_board_id: &str,
    node_map: &HashMap<String, String>,
) -> Result<HashMap<String, String>, String> {
    let mut key_map: HashMap<String, String> = HashMap::new();
    for node in nodes {
        let new_node_id = node_map
            .get(&node.id)
            .ok_or_else(|| format!("节点 {} 没有新 id", node.id))?;
        let slots = [
            (node.image_blob_key.as_deref(), BlobKind::Image),
            (node.thumb_blob_key.as_deref(), BlobKind::Thumb),
            (node.poster_blob_key.as_deref(), BlobKind::Poster),
        ];
        for (old_key, kind) in slots {
            let Some(old_key) = old_key.filter(|k| !k.is_empty()) else {
                continue;
            };
            if key_map.contains_key(old_key) {
                continue;
            }
            let src = media::resolve_blob_path(data_dir, old_key)?;
            if !src.is_file() {
                return Err(format!("媒体文件缺失: {old_key}"));
            }
            let new_key = dest_blob_key(new_board_id, new_node_id, old_key, kind);
            let dest = media::resolve_blob_path(data_dir, &new_key)?;
            copy_file(&src, &dest)?;
            key_map.insert(old_key.to_string(), new_key);
        }
    }
    Ok(key_map)
}

fn apply_blob_map(node: &mut CanvasNode, key_map: &HashMap<String, String>) {
    if let Some(old) = node.image_blob_key.clone() {
        node.image_blob_key = key_map.get(&old).cloned();
    }
    if let Some(old) = node.thumb_blob_key.clone() {
        node.thumb_blob_key = key_map.get(&old).cloned();
    }
    if let Some(old) = node.poster_blob_key.clone() {
        node.poster_blob_key = key_map.get(&old).cloned();
    }
}

struct RemapPlan {
    new_board_id: String,
    node_map: HashMap<String, String>,
    edge_map: HashMap<String, String>,
    group_map: HashMap<String, String>,
    stack_map: HashMap<String, String>,
}

fn build_remap_plan(data: &BoardData) -> RemapPlan {
    let mut node_map = HashMap::new();
    let mut edge_map = HashMap::new();
    let mut group_map = HashMap::new();
    let mut stack_map = HashMap::new();
    for node in &data.nodes {
        node_map.insert(node.id.clone(), new_id());
        if let Some(stack) = node.stack_id.as_ref().filter(|s| !s.is_empty()) {
            stack_map.entry(stack.clone()).or_insert_with(new_id);
        }
    }
    for edge in &data.edges {
        edge_map.insert(edge.id.clone(), new_id());
    }
    for group in &data.groups {
        group_map.insert(group.id.clone(), new_id());
    }
    RemapPlan {
        new_board_id: new_id(),
        node_map,
        edge_map,
        group_map,
        stack_map,
    }
}

fn remap_snapshot(
    data: &BoardData,
    plan: &RemapPlan,
    title: &str,
    now: i64,
    key_map: &HashMap<String, String>,
) -> BoardData {
    let board = Board {
        id: plan.new_board_id.clone(),
        title: title.to_string(),
        created_at: now,
        updated_at: now,
        archived: data.board.archived,
    };
    let nodes = data
        .nodes
        .iter()
        .map(|src| {
            let mut node = src.clone();
            node.id = plan.node_map.get(&src.id).cloned().unwrap_or_else(new_id);
            node.board_id = plan.new_board_id.clone();
            node.group_id = remap_optional_id(&plan.group_map, &src.group_id);
            node.stack_id = remap_optional_id(&plan.stack_map, &src.stack_id);
            node.ref_node_ids = remap_id_list(&plan.node_map, &src.ref_node_ids);
            // 任务属于原板，副本不带走 task_id，避免指向别人的任务行。
            node.task_id = None;
            apply_blob_map(&mut node, key_map);
            node
        })
        .collect();
    let edges = data
        .edges
        .iter()
        .filter_map(|src| {
            let from_id = plan.node_map.get(&src.from_id)?.clone();
            let to_id = plan.node_map.get(&src.to_id)?.clone();
            Some(CanvasEdge {
                id: plan.edge_map.get(&src.id).cloned().unwrap_or_else(new_id),
                board_id: plan.new_board_id.clone(),
                from_id,
                to_id,
                label: src.label.clone(),
            })
        })
        .collect();
    let groups = data
        .groups
        .iter()
        .map(|src| CanvasGroup {
            id: plan.group_map.get(&src.id).cloned().unwrap_or_else(new_id),
            board_id: plan.new_board_id.clone(),
            title: src.title.clone(),
            color: src.color.clone(),
            x: src.x,
            y: src.y,
            w: src.w,
            h: src.h,
            items: remap_id_list(&plan.node_map, &src.items),
        })
        .collect();
    BoardData {
        board,
        nodes,
        edges,
        groups,
    }
}

fn insert_board_snapshot(conn: &Connection, data: &BoardData) -> Result<(), String> {
    db::create_board(conn, &data.board.id, &data.board.title, data.board.created_at)?;
    if data.board.archived {
        conn.execute(
            "UPDATE boards SET archived=1, updated_at=?2 WHERE id=?1",
            rusqlite::params![data.board.id, data.board.updated_at],
        )
        .map_err(|e| e.to_string())?;
    }
    for node in &data.nodes {
        db::upsert_node(conn, node)?;
    }
    for edge in &data.edges {
        db::upsert_edge(conn, edge)?;
    }
    for group in &data.groups {
        db::upsert_group(conn, group)?;
    }
    Ok(())
}

fn write_snapshot_atomic(
    db: &Db,
    snapshot: &BoardData,
    new_board_id: &str,
) -> Result<Board, String> {
    let conn = db.lock();
    if let Err(e) = conn.execute_batch("BEGIN IMMEDIATE") {
        drop(conn);
        cleanup_board_media(&db.data_dir, new_board_id);
        return Err(format!("开始写板事务失败: {e}"));
    }
    match insert_board_snapshot(&conn, snapshot) {
        Ok(()) => {
            if let Err(e) = conn.execute_batch("COMMIT") {
                let _ = conn.execute_batch("ROLLBACK;");
                drop(conn);
                cleanup_board_media(&db.data_dir, new_board_id);
                return Err(format!("提交新板失败: {e}"));
            }
            Ok(snapshot.board.clone())
        }
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK;");
            drop(conn);
            cleanup_board_media(&db.data_dir, new_board_id);
            Err(e)
        }
    }
}

/// 复制一块画布：新 board_id、全新节点/连线/分组 id，媒体独立拷贝。
pub fn duplicate_board(
    db: &Db,
    board_id: &str,
    title: Option<&str>,
    now: i64,
) -> Result<Board, String> {
    let source = {
        let conn = db.lock();
        db::get_board_data(&conn, board_id)?
    };
    let copy_title = match title {
        Some(custom) => require_title(custom)?,
        None => format!("{} 副本", source.board.title),
    };
    let plan = build_remap_plan(&source);
    let new_board_id = plan.new_board_id.clone();

    let key_map = match copy_board_media(&db.data_dir, &source.nodes, &new_board_id, &plan.node_map) {
        Ok(map) => map,
        Err(e) => {
            cleanup_board_media(&db.data_dir, &new_board_id);
            return Err(e);
        }
    };
    let snapshot = remap_snapshot(&source, &plan, &copy_title, now, &key_map);
    write_snapshot_atomic(db, &snapshot, &new_board_id)
}

fn is_safe_archive_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    if name.contains('\\') || name.contains('\0') {
        return false;
    }
    if name.starts_with('/') || name.starts_with('\\') {
        return false;
    }
    if name.contains(':') {
        return false;
    }
    if name.contains("..") {
        return false;
    }
    for part in name.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return false;
        }
    }
    true
}

fn is_forbidden_archive_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    matches!(
        base,
        "settings.json"
            | "secrets.json"
            | "secret.json"
            | "star-canvas.sqlite3"
            | "star-canvas.sqlite3-wal"
            | "star-canvas.sqlite3-shm"
    ) || lower.contains("dpapi")
        || lower.ends_with(".dpapi")
}

fn zip_opts() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)
}

fn collect_export_media(data: &BoardData) -> Result<Vec<MediaEntry>, String> {
    let mut seen = HashSet::new();
    let mut media = Vec::new();
    for node in &data.nodes {
        for key in collect_node_blob_keys(node) {
            if !seen.insert(key.clone()) {
                continue;
            }
            media::resolve_blob_path(Path::new("."), &key)?;
            if !is_safe_archive_name(&key) {
                return Err(format!("非法 blob_key: {key}"));
            }
            media.push(MediaEntry {
                archive_path: format!("media/{key}"),
                blob_key: key,
            });
        }
    }
    Ok(media)
}

fn write_zip_to(path: &Path, data_dir: &Path, manifest: &BoardArchiveManifest) -> Result<usize, String> {
    let file = File::create(path).map_err(|e| format!("建导出文件失败: {e}"))?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip_opts();

    zip.start_file("manifest.json", opts)
        .map_err(|e| format!("写 zip 失败: {e}"))?;
    let json = serde_json::to_vec_pretty(manifest).map_err(|e| format!("写 manifest 失败: {e}"))?;
    zip.write_all(&json)
        .map_err(|e| format!("写 manifest 失败: {e}"))?;

    for entry in &manifest.media {
        let src = media::resolve_blob_path(data_dir, &entry.blob_key)?;
        if !src.is_file() {
            return Err(format!("媒体文件缺失: {}", entry.blob_key));
        }
        let bytes = fs::read(&src).map_err(|e| format!("读 {} 失败: {e}", entry.blob_key))?;
        zip.start_file(&entry.archive_path, opts)
            .map_err(|e| format!("写 zip 失败: {e}"))?;
        zip.write_all(&bytes)
            .map_err(|e| format!("写媒体进包失败: {e}"))?;
    }

    zip.finish().map_err(|e| format!("封装 zip 失败: {e}"))?;
    Ok(manifest.media.len() + 1)
}

fn atomic_replace(tmp: &Path, dest: &Path) -> Result<(), String> {
    if dest.exists() {
        fs::remove_file(dest).map_err(|e| format!("覆盖旧导出文件失败: {e}"))?;
    }
    fs::rename(tmp, dest).map_err(|e| format!("落盘导出文件失败: {e}"))?;
    Ok(())
}

/// 把单板导出成自包含 zip。先写临时文件再改名，失败不留半成品。
pub fn export_board(
    db: &Db,
    board_id: &str,
    dest: &Path,
    now: i64,
) -> Result<BoardArchiveInfo, String> {
    let data = {
        let conn = db.lock();
        db::get_board_data(&conn, board_id)?
    };
    let media_entries = collect_export_media(&data)?;
    for entry in &media_entries {
        let path = media::resolve_blob_path(&db.data_dir, &entry.blob_key)?;
        if !path.is_file() {
            return Err(format!("媒体文件缺失: {}", entry.blob_key));
        }
    }

    let manifest = BoardArchiveManifest {
        format_version: FORMAT_VERSION,
        exported_at: now,
        board: data.board.clone(),
        nodes: data.nodes.clone(),
        edges: data.edges.clone(),
        groups: data.groups.clone(),
        media: media_entries,
    };

    let tmp = dest.with_file_name(format!(
        ".{}.p026-export.tmp",
        dest.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("board.zip")
    ));
    let write_result = write_zip_to(&tmp, &db.data_dir, &manifest);
    match write_result {
        Ok(file_count) => {
            if let Err(e) = atomic_replace(&tmp, dest) {
                let _ = fs::remove_file(&tmp);
                let _ = fs::remove_file(dest);
                return Err(e);
            }
            let bytes = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
            Ok(BoardArchiveInfo {
                path: dest.to_string_lossy().to_string(),
                bytes,
                board_id: board_id.to_string(),
                file_count,
            })
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

struct ParsedArchive {
    manifest: BoardArchiveManifest,
    files: HashMap<String, Vec<u8>>,
}

fn read_archive(src: &Path) -> Result<ParsedArchive, String> {
    let meta = fs::metadata(src).map_err(|e| format!("打开画布归档失败: {e}"))?;
    if meta.len() > MAX_ARCHIVE_BYTES {
        return Err("画布归档过大，已拒绝导入".into());
    }
    let file = File::open(src).map_err(|e| format!("打开画布归档失败: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("画布归档不是有效 zip: {e}"))?;
    if archive.len() > MAX_ENTRIES {
        return Err("画布归档条目过多，已拒绝导入".into());
    }

    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("读 zip 条目失败: {e}"))?;
        let raw_name = entry.name().to_string();
        if entry.is_dir() || raw_name.ends_with('/') {
            if !is_safe_archive_name(raw_name.trim_end_matches('/')) {
                return Err(format!("画布归档包含非法路径（{raw_name}），已拒绝导入"));
            }
            continue;
        }
        if !is_safe_archive_name(&raw_name) {
            return Err(format!("画布归档包含非法路径（{raw_name}），已拒绝导入"));
        }
        if entry.enclosed_name().is_none() {
            return Err(format!("画布归档包含非法路径（{raw_name}），已拒绝导入"));
        }
        if is_forbidden_archive_name(&raw_name) {
            return Err(format!("画布归档含有不允许的文件（{raw_name}），已拒绝导入"));
        }
        if raw_name != "manifest.json" && !raw_name.starts_with("media/") {
            return Err(format!("画布归档含有未知文件（{raw_name}），已拒绝导入"));
        }
        if entry.size() > MAX_ENTRY_BYTES {
            return Err(format!("画布归档里的 {raw_name} 过大，已拒绝导入"));
        }
        let mut buf = Vec::new();
        entry
            .read_to_end(&mut buf)
            .map_err(|e| format!("读 {raw_name} 失败: {e}"))?;
        if buf.len() as u64 > MAX_ENTRY_BYTES {
            return Err(format!("画布归档里的 {raw_name} 过大，已拒绝导入"));
        }
        files.insert(raw_name, buf);
    }

    let manifest_bytes = files
        .remove("manifest.json")
        .ok_or_else(|| "画布归档缺少 manifest.json".to_string())?;
    let manifest: BoardArchiveManifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| format!("manifest.json 不是合法 JSON: {e}"))?;
    if manifest.format_version != FORMAT_VERSION {
        return Err(format!(
            "不支持的画布归档版本 {}",
            manifest.format_version
        ));
    }
    if manifest.board.title.trim().is_empty() {
        return Err("画布归档缺少画布名称".into());
    }
    if manifest.board.id.trim().is_empty() {
        return Err("画布归档缺少画布 id".into());
    }

    let mut node_ids = HashSet::new();
    for node in &manifest.nodes {
        if node.id.trim().is_empty() || node.kind.trim().is_empty() {
            return Err("画布归档里有节点缺少必填字段".into());
        }
        if !node_ids.insert(node.id.clone()) {
            return Err(format!("画布归档里节点 id 重复: {}", node.id));
        }
    }
    for edge in &manifest.edges {
        if edge.id.trim().is_empty() || edge.from_id.trim().is_empty() || edge.to_id.trim().is_empty()
        {
            return Err("画布归档里有连线缺少必填字段".into());
        }
        if !node_ids.contains(&edge.from_id) || !node_ids.contains(&edge.to_id) {
            return Err("画布归档里有连线指向不存在的节点".into());
        }
    }
    for group in &manifest.groups {
        if group.id.trim().is_empty() {
            return Err("画布归档里有分组缺少必填字段".into());
        }
    }

    let mut referenced = HashSet::new();
    for node in &manifest.nodes {
        for key in collect_node_blob_keys(node) {
            if !is_safe_archive_name(&key) {
                return Err(format!("画布归档含有非法媒体路径: {key}"));
            }
            referenced.insert(key);
        }
    }
    for entry in &manifest.media {
        if !is_safe_archive_name(&entry.blob_key) || !is_safe_archive_name(&entry.archive_path) {
            return Err("画布归档含有非法媒体路径".into());
        }
        if !entry.archive_path.starts_with("media/") {
            return Err(format!(
                "画布归档媒体路径必须在 media/ 下: {}",
                entry.archive_path
            ));
        }
        if !files.contains_key(&entry.archive_path) {
            return Err(format!("画布归档缺少媒体文件: {}", entry.archive_path));
        }
        referenced.remove(&entry.blob_key);
    }
    if !referenced.is_empty() {
        return Err("画布归档缺少节点引用的媒体文件".into());
    }

    Ok(ParsedArchive { manifest, files })
}

fn write_imported_media(
    data_dir: &Path,
    parsed: &ParsedArchive,
    new_board_id: &str,
    node_map: &HashMap<String, String>,
) -> Result<HashMap<String, String>, String> {
    let mut archive_by_key: HashMap<String, String> = HashMap::new();
    for entry in &parsed.manifest.media {
        archive_by_key.insert(entry.blob_key.clone(), entry.archive_path.clone());
    }

    let mut key_map: HashMap<String, String> = HashMap::new();
    for node in &parsed.manifest.nodes {
        let new_node_id = node_map
            .get(&node.id)
            .ok_or_else(|| format!("节点 {} 没有新 id", node.id))?;
        let slots = [
            (node.image_blob_key.as_deref(), BlobKind::Image),
            (node.thumb_blob_key.as_deref(), BlobKind::Thumb),
            (node.poster_blob_key.as_deref(), BlobKind::Poster),
        ];
        for (old_key, kind) in slots {
            let Some(old_key) = old_key.filter(|k| !k.is_empty()) else {
                continue;
            };
            if key_map.contains_key(old_key) {
                continue;
            }
            let archive_path = archive_by_key
                .get(old_key)
                .ok_or_else(|| format!("画布归档缺少媒体: {old_key}"))?;
            let bytes = parsed
                .files
                .get(archive_path)
                .ok_or_else(|| format!("画布归档缺少媒体文件: {archive_path}"))?;
            let new_key = dest_blob_key(new_board_id, new_node_id, old_key, kind);
            let dest = media::resolve_blob_path(data_dir, &new_key)?;
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("建媒体目录失败: {e}"))?;
            }
            fs::write(&dest, bytes).map_err(|e| format!("写导入媒体失败: {e}"))?;
            key_map.insert(old_key.to_string(), new_key);
        }
    }
    Ok(key_map)
}

/// 从单板归档导入。永远分配新 board_id，不会覆盖已有画布。
pub fn import_board(db: &Db, src: &Path, now: i64) -> Result<Board, String> {
    let parsed = read_archive(src)?;
    let source = BoardData {
        board: parsed.manifest.board.clone(),
        nodes: parsed.manifest.nodes.clone(),
        edges: parsed.manifest.edges.clone(),
        groups: parsed.manifest.groups.clone(),
    };
    let plan = build_remap_plan(&source);
    let new_board_id = plan.new_board_id.clone();
    let title = source.board.title.clone();

    let key_map = match write_imported_media(&db.data_dir, &parsed, &new_board_id, &plan.node_map) {
        Ok(map) => map,
        Err(e) => {
            cleanup_board_media(&db.data_dir, &new_board_id);
            return Err(e);
        }
    };
    let snapshot = remap_snapshot(&source, &plan, &title, now, &key_map);
    write_snapshot_atomic(db, &snapshot, &new_board_id)
}

/// 测试辅助：列出 zip 内文件名。
pub fn list_archive_names(src: &Path) -> Result<Vec<String>, String> {
    let file = File::open(src).map_err(|e| format!("打开画布归档失败: {e}"))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("画布归档不是有效 zip: {e}"))?;
    let mut names = Vec::new();
    for i in 0..archive.len() {
        let entry = archive
            .by_index(i)
            .map_err(|e| format!("读 zip 条目失败: {e}"))?;
        names.push(entry.name().to_string());
    }
    Ok(names)
}
