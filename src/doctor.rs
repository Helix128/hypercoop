use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use hypercoop::config;
use serde_json::Value;

use crate::{
    approval,
    emitters::Target,
    plugin,
    setup::{
        self, AGY_MCP, AGY_SETTINGS, CLAUDE_DEPTH, CLAUDE_ENABLED, CLAUDE_MCP, CLAUDE_SETTINGS,
        CLAUDE_USER_MCP, CODEX,
    },
    status,
};

pub fn run(target: Target) -> Result<bool, String> {
    let home = setup::home()?;
    run_with(
        Path::new("."),
        &home,
        target,
        version,
        crate::optimize::tool_in_path("hypercomp"),
    )
}

pub(crate) fn run_with(
    root: &Path,
    home: &Path,
    target: Target,
    version_fn: impl Fn(&str) -> Result<Option<String>, String>,
    hc_present: bool,
) -> Result<bool, String> {
    let cfg = config::load(root)?;
    let targets: &[_] = match target {
        Target::All => &[
            (Target::Codex, "codex"),
            (Target::Claude, "claude"),
            (Target::Agy, "agy"),
        ],
        Target::Codex => &[(target, "codex")],
        Target::Claude => &[(target, "claude")],
        Target::Agy => &[(target, "agy")],
        Target::Opencode => &[(target, "opencode")],
    };

    let mut ready = true;
    for tool in ["hypercoop", "git"]
        .into_iter()
        .chain(targets.iter().map(|(_, name)| *name))
    {
        let detected = version_fn(tool)?;
        ready &= detected.is_some();
        println!(
            "{tool} --version: {}",
            detected.as_deref().unwrap_or("not found")
        );
        if tool == "git" && detected.is_none() && cfg!(windows) {
            println!("git: install Git for Windows; it provides git and the sh that runs hooks");
        }
    }
    for &(target, name) in targets {
        let state = status::target_status_in(root, target)?;
        if matches!(target, Target::Opencode) {
            let (mcp, plugin) = opencode(root, home)?;
            ready &= state == "complete" && mcp;
            println!(
                "{name}: {state} | MCP: {} | subagent limits: not applicable | hypercompact plugin: {}",
                if mcp { "registered" } else { "missing" },
                if plugin { "present" } else { "absent" }
            );
            continue;
        }
        let (mcp, limits) = match target {
            Target::Codex => codex(root, home)?,
            Target::Claude => claude(root, home)?,
            Target::Agy => agy(home)?,
            Target::Opencode => unreachable!(),
            Target::All => unreachable!(),
        };
        ready &= state == "complete" && mcp && limits.unwrap_or(true);
        let mcp = if mcp {
            "registered"
        } else {
            "not registered or disabled"
        };
        let limits = match limits {
            Some(true) => "present",
            Some(false) => "missing or invalid",
            None => "not applicable",
        };
        println!("{name}: {state} | MCP: {mcp} | subagent limits: {limits}");
        if matches!(target, Target::Claude)
            && plugin::in_place(home)
            && let Some(path) = plugin_disabled(root, home)?
        {
            println!(
                "claude plugin {}: disabled by enabledPlugins in {}",
                plugin::ID,
                path.display()
            );
        }
        if matches!(target, Target::Codex) {
            println!("{}", codex_subagent_default(root, home)?);
        }
    }

    let git = metadata(&root.join(".git"))?.is_some_and(|entry| entry.is_dir());
    let hook =
        git && metadata(&root.join(".git/hooks/pre-commit"))?.is_some_and(|entry| entry.is_file());
    println!(".git/: {}", if git { "present" } else { "absent" });
    println!(
        "pre-commit: {} (optional)",
        if hook { "installed" } else { "absent" }
    );
    println!(
        "mode: {} | max_parallel: {} | max_qa_retries: {}",
        cfg.mode, cfg.max_parallel, cfg.max_qa_retries
    );
    println!(
        "contracts: {}",
        status::contracts_status(root, &approval::inspect(root), cfg.mode)?
    );
    println!(
        "hypercompact (hypercomp): {}",
        if hc_present {
            "available (advisory Layer 0 evidence folding)"
        } else {
            "absent (advisory; Layer 0 evidence folding optional)"
        }
    );
    crate::optimize::print_advisory(root);
    Ok(ready)
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>, String> {
    match fs::metadata(path) {
        Ok(entry) => Ok(Some(entry)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

fn version(name: &str) -> Result<Option<String>, String> {
    let launch = |command: &str| {
        Command::new(command)
            .arg("--version")
            .stdin(Stdio::null())
            .output()
    };
    let output = launch(name);
    #[cfg(windows)]
    let output = if output
        .as_ref()
        .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    {
        [".cmd", ".bat"]
            .iter()
            .map(|extension| launch(&format!("{name}{extension}")))
            .find(|result| {
                !result
                    .as_ref()
                    .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
            })
            .unwrap_or(output)
    } else {
        output
    };
    match output {
        Ok(output) if output.status.success() => Ok([&output.stdout, &output.stderr]
            .into_iter()
            .find_map(|bytes| {
                String::from_utf8_lossy(bytes)
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .map(str::to_owned)
            })),
        Ok(_) => Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{name} --version: {error}")),
    }
}

fn codex(root: &Path, home: &Path) -> Result<(bool, Option<bool>), String> {
    let local = root.join(CODEX);
    let global = home.join(CODEX);
    let local = setup::parse_toml(&local, setup::read(&local)?.as_deref())?;
    let global = setup::parse_toml(&global, setup::read(&global)?.as_deref())?;
    let get =
        |path: &[&str]| setup::toml_at(&local, path).or_else(|| setup::toml_at(&global, path));
    let server = |key| get(&["mcp_servers", "hypercoop", key]);
    let threads = [&local, &global].into_iter().find_map(|doc| {
        setup::toml_at(doc, &["agents", "max_concurrent_threads_per_session"])
            .or_else(|| setup::toml_at(doc, &["agents", "max_threads"]))
    });
    let positive = |item: &toml_edit::Item| item.as_integer().is_some_and(|value| value > 0);
    let limits = threads.is_some_and(positive)
        && get(&["agents", "max_depth"]).is_some_and(positive)
        && get(&["agents", "enabled"]).and_then(toml_edit::Item::as_bool) != Some(false);
    let mcp = server("command")
        .and_then(toml_edit::Item::as_str)
        .is_some_and(hypercoop_command)
        && server("args")
            .and_then(toml_edit::Item::as_array)
            .is_some_and(|args| {
                args.len() == 1 && args.get(0).and_then(toml_edit::Value::as_str) == Some("mcp")
            })
        && server("enabled").and_then(toml_edit::Item::as_bool) != Some(false)
        && server("url").is_none();
    Ok((mcp, Some(limits)))
}

/// Advisory only: a configured default keeps a spawn without a model off the session model.
fn codex_subagent_default(root: &Path, home: &Path) -> Result<String, String> {
    let mut docs = Vec::new();
    for dir in [root, home] {
        let path = dir.join(CODEX);
        docs.push(setup::parse_toml(&path, setup::read(&path)?.as_deref())?);
    }
    let get = |key| {
        docs.iter()
            .find_map(|doc| setup::toml_at(doc, &["agents", key]))
            .and_then(toml_edit::Item::as_str)
    };
    let effort = get("default_subagent_reasoning_effort");
    Ok(match get("default_subagent_model") {
        Some(model) => format!(
            "codex subagent default: {model} (effort: {})",
            effort.unwrap_or("model default")
        ),
        None => "codex subagent default: unset; subagents without an explicit model inherit the session model (optional: agents.default_subagent_model)".into(),
    })
}

fn read_json(path: &Path) -> Result<Value, String> {
    setup::parse_json(path, setup::read(path)?.as_deref())
}

fn claude(root: &Path, home: &Path) -> Result<(bool, Option<bool>), String> {
    let servers = read_json(&root.join(CLAUDE_MCP))?;
    let local = read_json(&root.join(CLAUDE_SETTINGS))?;
    let global = read_json(&home.join(CLAUDE_SETTINGS))?;
    let setting = |key: &str| local.get(key).or_else(|| global.get(key));
    let contains_hypercoop = |value: &Value| {
        value
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item == "hypercoop"))
    };
    let enabled = (setting(CLAUDE_ENABLED).is_some_and(contains_hypercoop)
        || setting("enableAllProjectMcpServers").and_then(Value::as_bool) == Some(true))
        && !setting("disabledMcpjsonServers").is_some_and(contains_hypercoop);
    let depth = local["env"]
        .get(CLAUDE_DEPTH)
        .or_else(|| global["env"].get(CLAUDE_DEPTH))
        .and_then(Value::as_str)
        .and_then(|value| value.parse::<u32>().ok())
        .is_some_and(|depth| depth > 0);
    let plugin = plugin::in_place(home)
        && json_mcp(&read_json(&home.join(plugin::FILES[1].0))?["mcpServers"]["hypercoop"])
        && plugin_disabled(root, home)?.is_none();
    Ok((
        plugin
            || (json_mcp(&servers["mcpServers"]["hypercoop"]) && enabled)
            || json_mcp(&read_json(&home.join(CLAUDE_USER_MCP))?["mcpServers"]["hypercoop"]),
        Some(depth),
    ))
}

/// The settings file that disables the plugin folder, the most specific one that says either way.
fn plugin_disabled(root: &Path, home: &Path) -> Result<Option<PathBuf>, String> {
    for path in [
        root.join(".claude/settings.local.json"),
        root.join(CLAUDE_SETTINGS),
        home.join(CLAUDE_SETTINGS),
    ] {
        if let Some(enabled) = read_json(&path)?["enabledPlugins"][plugin::ID].as_bool() {
            return Ok((!enabled).then_some(path));
        }
    }
    Ok(None)
}

fn agy(home: &Path) -> Result<(bool, Option<bool>), String> {
    let mcp_config = read_json(&home.join(AGY_MCP))?;
    if json_mcp(&mcp_config["mcpServers"]["hypercoop"]) {
        return Ok((true, None));
    }
    let settings = read_json(&home.join(AGY_SETTINGS))?;
    Ok((json_mcp(&settings["mcpServers"]["hypercoop"]), None))
}

fn opencode(root: &Path, home: &Path) -> Result<(bool, bool), String> {
    let global = home.join(".config/opencode");
    let project = root.join(".opencode");
    let mut registered = false;
    let mut named = false;
    for dir in [root, project.as_path(), global.as_path()] {
        for file in ["opencode.jsonc", "opencode.json"] {
            let path = dir.join(file);
            let config = setup::parse_jsonc(&path, setup::read(&path)?.as_deref())?;
            registered |= setup::opencode_registered(&config);
            named |= ["plugin", "plugins"].iter().any(|key| {
                config[key].as_array().is_some_and(|items| {
                    items
                        .iter()
                        .filter_map(Value::as_str)
                        .any(|item| item.contains("hypercompact"))
                })
            });
        }
    }
    let file = |dir: &Path| dir.join("plugins/hypercompact.js").is_file();
    Ok((registered, named || file(&global) || file(&project)))
}

fn json_mcp(config: &Value) -> bool {
    config["command"].as_str().is_some_and(hypercoop_command)
        && config["args"] == serde_json::json!(["mcp"])
        && config["disabled"].as_bool() != Some(true)
        && config.get("serverUrl").is_none()
        && config.get("url").is_none()
        && config.get("type").is_none_or(|value| value == "stdio")
}

fn hypercoop_command(command: &str) -> bool {
    Path::new(command)
        .file_name()
        .and_then(|file| file.to_str())
        .is_some_and(|name| {
            name == "hypercoop" || (cfg!(windows) && name.eq_ignore_ascii_case("hypercoop.exe"))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{init, setup};

    #[test]
    fn doctor_checks_coexistence_agy_fallback_and_advisory_hc_hooks() {
        let root_dir = tempfile::tempdir().unwrap();
        let home_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path();
        let home = home_dir.path();

        init::run_in(root, Target::All, None, false, false).unwrap();
        setup::run_in(
            root,
            None,
            setup::Options {
                target: Some(Target::All),
                global: false,
                dry_run: false,
                force: false,
                optimize: false,
            },
        )
        .unwrap();

        // Add hypercompact coexistence artifacts in codex, claude, and agy.
        let codex_path = root.join(CODEX);
        let codex_existing = fs::read_to_string(&codex_path).unwrap();
        fs::write(
            &codex_path,
            format!(
                "{codex_existing}\n# BEGIN hypercompact-skills MCP\n[mcp_servers.hypercompact-skills]\ncommand = \"hypercomp\"\nargs = [\"skills\", \"mcp\"]\n# END hypercompact-skills MCP\n"
            ),
        )
        .unwrap();

        fs::create_dir_all(root.join(".agents/plugins/hypercompact")).unwrap();
        fs::create_dir_all(home.join(".gemini/config/plugins/hypercompact")).unwrap();

        // First register AGY via ~/.gemini/settings.json fallback.
        fs::create_dir_all(home.join(".gemini")).unwrap();
        fs::write(
            home.join(AGY_SETTINGS),
            r#"{"theme":"dark","mcpServers":{"hypercoop":{"command":"hypercoop","args":["mcp"]}}}"#,
        )
        .unwrap();
        assert_eq!(agy(home).unwrap(), (true, None));

        // Now also register via ~/.gemini/config/mcp_config.json.
        setup::run_in(
            root,
            Some(home),
            setup::Options {
                target: Some(Target::Agy),
                global: true,
                dry_run: false,
                force: false,
                optimize: false,
            },
        )
        .unwrap();
        assert_eq!(agy(home).unwrap(), (true, None));

        assert_eq!(codex(root, home).unwrap(), (true, Some(true)));
        assert_eq!(claude(root, home).unwrap(), (true, Some(true)));

        let stub_probe = |tool: &str| Ok(Some(format!("{tool} stub 1.0")));
        assert!(run_with(root, home, Target::All, stub_probe, false).unwrap());
        assert!(run_with(root, home, Target::All, stub_probe, true).unwrap());
    }

    #[test]
    fn opencode_doctor_reports_mcp_profiles_and_plugin() {
        let root_dir = tempfile::tempdir().unwrap();
        let home_dir = tempfile::tempdir().unwrap();
        let (root, home) = (root_dir.path(), home_dir.path());
        let probe = |tool: &str| Ok(Some(format!("{tool} stub 1.0")));

        init::run_in(root, Target::Opencode, None, false, false).unwrap();
        assert_eq!(opencode(root, home).unwrap(), (false, false));
        assert!(!run_with(root, home, Target::Opencode, probe, false).unwrap());

        let options = |global| setup::Options {
            target: Some(Target::Opencode),
            global,
            dry_run: false,
            force: false,
            optimize: false,
        };
        setup::run_in(root, None, options(false)).unwrap();
        assert_eq!(opencode(root, home).unwrap(), (true, false));
        assert!(run_with(root, home, Target::Opencode, probe, false).unwrap());

        let path = root.join("opencode.jsonc");
        let source = fs::read_to_string(&path).unwrap();
        fs::write(
            &path,
            source.replace("\"type\"", "\"enabled\": false, \"type\""),
        )
        .unwrap();
        assert!(!opencode(root, home).unwrap().0);
        setup::run_in(root, Some(home), options(true)).unwrap();
        assert!(opencode(root, home).unwrap().0);

        fs::create_dir_all(root.join(".opencode/plugins")).unwrap();
        fs::write(root.join(".opencode/plugins/hypercompact.js"), "").unwrap();
        assert!(opencode(root, home).unwrap().1);
        fs::remove_file(root.join(".opencode/plugins/hypercompact.js")).unwrap();
        assert!(!opencode(root, home).unwrap().1);
        fs::create_dir_all(home.join(".config/opencode/plugins")).unwrap();
        fs::write(home.join(".config/opencode/plugins/hypercompact.js"), "").unwrap();
        assert!(opencode(root, home).unwrap().1);
        fs::remove_file(home.join(".config/opencode/plugins/hypercompact.js")).unwrap();
        let nested = root.join(".opencode/opencode.json");
        fs::write(&nested, r#"{"plugins": ["./x/hypercompact-plugin.js"]}"#).unwrap();
        assert!(opencode(root, home).unwrap().1);
        fs::write(&nested, r#"{"plugin": ["other"]}"#).unwrap();
        assert!(!opencode(root, home).unwrap().1);
        fs::write(&nested, "{").unwrap();
        assert!(opencode(root, home).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn version_runs_local_stub_binary_only() {
        use std::os::unix::fs::PermissionsExt;

        let bin = tempfile::tempdir().unwrap();
        let stub = bin.path().join("codex-stub");
        fs::write(&stub, "#!/bin/sh\necho \"codex-stub 0.0.0\"\n").unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();

        let detected = version(stub.to_str().unwrap()).unwrap();
        assert_eq!(detected.as_deref(), Some("codex-stub 0.0.0"));
    }
}
