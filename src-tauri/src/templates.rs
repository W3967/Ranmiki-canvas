// P016B P1-8：组模板 —— 把一次调好的生成链路存下来，别的画布也能直接用。
//
// 存的是**工作流骨架**，不是成品：
//   - 组内节点的种类、标题、提示词、比例、相对位置、尺寸
//   - 组内连线（参考 / 生成自 …）
//   - 预览图（取组里第一张图的缩略图，复制进 `media/_templates/thumb/`）
//
// 刻意**不存**：
//   - 图片字节：模板要的是链路，不是某一张图。应用时图片节点建成空壳占位，等用户拖图进来。
//   - 任务记录：模板里的「任务节点」会转成**文本节点**（提示词留在正文）。
//     没有任务记录的 task 节点只会变成一个点不动的占位卡，不如让用户拿它当下游的提示词。
//
// 媒体回收（db::collect_blob_keys）只查 nodes 表，模板的预览图天然不在候选里，
// 不会被误删；删模板时把预览图搬进回收站，和资产一个规矩。
use crate::db::{self, CanvasNode, CanvasGroup, Db};
use crate::media;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

/// 模板媒体目录名。下划线开头，避免和 boardId 冲突。
pub const TEMPLATE_DIR: &str = "_templates";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Template {
    pub id: String,
    pub title: String,
    pub tags: Vec<String>,
    pub note: String,
    /// 相对 media 目录：`_templates/thumb/<id>.webp`；组里没图时为 None
    pub preview_key: Option<String>,
    pub payload: serde_json::Value,
    pub created_at: i64,
    /// 组里有多少节点（列表上直接显示，前端不用解 payload）
    #[serde(default)]
    pub node_count: i64,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    format!("t{:x}-{:x}", now_ms(), seq)
}

const TEMPLATE_COLS: &str = "id, title, tags, note, preview_key, payload, created_at";

fn map_template(r: &rusqlite::Row<'_>) -> rusqlite::Result<Template> {
    let tags_raw: String = r.get(2)?;
    let payload_raw: String = r.get(5)?;
    let payload: serde_json::Value =
        serde_json::from_str(&payload_raw).unwrap_or_else(|_| serde_json::json!({ "nodes": [] }));
    let node_count = payload
        .get("nodes")
        .and_then(|v| v.as_array())
        .map(|a| a.len() as i64)
        .unwrap_or(0);
    Ok(Template {
        id: r.get(0)?,
        title: r.get(1)?,
        tags: serde_json::from_str(&tags_raw).unwrap_or_default(),
        note: r.get(3)?,
        preview_key: r.get(4)?,
        payload,
        created_at: r.get(6)?,
        node_count,
    })
}

pub fn list(conn: &rusqlite::Connection) -> Result<Vec<Template>, String> {
    let sql = format!("SELECT {TEMPLATE_COLS} FROM templates ORDER BY created_at DESC");
    let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], map_template)
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

pub fn get(conn: &rusqlite::Connection, id: &str) -> Result<Option<Template>, String> {
    let sql = format!("SELECT {TEMPLATE_COLS} FROM templates WHERE id=?1");
    conn.query_row(&sql, params![id], map_template)
        .optional()
        .map_err(|e| e.to_string())
}

fn save_preview(data_dir: &Path, id: &str, bytes: &[u8]) -> Result<String, String> {
    let dir = media::media_root(data_dir).join(TEMPLATE_DIR).join("thumb");
    std::fs::create_dir_all(&dir).map_err(|e| format!("建模板预览目录失败: {e}"))?;
    let name = format!("{id}.webp");
    std::fs::write(dir.join(&name), bytes).map_err(|e| format!("写模板预览失败: {e}"))?;
    Ok(format!("{TEMPLATE_DIR}/thumb/{name}"))
}

/// 把一个分组存成模板。payload 里的坐标都是**相对组左上角**的，应用时再平移到落点。
pub fn create(
    conn: &rusqlite::Connection,
    data_dir: &Path,
    board_id: &str,
    group_id: &str,
    title: String,
    tags: Vec<String>,
    note: String,
) -> Result<Template, String> {
    let title = title.trim().to_string();
    if title.is_empty() {
        return Err("模板名不能为空".to_string());
    }
    let data = db::get_board_data(conn, board_id)?;
    let group = data
        .groups
        .iter()
        .find(|g| g.id == group_id)
        .ok_or_else(|| "分组不存在".to_string())?;
    let members: Vec<&CanvasNode> = data
        .nodes
        .iter()
        .filter(|n| n.group_id.as_deref() == Some(group_id))
        .collect();
    if members.is_empty() {
        return Err("这个分组里没有节点".to_string());
    }

    let index_of: HashMap<&str, usize> = members
        .iter()
        .enumerate()
        .map(|(index, node)| (node.id.as_str(), index))
        .collect();

    let mut nodes_json = Vec::with_capacity(members.len());
    for node in &members {
        // 任务节点转文本节点：它没有任务记录可带，留个提示词才有用
        let is_task = node.kind == "task";
        let kind = if is_task { "text" } else { node.kind.as_str() };
        let body = if is_task {
            node.prompt.clone().unwrap_or_else(|| node.body.clone())
        } else {
            node.body.clone()
        };
        nodes_json.push(serde_json::json!({
            "kind": kind,
            "title": node.title,
            "body": body,
            "ratio": node.ratio,
            "x": node.x - group.x,
            "y": node.y - group.y,
            "w": node.w,
            "h": node.h,
        }));
    }

    let mut edges_json = Vec::new();
    for edge in &data.edges {
        if let (Some(&from), Some(&to)) = (
            index_of.get(edge.from_id.as_str()),
            index_of.get(edge.to_id.as_str()),
        ) {
            edges_json.push(serde_json::json!({
                "from": from,
                "to": to,
                "label": edge.label,
            }));
        }
    }

    let payload = serde_json::json!({
        "version": 1,
        "groupTitle": group.title,
        "width": group.w,
        "height": group.h,
        "nodes": nodes_json,
        "edges": edges_json,
    });

    let id = new_id();
    // 预览：组里第一张有图的节点，抄它的缩略图（已经是 webp，不用再压）
    let preview_key = members
        .iter()
        .filter_map(|node| node.thumb_blob_key.clone().or_else(|| node.poster_blob_key.clone()))
        .find_map(|key| media::read_blob(data_dir, &key).ok())
        .filter(|bytes| !bytes.is_empty())
        .and_then(|bytes| save_preview(data_dir, &id, &bytes).ok());

    let clean_tags: Vec<String> = tags
        .into_iter()
        .map(|tag| tag.trim().to_string())
        .filter(|tag| !tag.is_empty())
        .take(5)
        .collect();

    let template = Template {
        id,
        title,
        tags: clean_tags,
        note: note.trim().to_string(),
        preview_key,
        payload,
        created_at: now_ms(),
        node_count: members.len() as i64,
    };
    conn.execute(
        "INSERT INTO templates (id, title, tags, note, preview_key, payload, created_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![
            template.id,
            template.title,
            serde_json::to_string(&template.tags).unwrap_or_else(|_| "[]".into()),
            template.note,
            template.preview_key,
            serde_json::to_string(&template.payload).unwrap_or_else(|_| "{}".into()),
            template.created_at
        ],
    )
    .map_err(|e| format!("写模板失败: {e}"))?;
    Ok(template)
}

/// 删除模板：预览图先进回收站，再删表行。
pub fn delete(conn: &rusqlite::Connection, data_dir: &Path, id: &str) -> Result<(), String> {
    let Some(template) = get(conn, id)? else {
        return Ok(());
    };
    if let Some(key) = template.preview_key.as_deref() {
        let _ = media::trash_blob(data_dir, key);
    }
    conn.execute("DELETE FROM templates WHERE id=?1", params![id])
        .map_err(|e| format!("删模板记录失败: {e}"))?;
    Ok(())
}

/// 把模板铺到画布上：`(x, y)` 是模板左上角要落的世界坐标。
///
/// 重建一个同名的分组包住这些节点 —— 模板本来就是「一个组」，铺出来还是一组才好接着跑。
/// 返回新节点 id（按模板里的顺序）。
pub fn apply(
    conn: &rusqlite::Connection,
    board_id: &str,
    template_id: &str,
    x: f64,
    y: f64,
) -> Result<Vec<String>, String> {
    let template = get(conn, template_id)?.ok_or_else(|| "模板不存在".to_string())?;
    let nodes = template
        .payload
        .get("nodes")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if nodes.is_empty() {
        return Err("模板里没有节点".to_string());
    }
    let max_z: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(z),0) FROM nodes WHERE board_id=?1",
            params![board_id],
            |r| r.get(0),
        )
        .map_err(|e| e.to_string())?;

    let group_id = new_id();
    let mut created = Vec::with_capacity(nodes.len());
    for (index, raw) in nodes.iter().enumerate() {
        let node_id = new_id();
        let kind = raw.get("kind").and_then(|v| v.as_str()).unwrap_or("text");
        let node = CanvasNode {
            id: node_id.clone(),
            board_id: board_id.to_string(),
            kind: kind.to_string(),
            title: raw
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("模板节点")
                .to_string(),
            body: raw
                .get("body")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            status: None,
            x: x + raw.get("x").and_then(|v| v.as_f64()).unwrap_or(0.0),
            y: y + raw.get("y").and_then(|v| v.as_f64()).unwrap_or(0.0),
            w: raw.get("w").and_then(|v| v.as_f64()).unwrap_or(240.0),
            h: raw.get("h").and_then(|v| v.as_f64()).unwrap_or(160.0),
            z: max_z + 1 + index as i64,
            preset_key: None,
            // 图片/视频节点建空壳：占住位置，等用户拖图进来或删掉
            image_blob_key: None,
            thumb_blob_key: None,
            orig_filename: None,
            mime: None,
            natural_w: None,
            natural_h: None,
            group_id: Some(group_id.clone()),
            stack_id: None,
            stack_order: 0,
            locked: false,
            pin_color: None,
            task_id: None,
            prompt: None,
            ratio: raw
                .get("ratio")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string()),
            ref_node_ids: vec![],
            checklist: None,
            duration_sec: None,
            poster_blob_key: None,
            generated_at: None,
        };
        db::upsert_node(conn, &node)?;
        created.push(node_id);
    }

    if let Some(edges) = template.payload.get("edges").and_then(|v| v.as_array()) {
        for edge in edges {
            let from_idx = edge.get("from").and_then(|v| v.as_u64()).map(|v| v as usize);
            let to_idx = edge.get("to").and_then(|v| v.as_u64()).map(|v| v as usize);
            if let (Some(from_idx), Some(to_idx)) = (from_idx, to_idx) {
                if let (Some(from), Some(to)) = (created.get(from_idx), created.get(to_idx)) {
                    let label = edge.get("label").and_then(|v| v.as_str()).unwrap_or("参考");
                    db::create_edge(conn, board_id, from, to, label)?;
                }
            }
        }
    }

    // 分组框：尺寸按模板里存的来，标题用模板标题（比原来的组名更贴切）
    let width = template
        .payload
        .get("width")
        .and_then(|v| v.as_f64())
        .unwrap_or(320.0);
    let height = template
        .payload
        .get("height")
        .and_then(|v| v.as_f64())
        .unwrap_or(240.0);
    let group = CanvasGroup {
        id: group_id,
        board_id: board_id.to_string(),
        title: template.title.clone(),
        color: "#9b8cf2".to_string(),
        x,
        y,
        w: width,
        h: height,
        items: created.clone(),
    };
    db::upsert_group(conn, &group)?;
    db::touch_board(conn, board_id, now_ms())?;
    Ok(created)
}

/// 给命令层用。
pub fn list_of(db: &Db) -> Result<Vec<Template>, String> {
    let conn = db.lock();
    list(&conn)
}
