use std::collections::HashMap;
use std::env;
use std::fs::{read_to_string, Permissions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

#[derive(Debug, Clone)]
pub struct SshHost {
    pub host: String,
    pub options: Vec<(String, String)>,
}

impl SshHost {
    pub fn get_opt(&self, key: &str) -> Option<&str> {
        self.options
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v.as_str())
    }
}

pub fn ssh_config_path() -> PathBuf {
    PathBuf::from(env::var("HOME").unwrap_or_else(|_| ".".into())).join(".ssh/config")
}

fn split_kv(line: &str) -> Option<(&str, &str, &str, &str)> {
    let trimmed_end = line.trim_end_matches(|c| c == '\r' || c == '\n');
    let indent_len = trimmed_end.len() - trimmed_end.trim_start().len();
    let indent = &trimmed_end[..indent_len];
    let rest = &trimmed_end[indent_len..];
    if rest.is_empty() || rest.starts_with('#') {
        return None;
    }
    let key_end = rest.find(|c: char| c.is_whitespace() || c == '=' || c == '#')?;
    if key_end == 0 {
        return None;
    }
    let key = &rest[..key_end];
    let after_key = &rest[key_end..];
    let mut val_start = 0;
    let mut saw_eq = false;
    for (i, ch) in after_key.char_indices() {
        if ch == '=' && !saw_eq {
            saw_eq = true;
            val_start = i + 1;
        } else if ch.is_whitespace() {
            val_start = i + ch.len_utf8();
        } else {
            break;
        }
    }
    if val_start == 0 {
        return None;
    }
    let sep = &after_key[..val_start];
    let val = after_key[val_start..].trim();
    Some((indent, key, sep, val))
}

fn parse_host_line(line: &str) -> Option<(&str, &str, &str, &str)> {
    let (indent, key, sep, val) = split_kv(line)?;
    if key.eq_ignore_ascii_case("host") {
        Some((indent, key, sep, val))
    } else {
        None
    }
}

fn is_match_line(line: &str) -> bool {
    split_kv(line).map(|(_, k, _, _)| k.eq_ignore_ascii_case("match")).unwrap_or(false)
}

fn read_lines() -> Vec<String> {
    let Ok(content) = read_to_string(ssh_config_path()) else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    let mut start = 0;
    for (i, b) in content.bytes().enumerate() {
        if b == b'\n' {
            lines.push(content[start..=i].to_string());
            start = i + 1;
        }
    }
    if start < content.len() {
        lines.push(content[start..].to_string());
    }
    lines
}

struct Block {
    start: usize,
    end: usize,
    patterns: String,
}

fn scan(lines: &[String]) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut cur: Option<Block> = None;
    for (i, raw) in lines.iter().enumerate() {
        let s = raw.trim();
        if s.is_empty() || s.starts_with('#') {
            continue;
        }
        if let Some((_, _, _, patterns)) = parse_host_line(raw) {
            if let Some(mut b) = cur.take() {
                b.end = i;
                blocks.push(b);
            }
            cur = Some(Block {
                start: i,
                end: lines.len(),
                patterns: patterns.to_string(),
            });
        } else if is_match_line(raw) {
            if let Some(mut b) = cur.take() {
                b.end = i;
                blocks.push(b);
            }
        }
    }
    if let Some(b) = cur {
        blocks.push(b);
    }
    for b in &mut blocks {
        let mut last = b.start;
        for i in (b.start + 1)..b.end {
            let s = lines[i].trim();
            if !s.is_empty() && !s.starts_with('#') {
                last = i;
            }
        }
        b.end = last + 1;
    }
    blocks
}

fn block_options(lines: &[String], b: &Block) -> Vec<(usize, String, String, String, String)> {
    let mut out = Vec::new();
    for i in (b.start + 1)..b.end {
        if let Some((ind, k, sep, v)) = split_kv(&lines[i]) {
            out.push((i, ind.to_string(), k.to_string(), sep.to_string(), v.to_string()));
        }
    }
    out
}

fn find_block(lines: &[String], name: &str) -> Option<Block> {
    scan(lines).into_iter().find(|b| b.patterns == name)
}

pub fn parse_ssh_config() -> Vec<SshHost> {
    let lines = read_lines();
    scan(&lines)
        .into_iter()
        .map(|b| {
            let options = block_options(&lines, &b)
                .into_iter()
                .map(|(_, _, k, _, v)| (k, v))
                .collect();
            SshHost {
                host: b.patterns,
                options,
            }
        })
        .collect()
}

fn write_lines(lines: &[String]) -> Result<(), String> {
    let cfg = ssh_config_path();
    let target = std::fs::canonicalize(&cfg).unwrap_or(cfg);
    let dir = target.parent().unwrap_or(std::path::Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if dir.ends_with(".ssh") {
        let _ = std::fs::set_permissions(dir, Permissions::from_mode(0o700));
    }

    let tmp = dir.join(format!(".config.coil-{}", std::process::id()));
    {
        let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        f.write_all(lines.join("").as_bytes()).map_err(|e| e.to_string())?;
    }
    let mode = std::fs::metadata(&target)
        .map(|m| m.permissions().mode() & 0o777)
        .unwrap_or(0o600);
    let _ = std::fs::set_permissions(&tmp, Permissions::from_mode(mode));

    if let Ok(out) = Command::new("ssh")
        .args(["-F", tmp.to_str().unwrap_or(""), "-G", "localhost"])
        .output()
    {
        if !out.status.success() {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!(
                "SSH config validation failed:\n{}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
    }

    if target.exists() {
        let orig = format!("{}.coil.orig", target.display());
        if !std::path::Path::new(&orig).exists() {
            let _ = std::fs::copy(&target, &orig);
        }
        let bak = format!("{}.coil.bak", target.display());
        let _ = std::fs::copy(&target, &bak);
    }
    std::fs::rename(&tmp, &target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })?;
    Ok(())
}

pub fn add_host(name: &str, options: &[(String, String)]) -> Result<(), String> {
    let mut lines = read_lines();
    if find_block(&lines, name).is_some() {
        return Err(format!("A Host named '{name}' already exists. Edit it instead."));
    }
    if let Some(last) = lines.last_mut() {
        if !last.ends_with('\n') {
            last.push('\n');
        }
    }
    if let Some(last) = lines.last() {
        if !last.trim().is_empty() {
            lines.push("\n".to_string());
        }
    }
    lines.push(format!("Host {name}\n"));
    for (k, v) in options {
        lines.push(format!("    {k} {v}\n"));
    }
    write_lines(&lines)
}

pub fn update_host(
    original_name: &str,
    new_name: &str,
    changes: &HashMap<String, String>,
) -> Result<(), String> {
    if changes.is_empty() && new_name == original_name {
        return Ok(());
    }
    let mut lines = read_lines();
    let b = find_block(&lines, original_name)
        .ok_or_else(|| format!("Host '{original_name}' no longer exists in ~/.ssh/config"))?;
    if new_name != original_name && find_block(&lines, new_name).is_some() {
        return Err(format!("A Host named '{new_name}' already exists."));
    }

    let start = b.start;
    let opts = block_options(&lines, &b);
    let eol = if lines[start].ends_with("\r\n") { "\r\n" } else { "\n" };
    let indent = opts.first().map(|o| o.1.clone()).unwrap_or_else(|| "    ".to_string());
    let last = opts.last().map(|o| o.0).unwrap_or(start);

    let mut deletions: Vec<usize> = Vec::new();
    let mut additions: Vec<String> = Vec::new();
    for (key, new) in changes {
        if let Some((i, ind, k, sep, _val)) = opts.iter().find(|o| o.2.eq_ignore_ascii_case(key)) {
            if new.is_empty() {
                deletions.push(*i);
            } else {
                lines[*i] = format!("{ind}{k}{sep}{new}{eol}");
            }
        } else if !new.is_empty() {
            additions.push(format!("{indent}{key} {new}{eol}"));
        }
    }

    if new_name != original_name {
        if let Some((ind, k, sep, _)) = parse_host_line(&lines[start]) {
            lines[start] = format!("{ind}{k}{sep}{new_name}{eol}");
        }
    }

    if !additions.is_empty() {
        if !lines[last].ends_with('\n') {
            lines[last].push_str(eol);
        }
        lines.splice((last + 1)..(last + 1), additions);
    }
    deletions.sort_unstable_by(|a, b| b.cmp(a));
    for i in deletions {
        lines.remove(i);
    }
    write_lines(&lines)
}

pub fn delete_host(name: &str) -> Result<(), String> {
    let mut lines = read_lines();
    let b = find_block(&lines, name)
        .ok_or_else(|| format!("Host '{name}' no longer exists in ~/.ssh/config"))?;
    let mut start = b.start;
    let mut end = b.end;
    if end < lines.len() && lines[end].trim().is_empty() {
        end += 1;
    } else if end >= lines.len() && start > 0 && lines[start - 1].trim().is_empty() {
        start -= 1;
    }
    lines.drain(start..end);
    write_lines(&lines)
}
