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

/// One entry per category: its tool id, risk and effects. Only `fs.list` can run today; the rest
/// are declared so the catalog is complete and honest about what exists.
const ENTRIES: [(Category, &str, Risk, Effects); 20] = [
    (Category::FileSystem, "fs.list", Risk::R0, Effects::Read),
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
            let implemented = id == "fs.list";
            let (input_schema, output_schema) = if implemented {
                (
                    json!({"type":"object","additionalProperties":false,
                        "properties":{"path":{"type":"string","format":"path","maxLength":4096}},
                        "required":["path"]}),
                    json!({"type":"object","additionalProperties":false,
                        "properties":{"entries":{"type":"array","maxItems":1000,
                            "items":{"type":"string","maxLength":255}}},
                        "required":["entries"]}),
                )
            } else {
                let empty = json!({"type":"object","additionalProperties":false,"properties":{}});
                (empty.clone(), empty)
            };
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
