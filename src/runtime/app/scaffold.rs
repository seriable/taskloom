//! Create-only starter projects. Generation never resolves a secret or calls a model.
use std::io::Write;
use std::path::{Path, PathBuf};

const SOURCE: &str = include_str!("../../../examples/starters/main.rs");
const GUIDE: &str = include_str!("../../../examples/starters/README.md");

pub(super) fn create(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() != 6 || args[2] != "--template" || args[4] != "--taskloom-path" {
        return Err("usage: taskloom new DIR --template research|knowledge|approval|business --taskloom-path SOURCE_DIR".into());
    }
    let template = args[3].as_str();
    if !matches!(template, "research" | "knowledge" | "approval" | "business") {
        return Err("template must be research, knowledge, approval or business".into());
    }
    let source = PathBuf::from(&args[5]).canonicalize()?;
    let manifest = std::fs::read_to_string(source.join("Cargo.toml"))?;
    if !manifest.contains("name = \"taskloom\"") || !source.join("src/lib.rs").is_file() {
        return Err("--taskloom-path must name the Taskloom source checkout".into());
    }
    let target = PathBuf::from(&args[1]);
    let name = target
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("DIR needs a UTF-8 project name")?;
    if name.is_empty()
        || name.len() > 64
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        || !name.as_bytes()[0].is_ascii_lowercase()
    {
        return Err("project name must start with a lowercase ASCII letter and contain only lowercase letters, numbers, '-' or '_'".into());
    }
    // JSON string escaping is also valid for TOML basic strings. Forward slashes
    // avoid platform-specific backslash escaping in the generated dependency.
    let raw = source.to_string_lossy();
    let portable = if let Some(unc) = raw.strip_prefix("\\\\?\\UNC\\") {
        format!("//{}", unc.replace('\\', "/"))
    } else {
        raw.strip_prefix("\\\\?\\")
            .unwrap_or(&raw)
            .replace('\\', "/")
    };
    let dependency = serde_json::to_string(&portable)?;
    let cargo = format!("[package]\nname = {name:?}\nversion = \"0.1.0\"\nedition = \"2021\"\nrust-version = \"1.86\"\n\n[workspace]\n\n[dependencies]\ntaskloom = {{ path = {dependency}, features = [\"runtime\", \"openai\"] }}\ntokio = {{ version = \"1\", features = [\"rt\", \"macros\"] }}\nfutures-util = \"0.3\"\nserde = {{ version = \"1\", features = [\"derive\"] }}\nserde_json = \"1\"\nsha2 = \"0.10\"\nhex = \"0.4\"\n");
    // create_dir refuses any existing target, including a symlink. Never merge
    // a template into a user's directory or overwrite an existing project.
    std::fs::create_dir(&target)?;
    std::fs::create_dir(target.join("src"))?;
    std::fs::create_dir(target.join("knowledge"))?;
    write(&target.join("Cargo.toml"), cargo.as_bytes())?;
    write(
        &target.join("src/main.rs"),
        SOURCE.replace("__TASKLOOM_TEMPLATE__", template).as_bytes(),
    )?;
    write(
        &target.join("README.md"),
        GUIDE.replace("__TASKLOOM_TEMPLATE__", template).as_bytes(),
    )?;
    write(
        &target.join(".gitignore"),
        b"/target\n/.taskloom\n/live.json\n/.env\n*.cassette.json\n*.cassette.json.lock\n",
    )?;
    write(
        &target.join("starter.json"),
        br#"{
  "mode": "offline",
  "model": "offline-starter",
  "base_url": "https://api.openai.com/v1",
  "key_env": "OPENAI_API_KEY",
  "namespace": "starter-reviewed-account",
  "prices": [],
  "max_cost_micros": 0
}
"#,
    )?;
    write(
        &target.join("live.example.json"),
        br#"{
  "mode": "openai",
  "model": "REPLACE_WITH_MODEL",
  "base_url": "https://api.openai.com/v1",
  "key_env": "OPENAI_API_KEY",
  "namespace": "REPLACE_WITH_REVIEWED_ACCOUNT",
  "prices": [{"prefix":"REPLACE_WITH_MODEL","input_per_million":0,"output_per_million":0}],
  "max_cost_micros": 1000000
}
"#,
    )?;
    write(&target.join("knowledge/handbook.md"), b"Approval binds the exact tool name and arguments.\nRecovery preserves unknown effects and requires an explicit operator decision.\n")?;
    // Preserve the repository's reviewed dependency resolution for local
    // starters instead of silently pulling newer transitive dependencies.
    if source.join("Cargo.lock").is_file() {
        write(
            &target.join("Cargo.lock"),
            &std::fs::read(source.join("Cargo.lock"))?,
        )?;
    }
    println!(
        "Created {template} starter at {}; dependency source: {}",
        target.display(),
        source.display()
    );
    println!("Read its README.md, then run cargo run -- start demo \"approval recovery\" from that directory. Offline mode sends no model requests.");
    Ok(())
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), std::io::Error> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generates_all_templates_and_refuses_overwrite_or_path_names() {
        let root = tempfile::tempdir().unwrap();
        for template in ["research", "knowledge", "approval", "business"] {
            let target = root.path().join(template);
            let mut args = vec![
                "new".into(),
                target.to_str().unwrap().into(),
                "--template".into(),
                template.into(),
                "--taskloom-path".into(),
                env!("CARGO_MANIFEST_DIR").into(),
            ];
            create(&args).unwrap();
            assert!(std::fs::read_to_string(target.join("src/main.rs"))
                .unwrap()
                .contains(&format!("const TEMPLATE: &str = \"{template}\"")));
            assert!(create(&args).is_err());
            args[1] = root.path().join("BadName").to_str().unwrap().into();
            assert!(create(&args).is_err());
            assert!(!root.path().join("BadName").exists());
        }
    }
}
