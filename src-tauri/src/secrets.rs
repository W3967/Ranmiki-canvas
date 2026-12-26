// DeepSeek 密钥只活在 Rust 里。
//
// 磁盘上的 deepseek.bin 是密文，不是明文。
// Windows：包装密钥用 DPAPI（CryptProtectData），只有当前用户能解开。
// 其它系统（测试机）：包装密钥是本机随机的 32 字节，API key 仍用 ChaCha20-Poly1305
// 加密，文件里搜不到明文。设置页留给 P008，这里不把密钥交回前端。
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use std::fs;
use std::path::{Path, PathBuf};

const PAYLOAD_MAGIC: &[u8] = b"SCDK1";
const WRAP_MAGIC: &[u8] = b"SCWK1";

fn secrets_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("secrets")
}

fn payload_path(data_dir: &Path) -> PathBuf {
    secrets_dir(data_dir).join("deepseek.bin")
}

fn wrap_path(data_dir: &Path) -> PathBuf {
    secrets_dir(data_dir).join("wrap.bin")
}

pub fn configured(data_dir: &Path) -> bool {
    payload_path(data_dir).is_file()
}

/// 把密钥封进数据目录。调用方不得把密钥写进日志。
pub fn seal(data_dir: &Path, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("密钥是空的".into());
    }
    fs::create_dir_all(secrets_dir(data_dir)).map_err(|e| format!("建密钥目录失败: {e}"))?;
    let wrap = load_or_create_wrap(data_dir)?;
    let mut nonce = [0u8; 12];
    getrandom::getrandom(&mut nonce).map_err(|e| format!("生成随机数失败: {e}"))?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&wrap));
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce), key.as_bytes())
        .map_err(|_| "加密密钥失败".to_string())?;
    let mut blob = Vec::with_capacity(PAYLOAD_MAGIC.len() + nonce.len() + ciphertext.len());
    blob.extend_from_slice(PAYLOAD_MAGIC);
    blob.extend_from_slice(&nonce);
    blob.extend_from_slice(&ciphertext);
    let path = payload_path(data_dir);
    let tmp = path.with_extension("bin.importing");
    fs::write(&tmp, &blob).map_err(|e| format!("写密钥失败: {e}"))?;
    if path.exists() {
        fs::remove_file(&path).map_err(|e| format!("替换密钥失败: {e}"))?;
    }
    fs::rename(&tmp, &path).map_err(|e| format!("替换密钥失败: {e}"))?;
    Ok(())
}

pub fn open(data_dir: &Path) -> Result<Option<String>, String> {
    let path = payload_path(data_dir);
    if !path.is_file() {
        return Ok(None);
    }
    let blob = fs::read(&path).map_err(|e| format!("读密钥失败: {e}"))?;
    if blob.len() < PAYLOAD_MAGIC.len() + 12 || !blob.starts_with(PAYLOAD_MAGIC) {
        return Err("密钥文件损坏".into());
    }
    let rest = &blob[PAYLOAD_MAGIC.len()..];
    let (nonce, ciphertext) = rest.split_at(12);
    let wrap = load_or_create_wrap(data_dir)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&wrap));
    let plain = cipher
        .decrypt(Nonce::from_slice(nonce), ciphertext)
        .map_err(|_| "密钥解不开".to_string())?;
    let text = String::from_utf8(plain).map_err(|_| "密钥解不开".to_string())?;
    Ok(Some(text))
}

/// 启动时如果环境变量里有密钥，封存后立刻从进程环境里去掉。不打印密钥。
pub fn seal_from_env(data_dir: &Path) {
    let Ok(raw) = std::env::var("STAR_CANVAS_DEEPSEEK_KEY") else {
        return;
    };
    // 无论封存是否成功都从进程环境去掉，避免明文在进程里留一整次运行。
    std::env::remove_var("STAR_CANVAS_DEEPSEEK_KEY");
    let raw = raw.trim();
    if raw.is_empty() {
        return;
    }
    if let Err(err) = seal(data_dir, raw) {
        eprintln!("封存 DeepSeek 密钥失败: {err}");
    }
}

// --- P007B：豆包（火山方舟）密钥，独立的槽位 ---------------------------------

fn ark_payload_path(data_dir: &Path) -> PathBuf {
    secrets_dir(data_dir).join("ark.bin")
}

pub fn ark_configured(data_dir: &Path) -> bool {
    ark_payload_path(data_dir).is_file()
}

pub fn seal_ark(data_dir: &Path, key: &str) -> Result<(), String> {
    let key = key.trim();
    if key.is_empty() {
        return Err("密钥是空的".into());
    }
    fs::create_dir_all(secrets_dir(data_dir)).map_err(|e| format!("建密钥目录失败: {e}"))?;
    let wrap = load_or_create_wrap(data_dir)?;
    let mut nonce = [0u8; 12];
    getrandom::getrandom(&mut nonce).map_err(|e| format!("生成随机数失败: {e}"))?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&wrap));
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce), key.as_bytes())
        .map_err(|_| "加密密钥失败".to_string())?;
    let mut blob = Vec::with_capacity(PAYLOAD_MAGIC.len() + nonce.len() + ciphertext.len());
    blob.extend_from_slice(PAYLOAD_MAGIC);
    blob.extend_from_slice(&nonce);
    blob.extend_from_slice(&ciphertext);
    let path = ark_payload_path(data_dir);
    let tmp = path.with_extension("bin.importing");
    fs::write(&tmp, &blob).map_err(|e| format!("写密钥失败: {e}"))?;
    if path.exists() {
        fs::remove_file(&path).map_err(|e| format!("替换密钥失败: {e}"))?;
    }
    fs::rename(&tmp, &path).map_err(|e| format!("替换密钥失败: {e}"))?;
    Ok(())
}

pub fn open_ark(data_dir: &Path) -> Result<Option<String>, String> {
    let path = ark_payload_path(data_dir);
    if !path.is_file() {
        return Ok(None);
    }
    let blob = fs::read(&path).map_err(|e| format!("读密钥失败: {e}"))?;
    if blob.len() < PAYLOAD_MAGIC.len() + 12 || !blob.starts_with(PAYLOAD_MAGIC) {
        return Err("密钥文件损坏".into());
    }
    let rest = &blob[PAYLOAD_MAGIC.len()..];
    let (nonce, ciphertext) = rest.split_at(12);
    let wrap = load_or_create_wrap(data_dir)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&wrap));
    let plain = cipher
        .decrypt(Nonce::from_slice(nonce), ciphertext)
        .map_err(|_| "密钥解不开".to_string())?;
    let text = String::from_utf8(plain).map_err(|_| "密钥解不开".to_string())?;
    Ok(Some(text))
}

/// 启动时读 `STAR_CANVAS_ARK_KEY`，封存后从进程环境去掉。
pub fn seal_ark_from_env(data_dir: &Path) {
    let Ok(raw) = std::env::var("STAR_CANVAS_ARK_KEY") else {
        return;
    };
    std::env::remove_var("STAR_CANVAS_ARK_KEY");
    let raw = raw.trim();
    if raw.is_empty() {
        return;
    }
    if let Err(err) = seal_ark(data_dir, raw) {
        eprintln!("封存豆包密钥失败: {err}");
    }
}

// --- P027：可灵 AK + SK，独立槽位。明文永不回传前端。 -----------------------

fn kling_payload_path(data_dir: &Path) -> PathBuf {
    secrets_dir(data_dir).join("kling.bin")
}

pub fn kling_configured(data_dir: &Path) -> bool {
    kling_payload_path(data_dir).is_file()
}

/// 封存可灵 Access Key + Secret Key。调用方不得把密钥写进日志。
pub fn seal_kling(data_dir: &Path, access_key: &str, secret_key: &str) -> Result<(), String> {
    let access_key = access_key.trim();
    let secret_key = secret_key.trim();
    if access_key.is_empty() || secret_key.is_empty() {
        return Err("可灵 Access Key 和 Secret Key 都要填写".into());
    }
    let payload = serde_json::json!({ "ak": access_key, "sk": secret_key }).to_string();
    seal_named(data_dir, &kling_payload_path(data_dir), &payload)
}

pub fn open_kling(data_dir: &Path) -> Result<Option<(String, String)>, String> {
    let Some(text) = open_named(data_dir, &kling_payload_path(data_dir))? else {
        return Ok(None);
    };
    let parsed: serde_json::Value =
        serde_json::from_str(&text).map_err(|_| "可灵密钥解不开".to_string())?;
    let ak = parsed
        .get("ak")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let sk = parsed
        .get("sk")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if ak.is_empty() || sk.is_empty() {
        return Err("可灵密钥解不开".into());
    }
    Ok(Some((ak, sk)))
}

/// 只给设置页看的掩码提示，不回传完整 Access Key。
pub fn kling_access_hint(data_dir: &Path) -> Option<String> {
    let (ak, _) = open_kling(data_dir).ok().flatten()?;
    Some(mask_hint(&ak))
}

pub fn clear_kling(data_dir: &Path) -> Result<(), String> {
    let path = kling_payload_path(data_dir);
    if path.is_file() {
        fs::remove_file(&path).map_err(|e| format!("清除可灵密钥失败: {e}"))?;
    }
    Ok(())
}

/// 启动时读环境变量里的可灵 AK/SK，封存后从进程环境去掉。
pub fn seal_kling_from_env(data_dir: &Path) {
    let ak = std::env::var("STAR_CANVAS_KLING_ACCESS_KEY").ok();
    let sk = std::env::var("STAR_CANVAS_KLING_SECRET_KEY").ok();
    std::env::remove_var("STAR_CANVAS_KLING_ACCESS_KEY");
    std::env::remove_var("STAR_CANVAS_KLING_SECRET_KEY");
    let (Some(ak), Some(sk)) = (ak, sk) else {
        return;
    };
    let ak = ak.trim();
    let sk = sk.trim();
    if ak.is_empty() || sk.is_empty() {
        return;
    }
    if let Err(err) = seal_kling(data_dir, ak, sk) {
        eprintln!("封存可灵密钥失败: {err}");
    }
}

fn mask_hint(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= 4 {
        return "****".into();
    }
    format!("****{}", chars[chars.len() - 4..].iter().collect::<String>())
}

fn seal_named(data_dir: &Path, path: &Path, key: &str) -> Result<(), String> {
    fs::create_dir_all(secrets_dir(data_dir)).map_err(|e| format!("建密钥目录失败: {e}"))?;
    let wrap = load_or_create_wrap(data_dir)?;
    let mut nonce = [0u8; 12];
    getrandom::getrandom(&mut nonce).map_err(|e| format!("生成随机数失败: {e}"))?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&wrap));
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce), key.as_bytes())
        .map_err(|_| "加密密钥失败".to_string())?;
    let mut blob = Vec::with_capacity(PAYLOAD_MAGIC.len() + nonce.len() + ciphertext.len());
    blob.extend_from_slice(PAYLOAD_MAGIC);
    blob.extend_from_slice(&nonce);
    blob.extend_from_slice(&ciphertext);
    let tmp = path.with_extension("bin.importing");
    fs::write(&tmp, &blob).map_err(|e| format!("写密钥失败: {e}"))?;
    if path.exists() {
        fs::remove_file(path).map_err(|e| format!("替换密钥失败: {e}"))?;
    }
    fs::rename(&tmp, path).map_err(|e| format!("替换密钥失败: {e}"))?;
    Ok(())
}

fn open_named(data_dir: &Path, path: &Path) -> Result<Option<String>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let blob = fs::read(path).map_err(|e| format!("读密钥失败: {e}"))?;
    if blob.len() < PAYLOAD_MAGIC.len() + 12 || !blob.starts_with(PAYLOAD_MAGIC) {
        return Err("密钥文件损坏".into());
    }
    let rest = &blob[PAYLOAD_MAGIC.len()..];
    let (nonce, ciphertext) = rest.split_at(12);
    let wrap = load_or_create_wrap(data_dir)?;
    let cipher = ChaCha20Poly1305::new(Key::from_slice(&wrap));
    let plain = cipher
        .decrypt(Nonce::from_slice(nonce), ciphertext)
        .map_err(|_| "密钥解不开".to_string())?;
    let text = String::from_utf8(plain).map_err(|_| "密钥解不开".to_string())?;
    Ok(Some(text))
}

fn load_or_create_wrap(data_dir: &Path) -> Result<[u8; 32], String> {
    let path = wrap_path(data_dir);
    if path.is_file() {
        let blob = fs::read(&path).map_err(|e| format!("读包装密钥失败: {e}"))?;
        return decode_wrap(&blob);
    }
    let mut raw = [0u8; 32];
    getrandom::getrandom(&mut raw).map_err(|e| format!("生成包装密钥失败: {e}"))?;
    let stored = encode_wrap(&raw)?;
    fs::create_dir_all(secrets_dir(data_dir)).map_err(|e| format!("建密钥目录失败: {e}"))?;
    let tmp = path.with_extension("bin.importing");
    fs::write(&tmp, &stored).map_err(|e| format!("写包装密钥失败: {e}"))?;
    if path.exists() {
        fs::remove_file(&path).map_err(|e| format!("替换包装密钥失败: {e}"))?;
    }
    fs::rename(&tmp, &path).map_err(|e| format!("替换包装密钥失败: {e}"))?;
    Ok(raw)
}

fn encode_wrap(raw: &[u8; 32]) -> Result<Vec<u8>, String> {
    let protected = protect_wrap(raw)?;
    let mut out = Vec::with_capacity(WRAP_MAGIC.len() + protected.len());
    out.extend_from_slice(WRAP_MAGIC);
    out.extend_from_slice(&protected);
    Ok(out)
}

fn decode_wrap(blob: &[u8]) -> Result<[u8; 32], String> {
    if blob.len() < WRAP_MAGIC.len() + 32 || !blob.starts_with(WRAP_MAGIC) {
        return Err("包装密钥损坏".into());
    }
    let raw = unprotect_wrap(&blob[WRAP_MAGIC.len()..])?;
    if raw.len() != 32 {
        return Err("包装密钥损坏".into());
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&raw);
    Ok(key)
}

#[cfg(windows)]
fn protect_wrap(raw: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CRYPT_INTEGER_BLOB};

    let mut input = CRYPT_INTEGER_BLOB {
        cbData: raw.len() as u32,
        pbData: raw.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &mut input,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            0,
            &mut output,
        )
    };
    if ok == 0 {
        return Err("DPAPI 加密失败".into());
    }
    let bytes = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe {
        LocalFree(output.pbData as HLOCAL);
    }
    Ok(bytes)
}

#[cfg(windows)]
fn unprotect_wrap(blob: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::{LocalFree, HLOCAL};
    use windows_sys::Win32::Security::Cryptography::{CryptUnprotectData, CRYPT_INTEGER_BLOB};

    let mut input = CRYPT_INTEGER_BLOB {
        cbData: blob.len() as u32,
        pbData: blob.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &mut input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            0,
            &mut output,
        )
    };
    if ok == 0 {
        return Err("DPAPI 解密失败".into());
    }
    let bytes = unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize) }.to_vec();
    unsafe {
        LocalFree(output.pbData as HLOCAL);
    }
    Ok(bytes)
}

#[cfg(not(windows))]
fn protect_wrap(raw: &[u8]) -> Result<Vec<u8>, String> {
    Ok(raw.to_vec())
}

#[cfg(not(windows))]
fn unprotect_wrap(blob: &[u8]) -> Result<Vec<u8>, String> {
    Ok(blob.to_vec())
}
