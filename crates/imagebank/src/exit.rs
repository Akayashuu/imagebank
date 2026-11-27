use std::io;
use std::process::ExitCode;

use imagebank_core::{BankError, FileAction};

use crate::failure::Failure;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Exit {
    Success,
    DataError,
    NoInput,
    Unavailable,
    CannotCreate,
    IoError,
    Config,
}

impl Exit {
    const fn code(self) -> u8 {
        match self {
            Self::Success => 0,
            Self::DataError => 65,
            Self::NoInput => 66,
            Self::Unavailable => 69,
            Self::CannotCreate => 73,
            Self::IoError => 74,
            Self::Config => 78,
        }
    }

    fn of_bank(error: &BankError) -> Self {
        match error {
            BankError::Name(_) | BankError::Hash(_) | BankError::Image(_) | BankError::Input(_) => {
                Self::DataError
            }
            BankError::NotFound(_) => Self::NoInput,
            BankError::Io {
                action: FileAction::Read | FileAction::List,
                source,
                ..
            } if source.kind() == io::ErrorKind::NotFound => Self::NoInput,
            BankError::Busy(_) | BankError::Held { .. } => Self::Unavailable,
            BankError::Conflict { .. } | BankError::Confusable { .. } => Self::CannotCreate,
            BankError::Io { .. }
            | BankError::Refused { .. }
            | BankError::Integrity { .. }
            | BankError::Database { .. }
            | BankError::Migration { .. }
            | BankError::Corrupt { .. } => Self::IoError,
        }
    }
}

impl From<&Failure> for Exit {
    fn from(failure: &Failure) -> Self {
        match failure {
            Failure::Bank(error) => Self::of_bank(error),
            Failure::Options(_) => Self::DataError,
            Failure::NoDataDirectory | Failure::Open(_) | Failure::Listen(_) | Failure::Roots(_) => {
                Self::Config
            }
            Failure::Write(_)
            | Failure::OptionsFile(_)
            | Failure::Encode(_)
            | Failure::Runtime(_)
            | Failure::Serve(_)
            | Failure::Mcp(_) => Self::IoError,
        }
    }
}

impl From<Exit> for ExitCode {
    fn from(exit: Exit) -> Self {
        Self::from(exit.code())
    }
}
