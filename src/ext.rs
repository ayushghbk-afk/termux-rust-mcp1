//! File-backed skills and plugins.
//!
//! Skills:  <root>/skills/<name>/SKILL.md   instructions the agent reads before a task
//! Plugins: <root>/plugins/<name>/plugin.json  + any files; `command` runs with `sh -c`
//!          inside the plugin folder. Input arrives in the PLUGIN_ARGS env var (JSON),
//!          never interpolated into the command line.

use serde_json::{json, Value};
use std::{
    fs,
    path::{Component, Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::Command;

const MAX_FILE: u64 = 1024 * 1024;
const MAX_OUT: usize = 20_000;

async fn run(cmd: &str, args: &[&str]) -> Result<(), String> {
    let fut = Command::new(cmd).args(args).env("GIT_TERMINAL_PROMPT", "0").stdin(Stdio::null()).kill_on_drop(true).output();
    let out = tokio::time::timeout(Duration::from_secs(120), fut).await.map_err(|_| format!("{cmd} timed out"))?.map_err(s)?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("{cmd} failed: {}", cap(&out.stderr).trim()))
    }
}

fn find_skills(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if dir.join("SKILL.md").is_file() {
        out.push(dir.to_path_buf());
        return;
    }
    if depth >= 4 {
        return;
    }
    for name in file_names(dir) {
        let p = dir.join(&name);
        if name != ".git" && fs::symlink_metadata(&p).map(|m| m.is_dir()).unwrap_or(false) {
            find_skills(&p, depth + 1, out);
        }
    }
}

/// Copies regular files only (symlinks are skipped), within a file-count and byte budget.
fn copy_tree(from: &Path, to: &Path, budget: &mut (usize, u64)) -> Result<(), String> {
    fs::create_dir_all(to).map_err(s)?;
    for name in file_names(from) {
        if name == ".git" {
            continue;
        }
        let src = from.join(&name);
        let meta = fs::symlink_metadata(&src).map_err(s)?;
        if meta.is_dir() {
            copy_tree(&src, &to.join(&name), budget)?;
        } else if meta.is_file() {
            if budget.0 == 0 || meta.len() > budget.1 {
                return Err("skill is too large (max 500 files, 20 MiB)".into());
            }
            budget.0 -= 1;
            budget.1 -= meta.len();
            fs::copy(&src, to.join(&name)).map_err(s)?;
        }
    }
    Ok(())
}

pub struct Ext {
    root: PathBuf,
}

fn s<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cap(bytes: &[u8]) -> String {
    let t = String::from_utf8_lossy(bytes);
    if t.chars().count() > MAX_OUT {
        let head: String = t.chars().take(MAX_OUT).collect();
        format!("{head}\n...[truncated]")
    } else {
        t.into_owned()
    }
}

/// Reads one key from the YAML-style frontmatter block of a SKILL.md.
fn frontmatter(text: &str, key: &str) -> String {
    let mut lines = text.lines().peekable();
    if lines.next().map(str::trim) != Some("---") {
        return String::new();
    }
    let prefix = format!("{key}:");
    while let Some(line) = lines.next() {
        if line.trim() == "---" {
            break;
        }
        if let Some(v) = line.strip_prefix(&prefix) {
            let v = v.trim();
            // YAML block scalar: join the indented lines that follow.
            if v.starts_with('|') || v.starts_with('>') {
                let mut parts = Vec::new();
                while let Some(l) = lines.peek() {
                    if !l.starts_with(' ') && !l.is_empty() {
                        break;
                    }
                    parts.push(l.trim());
                    lines.next();
                }
                return one_line(&parts.join(" "));
            }
            return v.trim_matches(|c| c == '"' || c == '\'').to_string();
        }
    }
    String::new()
}

fn read_capped(path: &Path) -> Result<String, String> {
    let meta = fs::metadata(path).map_err(s)?;
    if meta.len() > MAX_FILE {
        return Err(format!("{} is larger than 1 MiB", path.display()));
    }
    fs::read_to_string(path).map_err(s)
}

fn file_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

impl Ext {
    pub fn new(root: PathBuf) -> Self {
        Ext { root }
    }

    fn skills_dir(&self) -> PathBuf {
        self.root.join("skills")
    }

    fn plugins_dir(&self) -> PathBuf {
        self.root.join("plugins")
    }

    fn check_name(name: &str) -> Result<(), String> {
        let ok = !name.is_empty()
            && name.len() <= 64
            && !name.starts_with('-')
            && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if ok {
            Ok(())
        } else {
            Err(format!("invalid name '{name}': use 1-64 chars from a-z, 0-9, '-', not starting with '-'"))
        }
    }

    fn check_rel(rel: &str) -> Result<PathBuf, String> {
        let p = Path::new(rel);
        let safe = !rel.is_empty() && p.components().all(|c| matches!(c, Component::Normal(_)));
        if !safe {
            return Err(format!("invalid relative path '{rel}'"));
        }
        Ok(p.to_path_buf())
    }

    // ---------------- skills ----------------

    pub fn skill_list(&self) -> Result<Value, String> {
        let dir = self.skills_dir();
        let mut out = Vec::new();
        if dir.exists() {
            for entry in fs::read_dir(&dir).map_err(s)?.filter_map(|e| e.ok()) {
                let md = entry.path().join("SKILL.md");
                if let Ok(text) = read_capped(&md) {
                    out.push(json!({
                        "name": entry.file_name().to_string_lossy(),
                        "description": frontmatter(&text, "description"),
                    }));
                }
            }
        }
        out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Ok(json!({"skills": out}))
    }

    pub fn skill_read(&self, name: &str) -> Result<Value, String> {
        Self::check_name(name)?;
        let dir = self.skills_dir().join(name);
        let content = read_capped(&dir.join("SKILL.md")).map_err(|_| format!("skill '{name}' not found"))?;
        let files: Vec<String> = file_names(&dir).into_iter().filter(|f| f != "SKILL.md").collect();
        Ok(json!({"name": name, "content": content, "other_files": files}))
    }

    pub fn skill_write(&self, name: &str, description: &str, content: &str) -> Result<Value, String> {
        Self::check_name(name)?;
        let desc = one_line(description);
        if desc.is_empty() {
            return Err("description is empty".into());
        }
        let dir = self.skills_dir().join(name);
        fs::create_dir_all(&dir).map_err(s)?;
        let text = format!("---\nname: {name}\ndescription: {desc}\n---\n\n{}\n", content.trim_end());
        fs::write(dir.join("SKILL.md"), &text).map_err(s)?;
        Ok(json!({"saved": name, "description": desc, "bytes": text.len()}))
    }

    /// Installs skills from a git URL (GitHub /tree/ links work), a .zip URL or path,
    /// a raw SKILL.md URL, or a local folder.
    pub async fn skill_install(&self, source: &str, subpath: &str, replace: bool) -> Result<Value, String> {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(s)?.as_nanos();
        let tmp = self.root.join(format!("tmp-{stamp}"));
        fs::create_dir_all(&tmp).map_err(s)?;
        let result = self.install_from(source.trim(), subpath.trim().trim_matches('/'), replace, &tmp).await;
        let _ = fs::remove_dir_all(&tmp);
        result
    }

    async fn install_from(&self, source: &str, subpath: &str, replace: bool, tmp: &Path) -> Result<Value, String> {
        let fetched = tmp.join("src");
        let dest = fetched.display().to_string();
        let mut sub = subpath.to_string();
        let is_url = source.starts_with("https://");
        if source.starts_with('-') || source.contains("://") && !is_url {
            return Err("source must be an https URL or a local path".into());
        }
        if is_url && source.ends_with(".md") {
            fs::create_dir_all(&fetched).map_err(s)?;
            let url = source.replace("://github.com/", "://raw.githubusercontent.com/").replace("/blob/", "/");
            run("curl", &["-fsSL", "--max-filesize", "1048576", "-o", &format!("{dest}/SKILL.md"), &url]).await?;
        } else if source.ends_with(".zip") {
            let zip = if is_url {
                let z = tmp.join("a.zip").display().to_string();
                run("curl", &["-fsSL", "--max-filesize", "20971520", "-o", &z, source]).await?;
                z
            } else {
                source.to_string()
            };
            if cfg!(windows) {
                // Windows has no unzip; its bundled tar reads zip files.
                fs::create_dir_all(&fetched).map_err(s)?;
                run("tar", &["-xf", &zip, "-C", &dest]).await?;
            } else {
                run("unzip", &["-q", &zip, "-d", &dest]).await?;
            }
        } else if is_url {
            let mut repo = source.trim_end_matches('/').to_string();
            let mut branch = String::new();
            if let Some((r, rest)) = repo.clone().split_once("/tree/") {
                let (b, p) = rest.split_once('/').unwrap_or((rest, ""));
                repo = r.to_string();
                branch = b.to_string();
                if sub.is_empty() {
                    sub = p.to_string();
                }
            }
            let mut args = vec!["clone", "-q", "--depth", "1"];
            if !branch.is_empty() {
                args.extend(["--branch", branch.as_str()]);
            }
            args.extend(["--", repo.as_str(), dest.as_str()]);
            run("git", &args).await?;
        }
        let base = if is_url || source.ends_with(".zip") { fetched } else { PathBuf::from(source) };
        let base = if sub.is_empty() { base } else { base.join(Self::check_rel(&sub)?) };
        if !base.is_dir() {
            return Err("skill folder not found in source".into());
        }

        let mut found = Vec::new();
        find_skills(&base, 0, &mut found);
        if found.is_empty() {
            return Err("no SKILL.md found in source".into());
        }
        if found.len() > 1 {
            let paths: Vec<String> = found.iter().map(|d| d.strip_prefix(&base).unwrap_or(d).display().to_string()).collect();
            return Ok(json!({"installed": false, "reason": "several skills found; call again with path set to one", "paths": paths}));
        }

        let dir = &found[0];
        let text = read_capped(&dir.join("SKILL.md"))?;
        let mut name = frontmatter(&text, "name");
        if name.is_empty() {
            name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        }
        Self::check_name(&name)?;
        let target = self.skills_dir().join(&name);
        if target.exists() && !replace {
            return Err(format!("skill '{name}' already exists; pass replace=true to overwrite"));
        }
        let staged = tmp.join("staged");
        let mut budget = (500usize, 20u64 * 1024 * 1024);
        copy_tree(dir, &staged, &mut budget)?;
        fs::create_dir_all(self.skills_dir()).map_err(s)?;
        if target.exists() {
            fs::remove_dir_all(&target).map_err(s)?;
        }
        fs::rename(&staged, &target).map_err(s)?;
        Ok(json!({"installed": true, "name": name, "description": frontmatter(&text, "description"), "source": source}))
    }

    pub fn skill_file(&self, name: &str, file: &str) -> Result<Value, String> {
        Self::check_name(name)?;
        let path = self.skills_dir().join(name).join(Self::check_rel(file)?);
        Ok(json!({"name": name, "file": file, "content": read_capped(&path)?}))
    }

    pub fn skill_delete(&self, name: &str) -> Result<Value, String> {
        Self::check_name(name)?;
        let dir = self.skills_dir().join(name);
        let existed = dir.exists();
        if existed {
            fs::remove_dir_all(&dir).map_err(s)?;
        }
        Ok(json!({"deleted": existed, "name": name}))
    }

    // ---------------- plugins ----------------

    fn read_manifest(&self, name: &str) -> Result<Value, String> {
        Self::check_name(name)?;
        let text = read_capped(&self.plugins_dir().join(name).join("plugin.json"))
            .map_err(|_| format!("plugin '{name}' not found"))?;
        serde_json::from_str(&text).map_err(|e| format!("plugin '{name}' has a bad plugin.json: {e}"))
    }

    pub fn plugin_list(&self) -> Result<Value, String> {
        let dir = self.plugins_dir();
        let mut out = Vec::new();
        if dir.exists() {
            for entry in fs::read_dir(&dir).map_err(s)?.filter_map(|e| e.ok()) {
                let name = entry.file_name().to_string_lossy().into_owned();
                if let Ok(m) = self.read_manifest(&name) {
                    out.push(json!({
                        "name": name,
                        "description": m["description"],
                        "command": m["command"],
                        "timeout_secs": m["timeout_secs"],
                    }));
                }
            }
        }
        out.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        Ok(json!({"plugins": out}))
    }

    pub fn plugin_write(
        &self,
        name: &str,
        description: &str,
        command: &str,
        timeout_secs: i64,
        files: &Value,
    ) -> Result<Value, String> {
        Self::check_name(name)?;
        if command.trim().is_empty() {
            return Err("command is empty".into());
        }
        // Validate every extra file before touching disk, so a bad path installs nothing.
        let mut extra: Vec<(PathBuf, String, String)> = Vec::new();
        if let Some(map) = files.as_object() {
            for (rel, content) in map {
                if rel == "plugin.json" {
                    return Err("use the command/description fields to change plugin.json, not files".into());
                }
                let p = Self::check_rel(rel)?;
                let text = content.as_str().ok_or_else(|| format!("file '{rel}' must be a string"))?;
                extra.push((p, rel.clone(), text.to_string()));
            }
        }

        let dir = self.plugins_dir().join(name);
        fs::create_dir_all(&dir).map_err(s)?;
        let manifest = json!({
            "name": name,
            "description": one_line(description),
            "command": command,
            "timeout_secs": timeout_secs.clamp(1, 600),
        });
        fs::write(dir.join("plugin.json"), serde_json::to_string_pretty(&manifest).map_err(s)?).map_err(s)?;

        let mut written = vec!["plugin.json".to_string()];
        for (p, rel, text) in extra {
            let target = dir.join(p);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(s)?;
            }
            fs::write(&target, text).map_err(s)?;
            written.push(rel);
        }
        Ok(json!({"saved": manifest, "files": written, "path": dir.display().to_string()}))
    }

    pub fn plugin_delete(&self, name: &str) -> Result<Value, String> {
        Self::check_name(name)?;
        let dir = self.plugins_dir().join(name);
        let existed = dir.exists();
        if existed {
            fs::remove_dir_all(&dir).map_err(s)?;
        }
        Ok(json!({"deleted": existed, "name": name}))
    }

    pub async fn plugin_run(&self, name: &str, input: &Value, timeout: Option<i64>, image: &Path) -> Result<String, String> {
        let manifest = self.read_manifest(name)?;
        let command = manifest["command"].as_str().ok_or("plugin.json has no command")?.to_string();
        let secs = timeout
            .or(manifest["timeout_secs"].as_i64())
            .unwrap_or(60)
            .clamp(1, 600) as u64;
        let dir = self.plugins_dir().join(name);

        let fut = crate::platform::shell(&command)
            .current_dir(&dir)
            .env("PLUGIN_ARGS", input.to_string())
            .env("PLUGIN_NAME", name)
            .env("PLUGIN_IMAGE", image)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .output();

        let out = match tokio::time::timeout(Duration::from_secs(secs), fut).await {
            Ok(r) => r.map_err(s)?,
            Err(_) => return Err(format!("plugin '{name}' timed out after {secs}s")),
        };
        let code = out.status.code().map_or("signal".to_string(), |c| c.to_string());
        Ok(format!(
            "exit: {code}\n--- stdout ---\n{}\n--- stderr ---\n{}",
            cap(&out.stdout),
            cap(&out.stderr)
        ))
    }
}
