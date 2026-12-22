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
            "INSERT INTO scans(id,status,files,bytes) VALUES(?,'complete',4,4)",
            [run],
        )?;
        c.execute("INSERT INTO scan_policy VALUES(?,3)", [run])?;
        c.execute(
            "INSERT INTO baselines(id,scope) VALUES(?,?)",
            rusqlite::params![run, [marker as u8; 32]],
        )?;
        inventory.execute(
            "INSERT INTO entries VALUES(?,'SKILL.md',1,1,'other',NULL)",
            [run],
        )?;
        inventory.execute(
            "INSERT INTO entries VALUES(?,'notSkill.md',1,1,'other',NULL)",
            [run],
        )?;
        for name in names {
            inventory.execute(
                "INSERT INTO entries VALUES(?,?,1,1,'other',randomblob(32))",
                rusqlite::params![run, format!(r"skills\{name}\SKILL.md")],
            )?;
        }
        inventory.execute("INSERT INTO checkpoint VALUES(?,4,4)", [run])?;
        let result = review(dir, run, "")?;
        assert_eq!(result.items.len(), 3);
        assert!(result.items.iter().any(|i| i.name == "根目录 SKILL.md"));
        if run == 3 {
            assert_eq!(result.added, [r"skills\added\SKILL.md"]);
            assert_eq!(result.removed, [r"skills\removed\SKILL.md"]);
            assert_eq!(result.changed, [r"skills\kept\SKILL.md"]);
        } else {
            assert!(!result.baseline);
            assert!(!save(dir, run, |_| false)?);
            assert!(save(dir, run, |n| n == 3)?);
        }
    }
    assert!(review(dir, 2, "").is_err());
    Ok(())
}
#[test]
fn same_scope_aliases_and_redacted_names_do_not_collide() -> Result<()> {
    let rows = config(
        r#"{"mcpServers":{"testing":{"enabled":true},"token-a":true},"mcp":{"testing":{"enabled":true},"token-b":true},"mcp_servers":{"testing":{"enabled":false}}}"#,
    )?;
    assert_eq!(rows.len(), 5);
    assert_eq!(rows.iter().filter(|r| r.name == "testing").count(), 2);
    assert_eq!(rows.iter().filter(|r| r.name == "名称已隐藏").count(), 2);
    let next = config(r#"{"mcp":{"testing":{"enabled":true}}}"#)?;
    assert_eq!(next.len(), 2);
    Ok(())
}
