use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, Metadata, OpenOptions},
    io::{ErrorKind, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
    sync::OnceLock,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};

const META: &str = ".hino-skill-meta.json";
const MAX_MARKDOWN: usize = 512 * 1024;
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_FILES: usize = 100;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillEntry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub source: String,
    pub file_count: usize,
    pub byte_size: usize,
    pub updated_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillPreview {
    #[serde(flatten)]
    pub entry: SkillEntry,
    pub source_path: String,
    pub markdown: String,
    pub files: Vec<String>,
    pub conflict: bool,
    pub review_token: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct SkillMeta {
    source: String,
    installed_at: String,
}

pub struct SkillsManager<'a> {
    root: &'a Path,
}

struct Snapshot {
    preview: SkillPreview,
    files: BTreeMap<PathBuf, Vec<u8>>,
}

fn io(path: &Path, error: std::io::Error) -> String {
    format!("Skill {}: {error}", path.display())
}

fn no_link(path: &Path, metadata: &Metadata) -> Result<(), String> {
    if metadata.file_type().is_symlink()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return Err(format!(
            "Skill path is a link or reparse point: {}",
            path.display()
        ));
    }
    Ok(())
}

fn checked_metadata(path: &Path) -> Result<Option<Metadata>, String> {
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(format!(
            "Skill path must be absolute and cannot traverse directories: {}",
            path.display()
        ));
    }
    for name in path.components().filter_map(|c| match c {
        Component::Normal(name) => Some(name),
        _ => None,
    }) {
        let name = name.to_str().ok_or("Skill paths must be Unicode.")?;
        if name.ends_with(['.', ' ']) || name.contains([':', '\0']) {
            return Err(format!("Invalid Windows Skill path component: {name}"));
        }
    }
    for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        // The drive prefix alone (C:) is not an absolute directory.
        if !ancestor.has_root() {
            continue;
        }
        match fs::symlink_metadata(ancestor) {
            Ok(metadata) => {
                no_link(ancestor, &metadata)?;
                if ancestor == path {
                    return Ok(Some(metadata));
                }
                if !metadata.is_dir() {
                    return Err(format!(
                        "Skill parent is not a directory: {}",
                        ancestor.display()
                    ));
                }
            }
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(io(ancestor, error)),
        }
    }
    Err(format!("Invalid Skill path: {}", path.display()))
}

fn id_from_path(path: &Path) -> Result<&str, String> {
    let id = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("Skill directory name is missing or invalid.")?;
    validate_id(id)?;
    Ok(id)
}

fn validate_id(id: &str) -> Result<(), String> {
    let path = Path::new(id);
    let stem = id
        .split('.')
        .next()
        .ok_or("Invalid Skill directory name.")?
        .to_ascii_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str())
        || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|tail| tail.chars().count() == 1 && "123456789¹²³".contains(tail))
        });
    if !matches!(path.components().next(), Some(Component::Normal(name)) if name == id)
        || id.starts_with('.')
        || id.ends_with(['.', ' '])
        || id.contains("..")
        || id.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || id.chars().any(char::is_control)
        || device
    {
        return Err(format!("Invalid Skill directory name: {id}"));
    }
    Ok(())
}

fn read_file(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|error| io(path, error))?;
    let metadata = file.metadata().map_err(|error| io(path, error))?;
    no_link(path, &metadata)?;
    if !metadata.is_file() || metadata.len() > limit as u64 {
        return Err(format!(
            "Skill file is unsupported or exceeds its size limit: {}",
            path.display()
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| io(path, error))?;
    if bytes.len() > limit {
        return Err(format!(
            "Skill file exceeds its size limit: {}",
            path.display()
        ));
    }
    Ok(bytes)
}

fn walk(
    root: &Path,
    dir: &Path,
    files: &mut BTreeMap<PathBuf, Vec<u8>>,
    bytes: &mut usize,
) -> Result<(), String> {
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        checked_metadata(&dir)?
            .filter(Metadata::is_dir)
            .ok_or("Skill directory disappeared.")?;
        for item in fs::read_dir(&dir).map_err(|e| io(&dir, e))? {
            let path = item.map_err(|e| io(&dir, e))?.path();
            let metadata = checked_metadata(&path)?.ok_or("Skill file disappeared.")?;
            if metadata.is_dir() {
                id_from_path(&path)?;
                dirs.push(path);
                continue;
            }
            let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
            if relative == Path::new(META) {
                continue;
            }
            if files.len() >= MAX_FILES {
                return Err("Skill exceeds 100 files.".into());
            }
            let limit = if relative == Path::new("SKILL.md") {
                MAX_MARKDOWN.min(MAX_BYTES - *bytes)
            } else {
                MAX_BYTES - *bytes
            };
            let content = read_file(&path, limit)?;
            *bytes += content.len();
            files.insert(relative.to_path_buf(), content);
        }
    }
    Ok(())
}

fn title_and_description(markdown: &str, id: &str) -> (String, String) {
    let mut name = id.to_owned();
    let mut description = String::new();
    let mut lines = markdown.trim_start_matches('\u{feff}').lines();
    if lines.next() == Some("---") {
        for line in lines.by_ref().take_while(|line| line.trim() != "---") {
            if let Some((key, value)) = line.split_once(':') {
                let value = value.trim().trim_matches(['"', '\'']);
                match key {
                    "name" if !value.is_empty() => name = value.to_owned(),
                    "description" => description = value.to_owned(),
                    _ => {}
                }
            }
        }
    }
    if name == id {
        if let Some(heading) = markdown.lines().find_map(|line| line.strip_prefix("# ")) {
            name = heading.trim().to_owned();
        }
    }
    (name, description)
}

fn token(root: &Path, source: &Path, purpose: &str, files: &BTreeMap<PathBuf, Vec<u8>>) -> String {
    static KEY: OnceLock<uuid::Uuid> = OnceLock::new();
    let mut hash = Sha256::new();
    hash.update(KEY.get_or_init(uuid::Uuid::new_v4).as_bytes());
    for field in [
        root.to_string_lossy(),
        source.to_string_lossy(),
        purpose.into(),
    ] {
        hash.update(field.len().to_le_bytes());
        hash.update(field.as_bytes());
    }
    for (path, content) in files {
        let path = path.to_string_lossy();
        hash.update(path.len().to_le_bytes());
        hash.update(path.as_bytes());
        hash.update(content.len().to_le_bytes());
        hash.update(content);
    }
    format!("{:x}", hash.finalize())
}

impl<'a> SkillsManager<'a> {
    pub fn new(root: &'a Path) -> Self {
        Self { root }
    }

    fn directory(&self, enabled: bool) -> PathBuf {
        self.root
            .join(if enabled { "skills" } else { "skills-disabled" })
    }

    fn installed(&self, id: &str) -> Result<Option<(PathBuf, bool)>, String> {
        validate_id(id)?;
        let mut found = None;
        for enabled in [true, false] {
            let path = self.directory(enabled).join(id);
            if let Some(metadata) = checked_metadata(&path)? {
                if found.is_some() || !metadata.is_dir() {
                    return Err(format!("Skill directory conflict: {}", path.display()));
                }
                found = Some((path, enabled));
            }
        }
        Ok(found)
    }

    fn snapshot(&self, path: &Path, installed: Option<bool>) -> Result<Snapshot, String> {
        let metadata = checked_metadata(path)?
            .ok_or_else(|| format!("Skill path does not exist: {}", path.display()))?;
        let dir = if metadata.is_dir() {
            path
        } else if path.file_name().is_some_and(|name| name == "SKILL.md") {
            path.parent().ok_or("SKILL.md has no parent directory.")?
        } else {
            return Err("Select a Skill directory or its SKILL.md file.".into());
        };
        let id = id_from_path(dir)?.to_owned();
        let mut files = BTreeMap::new();
        let mut byte_size = 0;
        walk(dir, dir, &mut files, &mut byte_size)?;
        let markdown = std::str::from_utf8(
            files
                .get(Path::new("SKILL.md"))
                .ok_or("Skill directory is missing SKILL.md.")?,
        )
        .map_err(|error| format!("SKILL.md UTF-8: {error}"))?
        .to_owned();
        let (name, description) = title_and_description(&markdown, &id);
        let source_path = dir
            .to_str()
            .ok_or("Skill paths must be Unicode.")?
            .to_owned();
        let meta = dir.join(META);
        let source = if installed.is_some() && checked_metadata(&meta)?.is_some() {
            let meta: SkillMeta = serde_json::from_slice(&read_file(&meta, MAX_MARKDOWN)?)
                .map_err(|error| format!("Skill metadata: {error}"))?;
            meta.source
        } else {
            source_path.clone()
        };
        let updated = fs::metadata(dir.join("SKILL.md"))
            .and_then(|meta| meta.modified())
            .map_err(|error| io(&dir.join("SKILL.md"), error))?;
        let conflict = installed.is_none() && self.installed(&id)?.is_some();
        let review_token = token(
            self.root,
            dir,
            if installed.is_some() {
                "enable"
            } else {
                "install"
            },
            &files,
        );
        let entry = SkillEntry {
            id,
            name,
            description,
            enabled: installed == Some(true),
            source,
            file_count: files.len(),
            byte_size,
            updated_at: chrono::DateTime::<chrono::Utc>::from(updated).to_rfc3339(),
        };
        let paths = files
            .keys()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .collect();
        Ok(Snapshot {
            preview: SkillPreview {
                entry,
                source_path,
                markdown,
                files: paths,
                conflict,
                review_token,
            },
            files,
        })
    }

    pub fn preview_skill_source(&self, source: &Path) -> Result<SkillPreview, String> {
        Ok(self.snapshot(source, None)?.preview)
    }

    pub fn read_installed_skill(&self, id: &str) -> Result<SkillPreview, String> {
        let (path, enabled) = self.installed(id)?.ok_or("Skill is no longer installed.")?;
        Ok(self.snapshot(&path, Some(enabled))?.preview)
    }

    pub fn list_skills(&self) -> Result<Vec<SkillEntry>, String> {
        let mut skills = Vec::new();
        for enabled in [true, false] {
            let dir = self.directory(enabled);
            let Some(metadata) = checked_metadata(&dir)? else {
                continue;
            };
            if !metadata.is_dir() {
                return Err(format!("Skill store is not a directory: {}", dir.display()));
            }
            for item in fs::read_dir(&dir).map_err(|e| io(&dir, e))? {
                let path = item.map_err(|e| io(&dir, e))?.path();
                let metadata = checked_metadata(&path)?.ok_or("Skill path disappeared.")?;
                if metadata.is_dir() && checked_metadata(&path.join("SKILL.md"))?.is_some() {
                    let id = id_from_path(&path)?;
                    skills.push(self.read_installed_skill(id)?.entry);
                }
            }
        }
        skills.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(skills)
    }

    pub fn install_skill(
        &self,
        source: &Path,
        enable: bool,
        overwrite: bool,
        review: &str,
    ) -> Result<SkillEntry, String> {
        let snapshot = self.snapshot(source, None)?;
        if snapshot.preview.review_token != review {
            return Err(
                "Skill review is missing or the source changed. Preview the complete source again."
                    .into(),
            );
        }
        let id = &snapshot.preview.entry.id;
        let previous = self.installed(id)?;
        if previous.is_some() && !overwrite {
            return Err(format!("Skill already exists: {id}"));
        }
        let target_dir = self.directory(enable);
        fs::create_dir_all(&target_dir).map_err(|error| io(&target_dir, error))?;
        checked_metadata(&target_dir)?
            .filter(Metadata::is_dir)
            .ok_or("Skill directory disappeared.")?;
        let staging = tempfile::tempdir_in(self.root).map_err(|error| io(self.root, error))?;
        let staged = staging.path().join(id);
        fs::create_dir(&staged).map_err(|error| io(&staged, error))?;
        for (relative, contents) in snapshot.files {
            let target = staged.join(relative);
            let parent = target.parent().ok_or("Skill file has no parent.")?;
            fs::create_dir_all(parent).map_err(|error| io(parent, error))?;
            fs::write(&target, contents).map_err(|error| io(&target, error))?;
        }
        let meta = serde_json::to_vec(&SkillMeta {
            source: snapshot.preview.source_path,
            installed_at: chrono::Utc::now().to_rfc3339(),
        })
        .map_err(|e| e.to_string())?;
        fs::write(staged.join(META), meta).map_err(|error| io(&staged.join(META), error))?;
        let target = target_dir.join(id);
        let backup = staging.path().join(".previous");
        if let Some((path, _)) = &previous {
            // Inspect the whole old tree before it is moved and removed.
            self.snapshot(path, previous.as_ref().map(|(_, enabled)| *enabled))?;
            fs::rename(path, &backup).map_err(|error| io(path, error))?;
        }
        if let Err(error) = fs::rename(&staged, &target) {
            if let Some((path, _)) = previous {
                if let Err(restore) = fs::rename(&backup, &path) {
                    let retained = staging.keep();
                    return Err(format!(
                        "{}; restore failed: {restore}; backup: {}",
                        io(&target, error),
                        retained.display()
                    ));
                }
            }
            return Err(io(&target, error));
        }
        staging.close().map_err(|error| io(self.root, error))?;
        Ok(self.read_installed_skill(id)?.entry)
    }

    pub fn set_skill_enabled(
        &self,
        id: &str,
        enabled: bool,
        review: Option<&str>,
    ) -> Result<SkillEntry, String> {
        let (path, was_enabled) = self.installed(id)?.ok_or("Skill is no longer installed.")?;
        let preview = self.snapshot(&path, Some(was_enabled))?.preview;
        if was_enabled == enabled {
            return Ok(preview.entry);
        }
        if enabled && review != Some(&preview.review_token) {
            return Err("Preview the installed Skill again before enabling it.".into());
        }
        let dir = self.directory(enabled);
        fs::create_dir_all(&dir).map_err(|error| io(&dir, error))?;
        let target = dir.join(id);
        if checked_metadata(&target)?.is_some() {
            return Err(format!("Skill already exists: {id}"));
        }
        fs::rename(&path, &target).map_err(|error| io(&path, error))?;
        Ok(SkillEntry {
            enabled,
            ..preview.entry
        })
    }

    pub fn delete_skill(&self, id: &str) -> Result<(), String> {
        let (path, enabled) = self.installed(id)?.ok_or("Skill is no longer installed.")?;
        self.snapshot(&path, Some(enabled))?;
        fs::remove_dir_all(&path).map_err(|error| io(&path, error))
    }
}
