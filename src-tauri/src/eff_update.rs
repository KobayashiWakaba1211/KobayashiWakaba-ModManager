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
use std::path::{Path, PathBuf};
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

// ===== 一键更新（下载 → 校验 → 备份替换 → 失败回滚，保留 eff.ini 与 mods） =====

/// 一键更新的结果（eff_apply_update 命令）
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffApplyResult {
    /// 是否真的执行了安装（false = 已是最新版本或文件已一致，无需替换）
    pub updated: bool,
    /// 更新后的已安装版本（读取写入后的 eff.dll）
    pub installed_version: String,
    /// 最新 Release 版本
    pub latest_version: String,
    /// 实际替换的文件（相对游戏根目录展示，如 `plugin\eff.dll`）
    pub files: Vec<String>,
    /// 是否保留了原有的 plugin\eff.ini（不覆盖用户配置）
    pub kept_ini: bool,
    /// 被替换的旧 eff.dll 的备份路径（空 = 没有创建备份）
    pub backup: String,
    /// 给用户看的结果说明
    pub message: String,
}

/// 下载的 dll 压缩包体积上限（当前约 4.5MB，留足余量）
const MAX_UPDATE_ZIP_BYTES: usize = 64 * 1024 * 1024;
/// 解压后单个文件体积上限（最大为 9MB 的 eff.dll）
const MAX_UPDATE_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
/// 被替换旧文件的备份后缀（与文件同目录）
const UPDATE_BACKUP_SUFFIX: &str = ".emm-backup";

/// 更新包内文件的安装目标
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UpdateTarget {
    /// 解压到 游戏目录\plugin\
    Plugin,
    /// 解压到游戏根目录（d3dcompiler_47.dll / vulkan-1.dll 等）
    GameRoot,
}

/// 已解压到暂存目录的更新包文件
#[derive(Debug, Clone)]
struct StagedFile {
    /// 目标目录内的文件名（如 eff.dll）
    rel: String,
    kind: UpdateTarget,
    /// 暂存目录中的实际路径
    path: PathBuf,
}

/// 判断更新包条目该装到哪：只接受 `plugin/<文件>` 与根目录的 `*.dll`；
/// 目录条目、`plugin/mods/*`、带 `..` 的可疑路径一律忽略。
fn classify_update_entry(name: &str) -> Option<(String, UpdateTarget)> {
    let norm = name.replace('\\', "/");
    let norm = norm.trim_start_matches("./");
    if norm.is_empty() || norm.ends_with('/') {
        return None;
    }
    if norm.split('/').any(|seg| seg == ".." || seg == ".") {
        return None;
    }
    if let Some(rest) = norm.strip_prefix("plugin/") {
        if rest.is_empty() || rest.contains('/') || rest.eq_ignore_ascii_case("mods") {
            return None;
        }
        return Some((rest.to_string(), UpdateTarget::Plugin));
    }
    if !norm.contains('/') && norm.to_ascii_lowercase().ends_with(".dll") {
        return Some((norm.to_string(), UpdateTarget::GameRoot));
    }
    None
}

/// 把更新包解压到暂存目录，返回待安装文件清单；包内必须有 plugin/eff.dll
fn prepare_update(bytes: &[u8], staging: &Path) -> Result<Vec<StagedFile>, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("EFF 更新包不是有效的 zip 文件: {e}"))?;
    let mut files = Vec::new();
    let mut has_dll = false;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| format!("读取更新包内容失败: {e}"))?;
        let raw = entry.name().to_string();
        let Some((rel, kind)) = classify_update_entry(&raw) else {
            continue;
        };
        if entry.size() > MAX_UPDATE_ENTRY_BYTES {
            return Err(format!("更新包内文件体积异常，已中止更新: {raw}"));
        }
        let dir = match kind {
            UpdateTarget::Plugin => staging.join("plugin"),
            UpdateTarget::GameRoot => staging.join("root"),
        };
        fs::create_dir_all(&dir).map_err(|e| format!("创建更新暂存目录失败: {e}"))?;
        let dst = dir.join(&rel);
        let mut out = fs::File::create(&dst).map_err(|e| format!("写出暂存文件失败（{rel}）: {e}"))?;
        std::io::copy(&mut entry, &mut out).map_err(|e| format!("解压更新包失败（{rel}）: {e}"))?;
        if kind == UpdateTarget::Plugin && rel.eq_ignore_ascii_case("eff.dll") {
            has_dll = true;
        }
        files.push(StagedFile { rel, kind, path: dst });
    }
    if !has_dll {
        return Err("EFF 更新包内未找到 plugin/eff.dll，已中止更新".into());
    }
    Ok(files)
}

/// 安装结果（文件系统层面）
#[derive(Debug)]
struct InstallOutcome {
    files: Vec<String>,
    kept_ini: bool,
    backup: String,
}

fn sibling_with_suffix(target: &Path, suffix: &str) -> PathBuf {
    let mut os = target.as_os_str().to_os_string();
    os.push(suffix);
    PathBuf::from(os)
}

/// 回滚已替换的文件：有备份的从备份拷回，原本不存在的删掉
fn rollback_replaced(replaced: &[(PathBuf, Option<PathBuf>)]) {
    for (target, backup) in replaced.iter().rev() {
        match backup {
            Some(b) => {
                let _ = fs::copy(b, target);
            }
            None => {
                let _ = fs::remove_file(target);
            }
        }
    }
}

/// 把暂存目录里已校验过的更新文件安装到 plugin 目录与游戏根目录：
/// 1. 与现有内容完全相同的文件跳过；已存在 eff.ini 时保留原有 eff.ini（不覆盖用户配置）
/// 2. 先把新文件写成同目录的 `*.emm-new` 临时文件，全部就绪后再逐个替换
/// 3. 被替换的旧文件先备份为 `*.emm-backup`；任一步失败自动回滚并清理临时文件
fn apply_staged(plugin_dir: &Path, game_root: &Path, staged: &[StagedFile]) -> Result<InstallOutcome, String> {
    let mut plan: Vec<(&StagedFile, PathBuf, String)> = Vec::new();
    let mut kept_ini = false;
    for sf in staged {
        let (dir, display) = match sf.kind {
            UpdateTarget::Plugin => (plugin_dir, format!("plugin\\{}", sf.rel)),
            UpdateTarget::GameRoot => (game_root, sf.rel.clone()),
        };
        let target = dir.join(&sf.rel);
        if sf.kind == UpdateTarget::Plugin
            && sf.rel.eq_ignore_ascii_case("eff.ini")
            && target.is_file()
        {
            // 官方说明：更新时保留现有 plugin/eff.ini 与 Mods
            kept_ini = true;
            continue;
        }
        let same = match (fs::read(&target), fs::read(&sf.path)) {
            (Ok(old), Ok(new)) => old == new,
            _ => false,
        };
        if same {
            continue;
        }
        plan.push((sf, target, display));
    }

    // 阶段 1：写临时文件
    let mut temps: Vec<(PathBuf, PathBuf, String)> = Vec::new(); // (temp, target, display)
    for (sf, target, display) in &plan {
        let temp = sibling_with_suffix(target, ".emm-new");
        if let Err(e) = fs::copy(&sf.path, &temp) {
            for (t, _, _) in &temps {
                let _ = fs::remove_file(t);
            }
            return Err(format!("写入临时文件失败（{display}）: {e}"));
        }
        temps.push((temp, target.clone(), display.clone()));
    }

    // 阶段 2：备份旧文件并替换
    let mut replaced: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    let mut backup_display = String::new();
    for (temp, target, display) in &temps {
        let mut backup: Option<PathBuf> = None;
        if target.exists() {
            let b = sibling_with_suffix(target, UPDATE_BACKUP_SUFFIX);
            if let Err(e) = fs::copy(target, &b) {
                rollback_replaced(&replaced);
                for (t, _, _) in &temps {
                    let _ = fs::remove_file(t);
                }
                return Err(format!("备份旧文件失败（{display}）: {e}"));
            }
            if target.parent() == Some(plugin_dir)
                && target
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("eff.dll"))
            {
                backup_display = format!("plugin\\eff.dll{UPDATE_BACKUP_SUFFIX}");
            }
            backup = Some(b);
        }
        if let Err(e) = fs::rename(temp, target) {
            rollback_replaced(&replaced);
            for (t, _, _) in &temps {
                let _ = fs::remove_file(t);
            }
            let hint = match e.raw_os_error() {
                Some(5) => "（拒绝访问：文件可能仍被游戏或其它进程占用，请先关闭终末地后再试）",
                Some(32) => "（文件正被其它程序使用，请关闭后重试）",
                _ => "",
            };
            return Err(format!("替换文件失败（{display}）: {e}{hint}"));
        }
        replaced.push((target.clone(), backup));
    }

    Ok(InstallOutcome {
        files: plan.iter().map(|(_, _, d)| d.clone()).collect(),
        kept_ini,
        backup: backup_display,
    })
}

/// 一键更新 EFF 加载器到最新 Release：
/// 1. 查询最新发布；已是最新则直接返回（updated=false）
/// 2. 下载 dll 压缩包到内存，解压到暂存目录，并校验包内 eff.dll 的版本号必须等于最新版本
/// 3. 校验通过后才动游戏目录；失败/版本不符时游戏目录保持原样
/// 4. 保留现有 plugin\eff.ini 与 mods 目录，不覆盖用户配置
pub async fn apply_update(game: &Game) -> Result<EffApplyResult, String> {
    let plugin_dir = crate::eff::plugin_dir(game).ok_or_else(|| {
        "未找到 EFF 的 plugin 目录：请先在「系统设置 → 当前游戏」确认终末地游戏路径，或先安装 EFF".to_string()
    })?;
    if !plugin_dir.is_dir() {
        return Err(format!("EFF 插件目录不存在：{}", plugin_dir.display()));
    }
    let game_root = plugin_dir
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "无法确定终末地游戏根目录（plugin 的上级目录）".to_string())?;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("创建网络客户端失败: {e}"))?;
    let latest = fetch_latest(&client).await?;
    let installed = installed_version(game);
    let existing_ini = plugin_dir.join("eff.ini").is_file();
    if !installed.is_empty() && !is_newer(&installed, &latest.version) {
        return Ok(EffApplyResult {
            updated: false,
            installed_version: installed.clone(),
            latest_version: latest.version.clone(),
            files: Vec::new(),
            kept_ini: existing_ini,
            backup: String::new(),
            message: format!("EFF 已是最新版本（v{installed}），无需更新"),
        });
    }

    let url = latest.download_url.trim();
    if url.is_empty() || !url.split('?').next().unwrap_or("").to_ascii_lowercase().ends_with(".zip") {
        return Err("该版本没有可用的 EFF dll 压缩包下载地址，请前往发布页手动下载".to_string());
    }

    // 下载（限体积，避免异常大包）
    let resp = client
        .get(url)
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .map_err(|e| format!("下载 EFF 更新包失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("下载 EFF 更新包失败（HTTP {}）", resp.status().as_u16()));
    }
    if let Some(len) = resp.content_length() {
        if len as usize > MAX_UPDATE_ZIP_BYTES {
            return Err(format!(
                "EFF 更新包体积异常（约 {} MB），已中止更新",
                len / 1024 / 1024
            ));
        }
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("下载 EFF 更新包中断: {e}"))?;
    if bytes.len() > MAX_UPDATE_ZIP_BYTES {
        return Err(format!(
            "EFF 更新包体积异常（约 {} MB），已中止更新",
            bytes.len() / 1024 / 1024
        ));
    }

    // 解压到临时目录并校验版本号（此阶段不触碰游戏目录）
    let tmp = tempfile::tempdir().map_err(|e| format!("创建更新临时目录失败: {e}"))?;
    let staged = prepare_update(&bytes, tmp.path())?;
    let staged_dll = tmp.path().join("plugin").join("eff.dll");
    let got_version = version_from_dll(&staged_dll)
        .ok_or_else(|| "无法从更新包的 eff.dll 读取版本号，已中止更新，未修改任何文件".to_string())?;
    if got_version != latest.version {
        return Err(format!(
            "更新包内 eff.dll 的版本（v{got_version}）与最新发布版本（v{}）不一致，已中止更新，未修改任何文件",
            latest.version
        ));
    }

    // 校验通过：安装（保留 eff.ini / mods，备份旧文件，失败回滚）
    let outcome = apply_staged(&plugin_dir, &game_root, &staged)?;
    let new_version = installed_version(game);
    let new_version = if new_version.is_empty() { got_version } else { new_version };

    let updated = !outcome.files.is_empty();
    let message = if updated {
        let from = if installed.is_empty() {
            "原版本未知".to_string()
        } else {
            format!("原 v{installed}")
        };
        let kept = if outcome.kept_ini {
            "；已保留现有 eff.ini（目录联接等配置不变）"
        } else {
            ""
        };
        let backup = if outcome.backup.is_empty() {
            String::new()
        } else {
            format!("；旧 eff.dll 已备份为 {}", outcome.backup)
        };
        format!(
            "EFF 已更新至 v{new_version}（{from}，替换 {} 个文件）{kept}{backup}；重启游戏后生效",
            outcome.files.len()
        )
    } else {
        format!("EFF 文件已与 v{} 一致，无需替换", latest.version)
    };

    Ok(EffApplyResult {
        updated,
        installed_version: new_version,
        latest_version: latest.version.clone(),
        files: outcome.files,
        kept_ini: outcome.kept_ini,
        backup: outcome.backup,
        message,
    })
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

    #[test]
    fn classify_update_entry_whitelists_plugin_and_root_dlls() {
        assert_eq!(
            classify_update_entry("plugin/eff.dll"),
            Some(("eff.dll".to_string(), UpdateTarget::Plugin))
        );
        assert_eq!(
            classify_update_entry("plugin\\package-protocol.json"),
            Some(("package-protocol.json".to_string(), UpdateTarget::Plugin))
        );
        assert_eq!(
            classify_update_entry("d3dcompiler_47.dll"),
            Some(("d3dcompiler_47.dll".to_string(), UpdateTarget::GameRoot))
        );
        // 目录条目、mods、可疑路径、工具包与其它文件一律忽略
        for ignored in [
            "plugin/mods/",
            "plugin/",
            "plugin/mods/x.dll",
            "plugin/sub/a.dll",
            "../evil.dll",
            "plugin/../evil.dll",
            "EFF_Native_Tools/nativepack/eff_source_index.exe",
            "readme.txt",
        ] {
            assert_eq!(classify_update_entry(ignored), None, "应忽略: {ignored}");
        }
    }

    fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        use std::io::Write;
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            for (name, data) in entries {
                let opts = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored);
                if name.ends_with('/') {
                    zw.add_directory(*name, opts).unwrap();
                } else {
                    zw.start_file(*name, opts).unwrap();
                    zw.write_all(data).unwrap();
                }
            }
            zw.finish().unwrap();
        }
        buf.into_inner()
    }

    fn stage_file(dir: &Path, rel: &str, kind: UpdateTarget, content: &[u8]) -> StagedFile {
        let sub = match kind {
            UpdateTarget::Plugin => "plugin",
            UpdateTarget::GameRoot => "root",
        };
        let d = dir.join(sub);
        fs::create_dir_all(&d).unwrap();
        let path = d.join(rel);
        fs::write(&path, content).unwrap();
        StagedFile {
            rel: rel.to_string(),
            kind,
            path,
        }
    }

    #[test]
    fn prepare_update_extracts_only_supported_entries() {
        let zip_bytes = build_zip(&[
            ("plugin/eff.dll", b"DLL"),
            ("plugin/eff.ini", b"INI"),
            ("plugin/mods/", b""),
            ("vulkan-1.dll", b"VK"),
            ("tools/a.dll", b"IGNORED"),
            ("../evil.dll", b"IGNORED"),
        ]);
        let tmp = tempfile::tempdir().unwrap();
        let staged = prepare_update(&zip_bytes, tmp.path()).unwrap();
        let names: Vec<(String, UpdateTarget)> = staged.iter().map(|s| (s.rel.clone(), s.kind)).collect();
        assert_eq!(
            names,
            vec![
                ("eff.dll".to_string(), UpdateTarget::Plugin),
                ("eff.ini".to_string(), UpdateTarget::Plugin),
                ("vulkan-1.dll".to_string(), UpdateTarget::GameRoot),
            ]
        );
        assert_eq!(fs::read(tmp.path().join("plugin").join("eff.dll")).unwrap(), b"DLL");
        assert_eq!(fs::read(tmp.path().join("root").join("vulkan-1.dll")).unwrap(), b"VK");
        assert!(!tmp.path().join("root").join("a.dll").exists());
        assert!(!tmp.path().join("evil.dll").exists());
    }

    #[test]
    fn prepare_update_rejects_zip_without_eff_dll() {
        let zip_bytes = build_zip(&[("plugin/eff.ini", b"INI")]);
        let tmp = tempfile::tempdir().unwrap();
        let err = prepare_update(&zip_bytes, tmp.path()).unwrap_err();
        assert!(err.contains("eff.dll"), "err = {err}");
        let err = prepare_update(b"not a zip", tmp.path()).unwrap_err();
        assert!(err.contains("zip"), "err = {err}");
    }

    #[test]
    fn apply_staged_preserves_ini_skips_same_and_backs_up_replaced() {
        let game = tempfile::tempdir().unwrap();
        let game_root = game.path().join("EndField Game");
        let plugin_dir = game_root.join("plugin");
        fs::create_dir_all(&plugin_dir).unwrap();
        fs::write(plugin_dir.join("eff.dll"), b"OLD").unwrap();
        fs::write(plugin_dir.join("eff.ini"), b"USER=1").unwrap();
        fs::write(game_root.join("d3dcompiler_47.dll"), b"OLDROOT").unwrap();
        fs::write(game_root.join("vulkan-1.dll"), b"SAME").unwrap();

        let staging = tempfile::tempdir().unwrap();
        let staged = vec![
            stage_file(staging.path(), "eff.dll", UpdateTarget::Plugin, b"NEW"),
            stage_file(staging.path(), "eff.ini", UpdateTarget::Plugin, b"DEFAULT"),
            stage_file(staging.path(), "package-protocol.json", UpdateTarget::Plugin, b"PROTO"),
            stage_file(staging.path(), "d3dcompiler_47.dll", UpdateTarget::GameRoot, b"NEWROOT"),
            stage_file(staging.path(), "vulkan-1.dll", UpdateTarget::GameRoot, b"SAME"),
        ];

        let out = apply_staged(&plugin_dir, &game_root, &staged).unwrap();
        assert_eq!(
            out.files,
            vec!["plugin\\eff.dll", "plugin\\package-protocol.json", "d3dcompiler_47.dll"]
        );
        assert!(out.kept_ini);
        assert_eq!(out.backup, "plugin\\eff.dll.emm-backup");

        // 新文件就位，旧文件进备份，eff.ini 保持用户原样，相同文件不重复写也不留备份
        assert_eq!(fs::read(plugin_dir.join("eff.dll")).unwrap(), b"NEW");
        assert_eq!(fs::read(plugin_dir.join("eff.dll.emm-backup")).unwrap(), b"OLD");
        assert_eq!(fs::read(plugin_dir.join("eff.ini")).unwrap(), b"USER=1");
        assert!(!plugin_dir.join("eff.ini.emm-backup").exists());
        assert_eq!(fs::read(plugin_dir.join("package-protocol.json")).unwrap(), b"PROTO");
        assert_eq!(fs::read(game_root.join("d3dcompiler_47.dll")).unwrap(), b"NEWROOT");
        assert_eq!(fs::read(game_root.join("d3dcompiler_47.dll.emm-backup")).unwrap(), b"OLDROOT");
        assert_eq!(fs::read(game_root.join("vulkan-1.dll")).unwrap(), b"SAME");
        assert!(!game_root.join("vulkan-1.dll.emm-backup").exists());
        // 不残留临时文件
        assert!(!plugin_dir.join("eff.dll.emm-new").exists());
        assert!(!game_root.join("d3dcompiler_47.dll.emm-new").exists());
    }

    #[test]
    fn apply_staged_installs_ini_when_missing() {
        let game = tempfile::tempdir().unwrap();
        let game_root = game.path().join("EndField Game");
        let plugin_dir = game_root.join("plugin");
        fs::create_dir_all(&plugin_dir).unwrap();
        let staging = tempfile::tempdir().unwrap();
        let staged = vec![
            stage_file(staging.path(), "eff.dll", UpdateTarget::Plugin, b"NEW"),
            stage_file(staging.path(), "eff.ini", UpdateTarget::Plugin, b"DEFAULT"),
        ];
        let out = apply_staged(&plugin_dir, &game_root, &staged).unwrap();
        assert!(!out.kept_ini);
        assert_eq!(fs::read(plugin_dir.join("eff.ini")).unwrap(), b"DEFAULT");
        // 原本不存在、新建的文件没有备份
        assert!(out.backup.is_empty());
        assert!(!plugin_dir.join("eff.dll.emm-backup").exists());
    }

    #[test]
    fn apply_staged_rolls_back_replaced_files_on_failure() {
        let game = tempfile::tempdir().unwrap();
        let game_root = game.path().join("EndField Game");
        let plugin_dir = game_root.join("plugin");
        fs::create_dir_all(&plugin_dir).unwrap();
        fs::write(plugin_dir.join("eff.dll"), b"OLD").unwrap();
        // 让第二个文件无法备份/替换：用同名目录占位
        fs::create_dir_all(plugin_dir.join("package-protocol.json")).unwrap();

        let staging = tempfile::tempdir().unwrap();
        let staged = vec![
            stage_file(staging.path(), "eff.dll", UpdateTarget::Plugin, b"NEW"),
            stage_file(staging.path(), "package-protocol.json", UpdateTarget::Plugin, b"PROTO"),
        ];
        let err = apply_staged(&plugin_dir, &game_root, &staged).unwrap_err();
        assert!(err.contains("package-protocol.json"), "err = {err}");
        // eff.dll 已回滚为旧内容，临时文件已清理
        assert_eq!(fs::read(plugin_dir.join("eff.dll")).unwrap(), b"OLD");
        assert!(!plugin_dir.join("eff.dll.emm-new").exists());
        assert!(!plugin_dir.join("package-protocol.json.emm-new").exists());
    }
}
