// P007：生图任务执行器。
//
// 一个任务的生命周期：
//   pending → generating → completed / failed
// 每一步都真实写库，前端 4s 轮询就能看到状态推进。
//
// 执行在 spawn_blocking 出来的后台线程里，不占主线程；HTTP 期间不持数据库锁。
use crate::comfy;
use crate::db::{self, CanvasNode, Db};
use crate::media;
use std::path::Path;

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
    format!("gen-{:x}-{:x}", now_ms(), seq)
}

fn set_task_status(
    db: &Db,
    task_id: &str,
    status: &str,
    error: Option<&str>,
    result_ids: Option<Vec<String>>,
) -> Result<(), String> {
    let conn = db.lock();
    let Some(mut task) = db::get_task(&conn, task_id)? else {
        return Err(format!("任务 {task_id} 不存在"));
    };
    // 用户已经点了取消：后面的 generating / completed / failed 都不能把 cancelled 盖掉。
    if task.status == "cancelled" && status != "cancelled" {
        return Ok(());
    }
    task.status = status.to_string();
    task.error = error.map(|e| e.to_string());
    if let Some(ids) = result_ids {
        task.result_node_ids = ids;
    }
    task.updated_at = now_ms();
    // 失败/取消时不再声称已通知
    if status != "completed" {
        task.wake_state = "queued".into();
    }
    db::upsert_task(&conn, &task)
}

fn task_is_cancelled(db: &Db, task_id: &str) -> bool {
    let conn = db.lock();
    db::get_task(&conn, task_id)
        .ok()
        .flatten()
        .map(|task| task.status == "cancelled")
        .unwrap_or(false)
}

/// 把参考图的字节读出来（给 ComfyUI / 豆包客户端上传用）。
///
/// 参考图有两个来源：
///   - 画布节点：`ref_node_ids` 里直接是节点 id
///   - 资产库：`ref_node_ids` 里写成 `asset:<资产id>`（P015：生成时能直接从资产库挑图，
///     不用先把图拖到画布上再 @ 它）
///
/// **返回顺序 = 用户看到的「图1、图2…」编号顺序**（P016B P0-1）：
/// 按 `ref_node_ids` 原数组顺序收集，不排序、不去重。前端编号也按同一个数组顺序数，
/// 两边对不上就会让用户写「图2」却取到第 3 张。没有图片数据的引用会被跳过（不占槽位），
/// 前端也按同一条规则编号。
///
/// 先在锁内收集 key，出锁后再读文件，避免持锁做 IO。
fn collect_ref_images(
    db: &Db,
    board_id: &str,
    ref_node_ids: &[String],
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let keys: Vec<(String, String)> = {
        let conn = db.lock();
        let mut out = Vec::new();
        for id in ref_node_ids {
            if let Some(asset_id) = id.strip_prefix("asset:") {
                if let Some(asset) = crate::assets::get(&conn, asset_id)? {
                    out.push((format!("asset-{asset_id}"), asset.blob_key));
                }
                continue;
            }
            if let Some(node) = db::get_node(&conn, board_id, id)? {
                if let Some(key) = node.image_blob_key {
                    out.push((id.clone(), key));
                }
            }
        }
        out
    };
    let mut result = Vec::new();
    for (id, key) in keys {
        let bytes = media::read_blob(&db.data_dir, &key)?;
        result.push((format!("ref-{id}.png"), bytes));
    }
    Ok(result)
}

/// 提示词里有没有「图N」这种编号写法（也认繁体「圖」，顺手）。
fn mentions_ref_slot(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    chars
        .windows(2)
        .any(|w| (w[0] == '图' || w[0] == '圖') && w[1].is_ascii_digit())
}

/// P016B P0-1：提示词里写「图1 / 图2」时，把编号和实际参考图顺序对上。
///
/// 参考图本来就按 `ref_node_ids` 顺序交给通道（`collect_ref_images` 不改顺序），
/// 所以「图N」天然就是第 N 张 —— 但模型不知道这个约定，得在提示词里明说。
/// 只给读得懂中文的文本模型（豆包两条通道）加；ComfyUI 走 CLIP 编码，塞中文说明反而添乱。
fn with_ref_slot_hint(prompt: &str, ref_count: usize) -> String {
    if ref_count == 0 || !mentions_ref_slot(prompt) {
        return prompt.to_string();
    }
    format!(
        "{prompt}\n\n[参考图编号] 本次共 {ref_count} 张参考图，按上传顺序编号为图1 … 图{ref_count}；\
         提示词里的「图N」指第 N 张参考图，超出这个范围的编号视为不存在。"
    )
}

/// 结果节点落在「板内最右侧」——即「生成结果」区。
fn next_result_position(db: &Db, board_id: &str) -> (f64, f64, i64) {
    let conn = db.lock();
    let max_right: f64 = conn
        .query_row(
            "SELECT COALESCE(MAX(x + w), 0) FROM nodes WHERE board_id=?1",
            rusqlite::params![board_id],
            |r| r.get(0),
        )
        .unwrap_or(0.0);
    let max_z: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(z),0) FROM nodes WHERE board_id=?1",
            rusqlite::params![board_id],
            |r| r.get(0),
        )
        .unwrap_or(0);
    (max_right + 80.0, 0.0, max_z)
}

/// 结果节点落在哪。
///
/// P012c 起，从卡片加号发起的任务节点落在**发起卡片右侧 +80**（不在原点）。
/// P020 起结果落在**任务卡右侧 +40**，不再压住任务卡本身 —— 草稿生成节点是用户自己
/// 摆在那儿的，被结果盖住、底下还压一张空卡很别扭；任务卡留着正好能看见当时的提示词。
/// 对话抽屉发起的任务节点仍在原点（历史行为），退回「生成结果」区。
pub fn result_anchor(db: &Db, board_id: &str, task: &crate::db::GenTask) -> (f64, f64, i64) {
    let anchor: Option<(f64, f64, f64)> = {
        let conn = db.lock();
        task.task_node_id
            .as_deref()
            .and_then(|id| db::get_node(&conn, board_id, id).ok().flatten())
            .filter(|n| n.x.abs() > 0.5 || n.y.abs() > 0.5)
            .map(|n| (n.x, n.y, n.w))
    };
    match anchor {
        Some((x, y, w)) => {
            let max_z: i64 = {
                let conn = db.lock();
                conn.query_row(
                    "SELECT COALESCE(MAX(z),0) FROM nodes WHERE board_id=?1",
                    rusqlite::params![board_id],
                    |r| r.get(0),
                )
                .unwrap_or(0)
            };
            (x + w + 40.0, y, max_z)
        }
        None => next_result_position(db, board_id),
    }
}

/// 弹系统通知。失败不致命，忽略即可（用户可能没授通知权限）。
fn notify(app: &Option<tauri::AppHandle>, title: &str, body: &str) {
    use tauri_plugin_notification::NotificationExt;
    if let Some(app) = app {
        let _ = app
            .notification()
            .builder()
            .title(title)
            .body(body)
            .show();
    }
}

/// 跑一个图片任务。返回 () 表示走完流程（成功或失败都已写库）。
pub fn run_image_task(
    db: &Db,
    task_id: &str,
    app: Option<tauri::AppHandle>,
) -> Result<(), String> {
    let task = {
        let conn = db.lock();
        db::get_task(&conn, task_id)?
    }
    .ok_or_else(|| format!("任务 {task_id} 不存在"))?;

    // 已经终态的不重跑（防重复）。取消也是终态。
    if task.status != "pending" && task.status != "generating" {
        return Ok(());
    }
    if task.media_type == "video" {
        return run_video_task(db, task_id, app);
    }
    if task.media_type != "image" {
        return Err(format!("还不支持的生成类型: {}", task.media_type));
    }

    set_task_status(db, task_id, "generating", None, None)?;
    if task_is_cancelled(db, task_id) {
        return Ok(());
    }

    let result = (|| -> Result<Vec<(Vec<u8>, String)>, String> {
        let refs = collect_ref_images(db, &task.board_id, &task.ref_node_ids)?;
        let prompt = {
            let conn = db.lock();
            let mut text = String::new();
            if let Some(node_id) = task.task_node_id.as_deref() {
                if let Some(node) = db::get_node(&conn, &task.board_id, node_id)? {
                    text = node.body.clone();
                }
            }
            text
        };
        if prompt.trim().is_empty() {
            return Err("任务没有提示词".into());
        }

        let ratio = task.ratio.clone().unwrap_or_else(|| "1:1".into());
        let seed = (now_ms() % 1_000_000) as i64;
        let count = comfy::clamp_count(task.count);
        // 通道分派：comfy（本机）、doubao（火山方舟）、kling（可灵官方）。
        // dashscope 待接；gemini 在 P007B 的后续。
        let provider = task.provider.as_deref().unwrap_or("comfy");
        let images: Vec<(Vec<u8>, String)> = match provider {
            "comfy" => {
                let config = comfy::ComfyConfig::from_env();
                let req = comfy::ComfyRequest {
                    prompt: prompt.clone(),
                    ratio: ratio.clone(),
                    ref_images: refs.clone(),
                    seed,
                    count,
                };
                comfy::generate_with_cancel(&config, &req, &|| task_is_cancelled(db, task_id))?
                    .into_iter()
                    .map(|img| (img.bytes, img.mime))
                    .collect()
            }
            "doubao" => {
                let config = crate::doubao::DoubaoConfig::from_env();
                let req = crate::doubao::DoubaoRequest {
                    // P0-1：写「图2」时告诉模型编号怎么对（通道最多收 10 张，按实际能送的算）
                    prompt: with_ref_slot_hint(&prompt, refs.len().min(10)),
                    ratio: ratio.clone(),
                    ref_images: refs.clone(),
                    count: task.count,
                };
                crate::doubao::generate(&db.data_dir, &config, &req)?
                    .into_iter()
                    .map(|img| (img.bytes, img.mime))
                    .collect()
            }
            // P014：驱动本机的豆包电脑版（走客户端权益/免费额度，不走 API 计费）
            "doubao-app" => {
                let config = crate::doubao_app::DoubaoAppConfig::from_env(&db.data_dir);
                let req = crate::doubao_app::DoubaoAppRequest {
                    // P0-1：同上，客户端拖图也是按顺序贴，最多 10 张
                    prompt: with_ref_slot_hint(&prompt, refs.len().min(10)),
                    ref_images: refs.clone(),
                    count: task.count,
                };
                crate::doubao_app::generate(&config, &req)?
                    .into_iter()
                    .map(|img| (img.bytes, img.mime))
                    .collect()
            }
            "kling" => {
                let config = crate::kling::KlingConfig::from_env_and_dir(&db.data_dir);
                let req = crate::kling::KlingImageRequest {
                    prompt: with_ref_slot_hint(&prompt, refs.len()),
                    ratio: ratio.clone(),
                    ref_images: refs.clone(),
                    count: task.count,
                };
                let persist = |kind: &str, remote_id: &str| {
                    persist_external(db, task_id, kind, remote_id)
                };
                crate::kling::generate_images_with_cancel(
                    &db.data_dir,
                    &config,
                    &req,
                    task.external_task_id.as_deref(),
                    &persist,
                    &|| task_is_cancelled(db, task_id),
                )?
                .into_iter()
                .map(|img| (img.bytes, img.mime))
                .collect()
            }
            other => {
                return Err(format!(
                    "生图通道 {other} 还没接上（现在支持 comfy / doubao / doubao-app / kling）"
                ))
            }
        };
        Ok(images)
    })();

    match result {
        Ok(images) => {
            if task_is_cancelled(db, task_id) {
                return Ok(());
            }
            if images.is_empty() {
                let _ = set_task_status(db, task_id, "failed", Some("生图通道没有返回图片"), None);
                notify(&app, "生成失败", "生图通道没有返回图片");
                return Ok(());
            }
            let mut created = Vec::new();
            for (index, (bytes, mime)) in images.into_iter().enumerate() {
                if task_is_cancelled(db, task_id) {
                    rollback_result_nodes(db, &task.board_id, &created);
                    return Ok(());
                }
                match land_result_node(db, &task, &bytes, &mime, index) {
                    Ok(node_id) => created.push(node_id),
                    Err(err) => {
                        // 半截落盘不能留：已建节点、连线、媒体一并撤掉，任务标失败。
                        rollback_result_nodes(db, &task.board_id, &created);
                        let _ = set_task_status(db, task_id, "failed", Some(&err), None);
                        notify(&app, "生成失败", &err);
                        return Ok(());
                    }
                }
            }
            if task_is_cancelled(db, task_id) {
                rollback_result_nodes(db, &task.board_id, &created);
                return Ok(());
            }
            set_task_status(db, task_id, "completed", None, Some(created))?;
            // 出图要一两分钟，用户切走了也该知道好了
            notify(&app, "未晞画好了", "结果已经放回画布了，点开看看");
        }
        Err(err) => {
            if task_is_cancelled(db, task_id) || err.contains("任务已取消") {
                return Ok(());
            }
            // 失败原因原文保留，前端任务卡直接显示
            let _ = set_task_status(db, task_id, "failed", Some(&err), None);
            notify(&app, "生成失败", &clip_for_notify(&err));
        }
    }
    Ok(())
}

/// 通知正文别太长（系统通知会被截断得很丑）。
fn clip_for_notify(text: &str) -> String {
    let flat = text.replace('\n', " ");
    if flat.chars().count() <= 120 {
        flat
    } else {
        flat.chars().take(120).collect::<String>() + "…"
    }
}

/// 生成失败或中途取消时，把已经落下的结果节点和媒体撤掉，不留半截画布。
fn rollback_result_nodes(db: &Db, board_id: &str, node_ids: &[String]) {
    if node_ids.is_empty() {
        return;
    }
    let keys: Vec<String> = {
        let conn = db.lock();
        let mut keys = Vec::new();
        for id in node_ids {
            if let Ok(Some(node)) = db::get_node(&conn, board_id, id) {
                if let Some(key) = node.image_blob_key {
                    keys.push(key);
                }
                if let Some(key) = node.thumb_blob_key {
                    keys.push(key);
                }
            }
        }
        let _ = db::delete_nodes(&conn, board_id, node_ids);
        keys
    };
    for key in keys {
        let _ = media::delete_blob(&db.data_dir, &key);
    }
}

/// 把一张结果图落成节点：存媒体 → 建缩略图 → 建节点 → 连参考线。
fn land_result_node(
    db: &Db,
    task: &crate::db::GenTask,
    bytes: &[u8],
    mime: &str,
    index: usize,
) -> Result<String, String> {
    let node_id = new_id();
    let ext = media::guess_ext(Some(mime), Some("result.png"));
    let original_key = media::save_original(&db.data_dir, &task.board_id, &node_id, &ext, bytes)?;
    // P021：缩略图生成失败**不该让整张图丢掉** —— 豆包偶尔给 image crate 不认的格式
    // （gif/avif），以前这里 `?` 一失败，整次生成都算失败。现在退回「用原图显示」。
    let thumb_key = match media::make_thumbnail(bytes, media::THUMB_MAX_DIM) {
        Ok(thumb) => match media::save_thumbnail(&db.data_dir, &task.board_id, &node_id, &thumb) {
            Ok(key) => Some(key),
            Err(err) => {
                let _ = media::delete_blob(&db.data_dir, &original_key);
                return Err(err);
            }
        },
        Err(err) => {
            eprintln!("[queue] 缩略图没生成，节点直接用原图: {err}");
            None
        }
    };

    // 尺寸：按真实比例，最大边 420（与上传图片节点规则一致）
    let (natural_w, natural_h) = image_size(bytes);
    let (w, media_h) = fit_size(natural_w, natural_h, 420.0, 600.0);
    let h = media_h + 34.0;

    let (base_x, base_y, max_z) = result_anchor(db, &task.board_id, task);

    let node = CanvasNode {
        id: node_id.clone(),
        board_id: task.board_id.clone(),
        kind: "image".into(),
        title: format!(
            "生成结果{}",
            if index == 0 { String::new() } else { format!(" {}", index + 1) }
        ),
        body: String::new(),
        status: Some("candidate".into()),
        x: base_x,
        y: base_y + (index as f64) * (h + 40.0),
        w,
        h,
        z: max_z + 1 + index as i64,
        preset_key: None,
        image_blob_key: Some(original_key.clone()),
        thumb_blob_key: thumb_key.clone(),
        orig_filename: Some(format!("{node_id}.{ext}")),
        mime: Some(mime.to_string()),
        natural_w: Some(natural_w),
        natural_h: Some(natural_h),
        group_id: None,
        stack_id: None,
        stack_order: 0,
        locked: false,
        pin_color: None,
        task_id: Some(task.id.clone()),
        prompt: None,
        ratio: task.ratio.clone(),
        ref_node_ids: task.ref_node_ids.clone(),
        // 空清单模板：8 项留空，P008 做勾选
        checklist: Some(serde_json::json!({})),
        duration_sec: None,
        poster_blob_key: None,
        generated_at: Some(now_ms()),
    };

    let write = (|| -> Result<(), String> {
        let conn = db.lock();
        db::upsert_node(&conn, &node)?;
        // 血缘：每个参考节点 → 结果节点。
        // 资产库来的参考（`asset:xxx`）不是画布节点，不建边，否则会留下悬空连线。
        for from in &task.ref_node_ids {
            if from.starts_with("asset:") {
                continue;
            }
            db::create_edge(&conn, &task.board_id, from, &node_id, "参考")?;
        }
        db::touch_board(&conn, &task.board_id, now_ms())?;
        Ok(())
    })();
    if let Err(err) = write {
        let _ = media::delete_blob(&db.data_dir, &original_key);
        if let Some(key) = thumb_key.as_deref() {
            let _ = media::delete_blob(&db.data_dir, key);
        }
        let conn = db.lock();
        let _ = db::delete_nodes(&conn, &task.board_id, &[node_id]);
        return Err(err);
    }
    Ok(node_id)
}

fn persist_external(db: &Db, task_id: &str, kind: &str, remote_id: &str) -> Result<(), String> {
    let conn = db.lock();
    db::set_task_external(&conn, task_id, kind, remote_id)
}

/// 跑一个视频任务。和图片任务同一套状态机：generating → 落节点 → completed / failed。
/// P024 走豆包 Seedance；P027 起 provider=kling 走可灵官方视频。
fn run_video_task(
    db: &Db,
    task_id: &str,
    app: Option<tauri::AppHandle>,
) -> Result<(), String> {
    let task = {
        let conn = db.lock();
        db::get_task(&conn, task_id)?
    }
    .ok_or_else(|| format!("任务 {task_id} 不存在"))?;

    if task.status != "pending" && task.status != "generating" {
        return Ok(());
    }

    set_task_status(db, task_id, "generating", None, None)?;
    if task_is_cancelled(db, task_id) {
        return Ok(());
    }

    let result = (|| -> Result<(Vec<u8>, String, f64), String> {
        let refs = collect_ref_images(db, &task.board_id, &task.ref_node_ids)?;
        let prompt = {
            let conn = db.lock();
            let mut text = String::new();
            if let Some(node_id) = task.task_node_id.as_deref() {
                if let Some(node) = db::get_node(&conn, &task.board_id, node_id)? {
                    text = node.body.clone();
                }
            }
            text
        };
        if prompt.trim().is_empty() {
            return Err("任务没有提示词".into());
        }

        let ratio = task.ratio.clone().unwrap_or_else(|| "16:9".into());
        let duration_tier = task
            .duration_tier
            .clone()
            .unwrap_or_else(|| "medium".into());
        let prompt = with_ref_slot_hint(&prompt, refs.len());
        if task.provider.as_deref() == Some("kling") {
            let config = crate::kling::KlingConfig::from_env_and_dir(&db.data_dir);
            let req = crate::kling::KlingVideoRequest {
                prompt,
                ratio,
                ref_images: refs,
                duration_tier,
            };
            let persist = |kind: &str, remote_id: &str| {
                persist_external(db, task_id, kind, remote_id)
            };
            let video = crate::kling::generate_video_with_cancel(
                &db.data_dir,
                &config,
                &req,
                task.external_kind.as_deref(),
                task.external_task_id.as_deref(),
                &persist,
                &|| task_is_cancelled(db, task_id),
            )?;
            Ok((video.bytes, video.mime, video.duration_sec))
        } else {
            let config = crate::seedance::SeedanceConfig::from_env_and_dir(&db.data_dir);
            let req = crate::seedance::SeedanceRequest {
                prompt,
                ratio,
                ref_images: refs,
                duration_tier,
            };
            let video = crate::seedance::generate_with_cancel(&db.data_dir, &config, &req, &|| {
                task_is_cancelled(db, task_id)
            })?;
            Ok((video.bytes, video.mime, video.duration_sec))
        }
    })();

    match result {
        Ok((bytes, mime, duration_sec)) => {
            if task_is_cancelled(db, task_id) {
                return Ok(());
            }
            match land_video_result_node(db, &task, &bytes, &mime, duration_sec) {
                Ok(node_id) => {
                    if task_is_cancelled(db, task_id) {
                        rollback_result_nodes(db, &task.board_id, &[node_id]);
                        return Ok(());
                    }
                    set_task_status(db, task_id, "completed", None, Some(vec![node_id]))?;
                    notify(&app, "未晞画好了", "视频已经放回画布了，点开看看");
                }
                Err(err) => {
                    let _ = set_task_status(db, task_id, "failed", Some(&err), None);
                    notify(&app, "生成失败", &clip_for_notify(&err));
                }
            }
        }
        Err(err) => {
            if task_is_cancelled(db, task_id) || err.contains("任务已取消") {
                return Ok(());
            }
            let _ = set_task_status(db, task_id, "failed", Some(&err), None);
            notify(&app, "生成失败", &clip_for_notify(&err));
        }
    }
    Ok(())
}

/// 把一段结果视频落成节点：存 MP4 → 建 video 节点 → 连参考线。
///
/// 画布节点没有单独的 `video_blob_key` 列：上传视频也是把原文件写进
/// `image_blob_key`，播放走 `originalUrl`。生成结果沿用同一套字段。
fn land_video_result_node(
    db: &Db,
    task: &crate::db::GenTask,
    bytes: &[u8],
    mime: &str,
    duration_sec: f64,
) -> Result<String, String> {
    let node_id = new_id();
    let ext = media::guess_ext(Some(mime), Some("result.mp4"));
    let original_key = media::save_original(&db.data_dir, &task.board_id, &node_id, &ext, bytes)?;

    let ratio = task.ratio.clone().unwrap_or_else(|| "16:9".into());
    let (natural_w, natural_h) = if task.provider.as_deref() == Some("kling") {
        crate::kling::size_for_video_ratio(&ratio)
    } else {
        crate::seedance::size_for_ratio(&ratio)
    };
    let (w, media_h) = fit_size(natural_w, natural_h, 420.0, 600.0);
    let h = media_h + 34.0;
    let (base_x, base_y, max_z) = result_anchor(db, &task.board_id, task);

    let node = CanvasNode {
        id: node_id.clone(),
        board_id: task.board_id.clone(),
        kind: "video".into(),
        title: "生成结果".into(),
        body: String::new(),
        status: Some("candidate".into()),
        x: base_x,
        y: base_y,
        w,
        h,
        z: max_z + 1,
        preset_key: None,
        image_blob_key: Some(original_key.clone()),
        thumb_blob_key: None,
        orig_filename: Some(format!("{node_id}.{ext}")),
        mime: Some(mime.to_string()),
        natural_w: Some(natural_w),
        natural_h: Some(natural_h),
        group_id: None,
        stack_id: None,
        stack_order: 0,
        locked: false,
        pin_color: None,
        task_id: Some(task.id.clone()),
        prompt: None,
        ratio: task.ratio.clone(),
        ref_node_ids: task.ref_node_ids.clone(),
        checklist: Some(serde_json::json!({})),
        duration_sec: Some(duration_sec),
        poster_blob_key: None,
        generated_at: Some(now_ms()),
    };

    let write = (|| -> Result<(), String> {
        let conn = db.lock();
        db::upsert_node(&conn, &node)?;
        for from in &task.ref_node_ids {
            if from.starts_with("asset:") {
                continue;
            }
            db::create_edge(&conn, &task.board_id, from, &node_id, "参考")?;
        }
        db::touch_board(&conn, &task.board_id, now_ms())?;
        Ok(())
    })();
    if let Err(err) = write {
        let _ = media::delete_blob(&db.data_dir, &original_key);
        let conn = db.lock();
        let _ = db::delete_nodes(&conn, &task.board_id, &[node_id.clone()]);
        return Err(err);
    }
    Ok(node_id)
}

/// 读图片真实尺寸（失败时退回 1024²）。
fn image_size(bytes: &[u8]) -> (i64, i64) {
    match image::load_from_memory(bytes) {
        Ok(img) => (img.width() as i64, img.height() as i64),
        Err(_) => (1024, 1024),
    }
}

/// 按最大宽高约束等比缩放，最小宽 200（与上传规则一致）。
fn fit_size(natural_w: i64, natural_h: i64, max_w: f64, max_h: f64) -> (f64, f64) {
    if natural_w <= 0 || natural_h <= 0 {
        return (max_w, max_w);
    }
    let scale = (max_w / natural_w as f64)
        .min(max_h / natural_h as f64)
        .min(1.0);
    let mut w = natural_w as f64 * scale;
    let mut h = natural_h as f64 * scale;
    if w < 200.0 {
        w = 200.0;
        h = 200.0 * natural_h as f64 / natural_w as f64;
    }
    (w.round(), h.round())
}

/// 启动时把上次没跑完的任务重新排上（进程死掉时 generating 的会重跑）。
pub fn resume_pending(db: &Db, app: Option<tauri::AppHandle>) -> Result<usize, String> {
    let tasks = {
        let conn = db.lock();
        db::list_tasks_needing_run(&conn)?
    };
    let count = tasks.len();
    for task in tasks {
        let db = db.clone();
        let task_id = task.id.clone();
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(err) = run_image_task(&db, &task_id, app) {
                eprintln!("[queue] 恢复任务 {task_id} 失败: {err}");
            }
        });
    }
    Ok(count)
}

/// 供 media 层复用（避免 dead_code 警告）。
pub fn data_dir_of(db: &Db) -> &Path {
    &db.data_dir
}
