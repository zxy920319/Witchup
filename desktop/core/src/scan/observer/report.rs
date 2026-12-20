//! User-supplied metadata only. Never read a Git config or run tools for an observation.
use super::*;
use serde::Deserialize;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Availability {
    Available,
    Missing,
    Unknown,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Tools {
    git: Availability,
    python: Availability,
    node: Availability,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    source: String,
    project: String,
    repository: String,
    files: u64,
    bytes: u64,
    partial: bool,
    captured: u64,
    worktrees: u32,
    tools: Tools,
}

impl Report {
    pub fn parse(raw: &str) -> Result<Self> {
        if raw.len() > 2048 {
            return Err("oversized report".into());
        }
        let r: Self = serde_json::from_str(raw)?;
        let valid = |s: &str| {
            !s.is_empty()
                && s.len() <= 100
                && !s.starts_with('.')
                && !s.ends_with('.')
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        };
        if r.source != "Vault"
            || !valid(&r.project)
            || !r
                .repository
                .split_once('/')
                .is_some_and(|(a, b)| valid(a) && valid(b))
            || !(1..=253402300799).contains(&r.captured)
        {
            return Err("invalid report".into());
        }
        Ok(r)
    }
    pub fn scope(&self) -> String {
        format!(
            "另核对手动报告中的项目 {}、仓库 {}、工作树数量和工具状态。仓库及工具未经独立验证。\n",
            self.project, self.repository
        )
    }
    pub(super) fn matches(&self, name: &str, r: &Reading) -> bool {
        self.project == name
            && self.files == r.files
            && self.bytes == r.bytes
            && self.partial == r.partial
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    pub(crate) const SAMPLE: &str = r#"{"source":"Vault","project":"alpha","repository":"org/repo","files":12,"bytes":120,"worktrees":1,"partial":false,"captured":100,"tools":{"git":"available","python":"unknown","node":"missing"}}"#;
    #[test]
    fn rejects_non_summary_fields() -> Result<()> {
        let sample = Report::parse(SAMPLE)?;
        assert_eq!(
            serde_json::to_value(sample)?,
            serde_json::from_str::<serde_json::Value>(SAMPLE)?
        );
        for bad in [
            SAMPLE.replace("org/repo", "a/../repo"),
            SAMPLE.replace("org/repo", "https://user@org/repo"),
            SAMPLE.replace("unknown", "raw"),
            SAMPLE.replace("{\"git\"", "{\"path\":\"file\",\"git\""),
            SAMPLE.replace("{\"source\"", "{\"body\":\"secret\",\"source\""),
        ] {
            assert!(Report::parse(&bad).is_err());
        }
        Ok(())
    }
}
