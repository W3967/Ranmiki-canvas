// P024：豆包（火山方舟 Ark）Seedance 异步视频通道。
//
// 官方契约（2026-12 文档）：
//   创建  POST {base}/contents/generations/tasks
//   查询  GET  {base}/contents/generations/tasks/{id}
//   Authorization: Bearer <ARK_API_KEY>
//
// 创建体：
//   { model, content, ratio, duration, watermark: false }
//   content 第一项永远是 { type: "text", text: prompt }。
//   参考图映射（首帧 / 首尾帧 与 参考图 三种场景官方互斥，不能混 role）：
//     0 张 → 纯文生视频，只有 text
//     1 张 → 图1 作为 first_frame
//     2 张 → 图1 first_frame，图2 last_frame
//     3 张及以上 → 全部 reference_image（全模态参考；多出来的不截成首尾帧）
//
// 时长：跟画布已有档位对齐 —— short=5、medium=10、long=15 秒。
// 默认模型 doubao-seedance-2-0-260128（duration 取值 [4,15]，三档都能过）。
// 账号开通的型号会变，用 STAR_CANVAS_ARK_VIDEO_MODEL 或 settings.json 的
// arkVideoModel 覆盖。
use crate::media;
use crate::secrets;
use crate::settings;
use base64::Engine as _;
use serde_json::{json, Value};
use std::path::Path;
use std::time::{Duration, Instant};

/// 默认视频模型。选 2.0 是因为画布「长 · 约15秒」落在它的 [4,15] 区间里；
/// 1.5 系列常见只吃 5/10 秒，拿来当默认会让「长」档直接 400。
pub const DEFAULT_VIDEO_MODEL: &str = "doubao-seedance-2-0-260128";

pub struct SeedanceConfig {
    pub base_url: String,
    pub model: String,
    pub timeout: Duration,
    pub poll_interval: Duration,
}

impl SeedanceConfig {
    pub fn from_env() -> Self {
        Self::from_env_and_settings(None)
    }

    /// 模型优先级：环境变量 > settings.json 的 arkVideoModel > 默认值。
    pub fn from_env_and_dir(data_dir: &Path) -> Self {
        let loaded = settings::load(data_dir);
        Self::from_env_and_settings(loaded.ark_video_model.as_deref())
    }

    fn from_env_and_settings(settings_model: Option<&str>) -> Self {
        let timeout_ms = std::env::var("STAR_CANVAS_ARK_VIDEO_TIMEOUT_MS")
            .ok()
            .and_then(|raw| raw.parse::<u64>().ok())
            .unwrap_or(600_000);
        let poll_ms = std::env::var("STAR_CANVAS_ARK_VIDEO_POLL_MS")
            .ok()
            .and_then(|raw| raw.parse::<u64>().ok())
            .unwrap_or(3_000)
            .max(10);
        let model = std::env::var("STAR_CANVAS_ARK_VIDEO_MODEL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .or_else(|| {
                settings_model
                    .map(|v| v.trim().to_string())
                    .filter(|v| !v.is_empty())
            })
            .unwrap_or_else(|| DEFAULT_VIDEO_MODEL.into());
        Self {
            base_url: std::env::var("STAR_CANVAS_ARK_BASE")
                .unwrap_or_else(|_| "https://ark.cn-beijing.volces.com/api/v3".into())
                .trim_end_matches('/')
                .to_string(),
            model,
            timeout: Duration::from_millis(timeout_ms),
            poll_interval: Duration::from_millis(poll_ms),
        }
    }
}

pub struct SeedanceRequest {
    pub prompt: String,
    pub ratio: String,
    /// 参考图原始字节，顺序 = 用户看到的图1、图2…
    pub ref_images: Vec<(String, Vec<u8>)>,
    pub duration_tier: String,
}

pub struct SeedanceVideo {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub duration_sec: f64,
}

/// 画布时长档 → 秒。和 ChatDrawer / enqueue_media_message 的 5 / 10 / 15 一致。
pub fn duration_seconds(tier: &str) -> i64 {
    match tier {
        "short" => 5,
        "long" => 15,
        _ => 10,
    }
}

/// Seedance 只接受 16:9 / 4:3 / 1:1 / 3:4 / 9:16 / 21:9。
/// 画布多出来的比例收到最近的一档，避免整单 400。
pub fn ratio_for_seedance(ratio: &str) -> &'static str {
    match ratio {
        "16:9" => "16:9",
        "4:3" => "4:3",
        "1:1" => "1:1",
        "3:4" => "3:4",
        "9:16" => "9:16",
        "21:9" => "21:9",
        "3:2" | "5:4" => "4:3",
        "2:3" | "4:5" => "3:4",
        "9:21" => "9:16",
        _ => "16:9",
    }
}

/// 720p 档官方像素，用来给结果节点写 natural_w / natural_h。
pub fn size_for_ratio(ratio: &str) -> (i64, i64) {
    match ratio_for_seedance(ratio) {
        "16:9" => (1280, 720),
        "4:3" => (1112, 834),
        "3:4" => (834, 1112),
        "9:16" => (720, 1280),
        "21:9" => (1470, 630),
        _ => (960, 960),
    }
}

/// 参考图 → content 里的 image_url 项。映射规则见文件头注释。
pub fn image_roles(count: usize) -> Vec<&'static str> {
    match count {
        0 => vec![],
        1 => vec!["first_frame"],
        2 => vec!["first_frame", "last_frame"],
        n => vec!["reference_image"; n],
    }
}

pub fn build_content(prompt: &str, ref_images: &[(String, Vec<u8>)]) -> Vec<Value> {
    let mut content = vec![json!({ "type": "text", "text": prompt })];
    let roles = image_roles(ref_images.len());
    for (index, (_, bytes)) in ref_images.iter().enumerate() {
        let mime = media::sniff_image_mime(bytes);
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        content.push(json!({
            "type": "image_url",
            "image_url": { "url": format!("data:{mime};base64,{b64}") },
            "role": roles.get(index).copied().unwrap_or("reference_image"),
        }));
    }
    content
}

pub fn build_request_body(config: &SeedanceConfig, req: &SeedanceRequest) -> Value {
    json!({
        "model": config.model,
        "content": build_content(&req.prompt, &req.ref_images),
        "ratio": ratio_for_seedance(&req.ratio),
        "duration": duration_seconds(&req.duration_tier),
        "watermark": false,
    })
}

/// 生成一段视频。轮询期间反复问 `is_cancelled`；取消则立刻停，返回「任务已取消」。
pub fn generate_with_cancel(
    data_dir: &Path,
    config: &SeedanceConfig,
    req: &SeedanceRequest,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<SeedanceVideo, String> {
    if is_cancelled() {
        return Err("任务已取消".into());
    }
    let key = secrets::open_ark(data_dir)?
        .ok_or_else(|| "还没有配置豆包（火山方舟）密钥".to_string())?;

    let body = build_request_body(config, req);
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(60))
        .build();

    let created = post_json(
        &agent,
        &format!("{}/contents/generations/tasks", config.base_url),
        &key,
        &body,
    )?;
    let task_id = created
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            redact(
                &key,
                &format!("豆包视频任务没有返回 id: {}", clip(&created.to_string(), 200)),
            )
        })?
        .to_string();

    let deadline = Instant::now() + config.timeout;
    loop {
        if is_cancelled() {
            return Err("任务已取消".into());
        }
        if Instant::now() >= deadline {
            return Err("豆包视频生成超时".into());
        }

        let polled = get_json(
            &agent,
            &format!(
                "{}/contents/generations/tasks/{}",
                config.base_url, task_id
            ),
            &key,
        )?;
        let status = polled
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();

        match status.as_str() {
            "queued" | "running" => {
                sleep_cancellable(config.poll_interval, is_cancelled)?;
            }
            "succeeded" => {
                if is_cancelled() {
                    return Err("任务已取消".into());
                }
                let video_url = polled
                    .pointer("/content/video_url")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "豆包视频成功了但没有 video_url".to_string())?;
                let bytes = download_video(&agent, video_url)?;
                if !looks_like_video(&bytes) {
                    return Err("豆包视频下载结果不是视频文件".into());
                }
                let mime = sniff_video_mime(&bytes).to_string();
                let duration_sec = polled
                    .get("duration")
                    .and_then(|v| v.as_f64().or_else(|| v.as_i64().map(|n| n as f64)))
                    .unwrap_or_else(|| duration_seconds(&req.duration_tier) as f64);
                return Ok(SeedanceVideo {
                    bytes,
                    mime,
                    duration_sec,
                });
            }
            "failed" | "expired" | "cancelled" => {
                return Err(redact(&key, &describe_task_error(&status, &polled)));
            }
            other => {
                return Err(redact(
                    &key,
                    &format!("豆包视频任务状态无法识别: {other}"),
                ));
            }
        }
    }
}

pub fn looks_like_video(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return false;
    }
    let head = &bytes[..bytes.len().min(64)];
    if head.starts_with(b"<")
        || head.starts_with(b"<!DOCTYPE")
        || head.starts_with(b"<!doctype")
        || head.windows(5).any(|w| w.eq_ignore_ascii_case(b"<html"))
    {
        return false;
    }
    sniff_video_mime_opt(bytes).is_some()
}

pub fn sniff_video_mime(bytes: &[u8]) -> &'static str {
    sniff_video_mime_opt(bytes).unwrap_or("video/mp4")
}

fn sniff_video_mime_opt(bytes: &[u8]) -> Option<&'static str> {
    // ISO BMFF：第 4–8 字节是 `ftyp`（MP4 / MOV 都走这个盒子）
    if bytes.len() >= 8 && &bytes[4..8] == b"ftyp" {
        if bytes.len() >= 12 && (&bytes[8..12] == b"qt  " || &bytes[8..11] == b"qt ") {
            return Some("video/quicktime");
        }
        return Some("video/mp4");
    }
    // WebM / Matroska EBML
    if bytes.len() >= 4 && bytes[0] == 0x1A && bytes[1] == 0x45 && bytes[2] == 0xDF && bytes[3] == 0xA3
    {
        return Some("video/webm");
    }
    None
}

fn post_json(agent: &ureq::Agent, url: &str, key: &str, body: &Value) -> Result<Value, String> {
    let response = agent
        .post(url)
        .set("Authorization", &format!("Bearer {key}"))
        .set("Content-Type", "application/json")
        .send_string(&body.to_string());
    parse_http(key, response)
}

fn get_json(agent: &ureq::Agent, url: &str, key: &str) -> Result<Value, String> {
    let response = agent
        .get(url)
        .set("Authorization", &format!("Bearer {key}"))
        .call();
    parse_http(key, response)
}

fn parse_http(key: &str, response: Result<ureq::Response, ureq::Error>) -> Result<Value, String> {
    let response = match response {
        Ok(r) => r,
        Err(ureq::Error::Status(code, resp)) => {
            let snippet = resp.into_string().unwrap_or_default();
            return Err(redact(key, &describe_http_error(code, &snippet)));
        }
        Err(ureq::Error::Transport(err)) => {
            let text = err.to_string();
            if text.to_ascii_lowercase().contains("timed") || text.contains("timeout") {
                return Err("豆包视频请求超时".into());
            }
            return Err(redact(key, &format!("豆包视频请求失败: {}", clip(&text, 200))));
        }
    };
    let text = response
        .into_string()
        .map_err(|e| format!("读豆包视频响应失败: {e}"))?;
    let parsed: Value = serde_json::from_str(&text)
        .map_err(|_| redact(key, &format!("豆包视频响应不是 JSON: {}", clip(&text, 200))))?;
    if let Some(err) = parsed.get("error") {
        if !err.is_null() {
            return Err(redact(key, &describe_task_error("failed", &parsed)));
        }
    }
    Ok(parsed)
}

fn download_video(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let response = agent
        .get(url)
        .call()
        .map_err(|e| format!("下载豆包视频失败: {e}"))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .read_to_end(&mut bytes)
        .map_err(|e| format!("读豆包视频失败: {e}"))?;
    if bytes.is_empty() {
        return Err("豆包视频是空的".into());
    }
    Ok(bytes)
}

fn describe_http_error(code: u16, body: &str) -> String {
    if let Ok(parsed) = serde_json::from_str::<Value>(body) {
        if parsed.get("error").is_some() {
            return describe_task_error(&format!("HTTP {code}"), &parsed);
        }
    }
    let hint = match code {
        401 => "（API Key 无效或没配置）",
        403 => "（没有该视频模型的权限，或未开通）",
        429 => "（限流或余额不足）",
        400 => "（请求参数不被接受，可能模型 ID、时长或参考图 role 不对）",
        _ => "",
    };
    format!("豆包视频返回 {code}{hint}: {}", clip(body, 300))
}

fn describe_task_error(status: &str, parsed: &Value) -> String {
    let code = parsed
        .pointer("/error/code")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let message = parsed
        .pointer("/error/message")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !message.is_empty() {
        if code.is_empty() {
            format!("豆包视频{status}: {message}")
        } else {
            format!("豆包视频{status} ({code}): {message}")
        }
    } else if !code.is_empty() {
        format!("豆包视频{status}: {code}")
    } else {
        format!("豆包视频任务{status}")
    }
}

fn sleep_cancellable(interval: Duration, is_cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    let step = Duration::from_millis(40);
    let mut waited = Duration::ZERO;
    while waited < interval {
        if is_cancelled() {
            return Err("任务已取消".into());
        }
        let slice = step.min(interval - waited);
        std::thread::sleep(slice);
        waited += slice;
    }
    Ok(())
}

fn redact(key: &str, message: &str) -> String {
    if key.is_empty() {
        return message.to_string();
    }
    message.replace(key, "[redacted]")
}

fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    text.chars().take(max_chars).collect()
}
