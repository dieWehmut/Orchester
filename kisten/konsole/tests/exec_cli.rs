//! End-to-end tests exercise the native runtime through real processes and a
//! loopback Responses provider. No credentials or live external service needed.
#[path = "support/loopback_responses.rs"]
mod loopback_responses;
#[path = "support/secure_config.rs"]
mod secure_config;
mod support;

use std::io::Write;
use std::process::{Command, Output, Stdio};

use loopback_responses::LoopbackResponses;
use serde_json::{json, Value};
use support::{orchester, stderr, stdout, temp_home};

struct Fixture {
    root: std::path::PathBuf,
    server: LoopbackResponses,
}

impl Fixture {
    fn new(replies: &[&str]) -> Self {
        let root = temp_home("exec");
        std::fs::create_dir_all(root.join("project/.git")).unwrap();
        let server = LoopbackResponses::start(
            replies
                .iter()
                .map(|text| {
                    json!({
                        "status":"completed", "output":[{"type":"message","role":"assistant",
                        "content":[{"type":"output_text","text":text}]}],
                        "usage":{"input_tokens":12,"output_tokens":7}
                    })
                })
                .collect(),
        );
        let config = json!({
            "model_provider": "Loopback",
            "model": "gpt-loopback",
            "model_providers": {
                "Loopback": {
                    "base_url": server.base_url(),
                    "api_key": "loopback-secret-canary",
                    "wire_api": "responses",
                    "requires_openai_auth": true
                }
            },
            "model_profiles": {
                "fast": {"model_provider":"Loopback", "model":"gpt-fast"}
            }
        });
        secure_config::write_user_config(&root.join("home"), &config.to_string());
        Self { root, server }
    }

    fn command(&self) -> Command {
        let mut command = orchester();
        command
            .current_dir(&self.root)
            .env("ORCHESTER_HOME", self.root.join("home"))
            .env("NO_PROXY", "127.0.0.1,localhost")
            .env("no_proxy", "127.0.0.1,localhost");
        for name in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            command.env_remove(name);
        }
        command
    }

    fn finish(self) -> Vec<String> {
        let requests = self.server.finish();
        std::fs::remove_dir_all(self.root).unwrap();
        requests
            .into_iter()
            .map(|bytes| {
                let payload = bytes.windows(4).position(|b| b == b"\r\n\r\n").unwrap() + 4;
                String::from_utf8(bytes[payload..].to_vec()).unwrap()
            })
            .collect()
    }
}

fn lines(output: &Output) -> Vec<Value> {
    assert!(
        output.status.success(),
        "{} {}",
        stdout(output),
        stderr(output)
    );
    assert_eq!(stderr(output), "");
    assert!(!stdout(output).contains("loopback-secret-canary"));
    stdout(output)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn exec_resume_reuses_public_id_and_supplies_real_prior_messages() {
    let fixture = Fixture::new(&[
        "first answer",
        "second answer",
        "last answer",
        "named answer",
    ]);
    let config_path = fixture.root.join("home/orchester.jsonc");
    let original = std::fs::read(&config_path).unwrap();
    let mut child = fixture
        .command()
        .args([
            "e",
            "-C",
            "project",
            "-c",
            "model_reasoning_effort=\"high\"",
            "-m",
            "gpt-run",
            "-s",
            "read-only",
            "--json",
            "-o",
            "answer.txt",
            "记住这个",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"context from stdin\n")
        .unwrap();
    let first = lines(&child.wait_with_output().unwrap());
    assert_eq!(
        first.iter().map(|item| &item["type"]).collect::<Vec<_>>(),
        [
            "thread.started",
            "turn.started",
            "item.completed",
            "turn.completed"
        ]
    );
    let id = first[0]["thread_id"].as_str().unwrap();
    assert!(id.starts_with("s-"));
    assert_eq!(first[2]["item"]["type"], "agent_message");
    assert_eq!(first[2]["item"]["text"], "first answer");
    assert_eq!(first[3]["usage"]["input_tokens"], 12);
    assert_eq!(
        std::fs::read_to_string(fixture.root.join("project/answer.txt")).unwrap(),
        "first answer"
    );

    for (session, prompt, reply) in [
        (id, "second question", "second answer"),
        ("--last", "third question", "last answer"),
        ("记住这个", "fourth question", "named answer"),
    ] {
        let next = fixture
            .command()
            .args(["-C", "project", "exec", "resume", session, prompt, "--json"])
            .output()
            .unwrap();
        let events = lines(&next);
        assert_eq!(events[0]["thread_id"], id);
        assert_eq!(events[2]["item"]["text"], reply);
    }
    let rejected = fixture
        .command()
        .args([
            "exec",
            "resume",
            "--skip-git-repo-check",
            id,
            "wrong project",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(stdout(&rejected).contains("turn.failed"));
    assert_eq!(std::fs::read(config_path).unwrap(), original);
    let requests = fixture.finish();
    assert_eq!(requests.len(), 4);
    assert!(requests[0].contains("gpt-run") && requests[0].contains("high"));
    assert!(requests[0].contains("<stdin>") && requests[0].contains("context from stdin"));
    assert!(requests[1].contains("记住这个") && requests[1].contains("first answer"));
    assert!(requests[2].contains("second answer"));
    assert!(requests[3].contains("last answer"));
    assert_eq!(requests[3].matches("second question").count(), 1);
}

#[test]
fn fork_keeps_inherited_turns_without_mutating_the_original() {
    let fixture = Fixture::new(&[
        "root reply",
        "child reply",
        "child follow-up",
        "root follow-up",
    ]);
    let run = |args: &[&str]| {
        lines(
            &fixture
                .command()
                .args(["-C", "project", "--json"])
                .args(args)
                .output()
                .unwrap(),
        )
    };
    let original = run(&["exec", "root question"]);
    let root = original[0]["thread_id"].as_str().unwrap();
    let child = run(&["exec", "fork", "--last", "child question"]);
    let branch = child[0]["thread_id"].as_str().unwrap();
    assert_ne!(root, branch);
    let sessions = run(&["sessions"]);
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions[0]["session_id"], branch);
    assert_eq!(sessions[1]["session_id"], root);
    assert_eq!(
        run(&["resume", "--last", "child again"])[0]["thread_id"],
        branch
    );
    assert_eq!(run(&["resume", root, "root again"])[0]["thread_id"], root);
    let requests = fixture.finish();
    for text in ["root question", "root reply", "child question"] {
        assert_eq!(requests[1].matches(text).count(), 1);
        assert_eq!(requests[2].matches(text).count(), 1);
    }
    assert!(requests[2].contains("child reply"));
    assert!(requests[3].contains("root reply"));
    assert!(!requests[3].contains("child"));
}

#[test]
fn ephemeral_exec_preserves_the_workspace_and_separates_progress() {
    let fixture = Fixture::new(&["plain response"]);
    let result = fixture
        .command()
        .args([
            "exec",
            "--skip-git-repo-check",
            "-p",
            "fast",
            "--color",
            "never",
            "--ephemeral",
            "say hello",
        ])
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", stderr(&result));
    assert_eq!(stdout(&result).trim(), "plain response");
    assert!(stderr(&result).contains("tokens used"));
    assert!(!stderr(&result).contains('\x1b'));
    assert!(!fixture.root.join("home/state/runs.db").exists());
    assert!(!fixture
        .root
        .join("home/state/conversation-history.db")
        .exists());
    let requests = fixture.finish();
    assert!(requests[0].contains("gpt-fast"));
}

#[test]
fn validation_fails_without_a_request_or_output_file() {
    let fixture = Fixture::new(&[]);
    for args in [
        vec!["exec", "--json", "task"],
        vec!["exec", "--json", "--skip-git-repo-check", "-"],
        vec![
            "exec",
            "resume",
            "--json",
            "--skip-git-repo-check",
            "--last",
            "task",
        ],
    ] {
        let result = fixture
            .command()
            .args(args)
            .args(["-o", "absent"])
            .output()
            .unwrap();
        assert!(!result.status.success());
        let events: Vec<Value> = stdout(&result)
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(events.last().unwrap()["type"], "turn.failed");
        assert!(!fixture.root.join("absent").exists());
    }
    assert!(fixture.finish().is_empty());
}

#[test]
fn completion_uses_the_live_command_tree_without_a_home() {
    for shell in ["bash", "elvish", "fish", "powershell", "zsh"] {
        let result = orchester()
            .args(["completion", shell])
            .env_remove("HOME")
            .env_remove("ORCHESTER_HOME")
            .env_remove("USERPROFILE")
            .output()
            .unwrap();
        assert!(result.status.success(), "{}: {}", shell, stderr(&result));
        let script = stdout(&result);
        assert!(
            script.contains("orchester") && script.contains("exec") && script.contains("resume")
        );
        assert!(script.contains("output-last-message"));
    }
}

#[test]
fn review_reaches_the_provider_with_the_selected_patch_and_no_tree_mutation() {
    let fixture = Fixture::new(&["No findings.", "No regressions.", "Reviewed."]);
    let project = fixture.root.join("project");
    let git = |args: &[&str]| {
        let result = Command::new("git")
            .current_dir(&project)
            .args([
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "user.name=Fixture",
                "-c",
                "commit.gpgSign=false",
                "-c",
                "core.hooksPath=.git/no-hooks",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(result.status.success(), "{}", stderr(&result));
        stdout(&result)
    };
    git(&["init", "--quiet"]);
    std::fs::write(project.join("source.txt"), "first\n").unwrap();
    git(&["add", "source.txt"]);
    git(&["commit", "--quiet", "-m", "first"]);
    std::fs::write(project.join("source.txt"), "committed change\n").unwrap();
    git(&["commit", "--quiet", "-a", "-m", "second"]);
    std::fs::write(project.join("source.txt"), "uncommitted change\n").unwrap();
    let before = git(&["status", "--short"]);
    for command in [
        vec!["review", "--uncommitted", "focus on validation"],
        vec!["exec", "review", "--commit", "HEAD", "--ephemeral"],
        vec!["review", "--base", "HEAD~1"],
    ] {
        let result = fixture
            .command()
            .args(["-C", "project", "--json"])
            .args(command)
            .output()
            .unwrap();
        let events = lines(&result);
        assert_eq!(events.last().unwrap()["type"], "turn.completed");
    }
    assert_eq!(before, git(&["status", "--short"]));
    let requests = fixture.finish();
    assert!(
        requests[0].contains("+uncommitted change") && requests[0].contains("focus on validation")
    );
    for request in &requests[1..] {
        assert!(request.contains("+committed change"));
        assert!(!request.contains("uncommitted change"));
    }
}
