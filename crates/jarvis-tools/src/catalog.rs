//! The twenty tool categories of REQ-TOOLS-SKILLS-001, each with a manifest and an explicit status.

use crate::manifest::{Effects, Manifest, Status};
use jarvis_security::policy::Risk;
use serde_json::json;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    FileSystem,
    TerminalShell,
    ApplicationControl,
    ComputerUse,
    BrowserControl,
    WebResearch,
    DocumentProcessing,
    Communication,
    CalendarTasks,
    SoftwareEngineering,
    DatabaseManagement,
    InfrastructureManagement,
    NetworkManagement,
    SecurityTools,
    VisionScreen,
    MediaProcessing,
    ApiIntegration,
    DeviceIot,
    DataAnalysis,
    SystemDiagnostics,
}

impl Category {
    pub const ALL: [Category; 20] = [
        Self::FileSystem,
        Self::TerminalShell,
        Self::ApplicationControl,
        Self::ComputerUse,
        Self::BrowserControl,
        Self::WebResearch,
        Self::DocumentProcessing,
        Self::Communication,
        Self::CalendarTasks,
        Self::SoftwareEngineering,
        Self::DatabaseManagement,
        Self::InfrastructureManagement,
        Self::NetworkManagement,
        Self::SecurityTools,
        Self::VisionScreen,
        Self::MediaProcessing,
        Self::ApiIntegration,
        Self::DeviceIot,
        Self::DataAnalysis,
        Self::SystemDiagnostics,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::FileSystem => "file_system",
            Self::TerminalShell => "terminal_shell",
            Self::ApplicationControl => "application_control",
            Self::ComputerUse => "computer_use",
            Self::BrowserControl => "browser_control",
            Self::WebResearch => "web_research",
            Self::DocumentProcessing => "document_processing",
            Self::Communication => "communication",
            Self::CalendarTasks => "calendar_tasks",
            Self::SoftwareEngineering => "software_engineering",
            Self::DatabaseManagement => "database_management",
            Self::InfrastructureManagement => "infrastructure_management",
            Self::NetworkManagement => "network_management",
            Self::SecurityTools => "security_tools",
            Self::VisionScreen => "vision_screen",
            Self::MediaProcessing => "media_processing",
            Self::ApiIntegration => "api_integration",
            Self::DeviceIot => "device_iot",
            Self::DataAnalysis => "data_analysis",
            Self::SystemDiagnostics => "system_diagnostics",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == s)
    }
}

/// The tools of the catalog: id, risk and effects. Only those in `IMPLEMENTED` can run today; the rest
/// are declared so the catalog is complete and honest about what exists.
const IMPLEMENTED: [&str; 3] = ["fs.list", "fs.read", "fs.search"];

const ENTRIES: [(Category, &str, Risk, Effects); 22] = [
    (Category::FileSystem, "fs.list", Risk::R0, Effects::Read),
    (Category::FileSystem, "fs.read", Risk::R0, Effects::Read),
    (Category::FileSystem, "fs.search", Risk::R0, Effects::Read),
    (
        Category::TerminalShell,
        "shell.run",
        Risk::R3,
        Effects::Write,
    ),
    (
        Category::ApplicationControl,
        "app.control",
        Risk::R3,
        Effects::Write,
    ),
    (
        Category::ComputerUse,
        "computer.use",
        Risk::R3,
        Effects::Write,
    ),
    (
        Category::BrowserControl,
        "browser.control",
        Risk::R2,
        Effects::External,
    ),
    (
        Category::WebResearch,
        "web.research",
        Risk::R1,
        Effects::External,
    ),
    (
        Category::DocumentProcessing,
        "docs.process",
        Risk::R1,
        Effects::Read,
    ),
    (
        Category::Communication,
        "comms.send",
        Risk::R3,
        Effects::External,
    ),
    (
        Category::CalendarTasks,
        "calendar.tasks",
        Risk::R2,
        Effects::Write,
    ),
    (
        Category::SoftwareEngineering,
        "dev.software",
        Risk::R2,
        Effects::Write,
    ),
    (
        Category::DatabaseManagement,
        "db.manage",
        Risk::R3,
        Effects::Write,
    ),
    (
        Category::InfrastructureManagement,
        "infra.manage",
        Risk::R3,
        Effects::External,
    ),
    (
        Category::NetworkManagement,
        "net.manage",
        Risk::R3,
        Effects::External,
    ),
    (
        Category::SecurityTools,
        "sec.tools",
        Risk::R2,
        Effects::Read,
    ),
    (
        Category::VisionScreen,
        "vision.screen",
        Risk::R2,
        Effects::Read,
    ),
    (
        Category::MediaProcessing,
        "media.process",
        Risk::R1,
        Effects::Read,
    ),
    (
        Category::ApiIntegration,
        "api.call",
        Risk::R2,
        Effects::External,
    ),
    (
        Category::DeviceIot,
        "device.iot",
        Risk::R3,
        Effects::External,
    ),
    (
        Category::DataAnalysis,
        "data.analyze",
        Risk::R1,
        Effects::Read,
    ),
    (
        Category::SystemDiagnostics,
        "diag.system",
        Risk::R1,
        Effects::Read,
    ),
];

pub fn builtin_catalog() -> Vec<Manifest> {
    ENTRIES
        .iter()
        .map(|&(category, id, risk, effects)| {
            let implemented = IMPLEMENTED.contains(&id);
            let (input_schema, output_schema) = schemas(id);
            Manifest {
                id: id.into(),
                version: "1.0.0".into(),
                category,
                risk,
                effects,
                scopes: vec![format!(
                    "{}:{}",
                    category.key(),
                    if effects == Effects::Read {
                        "read"
                    } else {
                        "act"
                    }
                )],
                timeout_ms: 5000,
                status: if implemented {
                    Status::Implemented
                } else {
                    Status::Planned
                },
                input_schema,
                output_schema,
            }
        })
        .collect()
}

fn schemas(id: &str) -> (serde_json::Value, serde_json::Value) {
    let path = json!({"type":"string","format":"path","maxLength":4096});
    match id {
        "fs.list" => (
            json!({"type":"object","additionalProperties":false,
                "properties":{"path":path},"required":["path"]}),
            json!({"type":"object","additionalProperties":false,
                "properties":{"entries":{"type":"array","maxItems":1000,
                    "items":{"type":"string","maxLength":255}},
                    "dirs":{"type":"array","maxItems":1000,
                    "items":{"type":"string","maxLength":255}}},
                "required":["entries"]}),
        ),
        "fs.read" => (
            json!({"type":"object","additionalProperties":false,
                "properties":{"path":path,
                    "offset":{"type":"integer","minimum":0},
                    "length":{"type":"integer","minimum":1,"maximum":262_144}},
                "required":["path"]}),
            json!({"type":"object","additionalProperties":false,
                "properties":{"text":{"type":"string","maxLength":262_144},
                    "offset":{"type":"integer","minimum":0},
                    "size":{"type":"integer","minimum":0},
                    "eof":{"type":"boolean"}},
                "required":["text","offset","size","eof"]}),
        ),
        "fs.search" => (
            json!({"type":"object","additionalProperties":false,
                "properties":{"path":path,
                    "mode":{"type":"string","enum":["name","text"]},
                    "query":{"type":"string","minLength":1,"maxLength":200}},
                "required":["path","mode","query"]}),
            json!({"type":"object","additionalProperties":false,
                "properties":{"matches":{"type":"array","maxItems":200,
                    "items":{"type":"object","additionalProperties":false,
                        "properties":{"path":{"type":"string","maxLength":4096},
                            "line":{"type":"integer","minimum":0},
                            "snippet":{"type":"string","maxLength":160}},
                        "required":["path","line","snippet"]}},
                    "truncated":{"type":"boolean"}},
                "required":["matches","truncated"]}),
        ),
        _ => {
            let empty = json!({"type":"object","additionalProperties":false,"properties":{}});
            (empty.clone(), empty)
        }
    }
}
