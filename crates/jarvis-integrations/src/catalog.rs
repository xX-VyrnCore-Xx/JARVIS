use jarvis_security::policy::Risk;
use jarvis_tools::Effects;

/// How a domain may be reached, in the order they are tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    OfficialApi,
    Accessibility,
    /// Only with the owner's explicit authorization.
    ComputerUse,
}

impl Access {
    pub const fn rank(self) -> u8 {
        match self {
            Self::OfficialApi => 0,
            Self::Accessibility => 1,
            Self::ComputerUse => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Declared, no connector exists.
    Planned,
    /// Cannot be offered on this platform.
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capability {
    pub id: &'static str,
    pub risk: Risk,
    pub effects: Effects,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Domain {
    pub name: &'static str,
    pub key: &'static str,
    pub status: Status,
    pub capabilities: Vec<Capability>,
    pub access: Vec<Access>,
}

const fn cap(id: &'static str, risk: Risk, effects: Effects) -> Capability {
    Capability { id, risk, effects }
}

pub fn catalog() -> Vec<Domain> {
    use Effects::{External, Read, Write};
    use Risk::{R1, R2, R3, R4};
    let full = || {
        vec![
            Access::OfficialApi,
            Access::Accessibility,
            Access::ComputerUse,
        ]
    };
    let api_ax = || vec![Access::OfficialApi, Access::Accessibility];
    let api = || vec![Access::OfficialApi];
    let d = |name, key, capabilities, access| Domain {
        name,
        key,
        status: Status::Planned,
        capabilities,
        access,
    };
    vec![
        d(
            "AI Providers",
            "ai",
            vec![
                cap("ai.complete", R3, External),
                cap("ai.embed", R3, External),
            ],
            api(),
        ),
        d(
            "Operating Systems",
            "os",
            vec![
                cap("os.read_state", R1, Read),
                cap("os.automate", R3, Write),
            ],
            api_ax(),
        ),
        d(
            "Web Browsers",
            "browser",
            vec![
                cap("browser.read_page", R1, Read),
                cap("browser.act", R3, External),
            ],
            full(),
        ),
        d(
            "Email & Messaging",
            "messaging",
            vec![
                cap("messaging.read", R2, Read),
                cap("messaging.send", R3, External),
            ],
            api_ax(),
        ),
        d(
            "Calendar & Productivity",
            "calendar",
            vec![
                cap("calendar.read", R1, Read),
                cap("calendar.write", R2, Write),
            ],
            api_ax(),
        ),
        d(
            "Cloud Storage",
            "storage",
            vec![
                cap("storage.read", R1, Read),
                cap("storage.write", R2, Write),
                cap("storage.share", R3, External),
            ],
            api(),
        ),
        d(
            "Developer Platforms",
            "devplat",
            vec![
                cap("devplat.read", R1, Read),
                cap("devplat.push", R3, External),
            ],
            api(),
        ),
        d(
            "Infrastructure",
            "infra",
            vec![
                cap("infra.inventory", R1, Read),
                cap("infra.operate", R4, External),
            ],
            api(),
        ),
        d(
            "Databases",
            "db",
            vec![cap("db.query", R1, Read), cap("db.write", R3, Write)],
            api(),
        ),
        d(
            "Office & Documents",
            "office",
            vec![cap("office.read", R1, Read), cap("office.edit", R2, Write)],
            api_ax(),
        ),
        d(
            "Smart Home & IoT",
            "iot",
            vec![cap("iot.read", R1, Read), cap("iot.control", R3, External)],
            api(),
        ),
        d(
            "Media Services",
            "media",
            vec![cap("media.read", R1, Read), cap("media.control", R2, Write)],
            api_ax(),
        ),
        d(
            "Business Services",
            "business",
            vec![
                cap("business.read", R1, Read),
                cap("business.act", R3, External),
            ],
            api(),
        ),
        d(
            "Finance Services",
            "finance",
            vec![
                cap("finance.read", R3, Read),
                cap("finance.transact", R4, External),
            ],
            api(),
        ),
        d(
            "External APIs",
            "api",
            vec![cap("api.read", R1, Read), cap("api.call", R3, External)],
            api(),
        ),
    ]
}
