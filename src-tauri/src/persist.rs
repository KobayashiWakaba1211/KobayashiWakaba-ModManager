//! Persist Bridge —— 精确复刻原 QAQManager 的 mod 部件状态持久化机制。
//!
//! 核心原理：把每个 mod 里 `global persist $xxx` 声明的「部件切换变量」
//! 抽到托管命名空间 `QAQM\Persist\Bridge_<hash>`，由管理器持久化保存，
//! 使 mod 被禁用/切走再切回后，部件状态（变量值）不丢失。

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use sha1::{Digest, Sha1};

// ===== 常量（与原作者完全一致） =====
const PERSIST_BRIDGE_STATE_FILE_PREFIX: &str = "qaqm_state_";
const PERSIST_ACTIVE_INCLUDE_FILE: &str = "qaqm_persist_active.ini";
const QAQM_BRIDGE_DIR: &str = "qaqm";
const QAQM_INCLUDER_FILE: &str = "qaqm_includer.ini";
const QAQM_KEYPRESS_FILE: &str = "qaqm_keypress.ini";
const PERSIST_BRIDGE_STATE_DIR: &str = "cache";

// ===== 路径工具 =====

/// 规范化相对路径：/ → \，去空段，逐段去 DISABLED_ 前缀
fn normalize_relative_path(value: &str) -> String {
    value
        .replace('/', "\\")
        .split('\\')
        .filter(|s| !s.is_empty())
        .map(|seg| {
            if let Some(stripped) = seg
                .strip_prefix("DISABLED_")
                .or_else(|| seg.strip_prefix("disabled_"))
            {
                stripped.to_string()
            } else {
                seg.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\\")
}

/// 计算 mod 的 persist descriptor（hash、state 文件名、命名空间）
#[allow(dead_code)]
struct PersistDescriptor {
    hash: String,
    canonical_relative_path: String,
    state_file_name: String,
    namespace: String,
}

fn build_descriptor(mods_root: &Path, ini_path: &Path) -> PersistDescriptor {
    let rel = ini_path.strip_prefix(mods_root).unwrap_or(ini_path);
    let canonical = normalize_relative_path(&rel.to_string_lossy());
    let hash = {
        let mut hasher = Sha1::new();
        hasher.update(canonical.to_lowercase().as_bytes());
        let digest = hasher.finalize();
        let hex = digest.iter().map(|b| format!("{b:02x}")).collect::<String>();
        hex[..12].to_string()
    };
    PersistDescriptor {
        state_file_name: format!("{PERSIST_BRIDGE_STATE_FILE_PREFIX}{hash}.ini"),
        namespace: format!("QAQM\\Persist\\Bridge_{hash}"),
        hash,
        canonical_relative_path: canonical,
    }
}

// ===== ini 解析 =====

/// 解析 ini 里的 global persist 变量声明
/// 返回 (变量名, 默认值)，按小写变量名去重
fn parse_local_persist_declarations(content: &str) -> Vec<(String, String)> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut decls: Vec<(String, String)> = Vec::new();
    for line in content.replace("\r\n", "\n").split('\n') {
        let trimmed = line.trim_start();
        let Some(after_prefix) = strip_global_persist_prefix(trimmed) else {
            continue;
        };
        if let Some(rest) = after_prefix.strip_prefix('$') {
            if let Some(eq) = rest.find('=') {
                let var = rest[..eq].trim();
                let val = rest[eq + 1..].trim();
                // 校验变量名
                if is_valid_var_name(var) {
                    let norm = var.to_lowercase();
                    if seen.insert(norm) {
                        decls.push((var.to_string(), val.to_string()));
                    }
                }
            }
        }
    }
    decls
}

/// 大小写不敏感匹配 `global persist ` 声明前缀，返回 `$...` 起始切片
fn strip_global_persist_prefix(trimmed: &str) -> Option<&str> {
    let rest = trimmed.get(..6).filter(|s| s.eq_ignore_ascii_case("global"))?;
    let _ = rest;
    let after_global = trimmed[6..].trim_start();
    let after_persist = after_global
        .get(..7)
        .filter(|s| s.eq_ignore_ascii_case("persist"))?;
    let _ = after_persist;
    let tail = &after_global[7..];
    if tail.is_empty() || !tail.starts_with(char::is_whitespace) {
        return None;
    }
    Some(tail.trim_start())
}

fn is_valid_var_name(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// 解析 namespace = xxx
fn parse_ini_namespace(content: &str) -> Option<String> {
    for line in content.replace("\r\n", "\n").split('\n') {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("namespace") {
            let rest = rest.trim_start();
            if let Some(rest) = rest.strip_prefix('=') {
                let val = rest.trim();
                if !val.is_empty() {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

/// 提取托管注释 `; Persisted state is hosted by <file>` 里的文件名
fn extract_hosted_state_files(content: &str) -> Vec<String> {
    let mut files = HashSet::new();
    for line in content.replace("\r\n", "\n").split('\n') {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(';') {
            let rest = rest.trim_start();
            if let Some(rest) = rest.strip_prefix("Persisted state is hosted by") {
                let fname = rest.trim();
                if is_valid_state_file_name(fname) {
                    files.insert(fname.to_string());
                }
            }
        }
    }
    let mut v: Vec<String> = files.into_iter().collect();
    v.sort();
    v
}

fn is_valid_state_file_name(s: &str) -> bool {
    s.starts_with(PERSIST_BRIDGE_STATE_FILE_PREFIX) && s.ends_with(".ini")
}

/// 判断内容是否含托管引用
fn has_qaqm_refs(content: &str) -> bool {
    content.contains("\\QAQM\\Persist\\")
        || content.to_lowercase().contains("persisted state is hosted by qaqm_state_")
}

// ===== mod.ini 改写 =====

/// 把 mod.ini 里的 $xxx 引用改写成 $\<namespace>\<xxx>，并删除全局声明行
fn apply_persist_bridge(content: &str, descriptor: &PersistDescriptor, decls: &[(String, String)]) -> String {
    let persist_names: HashSet<String> = decls.iter().map(|(v, _)| v.to_lowercase()).collect();
    let mut next_lines: Vec<String> = Vec::new();
    let mut inserted_comment = false;

    for line in content.replace("\r\n", "\n").split('\n') {
        // 是否 global persist 声明行
        let is_decl_line = {
            let trimmed = line.trim_start();
            if let Some(rest) = strip_global_persist_prefix(trimmed).and_then(|s| s.strip_prefix('$')) {
                if let Some(eq) = rest.find('=') {
                    let var = rest[..eq].trim().to_lowercase();
                    persist_names.contains(&var)
                } else {
                    false
                }
            } else {
                false
            }
        };

        if is_decl_line {
            if !inserted_comment {
                next_lines.push(format!("; Persisted state is hosted by {}", descriptor.state_file_name));
                inserted_comment = true;
            }
            continue; // 删除声明行
        }

        // 节标题行原样保留
        if line.trim_start().starts_with('[') {
            next_lines.push(line.to_string());
            continue;
        }

        // 替换 $var 引用 → $\namespace\var
        let mut new_line = line.to_string();
        for (var, _) in decls {
            new_line = replace_var_refs(&new_line, var, &descriptor.namespace);
        }
        next_lines.push(new_line);
    }
    next_lines.join("\n")
}

/// 在单行内替换 $var 引用（大小写不敏感；负向后顾：$ 前面不能是字母/数字/下划线/反斜杠）
fn replace_var_refs(line: &str, var: &str, namespace: &str) -> String {
    let replacement = format!("$\\{namespace}\\{var}");
    let mut out = String::new();
    let chars: Vec<char> = line.chars().collect();
    let var_chars: Vec<char> = var.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' {
            // 检查前一个字符
            let prev_ok = i == 0
                || !(chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == '_' || chars[i - 1] == '\\');
            // 大小写不敏感匹配 var（3DMigoto 变量名不区分大小写）
            let end = i + 1 + var_chars.len();
            if prev_ok
                && end <= chars.len()
                && chars[i + 1..end]
                    .iter()
                    .zip(var_chars.iter())
                    .all(|(a, b)| a.eq_ignore_ascii_case(b))
            {
                // 检查 var 后面的字符是单词边界
                let boundary_ok = match chars.get(end) {
                    None => true,
                    Some(c) => !(c.is_ascii_alphanumeric() || *c == '_'),
                };
                if boundary_ok {
                    out.push_str(&replacement);
                    i = end;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

// ===== 状态文件读写 =====

/// 构建 qaqm_state_<hash>.ini 的内容
fn build_state_content(
    descriptor: &PersistDescriptor,
    decls: &[(String, String)],
    existing_values: &HashMap<String, String>,
) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push(format!("namespace = {}", descriptor.namespace));
    lines.push(String::new());
    lines.push("[Constants]".to_string());
    for (var, default) in decls {
        let value = existing_values.get(&var.to_lowercase()).cloned().unwrap_or_else(|| default.clone());
        lines.push(format!("global persist ${var} = {value}"));
    }
    lines.push(String::new());
    lines.join("\n")
}

/// 读取现有 state 文件的变量值（key 为小写变量名）
fn read_state_values(state_path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Ok(content) = fs::read_to_string(state_path) {
        for (var, val) in parse_local_persist_declarations(&content) {
            map.insert(var.to_lowercase(), val);
        }
    }
    map
}

/// 获取 bridge 目录路径
fn bridge_dir(root: &Path) -> PathBuf {
    root.join(QAQM_BRIDGE_DIR)
}

/// 获取 state 缓存目录路径
fn state_dir(root: &Path) -> PathBuf {
    bridge_dir(root).join(PERSIST_BRIDGE_STATE_DIR)
}

/// 获取 state 文件完整路径
fn state_path(root: &Path, file_name: &str) -> PathBuf {
    state_dir(root).join(file_name)
}

/// 确保 bridge 目录存在
fn ensure_bridge_dir(root: &Path) -> Result<PathBuf, String> {
    let dir = bridge_dir(root);
    fs::create_dir_all(&dir).map_err(|e| format!("创建 qaqm 目录失败: {e}"))?;
    Ok(dir)
}

/// 确保 state 缓存目录存在
fn ensure_state_dir(root: &Path) -> Result<PathBuf, String> {
    let dir = state_dir(root);
    fs::create_dir_all(&dir).map_err(|e| format!("创建 cache 目录失败: {e}"))?;
    Ok(dir)
}

// ===== d3dx_user.ini constants 读写 =====

/// 读取 d3dx_user.ini 里的 [Constants] 键值（key 规范化为小写、去开头反斜杠）
pub fn read_d3dx_user_constants(d3dx_user_path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let content = match fs::read_to_string(d3dx_user_path) {
        Ok(c) => c,
        Err(_) => return map,
    };
    let mut in_constants = false;
    for line in content.replace("\r\n", "\n").split('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_constants = trimmed.starts_with("[Constants]");
            continue;
        }
        if !in_constants {
            continue;
        }
        if trimmed.is_empty() || trimmed.starts_with(';') {
            continue;
        }
        if let Some(eq) = trimmed.find('=') {
            let key = trimmed[..eq].trim();
            let value = trimmed[eq + 1..].trim();
            let norm_key = normalize_d3dx_user_key(key);
            map.insert(norm_key, value.to_string());
        }
    }
    map
}

/// 规范化 d3dx_user key：/→\，去开头反斜杠，小写
fn normalize_d3dx_user_key(value: &str) -> String {
    value
        .replace('/', "\\")
        .trim_start_matches('\\')
        .to_lowercase()
}

// ===== 枚举 ini 文件 =====

/// 递归收集目录下所有 .ini 文件
pub fn get_ini_files(dir: &Path) -> Vec<PathBuf> {
    let mut list = Vec::new();
    collect_ini_files(dir, &mut list);
    list
}

fn collect_ini_files(dir: &Path, list: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_ini_files(&p, list);
        } else if p.extension().map(|e| e.to_string_lossy().to_lowercase()) == Some("ini".to_string()) {
            list.push(p);
        }
    }
}

// ===== 判断 mod 是否被托管 =====

/// 判断一个 mod 目录是否已经用了 persist bridge
pub fn dir_uses_managed_persist_bridge(mod_dir: &Path) -> bool {
    if !mod_dir.is_dir() {
        return false;
    }
    for ini in get_ini_files(mod_dir) {
        if let Ok(content) = fs::read_to_string(&ini) {
            if has_qaqm_refs(&content) {
                return true;
            }
        }
    }
    false
}

/// 收集一个 mod 目录下所有被托管的 state 文件名
pub fn collect_hosted_state_files(mod_dir: &Path) -> Vec<String> {
    let mut files = HashSet::new();
    for ini in get_ini_files(mod_dir) {
        if let Ok(content) = fs::read_to_string(&ini) {
            for f in extract_hosted_state_files(&content) {
                files.insert(f);
            }
        }
    }
    let mut v: Vec<String> = files.into_iter().collect();
    v.sort();
    v
}

// ===== 核心迁移：托管一个 mod 目录 =====

/// 对指定 mods_root 下的 mod 目录执行 persist bridge 托管
pub fn migrate_mod_dir_at(root: &Path, mods_root: &Path, mod_dir: &Path) -> Result<usize, String> {
    let d3dx_user_path = root.join("d3dx_user.ini");
    let d3dx_constants = read_d3dx_user_constants(&d3dx_user_path);

    let ini_files = get_ini_files(mod_dir);
    let mut generated_count = 0usize;
    let mut bridge_mappings: Vec<(String, String, Vec<String>)> = Vec::new();

    for ini_path in &ini_files {
        // 处理已存在的备份：若当前含 qaqm 引用则从备份还原声明，否则删备份
        let backup_path = PathBuf::from(format!("{}.qaqm-persistbak", ini_path.display()));
        if backup_path.exists() {
            if let Ok(current_raw) = fs::read_to_string(ini_path) {
                if has_qaqm_refs(&current_raw) {
                    // 从备份还原
                    if let Ok(bak) = fs::read_to_string(&backup_path) {
                        let _ = fs::write(ini_path, &bak);
                    }
                } else {
                    let _ = fs::remove_file(&backup_path);
                }
            }
        }

        let content = match fs::read_to_string(ini_path) {
            Ok(c) => c,
            Err(_) => continue,
        };

        let decls = parse_local_persist_declarations(&content);
        if decls.is_empty() {
            continue;
        }

        let descriptor = build_descriptor(&mods_root, ini_path);
        let sp = state_path(root, &descriptor.state_file_name);
        let mut existing_values = read_state_values(&sp);

        // 从 d3dx_user.ini 补充当前值
        for (var, _) in &decls {
            let raw_key = format!("$\\{}\\{var}", descriptor.namespace);
            let norm = normalize_d3dx_user_key(&raw_key);
            if let Some(v) = d3dx_constants.get(&norm) {
                existing_values.insert(var.to_lowercase(), v.clone());
            }
        }

        let state_content = build_state_content(&descriptor, &decls, &existing_values);
        ensure_state_dir(root)?;
        if write_if_changed(&sp, &state_content)? {
            generated_count += 1;
        }

        if let Some(orig_ns) = parse_ini_namespace(&content) {
            bridge_mappings.push((
                orig_ns,
                descriptor.namespace.clone(),
                decls.iter().map(|(v, _)| v.clone()).collect(),
            ));
        }

        let next = apply_persist_bridge(&content, &descriptor, &decls);
        if next != content {
            if !backup_path.exists() {
                let _ = fs::write(&backup_path, &content);
            }
            let _ = fs::write(ini_path, &next);
        }
    }

    // 跨文件引用改写
    if !bridge_mappings.is_empty() {
        for ini_path in &ini_files {
            let content = match fs::read_to_string(ini_path) {
                Ok(c) => c,
                Err(_) => continue,
            };
            let updated = apply_external_bridge_refs(&content, &bridge_mappings);
            if updated != content {
                let backup_path = PathBuf::from(format!("{}.qaqm-persistbak", ini_path.display()));
                if !backup_path.exists() {
                    let _ = fs::write(&backup_path, &content);
                }
                let _ = fs::write(ini_path, &updated);
            }
        }
    }

    if generated_count > 0 {
        rebuild_active_includes_at(root, mods_root)?;
    }

    Ok(generated_count)
}

/// 跨文件引用改写：$\<orig_ns>\<var> → $\<bridge_ns>\<var>（大小写不敏感且检查变量边界）
fn apply_external_bridge_refs(
    content: &str,
    mappings: &[(String, String, Vec<String>)],
) -> String {
    let mut result = content.to_string();
    for (orig_ns, bridge_ns, var_names) in mappings {
        if orig_ns.is_empty() || var_names.is_empty() {
            continue;
        }
        for var in var_names {
            let from = format!("$\\{orig_ns}\\{var}");
            let to = format!("$\\{bridge_ns}\\{var}");
            let chars: Vec<char> = result.chars().collect();
            let from_chars: Vec<char> = from.chars().collect();
            let mut next = String::with_capacity(result.len());
            let mut i = 0;
            while i < chars.len() {
                let end = i + from_chars.len();
                if end <= chars.len()
                    && chars[i..end]
                        .iter()
                        .zip(from_chars.iter())
                        .all(|(a, b)| a.eq_ignore_ascii_case(b))
                {
                    let boundary_ok = match chars.get(end) {
                        None => true,
                        Some(c) => !(c.is_ascii_alphanumeric() || *c == '_'),
                    };
                    if boundary_ok {
                        next.push_str(&to);
                        i = end;
                        continue;
                    }
                }
                next.push(chars[i]);
                i += 1;
            }
            result = next;
        }
    }
    result
}

/// 内容变化才写盘
fn write_if_changed(path: &Path, content: &str) -> Result<bool, String> {
    let existing = fs::read_to_string(path).unwrap_or_default();
    if existing == content {
        return Ok(false);
    }
    fs::write(path, content).map_err(|e| format!("写入失败 {}: {e}", path.display()))?;
    Ok(true)
}

// ===== include 段生成 =====

/// 缓存保留数量上限（与原 QAQM 一致：0-50）
pub const MAX_CACHE_SIZE: usize = 50;

/// 从配置读取缓存保留数量（clamp 到 0-50）
fn cache_size_limit() -> usize {
    let cfg = crate::config::load_config();
    cfg.persist_cache_size.min(MAX_CACHE_SIZE)
}

/// 从 state 文件名生成 include 段名
fn state_include_section_name(file_name: &str) -> String {
    let base = file_name.trim_end_matches(".ini");
    let sanitized: String = base
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("IncludePersistBridge_{sanitized}")
}

/// 确保 include 条目存在
fn ensure_include_entry(content: &str, section: &str, target: &str) -> String {
    let normalized = content.replace("\r\n", "\n");
    // 已存在则返回
    let include_line = format!("include = {target}");
    if normalized.lines().any(|l| l.trim() == include_line) {
        return if normalized.ends_with('\n') { normalized } else { format!("{normalized}\n") };
    }
    let trimmed = normalized.trim_end();
    let block = format!("[{section}]\n{include_line}\n");
    if trimmed.is_empty() {
        block
    } else {
        format!("{trimmed}\n\n{block}")
    }
}

/// 生成 qaqm_persist_active.ini
fn write_active_include(
    root: &Path,
    enabled_files: &[String],
    recent_files: &[String],
    cache_size: usize,
) -> Result<(), String> {
    ensure_bridge_dir(root)?;
    let trimmed_recent: Vec<String> = if cache_size > 0 {
        recent_files.iter().rev().take(cache_size).rev().cloned().collect()
    } else {
        Vec::new()
    };
    let mut final_files: Vec<String> = enabled_files.to_vec();
    for f in &trimmed_recent {
        if !final_files.contains(f) {
            final_files.push(f.clone());
        }
    }

    let mut content = String::new();
    for f in &final_files {
        let target = format!("{PERSIST_BRIDGE_STATE_DIR}\\{f}");
        content = ensure_include_entry(&content, &state_include_section_name(f), &target);
    }
    let path = bridge_dir(root).join(PERSIST_ACTIVE_INCLUDE_FILE);
    write_if_changed(&path, &content)?;
    Ok(())
}

/// 收集当前所有启用 Mod 托管的 state 文件集合
fn collect_enabled_state_files(mods_root: &Path) -> HashSet<String> {
    let mut enabled: HashSet<String> = HashSet::new();
    if mods_root.is_dir() {
        if let Ok(chars) = fs::read_dir(mods_root) {
            for char_entry in chars.flatten() {
                let char_path = char_entry.path();
                if !char_path.is_dir() {
                    continue;
                }
                let char_name = char_entry.file_name().to_string_lossy().to_lowercase();
                if char_name.starts_with("disabled") || char_name.starts_with("do not modify") || char_name == "qaqm" {
                    continue;
                }
                if let Ok(mods) = fs::read_dir(&char_path) {
                    for mod_entry in mods.flatten() {
                        let name = mod_entry.file_name().to_string_lossy().to_string();
                        if name.starts_with("DISABLED_") || !mod_entry.path().is_dir() {
                            continue;
                        }
                        for f in collect_hosted_state_files(&mod_entry.path()) {
                            enabled.insert(f);
                        }
                    }
                }
            }
        }
    }
    enabled
}

/// 读取现有 qaqm_persist_active.ini 中按顺序记录的 state 文件名
fn read_active_include_files(root: &Path) -> Vec<String> {
    let active_path = bridge_dir(root).join(PERSIST_ACTIVE_INCLUDE_FILE);
    let mut files: Vec<String> = Vec::new();
    if let Ok(content) = fs::read_to_string(&active_path) {
        for line in content.lines() {
            let t = line.trim();
            if let Some(rest) = t.strip_prefix("include = ") {
                let fname = rest.trim();
                if let Some(f) = fname.split('\\').last() {
                    if is_valid_state_file_name(f) && !files.iter().any(|x| x == f) {
                        files.push(f.to_string());
                    }
                }
            }
        }
    }
    files
}

/// 按指定 mods_root 重建 qaqm_persist_active.ini
pub fn rebuild_active_includes_at(root: &Path, mods_root: &Path) -> Result<(), String> {
    let enabled = collect_enabled_state_files(mods_root);
    let recent: Vec<String> = read_active_include_files(root)
        .into_iter()
        .filter(|f| !enabled.contains(f))
        .collect();

    let mut enabled_vec: Vec<String> = enabled.into_iter().collect();
    enabled_vec.sort();
    write_active_include(root, &enabled_vec, &recent, cache_size_limit())?;
    Ok(())
}

/// 确保 qaqm_includer.ini 挂到 d3dx_user.ini（而非 d3dx.ini）
///
/// 挂载点选择：3DMigoto 启动时会自动加载 `d3dx_user.ini`（官方保留的用户覆盖文件，
/// 游戏更新永远不会覆盖它），并处理其中的 [Include] 段。写到这个文件：
/// 1. 完全不动 `d3dx.ini`（XXMI/游戏本体所有，更新时可能被覆盖，也是 QAQM 被诟病冲突的原因）
/// 2. `d3dx_user.ini` 本来就是给用户自定义用的，第三方追加一行 include 冲突面最小
/// 3. 旧版本曾挂到 d3dx.ini，这里顺带把旧行清理掉（迁移）
pub fn ensure_includer_mounted(root: &Path) -> Result<(), String> {
    ensure_bridge_dir(root)?;
    let includer_path = bridge_dir(root).join(QAQM_INCLUDER_FILE);

    // 生成 includer 内容
    let mut content = String::new();
    content = ensure_include_entry(&content, "IncludeKeypress", QAQM_KEYPRESS_FILE);
    content = ensure_include_entry(&content, "IncludePersistBridgeActive", PERSIST_ACTIVE_INCLUDE_FILE);
    fs::write(&includer_path, &content).map_err(|e| format!("写 includer 失败: {e}"))?;

    // 挂到 d3dx_user.ini（不存在则创建）
    let user_path = root.join("d3dx_user.ini");
    if !user_path.exists() {
        fs::write(&user_path, "").map_err(|e| format!("创建 d3dx_user.ini 失败: {e}"))?;
    }
    let user_content =
        fs::read_to_string(&user_path).map_err(|e| format!("读 d3dx_user.ini 失败: {e}"))?;
    if ensure_include_entry(&user_content, "Include", "qaqm\\qaqm_includer.ini") != user_content {
        // 首次修改前整份备份
        let bak = root.join("d3dx_user.ini.qaqmbak");
        if !bak.exists() {
            let _ = fs::copy(&user_path, &bak);
        }
        let new_content = ensure_include_entry(&user_content, "Include", "qaqm\\qaqm_includer.ini");
        fs::write(&user_path, new_content).map_err(|e| format!("写 d3dx_user.ini 失败: {e}"))?;
    }

    // 旧版本曾把 include 挂在 d3dx.ini 上：迁移时清理掉
    let d3dx_path = root.join("d3dx.ini");
    if d3dx_path.exists() {
        remove_include_line(&d3dx_path, "qaqm\\qaqm_includer.ini")?;
    }
    Ok(())
}

/// 从 Persist Bridge 卸载：把 include 行从 d3dx_user.ini（及旧版遗留的 d3dx.ini）里移除
pub fn unmount_includer(root: &Path) -> Result<(), String> {
    let user_path = root.join("d3dx_user.ini");
    remove_include_line(&user_path, "qaqm\\qaqm_includer.ini")?;
    let d3dx_path = root.join("d3dx.ini");
    if d3dx_path.exists() {
        remove_include_line(&d3dx_path, "qaqm\\qaqm_includer.ini")?;
    }
    Ok(())
}

/// 从 ini 文件里删除指定的 include 行（存在才改，返回是否修改）
fn remove_include_line(path: &Path, target: &str) -> Result<bool, String> {
    if !path.exists() {
        return Ok(false);
    }
    let content = fs::read_to_string(path).map_err(|e| format!("读 {} 失败: {e}", path.display()))?;
    let include_line = format!("include = {target}");
    let normalized = content.replace("\r\n", "\n");
    let mut removed = false;
    let mut out: Vec<&str> = Vec::new();
    for line in normalized.split('\n') {
        if line.trim() == include_line {
            removed = true;
            continue;
        }
        out.push(line);
    }
    if removed {
        let new_content = out.join("\n");
        fs::write(path, &new_content).map_err(|e| format!("写 {} 失败: {e}", path.display()))?;
    }
    Ok(removed)
}

// ===== 公共 API（供 toggle 等调用） =====

/// 迁移指定 mods_root 下所有启用的 mod
pub fn migrate_all_mods_at(root: &Path, mods_root: &Path) -> Result<usize, String> {
    if !mods_root.is_dir() {
        return Ok(0);
    }
    let mut total = 0usize;
    if let Ok(chars) = fs::read_dir(mods_root) {
        for char_entry in chars.flatten() {
            let char_path = char_entry.path();
            if !char_path.is_dir() {
                continue;
            }
            if let Ok(mods) = fs::read_dir(&char_path) {
                for mod_entry in mods.flatten() {
                    let name = mod_entry.file_name().to_string_lossy().to_string();
                    if name.starts_with("DISABLED_") || !mod_entry.path().is_dir() {
                        continue;
                    }
                    if let Ok(n) = migrate_mod_dir_at(root, mods_root, &mod_entry.path()) {
                        total += n;
                    }
                }
            }
        }
    }
    Ok(total)
}

/// 还原指定 mods_root 下所有 mod（把 .qaqm-persistbak 还原回原文件）
pub fn restore_all_mods_at(_root: &Path, mods_root: &Path) -> Result<usize, String> {
    if !mods_root.is_dir() {
        return Ok(0);
    }
    let mut total = 0usize;
    if let Ok(chars) = fs::read_dir(mods_root) {
        for char_entry in chars.flatten() {
            let char_path = char_entry.path();
            if !char_path.is_dir() {
                continue;
            }
            if let Ok(mods) = fs::read_dir(&char_path) {
                for mod_entry in mods.flatten() {
                    if mod_entry.path().is_dir() {
                        total += restore_persist_bak_files(&mod_entry.path());
                    }
                }
            }
        }
    }
    Ok(total)
}

/// 递归还原目录下所有 .qaqm-persistbak
fn restore_persist_bak_files(dir: &Path) -> usize {
    let mut count = 0;
    walk_restore(dir, &mut count);
    count
}

/// 还原单个 mod 目录下的 .qaqm-persistbak（导入整合包后调用）
pub(crate) fn restore_bak_in_dir(dir: &Path) -> usize {
    restore_persist_bak_files(dir)
}

fn walk_restore(dir: &Path, count: &mut usize) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            walk_restore(&p, count);
        } else if p
            .file_name()
            .map(|n| n.to_string_lossy().ends_with(".qaqm-persistbak"))
            .unwrap_or(false)
        {
            // 还原：去掉 .qaqm-persistbak 后缀
            let original_str = p.to_string_lossy();
            let original_path = PathBuf::from(original_str.trim_end_matches(".qaqm-persistbak"));
            if original_path.exists() {
                let _ = fs::remove_file(&original_path);
            }
            if fs::rename(&p, &original_path).is_ok() {
                *count += 1;
            }
        }
    }
}

/// 读取某个 mod 目录的 persist 变量值（变量名 → 当前值）
pub fn read_mod_persist_values(mods_root: &Path, mod_dir: &Path) -> Result<Vec<(String, String)>, String> {
    if !mod_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut result: Vec<(String, String)> = Vec::new();
    // 读取该 mod 的托管 state 文件
    for state_file in collect_hosted_state_files(mod_dir) {
        // state 文件在 mods_root 的父目录的 qaqm/cache 下
        let root = mods_root.parent().unwrap_or(mods_root);
        let sp = state_path(root, &state_file);
        if let Ok(content) = fs::read_to_string(&sp) {
            for (var, val) in parse_local_persist_declarations(&content) {
                result.push((var, val));
            }
        }
    }
    // 如果没读到（未托管），尝试从 d3dx_user.ini 读
    if result.is_empty() {
        let root = mods_root.parent().unwrap_or(mods_root);
        let d3dx_user = root.join("d3dx_user.ini");
        let constants = read_d3dx_user_constants(&d3dx_user);
        // 计算该 mod 各 ini 的 descriptor，读对应变量
        for ini in get_ini_files(mod_dir) {
            let descriptor = build_descriptor(mods_root, &ini);
            let prefix = descriptor.namespace.to_lowercase();
            for (k, v) in &constants {
                if k.starts_with(&prefix) {
                    // key 格式 $\namespace\var → 提取 var
                    if let Some(var) = k.rsplit('\\').next() {
                        result.push((var.to_string(), v.clone()));
                    }
                }
            }
        }
    }
    result.sort();
    result.dedup();
    Ok(result)
}

/// 清空 persist 缓存：删除 cache 目录下所有 qaqm_state_*.ini，清空 persist_active.ini
pub fn clear_cache(root: &Path) -> Result<usize, String> {
    let dir = state_dir(root);
    let mut count = 0;
    if dir.is_dir() {
        if let Ok(entries) = fs::read_dir(&dir) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if is_valid_state_file_name(&name) {
                    let _ = fs::remove_file(entry.path());
                    count += 1;
                }
            }
        }
    }
    // 清空 persist_active.ini
    let active_path = bridge_dir(root).join(PERSIST_ACTIVE_INCLUDE_FILE);
    let _ = fs::write(&active_path, "");
    Ok(count)
}

/// 判断一个 mod 目录是否被托管（对外）
#[allow(dead_code)]
pub fn mod_uses_persist(mod_dir: &Path) -> bool {
    dir_uses_managed_persist_bridge(mod_dir)
}

/// 启用/禁用 mod 时统一联动（显式传入 mods_root，支持非 "Mods" 命名的目录）
pub fn sync_mod_toggle_at(root: &Path, mods_root: &Path, mod_dir: &Path, enabled: bool) -> Result<(), String> {
    if enabled {
        on_mod_enabled_at(root, mods_root, mod_dir)
    } else {
        // 禁用前先同步状态（把 d3dx_user 的最新值写回 state 文件）
        let _ = sync_persist_state_for_mod(root, mod_dir);
        on_mod_disabled_at(root, mods_root, mod_dir)
    }
}

/// 把该 mod 托管 state 文件里每个变量的值，回写成 d3dx_user.ini 中的当前值。
/// 等价原 syncPersistBridgeStateForModDir：禁用前把最新值落盘。
fn sync_persist_state_for_mod(root: &Path, mod_dir: &Path) -> Result<usize, String> {
    if !mod_dir.is_dir() {
        return Ok(0);
    }
    let d3dx_user_path = root.join("d3dx_user.ini");
    if !d3dx_user_path.exists() {
        return Ok(0);
    }
    let state_files = collect_hosted_state_files(mod_dir);
    if state_files.is_empty() {
        return Ok(0);
    }
    let constants = read_d3dx_user_constants(&d3dx_user_path);
    let mut updated = 0usize;

    for state_file in state_files {
        let sp = state_path(root, &state_file);
        if !sp.exists() {
            continue;
        }
        let content = match fs::read_to_string(&sp) {
            Ok(c) => c,
            Err(_) => continue,
        };
        // 读 namespace
        let namespace = parse_ini_namespace(&content);
        let Some(namespace) = namespace else { continue };

        let mut changed = false;
        let mut next_lines: Vec<String> = Vec::new();
        for line in content.replace("\r\n", "\n").split('\n') {
            let trimmed = line.trim();
            // 匹配 global persist $var = value
            let mut new_line = line.to_string();
            if let Some(rest) = trimmed.strip_prefix("global persist $") {
                if let Some(eq) = rest.find('=') {
                    let var = rest[..eq].trim();
                    if is_valid_var_name(var) {
                        let raw_key = format!("$\\{namespace}\\{var}");
                        let norm = normalize_d3dx_user_key(&raw_key);
                        if let Some(v) = constants.get(&norm) {
                            let next = format!("global persist ${var} = {v}");
                            if next != trimmed {
                                new_line = next;
                                changed = true;
                            }
                        }
                    }
                }
            }
            next_lines.push(new_line);
        }
        if changed {
            let out = next_lines.join("\n").trim_end().to_string() + "\n";
            fs::write(&sp, &out).map_err(|e| format!("写 state 文件失败: {e}"))?;
            updated += 1;
        }
    }
    Ok(updated)
}

/// 按指定 mods_root 处理启用联动（仅把磁盘上实际启用的 Mod 归入 enabled，保持 recent 缓存可被淘汰）
pub fn on_mod_enabled_at(root: &Path, mods_root: &Path, mod_dir: &Path) -> Result<(), String> {
    let state_files = collect_hosted_state_files(mod_dir);
    if state_files.is_empty() {
        return Ok(());
    }
    let mut enabled_set = collect_enabled_state_files(mods_root);
    for f in &state_files {
        enabled_set.insert(f.clone());
    }
    let recent: Vec<String> = read_active_include_files(root)
        .into_iter()
        .filter(|f| !enabled_set.contains(f))
        .collect();
    let mut enabled_vec: Vec<String> = enabled_set.into_iter().collect();
    enabled_vec.sort();
    write_active_include(root, &enabled_vec, &recent, cache_size_limit())
}

/// 按指定 mods_root 处理禁用联动（保持 recent 按最近停用顺序排列，使 cache_size 上限生效）
pub fn on_mod_disabled_at(root: &Path, mods_root: &Path, mod_dir: &Path) -> Result<(), String> {
    let state_files = collect_hosted_state_files(mod_dir);
    if state_files.is_empty() {
        return Ok(());
    }
    let mut enabled_set = collect_enabled_state_files(mods_root);
    for f in &state_files {
        enabled_set.remove(f);
    }
    let mut recent: Vec<String> = read_active_include_files(root)
        .into_iter()
        .filter(|f| !enabled_set.contains(f) && !state_files.contains(f))
        .collect();
    for f in state_files {
        recent.push(f);
    }
    let mut enabled_vec: Vec<String> = enabled_set.into_iter().collect();
    enabled_vec.sort();
    write_active_include(root, &enabled_vec, &recent, cache_size_limit())
}

// ===== 单元测试 =====
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_relative_path() {
        assert_eq!(normalize_relative_path("a/b\\c//d"), "a\\b\\c\\d");
        assert_eq!(normalize_relative_path("DISABLED_foo\\bar"), "foo\\bar");
        assert_eq!(normalize_relative_path("x\\DISABLED_y\\z"), "x\\y\\z");
    }

    #[test]
    fn test_hash_matches_known() {
        // 验证 hash 算法稳定性：长度与格式
        let d = build_descriptor(
            Path::new("D:\\XXMI MODS\\EndField Game\\Mods"),
            Path::new("D:\\XXMI MODS\\EndField Game\\Mods\\角色A\\示例Mod\\Ember.ini"),
        );
        assert_eq!(d.hash.len(), 12);
        assert_eq!(d.namespace, format!("QAQM\\Persist\\Bridge_{}", d.hash));
        assert_eq!(d.state_file_name, format!("qaqm_state_{}.ini", d.hash));
    }

    #[test]
    fn test_parse_persist_declarations() {
        let content = "global persist $skirt = 0\nglobal persist $SKIRT = 1\nglobal persist $hair = 0";
        let decls = parse_local_persist_declarations(content);
        // $SKIRT 和 $skirt 小写相同，去重保留第一个
        assert_eq!(decls.len(), 2);
        assert_eq!(decls[0].0, "skirt");
        assert_eq!(decls[0].1, "0");
    }

    #[test]
    fn test_apply_persist_bridge() {
        let content = "namespace = Foo\n[Constants]\nGlobal Persist $skirt = 0\n$SKIRT = 1\n[Draw]\ndraw = $Skirt";
        let decls = parse_local_persist_declarations(content);
        let d = PersistDescriptor {
            hash: "abc123".to_string(),
            state_file_name: "qaqm_state_abc123.ini".to_string(),
            namespace: "QAQM\\Persist\\Bridge_abc123".to_string(),
            canonical_relative_path: "test".to_string(),
        };
        let out = apply_persist_bridge(content, &d, &decls);
        assert!(out.contains("; Persisted state is hosted by qaqm_state_abc123.ini"));
        assert!(!out.contains("Persist $skirt"));
        assert!(!out.contains("$SKIRT"));
        assert!(!out.contains("$Skirt"));
        assert!(out.contains("$\\QAQM\\Persist\\Bridge_abc123\\skirt"));
    }

    #[test]
    fn test_recent_cache_eviction_when_toggling() {
        let dir = std::env::temp_dir().join(format!("qaqm-recent-evict-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mods = dir.join("CustomMods");
        let a = mods.join("Char").join("DISABLED_A");
        let b = mods.join("Char").join("DISABLED_B");
        let c = mods.join("Char").join("C");
        for (p, s) in [
            (&a, "qaqm_state_aaaaaaaaaaaa.ini"),
            (&b, "qaqm_state_bbbbbbbbbbbb.ini"),
            (&c, "qaqm_state_cccccccccccc.ini"),
        ] {
            fs::create_dir_all(p).unwrap();
            fs::write(p.join("mod.ini"), format!("; Persisted state is hosted by {s}\n")).unwrap();
        }
        write_active_include(
            &dir,
            &["qaqm_state_cccccccccccc.ini".to_string()],
            &[
                "qaqm_state_aaaaaaaaaaaa.ini".to_string(),
                "qaqm_state_bbbbbbbbbbbb.ini".to_string(),
            ],
            2,
        )
        .unwrap();
        // 启用 A 再停用，使 recent 顺序变为 [B, A]；同时验证 C 仍保留在 enabled，且缓存裁剪仍有效
        fs::rename(&a, mods.join("Char").join("A")).unwrap();
        on_mod_enabled_at(&dir, &mods, &mods.join("Char").join("A")).unwrap();
        fs::rename(mods.join("Char").join("A"), &a).unwrap();
        on_mod_disabled_at(&dir, &mods, &a).unwrap();
        let active_txt = fs::read_to_string(bridge_dir(&dir).join(PERSIST_ACTIVE_INCLUDE_FILE)).unwrap();
        assert!(active_txt.contains("qaqm_state_cccccccccccc.ini"));
        assert!(active_txt.contains("qaqm_state_bbbbbbbbbbbb.ini"));
        assert!(active_txt.contains("qaqm_state_aaaaaaaaaaaa.ini"));
        // 模拟 cache_size = 1 时的裁剪
        let enabled: Vec<String> = vec!["qaqm_state_cccccccccccc.ini".to_string()];
        let recent = read_active_include_files(&dir)
            .into_iter()
            .filter(|f| !enabled.contains(f))
            .collect::<Vec<_>>();
        assert_eq!(
            recent,
            vec![
                "qaqm_state_bbbbbbbbbbbb.ini".to_string(),
                "qaqm_state_aaaaaaaaaaaa.ini".to_string()
            ]
        );
        write_active_include(&dir, &enabled, &recent, 1).unwrap();
        let trimmed = fs::read_to_string(bridge_dir(&dir).join(PERSIST_ACTIVE_INCLUDE_FILE)).unwrap();
        assert!(!trimmed.contains("qaqm_state_bbbbbbbbbbbb.ini"));
        assert!(trimmed.contains("qaqm_state_aaaaaaaaaaaa.ini"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_mount_into_d3dx_user_and_unmount() {
        let dir = std::env::temp_dir().join(format!("qaqm-mount-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        // 模拟旧版本遗留：d3dx.ini 里挂着 include
        fs::write(
            dir.join("d3dx.ini"),
            "[Constants]\r\nx = 1\r\n[Include]\r\ninclude = qaqm\\qaqm_includer.ini\r\n",
        )
        .unwrap();

        ensure_includer_mounted(&dir).unwrap();
        // 挂载应落到 d3dx_user.ini
        let user = fs::read_to_string(dir.join("d3dx_user.ini")).unwrap();
        assert!(user.contains("include = qaqm\\qaqm_includer.ini"));
        // 旧版遗留的 d3dx.ini 行应被清理
        let d3dx = fs::read_to_string(dir.join("d3dx.ini")).unwrap();
        assert!(!d3dx.contains("qaqm_includer"));

        // 卸载：两处都不再有
        unmount_includer(&dir).unwrap();
        let user2 = fs::read_to_string(dir.join("d3dx_user.ini")).unwrap();
        assert!(!user2.contains("qaqm_includer"));
        // 其他内容保留
        assert!(user2.contains("[Include]"));
        let _ = fs::remove_dir_all(&dir);
    }
}
