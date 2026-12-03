//! The fifteen capability profiles of REQ-AGENTS-001. Each names its tools explicitly (ids of the
//! tool catalog) and the scopes those tools need; none is a wildcard and none is all-purpose.

use jarvis_tools::builtin_catalog;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub name: &'static str,
    pub tools: Vec<&'static str>,
    pub scopes: Vec<String>,
}

const TABLE: [(&str, &[&str]); 15] = [
    (
        "system",
        &["fs.list", "diag.system", "app.control", "shell.run"],
    ),
    (
        "coding",
        &["fs.list", "dev.software", "shell.run", "docs.process"],
    ),
    (
        "research",
        &["web.research", "docs.process", "fs.list", "data.analyze"],
    ),
    (
        "automation",
        &[
            "app.control",
            "computer.use",
            "browser.control",
            "calendar.tasks",
        ],
    ),
    (
        "productivity",
        &["calendar.tasks", "docs.process", "comms.send", "fs.list"],
    ),
    (
        "infrastructure",
        &["infra.manage", "net.manage", "diag.system", "shell.run"],
    ),
    (
        "security",
        &["sec.tools", "diag.system", "net.manage", "fs.list"],
    ),
    (
        "data",
        &["data.analyze", "db.manage", "docs.process", "fs.list"],
    ),
    (
        "creative",
        &["media.process", "docs.process", "vision.screen", "fs.list"],
    ),
    (
        "business",
        &[
            "docs.process",
            "comms.send",
            "calendar.tasks",
            "data.analyze",
        ],
    ),
    (
        "finance",
        &["data.analyze", "docs.process", "api.call", "fs.list"],
    ),
    ("device", &["device.iot", "diag.system", "app.control"]),
    (
        "monitoring",
        &["diag.system", "data.analyze", "vision.screen"],
    ),
    (
        "knowledge",
        &["fs.list", "docs.process", "web.research", "data.analyze"],
    ),
    ("generalist", &["fs.list", "web.research", "docs.process"]),
];

pub fn profiles() -> Vec<Profile> {
    let cat = builtin_catalog();
    TABLE
        .iter()
        .map(|(name, tools)| {
            let mut scopes: Vec<String> = tools
                .iter()
                .flat_map(|t| {
                    cat.iter()
                        .find(|m| m.id == *t)
                        .map(|m| m.scopes.clone())
                        .unwrap_or_default()
                })
                .collect();
            scopes.sort();
            scopes.dedup();
            Profile {
                name,
                tools: tools.to_vec(),
                scopes,
            }
        })
        .collect()
}
