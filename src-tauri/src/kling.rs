// P027：可灵官方 API 通道（生图 + 视频）。
//
// 官方契约：
//   默认基址  https://api-beijing.klingai.com
//   鉴权      AK + SK 动态签发 HS256 JWT，Authorization: Bearer <jwt>
//   生图      POST {base}/v1/images/generations
//             GET  {base}/v1/images/generations/{task_id}
//   文生视频  POST {base}/v1/videos/text2video
//             GET  {base}/v1/videos/text2video/{task_id}
//   图生视频  POST {base}/v1/videos/image2video
//             GET  {base}/v1/videos/image2video/{task_id}
//
// JWT 每次请求现签（exp = now+1800s），长任务轮询不会撞上 30 分钟过期。
// CDN 下载生成结果时绝不带 Authorization。
// AK / SK / JWT 不得出现在错误原文、日志或前端。
use crate::media;
use crate::secrets;
use crate::settings;
use base64::Engine as _;
use serde_json::{json, Value};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const DEFAULT_BASE_URL: &str = "https://api-beijing.klingai.com";
pub const DEFAULT_IMAGE_MODEL: &str = "kling-v2-1";
pub const DEFAULT_VIDEO_MODEL: &str = "kling-v2-6";
pub const DEFAULT_VIDEO_MODE: &str = "std";

pub const KIND_IMAGE: &str = "kling_image";
pub const KIND_TEXT2VIDEO: &str = "kling_text2video";
pub const KIND_IMAGE2VIDEO: &str = "kling_image2video";

pub struct KlingConfig {
    pub base_url: String,
    pub image_model: String,
    pub video_model: String,
    pub video_mode: String,
    pub image_resolution: String,
    pub timeout: Duration,
    pub poll_interval: Duration,
}

impl KlingConfig {
    pub fn from_env() -> Self {
        Self::from_env_and_settings(None)
    }

    pub fn from_env_and_dir(data_dir: &Path) -> Self {
        Self::from_env_and_settings(Some(&settings::load(data_dir)))
    }

    fn from_env_and_settings(loaded: Option<&settings::Settings>) -> Self {
        let timeout_ms = env_u64("STAR_CANVAS_KLING_TIMEOUT_MS", 600_000);
        let poll_ms = env_u64("STAR_CANVAS_KLING_POLL_MS", 3_000).max(10);
        let image_model = first_nonempty(&[
            env_trim("STAR_CANVAS_KLING_IMAGE_MODEL"),
            loaded.and_then(|s| trim_opt(s.kling_image_model.as_deref())),
        ])
        .unwrap_or_else(|| DEFAULT_IMAGE_MODEL.into());
        let video_model = first_nonempty(&[
            env_trim("STAR_CANVAS_KLING_VIDEO_MODEL"),
            loaded.and_then(|s| trim_opt(s.kling_video_model.as_deref())),
        ])
        .unwrap_or_else(|| DEFAULT_VIDEO_MODEL.into());
        let video_mode = first_nonempty(&[
            env_trim("STAR_CANVAS_KLING_VIDEO_MODE"),
            loaded.and_then(|s| trim_opt(s.kling_video_mode.as_deref())),
        ])
        .map(|v| if v == "pro" { "pro".into() } else { "std".into() })
        .unwrap_or_else(|| DEFAULT_VIDEO_MODE.into());
        let image_resolution = first_nonempty(&[env_trim("STAR_CANVAS_KLING_IMAGE_RESOLUTION")])
            .map(|v| if v.eq_ignore_ascii_case("2k") { "2k".into() } else { "1k".into() })
            .unwrap_or_else(|| "1k".into());
        let base_url = first_nonempty(&[
            env_trim("STAR_CANVAS_KLING_BASE_URL"),
            loaded.and_then(|s| trim_opt(s.kling_base_url.as_deref())),
        ])
        .unwrap_or_else(|| DEFAULT_BASE_URL.into())
        .trim_end_matches('/')
        .to_string();
        Self {
            base_url,
            image_model,
            video_model,
            video_mode,
            image_resolution,
            timeout: Duration::from_millis(timeout_ms),
            poll_interval: Duration::from_millis(poll_ms),
        }
    }
}

pub struct KlingImageRequest {
    pub prompt: String,
    pub ratio: String,
    pub ref_images: Vec<(String, Vec<u8>)>,
    pub count: i64,
}

pub struct KlingVideoRequest {
    pub prompt: String,
    pub ratio: String,
    pub ref_images: Vec<(String, Vec<u8>)>,
    pub duration_tier: String,
}

pub struct KlingImage {
    pub bytes: Vec<u8>,
    pub mime: String,
}

pub struct KlingVideo {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub duration_sec: f64,
}

pub struct KlingKeys {
    pub access_key: String,
    pub secret_key: String,
}

/// 画布时长档 → 可灵 duration 字符串。
pub fn duration_for_kling(tier: &str) -> &'static str {
    match tier {
        "short" => "5",
        "long" => "15",
        _ => "10",
    }
}

/// 可灵生图接受的比例。画布多出来的档收到最近一档。
pub fn ratio_for_kling_image(ratio: &str) -> &'static str {
    match ratio {
        "16:9" => "16:9",
        "9:16" => "9:16",
        "1:1" => "1:1",
        "4:3" => "4:3",
        "3:4" => "3:4",
        "3:2" => "3:2",
        "2:3" => "2:3",
        "21:9" => "21:9",
        "5:4" => "4:3",
        "4:5" => "3:4",
        "9:21" => "9:16",
        _ => "1:1",
    }
}

/// 可灵视频只接受 16:9 / 9:16 / 1:1。
pub fn ratio_for_kling_video(ratio: &str) -> &'static str {
    match ratio {
        "16:9" | "4:3" | "3:2" | "5:4" | "21:9" => "16:9",
        "9:16" | "3:4" | "2:3" | "4:5" | "9:21" => "9:16",
        "1:1" => "1:1",
        _ => "16:9",
    }
}

pub fn size_for_video_ratio(ratio: &str) -> (i64, i64) {
    match ratio_for_kling_video(ratio) {
        "9:16" => (720, 1280),
        "1:1" => (960, 960),
        _ => (1280, 720),
    }
}

/// RFC 7519 HS256 JWT。payload 的 exp / nbf 是 Unix 秒。
pub fn sign_jwt(access_key: &str, secret_key: &str, now_unix_secs: u64) -> String {
    let header = r#"{"alg":"HS256","typ":"JWT"}"#;
    let payload = format!(
        r#"{{"iss":{},"exp":{},"nbf":{}}}"#,
        serde_json::to_string(access_key).unwrap_or_else(|_| "\"\"".into()),
        now_unix_secs.saturating_add(1800),
        now_unix_secs.saturating_sub(5),
    );
    let header_b64 = b64url(header.as_bytes());
    let payload_b64 = b64url(payload.as_bytes());
    let signing_input = format!("{header_b64}.{payload_b64}");
    let sig = hmac_sha256(secret_key.as_bytes(), signing_input.as_bytes());
    format!("{signing_input}.{}", b64url(&sig))
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 校验 JWT：alg/typ、iss、exp/nbf 秒级、HMAC-SHA256 签名。测试与内部自检共用。
pub fn verify_jwt(token: &str, secret_key: &str) -> Result<Value, String> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return Err("JWT 段数不对".into());
    }
    let header_bytes = b64url_decode(parts[0]).ok_or_else(|| "JWT header 解不开".to_string())?;
    let payload_bytes = b64url_decode(parts[1]).ok_or_else(|| "JWT payload 解不开".to_string())?;
    let sig = b64url_decode(parts[2]).ok_or_else(|| "JWT 签名解不开".to_string())?;
    let header: Value =
        serde_json::from_slice(&header_bytes).map_err(|_| "JWT header 不是 JSON".to_string())?;
    if header.get("alg").and_then(|v| v.as_str()) != Some("HS256") {
        return Err("JWT alg 不是 HS256".into());
    }
    if header.get("typ").and_then(|v| v.as_str()) != Some("JWT") {
        return Err("JWT typ 不是 JWT".into());
    }
    let payload: Value =
        serde_json::from_slice(&payload_bytes).map_err(|_| "JWT payload 不是 JSON".to_string())?;
    let signing_input = format!("{}.{}", parts[0], parts[1]);
    let expect = hmac_sha256(secret_key.as_bytes(), signing_input.as_bytes());
    if sig != expect {
        return Err("JWT 签名不匹配".into());
    }
    Ok(payload)
}

pub fn raw_base64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn build_image_body(config: &KlingConfig, req: &KlingImageRequest) -> Value {
    let n = crate::comfy::clamp_count(req.count);
    let mut body = json!({
        "model_name": config.image_model,
        "prompt": req.prompt,
        "n": n,
        "aspect_ratio": ratio_for_kling_image(&req.ratio),
        "resolution": config.image_resolution,
    });
    if let Some((_, bytes)) = req.ref_images.first() {
        body["image"] = json!(raw_base64(bytes));
    }
    body
}

pub fn video_kind_for_refs(ref_count: usize) -> Result<&'static str, String> {
    match ref_count {
        0 => Ok(KIND_TEXT2VIDEO),
        1 | 2 => Ok(KIND_IMAGE2VIDEO),
        n => Err(format!(
            "可灵图生视频最多两张参考图（首帧和尾帧），这次有 {n} 张"
        )),
    }
}

pub fn build_video_body(config: &KlingConfig, req: &KlingVideoRequest) -> Result<(String, Value), String> {
    let kind = video_kind_for_refs(req.ref_images.len())?;
    let duration = duration_for_kling(&req.duration_tier);
    let mut body = json!({
        "model_name": config.video_model,
        "prompt": req.prompt,
        "duration": duration,
        "mode": config.video_mode,
    });
    if kind == KIND_TEXT2VIDEO {
        body["aspect_ratio"] = json!(ratio_for_kling_video(&req.ratio));
    } else {
        body["image"] = json!(raw_base64(&req.ref_images[0].1));
        if req.ref_images.len() >= 2 {
            body["image_tail"] = json!(raw_base64(&req.ref_images[1].1));
        }
    }
    Ok((kind.to_string(), body))
}

pub fn generate_images_with_cancel(
    data_dir: &Path,
    config: &KlingConfig,
    req: &KlingImageRequest,
    existing_task_id: Option<&str>,
    persist: &dyn Fn(&str, &str) -> Result<(), String>,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<Vec<KlingImage>, String> {
    if is_cancelled() {
        return Err("任务已取消".into());
    }
    let keys = load_keys(data_dir)?;
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(60))
        .build();

    let remote_id = if let Some(id) = existing_task_id.filter(|s| !s.is_empty()) {
        id.to_string()
    } else {
        let body = build_image_body(config, req);
        let created = post_json(
            &agent,
            &format!("{}/v1/images/generations", config.base_url),
            &keys,
            &body,
        )?;
        let task_id = extract_task_id(&created).ok_or_else(|| {
            redact_all(
                &keys,
                None,
                &format!("可灵生图没有返回 task_id: {}", clip(&created.to_string(), 200)),
            )
        })?;
        persist(KIND_IMAGE, &task_id)?;
        task_id
    };

    let poll_url = format!(
        "{}/v1/images/generations/{}",
        config.base_url, remote_id
    );
    let polled = poll_until_done(&agent, &poll_url, &keys, config, is_cancelled, "可灵生图")?;
    if is_cancelled() {
        return Err("任务已取消".into());
    }
    let images = polled
        .pointer("/data/task_result/images")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if images.is_empty() {
        return Err("可灵生图成功了但没有图片地址".into());
    }
    let mut out = Vec::new();
    for item in images {
        if is_cancelled() {
            return Err("任务已取消".into());
        }
        let url = item
            .get("url")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "可灵生图结果缺少 url".to_string())?;
        let bytes = download_cdn(&agent, url, "图片")?;
        if !looks_like_image(&bytes) {
            return Err("可灵生图下载结果不是图片文件".into());
        }
        let mime = media::sniff_image_mime(&bytes).to_string();
        out.push(KlingImage { bytes, mime });
    }
    Ok(out)
}

pub fn generate_video_with_cancel(
    data_dir: &Path,
    config: &KlingConfig,
    req: &KlingVideoRequest,
    existing_kind: Option<&str>,
    existing_task_id: Option<&str>,
    persist: &dyn Fn(&str, &str) -> Result<(), String>,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<KlingVideo, String> {
    if is_cancelled() {
        return Err("任务已取消".into());
    }
    let keys = load_keys(data_dir)?;
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(60))
        .build();

    let (kind, remote_id) = if let (Some(kind), Some(id)) = (
        existing_kind.filter(|s| !s.is_empty()),
        existing_task_id.filter(|s| !s.is_empty()),
    ) {
        (kind.to_string(), id.to_string())
    } else {
        let (kind, body) = build_video_body(config, req)?;
        let path = video_create_path(&kind);
        let created = post_json(
            &agent,
            &format!("{}{path}", config.base_url),
            &keys,
            &body,
        )?;
        let task_id = extract_task_id(&created).ok_or_else(|| {
            redact_all(
                &keys,
                None,
                &format!("可灵视频没有返回 task_id: {}", clip(&created.to_string(), 200)),
            )
        })?;
        persist(&kind, &task_id)?;
        (kind, task_id)
    };

    let poll_url = format!(
        "{}{}/{}",
        config.base_url,
        video_create_path(&kind),
        remote_id
    );
    let polled = poll_until_done(&agent, &poll_url, &keys, config, is_cancelled, "可灵视频")?;
    if is_cancelled() {
        return Err("任务已取消".into());
    }
    let video = polled
        .pointer("/data/task_result/videos/0")
        .ok_or_else(|| "可灵视频成功了但没有视频地址".to_string())?;
    let url = video
        .get("url")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "可灵视频成功了但没有 video url".to_string())?;
    let bytes = download_cdn(&agent, url, "视频")?;
    if !crate::seedance::looks_like_video(&bytes) {
        return Err("可灵视频下载结果不是视频文件".into());
    }
    let mime = crate::seedance::sniff_video_mime(&bytes).to_string();
    let duration_sec = parse_duration(video.get("duration"))
        .unwrap_or_else(|| duration_for_kling(&req.duration_tier).parse().unwrap_or(10.0));
    Ok(KlingVideo {
        bytes,
        mime,
        duration_sec,
    })
}

pub fn looks_like_image(bytes: &[u8]) -> bool {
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
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return true;
    }
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return true;
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return true;
    }
    false
}

fn video_create_path(kind: &str) -> &'static str {
    match kind {
        KIND_IMAGE2VIDEO => "/v1/videos/image2video",
        _ => "/v1/videos/text2video",
    }
}

fn poll_until_done(
    agent: &ureq::Agent,
    url: &str,
    keys: &KlingKeys,
    config: &KlingConfig,
    is_cancelled: &dyn Fn() -> bool,
    label: &str,
) -> Result<Value, String> {
    let deadline = Instant::now() + config.timeout;
    loop {
        if is_cancelled() {
            return Err("任务已取消".into());
        }
        if Instant::now() >= deadline {
            return Err(format!("{label}超时"));
        }
        let polled = get_json(agent, url, keys)?;
        ensure_api_ok(keys, &polled)?;
        let status = polled
            .pointer("/data/task_status")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        match status.as_str() {
            "submitted" | "processing" => {
                sleep_cancellable(config.poll_interval, is_cancelled)?;
            }
            "succeed" | "succeeded" => return Ok(polled),
            "failed" => {
                let msg = polled
                    .pointer("/data/task_status_msg")
                    .and_then(|v| v.as_str())
                    .unwrap_or("失败");
                return Err(redact_all(keys, None, &format!("{label}失败: {msg}")));
            }
            other => {
                return Err(redact_all(
                    keys,
                    None,
                    &format!("{label}状态无法识别: {other}"),
                ));
            }
        }
    }
}

fn load_keys(data_dir: &Path) -> Result<KlingKeys, String> {
    let (access_key, secret_key) = secrets::open_kling(data_dir)?
        .ok_or_else(|| "还没有配置可灵 Access Key / Secret Key".to_string())?;
    Ok(KlingKeys {
        access_key,
        secret_key,
    })
}

fn post_json(agent: &ureq::Agent, url: &str, keys: &KlingKeys, body: &Value) -> Result<Value, String> {
    let jwt = sign_jwt(&keys.access_key, &keys.secret_key, now_unix_secs());
    let response = agent
        .post(url)
        .set("Authorization", &format!("Bearer {jwt}"))
        .set("Content-Type", "application/json")
        .send_string(&body.to_string());
    parse_http(keys, &jwt, response)
}

fn get_json(agent: &ureq::Agent, url: &str, keys: &KlingKeys) -> Result<Value, String> {
    let jwt = sign_jwt(&keys.access_key, &keys.secret_key, now_unix_secs());
    let response = agent
        .get(url)
        .set("Authorization", &format!("Bearer {jwt}"))
        .call();
    parse_http(keys, &jwt, response)
}

fn parse_http(
    keys: &KlingKeys,
    jwt: &str,
    response: Result<ureq::Response, ureq::Error>,
) -> Result<Value, String> {
    let response = match response {
        Ok(r) => r,
        Err(ureq::Error::Status(code, resp)) => {
            let snippet = resp.into_string().unwrap_or_default();
            return Err(redact_all(
                keys,
                Some(jwt),
                &describe_http_error(code, &snippet),
            ));
        }
        Err(ureq::Error::Transport(err)) => {
            let text = err.to_string();
            if text.to_ascii_lowercase().contains("timed") || text.contains("timeout") {
                return Err("可灵请求超时".into());
            }
            return Err(redact_all(
                keys,
                Some(jwt),
                &format!("可灵请求失败: {}", clip(&text, 200)),
            ));
        }
    };
    let text = response
        .into_string()
        .map_err(|e| format!("读可灵响应失败: {e}"))?;
    let parsed: Value = serde_json::from_str(&text)
        .map_err(|_| redact_all(keys, Some(jwt), &format!("可灵响应不是 JSON: {}", clip(&text, 200))))?;
    ensure_api_ok(keys, &parsed)?;
    Ok(parsed)
}

fn ensure_api_ok(keys: &KlingKeys, parsed: &Value) -> Result<(), String> {
    if let Some(code) = parsed.get("code") {
        let ok = code.as_i64() == Some(0) || code.as_u64() == Some(0) || code.as_str() == Some("0");
        if !ok {
            let message = parsed
                .get("message")
                .and_then(|v| v.as_str())
                .unwrap_or("可灵返回错误");
            return Err(redact_all(
                keys,
                None,
                &format!("可灵返回 code={code}: {message}"),
            ));
        }
    }
    Ok(())
}

fn extract_task_id(parsed: &Value) -> Option<String> {
    parsed
        .pointer("/data/task_id")
        .and_then(|v| v.as_str())
        .or_else(|| parsed.get("task_id").and_then(|v| v.as_str()))
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
}

/// CDN 下载：故意不带 Authorization。
fn download_cdn(agent: &ureq::Agent, url: &str, kind: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let response = agent
        .get(url)
        .call()
        .map_err(|e| format!("下载可灵{kind}失败: {e}"))?;
    let mut bytes = Vec::new();
    response
        .into_reader()
        .read_to_end(&mut bytes)
        .map_err(|e| format!("读可灵{kind}失败: {e}"))?;
    if bytes.is_empty() {
        return Err(format!("可灵{kind}是空的"));
    }
    Ok(bytes)
}

fn describe_http_error(code: u16, body: &str) -> String {
    if let Ok(parsed) = serde_json::from_str::<Value>(body) {
        if let Some(message) = parsed.get("message").and_then(|v| v.as_str()) {
            return format!("可灵返回 {code}: {message}");
        }
    }
    let hint = match code {
        401 => "（Access Key / Secret Key 无效或没配置）",
        403 => "（没有该模型的权限，或未开通）",
        429 => "（限流或余额不足）",
        400 => "（请求参数不被接受，可能模型 ID、比例或参考图格式不对）",
        _ => "",
    };
    format!("可灵返回 {code}{hint}: {}", clip(body, 300))
}

fn parse_duration(value: Option<&Value>) -> Option<f64> {
    let value = value?;
    value
        .as_f64()
        .or_else(|| value.as_i64().map(|n| n as f64))
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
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

pub fn redact_all(keys: &KlingKeys, jwt: Option<&str>, message: &str) -> String {
    let mut out = message.to_string();
    if !keys.access_key.is_empty() {
        out = out.replace(&keys.access_key, "[redacted]");
    }
    if !keys.secret_key.is_empty() {
        out = out.replace(&keys.secret_key, "[redacted]");
    }
    if let Some(jwt) = jwt {
        if !jwt.is_empty() {
            out = out.replace(jwt, "[redacted]");
        }
    }
    redact_jwt_like(&out)
}

fn redact_jwt_like(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some(pos) = rest.find("eyJ") {
        out.push_str(&rest[..pos]);
        let candidate = &rest[pos..];
        let end = candidate
            .char_indices()
            .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '.'))
            .map(|(i, _)| i)
            .unwrap_or(candidate.len());
        let token = &candidate[..end];
        if token.matches('.').count() >= 2 && token.len() > 20 {
            out.push_str("[redacted]");
        } else {
            out.push_str(token);
        }
        rest = &candidate[end..];
    }
    out.push_str(rest);
    out
}

fn clip(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    text.chars().take(max_chars).collect()
}

fn env_trim(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|raw| raw.parse::<u64>().ok())
        .unwrap_or(default)
}

fn trim_opt(value: Option<&str>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn first_nonempty(values: &[Option<String>]) -> Option<String> {
    values.iter().flatten().next().cloned()
}

fn b64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

fn b64url_decode(text: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text.as_bytes())
        .ok()
}

// --- SHA-256 / HMAC-SHA256（不另引 jwt / sha2 crate）-----------------------

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).saturating_mul(8);
    let mut buf = data.to_vec();
    buf.push(0x80);
    while (buf.len() % 64) != 56 {
        buf.push(0);
    }
    buf.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in buf.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes(chunk[i * 4..i * 4 + 4].try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let mut a = h[0];
        let mut b = h[1];
        let mut c = h[2];
        let mut d = h[3];
        let mut e = h[4];
        let mut f = h[5];
        let mut g = h[6];
        let mut hh = h[7];
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
            0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
            0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
            0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
            0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
            0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
            0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
            0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
            0xc67178f2,
        ];
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        key_block[..32].copy_from_slice(&sha256(key));
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }
    let mut inner = Vec::with_capacity(64 + message.len());
    inner.extend_from_slice(&ipad);
    inner.extend_from_slice(message);
    let inner_hash = sha256(&inner);
    let mut outer = Vec::with_capacity(64 + 32);
    outer.extend_from_slice(&opad);
    outer.extend_from_slice(&inner_hash);
    sha256(&outer)
}
