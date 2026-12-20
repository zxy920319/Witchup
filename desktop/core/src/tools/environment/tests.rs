use super::*;
#[test]
fn config_never_returns_values() -> Result<()> {
    let raw = r#"{"mcpServers":{"sample":{"enabled":true,"disabled":true,"command":"never-run","args":["pkg@latest","--token","C:/"],"apiKey":"private-marker"},"sk-test-token":{"url":"private-marker"}},"plugins":{"local":false},"approval_policy":"never"}"#;
    let rows = config(raw)?;
    let text = serde_json::to_string(&rows)?;
    for expected in [
        "浮动版本",
        "核对宽泛路径",
        "开关冲突",
        "权限范围过宽",
        "疑似明文凭据",
        "核对凭据参数",
        "名称已隐藏",
        "禁用",
    ] {
        assert!(text.contains(expected))
    }
    for hidden in [
        "private-marker",
        "sk-test-token",
        "never-run",
        "--token",
        "@latest",
    ] {
        assert!(!text.contains(hidden))
    }
    assert!(config(r#"{"mcp":{},"mcp":{}}"#).is_err());
    Ok(())
}
#[test]
fn isolated_scope_baselines() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let c = store::control(dir)?;
    let inventory = store::inventory(dir)?;
    for (run, marker, names) in [
        (1, 1, ["kept", "removed"]),
        (2, 2, ["other", "project"]),
        (3, 1, ["kept", "added"]),
    ] {
        c.execute(
            "INSERT INTO scans(id,status,files,bytes) VALUES(?,'complete',2,2)",
            [run],
        )?;
        c.execute("INSERT INTO scan_policy VALUES(?,3)", [run])?;
        c.execute(
            "INSERT INTO baselines(id,scope) VALUES(?,?)",
            rusqlite::params![run, [marker as u8; 32]],
        )?;
        for name in names {
            inventory.execute(
                "INSERT INTO entries VALUES(?,?,1,1,'other',randomblob(32))",
                rusqlite::params![run, format!(r"skills\{name}\SKILL.md")],
            )?;
        }
        inventory.execute("INSERT INTO checkpoint VALUES(?,2,2)", [run])?;
        let result = review(dir, run, "")?;
        assert_eq!(result.items.len(), 2);
        if run == 3 {
            assert_eq!(result.added, [r"skills\added\SKILL.md"]);
            assert_eq!(result.removed, [r"skills\removed\SKILL.md"]);
            assert_eq!(result.changed, [r"skills\kept\SKILL.md"]);
        } else {
            assert!(!result.baseline);
            assert!(!save(dir, run, |_| false)?);
            assert!(save(dir, run, |n| n == 2)?);
        }
    }
    assert!(review(dir, 2, "").is_err());
    Ok(())
}
