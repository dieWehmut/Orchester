//! Cross-provider chooser for the desktop and the Orchester MCP app.
//! Read only names from the Codex cache. Never read auth.json or replace the
//! provider of an existing conversation. A new chat has no prior user context.
use super::{load, Grant};
use orchester_laufzeit::harness::credentials::CredentialStore;
use serde::{Deserialize, Serialize};
#[cfg(any(windows, test))]
use serde_json::json;
use serde_json::Value;
use std::path::{Path, PathBuf};
#[cfg(any(windows, test))]
use std::time::Duration;
#[cfg(any(windows, test))]
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdout, Command},
};

type Result<T> = std::result::Result<T, &'static str>;
const HOST_ERROR: &str = "codex_unavailable";
const STALE: &str = "stale_selection";

#[derive(Serialize, Clone)]
pub(crate) struct Row {
    provider: &'static str,
    model: String,
    label: String,
    detail: String,
    available: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Choice {
    pub provider: String,
    pub model: String,
}

pub(super) fn slug(g: &Grant) -> String {
    format!("orchester-{}-{}", g.alias, &g.id[..16])
}

fn codex_home() -> Result<PathBuf> {
    let root = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .map(|s| PathBuf::from(s).join(".codex"))
        });
    root.filter(|p| p.is_absolute()).ok_or(HOST_ERROR)
}

fn official(dir: &Path) -> Vec<Row> {
    let mut rows = Vec::new();
    let path = dir.join("models_cache.json");
    let Some(meta) = path.symlink_metadata().ok() else {
        return rows;
    };
    if !meta.is_file() || meta.len() > 16 * 1024 * 1024 {
        return rows;
    }
    let Some(data) = std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    else {
        return rows;
    };
    let Some(items) = data["models"].as_array() else {
        return rows;
    };
    let mut seen = std::collections::HashSet::new();
    for item in items.iter().filter(|m| m["visibility"] == "list") {
        let id = item["slug"].as_str().unwrap_or_default();
        if !id.starts_with("gpt-")
            || id.len() > 100
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            || !seen.insert(id)
        {
            continue;
        }
        let name = item["display_name"]
            .as_str()
            .filter(|n| !n.is_empty() && n.len() <= 120 && !n.chars().any(char::is_control))
            .unwrap_or(id);
        let label = name
            .strip_prefix("GPT-")
            .map(|v| format!("GPT-{}", v.replace('-', " ")))
            .unwrap_or_else(|| name.to_owned());
        rows.push(Row {
            provider: "openai",
            model: id.to_owned(),
            label,
            detail: "OpenAI".into(),
            available: true,
        });
        if rows.len() >= 100 {
            break;
        }
    }
    rows
}

pub(super) fn inventory(
    home: &Path,
    store: &dyn CredentialStore,
    online: bool,
) -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    if let Ok(snapshot) = load(home, None) {
        for g in snapshot.settings.collaborators.iter().filter(|g| g.picker) {
            if let Some(m) = snapshot
                .models
                .iter()
                .find(|m| m.id == g.id && m.protocol == "responses")
            {
                rows.push(Row {
                    provider: "orchester",
                    model: slug(g),
                    label: m.display_name.clone(),
                    detail: format!("{} · {}", m.provider_name, g.alias),
                    available: online && store.present(&m.credential).unwrap_or(false),
                });
            }
        }
    }
    rows.extend(official(&codex_home()?));
    Ok(rows)
}

#[cfg(windows)]
fn windows_app(name: &str) -> Result<Command> {
    let dir = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(HOST_ERROR)?;
    let mut cmd = Command::new(dir.join(name));
    cmd.creation_flags(0x08000000);
    cmd.kill_on_drop(true);
    Ok(cmd)
}

#[cfg(windows)]
async fn desktop_binary() -> Result<PathBuf> {
    // Discover the versioned Store install without invoking a shell from PATH.
    let output=windows_app(r"System32\WindowsPowerShell\v1.0\powershell.exe")?
        .args(["-NoProfile","-NonInteractive","-Command",r#"[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); (Get-AppxPackage -Name OpenAI.Codex | Select-Object -First 1).InstallLocation"#])
        .output().await.map_err(|_|HOST_ERROR)?;
    let base = PathBuf::from(
        std::str::from_utf8(&output.stdout)
            .map_err(|_| HOST_ERROR)?
            .trim(),
    );
    let bin = base.join(r"app\resources\codex.exe");
    if !output.status.success() || !base.is_absolute() || !bin.is_file() {
        return Err(HOST_ERROR);
    }
    Ok(bin)
}

#[cfg(any(windows, test))]
struct Client {
    child: Child,
    lines: Lines<BufReader<ChildStdout>>,
    id: u32,
}

#[cfg(any(windows, test))]
impl Client {
    async fn send(&mut self, value: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&value).map_err(|_| HOST_ERROR)?;
        bytes.push(b'\n');
        self.child
            .stdin
            .as_mut()
            .ok_or(HOST_ERROR)?
            .write_all(&bytes)
            .await
            .map_err(|_| HOST_ERROR)
    }
    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        self.id += 1;
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params,"id":self.id}))
            .await?;
        while let Some(msg) = self.lines.next_line().await.map_err(|_| HOST_ERROR)? {
            let reply: Value = serde_json::from_str(&msg).map_err(|_| HOST_ERROR)?;
            if reply.get("method").is_some() {
                // No approval, command, or user request is granted by the launcher.
                if reply.get("id").is_some() {
                    return Err(HOST_ERROR);
                }
                continue;
            }
            if reply["id"] == self.id {
                return reply.get("result").cloned().ok_or(HOST_ERROR);
            }
        }
        Err(HOST_ERROR)
    }
}

#[cfg(any(windows, test))]
fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

#[cfg(any(windows, test))]
async fn create(bin: &Path, codex: &Path, workspace: &Path, row: &Row) -> Result<String> {
    use std::process::Stdio;
    let mut cmd = Command::new(bin);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = cmd
        .args(["app-server", "--stdio"])
        .current_dir(workspace)
        .env("CODEX_HOME", codex)
        .env_remove("CODEX_THREAD_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| HOST_ERROR)?;
    let lines = BufReader::new(child.stdout.take().ok_or(HOST_ERROR)?).lines();
    let mut rpc = Client {
        child,
        lines,
        id: 0,
    };
    rpc.call("initialize",json!({"clientInfo":{"name":"orchester_picker","version":"0.3.0"},"capabilities":{"experimentalApi":true}})).await?;
    rpc.send(json!({"jsonrpc":"2.0","method":"initialized"}))
        .await?;
    let mut cursor = Value::Null;
    loop {
        let page = rpc
            .call(
                "model/list",
                json!({"modelProvider":row.provider,"limit":100,"cursor":cursor}),
            )
            .await?;
        if page["data"].as_array().is_some_and(|list| {
            list.iter()
                .any(|m| m["model"] == row.model && m["hidden"] != true)
        }) {
            break;
        }
        cursor = page["nextCursor"].clone();
        if cursor.is_null() || rpc.id > 10 {
            return Err(STALE);
        }
    }
    let t=rpc.call("thread/start",json!({"modelProvider":row.provider,"model":row.model,
        "allowProviderModelFallback":false,"cwd":workspace,"sandbox":"read-only","approvalPolicy":"on-request"})).await?;
    if t["model"] != row.model || t["modelProvider"] != row.provider {
        return Err(STALE);
    }
    let id = t["thread"]["id"]
        .as_str()
        .filter(|id| valid_id(id))
        .ok_or(HOST_ERROR)?;
    // Materialize a local turn context so resume remembers the exact choice.
    // This is a static local notice, never a user prompt or an inference call.
    rpc.call("thread/inject_items",json!({"threadId":id,"items":[{"type":"message","role":"assistant",
        "content":[{"type":"output_text","text":"Orchester · 已在本机选择模型，尚未发送消息。"}]}]})).await?;
    let name: String = format!("Orchester · {}", row.label)
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    rpc.call("thread/name/set", json!({"threadId":id,"name":name}))
        .await?;
    drop(rpc.child.stdin.take());
    let _ = tokio::time::timeout(Duration::from_secs(3), rpc.child.wait()).await;
    Ok(id.to_owned())
}

pub(super) async fn launch(
    home: &Path,
    choice: Choice,
    store: &dyn CredentialStore,
) -> Result<Value> {
    let row = inventory(home, store, true)?
        .into_iter()
        .find(|r| r.available && choice.provider == r.provider && choice.model == r.model)
        .ok_or(STALE)?;
    launch_verified(home, &row).await
}

#[cfg(windows)]
async fn launch_verified(home: &Path, row: &Row) -> Result<Value> {
    let id = tokio::time::timeout(Duration::from_secs(35), async {
        let bin = desktop_binary().await?;
        let workspace = home.join("workspaces").join("default");
        std::fs::create_dir_all(&workspace).map_err(|_| HOST_ERROR)?;
        create(&bin, &codex_home()?, &workspace, row).await
    })
    .await
    .map_err(|_| HOST_ERROR)??;
    let opened = windows_app("explorer.exe")?
        .kill_on_drop(false)
        .arg(format!("codex://threads/{id}"))
        .spawn()
        .is_ok();
    Ok(json!({"threadId":id,"opened":opened}))
}
#[cfg(not(windows))]
async fn launch_verified(_home: &Path, _row: &Row) -> Result<Value> {
    Err(HOST_ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_visible_distinct_official_models_are_offered() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("models_cache.json"),
            json!({"models":[
            {"slug":"gpt-lab-1","display_name":"GPT-Lab-1","visibility":"list"},
            {"slug":"gpt-lab-1","visibility":"list"},
            {"slug":"gpt-hidden","visibility":"hide"},
            {"slug":"gpt-../x","visibility":"list"},
            {"slug":"other","visibility":"list"}]})
            .to_string(),
        )
        .unwrap();
        let rows = official(dir.path());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].label, "GPT-Lab 1");
        assert!(!valid_id("../threads/other"));
        assert!(valid_id("12345678-1234-1234-1234-123456789012"));
    }

    #[tokio::test]
    async fn creates_only_a_listed_local_thread() {
        // Opt in with an absolute path to a real codex executable. The clean
        // home uses a static catalog and an unreachable loopback endpoint.
        let Some(bin) = std::env::var_os("ORCHESTER_TEST_CODEX") else {
            return;
        };
        let home = tempfile::tempdir().unwrap();
        let path = home.path();
        let catalog = path.join("catalog.json");
        std::fs::write(&catalog,json!({"models":[{
            "slug":"orchester-local","display_name":"Test","description":"Local","visibility":"list",
            "shell_type":"shell_command","supported_in_api":true,"priority":1,"supported_reasoning_levels":[],
            "base_instructions":"Local","truncation_policy":{"mode":"tokens","limit":10000},
            "experimental_supported_tools":[],"support_verbosity":false,"input_modalities":["text"],
            "supports_reasoning_summaries":false
        }]}).to_string()).unwrap();
        std::fs::write(path.join("config.toml"),format!(
            "model_catalog_json = '{}'\n[model_providers.orchester]\nname='Orchester'\nbase_url='http://127.0.0.1:9/v1'\nwire_api='responses'\nrequires_openai_auth=false\n",catalog.display())).unwrap();
        let mut row = Row {
            provider: "orchester",
            model: "orchester-local".into(),
            label: "Test".into(),
            detail: "".into(),
            available: true,
        };
        let launch = |r: Row| {
            let b = PathBuf::from(&bin);
            async move {
                tokio::time::timeout(Duration::from_secs(20), create(&b, path, path, &r))
                    .await
                    .unwrap()
            }
        };
        let id = launch(row.clone()).await.unwrap();
        assert!(valid_id(&id));
        row.model = "withdrawn".to_owned();
        assert_eq!(launch(row).await, Err(STALE));
    }
}
