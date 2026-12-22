use serde::Serialize;

use crate::name::Actor;

/// The way into the bank a change came through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Door {
    /// The command line.
    Cli,
    /// The HTTP API.
    Http,
    /// The MCP server.
    Mcp,
}

impl Door {
    const ALL: [Self; 3] = [Self::Cli, Self::Http, Self::Mcp];

    /// The author of a change this actor makes through this door.
    pub fn by(self, actor: &Actor) -> Author<'_> {
        Author {
            actor,
            door: Some(self),
        }
    }

    /// Its name in the journal: `cli`, `http` or `mcp`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Http => "http",
            Self::Mcp => "mcp",
        }
    }

    pub(crate) fn parse_stored(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|door| door.as_str() == text)
    }
}

/// Who makes a change, and the door it came through when the caller names one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Author<'actor> {
    pub(crate) actor: &'actor Actor,
    pub(crate) door: Option<Door>,
}

impl<'actor> From<&'actor Actor> for Author<'actor> {
    fn from(actor: &'actor Actor) -> Self {
        Self { actor, door: None }
    }
}
