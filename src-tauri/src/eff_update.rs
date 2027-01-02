//! EFF 加载器更新检测：读取已安装 `eff.dll` 的版本，
//! 与 GitHub 仓库（ssice-a/EFF）的最新 Release 比较。
//!
//! 版本来源优先级：
//! 1. `plugin/eff.dll` 的 PE 版本资源（VS_FIXEDFILEINFO，始终反映当前安装文件）
//! 2. `plugin/eff_log.txt` 首行的 `effVersion=`（兜底，可能滞后于最近一次更新）
//!
//! 远端最新版本优先走 GitHub API（信息完整）；匿名 API 每 IP 每小时 60 次，
//! 撞限流或失败时回退到不限流的 `releases.atom` 订阅源。

use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::config::Game;
use crate::update::{is_newer, parse_version};

const REPO_URL: &str = "https://github.com/ssice-a/EFF";
const RELEASES_API: &str = "https://api.github.com/repos/ssice-a/EFF/releases/latest";
const RELEASES_ATOM: &str = "https://github.com/ssice-a/EFF/releases.atom";
const EXPANDED_ASSETS: &str = "https://github.com/ssice-a/EFF/releases/expanded_assets/";
const USER_AGENT: &str = "KobayashiWakaba-ModManager-eff-update-check";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffUpdateInfo {
    /// 已安装的 EFF 版本（如 "2.0.47"；未检测到时为空）
    pub installed_version: String,
    /// 最新 Release 版本（tag 去掉 v 前缀）
    pub latest_version: String,
    /// 已安装版本是否落后于最新版（未检测到已安装版本时为 false）
    pub has_update: bool,
    /// Release 页面
    pub release_url: String,
    /// EFF 的 dll 压缩包直链（找不到附件时回退 Release 页面）
    pub download_url: String,
    /// 发布日期（yyyy-mm-dd）
    pub published_at: String,
    /// Release 说明（纯文本，超长截断）
    pub notes: String,
}

/// 已安装版本缓存：(eff.dll 路径, 修改时间, 版本)，避免每次刷新状态都读一遍 9MB 的 DLL
static VERSION_CACHE: Mutex<Option<(String, u128, String)>> = Mutex::new(None);

/// GitHub 匿名 API 被限流时的解封时间戳（Unix 秒），期间直接走 Atom 源
static API_BLOCKED_UNTIL: AtomicU64 = AtomicU64::new(0);

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 读取已安装的 EFF 版本（空串表示未检测到）
pub fn installed_version(game: &Game) -> String {
    let Some(dir) = crate::eff::plugin_dir(game) else {
        return String::new();
    };
    let dll = dir.join("eff.dll");
    let key = dll.to_string_lossy().to_string();
    let stamp = fs::metadata(&dll)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    if stamp != 0 {
        if let Ok(guard) = VERSION_CACHE.lock() {
            if let Some((k, s, v)) = guard.as_ref() {
                if *k == key && *s == stamp {
                    return v.clone();
                }
            }
        }
    }
    let version = version_from_dll(&dll)
        .or_else(|| version_from_log(&dir.join("eff_log.txt")))
        .unwrap_or_default();
    if stamp != 0 {
        if let Ok(mut guard) = VERSION_CACHE.lock() {
            *guard = Some((key, stamp, version.clone()));
        }
    }
    version
}

/// PE 版本资源里 VS_FIXEDFILEINFO 的固定签名 0xFEEF04BD（小端）
const FIXED_FILE_INFO_SIG: [u8; 4] = [0xBD, 0x04, 0xEF, 0xFE];

/// 从 eff.dll 的版本资源读取版本号（不依赖 Windows API，直接解析 PE 资源里的固定结构）
fn version_from_dll(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let mut offset = 0usize;
    while offset + 28 <= bytes.len() {
        let rel = bytes[offset..]
            .windows(FIXED_FILE_INFO_SIG.len())
            .position(|w| w == FIXED_FILE_INFO_SIG)?;
        let at = offset + rel;
        if at + 24 > bytes.len() {
            break;
        }
        let dw = |o: usize| {
            u32::from_le_bytes([
                bytes[at + o],
                bytes[at + o + 1],
                bytes[at + o + 2],
                bytes[at + o + 3],
            ])
        };
        // dwStrucVersion 通常为 1.0（0x00010000），用于排除偶然出现的签名
        if dw(4) == 0x0001_0000 {
            let file_ms = dw(8);
            let file_ls = dw(12);
            let prod_ms = dw(16);
            let prod_ls = dw(20);
            let (ms, ls) = if prod_ms != 0 || prod_ls != 0 {
                (prod_ms, prod_ls)
            } else {
                (file_ms, file_ls)
            };
            let (major, minor, patch, build) =
                (ms >> 16, ms & 0xFFFF, ls >> 16, ls & 0xFFFF);
            if major == 0 && minor == 0 && patch == 0 {
                return None;
            }
            return Some(if build == 0 {
                format!("{major}.{minor}.{patch}")
            } else {
                format!("{major}.{minor}.{patch}.{build}")
            });
        }
        offset = at + 4;
    }
    None
}

/// 兜底：从 EFF 日志首行的 `effVersion=2.0.47` 读取上次运行时的版本
fn version_from_log(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    for line in text.lines().take(8) {
        let Some(pos) = line.find("effVersion=") else {
            continue;
        };
        let rest = &line[pos + "effVersion=".len()..];
        let token: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let token = token.trim_matches('.').to_string();
        if parse_version(&token).is_some() {
            return Some(token);
        }
    }
    None
}

struct LatestRelease {
    version: String,
    release_url: String,
    download_url: String,
    published_at: String,
    notes: String,
}

enum ApiError {
    RateLimited(u64),
    Unavailable,
}

fn truncate_chars(s: &str, limit: usize) -> String {
    if s.chars().count() > limit {
        format!("{}…", s.chars().take(limit).collect::<String>())
    } else {
        s.to_string()
    }
}

/// 查询最新 Release 并与已安装版本比较
pub async fn check(game: &Game) -> Result<EffUpdateInfo, String> {
    let installed = installed_version(game);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("创建网络客户端失败: {e}"))?;
    let latest = fetch_latest(&client).await?;
    let has_update = !installed.is_empty() && is_newer(&installed, &latest.version);
    Ok(EffUpdateInfo {
        installed_version: installed,
        latest_version: latest.version,
        has_update,
        release_url: latest.release_url,
        download_url: latest.download_url,
        published_at: latest.published_at,
        notes: latest.notes,
    })
}

async fn fetch_latest(client: &reqwest::Client) -> Result<LatestRelease, String> {
    if now_unix() >= API_BLOCKED_UNTIL.load(Ordering::Relaxed) {
        match fetch_from_api(client).await {
            Ok(release) => {
                API_BLOCKED_UNTIL.store(0, Ordering::Relaxed);
                return Ok(release);
            }
            Err(ApiError::RateLimited(reset)) => {
                let until = if reset > now_unix() {
                    reset
                } else {
                    now_unix() + 300
                };
                API_BLOCKED_UNTIL.store(until, Ordering::Relaxed);
            }
            Err(ApiError::Unavailable) => {}
        }
    }
    fetch_from_atom(client).await
}

async fn fetch_from_api(client: &reqwest::Client) -> Result<LatestRelease, ApiError> {
    let resp = client
        .get(RELEASES_API)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|_| ApiError::Unavailable)?;
    let status = resp.status();
    if status == reqwest::StatusCode::FORBIDDEN
        || status == reqwest::StatusCode::TOO_MANY_REQUESTS
    {
        let reset = resp
            .headers()
            .get("x-ratelimit-reset")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        return Err(ApiError::RateLimited(reset));
    }
    if !status.is_success() {
        return Err(ApiError::Unavailable);
    }
    let v: Value = resp.json().await.map_err(|_| ApiError::Unavailable)?;
    let tag = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if parse_version(&version).is_none() {
        return Err(ApiError::Unavailable);
    }
    let release_url = v
        .get("html_url")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| format!("{REPO_URL}/releases/tag/{tag}"));
    let download_url = find_dll_asset(&v).unwrap_or_else(|| release_url.clone());
    let published_at = v
        .get("published_at")
        .and_then(|x| x.as_str())
        .map(|s| s.chars().take(10).collect::<String>())
        .unwrap_or_default();
    let notes = v
        .get("body")
        .and_then(|x| x.as_str())
        .map(|s| truncate_chars(s, 1500))
        .unwrap_or_default();
    Ok(LatestRelease {
        version,
        release_url,
        download_url,
        published_at,
        notes,
    })
}

/// 优先取 `*_dll.zip`（EFF 本体），没有则取任意 zip
fn find_dll_asset(v: &Value) -> Option<String> {
    let assets = v.get("assets")?.as_array()?;
    let zip_url = |pred: &dyn Fn(&str) -> bool| {
        assets.iter().find_map(|a| {
            let name = a.get("name")?.as_str()?;
            if pred(&name.to_ascii_lowercase()) {
                a.get("browser_download_url")?.as_str().map(String::from)
            } else {
                None
            }
        })
    };
    zip_url(&|n| n.ends_with("_dll.zip")).or_else(|| zip_url(&|n| n.ends_with(".zip")))
}

async fn fetch_from_atom(client: &reqwest::Client) -> Result<LatestRelease, String> {
    let resp = client
        .get(RELEASES_ATOM)
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .map_err(|e| format!("检查 EFF 更新失败：连接 GitHub 失败（{e}）"))?;
    if !resp.status().is_success() {
        return Err(format!("检查 EFF 更新失败：GitHub 返回 {}", resp.status()));
    }
    let text = resp
        .text()
        .await
        .map_err(|e| format!("检查 EFF 更新失败：读取响应失败（{e}）"))?;
    let entry = first_entry(&text)
        .ok_or_else(|| "检查 EFF 更新失败：GitHub 订阅源里没有发布记录".to_string())?;
    let release_url = entry_link(entry)
        .ok_or_else(|| "检查 EFF 更新失败：发布记录缺少链接".to_string())?;
    let tag = release_url
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or("")
        .to_string();
    let version = tag.trim_start_matches(['v', 'V']).to_string();
    if parse_version(&version).is_none() {
        return Err("检查 EFF 更新失败：发布标签里没有可识别的版本号".to_string());
    }
    let published_at = xml_text(entry, "updated")
        .map(|s| s.chars().take(10).collect::<String>())
        .unwrap_or_default();
    let notes = xml_text(entry, "content")
        .map(|s| truncate_chars(&html_to_text(&s), 1500))
        .unwrap_or_default();
    let download_url = find_download_in_expanded(client, &tag)
        .await
        .unwrap_or_else(|| release_url.clone());
    Ok(LatestRelease {
        version,
        release_url,
        download_url,
        published_at,
        notes,
    })
}

/// 从 `releases/expanded_assets/<tag>` 页面里找 dll 压缩包的下载链接（无需 API）
async fn find_download_in_expanded(client: &reqwest::Client, tag: &str) -> Option<String> {
    let url = format!("{EXPANDED_ASSETS}{tag}");
    let resp = client
        .get(&url)
        .header("User-Agent", USER_AGENT)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let html = resp.text().await.ok()?;
    let marker = format!("/releases/download/{tag}/");
    let mut best: Option<(bool, String)> = None;
    let mut rest = html.as_str();
    // 资产链接是相对路径（如 /ssice-a/EFF/releases/download/v2.0.49/EFF_v2.0.49_dll.zip），
    // 取完整 href 再补全域名，避免只截取 releases/download 之后的部分丢失仓库路径
    while let Some(pos) = rest.find("href=\"") {
        let after = &rest[pos + "href=\"".len()..];
        let Some(end_quote) = after.find('"') else {
            break;
        };
        let href = html_unescape(&after[..end_quote]);
        rest = &after[end_quote..];
        if !href.contains(&marker) {
            continue;
        }
        let lower = href.to_ascii_lowercase();
        if lower.ends_with(".zip") {
            let is_dll = lower.ends_with("_dll.zip");
            let better = match &best {
                Some((dll, _)) => is_dll && !*dll,
                None => true,
            };
            if better {
                let full = if href.starts_with("http") {
                    href
                } else {
                    format!("https://github.com{href}")
                };
                best = Some((is_dll, full));
            }
            if is_dll {
                break;
            }
        }
    }
    best.map(|(_, u)| u)
}

fn first_entry(feed: &str) -> Option<&str> {
    let start = feed.find("<entry>")? + "<entry>".len();
    let rest = &feed[start..];
    let end = rest.find("</entry>")?;
    Some(&rest[..end])
}

/// 取条目里第一个 `<link ...>` 标签的 href
fn entry_link(entry: &str) -> Option<String> {
    let start = entry.find("<link")?;
    let seg = &entry[start..];
    let end = seg.find('>')?;
    let tag = &seg[..=end];
    let h = tag.find("href=\"")? + "href=\"".len();
    let rest = &tag[h..];
    let q = rest.find('"')?;
    Some(html_unescape(&rest[..q]))
}

/// 取简单 XML 标签的文本内容（如 `<updated>`、`<content type="html">`）
fn xml_text(section: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = section.find(&open)?;
    let after_open = &section[start..];
    let gt = after_open.find('>')?;
    let body = &after_open[gt + 1..];
    let close = format!("</{tag}>");
    let end = body.find(&close)?;
    Some(body[..end].to_string())
}

fn html_unescape(input: &str) -> String {
    let s = input
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ");
    // Atom 的 content 是「HTML 文本再转义」：正文里的 & 会变成 &amp;amp;，多解一次
    s.replace("&amp;", "&").replace("&amp;", "&")
}

/// Atom 的 content 是 HTML 转义过的富文本：解码、去标签、折叠空白
fn html_to_text(html_encoded: &str) -> String {
    let html = html_unescape(html_encoded);
    let mut out = String::with_capacity(html.len().min(8192));
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_version_from_fake_pe_resource() {
        // 构造带 VS_FIXEDFILEINFO 的最小假文件：签名 + struc 1.0 + 文件版本 2.0.47.0 + 产品版本 2.0.47.0
        let mut bytes = vec![0u8; 64];
        bytes[8..12].copy_from_slice(&FIXED_FILE_INFO_SIG);
        bytes[12..16].copy_from_slice(&0x0001_0000u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&0x0002_0000u32.to_le_bytes()); // 2.0
        bytes[20..24].copy_from_slice(&0x002F_0000u32.to_le_bytes()); // 47.0
        bytes[24..28].copy_from_slice(&0x0002_0000u32.to_le_bytes());
        bytes[28..32].copy_from_slice(&0x002F_0000u32.to_le_bytes());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("eff.dll");
        fs::write(&path, &bytes).unwrap();
        assert_eq!(version_from_dll(&path).as_deref(), Some("2.0.47"));
    }

    #[test]
    fn reads_version_from_log_head() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("eff_log.txt");
        fs::write(
            &path,
            "[15:57:17.032] [pid=1] [BUILD] resource-directory-entry ... effVersion=2.0.47 package-contract=x\n",
        )
        .unwrap();
        assert_eq!(version_from_log(&path).as_deref(), Some("2.0.47"));
    }

    #[test]
    fn parses_atom_entry_and_notes() {
        let feed = r#"<?xml version="1.0"?><feed><entry>
<id>tag:github.com,2008:Repository/1/v2.0.49</id>
<updated>2027-01-01T04:55:20Z</updated>
<link rel="alternate" type="text/html" href="https://github.com/ssice-a/EFF/releases/tag/v2.0.49"/>
<title>EFF v2.0.49</title>
<content type="html">&lt;h1&gt;EFF v2.0.49&lt;/h1&gt;&lt;ul&gt;&lt;li&gt;Fix &amp;amp; improve&lt;/li&gt;&lt;/ul&gt;</content>
</entry></feed>"#;
        let entry = first_entry(feed).unwrap();
        assert_eq!(
            entry_link(entry).as_deref(),
            Some("https://github.com/ssice-a/EFF/releases/tag/v2.0.49")
        );
        assert_eq!(xml_text(entry, "updated").as_deref().map(|s| &s[..10]), Some("2027-01-01"));
        let notes = html_to_text(&xml_text(entry, "content").unwrap());
        assert_eq!(notes, "EFF v2.0.49 Fix & improve");
    }
}
